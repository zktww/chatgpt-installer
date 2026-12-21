//! User-initiated updates of a signed portable installer. Never run an unsigned replacement.
use crate::{cmds, errors::AppError, i18n::pick};
#[cfg(windows)]
use crate::{maintenance, ps};
use tauri::AppHandle;

#[cfg(any(windows, test))]
fn checksum(list: &str) -> Option<String> {
    if list.len() > 8192 {
        return None;
    }
    let mut portable = None;
    for row in list.lines() {
        let (hash, name) = row.split_once("  ")?;
        if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        if name.trim().eq_ignore_ascii_case("chatgpt-installer.exe") {
            if name != "chatgpt-installer.exe" || portable.is_some() {
                return None;
            }
            portable = Some(hash.to_ascii_lowercase());
        }
    }
    portable
}

fn newer_release(version: &str, current: &str) -> bool {
    version.split('.').count() == 3
        && version.split('.').all(|s| {
            (s == "0" || !s.starts_with('0'))
                && s.bytes().all(|b| b.is_ascii_digit())
                && s.parse::<u16>().is_ok()
        })
        && crate::download::cmp_versions(version, current).is_some_and(|o| o.is_gt())
}

// Manual downloads are pinned to the checked release. Never accept a URL from the UI.
pub(crate) fn download_url(asset: &str, current: &str) -> Option<String> {
    let (kind, version) = asset.split_once(':')?;
    if !newer_release(version, current) {
        return None;
    }
    let file = match kind {
        "portable" => "chatgpt-installer.exe",
        "setup" => "chatgpt-installer-setup.exe",
        _ => return None,
    };
    Some(format!(
        "{}/dl/{file}?version={version}",
        crate::constants::SITE_URL_ZH
    ))
}

#[cfg(windows)]
fn setup_install(app: &AppHandle, exe: &std::path::Path) -> Result<bool, AppError> {
    let parent = exe.parent().ok_or_else(blocked)?;
    Ok(parent.join("uninstall.exe").exists()
        || parent == crate::settings::default_data_dir(app)?.join("bin"))
}

// A UI hint only. Staging still checks both files and requires the same valid signer.
#[cfg(windows)]
pub(crate) fn build_kind(app: &AppHandle) -> &'static str {
    let Ok(exe) = std::env::current_exe() else {
        return "unknown";
    };
    match setup_install(app, &exe) {
        Ok(true) => return "setup",
        Err(_) => return "unknown",
        Ok(false) => {}
    }
    let path = ps::quote_literal(&exe.to_string_lossy());
    let script = format!("$ErrorActionPreference='Stop'; $s=Get-AuthenticodeSignature -LiteralPath {path}; if ($s.Status -eq 'Valid' -and $s.SignerCertificate) {{ 'VALID' }}");
    if ps::run(&script).is_ok_and(|o| o.status.success() && o.stdout.trim_ascii() == b"VALID") {
        "signed"
    } else {
        "portable"
    }
}

#[cfg(not(windows))]
pub(crate) fn build_kind(_app: &AppHandle) -> &'static str {
    "unknown"
}

#[cfg(any(windows, test))]
fn ready_event(token: &str) -> Option<Vec<u16>> {
    (token.len() == 32 && token.bytes().all(|b| b.is_ascii_hexdigit())).then(|| {
        format!(r"Local\ChatGPT-Installer-{token}")
            .encode_utf16()
            .chain(Some(0))
            .collect()
    })
}

/// The updater watches a private, per-launch event, never a path provided by the caller.
#[cfg(windows)]
pub(crate) fn signal_ready() {
    use windows_sys::Win32::{
        Foundation::CloseHandle,
        System::Threading::{OpenEventW, SetEvent, EVENT_MODIFY_STATE},
    };
    let Some(name) = std::env::var("CG_INSTALLER_READY")
        .ok()
        .and_then(|s| ready_event(&s))
    else {
        return;
    };
    // SAFETY: the event name is NUL-terminated. We own the handle until CloseHandle.
    unsafe {
        let handle = OpenEventW(EVENT_MODIFY_STATE, 0, name.as_ptr());
        if !handle.is_null() {
            SetEvent(handle);
            CloseHandle(handle);
        }
    }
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
        || !newer_release(version, env!("CARGO_PKG_VERSION"))
        || cmds::fetch_latest_self_version().as_deref() != Some(version)
    {
        return Err(blocked());
    }
    let exe = std::env::current_exe().map_err(maintenance::io)?;
    let parent = exe.parent().ok_or_else(blocked)?;
    if setup_install(app, &exe)? {
        return Err(blocked());
    }
    let script = concat!(
        include_str!("../windows/portable-update.ps1"),
        "\nInvoke-PortableUpdate"
    );
    let original = maintenance::sha256(&exe)?;
    let make_command = || {
        let mut cmd = Command::new(ps::powershell_exe());
        cmd.env_remove("PSModulePath")
            .env_remove("CG_UPDATE_APPLY")
            .env_remove("CG_UPDATE_NEW")
            .env_remove("CG_INSTALLER_READY")
            .env("CG_UPDATE_ORIGINAL_HASH", &original)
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
        .take(8193)
        .read_to_string(&mut list)
        .map_err(maintenance::io)?;
    let expected = checksum(&list).ok_or_else(blocked)?;
    let dir = tempfile::Builder::new()
        .prefix("ChatGPT-Installer-backup-")
        .tempdir_in(parent)
        .map_err(maintenance::io)?;
    let new = dir.path().join("update.exe");
    let mut file = std::fs::File::create_new(&new).map_err(maintenance::io)?;
    const MAX_SIZE: u64 = 64 * 1024 * 1024;
    let size = std::io::copy(
        &mut fetch("chatgpt-installer.exe")?.take(MAX_SIZE + 1),
        &mut file,
    )
    .map_err(maintenance::io)?;
    if size == 0 || size > MAX_SIZE {
        return Err(blocked());
    }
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
    fn manual_downloads_require_a_newer_release_and_known_asset() {
        for asset in [
            "portable:1.8.1",
            "setup:1.8.0",
            "unknown:1.8.2",
            "portable:1.8.2&x",
            "setup:1.8.2/other",
            "portable:",
            "setup:1.8.2-rc1",
        ] {
            assert!(super::download_url(asset, "1.8.1").is_none());
        }
        for (kind, file) in [
            ("setup", "chatgpt-installer-setup.exe"),
            ("portable", "chatgpt-installer.exe"),
        ] {
            assert_eq!(
                super::download_url(&format!("{kind}:1.8.2"), "1.8.1").unwrap(),
                format!("https://installer.zktww.cn/dl/{file}?version=1.8.2")
            );
        }
    }

    #[test]
    fn checksum_is_exact_and_unambiguous() {
        let hash = "a".repeat(64);
        let line = format!("{hash}  chatgpt-installer.exe\n");
        assert_eq!(super::checksum(&line), Some(hash));
        assert!(super::checksum(&format!("{line}{line}")).is_none());
        assert!(super::checksum(&format!("{}-setup.exe", line.trim())).is_none());
        assert!(super::checksum("bad  chatgpt-installer.exe").is_none());
        assert!(
            super::checksum(&format!("{line}{}  CHATGPT-INSTALLER.EXE", "b".repeat(64))).is_none()
        );
        assert!(super::checksum(&format!("{line}{}  setup.exe", "b".repeat(8192))).is_none());
        let setup = format!(
            "{}  chatgpt-installer_1.8.0_x64-setup.exe\r\n",
            "B".repeat(64)
        );
        assert_eq!(
            super::checksum(&format!("{setup}{line}")),
            Some("a".repeat(64))
        );
    }

    #[test]
    fn update_is_only_for_newer_canonical_windows_versions() {
        for version in [
            "",
            "1.3",
            "1.3.4.5",
            "2..1",
            "1.2.03",
            "1.2.3",
            "1.2.1",
            "v2.0.0",
            "1.3.0-rc1",
            "2.0.65536",
        ] {
            assert!(!super::newer_release(version, "1.2.3"), "{version}");
        }
        assert!(super::newer_release("1.10.0", "1.2.3"));
        assert!(super::newer_release("2.0.0", "1.2.3"));
    }

    #[test]
    fn ready_notification_is_session_scoped_and_validated() {
        for token in ["", "123", &"x".repeat(32), &"0".repeat(33)] {
            assert!(super::ready_event(token).is_none());
        }
        let event = super::ready_event(&"a".repeat(32)).unwrap();
        assert_eq!(
            String::from_utf16(&event).unwrap(),
            "Local\\ChatGPT-Installer-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\0"
        );
    }
}
