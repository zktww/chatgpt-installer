//! Diagnostic reports omit proxy endpoints, machine/account names and raw PowerShell output.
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
    #[cfg(windows)]
    {
        use winreg::{enums::HKEY_CURRENT_USER, RegKey};
        if let Ok(k) = RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Internet Settings")
        {
            let enabled = k.get_value::<u32, _>("ProxyEnable").unwrap_or(0) != 0
                || k.get_value::<String, _>("AutoConfigURL")
                    .is_ok_and(|v| !v.trim().is_empty());
            if enabled {
                return true;
            }
        }
    }
    ["HTTPS_PROXY", "HTTP_PROXY", "ALL_PROXY"]
        .iter()
        .any(|k| std::env::var_os(k).is_some_and(|v| !v.is_empty()))
}

pub fn report(app: &AppHandle) -> Result<Value, AppError> {
    use std::net::ToSocketAddrs;
    let (tx, rx) = std::sync::mpsc::channel();
    let start = std::time::Instant::now();
    std::thread::spawn(move || {
        let oa = ("persistent.oaistatic.com", 443)
            .to_socket_addrs()
            .is_ok_and(|mut v| v.next().is_some());
        let st = ("displaycatalog.mp.microsoft.com", 443)
            .to_socket_addrs()
            .is_ok_and(|mut v| v.next().is_some());
        let _ = tx.send((oa || st, start.elapsed().as_millis()));
    });
    // PowerShell can take seconds to cold-start. Overlap it with the CDN probe.
    let admin = sys::is_admin();
    let (mut items, ready, registration, machine, profile) = std::thread::scope(|scope| {
        let components = scope.spawn(|| {
            crate::ps::run("$ErrorActionPreference='Stop'; Import-Module Microsoft.PowerShell.Security; Get-Command Get-AuthenticodeSignature,Get-AppxPackage,Add-AppxPackage | Out-Null; Write-Output 'READY'")
                .is_ok_and(|o| o.status.success() && o.stdout.trim_ascii() == b"READY")
        });
        let registration = scope.spawn(install::confirmed_user_version);
        let provisioning = scope.spawn(|| admin.then(crate::deployment::provisioned_version));
        let profile = scope.spawn(|| crate::self_update::profile(app));
        let items = env_check::check_env(
            app,
            false,
            sys::native_arch(),
            crate::store::ProbeMode::Complete,
        );
        (
            items,
            components.join().unwrap_or(false),
            registration.join().ok().and_then(Result::ok),
            provisioning.join().ok().flatten().and_then(Result::ok),
            profile
                .join()
                .unwrap_or_else(|_| crate::self_update::unknown_profile()),
        )
    });
    let roots = cmds::collect_redaction_roots(app);
    for item in &mut items {
        item.detail = cmds::redact_log_pii(&item.detail, &roots);
    }
    let remaining = std::time::Duration::from_secs(4).saturating_sub(start.elapsed());
    let dns_ms = rx
        .recv_timeout(remaining)
        .ok()
        .filter(|(ok, _)| *ok)
        .map(|(_, ms)| ms);
    let (_, dest) = download::resolve_target(app)?;
    let verified = dest.is_file().then(|| verify::verify_package(&dest));
    let suggestion = recommend(&cmds::pkg_dir(app)?);
    let mut report = assemble(
        items,
        dns_ms,
        proxy_configured(),
        ready,
        registration,
        verified,
        suggestion,
    );
    report["installer_kind"] = json!(profile.build_kind);
    report["signature_status"] = json!(profile.signature_status);
    report["task_source"] = json!(profile.task_source);
    report["account"] = json!(if cmds::is_cross_account_elevation(app) {
        "cross_admin"
    } else if admin {
        "admin"
    } else {
        "user"
    });
    report["provisioning"] = json!(match &machine {
        Some(Some(_)) => "provisioned",
        Some(None) => "absent",
        None if admin => "unknown",
        None => "not_checked",
    });
    report["provisioned_version"] = json!(machine.flatten());
    report["history"] =
        crate::maintenance::diagnostics_history(&crate::settings::read_settings(app));
    Ok(report)
}

// None means the registration lookup failed. Some(None) is a confirmed absence.
fn assemble(
    mut items: Vec<env_check::EnvItem>,
    dns_ms: Option<u128>,
    proxy: bool,
    ready: bool,
    registration: Option<Option<String>>,
    verified: Option<Result<verify::VerifyInfo, AppError>>,
    suggestion: Option<String>,
) -> Value {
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
    match dns_ms {
        Some(ms) => add(
            "dns",
            "DNS",
            "ok",
            format!("persistent.oaistatic.com / displaycatalog.mp.microsoft.com · {ms} ms"),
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
    let (status, detail) = match &registration {
        Some(Some(version)) => ("ok", version.clone()),
        Some(None) => (
            "ok",
            pick("未检测到已注册版本", "No registration detected").into(),
        ),
        None => (
            "warn",
            pick(
                "无法确认当前用户的注册状态",
                "Could not confirm current registration",
            )
            .into(),
        ),
    };
    add(
        "installed",
        pick("当前用户注册版本", "Current user registration"),
        status,
        detail,
    );
    let version = registration.flatten();
    if let Some(verification) = verified {
        match verification {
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
    let ok = !items.iter().any(|i| i.status == "fail");
    json!({"checks":items,"ok":ok,"installed_version":version,"architecture":sys::native_arch(),
        "os":env_check::os_summary_line(),"suggestion":suggestion,"installer":env!("CARGO_PKG_VERSION")})
}

#[cfg(test)]
mod tests {
    use super::*;

    fn network(status: &'static str) -> Vec<env_check::EnvItem> {
        vec![env_check::EnvItem {
            id: "net",
            title: "CDN",
            status,
            detail: String::new(),
        }]
    }

    fn status<'a>(report: &'a Value, key: &str) -> &'a str {
        report["checks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == key)
            .unwrap()["status"]
            .as_str()
            .unwrap()
    }

    #[test]
    fn offline_cache_and_proxy_warnings_do_not_hide_a_component_failure() {
        let invalid = AppError::new("BAD_SIGNATURE", "private error", "private path");
        let v = assemble(
            network("warn"),
            None,
            true,
            false,
            None,
            Some(Err(invalid)),
            None,
        );
        assert_eq!(v["ok"], false);
        assert_eq!(status(&v, "components"), "fail");
        for label in ["dns", "cache", "installed", "proxy"] {
            assert_eq!(status(&v, label), "warn");
        }
        assert!(v.to_string().contains("BAD_SIGNATURE"));
        assert!(!v.to_string().contains("private"));
    }

    #[test]
    fn diagnosis_separates_missing_registration_from_failed_lookup_and_verified_cache() {
        let clean = assemble(network("ok"), Some(4), false, true, Some(None), None, None);
        assert_eq!(clean["ok"], true);
        assert_eq!(status(&clean, "installed"), "ok");
        assert!(clean["installed_version"].is_null());
        assert!(clean["checks"]
            .as_array()
            .unwrap()
            .iter()
            .all(|v| v["id"] != "cache"));
        let cached = verify::VerifyInfo {
            identity: "OpenAI.Codex".into(),
            version: "2.0".into(),
            size: 100,
            signature: "Valid".into(),
            publisher: "fixture-publisher-31b728".into(),
            issuer: "fixture-issuer-7c069b".into(),
        };
        let v = assemble(
            network("ok"),
            Some(1),
            true,
            true,
            Some(Some("1.0".into())),
            Some(Ok(cached)),
            Some("D:".into()),
        );
        assert_eq!(v["installed_version"], "1.0");
        assert_eq!(status(&v, "cache"), "ok");
        assert_eq!(status(&v, "proxy"), "ok");
        assert_eq!(v["suggestion"], "D:");
        let json = v.to_string();
        assert!(!json.contains("fixture-publisher-31b728"));
        assert!(!json.contains("fixture-issuer-7c069b"));
        assert_eq!(
            assemble(network("fail"), None, false, true, None, None, None)["ok"],
            false
        );
    }
}
