//! 环境检测：系统版本、架构、磁盘空间、网络连通性、管理员权限。
use serde::Serialize;
use tauri::AppHandle;

use crate::constants::*;
use crate::i18n::{current_lang, tr, Lang};
use crate::sys::is_admin;

#[derive(Debug, Clone, Serialize)]
pub struct EnvItem {
    pub id: &'static str,
    pub title: &'static str,
    pub detail: String,
    /// ok | warn | fail
    pub status: &'static str,
}

fn item(id: &'static str, title: &'static str, detail: String, status: &'static str) -> EnvItem {
    EnvItem {
        id,
        title,
        detail,
        status,
    }
}

/// 执行全部检查项。任一 fail 都应阻止进入下一步。
/// Run network probes concurrently with the local checks.
pub fn check_env(
    app: &AppHandle,
    download_only: bool,
    arch: &str,
    mode: crate::store::ProbeMode,
) -> Vec<EnvItem> {
    let lang = current_lang();
    std::thread::scope(|s| {
        let target = crate::download::target_for(app, arch).ok();
        let net = s.spawn(move || {
            let mut net = check_network(lang, arch, mode);
            if let Some((_, path)) = target {
                apply_offline_cache(&mut net, lang, &path);
            }
            net
        });
        let mut local = vec![check_os(lang), check_arch(lang, arch)];
        if !download_only {
            local.push(check_disk(app, lang, None));
            local.push(check_appx(lang));
        }
        let net = net.join().unwrap_or_else(|_| {
            let detail = tr(
                lang,
                "网络检测异常退出",
                "Network check exited unexpectedly",
            );
            item(
                "net",
                tr(lang, "网络连通", "Network"),
                detail.into(),
                "fail",
            )
        });
        if download_only {
            // Reuse the completed network check for the requested architecture.
            local.push(check_disk(app, lang, Some(arch)));
        }
        let mut all = local;
        all.push(net);
        if !download_only {
            all.push(check_admin(lang));
        }
        all
    })
}

fn apply_offline_cache(net: &mut EnvItem, lang: Lang, dest: &std::path::Path) {
    if net.status != "fail" {
        return;
    }
    if let Ok(Some(_)) = crate::transfer::reusable_cache_size(dest) {
        net.status = "warn";
        net.detail = tr(
            lang,
            "无法连接官方下载源，将校验已有缓存包",
            "Official sources unavailable. The cached package will be verified.",
        )
        .into();
    } else if dest.with_extension("part").is_file() {
        net.detail.push_str(tr(
            lang,
            "。未完成的下载已保留，请联网后继续。",
            ". The unfinished download has been kept. Reconnect to resume.",
        ));
    }
}

fn check_os(lang: Lang) -> EnvItem {
    let title = tr(lang, "操作系统", "Operating System");
    #[cfg(windows)]
    {
        let key = winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE)
            .open_subkey("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion");
        let build: u32 = key
            .as_ref()
            .ok()
            .and_then(|k| k.get_value::<String, _>("CurrentBuildNumber").ok())
            .and_then(|s| s.trim().parse().ok())
            .unwrap_or(0);
        if build == 0 {
            let detail = tr(
                lang,
                "无法读取系统版本号",
                "Unable to read Windows build number",
            );
            return item("os", title, detail.into(), "fail");
        }
        // Win11 的 ProductName 仍写着 "Windows 10"，按 Build 号判断更准
        let name = if build >= 22000 {
            "Windows 11"
        } else {
            "Windows 10"
        };
        let display = key
            .as_ref()
            .ok()
            .and_then(|k| k.get_value::<String, _>("DisplayVersion").ok())
            .map(|v| format!(" {}", v.trim()))
            .unwrap_or_default();
        let ok = build >= MIN_BUILD_NUMBER;
        let detail = match (lang, ok) {
            (Lang::Zh, true) => format!("{name}{display}（Build {build}），满足要求"),
            (Lang::Zh, false) => format!(
                "{name}{display}（Build {build}），版本过低，需要 Build {MIN_BUILD_NUMBER} 及以上"
            ),
            (Lang::En, true) => format!("{name}{display} (Build {build}), supported"),
            (Lang::En, false) => format!(
                "{name}{display} (Build {build}), requires Build {MIN_BUILD_NUMBER} or later"
            ),
        };
        item("os", title, detail, if ok { "ok" } else { "fail" })
    }
    #[cfg(not(windows))]
    {
        let detail = tr(
            lang,
            "此安装器仅支持 Windows",
            "This installer only runs on Windows",
        );
        item("os", title, detail.into(), "fail")
    }
}

/// 供本地 `.msix` 直接验签/安装前快速核验 Windows 最低版本（非 Windows 测试环境返回 Ok）。
pub fn ensure_supported_windows_build() -> Result<(), crate::errors::AppError> {
    #[cfg(windows)]
    {
        let lang = current_lang();
        let build: u32 = winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE)
            .open_subkey("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion")
            .ok()
            .and_then(|k| k.get_value::<String, _>("CurrentBuildNumber").ok())
            .and_then(|s| s.trim().parse().ok())
            .unwrap_or(0);
        if build > 0 && build < MIN_BUILD_NUMBER {
            return Err(crate::errors::AppError::new(
                "UNSUPPORTED_OS_BUILD",
                tr(lang, "Windows 系统版本过低", "Windows version is too old"),
                match lang {
                    Lang::Zh => format!(
                        "当前系统为 Build {build}，官方 ChatGPT 要求 Windows 10 Build {MIN_BUILD_NUMBER}（2004）或更高版本。"
                    ),
                    Lang::En => format!(
                        "Current build is {build}; official ChatGPT requires Windows 10 Build {MIN_BUILD_NUMBER} (2004) or later."
                    ),
                },
            ));
        }
    }
    Ok(())
}

fn check_arch(lang: Lang, arch: &str) -> EnvItem {
    let title = tr(lang, "CPU 架构", "CPU Architecture");

    let label = match arch {
        "x86_64" => "x64",
        "aarch64" => "ARM64",
        other => other,
    };
    match msix_filename_for_arch(arch) {
        Some(f) => item(
            "arch",
            title,
            match lang {
                Lang::Zh => format!("{label}，已自动匹配安装包 {f}"),
                Lang::En => format!("{label}, matched package {f}"),
            },
            "ok",
        ),
        None => item(
            "arch",
            title,
            match lang {
                Lang::Zh => format!("{label} 不受支持（仅支持 x64 / ARM64）"),
                Lang::En => format!("{label} is unsupported (x64 / ARM64 only)"),
            },
            "fail",
        ),
    }
}

fn system_drive_root() -> std::path::PathBuf {
    if let Some(sd) = std::env::var_os("SystemDrive") {
        let s = sd.to_string_lossy();
        let trimmed = s.trim().trim_end_matches(['\\', '/']);
        if !trimmed.is_empty() {
            return std::path::PathBuf::from(format!("{trimmed}\\"));
        }
    }
    std::path::PathBuf::from(r"C:\")
}

/// 提取 Windows 盘符（如 `C:\foo` 或 `\\?\d:\bar` -> `Some('C')` / `Some('D')`）；UNC 等非盘符路径返回 `None`。
pub(crate) fn drive_letter(path: &std::path::Path) -> Option<char> {
    let raw = path.to_string_lossy();
    let s = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    let mut chars = s.chars();
    let first = chars.next()?;
    let second = chars.next()?;
    if first.is_ascii_alphabetic() && second == ':' {
        Some(first.to_ascii_uppercase())
    } else {
        None
    }
}

/// 路径所在盘的展示名（如 `D: 盘` / `Drive D:`）；非盘符路径显示路径本身。
fn drive_label(path: &std::path::Path, lang: Lang) -> String {
    if let Some(d) = drive_letter(path) {
        return match lang {
            Lang::Zh => format!("{d}: 盘"),
            Lang::En => format!("Drive {d}:"),
        };
    }
    path.display().to_string()
}

/// 供后台自动更新复用的空间预检：同盘要求 ≥ 4 GB；跨盘要求下载盘 ≥ 1.5 GB 且系统盘 ≥ 2.5 GB。
pub fn has_enough_disk_space(pkg_dir: &std::path::Path) -> bool {
    let sys_root = system_drive_root();
    let same_drive = match (drive_letter(pkg_dir), drive_letter(&sys_root)) {
        (Some(a), Some(b)) => a == b,
        _ => true,
    };
    if same_drive {
        crate::sys::free_bytes(pkg_dir).is_none_or(|free| free >= REQUIRED_DISK_BYTES)
    } else {
        let dl_ok = crate::sys::free_bytes(pkg_dir).is_none_or(|free| free >= DOWNLOAD_DRIVE_BYTES);
        let sys_ok =
            crate::sys::free_bytes(&sys_root).is_none_or(|free| free >= SYSTEM_DRIVE_BYTES);
        dl_ok && sys_ok
    }
}

fn evaluate_disk_space_lang(
    dl_label: &str,
    dl_free: Option<u64>,
    sys_label: Option<&str>,
    sys_free: Option<u64>,
    lang: Lang,
) -> (&'static str, String) {
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    // 同盘（默认都在 C 盘）
    let Some(sys_label) = sys_label else {
        let need_gb = REQUIRED_DISK_BYTES as f64 / GIB;
        return match dl_free {
            Some(free) => {
                let gb = free as f64 / GIB;
                let ok = free >= REQUIRED_DISK_BYTES;
                let msg = match lang {
                    Lang::Zh => format!("{dl_label} 可用 {gb:.1} GB（需要 ≥ {need_gb:.0} GB）"),
                    Lang::En => format!("{dl_label} {gb:.1} GB free (requires ≥ {need_gb:.0} GB)"),
                };
                (if ok { "ok" } else { "fail" }, msg)
            }
            None => (
                "warn",
                match lang {
                    Lang::Zh => format!("无法读取磁盘空间，请确保至少有 {need_gb:.0} GB 可用"),
                    Lang::En => format!(
                        "Unable to check free space; ensure at least {need_gb:.0} GB is available"
                    ),
                },
            ),
        };
    };

    // 跨盘（例如下载改到 D 盘，但 MSIX 安装仍需解压到 C 盘 WindowsApps）
    let dl_need = DOWNLOAD_DRIVE_BYTES as f64 / GIB;
    let sys_need = SYSTEM_DRIVE_BYTES as f64 / GIB;
    match (dl_free, sys_free) {
        (Some(df), Some(sf)) => {
            let d_gb = df as f64 / GIB;
            let s_gb = sf as f64 / GIB;
            let d_ok = df >= DOWNLOAD_DRIVE_BYTES;
            let s_ok = sf >= SYSTEM_DRIVE_BYTES;
            match (lang, d_ok, s_ok) {
                (Lang::Zh, true, true) => (
                    "ok",
                    format!(
                        "下载位置 {dl_label} 可用 {d_gb:.1} GB（需 ≥ {dl_need:.1} GB），系统 {sys_label} 可用 {s_gb:.1} GB（需 ≥ {sys_need:.1} GB）"
                    ),
                ),
                (Lang::Zh, true, false) => (
                    "fail",
                    format!(
                        "系统 {sys_label} 可用 {s_gb:.1} GB 不足（安装展开需 ≥ {sys_need:.1} GB；下载位置 {dl_label} 可用 {d_gb:.1} GB）"
                    ),
                ),
                (Lang::Zh, false, true) => (
                    "fail",
                    format!(
                        "下载位置 {dl_label} 可用 {d_gb:.1} GB 不足（缓存安装包需 ≥ {dl_need:.1} GB；系统 {sys_label} 可用 {s_gb:.1} GB）"
                    ),
                ),
                (Lang::Zh, false, false) => (
                    "fail",
                    format!(
                        "下载位置 {dl_label} 可用 {d_gb:.1} GB（需 ≥ {dl_need:.1} GB）、系统 {sys_label} 可用 {s_gb:.1} GB（需 ≥ {sys_need:.1} GB）均不足"
                    ),
                ),
                (Lang::En, true, true) => (
                    "ok",
                    format!(
                        "Download {dl_label} {d_gb:.1} GB free (≥ {dl_need:.1} GB), System {sys_label} {s_gb:.1} GB free (≥ {sys_need:.1} GB)"
                    ),
                ),
                (Lang::En, true, false) => (
                    "fail",
                    format!(
                        "System {sys_label} only has {s_gb:.1} GB free (needs ≥ {sys_need:.1} GB to unpack; Download {dl_label} has {d_gb:.1} GB)"
                    ),
                ),
                (Lang::En, false, true) => (
                    "fail",
                    format!(
                        "Download {dl_label} only has {d_gb:.1} GB free (needs ≥ {dl_need:.1} GB; System {sys_label} has {s_gb:.1} GB)"
                    ),
                ),
                (Lang::En, false, false) => (
                    "fail",
                    format!(
                        "Insufficient space on both Download {dl_label} ({d_gb:.1} / {dl_need:.1} GB) and System {sys_label} ({s_gb:.1} / {sys_need:.1} GB)"
                    ),
                ),
            }
        }
        (Some(df),None) if df < DOWNLOAD_DRIVE_BYTES => (
            "fail",
            match lang {
                Lang::Zh => format!("下载位置 {dl_label} 空间不足，至少需要 {dl_need:.1} GB。还需检查系统盘。"),
                Lang::En => format!("Download {dl_label} needs {dl_need:.1} GB free. Check the system drive as well."),
            },
        ),
        (None,Some(sf)) if sf < SYSTEM_DRIVE_BYTES => (
            "fail",
            match lang {
                Lang::Zh => format!("系统 {sys_label} 空间不足，至少需要 {sys_need:.1} GB。还需检查下载盘。"),
                Lang::En => format!("System {sys_label} needs {sys_need:.1} GB free. Check the download drive as well."),
            },
        ),
        _ => (
            "warn",
            match lang {
                Lang::Zh => format!(
                    "无法完整读取磁盘空间，请确保下载盘 ≥ {dl_need:.1} GB 且系统盘 ≥ {sys_need:.1} GB"
                ),
                Lang::En => format!(
                    "Unable to check free space; ensure ≥ {dl_need:.1} GB on download drive and ≥ {sys_need:.1} GB on system drive"
                ),
            },
        ),
    }
}

#[cfg(test)]
fn evaluate_disk_space(
    dl_label: &str,
    dl_free: Option<u64>,
    sys_label: Option<&str>,
    sys_free: Option<u64>,
) -> (&'static str, String) {
    evaluate_disk_space_lang(dl_label, dl_free, sys_label, sys_free, Lang::Zh)
}

fn check_disk(app: &AppHandle, lang: Lang, download_arch: Option<&str>) -> EnvItem {
    let title = tr(lang, "磁盘空间", "Disk Space");
    // 同时检查下载目录所在盘与系统盘（用户把下载改到 D 盘时，Windows 安装 MSIX 仍需在 C 盘解压约 1.65 GB）
    let dir = match crate::cmds::pkg_dir(app) {
        Ok(d) => d,
        Err(e) => {
            return item(
                "disk",
                title,
                match lang {
                    Lang::Zh => format!("无法确定下载目录：{}", e.message),
                    Lang::En => format!("Unable to resolve download directory: {}", e.message),
                },
                "warn",
            )
        }
    };
    let sys_root = system_drive_root();
    let same_drive = match (drive_letter(&dir), drive_letter(&sys_root)) {
        (Some(a), Some(b)) => a == b,
        _ => true,
    };
    let dl_label = drive_label(&dir, lang);
    let dl_free = crate::sys::free_bytes(&dir);
    if let Some(arch) = download_arch {
        let required =
            crate::download::target_for(app, arch).map_or(DOWNLOAD_DRIVE_BYTES, |(url, dest)| {
                crate::download::resume_space(
                    &dest,
                    dl_free,
                    || crate::download::download_space_for_arch(arch, &url, &dest),
                    |source| {
                        crate::store::refresh_resume_metadata(arch, source);
                        crate::download::refresh_versioned_resume_metadata(&url, &dest);
                    },
                )
            });
        let mib = required.div_ceil(1024 * 1024);
        let (status, detail) = match dl_free {
            Some(n) if n < required => (
                "fail",
                match lang {
                    Lang::Zh => format!("下载目录至少需要 {mib} MiB 可用空间"),
                    Lang::En => format!("At least {mib} MiB free required for download"),
                },
            ),
            Some(_) => (
                "ok",
                tr(lang, "下载空间充足", "Enough space for download").to_owned(),
            ),
            None => (
                "warn",
                tr(
                    lang,
                    "无法读取下载盘可用空间",
                    "Cannot read available space on download drive",
                )
                .to_owned(),
            ),
        };
        return item("disk", title, format!("{dl_label} · {detail}"), status);
    }
    let (status, detail) = if same_drive {
        evaluate_disk_space_lang(&dl_label, dl_free, None, None, lang)
    } else {
        let sys_label = drive_label(&sys_root, lang);
        let sys_free = crate::sys::free_bytes(&sys_root);
        evaluate_disk_space_lang(&dl_label, dl_free, Some(&sys_label), sys_free, lang)
    };
    item("disk", title, detail, status)
}

fn evaluate_dual_network(lang: Lang, report: &crate::store::DualSourceReport) -> EnvItem {
    let title = tr(lang, "网络连通", "Network");
    match (&report.openai, &report.store) {
        (Ok(oa), Ok(_)) => item(
            "net",
            title,
            match lang {
                Lang::Zh => format!(
                    "双官方源均可达（OpenAI CDN ~{}ms · Microsoft Store ~{}ms）",
                    oa.latency_ms, report.store_latency_ms
                ),
                Lang::En => format!(
                    "Both official sources reachable (OpenAI CDN ~{} ms · Microsoft Store ~{} ms)",
                    oa.latency_ms, report.store_latency_ms
                ),
            },
            "ok",
        ),
        (Ok(oa), Err(st_err)) => {
            let reason = crate::store::concise_error_reason(st_err, lang);
            let detail = match lang {
                Lang::Zh => format!(
                    "OpenAI CDN 可达（~{}ms）；Microsoft Store {reason}，将使用 OpenAI 源",
                    oa.latency_ms
                ),
                Lang::En => format!(
                    "OpenAI CDN reachable (~{} ms); Microsoft Store {reason}, using OpenAI CDN",
                    oa.latency_ms
                ),
            };
            item("net", title, detail, "warn")
        }
        (Err(oa_err), Ok(_)) => {
            let reason = crate::store::concise_error_reason(oa_err, lang);
            let detail = match lang {
                Lang::Zh => format!(
                    "Microsoft Store 可达（~{}ms）；OpenAI CDN {reason}，将使用微软商店源",
                    report.store_latency_ms
                ),
                Lang::En => format!(
                    "Microsoft Store reachable (~{} ms); OpenAI CDN {reason}, using Microsoft Store",
                    report.store_latency_ms
                ),
            };
            item("net", title, detail, "warn")
        }
        (Err(oa_err), Err(st_err)) => {
            let oa = crate::store::concise_error_reason(oa_err, lang);
            let st = crate::store::concise_error_reason(st_err, lang);
            let detail = match lang {
                Lang::Zh => format!("无法连接官方下载源（OpenAI CDN {oa}；Microsoft Store {st}）"),
                Lang::En => {
                    format!("Official sources unreachable (OpenAI CDN {oa}; Microsoft Store {st})")
                }
            };
            item("net", title, detail, "fail")
        }
    }
}

fn check_network(lang: Lang, arch: &str, mode: crate::store::ProbeMode) -> EnvItem {
    let title = tr(lang, "网络连通", "Network");
    if msix_url_for_arch(arch).is_none() {
        let detail = tr(
            lang,
            "架构不受支持，无法确定下载地址",
            "Unsupported architecture; cannot determine download URL",
        );
        return item("net", title, detail.into(), "fail");
    }
    match tauri::async_runtime::block_on(crate::store::probe_sources(arch, mode)) {
        Ok(report) => evaluate_dual_network(lang, &report),
        Err(e) => item(
            "net",
            title,
            match lang {
                Lang::Zh => format!("无法连接官方下载源：{e}"),
                Lang::En => format!("Cannot reach official sources: {e}"),
            },
            "fail",
        ),
    }
}

fn check_admin(lang: Lang) -> EnvItem {
    let title = tr(lang, "管理员权限", "Administrator Privileges");
    if is_admin() {
        let detail = tr(
            lang,
            "当前已具备管理员权限",
            "Running with administrator privileges",
        );
        item("admin", title, detail.into(), "ok")
    } else {
        let detail = tr(
            lang,
            "当前为普通权限：通常可直接为当前用户安装，必要时会请求一次提权",
            "Standard user mode; elevation will be requested once during install if needed",
        );
        item("admin", title, detail.into(), "warn")
    }
}

/// Windows 系统服务启动类型状态（读取 `HKLM\SYSTEM\CurrentControlSet\Services\<Name>\Start`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SvcStart {
    /// `Start` 为 0..=3（自动或手动按需启动）
    #[cfg(any(windows, test))]
    Enabled(u32),
    /// `Start` 为 4（被系统优化工具或策略禁用）
    Disabled,
    /// 注册表中不存在该服务（极端精简版镜像移除了组件）
    Missing,
    /// 权限受限或非 Windows 环境无法读取
    Unknown,
}

#[cfg(windows)]
fn read_service_start(name: &str) -> SvcStart {
    use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_READ};
    let hklm = winreg::RegKey::predef(HKEY_LOCAL_MACHINE);
    let path = format!("SYSTEM\\CurrentControlSet\\Services\\{name}");
    match hklm.open_subkey_with_flags(&path, KEY_READ) {
        Ok(key) => match key.get_value::<u32, _>("Start") {
            Ok(4) => SvcStart::Disabled,
            Ok(v) => SvcStart::Enabled(v),
            Err(_) => SvcStart::Unknown,
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => SvcStart::Missing,
        Err(_) => SvcStart::Unknown,
    }
}

/// 读取 MSIX 部署关键服务（`AppXSvc`、`ClipSVC`）与旁加载策略注册表项（只读，毫秒级）。
pub fn inspect_appx_state() -> (SvcStart, SvcStart, Option<u32>, Option<u32>) {
    #[cfg(windows)]
    {
        use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_READ};
        let hklm = winreg::RegKey::predef(HKEY_LOCAL_MACHINE);
        let gpo_allow = hklm
            .open_subkey_with_flags("SOFTWARE\\Policies\\Microsoft\\Windows\\Appx", KEY_READ)
            .ok()
            .and_then(|k| k.get_value::<u32, _>("AllowAllTrustedApps").ok());
        let unlock_allow = hklm
            .open_subkey_with_flags(
                "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\AppModelUnlock",
                KEY_READ,
            )
            .ok()
            .and_then(|k| k.get_value::<u32, _>("AllowAllTrustedApps").ok());
        (
            read_service_start("AppXSvc"),
            read_service_start("ClipSVC"),
            gpo_allow,
            unlock_allow,
        )
    }
    #[cfg(not(windows))]
    {
        (SvcStart::Unknown, SvcStart::Unknown, None, None)
    }
}

/// 是否检测到 `AppXSvc` 或 `ClipSVC` 被显式设为禁用（供安装失败时判断是否值得请求提权自动修复）。
pub fn has_disabled_appx_service() -> bool {
    let (appx, clip, _, _) = inspect_appx_state();
    appx == SvcStart::Disabled || clip == SvcStart::Disabled
}

/// Only an explicitly disabled local setting is actionable. A licensing
/// failure, absent setting or managed policy is not evidence for a repair.
pub(crate) fn sideloading_disabled_locally(gpo: Option<u32>, local: Option<u32>) -> bool {
    gpo.is_none() && local == Some(0)
}

/// 供诊断日志头部输出的脱敏系统版本摘要（不含主机名与用户名）。
pub fn os_summary_line() -> String {
    #[cfg(windows)]
    {
        let key = winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE)
            .open_subkey("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion");
        let build: u32 = key
            .as_ref()
            .ok()
            .and_then(|k| k.get_value::<String, _>("CurrentBuildNumber").ok())
            .and_then(|s| s.trim().parse().ok())
            .unwrap_or(0);
        if build == 0 {
            return "Windows (unknown build)".to_string();
        }
        let name = if build >= 22000 {
            "Windows 11"
        } else {
            "Windows 10"
        };
        let display = key
            .as_ref()
            .ok()
            .and_then(|k| k.get_value::<String, _>("DisplayVersion").ok())
            .map(|v| format!(" {}", v.trim()))
            .unwrap_or_default();
        format!("{name}{display} (Build {build})")
    }
    #[cfg(not(windows))]
    {
        std::env::consts::OS.to_string()
    }
}

pub(crate) fn evaluate_appx_readiness(
    appx_svc: SvcStart,
    clip_svc: SvcStart,
    gpo_allow: Option<u32>,
    unlock_allow: Option<u32>,
    lang: Lang,
) -> (&'static str, String) {
    let mut missing = Vec::new();
    if appx_svc == SvcStart::Missing {
        missing.push("AppXSvc");
    }
    if clip_svc == SvcStart::Missing {
        missing.push("ClipSVC");
    }
    if !missing.is_empty() {
        let joined = missing.join(" / ");
        let msg = match lang {
            Lang::Zh => format!("系统缺少部署服务组件（{joined}），精简镜像可能已移除 MSIX 支持"),
            Lang::En => {
                format!("Required Windows deployment service ({joined}) is missing on this OS")
            }
        };
        return ("fail", msg);
    }

    let mut disabled = Vec::new();
    if appx_svc == SvcStart::Disabled {
        disabled.push("AppXSvc");
    }
    if clip_svc == SvcStart::Disabled {
        disabled.push("ClipSVC");
    }
    if gpo_allow == Some(0) {
        return (
            "fail",
            tr(
                lang,
                "组织策略已禁用旁加载，请联系系统管理员",
                "Sideloading is disabled by policy. Contact your administrator.",
            )
            .into(),
        );
    }
    let sideload_off = sideloading_disabled_locally(gpo_allow, unlock_allow);

    match (!disabled.is_empty(), sideload_off, lang) {
        (true, true, Lang::Zh) => (
            "warn",
            format!(
                "服务 {} 已禁用且旁加载关闭，确认后可修复本地设置",
                disabled.join(" / ")
            ),
        ),
        (true, true, Lang::En) => (
            "warn",
            format!(
                "Service {} and sideloading are disabled; confirm local repairs to continue",
                disabled.join(" / ")
            ),
        ),
        (true, false, Lang::Zh) => (
            "warn",
            format!("系统服务 {} 已被禁用，确认后可恢复", disabled.join(" / ")),
        ),
        (true, false, Lang::En) => (
            "warn",
            format!(
                "Service {} is disabled; confirm to restore it",
                disabled.join(" / ")
            ),
        ),
        (false, true, Lang::Zh) => (
            "warn",
            "应用旁加载策略当前关闭，确认后可开启本地旁加载".to_string(),
        ),
        (false, true, Lang::En) => (
            "warn",
            "App sideloading is disabled; confirm to enable it".to_string(),
        ),
        (false, false, Lang::Zh) => ("ok", "AppXSvc、ClipSVC 与应用旁加载策略正常".to_string()),
        (false, false, Lang::En) => (
            "ok",
            "AppXSvc, ClipSVC, and sideloading policy ready".to_string(),
        ),
    }
}

fn check_appx(lang: Lang) -> EnvItem {
    let title = tr(lang, "部署服务", "Deployment Services");
    let (appx, clip, gpo, unlock) = inspect_appx_state();
    let (status, detail) = evaluate_appx_readiness(appx, clip, gpo, unlock, lang);
    item("appx", title, detail, status)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::Path;

    #[test]
    fn offline_check_never_accepts_old_package_over_an_unfinished_download() {
        let tmp = tempfile::tempdir().unwrap();
        let dest = tmp.path().join("ChatGPT-x64.msix");
        for lang in [Lang::Zh, Lang::En] {
            fs::write(&dest, b"old").unwrap();
            let mut net = item("net", "CDN", "offline".into(), "fail");
            apply_offline_cache(&mut net, lang, &dest);
            assert_eq!(net.status, "warn");
            let part = dest.with_extension("part");
            fs::write(&part, b"unfinished").unwrap();
            let mut net = item("net", "CDN", "offline".into(), "fail");
            apply_offline_cache(&mut net, lang, &dest);
            assert_eq!(net.status, "fail");
            assert!(net.detail.contains(tr(lang, "请联网", "Reconnect")));
            fs::remove_file(part).unwrap();
        }
    }

    #[test]
    fn extracts_drive_letters() {
        assert_eq!(drive_letter(Path::new(r"C:\Users\demo")), Some('C'));
        assert_eq!(drive_letter(Path::new(r"\\?\d:\Downloads")), Some('D'));
        assert_eq!(drive_letter(Path::new(r"\\server\share\dir")), None);
    }

    #[test]
    fn unavailable_drive_information_cannot_mask_a_known_shortfall() {
        for lang in [Lang::Zh, Lang::En] {
            let check = |download, system| {
                evaluate_disk_space_lang("D:", download, Some("C:"), system, lang).0
            };
            for (download, system) in [
                (None, Some(0)),
                (Some(0), None),
                (Some(0), Some(0)),
                (Some(DOWNLOAD_DRIVE_BYTES - 1), Some(SYSTEM_DRIVE_BYTES)),
                (Some(DOWNLOAD_DRIVE_BYTES), Some(SYSTEM_DRIVE_BYTES - 1)),
            ] {
                assert_eq!(check(download, system), "fail");
            }
            assert_eq!(check(None, Some(SYSTEM_DRIVE_BYTES)), "warn");
            assert_eq!(check(Some(DOWNLOAD_DRIVE_BYTES), None), "warn");
            assert_eq!(
                check(Some(DOWNLOAD_DRIVE_BYTES), Some(SYSTEM_DRIVE_BYTES)),
                "ok"
            );
            assert_eq!(
                evaluate_disk_space_lang("C:", None, None, None, lang).0,
                "warn"
            );
            assert_eq!(
                evaluate_disk_space_lang("C:", Some(REQUIRED_DISK_BYTES), None, None, lang).0,
                "ok"
            );
        }
    }

    #[test]
    fn dual_network_evaluation_warns_on_single_source_and_fails_only_when_both_unreachable() {
        use crate::store::{DualSourceReport, OpenAiSourceInfo, StoreCatalogEntry};

        let oa = OpenAiSourceInfo {
            version: Some("26.1215.2850.0".into()),
            etag: Some("\"e\"".into()),
            latency_ms: 50,
        };
        let st = StoreCatalogEntry {
            package_full_name: "OpenAI.Codex_26.1215.5372.0_x64__2p2nqsd0c76g0".into(),
            version: "26.1215.5372.0".into(),
            arch: "x64",
            wu_category_id: "fdf7dba1-a7bc-4592-ad8e-04aa3b974675".into(),
            sha256_hex: "94e91e1f0d3318642286d84720d126df787ae108da14a0a96cb6b9d44c8229f0".into(),
            max_download_bytes: 855_617_695,
        };

        let both_ok = DualSourceReport {
            openai: Ok(oa.clone()),
            store: Ok(st.clone()),
            store_latency_ms: 90,
        };
        let oa_only = DualSourceReport {
            openai: Ok(oa),
            store: Err("timed out".into()),
            store_latency_ms: 0,
        };
        let st_only = DualSourceReport {
            openai: Err("HTTP 503".into()),
            store: Ok(st),
            store_latency_ms: 90,
        };
        let neither = DualSourceReport {
            openai: Err("HTTP 503".into()),
            store: Err("timed out".into()),
            store_latency_ms: 0,
        };

        for lang in [Lang::Zh, Lang::En] {
            assert_eq!(evaluate_dual_network(lang, &both_ok).status, "ok");
            assert_eq!(evaluate_dual_network(lang, &oa_only).status, "warn");
            assert_eq!(evaluate_dual_network(lang, &st_only).status, "warn");
            assert_eq!(evaluate_dual_network(lang, &neither).status, "fail");
        }
        let zh = evaluate_dual_network(Lang::Zh, &oa_only).detail;
        assert!(zh.contains("Microsoft Store 连接超时"), "{zh}");
        let en = evaluate_dual_network(Lang::En, &st_only).detail;
        assert!(
            en.contains("OpenAI CDN HTTP 503, using Microsoft Store"),
            "{en}"
        );
        let down = evaluate_dual_network(Lang::Zh, &neither).detail;
        assert!(
            down.contains("OpenAI CDN HTTP 503；Microsoft Store 连接超时"),
            "{down}"
        );
    }

    #[test]
    fn readiness_gives_precedence_to_managed_policy_over_local_repairs() {
        for lang in [Lang::Zh, Lang::En] {
            assert_eq!(check_arch(lang, "arm64").status, "ok");
            assert_eq!(check_arch(lang, "x86").status, "fail");
            assert_eq!(
                check_network(lang, "unknown", crate::store::ProbeMode::Complete).status,
                "fail"
            );
            for (service, gpo, local, expected) in [
                (SvcStart::Disabled, Some(0), Some(0), "fail"),
                (SvcStart::Missing, None, Some(1), "fail"),
                (SvcStart::Disabled, None, Some(0), "warn"),
                (SvcStart::Disabled, None, Some(1), "warn"),
                (SvcStart::Enabled(3), None, Some(0), "warn"),
                (SvcStart::Enabled(3), Some(1), Some(0), "ok"),
            ] {
                assert_eq!(
                    evaluate_appx_readiness(SvcStart::Enabled(3), service, gpo, local, lang).0,
                    expected
                );
            }
        }
    }

    #[test]
    fn evaluates_same_and_split_drives() {
        let gib = 1024u64.pow(3);
        assert_eq!(
            evaluate_disk_space("C: 盘", Some(5 * gib), None, None).0,
            "ok"
        );
        assert_eq!(
            evaluate_disk_space("C: 盘", Some(3 * gib), None, None).0,
            "fail"
        );
        // 下载盘 D: 2 GB（≥ 1.5 GB），系统盘 C: 3 GB（≥ 2.5 GB）-> 通过
        assert_eq!(
            evaluate_disk_space("D: 盘", Some(2 * gib), Some("C: 盘"), Some(3 * gib)).0,
            "ok"
        );
        // 下载盘 D: 50 GB 充足，但系统盘 C: 仅 1 GB -> 失败并提示系统盘不足
        let (st, msg) = evaluate_disk_space("D: 盘", Some(50 * gib), Some("C: 盘"), Some(gib));
        assert_eq!(st, "fail");
        assert!(msg.contains("C: 盘"));
        // 下载盘 D: 仅 1 GB 不足，系统盘 C: 20 GB 充足 -> 失败并提示下载盘不足
        let (st2, msg2) = evaluate_disk_space("D: 盘", Some(gib), Some("C: 盘"), Some(20 * gib));
        assert_eq!(st2, "fail");
        assert!(msg2.contains("D: 盘"));

        let (st_en, msg_en) = evaluate_disk_space_lang(
            "Drive D:",
            Some(50 * gib),
            Some("Drive C:"),
            Some(gib),
            Lang::En,
        );
        assert_eq!(st_en, "fail");
        assert!(msg_en.contains("Drive C:"));
    }

    #[test]
    fn evaluates_appx_service_and_sideload_states() {
        assert_eq!(
            evaluate_appx_readiness(
                SvcStart::Enabled(3),
                SvcStart::Enabled(3),
                None,
                Some(1),
                Lang::Zh
            )
            .0,
            "ok"
        );
        let (st_missing, msg_missing) = evaluate_appx_readiness(
            SvcStart::Missing,
            SvcStart::Enabled(3),
            None,
            None,
            Lang::En,
        );
        assert_eq!(st_missing, "fail");
        assert!(msg_missing.contains("AppXSvc"));

        let (st_dis, msg_dis) = evaluate_appx_readiness(
            SvcStart::Enabled(3),
            SvcStart::Disabled,
            None,
            None,
            Lang::Zh,
        );
        assert_eq!(st_dis, "warn");
        assert!(msg_dis.contains("ClipSVC"));

        let (st_pol, _) = evaluate_appx_readiness(
            SvcStart::Enabled(3),
            SvcStart::Enabled(3),
            Some(0),
            Some(1),
            Lang::En,
        );
        assert_eq!(st_pol, "fail");
    }
}
