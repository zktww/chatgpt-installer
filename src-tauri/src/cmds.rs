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
use crate::download::{self, cmp_versions, head_cdn_info, DownloadInfo, DownloadState};
use crate::elevate::restart_elevated;
use crate::env_check::{check_env as run_env_check, EnvItem};
use crate::errors::AppError;
use crate::i18n::{current_lang, pick, resolve_lang, set_active_lang, window_title, Lang};
use crate::install::{
    chatgpt_running, emit_stage, emit_stage_ex, enable_sideloading, ensure_appx_services_ready,
    ensure_license, install_for_user, installed_app_version, provision_all_users,
    provision_all_users_strict, uninstall_package, LICENSE_FILE,
};
use crate::sys::is_admin;
use crate::verify::{verify_package as run_verify_package, VerifyInfo};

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
    pub pkg_dir_override: Mutex<Option<PathBuf>>,
    /// 原用户的 LOCALAPPDATA（--data-dir 透传）：跨用户提权时，
    /// 设置文件与安装记录写回原用户位置，而非管理员账号的 AppData。
    pub data_dir_override: Mutex<Option<PathBuf>>,
    /// 用户主动选择或拖入的本地外部 `.msix` 文件路径（--local-msix 透传，安装后绝不删除）。
    pub local_msix: Mutex<Option<PathBuf>>,
    /// 提权后待续跑的动作（--resume）：由前端加载完成后主动领取。
    pub resume_action: Mutex<Option<String>>,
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

fn set_local_msix_state(app: &AppHandle, val: Option<PathBuf>) {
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
    let bytes = std::fs::read(path).ok()?;
    let start = bytes.len().saturating_sub(keep);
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
    let line = format!("[{:>7.1}s] {}", started_at().elapsed().as_secs_f32(), line);
    if let Some(state) = app.try_state::<LogState>() {
        if let Ok(mut log) = state.mem.lock() {
            log.push_str(&line);
            log.push('\n');
            if log.len() > 200_000 {
                let mut cut = log.len() - 150_000;
                while !log.is_char_boundary(cut) {
                    cut += 1;
                }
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
    let dir = app.path().app_local_data_dir().map_err(|e| {
        AppError::new(
            "IO_ERROR",
            pick("无法确定数据目录", "Unable to locate app data directory"),
            e.to_string(),
        )
    })?;
    std::fs::create_dir_all(&dir).map_err(|e| {
        AppError::new(
            "IO_ERROR",
            pick("无法创建数据目录", "Unable to create app data directory"),
            e.to_string(),
        )
    })?;
    Ok(dir)
}

fn ensure_not_downloading(app: &AppHandle) -> Result<(), AppError> {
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

/// 设置自定义下载目录（手动输入兜底）：校验绝对路径、可创建、可写后持久化。
#[tauri::command]
pub fn set_pkg_dir(app: AppHandle, path: String) -> Result<String, AppError> {
    ensure_not_downloading(&app)?;
    let dir = crate::settings::save_custom_dir(&app, &path)?;
    push_log(&app, &format!("[settings] pkg_dir -> {}", dir.display()));
    Ok(dir.to_string_lossy().into())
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
        let dir = crate::settings::save_custom_dir(&app, &path.to_string_lossy())?;
        push_log(&app, &format!("[settings] pkg_dir -> {}", dir.display()));
        Ok(Some(dir.to_string_lossy().into()))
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
fn active_msix_target(app: &AppHandle) -> Result<(PathBuf, bool), AppError> {
    if let Some(local) = local_msix_override(app) {
        return Ok((local, true));
    }
    Ok((download::resolve_target(app)?.1, false))
}

async fn blocking<T, F>(f: F) -> Result<T, AppError>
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
    pub version: &'static str,
    pub arch: &'static str,
    pub admin: bool,
    pub cross_account_admin: bool,
    pub auto_update_running: bool,
    pub check_self_update: bool,
    pub keep_msix: bool,
    pub language: String,
    pub effective_lang: &'static str,
    pub local_msix: Option<String>,
}

#[tauri::command]
pub fn app_info(app: AppHandle) -> AppInfo {
    let language = crate::settings::load_language(&app);
    let effective = resolve_lang(&language);
    set_active_lang(effective);
    AppInfo {
        version: env!("CARGO_PKG_VERSION"),
        arch: crate::sys::native_arch(),
        admin: is_admin(),
        cross_account_admin: is_cross_account_elevation(&app),
        auto_update_running: crate::autoupdate::is_running(),
        check_self_update: crate::settings::load_check_self_update(&app),
        keep_msix: crate::settings::load_keep_msix(&app),
        language,
        effective_lang: effective.as_str(),
        local_msix: local_msix_override(&app).map(|p| p.to_string_lossy().into_owned()),
    }
}

/// 前端完成首帧渲染后主动通知后端显示主窗口（消除深色模式下 WebView2 启动白闪）。
#[tauri::command]
pub fn show_window(app: AppHandle) {
    if !crate::autoupdate::is_running() {
        crate::autoupdate::reveal_initial(&app);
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
pub async fn check_env(app: AppHandle) -> Result<Vec<EnvItem>, AppError> {
    blocking(move || {
        let items = run_env_check(&app);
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

/// 下载前的准备（后台线程执行，含网络请求）：
/// 解析目标；本地已有完整包时确认它与云端一致，过期则删掉重新下载。
pub(crate) fn prepare_download(
    app: &AppHandle,
) -> Result<(String, PathBuf, Option<u64>), AppError> {
    let (url, dest) = download::resolve_target(app)?;
    if dest.exists() {
        if download::is_local_stale(&url, &dest) {
            push_log(app, "[download] local package is outdated, re-downloading");
            let _ = std::fs::remove_file(&dest);
            let _ = std::fs::remove_file(dest.with_extension("etag"));
            let _ = std::fs::remove_file(download::segments_meta_path(&dest));
        } else {
            let total = std::fs::metadata(&dest).map(|m| m.len()).unwrap_or(0);
            return Ok((url, dest, Some(total)));
        }
    }
    Ok((url, dest, None))
}

#[tauri::command]
pub async fn start_download(app: AppHandle) -> Result<DownloadInfo, AppError> {
    // 进入在线下载流程时清除本地外部包覆盖，避免后续校验/安装指向旧的本地包
    set_local_msix_state(&app, None);
    {
        let state: State<DownloadState> = app.state();
        if state.running.swap(true, Ordering::SeqCst) {
            return Err(AppError::busy());
        }
        state.cancel.store(false, Ordering::SeqCst);
        state.paused.store(false, Ordering::SeqCst);
    }

    let app_prep = app.clone();
    let prepared = blocking(move || prepare_download(&app_prep)).await;
    let (url, dest, complete) = match prepared {
        Ok(t) => t,
        Err(e) => {
            app.state::<DownloadState>()
                .running
                .store(false, Ordering::SeqCst);
            return Err(e);
        }
    };
    if let Some(total) = complete {
        app.state::<DownloadState>()
            .running
            .store(false, Ordering::SeqCst);
        push_log(
            &app,
            &format!("[download] already complete: {}", dest.display()),
        );
        return Ok(DownloadInfo {
            url,
            dest: dest.to_string_lossy().into(),
            resumed_from: total,
            total,
            complete: true,
        });
    }

    let resumed_from = download::resumed_bytes(&dest);
    push_log(
        &app,
        &format!(
            "[download] start {} -> {} (resume from {})",
            url,
            dest.display(),
            resumed_from
        ),
    );
    let url2 = url.clone();
    let dest2 = dest.clone();
    let app2 = app.clone();
    std::thread::spawn(move || {
        let result = download::run_download(&app2, &url2, &dest2);
        let state: State<DownloadState> = app2.state();
        state.running.store(false, Ordering::SeqCst);
        match result {
            Ok(total) => {
                push_log(&app2, &format!("[download] done, {} bytes", total));
                let _ = app2.emit("download-done", serde_json::json!({ "total": total }));
            }
            Err(e) if e.code == "PAUSED" => {
                push_log(&app2, "[download] paused by user");
                let _ = app2.emit("download-paused", serde_json::json!({}));
            }
            Err(e) => {
                push_log(&app2, &format!("[download] error: {} {}", e, e.hint));
                let _ = app2.emit("download-error", e);
            }
        }
    });

    Ok(DownloadInfo {
        url,
        dest: dest.to_string_lossy().into(),
        resumed_from,
        total: 0,
        complete: false,
    })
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
pub fn discard_package(app: AppHandle) -> Result<(), AppError> {
    ensure_not_downloading(&app)?;
    set_local_msix_state(&app, None);
    let msix = download::resolve_target(&app)?.1;
    for p in [
        msix.clone(),
        msix.with_extension("part"),
        msix.with_extension("etag"),
        download::segments_meta_path(&msix),
    ] {
        let _ = std::fs::remove_file(&p);
    }
    push_log(&app, "[download] local package discarded");
    Ok(())
}

/* ---------------- 校验 ---------------- */

#[tauri::command]
pub async fn verify_package(app: AppHandle) -> Result<VerifyInfo, AppError> {
    blocking(move || {
        let (path, is_local) = active_msix_target(&app)?;
        push_log(
            &app,
            &format!("[verify] {} (external_local={is_local})", path.display()),
        );
        match run_verify_package(&path) {
            Ok(info) => {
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
                push_log(&app, &format!("[verify] failed: {} {}", e, e.hint));
                Err(e)
            }
        }
    })
    .await
}

/* ---------------- 安装 ---------------- */

/// 安装成功后的文件清理策略：
/// 1. 用户外部选择的本地 `.msix` 文件：绝不删除或改动原目录文件；
/// 2. 在线下载包：始终清理临时 `.part`、`.segments.json` 与临时 `ChatGPT-License.xml`；
///    若用户在设置中开启了「安装后保留安装包」（`keep_msix=true`），则保留完整 `.msix` 与 `.etag`。
fn cleanup_package_files(app: &AppHandle, msix: &Path, is_external_local: bool) {
    if let Ok(dir) = pkg_dir(app) {
        let _ = std::fs::remove_file(dir.join(LICENSE_FILE));
    }
    if is_external_local {
        push_log(app, "[install] external local package left untouched");
        return;
    }

    for p in [
        msix.with_extension("part"),
        download::segments_meta_path(msix),
    ] {
        let _ = std::fs::remove_file(&p);
    }
    if let Some(dir) = msix.parent() {
        let _ = std::fs::remove_file(dir.join(LICENSE_FILE));
    }

    if crate::settings::load_keep_msix(app) {
        push_log(
            app,
            &format!("[install] kept downloaded package at {}", msix.display()),
        );
    } else {
        let _ = std::fs::remove_file(msix);
        let _ = std::fs::remove_file(msix.with_extension("etag"));
        push_log(app, "[install] package files cleaned");
    }
}

/// 安装成功后记录包 ETag 与版本，供“检查更新”对比云端。
fn record_install(app: &AppHandle, msix: &Path, is_external_local: bool, version: &str) {
    let etag = if is_external_local {
        None
    } else {
        std::fs::read_to_string(msix.with_extension("etag"))
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };
    crate::settings::save_install_record(app, etag.as_deref(), version);
    push_log(
        app,
        &format!("[install] recorded version {} etag {:?}", version, etag),
    );
}

fn register_package(app: &AppHandle, msix: &Path, force_shutdown: bool) -> Result<(), AppError> {
    emit_stage(
        app,
        1,
        pick(
            "正在为当前用户注册应用包…",
            "Registering app package for current user…",
        ),
    );
    let mut result = install_for_user(msix, force_shutdown);

    // 若因系统禁用旁加载（0x80073CFD）失败且当前已提权，自动开启旁加载策略后重试一次
    if matches!(&result, Err(e) if e.code == "0x80073CFD") && is_admin() {
        match enable_sideloading() {
            Ok(()) => {
                push_log(
                    app,
                    "[install] enabled AppModelUnlock AllowAllTrustedApps=1, retrying",
                );
                result = install_for_user(msix, force_shutdown);
            }
            Err(unlock_err) => {
                push_log(
                    app,
                    &format!("[install] enable sideloading failed: {unlock_err}"),
                );
            }
        }
    }

    // 进程可能在检测后启动，捕获 0x80073D02 交由前端弹出确认弹窗
    if matches!(&result, Err(e) if !force_shutdown && e.code == "0x80073D02") {
        return Err(AppError::chatgpt_running());
    }

    result
}

/// 解析整机预置用的离线授权文件路径：
/// 若本地 `.msix` 同目录已随附 `ChatGPT-License.xml`（完全离线部署场景），直接复用；
/// 否则下载到可写的 `pkg_dir(app)`（避免只读 U 盘/网络共享目录写入失败）。
fn resolve_provision_license(
    app: &AppHandle,
    msix: &Path,
    is_external_local: bool,
) -> Result<PathBuf, AppError> {
    if is_external_local {
        if let Some(parent) = msix.parent() {
            let sibling = parent.join(LICENSE_FILE);
            if sibling.is_file() {
                return Ok(sibling);
            }
        }
    }
    let dir = pkg_dir(app)?;
    ensure_license(app, &dir)
}

struct StageDirGuard(PathBuf);

impl Drop for StageDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// 跨账号管理员提权安装：
/// 将原用户目录中的 `.msix` 与离线授权文件安全暂存至 `%ProgramData%` 下的独立临时目录并二次验签，
/// 随后直接执行整机预置（`Add-AppxProvisionedPackage`），避免把应用错装到管理员个人账号名下或遭遇跨目录权限隔离。
fn install_cross_account_provisioned(
    app: &AppHandle,
    msix: &Path,
    is_external_local: bool,
    force_shutdown: bool,
) -> Result<VerifyInfo, AppError> {
    if force_shutdown {
        let _ = crate::ps::run(
            "Get-Process -Name 'ChatGPT','codex' -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue",
        );
    }

    let (_, _, gpo_allow, unlock_allow) = crate::env_check::inspect_appx_state();
    if gpo_allow == Some(0) || unlock_allow == Some(0) {
        if let Err(e) = enable_sideloading() {
            push_log(app, &format!("[install] cross-account unlock note: {e}"));
        }
    }

    let prog_data = std::env::var_os("ProgramData")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"));
    let stage_dir = prog_data
        .join("com.github.chatgpt-installer")
        .join(format!("stage-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&stage_dir);
    std::fs::create_dir_all(&stage_dir).map_err(|e| {
        AppError::new(
            "STAGE_FAILED",
            pick(
                "无法创建公共安装暂存目录",
                "Unable to create ProgramData staging folder",
            ),
            e.to_string(),
        )
    })?;
    let _stage_guard = StageDirGuard(stage_dir.clone());

    emit_stage(
        app,
        0,
        pick(
            "正在将安装包准备至公共暂存目录…",
            "Staging package into shared provisioning folder…",
        ),
    );
    let staged_msix = stage_dir.join("ChatGPT.msix");
    std::fs::copy(msix, &staged_msix).map_err(|e| {
        AppError::new(
            "STAGE_FAILED",
            pick(
                "无法将安装包复制到暂存目录",
                "Unable to copy package to staging folder",
            ),
            e.to_string(),
        )
    })?;

    emit_stage(
        app,
        0,
        pick("正在核验暂存安装包签名…", "Verifying staged package…"),
    );
    // 对暂存副本执行完整四重验签，消除跨目录复制的 TOCTOU 风险
    let staged_info = run_verify_package(&staged_msix)?;
    push_log(
        app,
        &format!(
            "[install] verified staged {} {} ({} bytes, external_local={})",
            staged_info.identity, staged_info.version, staged_info.size, is_external_local
        ),
    );

    let src_license = resolve_provision_license(app, msix, is_external_local)?;
    let staged_license = stage_dir.join(LICENSE_FILE);
    std::fs::copy(&src_license, &staged_license).map_err(|e| {
        AppError::new(
            "STAGE_FAILED",
            pick(
                "无法准备离线授权文件",
                "Unable to stage offline license file",
            ),
            e.to_string(),
        )
    })?;

    emit_stage_ex(
        app,
        1,
        pick(
            "跨账号提权：跳过管理员个人账户注册",
            "Cross-account elevation: skipped admin profile registration",
        ),
        true,
    );
    emit_stage(
        app,
        2,
        pick(
            "正在为整机所有用户预置安装…",
            "Provisioning package for all users on this PC…",
        ),
    );

    let mut prov = provision_all_users_strict(&staged_msix, &staged_license);
    if matches!(&prov, Err(e) if e.code == "0x80073CFD") && enable_sideloading().is_ok() {
        push_log(
            app,
            "[install] enabled sideloading after 0x80073CFD, retrying provisioning",
        );
        prov = provision_all_users_strict(&staged_msix, &staged_license);
    }
    prov?;
    Ok(staged_info)
}

/// 安装主流程（后台线程执行）：
/// 1. 未确认关闭且检测到 ChatGPT 运行时，立即返回 `CHATGPT_RUNNING` 由前端应用内弹窗确认；
/// 2. 强制安全校验（签名/发布者/包身份/架构），任何实际安装入口都必须通过；
/// 3. 已提权：自动恢复被禁用的部署服务；跨账号提权走整机安全暂存预置，同账号提权走当前用户注册 + 整机预置；
/// 4. 未提权：先尝试免提权为当前用户安装，失败且疑似权限或服务禁用问题时才要求提权。
pub(crate) fn install_flow(app: &AppHandle, force_shutdown: bool) -> Result<(), AppError> {
    let (msix, is_external_local) = active_msix_target(app)?;
    let cross_account = is_cross_account_elevation(app);
    if !msix.exists() {
        if cross_account {
            return Err(AppError::new(
                "CROSS_ACCOUNT_PATH_UNREACHABLE",
                pick(
                    "提权后的管理员会话无法访问安装包路径",
                    "Elevated administrator session cannot access package path",
                ),
                pick(
                    "安装包可能位于原账号专属的映射网络盘或受限目录。请将 .msix 文件复制到本机公共目录（如 C:\\Users\\Public\\Downloads）后重试。",
                    "The package may reside on a per-user mapped network drive. Copy the .msix file to a shared local folder (e.g. C:\\Users\\Public\\Downloads) and retry.",
                ),
            ));
        }
        return Err(AppError::new(
            "NO_PACKAGE",
            pick("找不到安装包", "Package file not found"),
            pick(
                "请先完成下载或选择有效的本地 .msix 文件。",
                "Please finish downloading or select a valid local .msix file first.",
            ),
        ));
    }
    if !force_shutdown && chatgpt_running() == Some(true) {
        return Err(AppError::chatgpt_running());
    }

    if is_admin() {
        let restored = ensure_appx_services_ready();
        if !restored.is_empty() {
            push_log(
                app,
                &format!(
                    "[install] restored disabled services: {}",
                    restored.join(", ")
                ),
            );
        }

        if cross_account {
            let staged_info =
                install_cross_account_provisioned(app, &msix, is_external_local, force_shutdown)?;
            emit_stage(app, 3, pick("安装完成", "Installation complete"));
            push_log(app, "[install] success (cross-account provisioned)");
            record_install(app, &msix, is_external_local, &staged_info.version);
            cleanup_package_files(app, &msix, is_external_local);
            return Ok(());
        }
    }

    let info = run_verify_package(&msix)?;
    push_log(
        app,
        &format!(
            "[install] verified {} {} ({} bytes, external_local={})",
            info.identity, info.version, info.size, is_external_local
        ),
    );

    if is_admin() {
        register_package(app, &msix, force_shutdown)?;
        emit_stage(
            app,
            2,
            pick("正在为所有用户预置…", "Provisioning for all users…"),
        );
        match resolve_provision_license(app, &msix, is_external_local) {
            Ok(license) => {
                for w in provision_all_users(&msix, &license) {
                    push_log(app, &format!("[install] warning: {}", w));
                    let _ = app.emit("install-warning", w);
                }
            }
            Err(e) => {
                let w = match current_lang() {
                    Lang::Zh => format!("整机预置跳过（授权文件获取失败）：{e}"),
                    Lang::En => {
                        format!("Machine-wide provisioning skipped (license fetch failed): {e}")
                    }
                };
                push_log(app, &format!("[install] warning: {}", w));
                let _ = app.emit("install-warning", w);
            }
        }
        emit_stage(app, 3, pick("安装完成", "Installation complete"));
        push_log(app, "[install] success (elevated)");
        record_install(app, &msix, is_external_local, &info.version);
        cleanup_package_files(app, &msix, is_external_local);
        return Ok(());
    }

    let registered = register_package(app, &msix, force_shutdown);
    match registered {
        Ok(()) => {
            emit_stage_ex(
                app,
                2,
                pick(
                    "普通权限下跳过整机预置（不影响使用）",
                    "Skipped machine-wide provisioning (standard user)",
                ),
                true,
            );
            emit_stage(app, 3, pick("安装完成", "Installation complete"));
            push_log(app, "[install] success (per-user, no elevation)");
            record_install(app, &msix, is_external_local, &info.version);
            cleanup_package_files(app, &msix, is_external_local);
            Ok(())
        }
        Err(e)
            if e.is_elevation_error()
                || (matches!(e.code.as_str(), "0x80073CF9" | "0x80070422")
                    && crate::env_check::has_disabled_appx_service()) =>
        {
            push_log(
                app,
                &format!("[install] per-user install needs elevation: {}", e),
            );
            Err(AppError::need_elevation())
        }
        Err(e) => Err(e),
    }
}

#[tauri::command]
pub async fn install_package(app: AppHandle, force_shutdown: Option<bool>) -> Result<(), AppError> {
    blocking(move || {
        let result = install_flow(&app, force_shutdown.unwrap_or(false));
        match &result {
            Err(e) if e.code == "CHATGPT_RUNNING" => {
                push_log(&app, "[install] ChatGPT is running, awaiting confirmation")
            }
            Err(e) => push_log(&app, &format!("[install] failed: {} {}", e, e.hint)),
            Ok(()) => {}
        }
        result
    })
    .await
}

/// 提权重启。action: "install" | "install-force" | "uninstall" | "uninstall-data"。
/// 会把当前用户的安装包目录、原用户数据目录以及用户所选的外部本地 `.msix` 路径透传给提权后的进程。
#[tauri::command]
pub async fn restart_elevated_cmd(app: AppHandle, action: String) -> Result<(), AppError> {
    if !matches!(
        action.as_str(),
        "install" | "install-force" | "uninstall" | "uninstall-data"
    ) {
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
    remove_data: bool,
) -> Result<Vec<String>, AppError> {
    if !is_admin() {
        return Err(AppError::need_elevation());
    }
    blocking(move || {
        push_log(
            &app,
            &format!("[uninstall] begin (remove_data={})", remove_data),
        );
        let warnings = uninstall_package(&app, remove_data)?;
        for w in &warnings {
            push_log(&app, &format!("[uninstall] warning: {}", w));
        }
        push_log(&app, "[uninstall] done");
        Ok(warnings)
    })
    .await
}

/* ---------------- 检查更新 ---------------- */

#[derive(Debug, Clone, Serialize)]
pub struct UpdateCheck {
    pub installed: bool,
    pub installed_version: Option<String>,
    pub latest_version: Option<String>,
    pub has_update: bool,
    pub remote_confirmed: bool,
    pub note: String,
}

#[tauri::command]
pub async fn check_update(app: AppHandle) -> Result<UpdateCheck, AppError> {
    blocking(move || run_check_update(&app)).await
}

pub(crate) fn evaluate_update_check(
    installed_version: Option<String>,
    record: Option<crate::settings::InstallRecord>,
    cdn: Option<crate::download::CdnInfo>,
    lang: Lang,
) -> UpdateCheck {
    let Some(ver) = installed_version else {
        let remote_confirmed = cdn.is_some();
        let latest_version = cdn.and_then(|i| i.version);
        let note = match (&latest_version, lang) {
            (Some(v), Lang::Zh) => {
                format!("官方最新可用版本 v{v} · 支持在线直装或拖入本地 .msix")
            }
            (Some(v), Lang::En) => {
                format!("Latest official release v{v} · Install online or drop a local .msix")
            }
            (None, _) => String::from(crate::i18n::tr(
                lang,
                "本机尚未安装 ChatGPT",
                "ChatGPT is not installed on this PC",
            )),
        };
        return UpdateCheck {
            installed: false,
            installed_version: None,
            latest_version,
            has_update: false,
            remote_confirmed,
            note,
        };
    };

    let record_ver = record.as_ref().and_then(|r| r.version.as_deref());
    let version_drifted = record_ver.is_some_and(|rv| rv != ver);
    let suffix = match (record_ver.filter(|rv| *rv != ver), lang) {
        (Some(rv), Lang::Zh) => {
            format!("（本工具上次安装的是 v{rv}，可能已通过其他渠道更新）")
        }
        (Some(rv), Lang::En) => {
            format!(" (last installed v{rv} via this tool; updated elsewhere)")
        }
        (None, _) => String::new(),
    };

    let Some(info) = cdn else {
        return UpdateCheck {
            installed: true,
            installed_version: Some(ver.clone()),
            latest_version: None,
            has_update: false,
            remote_confirmed: false,
            note: match lang {
                Lang::Zh => format!("本机已安装 v{ver}，暂时无法获取云端版本{suffix}"),
                Lang::En => {
                    format!("Installed v{ver}; unable to reach OpenAI CDN right now{suffix}")
                }
            },
        };
    };

    if let Some((cdn_ver, ord)) = info
        .version
        .and_then(|v| cmp_versions(&v, &ver).map(|ord| (v, ord)))
    {
        let (has_update, note) = match ord {
            std::cmp::Ordering::Greater => (
                true,
                match lang {
                    Lang::Zh => format!("发现新版本 v{cdn_ver}（本机 v{ver}）{suffix}"),
                    Lang::En => format!("Update available: v{cdn_ver} (installed v{ver}){suffix}"),
                },
            ),
            _ => (
                false,
                match lang {
                    Lang::Zh => format!("本机 v{ver} 已是最新{suffix}"),
                    Lang::En => format!("Installed v{ver} is up to date{suffix}"),
                },
            ),
        };
        return UpdateCheck {
            installed: true,
            installed_version: Some(ver),
            latest_version: Some(cdn_ver),
            has_update,
            remote_confirmed: true,
            note,
        };
    }

    let stored_etag = if version_drifted {
        None
    } else {
        record.and_then(|r| r.etag)
    };
    let (has_update, remote_confirmed, note) = match (info.etag, stored_etag) {
        (Some(cur), Some(stored)) if cur == stored => (
            false,
            true,
            match lang {
                Lang::Zh => format!("本机 v{ver} 已是最新{suffix}"),
                Lang::En => format!("Installed v{ver} is up to date{suffix}"),
            },
        ),
        (Some(_), Some(_)) => (
            true,
            true,
            match lang {
                Lang::Zh => format!("云端安装包有更新（本机 v{ver}）{suffix}"),
                Lang::En => format!("New package detected on CDN (installed v{ver}){suffix}"),
            },
        ),
        _ => (
            false,
            false,
            match lang {
                Lang::Zh => {
                    format!("本机已安装 v{ver}，无法判断是否有新版，可重新安装以确保最新{suffix}")
                }
                Lang::En => format!(
                    "Installed v{ver}; reinstall anytime to ensure the latest build{suffix}"
                ),
            },
        ),
    };
    UpdateCheck {
        installed: true,
        installed_version: Some(ver),
        latest_version: None,
        has_update,
        remote_confirmed,
        note,
    }
}

pub(crate) fn run_check_update(app: &AppHandle) -> Result<UpdateCheck, AppError> {
    let lang = current_lang();
    let url = msix_url_for_arch(crate::sys::native_arch()).ok_or_else(|| {
        AppError::new(
            "NO_PACKAGE",
            pick("不支持的 CPU 架构", "Unsupported CPU architecture"),
            pick(
                "当前架构没有对应的官方安装包。",
                "No official package is available for this CPU architecture.",
            ),
        )
    })?;
    let installed_version = installed_app_version();
    let record = if installed_version.is_some() {
        crate::settings::load_install_record(app)
    } else {
        None
    };
    let cdn = if installed_version.is_none() && crate::autoupdate::is_running() {
        None
    } else {
        head_cdn_info(url)
    };
    Ok(evaluate_update_check(installed_version, record, cdn, lang))
}

/* ---------------- 定时自动更新 ---------------- */

#[tauri::command]
pub async fn get_auto_update(
    app: AppHandle,
) -> Result<crate::autoupdate::AutoUpdateInfo, AppError> {
    blocking(move || Ok(crate::autoupdate::get(&app))).await
}

#[tauri::command]
pub async fn set_auto_update(
    app: AppHandle,
    mode: String,
) -> Result<crate::autoupdate::AutoUpdateInfo, AppError> {
    blocking(move || crate::autoupdate::set(&app, &mode)).await
}

/* ---------------- 安装助手自身版本提醒与官方站点 ---------------- */

#[derive(Debug, Clone, Serialize)]
pub struct SelfUpdateInfo {
    pub enabled: bool,
    pub current_version: &'static str,
    pub latest_version: Option<String>,
    pub has_update: bool,
}

#[derive(Debug, Deserialize)]
struct SiteLatestPayload {
    #[serde(default)]
    version: Option<String>,
    #[serde(default)]
    tag: Option<String>,
}

/// 清洗并校验纯数字点分版本号（如 `"v1.5.1"` -> `Some("1.5.1")`；预发布如 `"1.6.0-rc1"` 返回 `None`）。
pub(crate) fn clean_version_tag(raw: &str) -> Option<String> {
    let ver = raw.trim().trim_start_matches(['v', 'V']);
    if ver.is_empty() {
        return None;
    }
    cmp_versions(ver, "0.0.0")?;
    Some(ver.to_string())
}

/// 解析官网 `/api/latest` JSON 响应中的最新安装助手版本号。
pub(crate) fn parse_site_latest_json(raw: &str) -> Option<String> {
    let payload: SiteLatestPayload = serde_json::from_str(raw).ok()?;
    payload
        .version
        .as_deref()
        .and_then(clean_version_tag)
        .or_else(|| payload.tag.as_deref().and_then(clean_version_tag))
}

/// 从 GitHub `/releases/latest` 的 302 `Location` 头中提取正式版本号（去掉前导 `v`/`V`）。
pub(crate) fn parse_release_tag(location: &str) -> Option<String> {
    let (_, tail) = location.trim().split_once("/releases/tag/")?;
    let raw_tag = tail.split(['?', '#', '/']).next()?;
    clean_version_tag(raw_tag)
}

/// 优先请求官网边缘高速接口 `installer.zktww.cn/api/latest`（国内毫秒级可达），失败或超时回退 GitHub Releases。
fn fetch_latest_self_version() -> Option<String> {
    let ua = concat!("chatgpt-installer/", env!("CARGO_PKG_VERSION"));
    if let Ok(site_client) = reqwest::blocking::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(3))
        .timeout(std::time::Duration::from_secs(4))
        .user_agent(ua)
        .build()
    {
        if let Ok(resp) = site_client.get(SITE_LATEST_API_URL).send() {
            if resp.status().is_success() {
                if let Ok(body) = resp.text() {
                    if let Some(ver) = parse_site_latest_json(&body) {
                        return Some(ver);
                    }
                }
            }
        }
    }

    let gh_client = reqwest::blocking::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(std::time::Duration::from_secs(4))
        .timeout(std::time::Duration::from_secs(5))
        .user_agent(ua)
        .build()
        .ok()?;
    let resp = gh_client.head(REPO_RELEASES_LATEST_URL).send().ok()?;
    if !resp.status().is_redirection() {
        return None;
    }
    let loc = resp
        .headers()
        .get(reqwest::header::LOCATION)?
        .to_str()
        .ok()?;
    parse_release_tag(loc)
}

#[tauri::command]
pub async fn check_self_update(app: AppHandle) -> Result<SelfUpdateInfo, AppError> {
    blocking(move || {
        let enabled = crate::settings::load_check_self_update(&app);
        let current_version = env!("CARGO_PKG_VERSION");
        if !enabled {
            return Ok(SelfUpdateInfo {
                enabled: false,
                current_version,
                latest_version: None,
                has_update: false,
            });
        }
        let latest_version = fetch_latest_self_version();
        let has_update = latest_version
            .as_deref()
            .and_then(|latest| cmp_versions(latest, current_version))
            .is_some_and(|ord| ord == std::cmp::Ordering::Greater);
        if let Some(ref latest) = latest_version {
            push_log(
                &app,
                &format!(
                    "[self-update] latest=v{latest} current=v{current_version} has_update={has_update}"
                ),
            );
        }
        Ok(SelfUpdateInfo {
            enabled: true,
            current_version,
            latest_version,
            has_update,
        })
    })
    .await
}

#[tauri::command]
pub fn set_self_update_check(app: AppHandle, enabled: bool) -> Result<(), AppError> {
    crate::settings::save_check_self_update(&app, enabled)?;
    push_log(&app, &format!("[settings] check_self_update -> {enabled}"));
    Ok(())
}

/// 打开本项目官方网站或 GitHub 仓库页面（白名单：`"website"` | `"repo"` | `"releases"` | `"issues"`）。
#[tauri::command]
pub async fn open_repo_url(app: AppHandle, target: String) -> Result<(), AppError> {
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
pub fn launch_app(app: AppHandle) -> Result<(), AppError> {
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
        push_log(&app, "[app] launched ChatGPT");
        Ok(())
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

fn replace_ascii_ci(input: &str, needle: &str, replacement: &str) -> String {
    if needle.is_empty() || input.len() < needle.len() {
        return input.to_string();
    }
    let n_bytes = needle.as_bytes();
    let h_bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut last = 0usize;
    let mut i = 0usize;
    while i + n_bytes.len() <= h_bytes.len() {
        if input.is_char_boundary(i)
            && input.is_char_boundary(i + n_bytes.len())
            && h_bytes[i..i + n_bytes.len()].eq_ignore_ascii_case(n_bytes)
        {
            out.push_str(&input[last..i]);
            out.push_str(replacement);
            i += n_bytes.len();
            last = i;
        } else {
            i += 1;
        }
    }
    out.push_str(&input[last..]);
    out
}

fn redact_users_dir_segments(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut last = 0usize;
    let mut prev_alnum = false;

    for (i, ch) in input.char_indices() {
        if i < last {
            prev_alnum = ch.is_ascii_alphanumeric();
            continue;
        }
        let is_drive = ch.is_ascii_alphabetic() && !prev_alnum;
        prev_alnum = ch.is_ascii_alphanumeric();
        if !is_drive || i + 9 > bytes.len() {
            continue;
        }
        let sep_prefix = &bytes[i + 1..i + 9];
        let matched = sep_prefix.eq_ignore_ascii_case(b":\\users\\")
            || sep_prefix.eq_ignore_ascii_case(b":/users/");
        if !matched || !input.is_char_boundary(i + 9) {
            continue;
        }
        let seg_start = i + 9;
        let rest = &input[seg_start..];
        let line_bound = rest
            .find(['"', '\'', '\r', '\n', '\t'])
            .unwrap_or(rest.len());
        let token = &rest[..line_bound];
        let seg_len = if let Some(slash_pos) = token.find(['\\', '/']) {
            slash_pos
        } else {
            token
                .find(|c: char| c.is_whitespace() || matches!(c, ')' | ']' | ',' | ';'))
                .unwrap_or(token.len())
        };
        if seg_len == 0 {
            continue;
        }
        let seg = &token[..seg_len];
        let keep = matches!(
            seg.to_ascii_lowercase().as_str(),
            "public" | "default" | "default user" | "all users" | "<redacted>"
        );
        if !keep {
            out.push_str(&input[last..seg_start]);
            out.push_str("<REDACTED>");
            last = seg_start + seg_len;
        }
    }
    out.push_str(&input[last..]);
    out
}

/// 对导出的诊断日志做本地路径隐私脱敏，隐藏真实 Windows 用户名。
pub(crate) fn redact_log_pii(raw: &str, known_roots: &[(String, &'static str)]) -> String {
    let mut sorted: Vec<(String, &'static str)> = known_roots
        .iter()
        .filter_map(|(path, tag)| {
            let trimmed = path.trim().trim_end_matches(['\\', '/']).to_string();
            (trimmed.len() >= 4).then_some((trimmed, *tag))
        })
        .collect();
    // 长路径优先替换（例如先替换 `%LOCALAPPDATA%` 再替换 `%USERPROFILE%`）
    sorted.sort_by_key(|a| std::cmp::Reverse(a.0.len()));

    let mut text = raw.to_string();
    for (root, placeholder) in &sorted {
        let backslash = root.replace('/', "\\");
        let slash = root.replace('\\', "/");
        text = replace_ascii_ci(&text, &backslash, placeholder);
        if slash != backslash {
            text = replace_ascii_ci(&text, &slash, placeholder);
        }
    }
    redact_users_dir_segments(&text)
}

fn collect_redaction_roots(app: &AppHandle) -> Vec<(String, &'static str)> {
    let mut roots = Vec::new();
    if let Some(orig) = data_dir_override(app) {
        let s = orig.to_string_lossy().into_owned();
        if let Some(profile) = orig.parent().and_then(|p| p.parent()) {
            roots.push((profile.to_string_lossy().into_owned(), "%ORIG_USERPROFILE%"));
        }
        roots.push((s, "%ORIG_LOCALAPPDATA%"));
    }
    for (var, tag) in [
        ("LOCALAPPDATA", "%LOCALAPPDATA%"),
        ("APPDATA", "%APPDATA%"),
        ("USERPROFILE", "%USERPROFILE%"),
    ] {
        if let Ok(val) = std::env::var(var) {
            if !val.trim().is_empty() {
                roots.push((val, tag));
            }
        }
    }
    roots
}

fn diagnostic_header(app: &AppHandle) -> String {
    let (appx, clip, gpo, unlock) = crate::env_check::inspect_appx_state();
    format!(
        "===== Diagnostic Summary (PII Redacted) =====\n\
         Installer : v{} (arch={}, admin={}, cross_account={}, lang={})\n\
         OS        : {}\n\
         AppX      : AppXSvc={:?}, ClipSVC={:?}, GPO={:?}, Unlock={:?}\n\
         =============================================\n",
        env!("CARGO_PKG_VERSION"),
        crate::sys::native_arch(),
        is_admin(),
        is_cross_account_elevation(app),
        current_lang().as_str(),
        crate::env_check::os_summary_line(),
        appx,
        clip,
        gpo,
        unlock,
    )
}

/// 诊断日志：优先读落盘文件（含提权前后多个会话），读不到时用内存日志；输出前自动脱敏并附上环境摘要。
#[tauri::command]
pub fn get_last_log(app: AppHandle) -> Result<String, AppError> {
    let raw = log_path(&app)
        .and_then(|p| read_tail(&p, 200_000))
        .filter(|t| !t.trim().is_empty())
        .unwrap_or_else(|| {
            let state: State<LogState> = app.state();
            state.mem.lock().map(|l| l.clone()).unwrap_or_default()
        });
    if raw.trim().is_empty() {
        return Ok(String::new());
    }
    let roots = collect_redaction_roots(&app);
    let sanitized = redact_log_pii(&raw, &roots);
    Ok(format!("{}{}", diagnostic_header(&app), sanitized))
}

/// 退出程序：安装成功页的「关闭」按钮 / 自动关闭倒计时。
#[tauri::command]
pub fn exit_app(app: AppHandle) {
    push_log(&app, "[app] exit");
    app.exit(0);
}

#[cfg(test)]
mod tests {
    use super::{
        evaluate_update_check, parse_release_tag, parse_site_latest_json, paths_differ_win,
        redact_log_pii,
    };
    use crate::download::CdnInfo;
    use crate::i18n::Lang;
    use crate::settings::InstallRecord;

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

        // 5. 无版本头时回退 ETag：一致则已确认最新，不一致则已确认有更新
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
        assert!(etag_changed.has_update);
        assert!(etag_changed.remote_confirmed);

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
