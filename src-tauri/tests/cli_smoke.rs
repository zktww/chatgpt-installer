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
