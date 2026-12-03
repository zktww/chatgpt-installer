//! 固定常量：官方下载地址与包身份标识。
//!
//! 安装包全部来自 OpenAI 官方 CDN，本程序不做任何二次打包或修改，
//! 也不托管任何二进制文件。

/// x64 官方安装包（直连，内容随官方发布更新）
pub const X64_URL: &str = "https://persistent.oaistatic.com/codex-app-prod/ChatGPT-x64.msix";
/// ARM64 官方安装包
pub const ARM64_URL: &str = "https://persistent.oaistatic.com/codex-app-prod/ChatGPT-arm64.msix";
/// 企业离线授权文件（整机预置时使用）
pub const LICENSE_URL: &str = "https://persistent.oaistatic.com/codex-app-prod/ChatGPT-License.xml";

/// MSIX 包身份（必须与 AppxManifest.xml 内一致）
pub const EXPECTED_IDENTITY: &str = "OpenAI.Codex";
/// 商店签名发布者 CN（Microsoft Marketplace 证书链）
pub const EXPECTED_PUBLISHER_CN: &str = "50BDFD77-8903-4850-9FFE-6E8522F64D5B";
/// 签名证书颁发者必须属于微软（Microsoft Marketplace CA G xxx, O=Microsoft Corporation）
pub const EXPECTED_ISSUER_O: &str = "O=Microsoft Corporation";
/// 包系列名
#[allow(dead_code)]
pub const PACKAGE_FAMILY: &str = "OpenAI.Codex_2p2nqsd0c76g0";
/// 应用用户模型 ID，用于启动已安装的应用
pub const APP_AUMID: &str = "OpenAI.Codex_2p2nqsd0c76g0!App";

/// 本项目 GitHub 开源仓库与固定页面地址（仅允许打开此白名单内的链接）
pub const REPO_URL: &str = "https://github.com/zktww/chatgpt-installer";
pub const REPO_RELEASES_LATEST_URL: &str =
    "https://github.com/zktww/chatgpt-installer/releases/latest";
pub const REPO_ISSUES_URL: &str = "https://github.com/zktww/chatgpt-installer/issues";

/// 最低系统版本（Windows 10 2004）
pub const MIN_BUILD_NUMBER: u32 = 19041;
/// 下载目录所在盘的空间要求。2026-11 实测安装包 x64 约 1.06GB、ARM64 约 1.17GB，
/// 安装时还要在系统盘展开；按包体积约 3.5 倍保守预留 4GB（包再变大时需同步调整）。
pub const REQUIRED_DISK_BYTES: u64 = 4 * 1024 * 1024 * 1024;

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
