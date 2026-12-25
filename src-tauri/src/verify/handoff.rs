//! One-shot handoff between the verification page and interactive user deployment.
//! Only a live read lock can carry a verification result across the two commands.
use super::{verify_package, AppError, VerifyInfo};
use std::fs::{self, File, OpenOptions};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::AsRawHandle;
use std::path::{Component, Path, PathBuf, Prefix};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows_sys::Win32::Storage::FileSystem::{
    FileIdInfo, GetDriveTypeW, GetFileInformationByHandleEx, FILE_ATTRIBUTE_REPARSE_POINT,
    FILE_ID_INFO, FILE_SHARE_READ,
};

const LIFETIME: Duration = Duration::from_secs(60);

fn fixed_path(path: &Path) -> bool {
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return false;
    };
    let Prefix::Disk(drive) = prefix.kind() else {
        return false;
    };
    let root = [drive as u16, b':' as u16, b'\\' as u16, 0];
    // SAFETY: root is a NUL-terminated drive root.
    path.is_absolute()
        && unsafe { GetDriveTypeW(root.as_ptr()) } == 3
        && path.ancestors().all(|p| {
            fs::symlink_metadata(p)
                .is_ok_and(|m| m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0)
        })
}

fn identity(file: &File) -> Option<(u64, [u8; 16])> {
    let mut id = FILE_ID_INFO::default();
    // SAFETY: the handle is borrowed for the call; id is the exact output type for FileIdInfo.
    let ok = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileIdInfo,
            (&raw mut id).cast(),
            size_of::<FILE_ID_INFO>() as u32,
        )
    };
    (ok != 0).then_some((id.VolumeSerialNumber, id.FileId.Identifier))
}

struct Locks {
    path: PathBuf,
    package: File,
    checksum: Option<File>,
}

impl Locks {
    fn acquire(path: &Path) -> Option<Self> {
        if !fixed_path(path) {
            return None;
        }
        let open = |p: &Path| {
            OpenOptions::new()
                .read(true)
                .share_mode(FILE_SHARE_READ)
                .open(p)
        };
        let package = open(path).ok()?;
        let sidecar = path.with_extension("sha256");
        let checksum = match crate::maintenance::cache_file_size(&sidecar).ok()? {
            Some(_) if fixed_path(&sidecar) => Some(open(&sidecar).ok()?),
            Some(_) => return None,
            None => None,
        };
        Some(Self {
            path: path.into(),
            package,
            checksum,
        })
    }

    fn matches(&self, path: &Path, size: u64) -> bool {
        let same = |held: &File, name: &Path| {
            identity(held)
                .is_some_and(|id| File::open(name).ok().as_ref().and_then(identity) == Some(id))
        };
        let sidecar = path.with_extension("sha256");
        self.path == path
            && fixed_path(path)
            && same(&self.package, path)
            && self.package.metadata().is_ok_and(|m| m.len() == size)
            && match &self.checksum {
                Some(held) => fixed_path(&sidecar) && same(held, &sidecar),
                None => {
                    matches!(fs::symlink_metadata(sidecar), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
                }
            }
    }
}

pub(crate) struct Verified {
    locks: Locks,
    info: VerifyInfo,
    when: Instant,
}

impl Verified {
    pub(crate) fn matches(&self, path: &Path) -> bool {
        self.locks.matches(path, self.info.size)
    }
}

#[derive(Default)]
struct Slot {
    generation: u64,
    verified: Option<Verified>,
}

#[derive(Default)]
pub(crate) struct Pending(Arc<Mutex<Slot>>);

impl Pending {
    // Invalidating a result also cancels publication by any in-flight verifier.
    fn reset(&self) -> (u64, Option<Verified>) {
        let mut slot = self.0.lock().unwrap_or_else(|e| e.into_inner());
        slot.generation = slot.generation.wrapping_add(1);
        (slot.generation, slot.verified.take())
    }

    pub(crate) fn take(&self) -> Option<Verified> {
        self.reset().1
    }

    pub(crate) fn verify(&self, path: &Path) -> Result<VerifyInfo, AppError> {
        self.verify_with(path, verify_package)
    }

    fn verify_with(
        &self,
        path: &Path,
        verify: impl FnOnce(&Path) -> Result<VerifyInfo, AppError>,
    ) -> Result<VerifyInfo, AppError> {
        let generation = self.reset().0;
        let locks = Locks::acquire(path);
        let info = verify(path)?;
        if let Some(locks) = locks.filter(|l| l.matches(path, info.size)) {
            let mut slot = self.0.lock().unwrap_or_else(|e| e.into_inner());
            if slot.generation != generation {
                return Ok(info);
            }
            slot.verified = Some(Verified {
                locks,
                info: info.clone(),
                when: Instant::now(),
            });
            drop(slot);
            let pending = Arc::downgrade(&self.0);
            // A user can leave the verification page open indefinitely.
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(LIFETIME).await;
                if let Some(pending) = pending.upgrade() {
                    let mut slot = pending.lock().unwrap_or_else(|e| e.into_inner());
                    if slot.generation == generation {
                        slot.verified = None;
                    }
                }
            });
        }
        Ok(info)
    }
}

// Expiration applies to an unclaimed result only. Once claimed, keep the
// guard alive until registration returns, even if the system query is slow.
pub(crate) fn for_deployment(
    path: &Path,
    pending: Option<Verified>,
) -> Result<(VerifyInfo, Option<Verified>), AppError> {
    if let Some(held) = pending.filter(|v| v.when.elapsed() < LIFETIME && v.matches(path)) {
        return Ok((held.info.clone(), Some(held)));
    }
    verify_package(path).map(|info| (info, None))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn valid_fixture(file: &Path) -> Result<VerifyInfo, AppError> {
        Ok(VerifyInfo {
            signature: "Valid".into(),
            publisher: "test".into(),
            issuer: "test".into(),
            identity: "test".into(),
            version: "2.0.0.0".into(),
            size: fs::metadata(file).unwrap().len(),
        })
    }

    #[test]
    fn cancellation_during_verification_cannot_restore_a_pending_lock() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.msix");
        fs::write(&path, b"data").unwrap();
        let pending = Pending::default();
        pending
            .verify_with(&path, |file| {
                // A cache clear or directory change raced a slow signature query.
                assert!(pending.take().is_none());
                valid_fixture(file)
            })
            .unwrap();
        assert!(pending.take().is_none());
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn only_a_live_matching_verification_can_be_claimed_once() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("test.msix");
        fs::write(&file, b"data").unwrap();
        let pending = Pending::default();
        pending.verify_with(&file, valid_fixture).unwrap();
        let (_, guard) = for_deployment(&file, pending.take()).unwrap();
        assert!(guard.is_some() && pending.take().is_none());
        assert!(fs::remove_file(&file).is_err());
        drop(guard);
        pending.verify_with(&file, valid_fixture).unwrap();
        let mut stale = pending.take().unwrap();
        stale.when -= LIFETIME;
        assert!(matches!(for_deployment(&file, Some(stale)), Err(e) if e.code=="BAD_PACKAGE"));
        pending.verify_with(&file, valid_fixture).unwrap();
        drop(pending.take());
        fs::write(&file, b"evil").unwrap();
        assert!(matches!(for_deployment(&file, pending.take()), Err(e) if e.code=="BAD_PACKAGE"));
    }

    #[test]
    fn held_package_and_checksum_deny_writes_deletion_rename_and_replacement() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("test.msix");
        let checksum = file.with_extension("sha256");
        let other = dir.path().join("replacement");
        for p in [&file, &checksum, &other] {
            fs::write(p, b"data").unwrap();
        }
        let locks = Locks::acquire(&file).unwrap();
        assert!(locks.matches(&file, 4));
        assert!(!locks.matches(&file, 5));
        assert!(!locks.matches(&other, 4));
        for p in [&file, &checksum] {
            assert!(fs::write(p, b"evil").is_err());
            assert!(fs::remove_file(p).is_err());
            assert!(fs::rename(p, dir.path().join("moved")).is_err());
            assert!(fs::rename(&other, p).is_err());
        }
        drop(locks);
        fs::rename(&other, &file).unwrap();
        assert_eq!(verify_package(&file).unwrap_err().code, "BAD_PACKAGE");
        fs::remove_file(&checksum).unwrap();
        fs::remove_file(&file).unwrap();
    }

    #[test]
    fn new_checksum_invalidates_a_cdn_handoff_and_failed_verification_unlocks() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.msix");
        fs::write(&path, b"data").unwrap();
        let locks = Locks::acquire(&path).unwrap();
        assert!(locks.matches(&path, 4));
        fs::write(path.with_extension("sha256"), b"anything").unwrap();
        assert!(!locks.matches(&path, 4));
        drop(locks);
        let pending = Pending::default();
        assert!(pending.verify(&path).is_err());
        assert!(pending.take().is_none());
        fs::remove_file(&path).unwrap();
    }
}
