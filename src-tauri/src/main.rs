//! ChatGPT 安装助手 — Tauri 入口。
//!
//! 纯客户端：所有下载直连 OpenAI 官方 CDN，校验与安装均在本地完成，
//! 本程序不设服务端、不收集任何数据。
#![cfg_attr(windows, windows_subsystem = "windows")]

mod autoupdate;
mod cdn;
mod cli;
mod cmds;
mod constants;
mod deployment;
mod diagnostics;
mod download;
mod elevate;
mod env_check;
mod errors;
mod i18n;
mod install;
#[cfg(windows)]
mod instance_lock;
mod maintenance;
mod ps;
mod self_update;
mod settings;
mod store;
mod sys;
mod transfer;
mod verify;

use std::path::PathBuf;

use cmds::*;
use download::DownloadState;
use tauri::Manager;

fn main() {
    // 提权重启透参：
    //   --resume=install | install-force | uninstall | uninstall-data
    //   --pkg-dir=<原用户安装包目录>（标准用户用另一管理员账号提权时，进程用户会变化）
    //   --data-dir=<原用户 LOCALAPPDATA>（同上，设置与安装记录写回原用户位置）
    //   --local-msix=<用户选定的外部本地 .msix 路径>
    let raw_args: Vec<String> = std::env::args().skip(1).collect();
    let cli_mode = cli::parse_mode(&raw_args);
    if let Some(mode) = cli_mode {
        if cli::handle_immediate_flag(mode) {
            return;
        }
    }

    let mut resume_action: Option<String> = None;
    let mut pkg_dir: Option<PathBuf> = None;
    let mut data_dir: Option<PathBuf> = None;
    let mut local_msix: Option<PathBuf> = None;
    // 计划任务触发的后台检查（见 autoupdate.rs）：窗口保持隐藏
    let mut auto_update = false;
    for arg in &raw_args {
        if arg == autoupdate::ARG {
            auto_update = true;
        } else if let Some(v) = arg.strip_prefix("--resume=") {
            resume_action = Some(v.to_string());
        } else if let Some(v) = arg.strip_prefix("--pkg-dir=") {
            if !v.is_empty() {
                pkg_dir = Some(PathBuf::from(v));
            }
        } else if let Some(v) = arg.strip_prefix("--data-dir=") {
            if !v.is_empty() {
                data_dir = Some(PathBuf::from(v));
            }
        } else if let Some(v) = arg.strip_prefix("--local-msix=") {
            if !v.is_empty() {
                local_msix = Some(PathBuf::from(v));
            }
        }
    }
    if auto_update {
        autoupdate::mark_running();
    } else if cli_mode.is_some() {
        autoupdate::suppress_initial_reveal();
    }

    #[allow(unused_mut)]
    let mut builder = tauri::Builder::default();

    // 单实例：再次双击时聚焦已有窗口，避免两个进程同时写同一个下载分片。
    // 提权接管与 CLI 写入也使用插件的锁。接管要等原窗口退出，CLI 则立即返回 BUSY。
    let mut context = tauri::generate_context!();
    #[cfg(windows)]
    let _resume_lock = if resume_action.is_some() && cli_mode.is_none() {
        match instance_lock::writer_lock(
            &context.config().identifier,
            std::time::Duration::from_secs(15),
        ) {
            Ok(guard) => Some(guard),
            Err(_) => {
                instance_lock::show_busy();
                return;
            }
        }
    } else {
        None
    };

    #[cfg(windows)]
    {
        if resume_action.is_none() && cli_mode.is_none() {
            builder = builder.plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
                if argv.iter().any(|a| {
                    matches!(
                        a.as_str(),
                        autoupdate::ARG
                            | "--silent"
                            | "-s"
                            | "--check"
                            | "--download-only"
                            | "--export-offline"
                            | "--diagnose"
                    )
                }) {
                    return;
                }
                autoupdate::show_main(app);
            }));
        }
    }

    if cli_mode.is_some() {
        // 无头命令行模式（--check / --silent）跳过创建任何 WebView2 窗口：
        // 既免除浏览器引擎初始化开销，也根除退出时 Chromium 卸载窗口类向 stderr 写入 Error 1412。
        context.config_mut().app.windows.clear();
    }

    let resume_for_log = resume_action.clone();
    let app = builder
        .plugin(tauri_plugin_dialog::init())
        .manage(DownloadState::default())
        .manage(LogState::default())
        .manage(AppCtx {
            pkg_dir_override: std::sync::Mutex::new(pkg_dir),
            data_dir_override: std::sync::Mutex::new(data_dir),
            local_msix: std::sync::Mutex::new(local_msix),
            resume_action: std::sync::Mutex::new(resume_action),
            #[cfg(windows)]
            verification: Default::default(),
        })
        .invoke_handler(tauri::generate_handler![
            self_update::update_installer,
            self_update::download_self_update,
            self_update::reveal_self_update,
            maintenance::tools_action,
            app_info,
            show_window,
            set_language,
            take_resume_action,
            check_env,
            start_download,
            pause_download,
            discard_package,
            verify_package,
            install_package,
            restart_elevated_cmd,
            uninstall_package_cmd,
            launch_app,
            get_last_log,
            get_pkg_dir,
            open_pkg_dir,
            set_pkg_dir,
            pick_pkg_dir,
            set_keep_msix,
            pick_local_msix,
            set_local_msix,
            clear_local_msix,
            exit_app,
            check_update,
            get_auto_update,
            set_auto_update,
            check_self_update,
            set_self_update_check,
            open_repo_url,
        ])
        .setup(move |app| {
            if cli_mode.is_none() {
                let handle = app.handle().clone();
                let lang = i18n::resolve_lang(&settings::load_language(&handle));
                i18n::set_active_lang(lang);

                if let Some(w) = app.get_webview_window("main") {
                    sys::apply_window_icon(&w);
                    let _ = w.set_title(i18n::window_title(lang));
                }
                push_log(
                    &handle,
                    &format!(
                        "[app] start, resume={:?} auto={} cli={:?} lang={}",
                        resume_for_log,
                        auto_update,
                        cli_mode,
                        lang.as_str()
                    ),
                );
                if auto_update {
                    std::thread::spawn(move || autoupdate::run(&handle));
                } else {
                    let fallback_handle = handle.clone();
                    std::thread::spawn(move || {
                        std::thread::sleep(std::time::Duration::from_millis(900));
                        if !autoupdate::is_ui_shown() {
                            autoupdate::reveal_initial(&fallback_handle);
                        }
                    });
                }
            }
            Ok(())
        })
        .build(context)
        .expect("ChatGPT 安装助手启动失败");

    if let Some(mode) = cli_mode {
        let handle = app.handle();
        let lang = i18n::resolve_lang(&settings::load_language(handle));
        i18n::set_active_lang(lang);
        push_log(
            handle,
            &format!(
                "[app] start, resume=None auto={} cli={:?} lang={}",
                auto_update,
                cli_mode,
                lang.as_str()
            ),
        );
        let code = cli::run_headless(handle, mode, &raw_args);
        drop(app);
        std::process::exit(code);
    }

    app.run(|_app_handle, _event| {});
}

#[cfg(all(test, windows))]
mod tests;
