//! User-initiated updates of a signed portable installer. Never run an unsigned replacement.
use crate::{cmds, errors::AppError, i18n::pick};
#[cfg(windows)]
use crate::{maintenance, ps};
use tauri::AppHandle;

#[cfg(any(windows, test))]
fn checksum(list: &str) -> Option<String> {
    let mut rows = list.lines().filter_map(|line| {
        let (hash, name) = line.split_once("  ")?;
        if name != "chatgpt-installer.exe" {
            return None;
        }
        Some(hash)
    });
    let hash = rows.next()?;
    (rows.next().is_none() && hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| hash.to_ascii_lowercase())
}

fn blocked() -> AppError {
    AppError::new("UPDATE_UNVERIFIED",pick("无法安全更新安装助手","Cannot safely update the installer"),
        pick("仅支持同一有效签名的便携版。未签名、证书变化或安装版请从发布页手动更新。","Requires a portable copy signed by the same valid certificate. For unsigned builds, certificate changes or setup installations use Releases."))
}

#[cfg(windows)]
fn stage(app: &AppHandle, version: &str) -> Result<(), AppError> {
    use std::{io::Read, os::windows::process::CommandExt, process::Command};
    if crate::sys::is_admin()
        || crate::autoupdate::is_running()
        || !version
            .split('.')
            .all(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
        || version.split('.').count() != 3
        || !crate::download::cmp_versions(version, env!("CARGO_PKG_VERSION"))
            .is_some_and(|o| o.is_gt())
        || cmds::fetch_latest_self_version().as_deref() != Some(version)
    {
        return Err(blocked());
    }
    let exe = std::env::current_exe().map_err(maintenance::io)?;
    let parent = exe.parent().ok_or_else(blocked)?;
    if parent.join("uninstall.exe").exists()
        || parent == crate::settings::default_data_dir(app)?.join("bin")
    {
        return Err(blocked());
    }
    let script = include_str!("../windows/portable-update.ps1");
    let make_command = || {
        let mut cmd = Command::new(ps::powershell_exe());
        cmd.env_remove("PSModulePath")
            .env_remove("CG_UPDATE_APPLY")
            .env_remove("CG_UPDATE_NEW")
            .env("CG_UPDATE_OLD", &exe)
            .env("CG_UPDATE_VERSION", version)
            .args(["-NoProfile", "-NonInteractive", "-Command", script])
            .creation_flags(ps::NO_WINDOW);
        cmd
    };
    if !make_command()
        .output()
        .map_err(maintenance::io)?
        .status
        .success()
    {
        return Err(blocked());
    }
    let base = format!(
        "{}/releases/download/v{version}",
        crate::constants::REPO_URL
    );
    let fetch = |name: &str| {
        crate::cdn::client()?
            .get(format!("{base}/{name}"))
            .send()
            .and_then(|r| r.error_for_status())
            .map_err(|e| AppError::network(e.to_string()))
    };
    let mut list = String::new();
    fetch("SHA256SUMS.txt")?
        .take(8192)
        .read_to_string(&mut list)
        .map_err(maintenance::io)?;
    let expected = checksum(&list).ok_or_else(blocked)?;
    let dir = tempfile::Builder::new()
        .prefix("ChatGPT-Installer-backup-")
        .tempdir_in(parent)
        .map_err(maintenance::io)?;
    let new = dir.path().join("update.exe");
    let mut file = std::fs::File::create_new(&new).map_err(maintenance::io)?;
    std::io::copy(
        &mut fetch("chatgpt-installer.exe")?.take(64 * 1024 * 1024),
        &mut file,
    )
    .map_err(maintenance::io)?;
    file.sync_all().map_err(maintenance::io)?;
    drop(file);
    if maintenance::sha256(&new)? != expected {
        return Err(blocked());
    }
    let mut cmd = make_command();
    cmd.env("CG_UPDATE_NEW", &new)
        .env("CG_UPDATE_HASH", expected)
        .env("CG_UPDATE_PID", std::process::id().to_string());
    if !cmd.output().map_err(maintenance::io)?.status.success() {
        return Err(blocked());
    }
    cmd.env("CG_UPDATE_APPLY", "yes")
        .spawn()
        .map_err(maintenance::io)?;
    let _backup = dir.keep();
    cmds::push_log(
        app,
        "[self-update] signed replacement staged; original retained for rollback",
    );
    app.exit(0);
    Ok(())
}

#[tauri::command]
pub async fn update_installer(app: AppHandle, version: String) -> Result<(), AppError> {
    cmds::blocking(move || {
        cmds::ensure_not_downloading(&app)?;
        #[cfg(windows)]
        {
            stage(&app, &version)
        }
        #[cfg(not(windows))]
        {
            let _ = version;
            Err(blocked())
        }
    })
    .await
}

#[cfg(test)]
mod tests {
    #[test]
    fn checksum_is_exact_and_unambiguous() {
        let hash = "a".repeat(64);
        let line = format!("{hash}  chatgpt-installer.exe\n");
        assert_eq!(super::checksum(&line), Some(hash));
        assert!(super::checksum(&format!("{line}{line}")).is_none());
        assert!(super::checksum(&format!("{}-setup.exe", line.trim())).is_none());
        assert!(super::checksum("bad  chatgpt-installer.exe").is_none());
    }
}
