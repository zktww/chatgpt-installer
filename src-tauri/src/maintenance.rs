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

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Pending {
    pub arch: String,
    pub mode: String,
    pub phase: String,
    pub directory: PathBuf,
    pub time: u64,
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
    let job: Pending =
        serde_json::from_value(settings::read_settings(app)["pending"].clone()).ok()?;
    let arch = architecture(Some(&job.arch)).ok()?;
    if job.directory != cmds::pkg_dir(app).ok()?
        || !matches!(job.phase.as_str(), "download" | "verify" | "install")
        || !matches!(job.mode.as_str(), "guided" | "quick" | "download")
        || (job.mode != "download" && arch != architecture(None).ok()?)
    {
        return None;
    }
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

fn append_event(v: &mut Value, entry: Value) {
    let mut list = vec![entry.clone()];
    if let Some(prev) = v["history"].as_array() {
        list.extend(prev.iter().take(29).cloned());
    }
    v["history"] = Value::Array(list);
    if entry["source"] == "scheduled" || entry["source"] == "check" {
        v["last_check"] = entry["time"].clone();
    }
    if entry["status"] == "installed" {
        v["last_install"] = entry["time"].clone();
    }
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
        crate::cdn::cached_version(msix_url_for_arch(arch)?)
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
        "directory":dir,"limit":limit(app),"history":v["history"].as_array().cloned().unwrap_or_default(),
        "last_check":v["last_check"],"last_install":v["last_install"],"pending":pending(app),
        "suggestion":crate::diagnostics::recommend(&dir)}),
    )
}

pub fn limit(app: &AppHandle) -> u64 {
    settings::read_settings(app)["limit_mib"]
        .as_u64()
        .unwrap_or_default()
        .min(1024)
}

fn remove_if_file(path: &Path) -> Result<(), AppError> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_file() => fs::remove_file(path).map_err(io),
        Ok(_) => Err(AppError::new(
            "BAD_PATH",
            pick(
                "只能清理普通缓存文件",
                "Only regular cache files may be removed",
            ),
            "",
        )),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(io(e)),
    }
}
pub(crate) fn clean(dir: &Path, arch: &str, parts: bool) -> Result<(), AppError> {
    let dest = dir.join(msix_filename_for_arch(architecture(Some(arch))?).unwrap());
    let paths = if parts {
        vec![
            dest.with_extension("part"),
            dest.with_extension("part.etag"),
            download::segments_meta_path(&dest),
        ]
    } else {
        vec![dest.with_extension("etag"), dest]
    };
    for p in paths {
        remove_if_file(&p)?;
    }
    Ok(())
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
    let dir = cmds::pkg_dir(app)?;
    let file =
        msix_filename_for_arch(arch).ok_or_else(|| AppError::new("BAD_ARCH", "x64 / arm64", ""))?;
    let tmp = tempfile::Builder::new()
        .prefix(".offline-")
        .tempdir_in(&dir)
        .map_err(io)?;
    let msix = tmp.path().join(file);
    fs::copy(dir.join(file), &msix).map_err(io)?;
    let verified = verify::verify_for_arch(&msix, arch)?;
    let license = tmp.path().join(crate::install::LICENSE_FILE);
    download::download_license(LICENSE_URL, &license)?;
    let sums = format!(
        "{}  {file}\n{}  {}\n",
        sha256(&msix)?,
        sha256(&license)?,
        crate::install::LICENSE_FILE
    );
    fs::write(tmp.path().join("SHA256SUMS.txt"), sums).map_err(io)?;
    fs::write(tmp.path().join("README.txt"),format!(
        "ChatGPT {} ({arch})\r\n在目标电脑上用安装助手打开 {file}。请将授权文件保留在同一目录。\r\nOpen {file} with the installer on the target PC. Keep the license beside the package. Windows checks license applicability during provisioning.\r\n",verified.version)).map_err(io)?;
    let out = dir.join(format!(
        "ChatGPT-offline-{arch}-{}-{}",
        now(),
        std::process::id()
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
                clean(&dir, arch, action == "clean-part")?;
                if pending(&app).is_some_and(|p| p.arch == arch) {
                    clear_pending(&app)?;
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
