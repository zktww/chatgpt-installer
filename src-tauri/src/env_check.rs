//! 环境检测：系统版本、架构、磁盘空间、网络连通性、管理员权限。
use serde::Serialize;
use tauri::AppHandle;

use crate::constants::*;
use crate::sys::{is_admin, native_arch};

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
/// 网络检测最慢（最多 15 秒），放到独立线程与本地检测并行。
pub fn check_env(app: &AppHandle) -> Vec<EnvItem> {
    std::thread::scope(|s| {
        let net = s.spawn(check_network);
        let local = vec![check_os(), check_arch(), check_disk(app)];
        let net = net
            .join()
            .unwrap_or_else(|_| item("net", "网络连通", "网络检测异常退出".into(), "fail"));
        let mut all = local;
        all.push(net);
        all.push(check_admin());
        all
    })
}

fn check_os() -> EnvItem {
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
            return item("os", "操作系统", "无法读取系统版本号".into(), "fail");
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
        item(
            "os",
            "操作系统",
            format!(
                "{}{}（Build {}）{}",
                name,
                display,
                build,
                if ok {
                    "，满足要求".to_string()
                } else {
                    format!("，版本过低，需要 Build {} 及以上", MIN_BUILD_NUMBER)
                }
            ),
            if ok { "ok" } else { "fail" },
        )
    }
    #[cfg(not(windows))]
    {
        item("os", "操作系统", "此安装器仅支持 Windows".into(), "fail")
    }
}

fn check_arch() -> EnvItem {
    let arch = native_arch();
    let label = match arch {
        "x86_64" => "x64",
        "aarch64" => "ARM64",
        other => other,
    };
    match msix_filename_for_arch(arch) {
        Some(f) => item(
            "arch",
            "CPU 架构",
            format!("{}，已自动匹配安装包 {}", label, f),
            "ok",
        ),
        None => item(
            "arch",
            "CPU 架构",
            format!("{} 不受支持（仅支持 x64 / ARM64）", label),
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

/// 路径所在盘的展示名（如 `D: 盘`）；非盘符路径（网络共享等）显示路径本身。
fn drive_label(path: &std::path::Path) -> String {
    if let Some(d) = drive_letter(path) {
        return format!("{d}: 盘");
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

fn evaluate_disk_space(
    dl_label: &str,
    dl_free: Option<u64>,
    sys_label: Option<&str>,
    sys_free: Option<u64>,
) -> (&'static str, String) {
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    // 同盘（默认都在 C 盘）
    let Some(sys_label) = sys_label else {
        let need_gb = REQUIRED_DISK_BYTES as f64 / GIB;
        return match dl_free {
            Some(free) => {
                let gb = free as f64 / GIB;
                let ok = free >= REQUIRED_DISK_BYTES;
                (
                    if ok { "ok" } else { "fail" },
                    format!("{dl_label} 可用 {gb:.1} GB（需要 ≥ {need_gb:.0} GB）"),
                )
            }
            None => (
                "warn",
                format!("无法读取磁盘空间，请确保至少有 {need_gb:.0} GB 可用"),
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
            match (d_ok, s_ok) {
                (true, true) => (
                    "ok",
                    format!(
                        "下载位置 {dl_label} 可用 {d_gb:.1} GB（需 ≥ {dl_need:.1} GB），系统 {sys_label} 可用 {s_gb:.1} GB（需 ≥ {sys_need:.1} GB）"
                    ),
                ),
                (true, false) => (
                    "fail",
                    format!(
                        "系统 {sys_label} 可用 {s_gb:.1} GB 不足（安装展开需 ≥ {sys_need:.1} GB；下载位置 {dl_label} 可用 {d_gb:.1} GB）"
                    ),
                ),
                (false, true) => (
                    "fail",
                    format!(
                        "下载位置 {dl_label} 可用 {d_gb:.1} GB 不足（缓存安装包需 ≥ {dl_need:.1} GB；系统 {sys_label} 可用 {s_gb:.1} GB）"
                    ),
                ),
                (false, false) => (
                    "fail",
                    format!(
                        "下载位置 {dl_label} 可用 {d_gb:.1} GB（需 ≥ {dl_need:.1} GB）、系统 {sys_label} 可用 {s_gb:.1} GB（需 ≥ {sys_need:.1} GB）均不足"
                    ),
                ),
            }
        }
        _ => (
            "warn",
            format!(
                "无法完整读取磁盘空间，请确保下载盘 ≥ {dl_need:.1} GB 且系统盘 ≥ {sys_need:.1} GB"
            ),
        ),
    }
}

fn check_disk(app: &AppHandle) -> EnvItem {
    // 同时检查下载目录所在盘与系统盘（用户把下载改到 D 盘时，Windows 安装 MSIX 仍需在 C 盘解压约 1.65 GB）
    let dir = match crate::cmds::pkg_dir(app) {
        Ok(d) => d,
        Err(e) => {
            return item(
                "disk",
                "磁盘空间",
                format!("无法确定下载目录：{}", e.message),
                "warn",
            )
        }
    };
    let sys_root = system_drive_root();
    let same_drive = match (drive_letter(&dir), drive_letter(&sys_root)) {
        (Some(a), Some(b)) => a == b,
        _ => true,
    };
    let dl_label = drive_label(&dir);
    let dl_free = crate::sys::free_bytes(&dir);
    let (status, detail) = if same_drive {
        evaluate_disk_space(&dl_label, dl_free, None, None)
    } else {
        let sys_label = drive_label(&sys_root);
        let sys_free = crate::sys::free_bytes(&sys_root);
        evaluate_disk_space(&dl_label, dl_free, Some(&sys_label), sys_free)
    };
    item("disk", "磁盘空间", detail, status)
}

fn check_network() -> EnvItem {
    let url = match msix_url_for_arch(native_arch()) {
        Some(u) => u,
        None => {
            return item(
                "net",
                "网络连通",
                "架构不受支持，无法确定下载地址".into(),
                "fail",
            )
        }
    };
    let client = match reqwest::blocking::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(10))
        .timeout(std::time::Duration::from_secs(15))
        .build()
    {
        Ok(c) => c,
        Err(e) => {
            return item(
                "net",
                "网络连通",
                format!("网络组件初始化失败：{}", e),
                "fail",
            )
        }
    };
    let start = std::time::Instant::now();
    match client.head(url).send() {
        Ok(resp) if resp.status().is_success() || resp.status().as_u16() == 405 => {
            // 部分 CDN 对 HEAD 返回 405，视为可达
            item(
                "net",
                "网络连通",
                format!("官方 CDN 可达，延迟约 {}ms", start.elapsed().as_millis()),
                "ok",
            )
        }
        Ok(resp) => item(
            "net",
            "网络连通",
            format!("官方 CDN 返回异常状态码 {}", resp.status()),
            "fail",
        ),
        Err(e) => item(
            "net",
            "网络连通",
            format!("无法连接官方 CDN：{}", e),
            "fail",
        ),
    }
}

fn check_admin() -> EnvItem {
    if is_admin() {
        item("admin", "管理员权限", "当前已具备管理员权限".into(), "ok")
    } else {
        item(
            "admin",
            "管理员权限",
            "当前为普通权限：通常可直接为当前用户安装，必要时会请求一次提权".into(),
            "warn",
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn extracts_drive_letters() {
        assert_eq!(drive_letter(Path::new(r"C:\Users\demo")), Some('C'));
        assert_eq!(drive_letter(Path::new(r"\\?\d:\Downloads")), Some('D'));
        assert_eq!(drive_letter(Path::new(r"\\server\share\dir")), None);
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
    }
}
