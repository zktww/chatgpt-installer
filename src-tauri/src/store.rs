//! Microsoft Store 官方分发源（DisplayCatalog + SFS）与 OpenAI CDN 双源比对选版。
//!
//! 获取流程：
//! 1. 查询 DisplayCatalog（`9PLM9XGG6VKS`），按 `PackageFullName` 去重并严格筛选正式版
//!    `OpenAI.Codex`、发布者 ID `2p2nqsd0c76g0`、空 `ResourceId`、目标 CPU 架构与桌面平台的主 `.msix`
//!    （排除资源包、框架依赖包及 Beta `9N8CJ4W95TBZ` / `OpenAI.CodexBeta`）；
//! 2. 下载时通过 `WuCategoryId` 请求微软 SFS（`select` -> `GenerateDownloadInfo`），按 `FileMoniker`
//!    精确匹配 `PackageFullName` 并核对 `Hashes.Sha256` 与目录 `Hash` 一致（若双端发布进度不同步则重试一次）；
//! 3. 将交付主机 `http(s)://<label>.f.tlu.dl.delivery.mp.microsoft.com` 严格映射至
//!    `https://<label>.sf.tlu.dl.delivery.mp.microsoft.com`（同规则支持 `.b.tlu.` -> `.sb.tlu.`），
//!    全程强制 HTTPS、校验重定向目标主机白名单，且绝不把带时效签名的查询串写入日志或持久缓存。

use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};

use crate::constants::{msix_url_for_arch, PACKAGE_FAMILY};
use crate::download::{cmp_versions, CdnInfo};
use crate::errors::AppError;
use crate::i18n::{current_lang, pick, tr, Lang};

/// Microsoft Store 正式版 ChatGPT ProductId（严禁使用 Beta `9N8CJ4W95TBZ`）。
pub const STORE_PRODUCT_ID: &str = "9PLM9XGG6VKS";
const STORE_PUBLISHER_ID: &str = "2p2nqsd0c76g0";
const STORE_IDENTITY: &str = "OpenAI.Codex";

const DISPLAY_CATALOG_BASE: &str = "https://displaycatalog.mp.microsoft.com/v7.0/products";
const SFS_CONTENTS_BASE: &str =
    "https://storeapps.api.cdp.microsoft.com/api/v2/contents/storeapps/namespaces/default/names";
const CACHE_TTL: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PackageSource {
    OpenAi,
    Store,
}

impl PackageSource {
    pub fn id(self) -> &'static str {
        match self {
            Self::OpenAi => "openai",
            Self::Store => "store",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::OpenAi => "OpenAI CDN",
            Self::Store => "Microsoft Store",
        }
    }

    pub fn host_hint(self) -> &'static str {
        match self {
            Self::OpenAi => "OpenAI CDN · persistent.oaistatic.com",
            Self::Store => "Microsoft Store · dl.delivery.mp.microsoft.com",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreCatalogEntry {
    pub package_full_name: String,
    pub version: String,
    pub arch: &'static str,
    pub wu_category_id: String,
    pub sha256_hex: String,
    pub max_download_bytes: u64,
}

impl StoreCatalogEntry {
    /// 用于 `.segments.json` 与 `.part.etag` 的包身份校验键（不含会过期的临时 URL 签名参数）。
    pub fn checkpoint_prefix(&self) -> String {
        format!(
            "store:{}:{}",
            self.package_full_name.to_ascii_lowercase(),
            self.sha256_hex
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreDownloadPlan {
    pub catalog: StoreCatalogEntry,
    pub size: u64,
    pub url: String,
    pub display_url: String,
}

impl StoreDownloadPlan {
    /// 用于 `.segments.json` 与 `.part.etag` 的包身份校验键（不含会过期的临时 URL 签名参数）。
    pub fn checkpoint_prefix(&self) -> String {
        self.catalog.checkpoint_prefix()
    }
}

#[derive(Debug, Clone)]
pub struct OpenAiSourceInfo {
    pub version: Option<String>,
    pub etag: Option<String>,
    pub latency_ms: u128,
}

#[derive(Debug, Clone)]
pub struct DualSourceReport {
    pub openai: Result<OpenAiSourceInfo, String>,
    pub store: Result<StoreCatalogEntry, String>,
    pub store_latency_ms: u128,
}

#[derive(Debug, Clone)]
pub enum SelectedRemote {
    Versioned {
        source: PackageSource,
        version: String,
        degraded: Option<(PackageSource, String)>,
        store_entry: Option<StoreCatalogEntry>,
        openai_info: Option<OpenAiSourceInfo>,
    },
    /// OpenAI CDN 可达但未返回 `x-ms-meta-package_version` 头，且 Store 不可用时的旧版 ETag 兼容分支。
    EtagOnly {
        etag: Option<String>,
        degraded: Option<(PackageSource, String)>,
    },
    Unavailable {
        openai_err: String,
        store_err: String,
    },
}

pub fn normalize_arch(arch: &str) -> Option<&'static str> {
    match arch.trim().to_ascii_lowercase().as_str() {
        "x64" | "x86_64" => Some("x64"),
        "arm64" | "aarch64" => Some("arm64"),
        _ => None,
    }
}

/// 严格校验 MSIX 四段无符号 16 位整数版本号（`a.b.c.d`，每段 `0..=65535`）。
pub fn parse_four_part_version(raw: &str) -> Option<[u16; 4]> {
    let mut parts = raw.trim().split('.');
    let a = parts.next()?.parse::<u16>().ok()?;
    let b = parts.next()?.parse::<u16>().ok()?;
    let c = parts.next()?.parse::<u16>().ok()?;
    let d = parts.next()?.parse::<u16>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    // 禁止前导 `+` 等非纯数字字符
    if !raw
        .trim()
        .bytes()
        .all(|ch| ch.is_ascii_digit() || ch == b'.')
    {
        return None;
    }
    Some([a, b, c, d])
}

/// 解码 Base64（标准或 URL-safe，支持可选填充）或 64 位十六进制 SHA-256 为小写 64 位 hex。
pub fn decode_sha256_hex(raw: &str) -> Option<String> {
    let s = raw.trim();
    if s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Some(s.to_ascii_lowercase());
    }
    let clean = s.trim_end_matches('=');
    if clean.len() != 43 {
        return None;
    }
    let val = |b: u8| -> Option<u8> {
        match b {
            b'A'..=b'Z' => Some(b - b'A'),
            b'a'..=b'z' => Some(b - b'a' + 26),
            b'0'..=b'9' => Some(b - b'0' + 52),
            b'+' | b'-' => Some(62),
            b'/' | b'_' => Some(63),
            _ => None,
        }
    };
    let bytes = clean.as_bytes();
    let mut out = Vec::with_capacity(32);
    let mut i = 0usize;
    while i + 4 <= bytes.len() {
        let a = val(bytes[i])?;
        let b = val(bytes[i + 1])?;
        let c = val(bytes[i + 2])?;
        let d = val(bytes[i + 3])?;
        out.push((a << 2) | (b >> 4));
        out.push((b << 4) | (c >> 2));
        out.push((c << 6) | d);
        i += 4;
    }
    // 43 个 Base64 字符固定剩余 3 个字符（解码最后 2 字节，共 10*3 + 2 = 32 字节）
    let a = val(bytes[40])?;
    let b = val(bytes[41])?;
    let c = val(bytes[42])?;
    if (c & 0b0000_0011) != 0 {
        return None;
    }
    out.push((a << 2) | (b >> 4));
    out.push((b << 4) | (c >> 2));
    if out.len() != 32 {
        return None;
    }
    let mut hex = String::with_capacity(64);
    for byte in out {
        use std::fmt::Write;
        let _ = write!(hex, "{byte:02x}");
    }
    Some(hex)
}

fn is_safe_path_token(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 80
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        && !s.contains("..")
}

/* ---------------- DisplayCatalog 解析 ---------------- */

#[derive(Deserialize)]
struct CatalogRoot {
    #[serde(rename = "Product")]
    product: Option<CatalogProduct>,
}

#[derive(Deserialize)]
struct CatalogProduct {
    #[serde(rename = "ProductId", default)]
    product_id: Option<String>,
    #[serde(rename = "DisplaySkuAvailabilities", default)]
    availabilities: Vec<SkuAvailability>,
}

#[derive(Deserialize)]
struct SkuAvailability {
    #[serde(rename = "Sku")]
    sku: Option<CatalogSku>,
}

#[derive(Deserialize)]
struct CatalogSku {
    #[serde(rename = "Properties")]
    properties: Option<SkuProperties>,
}

#[derive(Deserialize)]
struct SkuProperties {
    #[serde(rename = "Packages", default)]
    packages: Vec<CatalogPackage>,
}

#[derive(Deserialize)]
struct CatalogPackage {
    #[serde(rename = "PackageFullName", default)]
    package_full_name: String,
    #[serde(rename = "PackageFamilyName", default)]
    package_family_name: Option<String>,
    #[serde(rename = "PackageFormat", default)]
    package_format: Option<String>,
    #[serde(rename = "ResourceId", default)]
    resource_id: Option<String>,
    #[serde(rename = "IsResourcePackage", default)]
    is_resource_package: Option<bool>,
    #[serde(rename = "Architectures", default)]
    architectures: Vec<String>,
    #[serde(rename = "PlatformDependencies", default)]
    platform_dependencies: Vec<PlatformDep>,
    #[serde(rename = "HashAlgorithm", default)]
    hash_algorithm: Option<String>,
    #[serde(rename = "Hash", default)]
    hash: Option<String>,
    #[serde(rename = "MaxDownloadSizeInBytes", default)]
    max_download_size: Option<u64>,
    #[serde(rename = "FulfillmentData")]
    fulfillment_data: Option<FulfillmentData>,
}

#[derive(Deserialize)]
struct PlatformDep {
    #[serde(rename = "PlatformName", default)]
    platform_name: String,
}

#[derive(Deserialize)]
struct FulfillmentData {
    #[serde(rename = "WuCategoryId", default)]
    wu_category_id: String,
    #[serde(rename = "PackageFamilyName", default)]
    package_family_name: Option<String>,
}

pub fn parse_display_catalog_for_arch(
    raw_json: &str,
    arch: &str,
) -> Result<StoreCatalogEntry, AppError> {
    let target_arch = normalize_arch(arch).ok_or_else(|| {
        AppError::new(
            "UNSUPPORTED_ARCH",
            pick("不支持的 CPU 架构", "Unsupported CPU architecture"),
            arch,
        )
    })?;
    let parsed: CatalogRoot = serde_json::from_str(raw_json).map_err(|e| {
        AppError::new(
            "STORE_BAD_CATALOG",
            pick(
                "微软商店目录响应格式异常",
                "Invalid Microsoft Store catalog response",
            ),
            e.to_string(),
        )
    })?;
    let product = parsed.product.ok_or_else(|| {
        AppError::new(
            "STORE_BAD_CATALOG",
            pick(
                "微软商店未返回产品目录",
                "Microsoft Store returned no product",
            ),
            STORE_PRODUCT_ID,
        )
    })?;
    if let Some(pid) = product
        .product_id
        .as_deref()
        .map(str::trim)
        .filter(|p| !p.is_empty() && !p.eq_ignore_ascii_case(STORE_PRODUCT_ID))
    {
        return Err(AppError::new(
            "STORE_BAD_PRODUCT",
            pick("商店产品标识不匹配", "Store product ID mismatch"),
            pid,
        ));
    }

    let mut seen = std::collections::HashSet::new();
    let mut best: Option<([u16; 4], StoreCatalogEntry)> = None;

    for avail in product.availabilities {
        let Some(props) = avail.sku.and_then(|s| s.properties) else {
            continue;
        };
        for pkg in props.packages {
            let full_name = pkg.package_full_name.trim();
            if full_name.is_empty() || !seen.insert(full_name.to_ascii_lowercase()) {
                continue;
            }
            if pkg.is_resource_package == Some(true) {
                continue;
            }
            if pkg
                .resource_id
                .as_deref()
                .is_some_and(|r| !r.trim().is_empty())
            {
                continue;
            }
            if pkg
                .package_format
                .as_deref()
                .map(str::trim)
                .is_some_and(|fmt| !fmt.is_empty() && !fmt.eq_ignore_ascii_case("Msix"))
            {
                continue;
            }
            // PackageFullName 必须精确为 5 段：OpenAI.Codex_<4段版本>_<架构>__2p2nqsd0c76g0
            let parts: Vec<&str> = full_name.split('_').collect();
            if parts.len() != 5 {
                continue;
            }
            if !parts[0].eq_ignore_ascii_case(STORE_IDENTITY)
                || !parts[2].eq_ignore_ascii_case(target_arch)
                || !parts[3].is_empty()
                || !parts[4].eq_ignore_ascii_case(STORE_PUBLISHER_ID)
            {
                continue;
            }
            let Some(ver_tuple) = parse_four_part_version(parts[1]) else {
                continue;
            };
            if pkg
                .package_family_name
                .as_deref()
                .map(str::trim)
                .is_some_and(|pfn| !pfn.is_empty() && !pfn.eq_ignore_ascii_case(PACKAGE_FAMILY))
            {
                continue;
            }
            if !pkg.architectures.is_empty()
                && !pkg
                    .architectures
                    .iter()
                    .any(|a| normalize_arch(a) == Some(target_arch))
            {
                continue;
            }
            if !pkg.platform_dependencies.is_empty()
                && !pkg.platform_dependencies.iter().any(|d| {
                    matches!(
                        d.platform_name.trim().to_ascii_lowercase().as_str(),
                        "windows.desktop" | "windows.universal"
                    )
                })
            {
                continue;
            }
            let Some(fd) = pkg.fulfillment_data else {
                continue;
            };
            if fd
                .package_family_name
                .as_deref()
                .map(str::trim)
                .is_some_and(|pfn| !pfn.is_empty() && !pfn.eq_ignore_ascii_case(PACKAGE_FAMILY))
            {
                continue;
            }
            let wu_id = fd.wu_category_id.trim();
            if !is_safe_path_token(wu_id) {
                continue;
            }
            if !pkg
                .hash_algorithm
                .as_deref()
                .is_some_and(|alg| alg.trim().eq_ignore_ascii_case("SHA256"))
            {
                continue;
            }
            let Some(sha256_hex) = pkg.hash.as_deref().and_then(decode_sha256_hex) else {
                continue;
            };

            let entry = StoreCatalogEntry {
                package_full_name: full_name.to_string(),
                version: parts[1].trim().to_string(),
                arch: target_arch,
                wu_category_id: wu_id.to_string(),
                sha256_hex,
                max_download_bytes: pkg.max_download_size.unwrap_or(0),
            };
            if best.as_ref().is_none_or(|(cur_v, _)| ver_tuple > *cur_v) {
                best = Some((ver_tuple, entry));
            }
        }
    }

    best.map(|(_, entry)| entry).ok_or_else(|| {
        AppError::new(
            "STORE_NO_PACKAGE",
            pick(
                "微软商店目录中未找到匹配的正式版安装包",
                "No matching official MSIX found in Microsoft Store catalog",
            ),
            target_arch,
        )
    })
}

/* ---------------- SFS 解析与交付域名白名单映射 ---------------- */

#[derive(Deserialize)]
struct SfsSelectResponse {
    #[serde(rename = "ContentId")]
    content_id: Option<SfsContentId>,
}

#[derive(Deserialize)]
struct SfsContentId {
    #[serde(rename = "Version", default)]
    version: String,
}

#[derive(Deserialize)]
struct SfsFileEntry {
    #[serde(rename = "FileMoniker", default)]
    file_moniker: String,
    #[serde(rename = "SizeInBytes", default)]
    size_in_bytes: u64,
    #[serde(rename = "Url", default)]
    url: String,
    #[serde(rename = "Hashes", default)]
    hashes: Option<SfsHashes>,
}

#[derive(Deserialize)]
struct SfsHashes {
    #[serde(rename = "Sha256", default)]
    sha256: Option<String>,
}

pub fn parse_sfs_select_version(raw_json: &str) -> Result<String, AppError> {
    let parsed: SfsSelectResponse = serde_json::from_str(raw_json).map_err(|e| {
        AppError::new(
            "STORE_BAD_SFS",
            pick(
                "微软分发服务版本响应异常",
                "Invalid Microsoft SFS version response",
            ),
            e.to_string(),
        )
    })?;
    let ver = parsed
        .content_id
        .map(|c| c.version.trim().to_string())
        .unwrap_or_default();
    if !is_safe_path_token(&ver) {
        return Err(AppError::new(
            "STORE_BAD_SFS",
            pick(
                "微软分发服务未返回有效内容版本",
                "Microsoft SFS returned an invalid content version",
            ),
            ver,
        ));
    }
    Ok(ver)
}

pub fn is_allowed_store_https_host(host: &str) -> bool {
    let h = host.trim().to_ascii_lowercase();
    if !h
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
    {
        return false;
    }
    // 排除证书主机名不匹配的明文节点 `.f.tlu.` / `.b.tlu.`，仅允许受信任的微软交付 HTTPS 域名
    if h.contains(".f.tlu.") || h.contains(".b.tlu.") {
        return false;
    }
    h.ends_with(".dl.delivery.mp.microsoft.com") || h.ends_with(".delivery.mp.microsoft.com")
}

#[cfg(test)]
fn is_test_loopback(url: &reqwest::Url) -> bool {
    url.scheme() == "http"
        && matches!(url.host_str(), Some("127.0.0.1" | "localhost"))
        && url.port().is_some()
}

#[cfg(not(test))]
fn is_test_loopback(_url: &reqwest::Url) -> bool {
    false
}

/// 规范化并校验微软交付临时 URL：
/// - 将 `http(s)://<label>.f.tlu.dl.delivery.mp.microsoft.com` 精确映射至
///   `https://<label>.sf.tlu.dl.delivery.mp.microsoft.com`（及 `.b.tlu.` -> `.sb.tlu.`）；
/// - 保留原始路径与完整签名查询串；
/// - 强制校验 HTTPS 与微软交付主机白名单，返回 `(完整签名 URL, 脱敏展示 URL)`。
pub fn normalize_store_delivery_url(raw_url: &str) -> Result<(String, String), AppError> {
    let mut url = reqwest::Url::parse(raw_url.trim()).map_err(|e| {
        AppError::new(
            "STORE_BAD_URL",
            pick(
                "微软分发服务返回了无效下载地址",
                "Microsoft SFS returned an invalid download URL",
            ),
            e.to_string(),
        )
    })?;
    if !url.username().is_empty() || url.password().is_some() {
        return Err(AppError::new(
            "STORE_BAD_URL",
            pick(
                "拒绝包含凭据的下载地址",
                "Download URL with credentials rejected",
            ),
            "",
        ));
    }

    if is_test_loopback(&url) {
        let display = format!(
            "http://{}:{}{}",
            url.host_str().unwrap_or("127.0.0.1"),
            url.port().unwrap_or(80),
            url.path()
        );
        return Ok((url.to_string(), display));
    }

    let host = url
        .host_str()
        .ok_or_else(|| AppError::new("STORE_BAD_URL", "Missing download host", ""))?
        .to_ascii_lowercase();

    let valid_label =
        |p: &str| !p.is_empty() && p.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    let mapped_host = host
        .strip_suffix(".f.tlu.dl.delivery.mp.microsoft.com")
        .filter(|p| valid_label(p))
        .map(|p| format!("{p}.sf.tlu.dl.delivery.mp.microsoft.com"))
        .or_else(|| {
            host.strip_suffix(".b.tlu.dl.delivery.mp.microsoft.com")
                .filter(|p| valid_label(p))
                .map(|p| format!("{p}.sb.tlu.dl.delivery.mp.microsoft.com"))
        });

    if let Some(new_host) = mapped_host
        .as_deref()
        .filter(|_| matches!(url.scheme(), "http" | "https"))
    {
        let _ = url.set_scheme("https");
        let _ = url.set_port(None);
        url.set_host(Some(new_host))
            .map_err(|_| AppError::new("STORE_BAD_URL", "Failed to map Store HTTPS host", ""))?;
    }

    let final_host = url.host_str().unwrap_or_default().to_ascii_lowercase();
    if url.scheme() != "https"
        || !matches!(url.port(), None | Some(443))
        || !is_allowed_store_https_host(&final_host)
    {
        return Err(AppError::new(
            "STORE_UNTRUSTED_HOST",
            pick(
                "拒绝不受信任的商店下载主机或非 HTTPS 协议",
                "Rejected untrusted Microsoft Store host or non-HTTPS URL",
            ),
            final_host,
        ));
    }

    let display_url = format!("https://{final_host}{}", url.path());
    Ok((url.to_string(), display_url))
}

pub fn match_sfs_download_plan(
    raw_json: &str,
    catalog: &StoreCatalogEntry,
) -> Result<StoreDownloadPlan, AppError> {
    let entries: Vec<SfsFileEntry> = serde_json::from_str(raw_json).map_err(|e| {
        AppError::new(
            "STORE_BAD_SFS",
            pick(
                "微软分发服务文件列表格式异常",
                "Invalid Microsoft SFS file list",
            ),
            e.to_string(),
        )
    })?;

    let matched = entries
        .into_iter()
        .find(|f| {
            f.file_moniker
                .trim()
                .eq_ignore_ascii_case(&catalog.package_full_name)
        })
        .ok_or_else(|| {
            AppError::new(
                "STORE_SYNC_MISMATCH",
                pick(
                    "微软商店目录与分发服务版本暂未同步，请稍后重试",
                    "Microsoft Store catalog and delivery service are temporarily out of sync",
                ),
                &catalog.package_full_name,
            )
        })?;

    let sfs_hash = matched
        .hashes
        .and_then(|h| h.sha256)
        .and_then(|h| decode_sha256_hex(&h))
        .ok_or_else(|| {
            AppError::new(
                "STORE_SYNC_MISMATCH",
                pick(
                    "微软分发服务未提供有效的 SHA-256 校验值",
                    "Microsoft SFS did not return a valid SHA-256 digest",
                ),
                &catalog.package_full_name,
            )
        })?;

    if !sfs_hash.eq_ignore_ascii_case(&catalog.sha256_hex) {
        return Err(AppError::new(
            "STORE_SYNC_MISMATCH",
            pick(
                "微软商店目录与分发文件哈希不一致（可能正在发版同步中）",
                "Microsoft Store catalog hash does not match SFS file digest",
            ),
            &catalog.package_full_name,
        ));
    }

    #[cfg(not(test))]
    const MIN_BYTES: u64 = 10 * 1024 * 1024;
    #[cfg(test)]
    const MIN_BYTES: u64 = 16;

    if matched.size_in_bytes < MIN_BYTES {
        return Err(AppError::new(
            "STORE_BAD_SIZE",
            pick(
                "微软分发服务返回的文件大小异常",
                "Abnormal package size reported by Microsoft SFS",
            ),
            matched.size_in_bytes.to_string(),
        ));
    }

    let (url, display_url) = normalize_store_delivery_url(&matched.url)?;
    Ok(StoreDownloadPlan {
        catalog: catalog.clone(),
        size: matched.size_in_bytes,
        url,
        display_url,
    })
}

/* ---------------- 网络客户端与 30s 目录缓存 ---------------- */

static STORE_API_CLIENT: LazyLock<Result<Client, AppError>> = LazyLock::new(|| {
    Client::builder()
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(15))
        .user_agent(concat!("chatgpt-installer/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| AppError::network(e.to_string()))
});

/// 专用于商店大包下载的客户端：所有重定向均强制校验 HTTPS 与微软交付主机白名单。
static STORE_DL_CLIENT: LazyLock<Result<Client, AppError>> = LazyLock::new(|| {
    let policy = reqwest::redirect::Policy::custom(|attempt| {
        if attempt.previous().len() >= 5 {
            return attempt.error("too many redirects");
        }
        let next = attempt.url();
        if !next.username().is_empty() || next.password().is_some() {
            return attempt.error("redirect URL contains credentials");
        }
        if is_test_loopback(next) {
            return attempt.follow();
        }
        let host = next.host_str().unwrap_or_default();
        if next.scheme() != "https"
            || !matches!(next.port(), None | Some(443))
            || !is_allowed_store_https_host(host)
        {
            return attempt.error("untrusted Microsoft Store redirect target");
        }
        attempt.follow()
    });
    Client::builder()
        .redirect(policy)
        .http1_only()
        .pool_max_idle_per_host(8)
        .connect_timeout(Duration::from_secs(10))
        .read_timeout(Duration::from_secs(30))
        .build()
        .map_err(|e| AppError::network(e.to_string()))
});

pub fn store_download_client() -> Result<&'static Client, AppError> {
    STORE_DL_CLIENT.as_ref().map_err(Clone::clone)
}

type StoreCache = Mutex<Option<(Instant, u128, StoreCatalogEntry)>>;
static STORE_X64: StoreCache = Mutex::new(None);
static STORE_ARM64: StoreCache = Mutex::new(None);

fn store_cache_for(arch: &str) -> Option<&'static StoreCache> {
    match normalize_arch(arch)? {
        "x64" => Some(&STORE_X64),
        "arm64" => Some(&STORE_ARM64),
        _ => None,
    }
}

pub fn invalidate_all_sources(arch: &str) {
    if let Some(url) = msix_url_for_arch(arch) {
        crate::cdn::invalidate(url);
    }
    if let Some(cache) = store_cache_for(arch) {
        *cache.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

pub fn cached_store_entry(arch: &str) -> Option<StoreCatalogEntry> {
    let cache = store_cache_for(arch)?.try_lock().ok()?;
    let (when, _, entry) = cache.as_ref()?;
    (when.elapsed() < CACHE_TTL).then(|| entry.clone())
}

/// 不阻塞网络，根据当前内存缓存判断最优下载源（相同版本或无缓存时默认 `OpenAI CDN`）。
pub fn peek_cached_source(arch: &str) -> PackageSource {
    if cached_selected_store_entry(arch).is_some() {
        PackageSource::Store
    } else {
        PackageSource::OpenAi
    }
}

/// 若内存缓存中 Microsoft Store 可用且版本严格高于（或 OpenAI 无版本头时替代）OpenAI CDN，返回该条目。
pub fn cached_selected_store_entry(arch: &str) -> Option<StoreCatalogEntry> {
    let store = cached_store_entry(arch)?;
    let openai_meta = msix_url_for_arch(arch).and_then(crate::cdn::cached_metadata);
    match openai_meta {
        Some(meta) if meta.success() => match meta.version.as_deref() {
            Some(ov) if parse_four_part_version(ov).is_some() => matches!(
                cmp_versions(&store.version, ov),
                Some(std::cmp::Ordering::Greater)
            )
            .then_some(store),
            _ => Some(store),
        },
        _ => Some(store),
    }
}

/// 不阻塞网络，从内存缓存中取双源中已知的最高版本号（供缓存列表判断是否过期）。
pub fn cached_best_version(arch: &str) -> Option<String> {
    let openai = msix_url_for_arch(arch).and_then(crate::cdn::cached_version);
    let store = cached_store_entry(arch).map(|e| e.version);
    match (openai, store) {
        (Some(ov), Some(sv)) => {
            if matches!(cmp_versions(&sv, &ov), Some(std::cmp::Ordering::Greater)) {
                Some(sv)
            } else {
                Some(ov)
            }
        }
        (Some(ov), None) => Some(ov),
        (None, Some(sv)) => Some(sv),
        (None, None) => None,
    }
}

fn fetch_display_catalog_uncached(
    client: &Client,
    catalog_base: &str,
    arch: &str,
) -> Result<(StoreCatalogEntry, u128), AppError> {
    let start = Instant::now();
    let mut last_err = None;
    for market in ["CN", "US"] {
        let url = format!("{catalog_base}/{STORE_PRODUCT_ID}?market={market}&languages=en-US");
        match client.get(&url).send() {
            Ok(resp) if resp.status().is_success() => match resp.text() {
                Ok(body) => match parse_display_catalog_for_arch(&body, arch) {
                    Ok(entry) => return Ok((entry, start.elapsed().as_millis())),
                    Err(e) => last_err = Some(e),
                },
                Err(e) => last_err = Some(AppError::network(e.to_string())),
            },
            Ok(resp) => {
                last_err = Some(AppError::network(format!(
                    "DisplayCatalog HTTP {}",
                    resp.status().as_u16()
                )));
            }
            Err(e) => last_err = Some(AppError::network(e.to_string())),
        }
    }
    Err(last_err.unwrap_or_else(|| AppError::network("DisplayCatalog unavailable")))
}

pub fn probe_store_catalog(arch: &str) -> Result<(StoreCatalogEntry, u128), AppError> {
    let target_arch = normalize_arch(arch).ok_or_else(|| {
        AppError::new(
            "UNSUPPORTED_ARCH",
            pick("不支持的 CPU 架构", "Unsupported CPU architecture"),
            arch,
        )
    })?;
    let cache = store_cache_for(target_arch).unwrap();
    let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
    let fresh = guard
        .as_ref()
        .filter(|(when, _, _)| when.elapsed() < CACHE_TTL);
    if let Some((_, ms, entry)) = fresh {
        return Ok((entry.clone(), *ms));
    }
    let client = STORE_API_CLIENT.as_ref().map_err(Clone::clone)?;
    let (entry, ms) = fetch_display_catalog_uncached(client, DISPLAY_CATALOG_BASE, target_arch)?;
    *guard = Some((Instant::now(), ms, entry.clone()));
    Ok((entry, ms))
}

fn fetch_sfs_plan_once(
    client: &Client,
    sfs_base: &str,
    catalog: &StoreCatalogEntry,
) -> Result<StoreDownloadPlan, AppError> {
    let select_url = format!(
        "{sfs_base}/{}/versions/latest?action=select",
        catalog.wu_category_id
    );
    let sel_resp = client
        .post(&select_url)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(r#"{"TargetingAttributes":{}}"#)
        .send()
        .map_err(|e| AppError::network(e.to_string()))?;
    if !sel_resp.status().is_success() {
        return Err(AppError::network(format!(
            "SFS select HTTP {}",
            sel_resp.status().as_u16()
        )));
    }
    let sel_body = sel_resp
        .text()
        .map_err(|e| AppError::network(e.to_string()))?;
    let sfs_ver = parse_sfs_select_version(&sel_body)?;

    let files_url = format!(
        "{sfs_base}/{}/versions/{sfs_ver}/files?action=GenerateDownloadInfo",
        catalog.wu_category_id
    );
    let files_resp = client
        .post(&files_url)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body("")
        .send()
        .map_err(|e| AppError::network(e.to_string()))?;
    if !files_resp.status().is_success() {
        return Err(AppError::network(format!(
            "SFS GenerateDownloadInfo HTTP {}",
            files_resp.status().as_u16()
        )));
    }
    let files_body = files_resp
        .text()
        .map_err(|e| AppError::network(e.to_string()))?;
    match_sfs_download_plan(&files_body, catalog)
}

/// 解析完整的商店下载计划；若首次遇到目录与 SFS 发布进度不同步（`STORE_SYNC_MISMATCH`），
/// 强制失效缓存并重新查询一次目录与 SFS，仍不匹配则报错提示暂不可用。
pub fn resolve_store_download_plan_with_bases(
    client: &Client,
    catalog_base: &str,
    sfs_base: &str,
    arch: &str,
    cached_catalog: Option<StoreCatalogEntry>,
) -> Result<StoreDownloadPlan, AppError> {
    let first_catalog = match cached_catalog {
        Some(c) => c,
        None => fetch_display_catalog_uncached(client, catalog_base, arch)?.0,
    };
    match fetch_sfs_plan_once(client, sfs_base, &first_catalog) {
        Ok(plan) => Ok(plan),
        Err(err) if err.code == "STORE_SYNC_MISMATCH" => {
            let refreshed = fetch_display_catalog_uncached(client, catalog_base, arch)?.0;
            fetch_sfs_plan_once(client, sfs_base, &refreshed)
        }
        Err(err) => Err(err),
    }
}

pub fn resolve_store_download_plan(
    arch: &str,
    cached_catalog: Option<StoreCatalogEntry>,
) -> Result<StoreDownloadPlan, AppError> {
    let client = STORE_API_CLIENT.as_ref().map_err(Clone::clone)?;
    let plan = resolve_store_download_plan_with_bases(
        client,
        DISPLAY_CATALOG_BASE,
        SFS_CONTENTS_BASE,
        arch,
        cached_catalog,
    )?;
    if let Some(cache) = store_cache_for(arch) {
        *cache.lock().unwrap_or_else(|e| e.into_inner()) =
            Some((Instant::now(), 0, plan.catalog.clone()));
    }
    Ok(plan)
}

/* ---------------- 双源并发探测与版本选择 ---------------- */

fn concise_error_reason(raw: &str, lang: Lang) -> String {
    let lower = raw.to_ascii_lowercase();
    if lower.contains("timed out") || lower.contains("timeout") {
        tr(lang, "连接超时", "timed out").to_string()
    } else if let Some(pos) = raw.find("HTTP ") {
        raw[pos..]
            .split_whitespace()
            .take(2)
            .collect::<Vec<_>>()
            .join(" ")
    } else if lower.contains("out of sync")
        || raw.contains("暂未同步")
        || raw.contains("哈希不一致")
    {
        tr(lang, "目录同步中", "catalog syncing").to_string()
    } else {
        tr(lang, "暂不可达", "unreachable").to_string()
    }
}

pub fn probe_dual_sources(arch: &str) -> Result<DualSourceReport, AppError> {
    let target_arch = normalize_arch(arch).ok_or_else(|| {
        AppError::new(
            "NO_PACKAGE",
            pick("不支持的 CPU 架构", "Unsupported CPU architecture"),
            pick(
                "当前架构没有对应的官方安装包。",
                "No official package is available for this CPU architecture.",
            ),
        )
    })?;
    let openai_url = msix_url_for_arch(target_arch).unwrap();

    let (openai, store_res) = std::thread::scope(|scope| {
        let h_openai = scope.spawn(|| match crate::cdn::probe(openai_url) {
            Ok(meta) if meta.success() => Ok(OpenAiSourceInfo {
                version: meta
                    .version
                    .filter(|v| parse_four_part_version(v).is_some()),
                etag: meta.etag,
                latency_ms: meta.latency_ms,
            }),
            Ok(meta) => Err(format!("HTTP {}", meta.status)),
            Err(e) => Err(format!("{} {}", e.message, e.hint)),
        });
        let h_store = scope.spawn(|| {
            probe_store_catalog(target_arch).map_err(|e| format!("{} {}", e.message, e.hint))
        });
        (
            h_openai
                .join()
                .unwrap_or_else(|_| Err("probe panicked".into())),
            h_store
                .join()
                .unwrap_or_else(|_| Err("probe panicked".into())),
        )
    });

    let (store, store_latency_ms) = match store_res {
        Ok((entry, ms)) => (Ok(entry), ms),
        Err(e) => (Err(e), 0),
    };

    Ok(DualSourceReport {
        openai,
        store,
        store_latency_ms,
    })
}

/// 纯函数：按四段整数版本号从双源报告中选出最优来源（更高版本优先，同版本优先 OpenAI CDN）。
pub fn select_remote_source(report: &DualSourceReport, lang: Lang) -> SelectedRemote {
    let valid_openai = report.openai.as_ref().ok().cloned().map(|mut info| {
        info.version = info
            .version
            .filter(|v| parse_four_part_version(v).is_some());
        info
    });
    let valid_store = report
        .store
        .as_ref()
        .ok()
        .filter(|s| parse_four_part_version(&s.version).is_some())
        .cloned();

    match (valid_openai, valid_store) {
        (Some(oa), Some(st)) => match oa.version.clone() {
            Some(ov) => {
                if matches!(
                    cmp_versions(&st.version, &ov),
                    Some(std::cmp::Ordering::Greater)
                ) {
                    SelectedRemote::Versioned {
                        source: PackageSource::Store,
                        version: st.version.clone(),
                        degraded: None,
                        store_entry: Some(st),
                        openai_info: Some(oa),
                    }
                } else {
                    SelectedRemote::Versioned {
                        source: PackageSource::OpenAi,
                        version: ov,
                        degraded: None,
                        store_entry: Some(st),
                        openai_info: Some(oa),
                    }
                }
            }
            // OpenAI 返回 200 但缺失版本头，而 Store 有明确四段版本：优先使用可明确比对版本的 Store
            None => SelectedRemote::Versioned {
                source: PackageSource::Store,
                version: st.version.clone(),
                degraded: Some((
                    PackageSource::OpenAi,
                    tr(lang, "未返回版本号", "missing version metadata").to_string(),
                )),
                store_entry: Some(st),
                openai_info: Some(oa),
            },
        },
        (Some(oa), None) => {
            let err_reason = report
                .store
                .as_ref()
                .err()
                .map(|e| concise_error_reason(e, lang))
                .unwrap_or_else(|| tr(lang, "不可用", "unavailable").to_string());
            let degraded = Some((PackageSource::Store, err_reason));
            if let Some(ov) = oa.version.clone() {
                SelectedRemote::Versioned {
                    source: PackageSource::OpenAi,
                    version: ov,
                    degraded,
                    store_entry: None,
                    openai_info: Some(oa),
                }
            } else {
                SelectedRemote::EtagOnly {
                    etag: oa.etag,
                    degraded,
                }
            }
        }
        (None, Some(st)) => {
            let err_reason = report
                .openai
                .as_ref()
                .err()
                .map(|e| concise_error_reason(e, lang))
                .unwrap_or_else(|| tr(lang, "不可用", "unavailable").to_string());
            SelectedRemote::Versioned {
                source: PackageSource::Store,
                version: st.version.clone(),
                degraded: Some((PackageSource::OpenAi, err_reason)),
                store_entry: Some(st),
                openai_info: None,
            }
        }
        (None, None) => SelectedRemote::Unavailable {
            openai_err: report
                .openai
                .as_ref()
                .err()
                .map(|e| concise_error_reason(e, lang))
                .unwrap_or_else(|| tr(lang, "不可用", "unavailable").to_string()),
            store_err: report
                .store
                .as_ref()
                .err()
                .map(|e| concise_error_reason(e, lang))
                .unwrap_or_else(|| tr(lang, "不可用", "unavailable").to_string()),
        },
    }
}

/// 供 `is_local_stale` 等调用的统一最新云端信息（优先四段最高版本）。
pub fn best_remote_cdn_info(arch: &str) -> Option<(PackageSource, CdnInfo)> {
    let report = probe_dual_sources(arch).ok()?;
    match select_remote_source(&report, current_lang()) {
        SelectedRemote::Versioned {
            source,
            version,
            openai_info,
            store_entry,
            ..
        } => {
            let etag = match source {
                PackageSource::OpenAi => openai_info.and_then(|o| o.etag),
                PackageSource::Store => store_entry.map(|s| s.checkpoint_prefix()),
            };
            Some((
                source,
                CdnInfo {
                    version: Some(version),
                    etag,
                },
            ))
        }
        SelectedRemote::EtagOnly { etag, .. } => Some((
            PackageSource::OpenAi,
            CdnInfo {
                version: None,
                etag,
            },
        )),
        SelectedRemote::Unavailable { .. } => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    const SAMPLE_X64_HASH_B64: &str = "lOkeHw0zGGQihthHINEm33h64QjaFKCpbLa51EyCKfA=";
    const SAMPLE_X64_HASH_HEX: &str =
        "94e91e1f0d3318642286d84720d126df787ae108da14a0a96cb6b9d44c8229f0";
    const SAMPLE_ARM64_HASH_B64: &str = "UF0sXTSHLI75hzU/ZmJ56el03Ok7xElLZ5LC3YE2UdA=";
    const SAMPLE_ARM64_HASH_HEX: &str =
        "505d2c5d34872c8ef987353f666279e9e974dce93bc4494b6792c2dd813651d0";

    fn sample_catalog_json() -> String {
        serde_json::json!({
            "Product": {
                "ProductId": "9PLM9XGG6VKS",
                "DisplaySkuAvailabilities": [
                    {
                        "Sku": {
                            "Properties": {
                                "Packages": [
                                    // Beta package — must be excluded
                                    {
                                        "PackageFullName": "OpenAI.CodexBeta_99.1.1.0_x64__2p2nqsd0c76g0",
                                        "PackageFormat": "Msix",
                                        "Architectures": ["x64"],
                                        "HashAlgorithm": "SHA256",
                                        "Hash": SAMPLE_X64_HASH_B64,
                                        "FulfillmentData": { "WuCategoryId": "fdf7dba1-a7bc-4592-ad8e-04aa3b974675" }
                                    },
                                    // Resource satellite package — must be excluded
                                    {
                                        "PackageFullName": "OpenAI.Codex_99.1.1.0_neutral_scale-200_2p2nqsd0c76g0",
                                        "PackageFormat": "Msix",
                                        "ResourceId": "scale-200",
                                        "Architectures": ["x64"],
                                        "HashAlgorithm": "SHA256",
                                        "Hash": SAMPLE_X64_HASH_B64,
                                        "FulfillmentData": { "WuCategoryId": "fdf7dba1-a7bc-4592-ad8e-04aa3b974675" }
                                    },
                                    // Framework dependency — must be excluded
                                    {
                                        "PackageFullName": "Microsoft.UI.Xaml.2.8_8.2501.31001.0_x64__8wekyb3d8bbwe",
                                        "PackageFormat": "Appx",
                                        "Architectures": ["x64"],
                                        "HashAlgorithm": "SHA256",
                                        "Hash": SAMPLE_X64_HASH_B64,
                                        "FulfillmentData": { "WuCategoryId": "fdf7dba1-a7bc-4592-ad8e-04aa3b974675" }
                                    },
                                    // Older x64 SKU — must lose to newer x64 SKU below
                                    {
                                        "PackageFullName": "OpenAI.Codex_26.1215.2850.0_x64__2p2nqsd0c76g0",
                                        "PackageFormat": "Msix",
                                        "Architectures": ["x64"],
                                        "PlatformDependencies": [{ "PlatformName": "Windows.Desktop" }],
                                        "HashAlgorithm": "SHA256",
                                        "Hash": SAMPLE_X64_HASH_B64,
                                        "MaxDownloadSizeInBytes": 781693486u64,
                                        "FulfillmentData": {
                                            "WuCategoryId": "fdf7dba1-a7bc-4592-ad8e-04aa3b974675",
                                            "PackageFamilyName": "OpenAI.Codex_2p2nqsd0c76g0"
                                        }
                                    },
                                    // Official newer x64 main MSIX (duplicated across SKUs)
                                    {
                                        "PackageFullName": "OpenAI.Codex_26.1215.5372.0_x64__2p2nqsd0c76g0",
                                        "PackageFormat": "Msix",
                                        "Architectures": ["x64"],
                                        "PlatformDependencies": [{ "PlatformName": "Windows.Desktop" }],
                                        "HashAlgorithm": "SHA256",
                                        "Hash": SAMPLE_X64_HASH_B64,
                                        "MaxDownloadSizeInBytes": 855617695u64,
                                        "FulfillmentData": {
                                            "WuCategoryId": "fdf7dba1-a7bc-4592-ad8e-04aa3b974675",
                                            "PackageFamilyName": "OpenAI.Codex_2p2nqsd0c76g0"
                                        }
                                    },
                                    // Official ARM64 main MSIX
                                    {
                                        "PackageFullName": "OpenAI.Codex_26.1215.5372.0_arm64__2p2nqsd0c76g0",
                                        "PackageFormat": "Msix",
                                        "Architectures": ["arm64"],
                                        "PlatformDependencies": [{ "PlatformName": "Windows.Desktop" }],
                                        "HashAlgorithm": "SHA256",
                                        "Hash": SAMPLE_ARM64_HASH_B64,
                                        "MaxDownloadSizeInBytes": 878247612u64,
                                        "FulfillmentData": {
                                            "WuCategoryId": "fdf7dba1-a7bc-4592-ad8e-04aa3b974675",
                                            "PackageFamilyName": "OpenAI.Codex_2p2nqsd0c76g0"
                                        }
                                    }
                                ]
                            }
                        }
                    },
                    {
                        "Sku": {
                            "Properties": {
                                "Packages": [
                                    // Duplicate SKU entry
                                    {
                                        "PackageFullName": "OpenAI.Codex_26.1215.5372.0_x64__2p2nqsd0c76g0",
                                        "PackageFormat": "Msix",
                                        "Architectures": ["x64"],
                                        "HashAlgorithm": "SHA256",
                                        "Hash": SAMPLE_X64_HASH_B64,
                                        "MaxDownloadSizeInBytes": 855617695u64,
                                        "FulfillmentData": { "WuCategoryId": "fdf7dba1-a7bc-4592-ad8e-04aa3b974675" }
                                    }
                                ]
                            }
                        }
                    }
                ]
            }
        })
        .to_string()
    }

    #[test]
    fn decodes_issue_14_base64_and_hex_sha256_digests() {
        assert_eq!(
            decode_sha256_hex(SAMPLE_X64_HASH_B64).as_deref(),
            Some(SAMPLE_X64_HASH_HEX)
        );
        assert_eq!(
            decode_sha256_hex(SAMPLE_ARM64_HASH_B64).as_deref(),
            Some(SAMPLE_ARM64_HASH_HEX)
        );
        assert_eq!(
            decode_sha256_hex(&SAMPLE_X64_HASH_HEX.to_ascii_uppercase()).as_deref(),
            Some(SAMPLE_X64_HASH_HEX)
        );
        assert!(decode_sha256_hex("short").is_none());
        assert!(decode_sha256_hex("lOkeHw0zGGQihthHINEm33h64QjaFKCpbLa51EyCKfB=").is_none());
    }

    #[test]
    fn catalog_parser_selects_arch_deduplicates_skus_and_excludes_beta_or_resources() {
        let json = sample_catalog_json();
        let x64 = parse_display_catalog_for_arch(&json, "x86_64").unwrap();
        assert_eq!(
            x64.package_full_name,
            "OpenAI.Codex_26.1215.5372.0_x64__2p2nqsd0c76g0"
        );
        assert_eq!(x64.version, "26.1215.5372.0");
        assert_eq!(x64.arch, "x64");
        assert_eq!(x64.sha256_hex, SAMPLE_X64_HASH_HEX);
        assert_eq!(x64.max_download_bytes, 855_617_695);

        let arm64 = parse_display_catalog_for_arch(&json, "aarch64").unwrap();
        assert_eq!(
            arm64.package_full_name,
            "OpenAI.Codex_26.1215.5372.0_arm64__2p2nqsd0c76g0"
        );
        assert_eq!(arm64.arch, "arm64");
        assert_eq!(arm64.sha256_hex, SAMPLE_ARM64_HASH_HEX);

        // Reject Beta product ID explicitly
        let beta = json.replace("9PLM9XGG6VKS", "9N8CJ4W95TBZ");
        assert_eq!(
            parse_display_catalog_for_arch(&beta, "x64")
                .unwrap_err()
                .code,
            "STORE_BAD_PRODUCT"
        );
    }

    #[test]
    fn delivery_url_maps_f_tlu_to_https_sf_tlu_and_rejects_untrusted_or_plaintext_hosts() {
        let raw = "http://storeapps.f.tlu.dl.delivery.mp.microsoft.com/filestreamingservice/files/2091b940/pkg?P1=1797840000&P2=404&P3=2&P4=secretSig%2B1";
        let (full, display) = normalize_store_delivery_url(raw).unwrap();
        assert_eq!(
            full,
            "https://storeapps.sf.tlu.dl.delivery.mp.microsoft.com/filestreamingservice/files/2091b940/pkg?P1=1797840000&P2=404&P3=2&P4=secretSig%2B1"
        );
        assert_eq!(
            display,
            "https://storeapps.sf.tlu.dl.delivery.mp.microsoft.com/filestreamingservice/files/2091b940/pkg"
        );
        assert!(!display.contains("secretSig"));

        // Already valid HTTPS delivery host is preserved
        let (full2, _) = normalize_store_delivery_url(
            "https://tlu.dl.delivery.mp.microsoft.com/path/file.msix?P1=1&P4=sig",
        )
        .unwrap();
        assert!(full2.starts_with("https://tlu.dl.delivery.mp.microsoft.com/path/file.msix?"));

        // Plain HTTP on non-mapped host MUST be rejected (no plaintext fallback!)
        assert!(
            normalize_store_delivery_url("http://tlu.dl.delivery.mp.microsoft.com/file.msix")
                .is_err()
        );
        // Untrusted third-party host MUST be rejected
        assert!(normalize_store_delivery_url(
            "https://storeapps.f.tlu.dl.delivery.mp.microsoft.com.evil.example/file.msix"
        )
        .is_err());
        // Credentials in URL MUST be rejected
        assert!(normalize_store_delivery_url(
            "https://user:pass@storeapps.sf.tlu.dl.delivery.mp.microsoft.com/file.msix"
        )
        .is_err());
    }

    #[test]
    fn sfs_matching_ignores_array_order_and_retries_once_on_catalog_rollout_skew() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let base = format!("http://{addr}");
        let catalog_calls = Arc::new(AtomicUsize::new(0));
        let calls_clone = Arc::clone(&catalog_calls);

        let server = std::thread::spawn(move || {
            for _ in 0..6 {
                let Ok((mut stream, _)) = listener.accept() else {
                    break;
                };
                let mut reader = BufReader::new(&stream);
                let mut req_line = String::new();
                reader.read_line(&mut req_line).unwrap();
                let mut content_len = 0usize;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                        break;
                    }
                    if let Some((_, v)) = line
                        .split_once(':')
                        .filter(|(k, _)| k.eq_ignore_ascii_case("content-length"))
                    {
                        content_len = v.trim().parse().unwrap_or(0);
                    }
                }
                if content_len > 0 {
                    let mut buf = vec![0u8; content_len];
                    let _ = reader.read_exact(&mut buf);
                }

                let body = if req_line.contains("/9PLM9XGG6VKS") {
                    let n = calls_clone.fetch_add(1, Ordering::SeqCst);
                    if n == 0 {
                        // First catalog query returns stale hash before rollout completes
                        sample_catalog_json().replace(SAMPLE_X64_HASH_B64, SAMPLE_ARM64_HASH_B64)
                    } else {
                        sample_catalog_json()
                    }
                } else if req_line.contains("action=select") {
                    r#"{"ContentId":{"Namespace":"default","Name":"fdf7dba1-a7bc-4592-ad8e-04aa3b974675","Version":"0.0.5761.51424"}}"#.to_string()
                } else {
                    // SFS returns ARM64 first, x64 second (verifying order-independence!)
                    serde_json::json!([
                        {
                            "FileId": "arm64.msix",
                            "FileMoniker": "OpenAI.Codex_26.1215.5372.0_arm64__2p2nqsd0c76g0",
                            "SizeInBytes": 878247612u64,
                            "Hashes": { "Sha256": SAMPLE_ARM64_HASH_B64 },
                            "Url": format!("http://{addr}/dl/arm64?P4=sigA")
                        },
                        {
                            "FileId": "x64.msix",
                            "FileMoniker": "OpenAI.Codex_26.1215.5372.0_x64__2p2nqsd0c76g0",
                            "SizeInBytes": 855617695u64,
                            "Hashes": { "Sha256": SAMPLE_X64_HASH_B64 },
                            "Url": format!("http://{addr}/dl/x64?P4=sigX")
                        }
                    ])
                    .to_string()
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                stream.write_all(resp.as_bytes()).unwrap();
            }
        });

        let client = Client::builder().no_proxy().build().unwrap();
        let plan =
            resolve_store_download_plan_with_bases(&client, &base, &base, "x64", None).unwrap();
        assert_eq!(catalog_calls.load(Ordering::SeqCst), 2);
        assert_eq!(plan.catalog.version, "26.1215.5372.0");
        assert_eq!(plan.size, 855_617_695);
        assert!(plan.url.ends_with("/dl/x64?P4=sigX"));
        assert!(!plan.display_url.contains("sigX"));
        server.join().unwrap();
    }

    #[test]
    fn dual_source_selector_prefers_higher_version_and_openai_on_tie() {
        let mk_oa = |ver: &str| {
            Ok(OpenAiSourceInfo {
                version: Some(ver.into()),
                etag: Some("\"oa\"".into()),
                latency_ms: 40,
            })
        };
        let mk_st = |ver: &str| {
            Ok(StoreCatalogEntry {
                package_full_name: format!("OpenAI.Codex_{ver}_x64__2p2nqsd0c76g0"),
                version: ver.into(),
                arch: "x64",
                wu_category_id: "fdf7dba1-a7bc-4592-ad8e-04aa3b974675".into(),
                sha256_hex: SAMPLE_X64_HASH_HEX.into(),
                max_download_bytes: 855_617_695,
            })
        };

        // 1. Store newer -> picks Store
        let r1 = DualSourceReport {
            openai: mk_oa("26.1215.2850.0"),
            store: mk_st("26.1215.5372.0"),
            store_latency_ms: 80,
        };
        assert!(matches!(
            select_remote_source(&r1, Lang::Zh),
            SelectedRemote::Versioned {
                source: PackageSource::Store,
                ref version,
                degraded: None,
                ..
            } if version == "26.1215.5372.0"
        ));

        // 2. OpenAI newer -> picks OpenAI
        let r2 = DualSourceReport {
            openai: mk_oa("26.1220.100.0"),
            store: mk_st("26.1215.5372.0"),
            store_latency_ms: 80,
        };
        assert!(matches!(
            select_remote_source(&r2, Lang::En),
            SelectedRemote::Versioned {
                source: PackageSource::OpenAi,
                ref version,
                degraded: None,
                ..
            } if version == "26.1220.100.0"
        ));

        // 3. Same version -> prefers OpenAI CDN
        let r3 = DualSourceReport {
            openai: mk_oa("26.1215.5372.0"),
            store: mk_st("26.1215.5372.0"),
            store_latency_ms: 80,
        };
        assert!(matches!(
            select_remote_source(&r3, Lang::Zh),
            SelectedRemote::Versioned {
                source: PackageSource::OpenAi,
                ref version,
                degraded: None,
                ..
            } if version == "26.1215.5372.0"
        ));

        // 4. OpenAI timeout -> falls back to Store and records OpenAI degraded reason
        let r4 = DualSourceReport {
            openai: Err("request timed out".into()),
            store: mk_st("26.1215.5372.0"),
            store_latency_ms: 80,
        };
        assert!(matches!(
            select_remote_source(&r4, Lang::Zh),
            SelectedRemote::Versioned {
                source: PackageSource::Store,
                degraded: Some((PackageSource::OpenAi, ref reason)),
                ..
            } if reason.contains("超时")
        ));

        // 5. Both fail -> Unavailable
        let r5 = DualSourceReport {
            openai: Err("HTTP 503".into()),
            store: Err("timed out".into()),
            store_latency_ms: 0,
        };
        assert!(matches!(
            select_remote_source(&r5, Lang::En),
            SelectedRemote::Unavailable { .. }
        ));
    }
}
