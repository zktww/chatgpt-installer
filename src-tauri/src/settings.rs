//! 用户设置：下载目录、自动更新、语言偏好与安装包保留策略。
//!
//! 设置文件（settings.json）固定放在默认应用数据目录，
//! 不跟随自定义目录走，避免“搬家后找不到设置”。

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use tauri::{AppHandle, Manager};

use crate::errors::AppError;
use crate::i18n::pick;

pub(crate) fn default_data_dir(app: &AppHandle) -> Result<PathBuf, AppError> {
    let dir = app.path().app_local_data_dir().map_err(|e| {
        AppError::new(
            "IO_ERROR",
            pick("无法确定数据目录", "Unable to locate app data directory"),
            e.to_string(),
        )
    })?;
    // 跨用户提权时（--data-dir 透传），设置与安装记录写回原用户的 AppData，
    // 而不是提权用的管理员账号的 AppData，否则"检查更新"会对不上记录
    let dir = match crate::cmds::data_dir_override(app) {
        Some(orig) => match dir.file_name() {
            Some(leaf) => orig.join(leaf),
            None => orig,
        },
        None => dir,
    };
    std::fs::create_dir_all(&dir).map_err(|e| {
        AppError::new(
            "IO_ERROR",
            pick("无法创建数据目录", "Unable to create app data directory"),
            e.to_string(),
        )
    })?;
    Ok(dir)
}

fn settings_file(app: &AppHandle) -> Result<PathBuf, AppError> {
    Ok(default_data_dir(app)?.join("settings.json"))
}

fn read_file(file: &Path, preserve_invalid: bool) -> io::Result<serde_json::Value> {
    let bytes = match fs::read(file) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(serde_json::json!({})),
        Err(e) => return Err(e),
    };
    if let Ok(v @ serde_json::Value::Object(_)) = serde_json::from_slice(&bytes) {
        return Ok(v);
    }
    // A normal read never changes the file. Before replacing malformed JSON,
    // preserve its exact bytes for manual recovery, including invalid UTF-8.
    if preserve_invalid {
        let mut backup = tempfile::Builder::new()
            .prefix("settings-invalid-")
            .suffix(".bak")
            .tempfile_in(file.parent().unwrap())?;
        backup.write_all(&bytes)?;
        backup.as_file().sync_all()?;
        backup.keep()?;
    }
    Ok(serde_json::json!({}))
}

/// 读取整个 settings.json；不存在或解析失败返回空对象。
pub(crate) fn read_settings(app: &AppHandle) -> serde_json::Value {
    settings_file(app)
        .ok()
        .and_then(|file| read_file(&file, false).ok())
        .unwrap_or_else(|| serde_json::json!({}))
}

fn update_file(file: &Path, update: impl FnOnce(&mut serde_json::Value)) -> io::Result<()> {
    // Lock a stable sibling, not the JSON file replaced by persist(). Each
    // process opens its own handle, so GUI, CLI and scheduled writes serialize.
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(file.with_extension("lock"))?;
    lock.lock()?;
    let mut v = read_file(file, true)?;
    update(&mut v);
    let mut temp = tempfile::NamedTempFile::new_in(file.parent().unwrap())?;
    serde_json::to_writer_pretty(&mut temp, &v)?;
    temp.as_file().sync_all()?;
    temp.persist(file)?;
    Ok(())
}

pub(crate) fn update_settings(
    app: &AppHandle,
    update: impl FnOnce(&mut serde_json::Value),
) -> Result<(), AppError> {
    update_file(&settings_file(app)?, update).map_err(|e| {
        AppError::new(
            "IO_ERROR",
            pick("无法保存设置", "Unable to save settings"),
            e.to_string(),
        )
    })
}

/// 读取用户自定义的下载目录；未设置或目录已不存在时返回 None（调用方回退默认）。
pub fn load_custom_dir(app: &AppHandle) -> Option<PathBuf> {
    custom_dir_from(&read_settings(app))
}

fn custom_dir_from(v: &serde_json::Value) -> Option<PathBuf> {
    let dir = v.get("pkg_dir")?.as_str()?.trim();
    if dir.is_empty() {
        return None;
    }
    let p = PathBuf::from(dir);
    if p.is_absolute() && p.is_dir() {
        Some(p)
    } else {
        None
    }
}

/// 校验并保存用户自定义下载目录，返回保存的路径。
pub fn save_custom_dir(app: &AppHandle, raw: &str) -> Result<PathBuf, AppError> {
    let path = writable_folder(raw)?;
    update_settings(app, |v| {
        v["pkg_dir"] = serde_json::json!(path.to_string_lossy())
    })?;
    Ok(path)
}

fn writable_folder(raw: &str) -> Result<PathBuf, AppError> {
    let dir = raw.trim();
    if dir.is_empty() {
        return Err(AppError::new(
            "BAD_DIR",
            pick("目录不能为空", "Directory path cannot be empty"),
            pick(
                "请输入一个有效的目录路径。",
                "Please enter a valid folder path.",
            ),
        ));
    }
    let path = PathBuf::from(dir);
    if !path.is_absolute() {
        return Err(AppError::new(
            "BAD_DIR",
            pick("请填写绝对路径", "Please enter an absolute path"),
            pick("例如 D:\\Downloads", "For example: D:\\Downloads"),
        ));
    }
    std::fs::create_dir_all(&path).map_err(|e| {
        AppError::new(
            "BAD_DIR",
            pick("无法创建目录", "Unable to create directory"),
            format!("{}：{}", path.display(), e),
        )
    })?;
    // 可写性探测：写一个临时文件再删掉
    tempfile::NamedTempFile::new_in(&path)
        .and_then(|mut probe| probe.write_all(b"ok"))
        .map_err(|e| {
            AppError::new(
                "BAD_DIR",
                pick("目录不可写", "Directory is not writable"),
                format!("{}：{}", path.display(), e),
            )
        })?;
    Ok(path)
}

/// 上次成功安装的记录：用于“检查更新”时对比云端 ETag。
pub struct InstallRecord {
    pub etag: Option<String>,
    pub version: Option<String>,
}

pub fn load_install_record(app: &AppHandle) -> Option<InstallRecord> {
    install_record_from(&read_settings(app))
}

fn install_record_from(v: &serde_json::Value) -> Option<InstallRecord> {
    let etag = v
        .get("installed_etag")
        .and_then(|e| e.as_str())
        .map(|s| s.to_string());
    let version = v
        .get("installed_version")
        .and_then(|e| e.as_str())
        .map(|s| s.to_string());
    if etag.is_none() && version.is_none() {
        return None;
    }
    Some(InstallRecord { etag, version })
}

/// 保存安装记录；失败不致命（只影响下次检查更新的准确性），调用方忽略错误。
pub fn save_install_record(app: &AppHandle, etag: Option<&str>, version: &str) {
    let _ = update_settings(app, |v| set_record(v, etag, version));
}

fn set_record(v: &mut serde_json::Value, etag: Option<&str>, version: &str) {
    v["installed_etag"] = serde_json::json!(etag);
    v["installed_version"] = serde_json::json!(version);
}

/// 定时自动更新模式："off" | "notify" | "auto"；未设置或非法值视为 "off"。
pub fn load_auto_update(app: &AppHandle) -> String {
    mode_from(&read_settings(app)).into()
}

fn mode_from(v: &serde_json::Value) -> &str {
    match v.get("auto_update").and_then(|m| m.as_str()) {
        Some(m @ ("notify" | "auto")) => m,
        _ => "off",
    }
}

pub fn interval(app: &AppHandle) -> u8 {
    interval_from(&read_settings(app))
}

fn interval_from(v: &serde_json::Value) -> u8 {
    match v["interval"].as_u64() {
        Some(3) => 3,
        Some(7) => 7,
        _ => 1,
    }
}
pub fn save_auto_update(app: &AppHandle, mode: &str, days: u8) -> Result<(), AppError> {
    update_settings(app, |v| {
        v["auto_update"] = serde_json::json!(mode);
        v["interval"] = serde_json::json!(days);
    })
}

/// 启动时是否检查安装助手自身的新版本（默认开启）。
pub fn load_check_self_update(app: &AppHandle) -> bool {
    preferences_from(&read_settings(app)).check_self_update
}

pub fn save_check_self_update(app: &AppHandle, enabled: bool) -> Result<(), AppError> {
    update_settings(app, |v| v["check_self_update"] = serde_json::json!(enabled))
}

/// 安装完成后是否保留已下载的 `.msix` 安装包（默认关闭，清理以节省空间）。
pub fn load_keep_msix(app: &AppHandle) -> bool {
    preferences_from(&read_settings(app)).keep_msix
}

pub fn save_keep_msix(app: &AppHandle, enabled: bool) -> Result<(), AppError> {
    update_settings(app, |v| v["keep_msix"] = serde_json::json!(enabled))
}

/// 界面语言偏好："auto" | "zh" | "en"（默认 "auto"）。
pub fn load_language(app: &AppHandle) -> String {
    language_from(&read_settings(app))
}

fn language_from(v: &serde_json::Value) -> String {
    match v.get("language").and_then(|s| s.as_str()) {
        Some(l @ ("zh" | "en" | "auto")) => l.to_string(),
        _ => "auto".to_string(),
    }
}

pub struct Preferences {
    pub language: String,
    pub keep_msix: bool,
    pub check_self_update: bool,
}

pub(crate) fn preferences_from(v: &serde_json::Value) -> Preferences {
    Preferences {
        language: language_from(v),
        keep_msix: v["keep_msix"].as_bool().unwrap_or(false),
        check_self_update: v["check_self_update"].as_bool().unwrap_or(true),
    }
}

pub fn save_language(app: &AppHandle, pref: &str) -> Result<String, AppError> {
    let normalized = match pref.trim().to_ascii_lowercase().as_str() {
        "zh" => "zh",
        "en" => "en",
        "auto" => "auto",
        other => {
            return Err(AppError::new(
                "BAD_LANG",
                pick("不支持的语言选项", "Unsupported language option"),
                other,
            ))
        }
    };
    update_settings(app, |v| v["language"] = serde_json::json!(normalized))?;
    Ok(normalized.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn settings_writers_serialize_without_losing_other_preferences() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("settings.json");
        let missing = read_file(&file, false).unwrap();
        assert_eq!(missing, json!({}));
        assert!(!file.exists());
        update_file(&file, |v| *v = json!({"legacy":1,"history":[]})).unwrap();
        let start = std::sync::Barrier::new(6);
        std::thread::scope(|scope| {
            for i in 0..6 {
                let (file, start) = (&file, &start);
                scope.spawn(move || {
                    start.wait();
                    update_file(file, |v| {
                        v["history"].as_array_mut().unwrap().push(json!(i));
                    })
                    .unwrap();
                });
            }
        });
        let saved = read_file(&file, false).unwrap();
        assert_eq!(saved["history"].as_array().unwrap().len(), 6);
        assert_eq!(saved["legacy"], 1);
    }

    #[test]
    fn malformed_settings_are_preserved_exactly_once_on_first_write() {
        for bytes in [&b"[1,2]"[..], b"{\"auto_update\":\"auto\"", b"\xff\xfe"] {
            let dir = tempfile::tempdir().unwrap();
            let file = dir.path().join("settings.json");
            fs::write(&file, bytes).unwrap();
            assert_eq!(read_file(&file, false).unwrap(), json!({}));
            assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
            update_file(&file, |v| v["language"] = json!("zh")).unwrap();
            update_file(&file, |v| v["interval"] = json!(7)).unwrap();
            let saved = read_file(&file, false).unwrap();
            assert_eq!(saved, json!({"language":"zh","interval":7}));
            assert_eq!(mode_from(&saved), "off");
            let backups: Vec<_> = fs::read_dir(dir.path())
                .unwrap()
                .map(|f| f.unwrap().path())
                .filter(|p| p.extension().is_some_and(|s| s == "bak"))
                .collect();
            assert_eq!(backups.len(), 1);
            assert_eq!(fs::read(&backups[0]).unwrap(), bytes);
        }
    }

    #[test]
    fn settings_io_error_does_not_trigger_an_empty_rewrite() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("settings.json");
        fs::create_dir(&file).unwrap();
        assert!(update_file(&file, |_| panic!("must not edit unreadable settings")).is_err());
        assert!(file.is_dir());
    }

    #[test]
    fn download_directory_must_be_absolute_writable_and_still_exist() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("local cache");
        let v = json!({"pkg_dir":path});
        assert_eq!(custom_dir_from(&v), None);
        assert_eq!(
            writable_folder(&format!(" {} ", path.display())).unwrap(),
            path
        );
        assert_eq!(custom_dir_from(&v), Some(path.clone()));
        assert_eq!(fs::read_dir(&path).unwrap().count(), 0);
        fs::remove_dir(&path).unwrap();
        fs::write(&path, "not a directory").unwrap();
        assert_eq!(custom_dir_from(&v), None);
        for name in ["  ", "relative", path.to_str().unwrap()] {
            assert_eq!(writable_folder(name).unwrap_err().code, "BAD_DIR");
        }
    }

    #[test]
    fn unexpected_setting_types_never_opt_in_to_unattended_updates() {
        let bad = json!({"language":3,"auto_update":true,"interval":0,"keep_msix":1});
        let prefs = preferences_from(&bad);
        assert_eq!(prefs.language, "auto");
        assert!(!prefs.keep_msix);
        assert!(prefs.check_self_update);
        assert_eq!(mode_from(&bad), "off");
        assert_eq!(interval_from(&bad), 1);
        for (mode, interval) in [("notify", 3), ("auto", 7)] {
            let v = json!({"language":"en","auto_update":mode,"interval":interval,"check_self_update":false,"keep_msix":true});
            let prefs = preferences_from(&v);
            assert_eq!(prefs.language, "en");
            assert!(prefs.keep_msix);
            assert!(!prefs.check_self_update);
            assert_eq!(mode_from(&v), mode);
            assert_eq!(interval_from(&v), interval);
        }
    }

    #[test]
    fn offline_install_clears_previous_etag_without_losing_preferences() {
        let mut v = serde_json::json!({"keep_msix": true});
        assert!(install_record_from(&v).is_none());
        super::set_record(&mut v, Some("old"), "1");
        assert_eq!(
            install_record_from(&v).unwrap().etag.as_deref(),
            Some("old")
        );
        super::set_record(&mut v, None, "2");
        assert_eq!(
            install_record_from(&v).unwrap().version.as_deref(),
            Some("2")
        );
        assert!(v["installed_etag"].is_null());
        assert_eq!(v["installed_version"], "2");
        assert_eq!(v["keep_msix"], true);
    }
}
