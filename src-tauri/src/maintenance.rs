//! Local task journal, cache inventory, verified export and update history.
use crate::constants::*;
use crate::errors::AppError;
use crate::i18n::pick;
use crate::{cmds, download, settings, sys, verify};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::AppHandle;

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
pub fn io(e: std::io::Error) -> AppError {
    AppError::new(
        "IO_ERROR",
        pick("文件操作失败", "File operation failed"),
        e.to_string(),
    )
}
pub fn architecture(raw: Option<&str>) -> Result<&'static str, AppError> {
    match raw.unwrap_or_else(|| sys::native_arch()) {
        "x64" | "x86_64" => Ok("x64"),
        "arm64" | "aarch64" => Ok("arm64"),
        _ => Err(AppError::new(
            "BAD_ARCH",
            pick("不支持的架构", "Unsupported architecture"),
            "x64 / arm64",
        )),
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Pending {
    pub arch: String,
    pub mode: String,
    pub phase: String,
    pub directory: PathBuf,
    pub time: u64,
}

impl Pending {
    pub fn is_native(&self) -> bool {
        architecture(None).is_ok_and(|arch| self.arch == arch)
    }

    pub fn is_recent(&self, now: u64) -> bool {
        const GRACE_SECS: u64 = 24 * 60 * 60;
        now.checked_sub(self.time)
            .is_some_and(|age| age < GRACE_SECS)
    }

    pub(crate) fn clear_if_matches(&self, settings: &mut Value) {
        if pending_from(settings, &self.directory).as_ref() == Some(self) {
            settings["pending"] = Value::Null;
        }
    }
}

pub fn clear_matching_pending(app: &AppHandle, job: &Pending) -> Result<(), AppError> {
    settings::update_settings(app, |v| job.clear_if_matches(v))
}

pub fn remember(app: &AppHandle, arch: &str, mode: &str, phase: &str) {
    if let Ok(directory) = cmds::pkg_dir(app) {
        let entry = Pending {
            arch: arch.into(),
            mode: mode.into(),
            phase: phase.into(),
            directory,
            time: now(),
        };
        let _ = settings::update_settings(app, |v| v["pending"] = json!(entry));
    }
}
pub fn pending(app: &AppHandle) -> Option<Pending> {
    pending_in(app, &settings::read_settings(app))
}

pub(crate) fn pending_in(app: &AppHandle, v: &Value) -> Option<Pending> {
    if v["pending"].is_null() {
        return None;
    }
    pending_from(v, &cmds::pkg_dir(app).ok()?)
}

fn pending_from(v: &Value, dir: &Path) -> Option<Pending> {
    let mut job: Pending = serde_json::from_value(v["pending"].clone()).ok()?;
    let arch = architecture(Some(&job.arch)).ok()?;
    if job.directory != dir
        || !matches!(job.phase.as_str(), "download" | "verify" | "install")
        || !matches!(job.mode.as_str(), "guided" | "quick" | "download")
        || (job.mode == "download" && job.phase == "install")
        || (job.mode != "download" && arch != architecture(None).ok()?)
    {
        return None;
    }
    job.arch = arch.into();
    Some(job)
}
pub fn clear_pending(app: &AppHandle) -> Result<(), AppError> {
    settings::update_settings(app, |v| v["pending"] = Value::Null)
}

pub fn record(
    app: &AppHandle,
    source: &str,
    status: &str,
    version: Option<&str>,
    code: Option<&str>,
) {
    let entry = json!({"source":source,"status":status,"version":version,"code":code,"time":now()});
    let _ = settings::update_settings(app, |v| append_event(v, entry));
}

// Skip malformed rows individually. A null entry or an object in place of a
// version must not prevent the desktop UI from showing the remaining history.
fn history(v: &Value) -> impl Iterator<Item = &Value> {
    v["history"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|entry| {
            entry["source"].is_string()
                && entry["status"].is_string()
                && entry["time"].is_u64()
                && ["code", "version"]
                    .iter()
                    .all(|key| entry[key].is_null() || entry[key].is_string())
        })
        .take(30)
}

fn append_event(v: &mut Value, entry: Value) {
    let mut list = vec![entry.clone()];
    list.extend(history(v).take(29).cloned());
    v["history"] = Value::Array(list);
    if entry["source"] == "scheduled" || entry["source"] == "check" {
        v["last_check"] = entry["time"].clone();
    }
    if entry["status"] == "installed" {
        v["last_install"] = entry["time"].clone();
        v["last_scope"] = json!("user");
    } else if entry["status"] == "provisioned" {
        v["last_provision"] = entry["time"].clone();
        v["last_scope"] = json!("machine");
    } else if entry["status"] == "failed" {
        v["last_failure"] = json!({"stage":entry["source"],"code":entry["code"]});
    }
}

// Only report known stages and short error identifiers, never a raw log or path.
pub(crate) fn diagnostics_history(v: &Value) -> Value {
    let failure = &v["last_failure"];
    let stage = failure["stage"].as_str().filter(|s| {
        matches!(
            *s,
            "check" | "scheduled" | "gui" | "cli" | "install" | "download" | "verify" | "uninstall"
        )
    });
    let code = failure["code"].as_str().filter(|s| {
        !s.is_empty()
            && s.len() <= 48
            && s.bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_' || b == b'x')
    });
    let scope = v["last_scope"]
        .as_str()
        .filter(|s| matches!(*s, "machine" | "user"));
    json!({"last_scope":scope,"last_failure":stage.zip(code).map(|(stage,code)|json!({"stage":stage,"code":code}))})
}

fn regular(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_file())
}
fn inventory(dir: &Path, arch: &str) -> Value {
    let file = msix_filename_for_arch(arch).unwrap();
    let path = dir.join(file);
    let size = |p: &Path| {
        fs::symlink_metadata(p)
            .ok()
            .filter(|m| m.is_file())
            .map_or(0, |m| m.len())
    };
    let bytes = size(&path);
    let partial = size(&path.with_extension("part"));
    let version = if bytes > 0 {
        verify::read_manifest_identity(&path).ok().map(|(_, v)| v)
    } else {
        None
    };
    let saved = if partial > 0 {
        download::resumed_bytes(&path).min(partial)
    } else {
        0
    };
    let stale = version.as_ref().and_then(|v| {
        crate::store::cached_best_version(arch)
            .and_then(|remote| download::cmp_versions(&remote, v))
            .map(|o| o.is_gt())
    });
    json!({"file":file,"arch":arch,"bytes":bytes,"version":version,"partial":partial,"saved":saved,"stale":stale})
}

pub fn overview(app: &AppHandle) -> Result<Value, AppError> {
    let dir = cmds::pkg_dir(app)?;
    let v = settings::read_settings(app);
    Ok(
        json!({"entries":[inventory(&dir,"x64"),inventory(&dir,"arm64")],
        "directory":dir,"limit":limit_from(&v),"history":history(&v).collect::<Vec<_>>(),
        "last_check":v["last_check"].as_u64(),"last_install":v["last_install"].as_u64(),"last_provision":v["last_provision"].as_u64(),"pending":pending_from(&v, &dir),
        "suggestion":crate::diagnostics::recommend(&dir)}),
    )
}

pub fn limit(app: &AppHandle) -> u64 {
    limit_from(&settings::read_settings(app))
}

fn limit_from(v: &Value) -> u64 {
    v["limit_mib"].as_u64().unwrap_or_default().min(1024)
}

pub(crate) fn cache_file_size(path: &Path) -> Result<Option<u64>, AppError> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_file() => Ok(Some(m.len())),
        Ok(_) => Err(AppError::new(
            "BAD_PATH",
            pick(
                "只能操作普通缓存文件",
                "Only regular cache files may be used",
            ),
            "",
        )),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(io(e)),
    }
}
pub(crate) fn clean(dir: &Path, arch: &str, parts: bool) -> Result<(), AppError> {
    let dest = dir.join(msix_filename_for_arch(architecture(Some(arch))?).unwrap());
    if parts {
        return clean_partial(&dest);
    }
    clean_files([
        dest.clone(),
        dest.with_extension("etag"),
        dest.with_extension("sha256"),
    ])
}

pub(crate) fn clean_partial(dest: &Path) -> Result<(), AppError> {
    clean_files([
        dest.with_extension("part"),
        dest.with_extension("part.etag"),
        download::segments_meta_path(dest),
    ])
}

fn clean_files(paths: [PathBuf; 3]) -> Result<(), AppError> {
    // Validate the entire group before removing bytes or their metadata.
    for p in &paths {
        cache_file_size(p)?;
    }
    for p in paths {
        match fs::remove_file(&p) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(io(e)),
        }
    }
    Ok(())
}

// A stale complete package and a newer partial download can coexist. Clearing
// one must not dismiss a task for the other, or a task in another directory.
fn clears_task(job: &Pending, arch: &str, parts: bool, had_partial: bool) -> bool {
    job.arch == arch && parts == (job.phase == "download" && had_partial)
}

pub fn sha256(path: &Path) -> Result<String, AppError> {
    let mut hash = Sha256::new();
    let mut reader = fs::File::open(path).map_err(io)?;
    let mut buf = [0u8; 65536];
    loop {
        use std::io::Read;
        let n = reader.read(&mut buf).map_err(io)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    use std::fmt::Write;
    let mut hex = String::with_capacity(64);
    for byte in hash.finalize() {
        let _ = write!(hex, "{byte:02x}");
    }
    Ok(hex)
}

// Stage in a unique directory and publish only after verifying the exported copy.
pub fn export(app: &AppHandle, arch: &str) -> Result<Value, AppError> {
    export_bundle(
        &cmds::pkg_dir(app)?,
        arch,
        verify::verify_for_arch,
        |path| download::download_license(LICENSE_URL, path),
    )
}

fn export_bundle(
    dir: &Path,
    arch: &str,
    verify_copy: impl FnOnce(&Path, &str) -> Result<verify::VerifyInfo, AppError>,
    get_license: impl FnOnce(&Path) -> Result<(), AppError>,
) -> Result<Value, AppError> {
    let file =
        msix_filename_for_arch(arch).ok_or_else(|| AppError::new("BAD_ARCH", "x64 / arm64", ""))?;
    let source = dir.join(file);
    cache_file_size(&source)?.ok_or_else(|| io(std::io::ErrorKind::NotFound.into()))?;
    let tmp = tempfile::Builder::new()
        .prefix(".offline-")
        .tempdir_in(dir)
        .map_err(io)?;
    let msix = tmp.path().join(file);
    fs::copy(&source, &msix).map_err(io)?;
    if source.with_extension("sha256").is_file() {
        fs::copy(
            source.with_extension("sha256"),
            msix.with_extension("sha256"),
        )
        .map_err(io)?;
    }
    let verified = verify_copy(&msix, arch)?;
    let _ = fs::remove_file(msix.with_extension("sha256"));
    let license = tmp.path().join(crate::install::LICENSE_FILE);
    get_license(&license)?;
    let sums = format!(
        "{}  {file}\n{}  {}\n",
        sha256(&msix)?,
        sha256(&license)?,
        crate::install::LICENSE_FILE
    );
    fs::write(tmp.path().join("SHA256SUMS.txt"), sums).map_err(io)?;
    fs::write(tmp.path().join("README.txt"),format!(
        "ChatGPT {} ({arch})\r\n在目标电脑上用安装助手打开 {file}。请将授权文件保留在同一目录。\r\nOpen {file} with the installer on the target PC. Keep the license beside the package. Windows checks license applicability during provisioning.\r\n",verified.version)).map_err(io)?;
    // Retain the random suffix to avoid collisions during rapid repeat exports.
    let suffix = tmp.path().file_name().unwrap().to_string_lossy();
    let out = dir.join(format!(
        "ChatGPT-offline-{arch}-{}-{}",
        now(),
        suffix.trim_start_matches(".offline-")
    ));
    if out.exists() {
        return Err(io(std::io::ErrorKind::AlreadyExists.into()));
    }
    fs::rename(tmp.path(), &out).map_err(io)?;
    Ok(json!({"path":out,"verified":verified}))
}
pub(crate) fn valid_license_xml(raw: &[u8]) -> bool {
    use quick_xml::events::Event;
    let mut reader = quick_xml::Reader::from_reader(raw);
    let mut root = false;
    let mut depth = 0usize;
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                if depth == 0 {
                    if root || e.local_name().as_ref() != "License" {
                        return false;
                    }
                    root = true;
                }
                depth += 1;
            }
            Ok(Event::End(_)) if depth > 0 => depth -= 1,
            Ok(Event::Empty(_) | Event::CData(_) | Event::GeneralRef(_)) if depth == 0 => {
                return false
            }
            Ok(Event::Text(t)) if depth == 0 && !t.as_ref().trim().is_empty() => return false,
            Ok(Event::Eof) => return root && depth == 0,
            Err(_) | Ok(Event::DocType(_)) => return false,
            _ => {}
        }
    }
}

#[tauri::command]
pub async fn tools_action(
    app: AppHandle,
    action: String,
    arch: Option<String>,
    value: Option<u64>,
) -> Result<Value, AppError> {
    cmds::blocking(move || {
        let arch = architecture(arch.as_deref())?;
        let dir = cmds::pkg_dir(&app)?;
        let file = dir.join(msix_filename_for_arch(arch).unwrap());
        match action.as_str() {
            "overview" => return overview(&app),
            "diagnose" => return crate::diagnostics::report(&app),
            "dismiss" => clear_pending(&app)?,
            "limit" if value.is_some_and(|n| n <= 1024) => {
                settings::update_settings(&app, |v| v["limit_mib"] = json!(value))?
            }
            "verify" if regular(&file) => {
                return verify::verify_for_arch(&file, arch).map(|v| json!(v))
            }
            "export" => {
                cmds::ensure_not_downloading(&app)?;
                return export(&app, arch);
            }
            "clean-part" | "clean-file" => {
                cmds::ensure_not_downloading(&app)?;
                if cmds::local_msix_override(&app).is_some()
                    || cmds::is_cross_account_elevation(&app)
                {
                    return Err(AppError::busy());
                }
                let parts = action == "clean-part";
                let had_partial = regular(&file.with_extension("part"));
                let task = pending_from(&settings::read_settings(&app), &dir)
                    .filter(|job| clears_task(job, arch, parts, had_partial));
                cmds::release_verification(&app);
                clean(&dir, arch, parts)?;
                if let Some(job) = task {
                    clear_matching_pending(&app, &job)?;
                }
            }
            _ => {
                return Err(AppError::new(
                    "BAD_ACTION",
                    pick(
                        "操作不可用，请刷新后重试",
                        "Action unavailable. Refresh and retry.",
                    ),
                    "",
                ))
            }
        }
        overview(&app)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_discards_only_malformed_entries() {
        let good = json!({"time":1, "source":"check","status":"current"});
        let mut v = json!({"history":[null, 123, good, {"time":1,"source":"check","status":"bad","version":[]}]});
        assert_eq!(history(&v).collect::<Vec<_>>(), vec![&good]);
        append_event(&mut v, json!({"time":2,"source":"gui","status":"failed"}));
        assert_eq!(v["history"].as_array().unwrap().len(), 2);
        assert_eq!(v["history"][1], good);
    }

    #[test]
    fn offline_exports_verify_staged_copy_and_publish_only_complete_bundles() {
        let dir = tempfile::tempdir().unwrap();
        let original = dir.path().join("ChatGPT-arm64.msix");
        fs::write(&original, b"fixture").unwrap();
        let verify = |path: &Path, arch: &str| {
            assert_ne!(path, original);
            assert_eq!(arch, "arm64");
            assert_eq!(fs::read(path).unwrap(), b"fixture");
            Ok(verify::VerifyInfo {
                signature: "Valid".into(),
                publisher: "fixture".into(),
                issuer: "fixture".into(),
                identity: "test".into(),
                version: "2".into(),
                size: 7,
            })
        };
        let reject = export_bundle(
            dir.path(),
            "arm64",
            |_, _| Err(AppError::new("BAD_PACKAGE", "", "")),
            |_| panic!("license must not be downloaded"),
        );
        assert_eq!(reject.unwrap_err().code, "BAD_PACKAGE");
        let failure = export_bundle(dir.path(), "arm64", verify, |_| {
            Err(AppError::network("test"))
        });
        assert_eq!(failure.unwrap_err().code, "NETWORK_ERROR");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
        for _ in 0..2 {
            let exported = export_bundle(dir.path(), "arm64", verify, |path| {
                fs::write(path, b"<License>fixture</License>").map_err(io)
            })
            .unwrap();
            let out = Path::new(exported["path"].as_str().unwrap());
            let manifest = fs::read_to_string(out.join("SHA256SUMS.txt")).unwrap();
            assert_eq!(manifest.lines().count(), 2);
            for name in ["ChatGPT-arm64.msix", "ChatGPT-License.xml"] {
                assert!(
                    manifest.contains(&format!("{}  {name}\n", sha256(&out.join(name)).unwrap()))
                );
            }
            assert!(out.join("README.txt").is_file());
        }
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 3);
        assert_eq!(fs::read(original).unwrap(), b"fixture");
    }

    #[test]
    fn only_recent_native_jobs_block_scheduled_updates() {
        let now = 100_000;
        let mut job = Pending {
            arch: architecture(None).unwrap().into(),
            mode: "guided".into(),
            phase: "verify".into(),
            directory: PathBuf::new(),
            time: now - 3600,
        };
        assert!(job.is_native() && job.is_recent(now));
        for time in [now - 24 * 3600, now - 25 * 3600, now + 1] {
            job.time = time;
            assert!(!job.is_recent(now));
        }
        job.arch = if job.arch == "x64" { "arm64" } else { "x64" }.into();
        assert!(!job.is_native());
    }

    #[test]
    fn recovery_validates_mode_arch_and_directory() {
        let dir = tempfile::tempdir().unwrap();
        let other = if architecture(None).unwrap() == "x64" {
            "arm64"
        } else {
            "x64"
        };
        let alias = if other == "arm64" {
            "aarch64"
        } else {
            "x86_64"
        };
        let mut v = json!({"pending":{"time":42,"directory":dir.path(),"mode":"download","arch":alias,"phase":"verify"}});
        let read = |entry: &Value| pending_from(entry, dir.path());
        assert_eq!(read(&v).unwrap().arch, other);
        assert!(pending_from(&v, &dir.path().join("changed")).is_none());
        v["pending"]["phase"] = json!("install");
        assert!(read(&v).is_none());
        v["pending"]["mode"] = json!("guided");
        assert!(read(&v).is_none());
        v["pending"]["arch"] = json!(architecture(None).unwrap());
        assert!(read(&v).is_some());
        for (key, invalid) in [("arch", "x86"), ("mode", "unknown"), ("phase", "delete")] {
            let mut bad = v.clone();
            bad["pending"][key] = json!(invalid);
            assert!(read(&bad).is_none());
        }
        assert!(read(&json!({"pending":null})).is_none());
    }

    #[test]
    fn cleanup_keeps_recovery_for_the_other_artifact() {
        let mut job = Pending {
            arch: "x64".into(),
            mode: "guided".into(),
            phase: "download".into(),
            directory: PathBuf::new(),
            time: 0,
        };
        assert!(clears_task(&job, "x64", true, true));
        assert!(!clears_task(&job, "arm64", true, true));
        assert!(!clears_task(&job, "x64", false, true));
        assert!(clears_task(&job, "x64", false, false));
        for phase in ["verify", "install"] {
            job.phase = phase.into();
            assert!(!clears_task(&job, "x64", true, true));
            assert!(clears_task(&job, "x64", false, true));
        }
    }

    #[test]
    fn inventory_distinguishes_reservation_from_reusable_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("ChatGPT-arm64.msix");
        fs::write(&file, b"bad").unwrap();
        fs::write(file.with_extension("part"), [0; 128]).unwrap();
        fs::write(download::segments_meta_path(&file), b"invalid").unwrap();
        let data = inventory(dir.path(), "arm64");
        assert_eq!(data["partial"], 128);
        assert_eq!(data["bytes"], 3);
        assert_eq!(data["saved"], 0);
        assert!(data["version"].is_null());
        assert!(data["stale"].is_null());
        assert_eq!(limit_from(&json!({"limit_mib":2000})), 1024);
        assert_eq!(limit_from(&json!({"limit_mib":-1})), 0);
    }

    #[test]
    fn cleanup_rejects_non_file_metadata_before_removing_a_package() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("ChatGPT-x64.msix");
        fs::write(&file, b"keep").unwrap();
        fs::create_dir(file.with_extension("etag")).unwrap();
        assert_eq!(
            clean(dir.path(), "x64", false).unwrap_err().code,
            "BAD_PATH"
        );
        assert_eq!(fs::read(&file).unwrap(), b"keep");
        clean(dir.path(), "arm64", true).unwrap();
    }
    #[test]
    fn history_keeps_newest_30_and_preserves_last_success() {
        let mut v = json!({"unrelated":true});
        append_event(
            &mut v,
            json!({"source":"install","status":"installed","time":1}),
        );
        for i in 2..=33 {
            append_event(
                &mut v,
                json!({"source":"scheduled","status":"failed","time":i}),
            );
        }
        assert_eq!(v["history"].as_array().unwrap().len(), 30);
        assert_eq!(v["history"][0]["time"], 33);
        assert_eq!(v["history"][29]["time"], 4);
        assert_eq!(v["last_check"], 33);
        assert_eq!(v["last_install"], 1);
        assert_eq!(v["unrelated"], true);
    }
    #[test]
    fn provisioning_does_not_overwrite_personal_install_history() {
        let mut v = json!({"last_install":1});
        append_event(
            &mut v,
            json!({"source":"install","status":"provisioned","time":2}),
        );
        append_event(
            &mut v,
            json!({"source":"verify","status":"failed","code":"BAD_SIGNATURE","time":3}),
        );
        assert_eq!(v["last_install"], 1);
        assert_eq!(v["last_provision"], 2);
        assert_eq!(
            diagnostics_history(&v),
            json!({"last_scope":"machine","last_failure":{"stage":"verify","code":"BAD_SIGNATURE"}})
        );
        v["last_failure"]["code"] = json!("private/path");
        assert!(diagnostics_history(&v)["last_failure"].is_null());
    }
    #[test]
    fn cleanup_is_scoped_to_arch_and_kind() {
        let d = tempfile::tempdir().unwrap();
        let files = [
            "ChatGPT-x64.msix",
            "ChatGPT-x64.part",
            "ChatGPT-arm64.msix",
            "ChatGPT-License.xml",
            "Other.msix",
        ];
        for file in files {
            fs::write(d.path().join(file), b"abc").unwrap();
        }
        clean(d.path(), "x64", true).unwrap();
        assert!(!d.path().join(files[1]).exists());
        assert!(clean(d.path(), "../Other", false).is_err());
        for file in [files[0], files[2], files[3], files[4]] {
            assert!(d.path().join(file).exists());
        }
        assert_eq!(
            sha256(&d.path().join(files[0])).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
    #[test]
    fn rejects_truncated_or_html_license() {
        use super::valid_license_xml as valid_xml;
        assert!(valid_xml(
            br#"<ms:License xmlns:ms="urn:example"><ms:Data/></ms:License>"#
        ));
        assert!(!valid_xml(b"<NotALicense>no</NotALicense>"));
        assert!(valid_xml(b"<License><Data/></License>"));
        assert!(!valid_xml(b"<License>"));
        assert!(!valid_xml(b"<License>abc</License><extra/>"));
        assert!(!valid_xml(b"<!DOCTYPE License><License>x</License>"));
        assert!(!valid_xml(b"<html>error</html>"));
    }
}
