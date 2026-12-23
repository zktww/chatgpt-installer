//! A real Windows Tauri backend with no WebView, using one event loop and an isolated
//! profile. Only read-only system checks and intentionally invalid packages are used.
use super::*;
use std::fs;
use std::path::Path;
use tauri::{async_runtime::block_on, AppHandle};

#[test]
fn windows_backend_lifecycle() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let mut context = tauri::generate_context!();
    context.config_mut().app.windows.clear();
    let app = tauri::Builder::default()
        .any_thread()
        .manage(DownloadState::default())
        .manage(LogState::default())
        .manage(AppCtx {
            pkg_dir_override: std::sync::Mutex::new(Some(root.join("inherited"))),
            data_dir_override: std::sync::Mutex::new(Some(root.to_path_buf())),
            resume_action: std::sync::Mutex::new(Some("install".into())),
            ..Default::default()
        })
        .build(context)
        .unwrap();
    let handle = app.handle();
    assert!(settings::default_data_dir(handle)
        .unwrap()
        .starts_with(root));
    assert_eq!(
        take_resume_action(handle.clone()).as_deref(),
        Some("install")
    );
    assert_eq!(take_resume_action(handle.clone()), None);
    assert_eq!(
        block_on(uninstall_package_cmd(handle.clone(), false))
            .unwrap_err()
            .code,
        "UNINSTALL_NOT_CONFIRMED"
    );
    preferences_and_history(handle, root);
    cache_and_local_file(handle, root);
    cli_and_diagnostics(handle, root);
    assert!(app.webview_windows().is_empty());
}

fn preferences_and_history(app: &AppHandle, root: &Path) {
    let cache = root.join("My Packages");
    assert_eq!(pkg_dir(app).unwrap(), root.join("inherited"));
    for bad in ["", "relative"] {
        assert_eq!(
            block_on(set_pkg_dir(app.clone(), bad.into()))
                .unwrap_err()
                .code,
            "BAD_DIR"
        );
    }
    assert_eq!(pkg_dir(app).unwrap(), root.join("inherited"));
    block_on(set_pkg_dir(app.clone(), cache.display().to_string())).unwrap();
    assert_eq!(
        get_pkg_dir(app.clone()).unwrap(),
        cache.display().to_string()
    );
    assert!(cache.is_dir());
    set_keep_msix(app.clone(), true).unwrap();
    set_self_update_check(app.clone(), false).unwrap();
    let locale = i18n::current_lang().as_str();
    assert_eq!(set_language(app.clone(), locale.into()).unwrap(), locale);
    assert_eq!(
        set_language(app.clone(), "unknown".into())
            .unwrap_err()
            .code,
        "BAD_LANG"
    );
    assert!(
        !block_on(check_self_update(app.clone(), None))
            .unwrap()
            .enabled
    );
    let auto = block_on(get_auto_update(app.clone())).unwrap();
    assert_eq!(
        (auto.mode.as_str(), auto.days, auto.task_ok),
        ("off", 1, false)
    );
    assert_eq!(
        block_on(set_auto_update(app.clone(), "auto".into(), Some(0)))
            .unwrap_err()
            .code,
        "BAD_INTERVAL"
    );
    settings::save_install_record(app, Some("etag"), "1.0");
    assert_eq!(
        settings::load_install_record(app).unwrap().etag.as_deref(),
        Some("etag")
    );
    settings::save_install_record(app, None, "2.0");
    assert_eq!(settings::load_install_record(app).unwrap().etag, None);
    maintenance::remember(app, "arm64", "download", "verify");
    let info = app_info(app.clone());
    assert!(info.keep_msix && !info.check_self_update);
    assert_eq!(info.pending.unwrap().arch, "arm64");
    let tools = |action: &str, value| {
        block_on(maintenance::tools_action(
            app.clone(),
            action.into(),
            None,
            value,
        ))
    };
    let limits = tools("limit", Some(8)).unwrap();
    assert_eq!(limits["limit"], 8);
    assert_eq!(maintenance::limit(app), 8);
    assert!(tools("limit", Some(1025)).is_err());
    assert!(tools("dismiss", None).unwrap()["pending"].is_null());
    assert!(maintenance::pending(app).is_none());
    let arch = maintenance::architecture(None).unwrap();
    maintenance::remember(app, arch, "quick", "download");
    let original = maintenance::pending(app).unwrap();
    maintenance::remember(app, arch, "quick", "verify");
    maintenance::clear_matching_pending(app, &original).unwrap();
    let replacement = maintenance::pending(app).unwrap();
    assert_eq!(replacement.phase, "verify");
    maintenance::clear_matching_pending(app, &replacement).unwrap();
    assert!(maintenance::pending(app).is_none());
    maintenance::record(
        app,
        "scheduled",
        "deferred",
        Some("2.1"),
        Some("CHATGPT_RUNNING"),
    );
    let history = tools("overview", None).unwrap();
    assert!(history["last_check"].is_number());
    assert_eq!(history["history"][0]["code"], "CHATGPT_RUNNING");
}

fn cache_and_local_file(app: &AppHandle, root: &Path) {
    let path = root.join("external.MSIX");
    let name = path.display().to_string();
    assert_eq!(
        set_local_msix(app.clone(), name.clone()).unwrap_err().code,
        "BAD_PACKAGE"
    );
    fs::write(&path, b"fixture").unwrap();
    let other = root.join("invalid.txt");
    fs::write(&other, b"fixture").unwrap();
    assert_eq!(
        set_local_msix(app.clone(), other.display().to_string())
            .unwrap_err()
            .code,
        "BAD_PACKAGE"
    );
    let job = transfer::Transfer::for_arch(app, "arm64").unwrap();
    assert!(!job.info().complete);
    assert_eq!(job.info().resumed_from, 0);
    assert!(job.info().dest.ends_with("ChatGPT-arm64.msix"));
    assert!(transfer::Transfer::prepare(app).is_err());
    assert_eq!(
        set_local_msix(app.clone(), name.clone()).unwrap_err().code,
        "BUSY"
    );
    assert!(block_on(set_pkg_dir(app.clone(), root.display().to_string())).is_err());
    pause_download(app.clone()).unwrap();
    drop(job);
    set_local_msix(app.clone(), name).unwrap();
    assert_eq!(active_msix_target(app).unwrap(), (path.clone(), true));
    assert!(discard_package(app.clone(), None).is_err());
    assert!(block_on(verify_package(app.clone(), None, None)).is_err());
    // Exercise the same scoped offline entry point used by deploy.ps1. This
    // tiny text file cannot reach Add-AppxPackage or initiate a download.
    let local_args = vec![
        "--silent".into(),
        "--scope=user".into(),
        "--no-update-check".into(),
        "--json".into(),
        format!("--local-msix={}", path.display()),
    ];
    assert_ne!(
        cli::run_headless(app, cli::parse_mode(&local_args).unwrap(), &local_args),
        0
    );
    assert_eq!(fs::read(&path).unwrap(), b"fixture");
    clear_local_msix(app.clone());
    assert!(!active_msix_target(app).unwrap().1);
    // The isolated profile differs from LOCALAPPDATA on elevated Windows runners.
    // Confirming scope must precede even recording an installation attempt.
    let attempt = |confirmed| match block_on(install_package(
        app.clone(),
        None,
        None,
        None,
        None,
        confirmed,
    )) {
        Err(error) => error.code,
        Ok(_) => panic!("installation without a package must fail"),
    };
    if is_cross_account_elevation(app) {
        let before = maintenance::pending(app);
        for consent in [None, Some(false)] {
            assert_eq!(attempt(consent), "MACHINE_CONFIRMATION_REQUIRED");
            assert_eq!(maintenance::pending(app), before);
        }
        assert_eq!(attempt(Some(true)), "CROSS_ACCOUNT_PATH_UNREACHABLE");
    } else {
        assert_eq!(attempt(None), "NO_PACKAGE");
    }
    assert_eq!(maintenance::pending(app).unwrap().phase, "install");
    let file = pkg_dir(app).unwrap().join("ChatGPT-arm64.msix");
    fs::write(&file, b"invalid").unwrap();
    let bad = block_on(verify_package(
        app.clone(),
        Some("arm64".into()),
        Some("download".into()),
    ));
    assert!(bad.is_err());
    let overview = maintenance::overview(app).unwrap();
    assert_eq!(overview["entries"][1]["bytes"], 7);
    assert_eq!(overview["pending"]["phase"], "verify");
    assert_eq!(overview["pending"]["mode"], "download");
    assert!(maintenance::export(app, "arm64").is_err());
    assert_eq!(fs::read(file).unwrap(), b"invalid");
    assert_eq!(
        block_on(restart_elevated_cmd(
            app.clone(),
            "invalid".into(),
            None,
            None
        ))
        .unwrap_err()
        .code,
        "BAD_ACTION"
    );
    assert_eq!(
        block_on(open_repo_url(app.clone(), "invalid".into()))
            .unwrap_err()
            .code,
        "BAD_URL"
    );
    assert_eq!(
        block_on(self_update::update_installer(app.clone(), "0.0.0".into()))
            .unwrap_err()
            .code,
        "UPDATE_UNVERIFIED"
    );
}

fn cli_and_diagnostics(app: &AppHandle, root: &Path) {
    // The environment probe only reads system data and CDN headers. No install
    // or download can be triggered by the --diagnose mode.
    let report = block_on(maintenance::tools_action(
        app.clone(),
        "diagnose".into(),
        None,
        None,
    ))
    .unwrap();
    let checks = report["checks"].as_array().unwrap();
    for id in [
        "net",
        "components",
        "dns",
        "proxy",
        "appx",
        "installed",
        "disk",
    ] {
        assert!(checks.iter().any(|v| v["id"] == id));
    }
    assert_eq!(report["ok"], !checks.iter().any(|v| v["status"] == "fail"));
    let only = block_on(check_env(app.clone(), Some(true), None)).unwrap();
    assert!(only.iter().any(|item| item.id == "disk"));
    assert!(!only.iter().any(|item| matches!(item.id, "appx" | "admin")));
    let before = get_pkg_dir(app.clone()).unwrap();
    let checked = block_on(check_update(app.clone(), Some(false)));
    if let Ok(check) = checked {
        assert_eq!(check.installed, check.installed_version.is_some());
        assert!(!check.has_update || check.remote_confirmed);
    }
    assert_eq!(get_pkg_dir(app.clone()).unwrap(), before);
    let log = root.join("audit.jsonl");
    for arg in ["--scope=invalid", "--arch=x64", "--mystery"] {
        let args = vec![
            "--silent".into(),
            "--json".into(),
            arg.into(),
            format!("--log-file={}", log.display()),
        ];
        assert_eq!(
            cli::run_headless(app, cli::parse_mode(&args).unwrap(), &args),
            1
        );
    }
    assert_eq!(fs::read_to_string(log).unwrap().lines().count(), 3);
    push_log(
        app,
        r"example C:\Users\private-name\Downloads\test.msix https://example.test/?key=private-value",
    );
    for current in [true, false] {
        let diagnostic = block_on(get_last_log(app.clone(), Some(current))).unwrap();
        assert!(diagnostic.contains("Diagnostic Summary") && diagnostic.contains("test.msix"));
        assert!(!diagnostic.contains("private-name") && !diagnostic.contains("private-value"));
    }
}
