//! Windows 无头命令行模式集成回归测试：
//! 验证 `--version` / `--help` / `--check`（在线与离线）退出码、stdout 输出、诊断日志落盘，
//! 以及退出时 stderr 严格为空（不触发 WebView2 `Chrome_WidgetWin_0` Error 1412）。

#[cfg(windows)]
mod win_cli {
    use std::path::PathBuf;
    use std::process::Command;

    const BIN: &str = env!("CARGO_BIN_EXE_chatgpt-installer");

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let name = format!("chatgpt-installer-cli-{}-{tag}", std::process::id());
            let dir = std::env::temp_dir().join(name);
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("create temp data dir");
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn version_and_help_exit_zero_with_empty_stderr() {
        for flag in ["--version", "--help"] {
            let out = Command::new(BIN)
                .arg(flag)
                .output()
                .expect("execute immediate cli flag");
            let stdout = String::from_utf8_lossy(&out.stdout);
            let stderr = String::from_utf8_lossy(&out.stderr);
            assert_eq!(stderr.as_ref(), "");
            assert_eq!(out.status.code(), Some(0));
            assert!(!stdout.trim().is_empty());
        }
    }

    #[test]
    fn check_offline_exits_one_with_empty_stderr_and_writes_log() {
        let tmp = TempDir::new("offline");
        let data_arg = format!("--data-dir={}", tmp.0.display());
        let out = Command::new(BIN)
            .args(["--check", &data_arg])
            .env("HTTPS_PROXY", "http://127.0.0.1:1")
            .env("HTTP_PROXY", "http://127.0.0.1:1")
            .env_remove("NO_PROXY")
            .output()
            .expect("execute --check offline");
        let stdout = String::from_utf8_lossy(&out.stdout);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(stderr.as_ref(), "");
        assert_eq!(out.status.code(), Some(1));
        assert!(stdout.contains("confirmed=false"));

        let app_dir = tmp.0.join("com.github.chatgpt-installer");
        let entries: Vec<_> = std::fs::read_dir(&tmp.0)
            .expect("read tmp dir")
            .filter_map(Result::ok)
            .map(|e| e.file_name())
            .collect();
        let log = std::fs::read_to_string(app_dir.join("installer.log"))
            .unwrap_or_else(|e| panic!("read log failed ({e}); tmp entries={entries:?}"));
        assert!(log.contains("[cli] installed="));
    }

    #[test]
    fn check_json_stays_read_only_with_silent_flag() {
        let tmp = TempDir::new("json");
        let out = Command::new(BIN)
            .args(["--check", "--json", "--silent"])
            .arg(format!("--data-dir={}", tmp.0.display()))
            .env("HTTPS_PROXY", "http://127.0.0.1:1")
            .env_remove("NO_PROXY")
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1));
        let value: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(value["remote_confirmed"], false);
        assert!(out.stderr.is_empty());
    }

    #[test]
    fn diagnose_offline_reports_components_without_proxy_credentials() {
        let tmp = TempDir::new("diagnose");
        let out = Command::new(BIN)
            .args(["--diagnose", "--json", "--silent"])
            .arg(format!("--data-dir={}", tmp.0.display()))
            .arg(format!("--pkg-dir={}", tmp.0.display()))
            .env("HTTPS_PROXY", "http://probe_user:dummy_secret@127.0.0.1:1")
            .env_remove("NO_PROXY")
            .output()
            .unwrap();
        let data: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(out.status.code(), Some(1));
        assert_eq!(data["ok"], false);
        assert_eq!(data["installer"], env!("CARGO_PKG_VERSION"));
        assert_eq!(data["installer_kind"], "portable");
        let items = data["checks"].as_array().unwrap();
        for name in ["net", "dns", "proxy", "components", "installed"] {
            assert!(items.iter().any(|i| i["id"] == name));
        }
        assert!(!data.to_string().contains("dummy_secret"));
        assert!(!tmp.0.join("ChatGPT-x64.msix").exists());
        assert!(!tmp.0.join("ChatGPT-arm64.msix").exists());
    }

    #[test]
    fn scheduled_copy_reports_origin_without_claiming_setup_or_updating() {
        let tmp = TempDir::new("scheduled");
        let app = tmp.0.join("com.github.chatgpt-installer");
        let bin = app.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let copy = bin.join("chatgpt-installer.exe");
        std::fs::copy(BIN, &copy).unwrap();
        let settings = serde_json::json!({"task_origin":{"version":env!("CARGO_PKG_VERSION"),"kind":"portable"}});
        std::fs::write(app.join("settings.json"), settings.to_string()).unwrap();
        let out = Command::new(copy)
            .args(["--diagnose", "--json"])
            .arg(format!("--data-dir={}", tmp.0.display()))
            .env("HTTPS_PROXY", "http://127.0.0.1:1")
            .env_remove("NO_PROXY")
            .output()
            .unwrap();
        let data: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(data["installer_kind"], "scheduled");
        assert_eq!(data["task_source"], "portable");
        assert!(data["signature_status"].is_string());
        assert!(data["history"].is_object());
        assert!(data["provisioning"].is_string());
        assert!(data["account"].is_string());
    }

    #[test]
    fn invalid_or_incomplete_commands_fail_headlessly_and_produce_json_lines() {
        let tmp = TempDir::new("bad-scope");
        let log = tmp.0.join("result with spaces.jsonl");
        let commands: &[&[&str]] = &[
            &["--install", "--silent", "--scope=all"],
            &["--install", "--silent", "--arch=x64"],
            &["--install", "--scope=machine"],
            &["--check", "--download-only"],
        ];
        for command in commands {
            let mut process = Command::new(BIN);
            process
                .args(*command)
                .arg("--json")
                .arg(format!("--data-dir={}", tmp.0.display()))
                .arg(format!("--log-file={}", log.display()));
            if command.contains(&"--silent") {
                process.arg(format!(
                    "--local-msix={}",
                    tmp.0.join("missing.msix").display()
                ));
            }
            let out = process.output().unwrap();
            let result: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
            assert_eq!(out.status.code(), Some(1));
            assert_eq!(result["exit_code"], 1);
            assert_eq!(result["error"]["code"], "BAD_ARGS");
            assert!(out.stderr.is_empty());
        }
        let text = std::fs::read_to_string(log).unwrap();
        assert_eq!(text.lines().count(), commands.len());
        for line in text.lines() {
            let row: serde_json::Value = serde_json::from_str(line).unwrap();
            assert_eq!(row["exit_code"], 1);
        }
    }

    #[test]
    fn check_default_runs_without_webview2_stderr_noise() {
        let tmp = TempDir::new("online");
        let data_arg = format!("--data-dir={}", tmp.0.display());
        let out = Command::new(BIN)
            .args(["--check", &data_arg])
            .output()
            .expect("execute --check");
        let stdout = String::from_utf8_lossy(&out.stdout);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(stderr.as_ref(), "");
        assert!(stdout.starts_with("installed="));
        if stdout.contains("confirmed=true") {
            assert!(matches!(out.status.code(), Some(0 | 10)));
        } else {
            assert_eq!(out.status.code(), Some(1));
        }
    }
}
