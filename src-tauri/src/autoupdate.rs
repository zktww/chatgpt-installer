//! 可选的定时自动更新（默认关闭，由用户在「设置」中选择）。
//!
//! - 开启时：把本程序复制到固定位置（`<数据目录>\bin\`），再用「任务计划程序」
//!   为**当前用户**注册间隔 1、3 或 7 天的任务（普通权限、仅登录时运行、错过时间开机后补跑）；
//! - 到点以 `--auto-update` 启动：窗口保持隐藏，只检查官方版本；
//!   - notify：有新版才弹出本窗口，由用户决定；
//!   - auto：后台下载 → 校验 → 为当前用户安装；ChatGPT 正在运行、需要提权或出错时
//!     不强行处理，改为弹窗提醒；
//! - 关闭时：删除计划任务与复制的程序。
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::cmds::{pkg_dir, push_log, run_check_update};
use crate::env_check::has_enough_disk_space;
use crate::errors::AppError;
use crate::i18n::pick;
use crate::install::chatgpt_running;
use crate::transfer::Transfer;

/// 计划任务启动本程序时携带的参数
pub const ARG: &str = "--auto-update";
/// 计划任务名（纯 ASCII：NSIS 卸载钩子里也要用到，避免编码问题）
const TASK_NAME: &str = "ChatGPT Installer AutoUpdate";
/// 每日检查时间（本地时间）；错过时由 StartWhenAvailable 开机后补跑
const DAILY_AT: &str = "12:00:00";

/// 自动模式下界面是否已经弹出（弹出后不再自动退出进程）
static UI_SHOWN: AtomicBool = AtomicBool::new(false);
static RUNNING: AtomicBool = AtomicBool::new(false);

pub fn mark_running() {
    RUNNING.store(true, Ordering::SeqCst);
}

pub fn is_running() -> bool {
    RUNNING.load(Ordering::SeqCst)
}

pub fn is_ui_shown() -> bool {
    UI_SHOWN.load(Ordering::SeqCst)
}

/// 无头命令行模式下屏蔽前端首帧自动显示窗口。
pub fn suppress_initial_reveal() {
    UI_SHOWN.store(true, Ordering::SeqCst);
}

/// 正常启动时在前端完成首帧绘制后显示主窗口（避免深色模式下 WebView2 初始化白闪）。
/// 幂等：若已显示过则不做任何事。
pub fn reveal_initial(app: &AppHandle) {
    if UI_SHOWN.swap(true, Ordering::SeqCst) {
        return;
    }
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct AutoUpdateInfo {
    /// "off" | "notify" | "auto"
    pub mode: String,
    /// 计划任务是否确实存在（模式非 off 但任务被手动删掉时为 false）
    pub task_ok: bool,
    pub days: u8,
}

/* ---------------- 进程内状态 ---------------- */

/// 弹出主窗口（自动模式下需要用户介入时调用；单实例回调也会调用）。
pub fn show_main(app: &AppHandle) {
    UI_SHOWN.store(true, Ordering::SeqCst);
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
    // 让前端刷新欢迎页的版本状态
    let _ = app.emit("auto-update-show", serde_json::json!({}));
}

fn finish_silently(app: &AppHandle, reason: &str) {
    push_log(app, &format!("[auto] {reason}"));
    RUNNING.store(false, Ordering::SeqCst);
    if UI_SHOWN.load(Ordering::SeqCst) {
        let _ = app.emit("auto-update-show", serde_json::json!({}));
    } else {
        app.exit(0);
    }
}

fn finish_with_window(app: &AppHandle) {
    RUNNING.store(false, Ordering::SeqCst);
    show_main(app);
}

/* ---------------- 计划任务 ---------------- */

fn bin_dir(app: &AppHandle) -> Result<PathBuf, AppError> {
    Ok(crate::settings::default_data_dir(app)?.join("bin"))
}

/// 把当前程序复制到固定位置，返回计划任务要执行的路径。
/// 便携版可能被用户挪走或删除，所以不能直接用当前路径。
fn install_self_copy(app: &AppHandle) -> Result<PathBuf, AppError> {
    let dir = bin_dir(app)?;
    let cur = std::env::current_exe().map_err(crate::maintenance::io)?;
    let version = env!("CARGO_PKG_VERSION");
    let target = refresh_copy(&dir, &cur, version)?;
    // Never relabel an existing newer task, nor a task that opened its own UI.
    if cur.parent() != Some(dir.as_path())
        && std::fs::read_to_string(dir.join("version.txt")).is_ok_and(|stamp| stamp == version)
    {
        let kind = if cur.with_file_name("uninstall.exe").is_file() {
            "setup"
        } else {
            "portable"
        };
        let _ = crate::settings::update_settings(app, |v| {
            v["task_origin"] = serde_json::json!({"version":version,"kind":kind})
        });
    }
    Ok(target)
}

fn refresh_copy(dir: &Path, source: &Path, version: &str) -> Result<PathBuf, AppError> {
    use crate::maintenance::{io, sha256};
    use std::fs;
    use std::io::Write;

    fs::create_dir_all(dir).map_err(io)?;
    let target = dir.join("chatgpt-installer.exe");
    let marker = dir.join("version.txt");
    let source = fs::canonicalize(source).map_err(io)?;
    if fs::canonicalize(&target).is_ok_and(|current| current == source) {
        return Ok(target);
    }

    if target.is_file() {
        let installed = fs::read_to_string(&marker).unwrap_or_default();
        // Opening an older portable copy must not downgrade a newer task.
        // A matching marker alone cannot attest to an intact executable.
        match crate::download::cmp_versions(&installed, version) {
            Some(std::cmp::Ordering::Greater) => return Ok(target),
            Some(std::cmp::Ordering::Equal) if sha256(&source)? == sha256(&target)? => {
                return Ok(target);
            }
            _ => {}
        }
    }

    // Stage both files before touching the working executable. If Windows has
    // it locked, leave the previous copy and marker intact and report failure.
    let mut binary = tempfile::NamedTempFile::new_in(dir).map_err(io)?;
    std::io::copy(&mut fs::File::open(&source).map_err(io)?, &mut binary).map_err(io)?;
    binary.as_file().sync_all().map_err(io)?;
    let mut stamp = tempfile::NamedTempFile::new_in(dir).map_err(io)?;
    stamp.write_all(version.as_bytes()).map_err(io)?;
    stamp.as_file().sync_all().map_err(io)?;
    binary.persist(&target).map_err(|e| io(e.error))?;
    stamp.persist(&marker).map_err(|e| io(e.error))?;
    Ok(target)
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// 生成计划任务 XML（Task Scheduler 1.2 架构）。
fn task_xml(exe: &Path, user: Option<&str>, days: u8) -> String {
    let user_id = user
        .map(|u| format!("<UserId>{}</UserId>", xml_escape(u)))
        .unwrap_or_default();
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Description>定期检查 OpenAI 官方 ChatGPT 桌面版更新（ChatGPT 安装助手，可在程序右上角「设置」中关闭）</Description>
  </RegistrationInfo>
  <Triggers>
    <CalendarTrigger>
      <StartBoundary>2026-01-01T{at}</StartBoundary>
      <Enabled>true</Enabled>
      <ScheduleByDay><DaysInterval>{days}</DaysInterval></ScheduleByDay>
    </CalendarTrigger>
  </Triggers>
  <Principals>
    <Principal id="Author">{user_id}<LogonType>InteractiveToken</LogonType><RunLevel>LeastPrivilege</RunLevel></Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <StartWhenAvailable>true</StartWhenAvailable>
    <RunOnlyIfNetworkAvailable>true</RunOnlyIfNetworkAvailable>
    <ExecutionTimeLimit>PT4H</ExecutionTimeLimit>
    <Enabled>true</Enabled>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>{exe}</Command>
      <Arguments>{arg}</Arguments>
    </Exec>
  </Actions>
</Task>
"#,
        at = DAILY_AT,
        user_id = user_id,
        exe = xml_escape(&exe.to_string_lossy()),
        arg = ARG,
    )
}

#[cfg(windows)]
fn schtasks(args: &[&str]) -> Result<std::process::Output, AppError> {
    use std::os::windows::process::CommandExt;
    std::process::Command::new("schtasks.exe")
        .args(args)
        .creation_flags(crate::ps::NO_WINDOW)
        .output()
        .map_err(|e| {
            AppError::new(
                "TASK_FAILED",
                pick(
                    "无法调用任务计划程序",
                    "Unable to invoke Windows Task Scheduler",
                ),
                e.to_string(),
            )
        })
}

#[cfg(not(windows))]
fn schtasks(_args: &[&str]) -> Result<std::process::Output, AppError> {
    Err(AppError::new("UNSUPPORTED_OS", "仅支持 Windows", ""))
}

// Task names are machine-wide, even when the trigger runs as one user.
fn task_name() -> Result<&'static str, AppError> {
    static NAME: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    if let Some(name) = NAME.get() {
        return Ok(name);
    }
    let sid =
        crate::ps::text("[System.Security.Principal.WindowsIdentity]::GetCurrent().User.Value")?;
    if !sid.starts_with("S-1-") || !sid[4..].bytes().all(|c| c.is_ascii_digit() || c == b'-') {
        return Err(AppError::new(
            "TASK_FAILED",
            pick(
                "无法识别当前 Windows 账号",
                "Cannot identify current Windows account",
            ),
            "",
        ));
    }
    Ok(NAME.get_or_init(|| format!("{TASK_NAME} {sid}")))
}

fn task_exists() -> bool {
    let Ok(name) = task_name() else {
        return false;
    };
    schtasks(&["/Query", "/TN", name])
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn create_task(app: &AppHandle, exe: &Path, days: u8) -> Result<(), AppError> {
    let name = task_name()?;
    let user = match (std::env::var("USERDOMAIN"), std::env::var("USERNAME")) {
        (Ok(d), Ok(u)) if !d.is_empty() && !u.is_empty() => Some(format!("{d}\\{u}")),
        _ => None,
    };
    let xml = task_xml(exe, user.as_deref(), days);
    // schtasks /XML 要求 UTF-16 LE（带 BOM）
    let mut bytes = vec![0xFF, 0xFE];
    for u in xml.encode_utf16() {
        bytes.extend_from_slice(&u.to_le_bytes());
    }
    let file = bin_dir(app)?.join("autoupdate-task.xml");
    std::fs::write(&file, bytes).map_err(|e| {
        AppError::new(
            "IO_ERROR",
            pick("无法写入任务配置", "Unable to write scheduled task XML"),
            e.to_string(),
        )
    })?;
    let file_s = file.to_string_lossy().into_owned();
    let out = schtasks(&["/Create", "/TN", name, "/XML", &file_s, "/F"])?;
    let _ = std::fs::remove_file(&file);
    if !out.status.success() {
        return Err(AppError::new(
            "TASK_FAILED",
            pick("创建计划任务失败", "Failed to create scheduled task"),
            crate::ps::snippet(&out, 300),
        ));
    }
    remove_legacy_task();
    Ok(())
}

// Only migrate the old unscoped task if it points to this profile.
fn remove_legacy_task() {
    if schtasks(&["/Query", "/TN", TASK_NAME]).is_ok_and(|o| o.status.success()) {
        let _ = crate::ps::run(
            r#"
            $task = Get-ScheduledTask -TaskPath '\' -TaskName 'ChatGPT Installer AutoUpdate' -ErrorAction SilentlyContinue
            $exe = Join-Path $env:LOCALAPPDATA 'com.github.chatgpt-installer\bin\chatgpt-installer.exe'
            if ($task -and $task.Actions.Count -eq 1 -and $task.Actions[0].Execute -eq $exe) {
                $task | Unregister-ScheduledTask -Confirm:$false
            }"#,
        );
    }
}

fn delete_task() -> Result<(), AppError> {
    let name = task_name()?;
    if task_exists() {
        let out = schtasks(&["/Delete", "/TN", name, "/F"])?;
        if !out.status.success() {
            return Err(AppError::new(
                "TASK_FAILED",
                pick("无法删除计划任务", "Could not delete scheduled task"),
                crate::ps::snippet(&out, 200),
            ));
        }
    }
    remove_legacy_task();
    Ok(())
}

/* ---------------- 命令 ---------------- */

pub fn get(app: &AppHandle) -> AutoUpdateInfo {
    let mode = crate::settings::load_auto_update(app);
    let task_ok = mode != "off" && task_exists();
    AutoUpdateInfo {
        mode,
        task_ok,
        days: crate::settings::interval(app),
    }
}

pub fn set(app: &AppHandle, mode: &str, days: u8) -> Result<AutoUpdateInfo, AppError> {
    if !matches!(days, 1 | 3 | 7) {
        return Err(AppError::new(
            "BAD_INTERVAL",
            pick("检查周期无效", "Invalid check interval"),
            "1 / 3 / 7",
        ));
    }
    if crate::cmds::is_cross_account_elevation(app) {
        return Err(AppError::new(
            "TASK_ACCOUNT",
            pick(
                "请使用原账号打开安装助手修改定时更新",
                "Open the installer as the original user to change scheduled updates",
            ),
            "",
        ));
    }
    if !matches!(mode, "off" | "notify" | "auto") {
        return Err(AppError::new("BAD_MODE", "未知的自动更新模式", mode));
    }
    if mode == "off" {
        delete_task()?;
        if let Ok(dir) = bin_dir(app) {
            // 副本正在运行时删不掉，不影响：任务已删除，不会再被启动
            for name in [
                "chatgpt-installer.exe",
                "version.txt",
                "autoupdate-task.xml",
            ] {
                let _ = std::fs::remove_file(dir.join(name));
            }
            let _ = std::fs::remove_dir(dir);
        }
    } else {
        let exe = install_self_copy(app)?;
        create_task(app, &exe, days)?;
    }
    crate::settings::save_auto_update(app, mode, days)?;
    push_log(app, &format!("[auto] mode -> {mode}"));
    Ok(get(app))
}

/// 正常（有界面）启动时：已开启自动更新则刷新程序副本、补建被删掉的任务。
#[cfg(windows)]
pub fn refresh_on_startup(app: &AppHandle) {
    if crate::cmds::is_cross_account_elevation(app)
        || crate::settings::load_auto_update(app) == "off"
    {
        return;
    }
    match install_self_copy(app) {
        Ok(exe) if !task_exists() => {
            if let Err(e) = create_task(app, &exe, crate::settings::interval(app)) {
                push_log(app, &format!("[auto] re-create task failed: {e}"));
            }
        }
        Ok(_) => {}
        Err(e) => push_log(app, &format!("[auto] refresh self copy failed: {e}")),
    }
}

/* ---------------- 计划任务触发的后台流程 ---------------- */

mod runner;

struct ScheduledRun<'a> {
    app: &'a AppHandle,
    pending: runner::PendingSnapshot,
}

impl runner::Scheduler for ScheduledRun<'_> {
    fn check(&self, fresh: bool) -> Result<crate::cmds::UpdateCheck, AppError> {
        if fresh {
            crate::store::invalidate_all_sources(crate::sys::native_arch());
        }
        run_check_update(self.app)
    }

    fn interrupted(&self, mode: &str) -> bool {
        is_ui_shown() || crate::settings::load_auto_update(self.app) != mode
    }

    fn sleep_one_second(&self) {
        std::thread::sleep(std::time::Duration::from_secs(1));
    }

    fn pending(&self) -> bool {
        crate::cmds::local_msix_override(self.app).is_some()
            || crate::maintenance::pending(self.app)
                .is_some_and(|job| self.pending.blocks(&job, crate::maintenance::now()))
    }

    fn running(&self) -> Option<bool> {
        chatgpt_running()
    }

    fn preflight(&self) -> Result<(), AppError> {
        crate::install::check_policy()?;
        if !has_enough_disk_space(&pkg_dir(self.app)?) {
            return Err(AppError::new("DISK_SPACE", "Insufficient disk space", ""));
        }
        Ok(())
    }

    fn download(&self, expected: &str) -> Result<(), AppError> {
        Transfer::prepare(self.app)?
            .finish(Some(expected), crate::deployment::Scope::User)
            .map(|_| ())
    }

    fn install(&self, expected: &str) -> Result<crate::deployment::InstallResult, AppError> {
        crate::deployment::install_scheduled(self.app, expected)
    }
}

/// 计划任务触发：在后台线程中调用，窗口保持隐藏。
pub fn run(app: &AppHandle) {
    let mode = crate::settings::load_auto_update(app);
    push_log(app, &format!("[auto] triggered, mode={mode}"));
    if mode == "off" {
        // 设置已关闭但任务残留：顺手清理
        if let Err(e) = delete_task() {
            push_log(app, &format!("[auto] task cleanup failed: {e}"));
        }
        return finish_silently(app, "disabled");
    }

    let run = ScheduledRun {
        app,
        pending: runner::PendingSnapshot {
            original: crate::maintenance::pending(app),
            started: crate::maintenance::now(),
        },
    };
    let (outcome, version) = runner::execute(&run, &mode);
    let (status, code) = outcome.history();
    crate::maintenance::record(app, "scheduled", status, version.as_deref(), code);
    if let Some(job) = run
        .pending
        .expired_after(&outcome, crate::maintenance::now())
    {
        if let Err(err) = crate::maintenance::clear_matching_pending(app, job) {
            push_log(app, &format!("[auto] pending cleanup failed: {err}"));
        }
    }
    if outcome == runner::Outcome::Installed {
        notify_updated_toast(app, version.as_deref());
    }
    let reason = format!("{outcome:?} version={version:?}");
    if outcome.show_window() {
        push_log(app, &format!("[auto] {reason}"));
        finish_with_window(app);
    } else {
        finish_silently(app, &reason);
    }
}

fn build_toast_xml(title: &str, body: &str) -> String {
    format!(
        "<toast><visual><binding template=\"ToastGeneric\"><text>{}</text><text>{}</text></binding></visual><audio silent=\"true\"/></toast>",
        xml_escape(title),
        xml_escape(body),
    )
}

/// 后台静默更新成功后发送一条无声的 Windows 原生 Toast 通知（尽力而为，不阻塞退出）。
fn notify_updated_toast(app: &AppHandle, latest_ver: Option<&str>) {
    let title = pick("ChatGPT 已自动更新", "ChatGPT Updated Automatically");
    let body = match (latest_ver, crate::i18n::current_lang()) {
        (Some(v), crate::i18n::Lang::Zh) => format!("已在后台静默升级至官方最新版 v{v}。"),
        (Some(v), crate::i18n::Lang::En) => {
            format!("Silently updated to official release v{v} in the background.")
        }
        (None, crate::i18n::Lang::Zh) => "已在后台静默升级至官方最新版本。".to_string(),
        (None, crate::i18n::Lang::En) => {
            "Silently updated to the latest official release.".to_string()
        }
    };
    let xml = build_toast_xml(title, &body);
    #[cfg(windows)]
    {
        let script = format!(
            "try {{ \
               $null = [Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime]; \
               $null = [Windows.Data.Xml.Dom.XmlDocument, Windows.Data.Xml.Dom.XmlDocument, ContentType = WindowsRuntime]; \
               $d = New-Object Windows.Data.Xml.Dom.XmlDocument; \
               $d.LoadXml({}); \
               $t = [Windows.UI.Notifications.ToastNotification]::new($d); \
               try {{ [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier('{}').Show($t) }} \
               catch {{ [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier('{{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}}\\WindowsPowerShell\\v1.0\\powershell.exe').Show($t) }} \
             }} catch {{}}",
            crate::ps::quote_single(&xml),
            crate::constants::APP_AUMID,
        );
        if let Err(e) = crate::ps::run(&script) {
            push_log(app, &format!("[auto] toast skipped: {e}"));
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (app, xml);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scheduled_copy_recovers_same_version_damage_and_never_downgrades() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("bin");
        let src = temp.path().join("source.exe");
        std::fs::write(&src, b"first").unwrap();
        let target = refresh_copy(&dir, &src, "1.2.0").unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"first");
        std::fs::write(&target, b"other").unwrap();
        refresh_copy(&dir, &src, "1.2.0").unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"first");
        std::fs::write(&src, b"second").unwrap();
        refresh_copy(&dir, &src, "1.10.0").unwrap();
        std::fs::write(&src, b"first").unwrap();
        refresh_copy(&dir, &src, "1.2.0").unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"second");
        assert!(refresh_copy(&dir, &temp.path().join("missing"), "2.0.0").is_err());
        assert_eq!(std::fs::read(&target).unwrap(), b"second");
        assert_eq!(
            std::fs::read_to_string(dir.join("version.txt")).unwrap(),
            "1.10.0"
        );
        assert_eq!(refresh_copy(&dir, &target, "1.10.0").unwrap(), target);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
    }

    #[test]
    fn task_xml_escapes_path_and_has_arg() {
        let xml = task_xml(Path::new(r"C:\A&B\x.exe"), Some(r"PC\me"), 7);
        assert!(xml.contains("<DaysInterval>7</DaysInterval>"));
        assert!(xml.contains(r"<Command>C:\A&amp;B\x.exe</Command>"));
        assert!(xml.contains("<Arguments>--auto-update</Arguments>"));
        assert!(xml.contains(r"<UserId>PC\me</UserId>"));
        assert!(xml.contains("<StartWhenAvailable>true</StartWhenAvailable>"));
    }

    #[test]
    fn toast_xml_escapes_entities_and_stays_silent() {
        let xml = build_toast_xml("ChatGPT <Updated>", "Version 26.1 & ready");
        assert!(xml.contains("<text>ChatGPT &lt;Updated&gt;</text>"));
        assert!(xml.contains("<text>Version 26.1 &amp; ready</text>"));
        assert!(xml.contains("<audio silent=\"true\"/>"));
    }
}
