//! 命令行无头 / 静默部署模式（供装机脚本、企业运维与高级用户调用）。
//!
//! 支持参数：
//! - `--version` / `-V`：输出当前安装助手版本号并退出（退出码 0）；
//! - `--help` / `-h`：输出命令行参数与退出码说明并退出（退出码 0）；
//! - `--check`：无界面检查本机与 OpenAI 官方源版本对比（0=已确认最新，10=有更新或尚未安装，1=离线或检查失败）；
//! - `--silent`（或 `--install --silent`，可选 `--force-close`、`--local-msix=<path>`、`--pkg-dir=<dir>`）：
//!   无界面执行环境校验、4 连接并发下载、四重数字签名校验与安装（0=成功或已是最新，2=ChatGPT 运行中或需管理员权限，1=失败）。
use std::sync::atomic::Ordering;

use tauri::{AppHandle, Manager, State};

use crate::cmds::{
    install_flow, local_msix_override, pkg_dir, prepare_download, push_log, run_check_update,
    UpdateCheck,
};
use crate::download::{self, DownloadState};
use crate::env_check::{ensure_supported_windows_build, has_enough_disk_space};
use crate::install::chatgpt_running;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CliMode {
    Version,
    Help,
    Check,
    SilentInstall { force_close: bool },
}

pub fn parse_mode<I, S>(args: I) -> Option<CliMode>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut check = false;
    let mut silent = false;
    let mut force_close = false;

    for raw in args {
        match raw.as_ref() {
            "--version" | "-V" => return Some(CliMode::Version),
            "--help" | "-h" => return Some(CliMode::Help),
            "--check" => check = true,
            "--silent" | "-s" => silent = true,
            "--force-close" => force_close = true,
            _ => {}
        }
    }

    if silent {
        Some(CliMode::SilentInstall { force_close })
    } else if check {
        Some(CliMode::Check)
    } else {
        None
    }
}

/// 若父进程是终端（`cmd.exe` / `pwsh`），按需附加到父控制台，同时完整保留调用方已重定向的标准流句柄。
pub fn attach_parent_console() {
    #[cfg(windows)]
    {
        const ATTACH_PARENT_PROCESS: u32 = 0xFFFF_FFFF;
        const STD_OUTPUT_HANDLE: u32 = 0xFFFF_FFF5;
        const STD_ERROR_HANDLE: u32 = 0xFFFF_FFF4;
        const INVALID_HANDLE: isize = -1;

        #[link(name = "kernel32")]
        extern "system" {
            fn AttachConsole(dw_process_id: u32) -> i32;
            fn GetStdHandle(n_std_handle: u32) -> isize;
            fn SetStdHandle(n_std_handle: u32, h_handle: isize) -> i32;
        }

        let is_valid = |h: isize| h != 0 && h != INVALID_HANDLE;
        // SAFETY: 仅查询并在 AttachConsole 后恢复原本有效的重定向句柄，无指针解引用。
        unsafe {
            let out_before = GetStdHandle(STD_OUTPUT_HANDLE);
            let err_before = GetStdHandle(STD_ERROR_HANDLE);
            if is_valid(out_before) && is_valid(err_before) {
                return;
            }
            if AttachConsole(ATTACH_PARENT_PROCESS) != 0 {
                if is_valid(out_before) {
                    let _ = SetStdHandle(STD_OUTPUT_HANDLE, out_before);
                }
                if is_valid(err_before) {
                    let _ = SetStdHandle(STD_ERROR_HANDLE, err_before);
                }
            }
        }
    }
}

pub fn handle_immediate_flag(mode: CliMode) -> bool {
    match mode {
        CliMode::Version => {
            attach_parent_console();
            println!("chatgpt-installer {}", env!("CARGO_PKG_VERSION"));
            true
        }
        CliMode::Help => {
            attach_parent_console();
            println!(
                "ChatGPT Desktop Installer v{} (https://installer.zktww.cn)\n\n\
                 Usage:\n  \
                   chatgpt-installer.exe                      Launch graphical installer wizard\n  \
                   chatgpt-installer.exe --check              Check installed vs latest official ChatGPT version\n  \
                   chatgpt-installer.exe --install --silent   Headless download, 4-step verify, and install/update\n\n\
                 Options:\n  \
                   --force-close          Close running ChatGPT automatically during --silent update\n  \
                   --local-msix=<PATH>    Verify and install a local .msix file\n  \
                   --pkg-dir=<DIR>        Override download cache directory\n  \
                   -V, --version          Print installer version\n  \
                   -h, --help             Print this help message\n\n\
                 Exit Codes:\n  \
                   0   Completed or confirmed up to date\n  \
                   1   Error or unable to confirm remote version (see %LOCALAPPDATA%\\com.github.chatgpt-installer\\installer.log)\n  \
                   2   User or administrator action required (e.g. ChatGPT running or UAC needed)\n  \
                   10  Update available or ChatGPT not installed (--check mode)",
                env!("CARGO_PKG_VERSION")
            );
            true
        }
        CliMode::Check | CliMode::SilentInstall { .. } => false,
    }
}

fn emit_cli(app: &AppHandle, line: &str) {
    push_log(app, &format!("[cli] {line}"));
    println!("{line}");
}

pub fn run_headless(app: &AppHandle, mode: CliMode) -> i32 {
    attach_parent_console();
    match mode {
        CliMode::Check => exec_check(app),
        CliMode::SilentInstall { force_close } => exec_silent_install(app, force_close),
        CliMode::Version | CliMode::Help => 0,
    }
}

pub(crate) fn check_exit_code(res: &UpdateCheck) -> i32 {
    if !res.remote_confirmed {
        1
    } else if !res.installed || res.has_update {
        10
    } else {
        0
    }
}

fn exec_check(app: &AppHandle) -> i32 {
    match run_check_update(app) {
        Ok(res) => {
            emit_cli(
                app,
                &format!(
                    "installed={} installed_version={} latest_version={} has_update={} confirmed={}",
                    res.installed,
                    res.installed_version.as_deref().unwrap_or("none"),
                    res.latest_version.as_deref().unwrap_or("unknown"),
                    res.has_update,
                    res.remote_confirmed
                ),
            );
            check_exit_code(&res)
        }
        Err(e) => {
            emit_cli(app, &format!("check failed: {e} {}", e.hint));
            1
        }
    }
}

fn exec_silent_install(app: &AppHandle, force_close: bool) -> i32 {
    if let Err(e) = ensure_supported_windows_build() {
        emit_cli(app, &format!("unsupported OS: {e} {}", e.hint));
        return 1;
    }

    let has_local_override = local_msix_override(app).is_some();
    if !has_local_override {
        if let Ok(check) = run_check_update(app) {
            if check.installed && !check.has_update && check.remote_confirmed {
                emit_cli(
                    app,
                    &format!(
                        "already up to date (v{})",
                        check.installed_version.as_deref().unwrap_or("unknown")
                    ),
                );
                return 0;
            }
        }
    }

    if !force_close && chatgpt_running() == Some(true) {
        emit_cli(
            app,
            "ChatGPT is currently running; pass --force-close or update interactively",
        );
        return 2;
    }

    if !has_local_override {
        if let Ok(dir) = pkg_dir(app) {
            if !has_enough_disk_space(&dir) {
                emit_cli(app, "insufficient free disk space for download and unpack");
                return 1;
            }
        }
        let state: State<DownloadState> = app.state();
        if state.running.swap(true, Ordering::SeqCst) {
            emit_cli(app, "another download is already running");
            return 2;
        }
        state.cancel.store(false, Ordering::SeqCst);
        state.paused.store(false, Ordering::SeqCst);
        let downloaded = prepare_download(app).and_then(|(url, dest, complete)| {
            if complete.is_none() {
                emit_cli(app, &format!("downloading {url}"));
                download::run_download(app, &url, &dest)?;
            }
            Ok(())
        });
        state.running.store(false, Ordering::SeqCst);
        if let Err(e) = downloaded {
            emit_cli(app, &format!("download failed: {e} {}", e.hint));
            return 1;
        }
    }

    match install_flow(app, force_close) {
        Ok(()) => {
            emit_cli(app, "installation completed successfully");
            0
        }
        Err(e) if matches!(e.code.as_str(), "NEED_ELEVATION" | "CHATGPT_RUNNING") => {
            emit_cli(app, &format!("action required ({}): {}", e.code, e.message));
            2
        }
        Err(e) => {
            emit_cli(app, &format!("install failed: {e} {}", e.hint));
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_cli_flags_cleanly() {
        assert_eq!(parse_mode(["--version"]), Some(CliMode::Version));
        assert_eq!(parse_mode(["-h"]), Some(CliMode::Help));
        assert_eq!(parse_mode(["--check"]), Some(CliMode::Check));
        assert_eq!(
            parse_mode(["--install", "--silent"]),
            Some(CliMode::SilentInstall { force_close: false })
        );
        assert_eq!(
            parse_mode(["--silent", "--force-close"]),
            Some(CliMode::SilentInstall { force_close: true })
        );
        assert_eq!(parse_mode(["--auto-update"]), None);
        assert_eq!(parse_mode(["--resume=install"]), None);
    }

    #[test]
    fn maps_check_exit_codes_for_online_offline_and_etag() {
        let code = |installed: bool, latest: Option<&str>, has_update, confirmed| {
            check_exit_code(&UpdateCheck {
                installed,
                installed_version: installed.then(|| "26.1.0.0".to_string()),
                latest_version: latest.map(str::to_string),
                has_update,
                remote_confirmed: confirmed,
                note: String::new(),
            })
        };

        // 已安装但断网/CDN 不可达或缺少可比对元数据 -> 必须返回 1（不可误报 0）
        assert_eq!(code(true, None, false, false), 1);
        // 未安装且离线 -> 1
        assert_eq!(code(false, None, false, false), 1);
        // 未安装但 CDN 可达 -> 10
        assert_eq!(code(false, Some("26.2.0.0"), false, true), 10);
        assert_eq!(code(false, None, false, true), 10);
        // 已安装且确认有更新（版本号或 ETag） -> 10
        assert_eq!(code(true, Some("26.2.0.0"), true, true), 10);
        assert_eq!(code(true, None, true, true), 10);
        // 已安装且确认已是最新（版本号或 ETag） -> 0
        assert_eq!(code(true, Some("26.1.0.0"), false, true), 0);
        assert_eq!(code(true, None, false, true), 0);
    }
}
