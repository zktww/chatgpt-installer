//! A single download lease and cache policy for the GUI, CLI and scheduled updates.
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use tauri::{AppHandle, Manager};

use crate::cmds::push_log;
use crate::download::{self, DownloadInfo, DownloadState};
use crate::errors::AppError;
use crate::maintenance::cache_file_size;
use crate::store::ProbeMode;

pub(crate) fn complete_cache_size(dest: &Path) -> Result<Option<u64>, AppError> {
    let complete = cache_file_size(dest)?.filter(|&len| len > 0);
    cache_file_size(&dest.with_extension("etag"))?;
    cache_file_size(&dest.with_extension("sha256"))?;
    Ok(complete)
}

// Without a confirmed fallback version, an older package cannot finish a pending job.
pub(crate) fn reusable_cache_size(dest: &Path) -> Result<Option<u64>, AppError> {
    let complete = complete_cache_size(dest)?;
    if cache_file_size(&dest.with_extension("part"))?.is_some() {
        return Ok(None);
    }
    Ok(complete)
}

fn prepare_cache(dest: &Path, stale: impl FnOnce() -> bool) -> Result<Option<u64>, AppError> {
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| {
            AppError::new(
                "IO_ERROR",
                crate::i18n::pick("无法创建下载目录", "Cannot create download folder"),
                e.to_string(),
            )
        })?;
    }
    // Neither reuse nor write through pre-existing links or non-file entries.
    let complete = reusable_cache_size(dest)?;
    if complete.is_some() && !stale() {
        return Ok(complete);
    }
    for path in [
        dest.with_extension("part.etag"),
        download::segments_meta_path(dest),
    ] {
        cache_file_size(&path)?;
    }
    Ok(None)
}

pub struct Transfer {
    app: AppHandle,
    arch: &'static str,
    url: String,
    dest: PathBuf,
    source: crate::store::PackageSource,
    probe_mode: ProbeMode,
    cached: Option<u64>,
}

impl Drop for Transfer {
    fn drop(&mut self) {
        self.app
            .state::<DownloadState>()
            .running
            .store(false, Ordering::SeqCst);
    }
}

impl Transfer {
    pub fn prepare(app: &AppHandle) -> Result<Self, AppError> {
        Self::for_arch(app, crate::sys::native_arch())
    }

    pub fn for_arch(app: &AppHandle, arch: &str) -> Result<Self, AppError> {
        Self::prepare_with_mode(app, arch, ProbeMode::Complete)
    }

    pub(crate) fn prepare_with_mode(
        app: &AppHandle,
        arch: &str,
        probe_mode: ProbeMode,
    ) -> Result<Self, AppError> {
        let norm_arch = crate::maintenance::architecture(Some(arch))?;
        let (url, dest) = download::target_for(app, norm_arch)?;
        let state = app.state::<DownloadState>();
        if state.running.swap(true, Ordering::SeqCst) {
            return Err(AppError::busy());
        }
        let mut job = Self {
            app: app.clone(),
            arch: norm_arch,
            url,
            dest,
            probe_mode,
            source: crate::store::PackageSource::OpenAi,
            cached: None,
        };
        state.cancel.store(false, Ordering::SeqCst);
        state.paused.store(false, Ordering::SeqCst);
        // The GUI can only pause once this returns. Defer its freshness check
        // to the interruptible source selection, using the same report for both.
        // CLI disk budgeting still needs the confirmed size up front.
        job.cached = prepare_cache(&job.dest, || {
            probe_mode == ProbeMode::Interactive
                || download::is_local_stale_for_arch(job.arch, &job.dest, probe_mode)
        })?;
        if download::selected_store_entry(job.arch, &job.dest).is_some() {
            job.source = crate::store::PackageSource::Store;
        }
        push_log(
            app,
            &format!(
                "[download] {} source={} cached={:?}",
                job.dest.display(),
                job.source.label(),
                job.cached
            ),
        );
        Ok(job)
    }

    pub fn info(&self) -> DownloadInfo {
        DownloadInfo {
            url: self.url.clone(),
            dest: self.dest.to_string_lossy().into_owned(),
            source: self.source.id(),
            source_label: self.source.label(),
            resumed_from: self
                .cached
                .unwrap_or_else(|| download::resumed_bytes(&self.dest)),
            total: self.cached.unwrap_or(0),
            complete: self.cached.is_some(),
        }
    }

    pub fn finish(
        self,
        exact_version: Option<&str>,
        scope: crate::deployment::Scope,
    ) -> Result<u64, AppError> {
        match self.cached {
            Some(total) => {
                if let Some(expected) = exact_version {
                    let manifest = crate::verify::read_manifest(&self.dest)?;
                    crate::deployment::verify_upgrade_target(&manifest.version, Some(expected))?;
                }
                Ok(total)
            }
            None => download::run_download_for_arch(
                &self.app,
                self.arch,
                &self.url,
                &self.dest,
                exact_version,
                scope,
                self.probe_mode,
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn cache_check_skips_empty_files_and_keeps_older_bytes_while_resuming() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("cache/ChatGPT-x64.msix");
        let no_probe = || panic!("nothing to compare");
        assert_eq!(prepare_cache(&dest, no_probe).unwrap(), None);
        fs::write(&dest, []).unwrap();
        assert_eq!(prepare_cache(&dest, no_probe).unwrap(), None);
        fs::write(&dest, b"old").unwrap();
        assert_eq!(prepare_cache(&dest, || false).unwrap(), Some(3));
        assert_eq!(prepare_cache(&dest, || true).unwrap(), None);
        fs::write(dest.with_extension("part"), b"new bytes").unwrap();
        assert_eq!(reusable_cache_size(&dest).unwrap(), None);
        assert_eq!(prepare_cache(&dest, no_probe).unwrap(), None);
        assert_eq!(fs::read(&dest).unwrap(), b"old");
        assert_eq!(download::resumed_bytes(&dest), 9);
    }

    #[test]
    fn refuses_non_file_checkpoint_before_writing_cache() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("ChatGPT-x64.msix");
        fs::create_dir(dest.with_extension("part.etag")).unwrap();
        assert_eq!(prepare_cache(&dest, || false).unwrap_err().code, "BAD_PATH");
        fs::write(&dest, b"retained").unwrap();
        assert_eq!(prepare_cache(&dest, || false).unwrap(), Some(8));
        assert_eq!(prepare_cache(&dest, || true).unwrap_err().code, "BAD_PATH");
        assert_eq!(fs::read(&dest).unwrap(), b"retained");
    }

    #[cfg(unix)]
    #[test]
    fn rejects_a_symlink_to_an_external_package() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("ChatGPT-x64.msix");
        let external = dir.path().join("external.msix");
        fs::write(&external, b"user data").unwrap();
        std::os::unix::fs::symlink(&external, dest.with_extension("part")).unwrap();
        assert_eq!(prepare_cache(&dest, || false).unwrap_err().code, "BAD_PATH");
        assert_eq!(fs::read(&external).unwrap(), b"user data");
    }
}
