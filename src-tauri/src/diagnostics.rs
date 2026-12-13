//! Diagnostics never include proxy endpoints, host names, account names or raw PowerShell output.
use crate::errors::AppError;
use crate::i18n::pick;
use crate::{cmds, download, env_check, install, sys, verify};
use serde_json::{json, Value};
use std::path::Path;
use tauri::AppHandle;

#[cfg(windows)]
pub fn recommend(current: &Path) -> Option<String> {
    use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives};
    // SAFETY: the drive mask takes no arguments. Each root is null-terminated UTF-16.
    let mask = unsafe { GetLogicalDrives() };
    let source = env_check::drive_letter(current);
    let drive = (0..26)
        .filter(|i| mask & (1 << i) != 0)
        .map(|i| (b'A' + i as u8) as char)
        .filter(|&drive| Some(drive) != source)
        .filter_map(|drive| {
            let root = format!("{drive}:\\");
            let wide: Vec<_> = root.encode_utf16().chain(Some(0)).collect();
            if unsafe { GetDriveTypeW(wide.as_ptr()) } != 3 {
                return None;
            }
            let free = sys::free_bytes(Path::new(&root))?;
            let folder = format!("{root}ChatGPT-Downloads");
            (free >= crate::constants::REQUIRED_DISK_BYTES).then_some((free, folder))
        })
        .max_by_key(|v| v.0)?;
    Some(drive.1)
}
#[cfg(not(windows))]
pub fn recommend(_current: &Path) -> Option<String> {
    None
}

fn proxy_configured() -> bool {
    if ["HTTPS_PROXY", "HTTP_PROXY", "ALL_PROXY"]
        .iter()
        .any(|k| std::env::var_os(k).is_some_and(|v| !v.is_empty()))
    {
        return true;
    }
    #[cfg(windows)]
    {
        use winreg::{enums::HKEY_CURRENT_USER, RegKey};
        if let Ok(k) = RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Internet Settings")
        {
            return k.get_value::<u32, _>("ProxyEnable").unwrap_or(0) != 0
                || k.get_value::<String, _>("AutoConfigURL")
                    .is_ok_and(|v| !v.trim().is_empty());
        }
    }
    false
}

pub fn report(app: &AppHandle) -> Result<Value, AppError> {
    use std::net::ToSocketAddrs;
    let (tx, rx) = std::sync::mpsc::channel();
    let start = std::time::Instant::now();
    std::thread::spawn(move || {
        let ok = ("persistent.oaistatic.com", 443)
            .to_socket_addrs()
            .is_ok_and(|mut v| v.next().is_some());
        let _ = tx.send((ok, start.elapsed().as_millis()));
    });
    let mut items = env_check::check_env(app, false, sys::native_arch());
    let roots = cmds::collect_redaction_roots(app);
    for item in &mut items {
        item.detail = cmds::redact_log_pii(&item.detail, &roots);
    }
    let network = items
        .iter()
        .find(|v| v.id == "net")
        .is_some_and(|i| i.status == "ok");
    let mut add = |id, title, status, detail| {
        items.push(env_check::EnvItem {
            id,
            title,
            status,
            detail,
        })
    };
    let remaining = std::time::Duration::from_secs(4).saturating_sub(start.elapsed());
    match rx.recv_timeout(remaining) {
        Ok((true, ms)) => add(
            "dns",
            "DNS",
            "ok",
            format!("persistent.oaistatic.com · {ms} ms"),
        ),
        _ => add(
            "dns",
            "DNS",
            "warn",
            pick(
                "本机解析失败，请检查 DNS 或代理的远程解析设置。",
                "Local resolution failed. Check DNS or proxy-side resolution.",
            )
            .into(),
        ),
    }
    let proxy = proxy_configured();
    add(
        "proxy",
        pick("系统与环境代理", "System and environment proxy"),
        if proxy && !network { "warn" } else { "ok" },
        if proxy && !network {
            pick(
                "检测到代理配置，请确认代理可用并允许访问官方 CDN。",
                "Check the configured proxy and its access to the official CDN.",
            )
        } else if proxy {
            pick(
                "已检测到代理或自动配置，未记录地址。",
                "Proxy or automatic configuration detected. Addresses omitted.",
            )
        } else {
            pick(
                "未发现显式代理配置。",
                "No explicit proxy configuration detected.",
            )
        }
        .into(),
    );
    let ps=crate::ps::run("$ErrorActionPreference='Stop'; Import-Module Microsoft.PowerShell.Security; Get-Command Get-AuthenticodeSignature,Get-AppxPackage,Add-AppxPackage | Out-Null; Write-Output 'READY'");
    let ready = ps
        .is_ok_and(|o| o.status.success() && String::from_utf8_lossy(&o.stdout).trim() == "READY");
    add(
        "components",
        "PowerShell / Authenticode",
        if ready { "ok" } else { "fail" },
        if ready {
            pick(
                "签名与应用部署组件可用",
                "Signature and deployment commands available",
            )
        } else {
            pick(
                "请检查 Windows PowerShell 5.1、Security 和 Appx 模块。",
                "Check Windows PowerShell 5.1 and the Security and Appx modules.",
            )
        }
        .into(),
    );
    let registration = install::installed_app_version();
    let (status, detail) = match &registration {
        Ok(Some(version)) => ("ok", version.clone()),
        Ok(None) => (
            "ok",
            pick("未检测到已注册版本", "No registration detected").into(),
        ),
        Err(err) => ("warn", err.message.clone()),
    };
    add(
        "installed",
        pick("当前用户注册版本", "Current user registration"),
        status,
        detail,
    );
    let version = registration.ok().flatten();
    let (_, dest) = download::resolve_target(app)?;
    if dest.is_file() {
        match verify::verify_package(&dest) {
            Ok(v) => add(
                "cache",
                pick("缓存验签", "Cache verification"),
                "ok",
                format!("{} v{}", v.identity, v.version),
            ),
            Err(e) => add(
                "cache",
                pick("缓存验签", "Cache verification"),
                "warn",
                format!(
                    "{} · {}",
                    e.code,
                    pick(
                        "请在缓存管理中复查，必要时重新下载。",
                        "Recheck the cache and download again if needed."
                    )
                ),
            ),
        }
    }
    let suggestion = recommend(&cmds::pkg_dir(app)?);
    let ok = !items.iter().any(|i| i.status == "fail");
    Ok(
        json!({"checks":items,"ok":ok,"installed_version":version,"architecture":sys::native_arch(),
        "os":env_check::os_summary_line(),"suggestion":suggestion,"installer":env!("CARGO_PKG_VERSION")}),
    )
}
