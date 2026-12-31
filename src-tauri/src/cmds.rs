//! Tauri 命令：前端 IPC 入口。
//!
//! 线程模型（Tauri 2）：同步命令在主线程执行，会阻塞界面。
//! 因此所有耗时操作（网络、PowerShell、文件 IO）都走
//! `async` 命令 + `spawn_blocking`，把阻塞工作移到后台线程。
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};

use crate::constants::*;
use crate::deployment::{install_scoped, Scope};
use crate::download::{self, cmp_versions, DownloadInfo, DownloadState};
use crate::elevate::restart_elevated;
use crate::env_check::{check_env as run_env_check, EnvItem};
use crate::errors::AppError;
use crate::i18n::{current_lang, pick, resolve_lang, set_active_lang, window_title, Lang};
use crate::install::{installed_app_version, uninstall_package};
use crate::sys::is_admin;
use crate::verify::VerifyInfo;

/// 诊断日志：内存保留一份，同时追加写入 `installer.log`。
/// 落盘是为了提权重启后（新进程）仍能拿到提权前的完整日志。
#[derive(Default)]
pub struct LogState {
    pub mem: Mutex<String>,
    file_started: AtomicBool,
}

/// 应用上下文：提权重启时透传的原始用户信息、用户选定的本地包与续跑动作。
#[derive(Default)]
pub struct AppCtx {
    #[cfg(windows)]
    pub(crate) verification: crate::verify::handoff::Pending,
    pub pkg_dir_override: Mutex<Option<PathBuf>>,
    /// 原用户的 LOCALAPPDATA（--data-dir 透传）：跨用户提权时，
    /// 设置文件与安装记录写回原用户位置，而非管理员账号的 AppData。
    pub data_dir_override: Mutex<Option<PathBuf>>,
    /// 用户主动选择或拖入的本地外部 `.msix` 文件路径（--local-msix 透传，安装后绝不删除）。
    pub local_msix: Mutex<Option<PathBuf>>,
    /// 提权后待续跑的动作（--resume）：由前端加载完成后主动领取。
    pub resume_action: Mutex<Option<String>>,
}

impl AppCtx {
    /// A folder explicitly chosen after UAC supersedes the startup argument.
    /// Keep the old override if validation or saving the new folder fails.
    fn change_pkg_dir(
        &self,
        save: impl FnOnce() -> Result<PathBuf, AppError>,
    ) -> Result<PathBuf, AppError> {
        let mut inherited = self
            .pkg_dir_override
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let dir = save()?;
        *inherited = None;
        Ok(dir)
    }
}

/// 原用户的 LOCALAPPDATA（仅跨用户提权时有值）；无值时调用方回退 $env:LOCALAPPDATA。
pub(crate) fn data_dir_override(app: &AppHandle) -> Option<PathBuf> {
    let ctx = app.try_state::<AppCtx>()?;
    let guard = ctx.data_dir_override.lock().ok()?;
    guard.clone()
}

pub(crate) fn normalize_win_path_str(raw: &str) -> String {
    let trimmed = raw.trim();
    let no_prefix = trimmed.strip_prefix(r"\\?\").unwrap_or(trimmed);
    no_prefix
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase()
}

pub(crate) fn paths_differ_win(a: &str, b: &str) -> bool {
    let na = normalize_win_path_str(a);
    let nb = normalize_win_path_str(b);
    !na.is_empty() && !nb.is_empty() && na != nb
}

/// 当前是否处于「标准用户借用另一个管理员账号通过 UAC 提权」会话。
pub(crate) fn is_cross_account_elevation(app: &AppHandle) -> bool {
    if !is_admin() {
        return false;
    }
    let Some(orig) = data_dir_override(app) else {
        return false;
    };
    let Some(cur) = std::env::var_os("LOCALAPPDATA") else {
        return false;
    };
    paths_differ_win(&orig.to_string_lossy(), &cur.to_string_lossy())
}

pub(crate) fn local_msix_override(app: &AppHandle) -> Option<PathBuf> {
    let ctx = app.try_state::<AppCtx>()?;
    let guard = ctx.local_msix.lock().ok()?;
    guard.clone()
}

pub(crate) fn release_verification(app: &AppHandle) {
    #[cfg(windows)]
    app.state::<AppCtx>().verification.take();
    #[cfg(not(windows))]
    let _ = app;
}

fn set_local_msix_state(app: &AppHandle, val: Option<PathBuf>) {
    release_verification(app);
    if let Some(ctx) = app.try_state::<AppCtx>() {
        if let Ok(mut guard) = ctx.local_msix.lock() {
            *guard = val;
        }
    }
}

/* ---------------- 日志 ---------------- */

const LOG_FILE: &str = "installer.log";
const LOG_MAX_BYTES: u64 = 1024 * 1024;
const LOG_KEEP_BYTES: usize = 256 * 1024;

fn started_at() -> &'static Instant {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now)
}

fn log_path(app: &AppHandle) -> Option<PathBuf> {
    crate::settings::default_data_dir(app)
        .ok()
        .map(|d| d.join(LOG_FILE))
}

/// 读取文件末尾最多 `keep` 字节（按 UTF-8 宽松解码）。
fn read_tail(path: &Path, keep: usize) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path).ok()?;
    let limit = (keep as u64).saturating_add(1);
    let offset = file.metadata().ok()?.len().saturating_sub(limit);
    file.seek(SeekFrom::Start(offset)).ok()?;
    let mut bytes = Vec::new();
    file.take(limit).read_to_end(&mut bytes).ok()?;
    // Do not expose a truncated path or URL after losing the prefix used for redaction.
    let start = if bytes.len() > keep || offset > 0 {
        bytes
            .iter()
            .position(|&b| b == b'\n')
            .map_or(bytes.len(), |i| i + 1)
    } else {
        0
    };
    Some(String::from_utf8_lossy(&bytes[start..]).into_owned())
}

fn append_log_file(app: &AppHandle, line: &str) {
    let Some(path) = log_path(app) else { return };
    let first = app
        .try_state::<LogState>()
        .map(|s| !s.file_started.swap(true, Ordering::SeqCst))
        .unwrap_or(false);
    let mut text = String::new();
    if first {
        if std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0) > LOG_MAX_BYTES {
            if let Some(tail) = read_tail(&path, LOG_KEEP_BYTES) {
                let _ = std::fs::write(&path, tail);
            }
        }
        let unix = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        text.push_str(&format!(
            "\n===== session unix={} pid={} v{} arch={} admin={} =====\n",
            unix,
            std::process::id(),
            env!("CARGO_PKG_VERSION"),
            crate::sys::native_arch(),
            is_admin()
        ));
    }
    text.push_str(line);
    text.push('\n');
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        let _ = f.write_all(text.as_bytes());
    }
}

pub(crate) fn push_log(app: &AppHandle, line: &str) {
    let line = redact_url_secrets(line);
    let line = format!("[{:>7.1}s] {}", started_at().elapsed().as_secs_f32(), line);
    if let Some(state) = app.try_state::<LogState>() {
        if let Ok(mut log) = state.mem.lock() {
            log.push_str(&line);
            log.push('\n');
            if log.len() > 200_000 {
                let from = log.len() - 150_000;
                let cut = log.as_bytes()[from..]
                    .iter()
                    .position(|&b| b == b'\n')
                    .map_or(log.len(), |n| from + n + 1);
                log.drain(..cut);
            }
        }
    }
    append_log_file(app, &line);
}

/* ---------------- 目录与本地包 ---------------- */

/// 安装包所在目录：提权透传 > 用户自定义 > 默认应用数据目录。
pub(crate) fn pkg_dir(app: &AppHandle) -> Result<PathBuf, AppError> {
    if let Some(ctx) = app.try_state::<AppCtx>() {
        if let Ok(guard) = ctx.pkg_dir_override.lock() {
            if let Some(d) = guard.as_ref() {
                return Ok(d.clone());
            }
        }
    }
    if let Some(custom) = crate::settings::load_custom_dir(app) {
        return Ok(custom);
    }
    crate::settings::default_data_dir(app)
}

pub(crate) fn ensure_not_downloading(app: &AppHandle) -> Result<(), AppError> {
    let state: State<DownloadState> = app.state();
    if state.running.load(Ordering::SeqCst) {
        return Err(AppError::busy());
    }
    Ok(())
}

/// 当前生效的下载目录（供前端展示）。
#[tauri::command]
pub fn get_pkg_dir(app: AppHandle) -> Result<String, AppError> {
    Ok(pkg_dir(&app)?.to_string_lossy().into())
}

/// 在资源管理器中打开当前下载目录（方便查看或复制已保留的 `.msix` 安装包）。
#[tauri::command]
pub async fn open_pkg_dir(app: AppHandle) -> Result<(), AppError> {
    let dir = pkg_dir(&app)?;
    push_log(&app, &format!("[settings] open pkg_dir: {}", dir.display()));
    blocking(move || crate::sys::open_local_dir(&dir)).await
}

fn save_pkg_dir(app: &AppHandle, path: &str) -> Result<String, AppError> {
    ensure_not_downloading(app)?;
    release_verification(app);
    let dir = app
        .state::<AppCtx>()
        .change_pkg_dir(|| crate::settings::save_custom_dir(app, path))?;
    push_log(app, &format!("[settings] pkg_dir -> {}", dir.display()));
    Ok(dir.to_string_lossy().into())
}

/// 设置自定义下载目录（手动输入兜底）：校验绝对路径、可创建、可写后持久化。
#[tauri::command]
pub async fn set_pkg_dir(app: AppHandle, path: String) -> Result<String, AppError> {
    blocking(move || save_pkg_dir(&app, &path)).await
}

/// 弹出系统文件夹选择器更改下载目录；用户取消返回 None。
#[tauri::command]
pub async fn pick_pkg_dir(app: AppHandle) -> Result<Option<String>, AppError> {
    ensure_not_downloading(&app)?;
    blocking(move || {
        use tauri_plugin_dialog::DialogExt;
        let mut builder = app
            .dialog()
            .file()
            .set_title(pick("选择安装包下载目录", "Select package download folder"));
        if let Ok(cur) = pkg_dir(&app) {
            builder = builder.set_directory(cur);
        }
        let Some(picked) = builder.blocking_pick_folder() else {
            return Ok(None);
        };
        let path = picked.into_path().map_err(|e| {
            AppError::new(
                "BAD_DIR",
                pick("无法识别所选目录", "Unable to resolve selected folder"),
                e.to_string(),
            )
        })?;
        save_pkg_dir(&app, &path.to_string_lossy()).map(Some)
    })
    .await
}

#[tauri::command]
pub fn set_keep_msix(app: AppHandle, enabled: bool) -> Result<(), AppError> {
    crate::settings::save_keep_msix(&app, enabled)?;
    push_log(&app, &format!("[settings] keep_msix -> {enabled}"));
    Ok(())
}

fn validate_and_store_local_msix(app: &AppHandle, path: &Path) -> Result<String, AppError> {
    if !path.exists() || !path.is_file() {
        return Err(AppError::new(
            "BAD_PACKAGE",
            pick("找不到所选的安装包文件", "Selected package file not found"),
            path.display().to_string(),
        ));
    }
    let is_msix = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("msix"));
    if !is_msix {
        return Err(AppError::new(
            "BAD_PACKAGE",
            pick(
                "请选择 .msix 格式的官方安装包",
                "Please select an official .msix package file",
            ),
            path.display().to_string(),
        ));
    }
    let stored = path.to_path_buf();
    let display = stored.to_string_lossy().into_owned();
    set_local_msix_state(app, Some(stored));
    push_log(app, &format!("[local] selected msix: {display}"));
    Ok(display)
}

/// 弹出原生文件选择器，挑选本地已有的 `.msix` 离线包进行四重验签与安装。
#[tauri::command]
pub async fn pick_local_msix(app: AppHandle) -> Result<Option<String>, AppError> {
    ensure_not_downloading(&app)?;
    blocking(move || {
        use tauri_plugin_dialog::DialogExt;
        let title = pick(
            "选择官方 ChatGPT 安装包 (.msix)",
            "Select official ChatGPT package (.msix)",
        );
        let mut builder = app
            .dialog()
            .file()
            .set_title(title)
            .add_filter("MSIX Package", &["msix"]);
        if let Ok(cur) = pkg_dir(&app) {
            builder = builder.set_directory(cur);
        }
        let Some(picked) = builder.blocking_pick_file() else {
            return Ok(None);
        };
        let path = picked.into_path().map_err(|e| {
            AppError::new(
                "BAD_PACKAGE",
                pick(
                    "无法读取所选文件路径",
                    "Unable to resolve selected file path",
                ),
                e.to_string(),
            )
        })?;
        let saved = validate_and_store_local_msix(&app, &path)?;
        Ok(Some(saved))
    })
    .await
}

/// 通过窗口拖放或路径直接指定本地 `.msix` 安装包。
#[tauri::command]
pub fn set_local_msix(app: AppHandle, path: String) -> Result<String, AppError> {
    ensure_not_downloading(&app)?;
    validate_and_store_local_msix(&app, Path::new(path.trim()))
}

/// 退出本地包模式，恢复默认在线下载目标。
#[tauri::command]
pub fn clear_local_msix(app: AppHandle) {
    set_local_msix_state(&app, None);
}

/// 当前待验签/安装的目标包路径及「是否为用户外部本地文件」。
pub(crate) fn active_msix_target(app: &AppHandle) -> Result<(PathBuf, bool), AppError> {
    if let Some(local) = local_msix_override(app) {
        return Ok((local, true));
    }
    Ok((download::resolve_target(app)?.1, false))
}

pub(crate) async fn blocking<T, F>(f: F) -> Result<T, AppError>
where
    F: FnOnce() -> Result<T, AppError> + Send + 'static,
    T: Send + 'static,
{
    match tauri::async_runtime::spawn_blocking(f).await {
        Ok(inner) => inner,
        Err(e) => Err(AppError::new(
            "INTERNAL",
            pick("后台任务异常退出", "Background task exited unexpectedly"),
            e.to_string(),
        )),
    }
}

/* ---------------- 基础信息与语言设置 ---------------- */

#[derive(Debug, Clone, Serialize)]
pub struct AppInfo {
    pub os: String,
    pub resume_first_install: bool,
    pub resume_update: Option<String>,
    pub registered_version: Option<String>,
    pub version: &'static str,
    pub arch: &'static str,
    pub admin: bool,
    pub cross_account_admin: bool,
    pub auto_update_running: bool,
    pub check_self_update: bool,
    pub skip_check: bool,
    pub update_rolled_back: bool,
    pub update_aborted: bool,
    pub keep_msix: bool,
    pub language: String,
    pub effective_lang: &'static str,
    pub local_msix: Option<String>,
    pub pending: Option<crate::maintenance::Pending>,
}

#[tauri::command]
pub fn app_info(app: AppHandle) -> AppInfo {
    let settings = crate::settings::read_settings(&app);
    let prefs = crate::settings::preferences_from(&settings);
    let language = prefs.language;
    let effective = resolve_lang(&language);
    set_active_lang(effective);
    AppInfo {
        os: crate::env_check::os_summary_line(),
        resume_first_install: std::env::args().any(|arg| arg == "--resume-first-install"),
        resume_update: std::env::args()
            .find_map(|arg| arg.strip_prefix("--resume-update=").map(str::to_owned)),
        registered_version: crate::install::registered_version_hint(),
        version: env!("CARGO_PKG_VERSION"),
        arch: crate::sys::native_arch(),
        admin: is_admin(),
        cross_account_admin: is_cross_account_elevation(&app),
        auto_update_running: crate::autoupdate::is_running(),
        check_self_update: prefs.check_self_update,
        skip_check: std::env::args().any(|v| v == "--no-update-check"),
        update_rolled_back: std::env::args().any(|v| v == "--update-rolled-back"),
        update_aborted: std::env::args().any(|v| v == "--update-aborted"),
        keep_msix: prefs.keep_msix,
        language,
        effective_lang: effective.as_str(),
        pending: crate::maintenance::pending_in(&app, &settings),
        local_msix: local_msix_override(&app).map(|p| p.to_string_lossy().into_owned()),
    }
}

/// 前端完成首帧渲染后主动通知后端显示主窗口（消除深色模式下 WebView2 启动白闪）。
#[tauri::command]
pub fn show_window(app: AppHandle, styled: Option<bool>) {
    if let Some(styled) = styled {
        push_log(&app, &format!("[ui] ready styled={styled}"));
    }
    if !crate::autoupdate::is_running() {
        crate::autoupdate::reveal_initial(&app);
        #[cfg(windows)]
        if styled == Some(true)
            && app
                .get_webview_window("main")
                .is_some_and(|w| w.is_visible().unwrap_or(false))
        {
            // Never promote an unconfirmed replacement to the scheduled task.
            static READY: std::sync::Once = std::sync::Once::new();
            READY.call_once(move || {
                crate::self_update::signal_ready();
                std::thread::spawn(move || {
                    crate::self_update::cleanup_stale_update_dirs(&app);
                    crate::autoupdate::refresh_on_startup(&app);
                });
            });
        }
    }
}

#[tauri::command]
pub fn set_language(app: AppHandle, language: String) -> Result<String, AppError> {
    let saved = crate::settings::save_language(&app, &language)?;
    let effective = resolve_lang(&saved);
    set_active_lang(effective);
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.set_title(window_title(effective));
    }
    push_log(
        &app,
        &format!(
            "[settings] language -> {} (effective={})",
            saved,
            effective.as_str()
        ),
    );
    Ok(effective.as_str().to_string())
}

/// 领取提权重启后的续跑动作（只能领取一次）。
#[tauri::command]
pub fn take_resume_action(app: AppHandle) -> Option<String> {
    let ctx = app.try_state::<AppCtx>()?;
    let mut guard = ctx.resume_action.lock().ok()?;
    guard.take()
}

#[tauri::command]
pub async fn check_env(
    app: AppHandle,
    download_only: Option<bool>,
    arch: Option<String>,
) -> Result<Vec<EnvItem>, AppError> {
    blocking(move || {
        let only = download_only.unwrap_or(false);
        let target = crate::maintenance::architecture(if only { arch.as_deref() } else { None })?;
        let items = run_env_check(&app, only, target, crate::store::ProbeMode::Interactive);
        for it in &items {
            push_log(
                &app,
                &format!("[env] {} {}: {}", it.status, it.id, it.detail),
            );
        }
        Ok(items)
    })
    .await
}

/* ---------------- 下载 ---------------- */

#[tauri::command]
pub async fn start_download(
    app: AppHandle,
    mode: Option<String>,
    arch: Option<String>,
) -> Result<DownloadInfo, AppError> {
    let app_prep = app.clone();
    let mode = mode.as_deref().unwrap_or("guided");
    let arch = crate::maintenance::architecture(if mode == "download" {
        arch.as_deref()
    } else {
        None
    })?;
    let job = blocking(move || {
        crate::transfer::Transfer::prepare_with_mode(
            &app_prep,
            arch,
            crate::store::ProbeMode::Interactive,
        )
    })
    .await?;
    crate::maintenance::remember(&app, arch, mode, "download");
    set_local_msix_state(&app, None);
    let info = job.info();
    if info.complete {
        return Ok(info);
    }
    std::thread::spawn(move || {
        let result = job.finish(None, crate::deployment::Scope::Default);
        match result {
            Ok(total) => {
                push_log(&app, &format!("[download] done, {} bytes", total));
                let _ = app.emit("download-done", serde_json::json!({ "total": total }));
            }
            Err(e) if e.code == "PAUSED" => {
                push_log(&app, "[download] paused by user");
                let _ = app.emit("download-paused", serde_json::json!({}));
            }
            Err(e) => {
                crate::maintenance::record(&app, "download", "failed", None, Some(&e.code));
                push_log(&app, &format!("[download] error: {} {}", e, e.hint));
                let _ = app.emit("download-error", e);
            }
        }
    });

    Ok(info)
}

#[tauri::command]
pub fn pause_download(app: AppHandle) -> Result<(), AppError> {
    let state: State<DownloadState> = app.state();
    state.paused.store(true, Ordering::SeqCst);
    state.cancel.store(true, Ordering::SeqCst);
    Ok(())
}

/// 删除下载缓存中的本地安装包及分片（校验失败后「重新下载」用；绝不删除用户外部选择的本地包）。
#[tauri::command]
pub fn discard_package(app: AppHandle, arch: Option<String>) -> Result<(), AppError> {
    ensure_not_downloading(&app)?;
    if local_msix_override(&app).is_some() || is_cross_account_elevation(&app) {
        return Err(AppError::busy());
    }
    let dir = pkg_dir(&app)?;
    let arch = crate::maintenance::architecture(arch.as_deref())?;
    release_verification(&app);
    crate::maintenance::clean(&dir, arch, true)?;
    crate::maintenance::clean(&dir, arch, false)?;
    push_log(&app, "[download] local package discarded");
    Ok(())
}

/* ---------------- 校验 ---------------- */

#[tauri::command]
pub async fn verify_package(
    app: AppHandle,
    arch: Option<String>,
    mode: Option<String>,
) -> Result<VerifyInfo, AppError> {
    blocking(move || {
        let mode = mode.as_deref().unwrap_or("guided");
        let arch = crate::maintenance::architecture(if mode == "download" {
            arch.as_deref()
        } else {
            None
        })?;
        let (path, is_local) = if mode == "download" {
            (download::target_for(&app, arch)?.1, false)
        } else {
            active_msix_target(&app)?
        };
        if !is_local {
            crate::maintenance::remember(&app, arch, mode, "verify");
        }
        push_log(
            &app,
            &format!("[verify] {} (external_local={is_local})", path.display()),
        );
        let verify = || {
            #[cfg(windows)]
            if cfg!(feature = "locked-msix-handoff")
                && !is_local
                && matches!(mode, "quick" | "guided")
                && !is_admin()
                && !crate::autoupdate::is_running()
            {
                return app.state::<AppCtx>().verification.verify(&path);
            }
            release_verification(&app);
            crate::verify::verify_for_arch(&path, arch)
        };
        match verify() {
            Ok(info) => {
                if !is_local && mode == "download" {
                    let _ = crate::maintenance::clear_pending(&app);
                }
                push_log(
                    &app,
                    &format!(
                        "[verify] ok: {} {} ({} bytes, issuer {})",
                        info.identity, info.version, info.size, info.issuer
                    ),
                );
                Ok(info)
            }
            Err(e) => {
                crate::maintenance::record(&app, "verify", "failed", None, Some(&e.code));
                push_log(&app, &format!("[verify] failed: {} {}", e, e.hint));
                Err(e)
            }
        }
    })
    .await
}

/* ---------------- 安装 ---------------- */

#[derive(Serialize)]
pub struct Installation {
    pub version: String,
    pub provisioned_only: bool,
    pub already_current: bool,
}

fn interactive_scope(
    admin: bool,
    cross_account: bool,
    machine_confirmed: Option<bool>,
) -> Result<Scope, AppError> {
    if machine_confirmed == Some(true) {
        return if admin {
            Ok(Scope::Machine)
        } else {
            Err(AppError::need_elevation())
        };
    }
    if cross_account {
        return Err(AppError::new(
            "MACHINE_CONFIRMATION_REQUIRED",
            pick("请先确认整机预置范围", "Confirm machine provisioning first"),
            "",
        ));
    }
    Ok(Scope::Default)
}

#[tauri::command]
pub async fn install_package(
    app: AppHandle,
    force_shutdown: Option<bool>,
    allow_repair: Option<bool>,
    expected_update: Option<String>,
    first_install: Option<bool>,
    machine_confirmed: Option<bool>,
) -> Result<Installation, AppError> {
    blocking(move || {
        let scope = interactive_scope(
            is_admin(),
            is_cross_account_elevation(&app),
            machine_confirmed,
        )?;
        let online = local_msix_override(&app).is_none();
        if online {
            crate::maintenance::remember(
                &app,
                crate::maintenance::architecture(None)?,
                "guided",
                "install",
            );
        }
        let result = install_scoped(
            &app,
            force_shutdown.unwrap_or(false),
            allow_repair.unwrap_or(false),
            scope,
            expected_update.as_deref(),
            online && first_install == Some(true),
        );
        // A stale update is not a resumable deployment. Retain the package for verification.
        if online
            && (result.is_ok()
                || result.as_ref().is_err_and(|e| {
                    matches!(
                        e.code.as_str(),
                        "PACKAGE_VERSION_CHANGED" | "REGISTRATION_CHANGED"
                    )
                }))
        {
            let _ = crate::maintenance::clear_pending(&app);
        }
        if let Err(e) = &result {
            if !matches!(
                e.code.as_str(),
                "NEED_ELEVATION" | "CHATGPT_RUNNING" | "REPAIR_REQUIRED"
            ) {
                crate::maintenance::record(&app, "install", "failed", None, Some(&e.code));
            }
        }
        match &result {
            Err(e) if e.code == "CHATGPT_RUNNING" => {
                push_log(&app, "[install] ChatGPT is running, awaiting confirmation")
            }
            Err(e) => push_log(&app, &format!("[install] failed: {} {}", e, e.hint)),
            Ok(_) => {}
        }
        result.map(|result| Installation {
            version: result.version,
            provisioned_only: scope == Scope::Machine,
            already_current: result.already_current,
        })
    })
    .await
}

/// 提权重启。action: "install" | "install-force" | "uninstall"。
/// 会把当前用户的安装包目录、原用户数据目录以及用户所选的外部本地 `.msix` 路径透传给提权后的进程。
#[tauri::command]
pub async fn restart_elevated_cmd(
    app: AppHandle,
    action: String,
    expected_update: Option<String>,
    first_install: Option<bool>,
) -> Result<(), AppError> {
    if !matches!(action.as_str(), "install" | "install-force" | "uninstall") {
        return Err(AppError::new(
            "BAD_ACTION",
            pick("未知的续跑动作", "Unknown resume action"),
            action,
        ));
    }
    let dir = pkg_dir(&app)?;
    let mut args = vec![
        format!("--resume={}", action),
        format!("--pkg-dir={}", dir.display()),
    ];
    if let Some(dd) = data_dir_override(&app)
        .map(|p| p.to_string_lossy().into_owned())
        .or_else(|| std::env::var("LOCALAPPDATA").ok())
        .filter(|s| !s.is_empty())
    {
        args.push(format!("--data-dir={dd}"));
    }
    if matches!(action.as_str(), "install" | "install-force") {
        if let Some(local) = local_msix_override(&app) {
            args.push(format!("--local-msix={}", local.display()));
        } else if let Some(version) = expected_update {
            args.push(format!("--resume-update={version}"));
        } else if first_install == Some(true) {
            args.push("--resume-first-install".into());
        }
    }
    push_log(&app, &format!("[elevate] request: {}", action));
    let result = blocking(move || restart_elevated(&args)).await;
    match result {
        Ok(()) => {
            push_log(
                &app,
                "[elevate] accepted, handing over to elevated instance",
            );
            app.exit(0);
            Ok(())
        }
        Err(e) => {
            push_log(&app, &format!("[elevate] {}", e));
            Err(e)
        }
    }
}

#[tauri::command]
pub async fn uninstall_package_cmd(
    app: AppHandle,
    confirmed: bool,
) -> Result<Vec<String>, AppError> {
    if !confirmed {
        return Err(AppError::new(
            "UNINSTALL_NOT_CONFIRMED",
            pick(
                "请先确认卸载并删除所有用户的本地数据",
                "Confirm removal of the app and all users' local data first",
            ),
            "",
        ));
    }
    if !is_admin() {
        return Err(AppError::need_elevation());
    }
    blocking(move || {
        push_log(&app, "[uninstall] confirmed");
        let warnings = uninstall_package(&app).inspect_err(|e| {
            crate::maintenance::record(&app, "uninstall", "failed", None, Some(&e.code));
            push_log(&app, &format!("[uninstall] failed: {e} {}", e.hint));
        })?;
        for w in &warnings {
            push_log(&app, &format!("[uninstall] warning: {}", w));
        }
        push_log(&app, "[uninstall] done");
        Ok(warnings)
    })
    .await
}

mod updates;
pub(crate) use updates::*;

#[tauri::command]
pub async fn open_repo_url(app: AppHandle, target: String) -> Result<(), AppError> {
    if let Some(asset) = target.strip_prefix("download:") {
        let url = crate::self_update::download_url(asset, env!("CARGO_PKG_VERSION")).ok_or_else(
            || {
                AppError::new(
                    "BAD_URL",
                    pick("无效的更新版本", "Invalid installer release"),
                    "",
                )
            },
        )?;
        return blocking(move || crate::sys::open_https_url(&url)).await;
    }
    let url = match target.as_str() {
        "website" => match current_lang() {
            Lang::Zh => SITE_URL_ZH,
            Lang::En => SITE_URL_EN,
        },
        "repo" => REPO_URL,
        "releases" => REPO_RELEASES_LATEST_URL,
        "issues" => REPO_ISSUES_URL,
        _ => {
            return Err(AppError::new(
                "BAD_URL",
                pick("未知的链接类型", "Unknown link target"),
                target,
            ))
        }
    };
    push_log(&app, &format!("[app] open url: {url}"));
    blocking(move || crate::sys::open_https_url(url)).await
}

/* ---------------- 其他 ---------------- */

#[tauri::command]
pub async fn launch_app(app: AppHandle) -> Result<(), AppError> {
    if is_cross_account_elevation(&app) {
        return Err(AppError::new(
            "CROSS_ACCOUNT_LAUNCH",
            pick(
                "当前窗口运行在借用的管理员账号下",
                "Running under a different administrator account",
            ),
            pick(
                "请先关闭安装助手，再从当前桌面的 Windows 开始菜单打开 ChatGPT。",
                "Close this installer first, then open ChatGPT from your Windows Start Menu.",
            ),
        ));
    }
    #[cfg(windows)]
    {
        blocking(move || {
            std::process::Command::new("explorer.exe")
                .arg(format!("shell:AppsFolder\\{}", APP_AUMID))
                .spawn()
                .map_err(|e| {
                    AppError::new(
                        "LAUNCH_FAILED",
                        pick("无法启动 ChatGPT", "Unable to launch ChatGPT"),
                        e.to_string(),
                    )
                })?;
            push_log(&app, "[app] requested ChatGPT launch");
            if !crate::sys::confirm_chatgpt_launch() {
                push_log(&app, "[app] LAUNCH_UNCONFIRMED in current session");
                return Err(AppError::new(
                    "LAUNCH_UNCONFIRMED",
                    pick(
                        "暂未确认 ChatGPT 已启动。请稍候，或从 Windows 开始菜单打开。",
                        "ChatGPT may still be starting. Wait a moment or open it from the Windows Start menu.",
                    ),
                    pick(
                        "若仍无法打开，请回到安装助手检查当前用户的应用注册状态。",
                        "If it still won’t open, check the current user's app registration in the installer.",
                    ),
                ));
            }
            push_log(&app, "[app] confirmed ChatGPT process in current session");
            Ok(())
        })
        .await
    }
    #[cfg(not(windows))]
    {
        let _ = app;
        Err(AppError::new(
            "UNSUPPORTED_OS",
            pick(
                "启动仅支持 Windows",
                "Launching is only supported on Windows",
            ),
            "",
        ))
    }
}

mod diagnostic_log;
pub(crate) use diagnostic_log::*;

/// 退出程序：安装成功页的「关闭」按钮 / 自动关闭倒计时。
#[tauri::command]
pub fn exit_app(app: AppHandle) {
    push_log(&app, "[app] exit");
    app.exit(0);
}

#[cfg(test)]
mod tests {
    use super::{
        evaluate_update_check, interactive_scope, parse_release_tag, parse_site_latest_json,
        paths_differ_win, redact_log_pii, Scope,
    };
    use crate::download::CdnInfo;
    use crate::i18n::Lang;
    use crate::settings::InstallRecord;

    #[test]
    fn elevation_never_grants_machine_consent() {
        for consent in [None, Some(false)] {
            for admin in [false, true] {
                assert_eq!(
                    interactive_scope(admin, false, consent).unwrap(),
                    Scope::Default
                );
            }
            assert_eq!(
                interactive_scope(true, true, consent).unwrap_err().code,
                "MACHINE_CONFIRMATION_REQUIRED"
            );
        }
        for cross in [true, false] {
            assert_eq!(
                interactive_scope(true, cross, Some(true)).unwrap(),
                Scope::Machine
            );
        }
        assert_eq!(
            interactive_scope(false, false, Some(true))
                .unwrap_err()
                .code,
            "NEED_ELEVATION"
        );
    }

    #[test]
    fn changing_the_folder_after_elevation_releases_only_a_superseded_override() {
        let ctx = super::AppCtx::default();
        let original = std::path::PathBuf::from("inherited");
        *ctx.pkg_dir_override.lock().unwrap() = Some(original.clone());
        let failure = ctx.change_pkg_dir(|| Err(super::AppError::new("BAD_DIR", "", "")));
        assert!(failure.is_err());
        assert_eq!(*ctx.pkg_dir_override.lock().unwrap(), Some(original));
        let selected = std::path::PathBuf::from("selected");
        assert_eq!(
            ctx.change_pkg_dir(|| Ok(selected.clone())).unwrap(),
            selected
        );
        assert!(ctx.pkg_dir_override.lock().unwrap().is_none());
    }

    #[test]
    fn parse_github_release_location() {
        assert_eq!(
            parse_release_tag("https://github.com/zktww/chatgpt-installer/releases/tag/v1.4.0"),
            Some("1.4.0".into())
        );
        assert_eq!(
            parse_release_tag("/zktww/chatgpt-installer/releases/tag/V1.12.3?foo=1#bar"),
            Some("1.12.3".into())
        );
        assert_eq!(
            parse_release_tag("https://github.com/zktww/chatgpt-installer/releases/tag/1.5.0"),
            Some("1.5.0".into())
        );
        assert_eq!(
            parse_release_tag("https://github.com/zktww/chatgpt-installer/releases"),
            None
        );
        assert_eq!(
            parse_release_tag("https://github.com/zktww/chatgpt-installer/releases/tag/v1.5.0-rc1"),
            None
        );
        assert_eq!(
            parse_release_tag("https://github.com/zktww/chatgpt-installer/releases/tag/"),
            None
        );
    }

    #[test]
    fn parse_official_site_latest_payload() {
        assert_eq!(
            parse_site_latest_json(r#"{"version":"1.5.1","tag":"v1.5.1"}"#),
            Some("1.5.1".into())
        );
        assert_eq!(
            parse_site_latest_json(r#"{"tag":"v1.6.0"}"#),
            Some("1.6.0".into())
        );
        assert_eq!(
            parse_site_latest_json(r#"{"version":"1.6.0-beta.1"}"#),
            None
        );
    }

    #[test]
    fn compares_windows_appdata_paths_for_cross_account_uac() {
        assert!(!paths_differ_win(
            r"C:\Users\Alice\AppData\Local\",
            r"c:/users/alice/appdata/local"
        ));
        assert!(paths_differ_win(
            r"C:\Users\Alice\AppData\Local",
            r"C:\Users\AdminBob\AppData\Local"
        ));
    }

    #[test]
    fn redacts_pii_usernames_while_preserving_public_paths() {
        let roots = vec![
            (
                r"C:\Users\Alice\AppData\Local".to_string(),
                "%LOCALAPPDATA%",
            ),
            (r"C:\Users\Alice".to_string(), "%USERPROFILE%"),
        ];
        let log = "[  1.2s] [settings] pkg_dir -> c:\\users\\alice\\appdata\\local\\com.github.chatgpt-installer\n\
                   [  2.4s] [local] selected msix: C:\\Users\\Alice\\Downloads\\ChatGPT-x64.msix\n\
                   [  3.1s] [other] admin path C:\\Users\\张三\\Desktop\\test.msix and D:/Users/John Doe/pkg.msix\n\
                   [  4.0s] [shared] C:\\Users\\Public\\Downloads\\ChatGPT-x64.msix";
        let out = redact_log_pii(log, &roots);
        assert!(!out.to_lowercase().contains("alice"));
        assert!(!out.contains("张三"));
        assert!(!out.contains("John Doe"));
        assert!(out.contains("%LOCALAPPDATA%\\com.github.chatgpt-installer"));
        assert!(out.contains("%USERPROFILE%\\Downloads\\ChatGPT-x64.msix"));
        assert!(out.contains(r"C:\Users\<REDACTED>\Desktop\test.msix"));
        assert!(out.contains("D:/Users/<REDACTED>/pkg.msix"));
        assert!(out.contains(r"C:\Users\Public\Downloads\ChatGPT-x64.msix"));
    }

    #[test]
    fn evaluates_update_check_confirmation_across_online_offline_and_etag() {
        // 1. 已安装但离线：不得伪造云端已确认状态
        let off_inst = evaluate_update_check(Some("26.1.0.0".into()), None, None, Lang::Zh);
        assert!(off_inst.installed);
        assert!(!off_inst.has_update);
        assert!(!off_inst.remote_confirmed);

        // 2. 未安装且离线：remote_confirmed=false
        let offline_missing = evaluate_update_check(None, None, None, Lang::En);
        assert!(!offline_missing.installed);
        assert!(!offline_missing.remote_confirmed);

        // 3. 未安装但 CDN 可达：remote_confirmed=true
        let online_missing = evaluate_update_check(
            None,
            None,
            Some(CdnInfo {
                version: Some("26.2.0.0".into()),
                etag: Some("\"e2\"".into()),
            }),
            Lang::Zh,
        );
        assert!(!online_missing.installed);
        assert!(online_missing.remote_confirmed);

        // 4. 版本号匹配已是最新：remote_confirmed=true, has_update=false
        let up_to_date = evaluate_update_check(
            Some("26.2.0.0".into()),
            None,
            Some(CdnInfo {
                version: Some("26.2.0.0".into()),
                etag: None,
            }),
            Lang::En,
        );
        assert!(!up_to_date.has_update);
        assert!(up_to_date.remote_confirmed);

        // 5. 无版本头时，一致的 ETag 可确认当前包，变化的 ETag 不能证明有新版。
        let rec = || {
            Some(InstallRecord {
                etag: Some("\"e1\"".into()),
                version: Some("26.1.0.0".into()),
            })
        };
        let etag_same = evaluate_update_check(
            Some("26.1.0.0".into()),
            rec(),
            Some(CdnInfo {
                version: None,
                etag: Some("\"e1\"".into()),
            }),
            Lang::Zh,
        );
        assert!(!etag_same.has_update);
        assert!(etag_same.remote_confirmed);

        let etag_changed = evaluate_update_check(
            Some("26.1.0.0".into()),
            rec(),
            Some(CdnInfo {
                version: None,
                etag: Some("\"e2\"".into()),
            }),
            Lang::Zh,
        );
        assert!(!etag_changed.has_update);
        assert!(!etag_changed.remote_confirmed);
        assert!(etag_changed.latest_version.is_none());
        assert!(etag_changed.note.contains("请稍后重新检查"));

        // 6. 本机版本曾通过外部渠道变更时，旧安装记录里的 ETag 失效，不可误判为已确认
        let drifted = evaluate_update_check(
            Some("26.3.0.0".into()),
            rec(),
            Some(CdnInfo {
                version: None,
                etag: Some("\"e1\"".into()),
            }),
            Lang::En,
        );
        assert!(!drifted.has_update);
        assert!(!drifted.remote_confirmed);
    }
}
