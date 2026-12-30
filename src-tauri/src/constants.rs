//! 固定常量：官方下载地址与包身份标识。
//!
//! 安装包全部来自 OpenAI 官方 CDN，本程序不做任何二次打包或修改，
//! 也不托管任何第三方修改包。

/// x64 官方安装包（直连，内容随官方发布更新）
pub const X64_URL: &str = "https://persistent.oaistatic.com/codex-app-prod/ChatGPT-x64.msix";
/// ARM64 官方安装包
pub const ARM64_URL: &str = "https://persistent.oaistatic.com/codex-app-prod/ChatGPT-arm64.msix";
/// 企业离线授权文件（整机预置时使用）
pub const LICENSE_URL: &str = "https://persistent.oaistatic.com/codex-app-prod/ChatGPT-License.xml";

/// MSIX 包身份（必须与 AppxManifest.xml 内一致）
pub const EXPECTED_IDENTITY: &str = "OpenAI.Codex";
/// 商店签名发布者 CN（Microsoft Marketplace 证书链）
#[cfg(any(windows, test))]
pub const EXPECTED_PUBLISHER_CN: &str = "50BDFD77-8903-4850-9FFE-6E8522F64D5B";
/// 签名证书颁发者必须属于微软（Microsoft Marketplace CA G xxx, O=Microsoft Corporation）
#[cfg(any(windows, test))]
pub const EXPECTED_ISSUER_O: &str = "O=Microsoft Corporation";
/// 包系列名
#[allow(dead_code)]
pub const PACKAGE_FAMILY: &str = "OpenAI.Codex_2p2nqsd0c76g0";
/// 应用用户模型 ID，用于启动已安装的应用
#[cfg(windows)]
pub const APP_AUMID: &str = "OpenAI.Codex_2p2nqsd0c76g0!App";

/// 本项目官方网站（国内与全球边缘加速）及版本查询接口
pub const SITE_URL_ZH: &str = "https://installer.zktww.cn";
pub const SITE_URL_EN: &str = "https://installer.zktww.cn/en/";
pub const SITE_LATEST_API_URL: &str = "https://installer.zktww.cn/api/latest?installer=1";

/// 本项目 GitHub 开源仓库与固定页面地址（仅允许打开此白名单内的链接）
pub const REPO_URL: &str = "https://github.com/zktww/chatgpt-installer";
pub const REPO_RELEASES_LATEST_URL: &str =
    "https://github.com/zktww/chatgpt-installer/releases/latest";
pub const REPO_ISSUES_URL: &str = "https://github.com/zktww/chatgpt-installer/issues";

/// 最低系统版本（Windows 10 2004）
#[cfg(windows)]
pub const MIN_BUILD_NUMBER: u32 = 19041;
/// 下载目录与系统盘在同一分区时的总空间要求（安装包约 0.7~1.1GB + 系统盘展开约 1.65GB + 安全余量）。
pub const REQUIRED_DISK_BYTES: u64 = 4 * 1024 * 1024 * 1024;
/// 下载目录改到非系统盘（如 D 盘）时，下载盘所需的最小空间（1.5 GB）。
pub const DOWNLOAD_DRIVE_BYTES: u64 = 3 * 1024 * 1024 * 1024 / 2;
/// 下载目录在非系统盘时，系统盘（C 盘 `WindowsApps` 解压安装）仍需保留的最小空间（2.5 GB）。
pub const SYSTEM_DRIVE_BYTES: u64 = 5 * 1024 * 1024 * 1024 / 2;

pub fn msix_url_for_arch(arch: &str) -> Option<&'static str> {
    match arch {
        "x86_64" | "x64" => Some(X64_URL),
        "aarch64" | "arm64" => Some(ARM64_URL),
        _ => None,
    }
}

pub fn msix_filename_for_arch(arch: &str) -> Option<&'static str> {
    match arch {
        "x86_64" | "x64" => Some("ChatGPT-x64.msix"),
        "aarch64" | "arm64" => Some("ChatGPT-arm64.msix"),
        _ => None,
    }
}

/// 从 OpenAI 滚动直链推导对应四段版本的不可变版本化直链：
/// `.../codex-app-prod/ChatGPT-{x64|arm64}.msix`
/// -> `.../codex-app-prod/releases/<version>/ChatGPT-{x64|arm64}.msix`
pub fn versioned_openai_url(base_url: &str, version: &str) -> Option<String> {
    if !crate::verify::valid_package_version(version) {
        return None;
    }
    for name in ["ChatGPT-x64.msix", "ChatGPT-arm64.msix"] {
        let suffix = format!("/codex-app-prod/{name}");
        if let Some(prefix) = base_url.strip_suffix(&suffix).filter(|p| !p.is_empty()) {
            return Some(format!("{prefix}/codex-app-prod/releases/{version}/{name}"));
        }
    }
    None
}
