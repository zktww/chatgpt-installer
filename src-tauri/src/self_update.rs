//! User-initiated updates of the installer helper.
//! In-place execution requires a matching valid signature; unsigned builds download and
//! verify SHA-256 only, never executing an unsigned replacement automatically.
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{AppHandle, Emitter};

#[cfg(windows)]
use crate::ps;
use crate::{cmds, errors::AppError, i18n::pick, maintenance};

const MAX_ASSET_BYTES: u64 = 64 * 1024 * 1024;
const RANGE_SEGMENT_BYTES: u64 = 1024 * 1024;
const PARALLEL_WORKERS: usize = 6;
const HEADER_TIMEOUT: Duration = Duration::from_secs(15);
const CHUNK_TIMEOUT: Duration = Duration::from_secs(20);

/// Compiled-in Ed25519 release-signing public keys (32 bytes each, hex).
/// Listed as an array so future key rotations can retain a retiring key during transition.
/// Active signing private key lives exclusively in the `release` GitHub Environment (`v*` tags).
const RELEASE_SIGNING_PUBLIC_KEYS_HEX: &[&str] =
    &["39e0af8878ffd3b63757b70ed601b475d6aa957ea80a499d0fac014c585c9923"];

static SELF_DOWNLOADING: AtomicBool = AtomicBool::new(false);
static LAST_VERIFIED_FILE: Mutex<Option<PathBuf>> = Mutex::new(None);

struct SelfDownloadGuard;

impl Drop for SelfDownloadGuard {
    fn drop(&mut self) {
        SELF_DOWNLOADING.store(false, Ordering::SeqCst);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AssetArch {
    X64,
    Arm64,
}

impl AssetArch {
    pub(crate) fn for_host() -> Self {
        if crate::sys::native_arch() == "aarch64" {
            Self::Arm64
        } else {
            Self::X64
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AssetKind {
    Portable,
    Setup,
}

impl AssetKind {
    pub(crate) fn parse(raw: &str) -> Option<Self> {
        match raw {
            "portable" => Some(Self::Portable),
            "setup" => Some(Self::Setup),
            _ => None,
        }
    }

    pub(crate) fn parse_with_arch(raw: &str, host: AssetArch) -> Option<(Self, AssetArch)> {
        match raw {
            "portable" => Some((Self::Portable, host)),
            "portable-x64" => Some((Self::Portable, AssetArch::X64)),
            "portable-arm64" => Some((Self::Portable, AssetArch::Arm64)),
            "setup" => Some((Self::Setup, host)),
            "setup-x64" => Some((Self::Setup, AssetArch::X64)),
            "setup-arm64" => Some((Self::Setup, AssetArch::Arm64)),
            _ => None,
        }
    }

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Portable => "portable",
            Self::Setup => "setup",
        }
    }

    pub(crate) fn upstream_filename_for(self, version: &str, arch: AssetArch) -> String {
        use AssetArch::{Arm64, X64};
        match (self, arch) {
            (Self::Portable, X64) => String::from("chatgpt-installer.exe"),
            (Self::Portable, Arm64) => String::from("chatgpt-installer-arm64.exe"),
            (Self::Setup, X64) => format!("chatgpt-installer_{version}_x64-setup.exe"),
            (Self::Setup, Arm64) => format!("chatgpt-installer_{version}_arm64-setup.exe"),
        }
    }

    #[cfg(test)]
    pub(crate) fn saved_filename(self, version: &str) -> String {
        self.saved_filename_for(version, AssetArch::X64)
    }

    pub(crate) fn saved_filename_for(self, version: &str, arch: AssetArch) -> String {
        use AssetArch::{Arm64, X64};
        match (self, arch) {
            (Self::Portable, X64) => format!("chatgpt-installer_v{version}.exe"),
            (Self::Portable, Arm64) => format!("chatgpt-installer_v{version}_arm64.exe"),
            (Self::Setup, X64) => format!("chatgpt-installer_{version}_x64-setup.exe"),
            (Self::Setup, Arm64) => format!("chatgpt-installer_{version}_arm64-setup.exe"),
        }
    }

    #[cfg(test)]
    pub(crate) fn mirror_urls(self, version: &str) -> [String; 2] {
        self.mirror_urls_for(version, AssetArch::X64)
    }

    pub(crate) fn mirror_urls_for(self, version: &str, arch: AssetArch) -> [String; 2] {
        use AssetArch::{Arm64, X64};
        let site_file = match (self, arch) {
            (Self::Portable, X64) => "chatgpt-installer.exe",
            (Self::Portable, Arm64) => "chatgpt-installer-arm64.exe",
            (Self::Setup, X64) => "chatgpt-installer-setup.exe",
            (Self::Setup, Arm64) => "chatgpt-installer-arm64-setup.exe",
        };
        let gh_file = self.upstream_filename_for(version, arch);
        [
            format!(
                "{}/dl/{site_file}?version={version}",
                crate::constants::SITE_URL_ZH
            ),
            format!(
                "{}/releases/download/v{version}/{gh_file}",
                crate::constants::REPO_URL
            ),
        ]
    }
}

fn checksum_mirror_urls(version: &str) -> [String; 2] {
    [
        format!(
            "{}/dl/SHA256SUMS.txt?version={version}",
            crate::constants::SITE_URL_ZH
        ),
        format!(
            "{}/releases/download/v{version}/SHA256SUMS.txt",
            crate::constants::REPO_URL
        ),
    ]
}

fn signature_mirror_urls(version: &str) -> [String; 2] {
    [
        format!(
            "{}/dl/SHA256SUMS.sig?version={version}",
            crate::constants::SITE_URL_ZH
        ),
        format!(
            "{}/releases/download/v{version}/SHA256SUMS.sig",
            crate::constants::REPO_URL
        ),
    ]
}

fn decode_hex_fixed<const N: usize>(hex: &str) -> Option<[u8; N]> {
    if hex.len() != N * 2 {
        return None;
    }
    let mut out = [0u8; N];
    let bytes = hex.as_bytes();
    for (i, slot) in out.iter_mut().enumerate() {
        let hi = (bytes[i * 2] as char).to_digit(16)? as u8;
        let lo = (bytes[i * 2 + 1] as char).to_digit(16)? as u8;
        *slot = (hi << 4) | lo;
    }
    Some(out)
}

fn parse_ed25519_sig_file(sig_text: &str) -> Option<[u8; 64]> {
    if sig_text.is_empty() || sig_text.len() > 2048 {
        return None;
    }
    let mut parsed = None;
    for raw in sig_text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with("untrusted comment:") {
            continue;
        }
        let hex = line.strip_prefix("ed25519:")?;
        if parsed.is_some() {
            return None;
        }
        parsed = Some(decode_hex_fixed::<64>(hex)?);
    }
    parsed
}

fn verify_release_manifest_signature_with_keys(
    version: &str,
    sums_text: &str,
    sig_text: &str,
    pubkey_hexes: &[&str],
) -> bool {
    if !release_version(version)
        || sums_text.is_empty()
        || sums_text.len() > 8192
        || pubkey_hexes.is_empty()
    {
        return false;
    }
    let Some(sig_bytes) = parse_ed25519_sig_file(sig_text) else {
        return false;
    };
    let normalized = sums_text.replace("\r\n", "\n");
    let message = format!("chatgpt-installer-release-v1\nv{version}\n{normalized}");
    pubkey_hexes.iter().any(|pubkey_hex| {
        let Some(pubkey_bytes) = decode_hex_fixed::<32>(pubkey_hex) else {
            return false;
        };
        let key = ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, &pubkey_bytes);
        key.verify(message.as_bytes(), &sig_bytes).is_ok()
    })
}

fn verify_release_manifest_signature(version: &str, sums_text: &str, sig_text: &str) -> bool {
    verify_release_manifest_signature_with_keys(
        version,
        sums_text,
        sig_text,
        RELEASE_SIGNING_PUBLIC_KEYS_HEX,
    )
}

fn checksum_for(list: &str, expected_name: &str) -> Option<String> {
    if list.len() > 8192 {
        return None;
    }
    let mut matched = None;
    for row in list.lines() {
        let (hash, name) = row.split_once("  ")?;
        if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        if name.trim().eq_ignore_ascii_case(expected_name) {
            if name != expected_name || matched.is_some() {
                return None;
            }
            matched = Some(hash.to_ascii_lowercase());
        }
    }
    matched
}

#[cfg(test)]
fn checksum(list: &str) -> Option<String> {
    checksum_for(list, "chatgpt-installer.exe")
}

fn release_version(version: &str) -> bool {
    version.split('.').count() == 3
        && version.split('.').all(|s| {
            (s == "0" || !s.starts_with('0'))
                && s.bytes().all(|b| b.is_ascii_digit())
                && s.parse::<u16>().is_ok()
        })
}

fn newer_release(version: &str, current: &str) -> bool {
    release_version(version)
        && crate::download::cmp_versions(version, current).is_some_and(|o| o.is_gt())
}

// Manual downloads are pinned to the checked release. Never accept a URL from the UI.
pub(crate) fn download_url(asset: &str, current: &str) -> Option<String> {
    download_url_for_arch(asset, current, AssetArch::for_host())
}

pub(crate) fn download_url_for_arch(asset: &str, current: &str, host: AssetArch) -> Option<String> {
    let (kind, version) = asset.split_once(':')?;
    if matches!(kind, "release" | "checksums") && release_version(version) {
        return Some(if kind == "release" {
            format!("{}/releases/tag/v{version}", crate::constants::REPO_URL)
        } else {
            format!(
                "{}/dl/SHA256SUMS.txt?version={version}",
                crate::constants::SITE_URL_ZH
            )
        });
    }
    if !newer_release(version, current) {
        return None;
    }
    let (parsed, arch) = AssetKind::parse_with_arch(kind, host)?;
    let [primary, _] = parsed.mirror_urls_for(version, arch);
    Some(primary)
}

#[derive(Debug, Clone, Serialize)]
pub struct Profile {
    pub build_kind: &'static str,
    pub signature_status: &'static str,
    pub task_source: Option<&'static str>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SelfUpdateDownload {
    pub version: String,
    pub kind: &'static str,
    pub filename: String,
    pub path: String,
    pub sha256: String,
    pub size: u64,
}

#[derive(Debug, Clone, Serialize)]
struct SelfUpdateProgress {
    downloaded: u64,
    total: u64,
    percent: f64,
}

#[cfg(any(windows, test))]
fn classify(scheduled: bool, setup: bool, signature: &str) -> &'static str {
    if scheduled {
        "scheduled"
    } else if setup {
        "setup"
    } else if signature == "valid" {
        "signed"
    } else {
        "portable"
    }
}

#[cfg(any(windows, test))]
fn cached_signature(
    cache: &Mutex<Option<&'static str>>,
    query: impl FnOnce() -> &'static str,
) -> &'static str {
    // Only one cold query may run, even if diagnostics and startup overlap.
    let mut cached = cache.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(status) = *cached {
        return status;
    }
    let status = query();
    if status != "unknown" {
        *cached = Some(status);
    }
    status
}

// This is a hint for the UI only. Staging independently verifies both binaries.
pub(crate) fn profile(app: &AppHandle) -> Profile {
    #[cfg(windows)]
    if let (Ok(exe), Ok(data)) = (
        std::env::current_exe(),
        crate::settings::default_data_dir(app),
    ) {
        if let Some(parent) = exe.parent() {
            static SIGNATURE: Mutex<Option<&str>> = Mutex::new(None);
            let signature_status = cached_signature(&SIGNATURE, || {
                let path = ps::quote_literal(&exe.to_string_lossy());
                let script = format!("$ErrorActionPreference='Stop'; $s=Get-AuthenticodeSignature -LiteralPath {path}; if ($s.Status -eq 'Valid' -and $s.SignerCertificate) {{ 'VALID' }} elseif ($s.Status -eq 'NotSigned') {{ 'UNSIGNED' }}");
                match ps::run(&script) {
                    Ok(o) if o.status.success() && o.stdout.trim_ascii() == b"VALID" => "valid",
                    Ok(o) if o.status.success() && o.stdout.trim_ascii() == b"UNSIGNED" => {
                        "unsigned"
                    }
                    _ => "unknown",
                }
            });
            let build_kind = classify(
                parent == data.join("bin"),
                parent.join("uninstall.exe").is_file(),
                signature_status,
            );
            let task_source = if build_kind == "scheduled" {
                let settings = crate::settings::read_settings(app);
                let origin = &settings["task_origin"];
                match (origin["version"].as_str(), origin["kind"].as_str()) {
                    (Some(env!("CARGO_PKG_VERSION")), Some("setup")) => Some("setup"),
                    (Some(env!("CARGO_PKG_VERSION")), Some("portable")) => Some("portable"),
                    _ => None,
                }
            } else {
                None
            };
            return Profile {
                build_kind,
                signature_status,
                task_source,
            };
        }
    }
    #[cfg(not(windows))]
    let _ = app;
    unknown_profile()
}

pub(crate) fn unknown_profile() -> Profile {
    Profile {
        build_kind: "unknown",
        signature_status: "unknown",
        task_source: None,
    }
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

#[cfg(any(windows, test))]
const STALE_UPDATE_DIR_MAX_AGE: Duration = Duration::from_secs(3600);

#[cfg(any(windows, test))]
fn sweep_stale_dirs_in(dir: &Path, prefix: &str, now: std::time::SystemTime, max_age: Duration) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if !name_str.starts_with(prefix) {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_dir() {
            continue;
        }
        let is_stale = meta
            .modified()
            .ok()
            .and_then(|m| now.duration_since(m).ok())
            .is_some_and(|age| age >= max_age);
        if is_stale {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

#[cfg(windows)]
pub(crate) fn cleanup_stale_update_dirs(app: &AppHandle) {
    let now = std::time::SystemTime::now();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            sweep_stale_dirs_in(
                parent,
                "ChatGPT-Installer-backup-",
                now,
                STALE_UPDATE_DIR_MAX_AGE,
            );
        }
    }
    if let Ok(data_dir) = crate::settings::default_data_dir(app) {
        sweep_stale_dirs_in(
            &data_dir,
            "ChatGPT-Installer-setup-update-",
            now,
            STALE_UPDATE_DIR_MAX_AGE,
        );
    }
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
    AppError::new(
        "UPDATE_UNVERIFIED",
        pick("无法安全更新安装助手", "Cannot safely update the installer"),
        pick(
            "仅支持普通权限下的正式便携版或向导安装版原位升级。提权会话、计划任务副本或目录不可写时请从发布页手动更新。",
            "Requires a standard-privilege portable or setup installation in a writable folder. For elevated sessions or scheduled copies, use Releases.",
        ),
    )
}

fn signature_invalid() -> AppError {
    AppError::new(
        "UPDATE_SIGNATURE_INVALID",
        pick(
            "新版助手数字签名校验未通过",
            "Installer release signature check failed",
        ),
        pick(
            "未能验证官方 Ed25519 发布签名清单（SHA256SUMS.sig），已中止自动升级。请稍后重试或前往 GitHub 发布页核对。",
            "Could not verify the official Ed25519 release signature (SHA256SUMS.sig). Auto-update aborted; retry later or verify on GitHub Releases.",
        ),
    )
}

fn hash_mismatch() -> AppError {
    AppError::new(
        "HASH_MISMATCH",
        pick(
            "新版助手 SHA-256 校验未通过",
            "Installer update SHA-256 check failed",
        ),
        pick(
            "下载内容与官方校验清单不一致，已自动丢弃临时文件，请稍后重试。",
            "Downloaded file did not match official SHA256SUMS.txt and was discarded. Please retry.",
        ),
    )
}

type BodyStream = mpsc::Receiver<Result<Vec<u8>, String>>;

struct StreamHeaders {
    status: u16,
    content_length: Option<u64>,
    content_range: Option<String>,
    strong_etag: Option<String>,
}

fn open_watched_get(
    url: &str,
    range: Option<&str>,
    if_range: Option<&str>,
    header_timeout: Duration,
) -> Result<(StreamHeaders, BodyStream), AppError> {
    let client = crate::cdn::client()?.clone();
    let req_url = url.to_string();
    let range_hdr = range.map(str::to_string);
    let if_range_hdr = if_range.map(str::to_string);
    let (hdr_tx, hdr_rx) = mpsc::sync_channel(1);
    let (body_tx, body_rx) = mpsc::sync_channel(4);
    std::thread::spawn(move || {
        let mut req = client.get(&req_url);
        if let Some(r) = &range_hdr {
            req = req.header(reqwest::header::RANGE, r);
        }
        if let Some(ir) = &if_range_hdr {
            req = req.header(reqwest::header::IF_RANGE, ir);
        }
        let mut resp = match req.send() {
            Ok(r) => r,
            Err(e) => {
                let _ = hdr_tx.send(Err(AppError::network(e.to_string())));
                return;
            }
        };
        let header_str = |h: reqwest::header::HeaderName| {
            resp.headers()
                .get(h)
                .and_then(|v| v.to_str().ok())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        };
        let meta = StreamHeaders {
            status: resp.status().as_u16(),
            content_length: header_str(reqwest::header::CONTENT_LENGTH)
                .and_then(|v| v.parse::<u64>().ok()),
            content_range: header_str(reqwest::header::CONTENT_RANGE),
            strong_etag: header_str(reqwest::header::ETAG)
                .filter(|tag| tag.starts_with('"') && tag.ends_with('"') && tag.len() >= 2),
        };
        if hdr_tx.send(Ok(meta)).is_err() {
            return;
        }
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            match resp.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    if body_tx.send(Ok(buf[..n].to_vec())).is_err() {
                        break;
                    }
                }
                Err(e) => {
                    let _ = body_tx.send(Err(e.to_string()));
                    break;
                }
            }
        }
    });
    let headers = match hdr_rx.recv_timeout(header_timeout) {
        Ok(res) => res?,
        Err(_) => {
            return Err(AppError::network(
                pick(
                    "连接更新服务器响应超时",
                    "Timed out waiting for update server",
                )
                .to_string(),
            ));
        }
    };
    Ok((headers, body_rx))
}

fn recv_body_chunk(rx: &BodyStream, idle_timeout: Duration) -> Result<Option<Vec<u8>>, AppError> {
    match rx.recv_timeout(idle_timeout) {
        Ok(Ok(chunk)) => Ok(Some(chunk)),
        Ok(Err(err)) => Err(AppError::network(err)),
        Err(mpsc::RecvTimeoutError::Disconnected) => Ok(None),
        Err(mpsc::RecvTimeoutError::Timeout) => Err(AppError::network(
            pick("下载连接超时无响应", "Download connection stalled").to_string(),
        )),
    }
}

fn parse_exact_range_total(header: Option<&str>, start: u64, end: u64) -> Option<u64> {
    let prefix = format!("bytes {start}-{end}/");
    let total = header?.strip_prefix(&prefix)?.parse::<u64>().ok()?;
    (end < total && total <= MAX_ASSET_BYTES).then_some(total)
}

#[allow(clippy::too_many_arguments)]
fn download_segment(
    url: &str,
    start: u64,
    end: u64,
    total: u64,
    strong_etag: Option<&str>,
    file_lock: &Mutex<&mut File>,
    downloaded: &AtomicU64,
    abort: &AtomicBool,
    header_timeout: Duration,
    chunk_timeout: Duration,
    emit_progress: &(dyn Fn(u64, u64) + Sync),
) -> Result<(), AppError> {
    let range = format!("bytes={start}-{end}");
    let (headers, rx) = open_watched_get(url, Some(&range), strong_etag, header_timeout)?;
    if headers.status != 206
        || parse_exact_range_total(headers.content_range.as_deref(), start, end) != Some(total)
    {
        return Err(AppError::network(format!(
            "Unexpected segment response HTTP {}",
            headers.status
        )));
    }
    let expected_len = end - start + 1;
    let mut written = 0_u64;
    let result = (|| -> Result<(), AppError> {
        while let Some(chunk) = recv_body_chunk(&rx, chunk_timeout)? {
            if abort.load(Ordering::SeqCst) {
                return Err(AppError::cancelled());
            }
            let next_written = written.saturating_add(chunk.len() as u64);
            if next_written > expected_len {
                return Err(AppError::network(String::from("Segment overflow")));
            }
            {
                let mut guard = file_lock.lock().unwrap_or_else(|e| e.into_inner());
                guard
                    .seek(SeekFrom::Start(start + written))
                    .map_err(maintenance::io)?;
                guard.write_all(&chunk).map_err(maintenance::io)?;
            }
            written = next_written;
            let delta = chunk.len() as u64;
            let cur = downloaded.fetch_add(delta, Ordering::SeqCst) + delta;
            emit_progress(cur, total);
        }
        if written != expected_len {
            return Err(AppError::network(String::from("Truncated segment stream")));
        }
        Ok(())
    })();
    if result.is_err() && written > 0 {
        downloaded.fetch_sub(written, Ordering::SeqCst);
    }
    result
}

fn download_from_url(
    url: &str,
    file: &mut File,
    header_timeout: Duration,
    chunk_timeout: Duration,
    on_progress: &(dyn Fn(u64, u64) + Sync),
) -> Result<u64, AppError> {
    let (headers, rx) = open_watched_get(url, Some("bytes=0-0"), None, header_timeout)?;
    if headers.status == 206 {
        let Some(total) = parse_exact_range_total(headers.content_range.as_deref(), 0, 0) else {
            return Err(AppError::network(String::from(
                "Invalid Content-Range on probe",
            )));
        };
        let mut first = Vec::with_capacity(1);
        while let Some(chunk) = recv_body_chunk(&rx, chunk_timeout)? {
            if first.len().saturating_add(chunk.len()) > 1 {
                return Err(AppError::network(String::from("Oversized probe body")));
            }
            first.extend_from_slice(&chunk);
        }
        if first.len() != 1 {
            return Err(AppError::network(String::from("Empty probe body")));
        }
        file.set_len(0).map_err(maintenance::io)?;
        file.set_len(total).map_err(maintenance::io)?;
        file.seek(SeekFrom::Start(0)).map_err(maintenance::io)?;
        file.write_all(&first).map_err(maintenance::io)?;
        on_progress(1, total);
        if total == 1 {
            file.sync_all().map_err(maintenance::io)?;
            return Ok(1);
        }

        let mut segments = Vec::new();
        let mut pos = 1_u64;
        while pos < total {
            let span = if pos == 1 {
                RANGE_SEGMENT_BYTES - 1
            } else {
                RANGE_SEGMENT_BYTES
            };
            let end = pos.saturating_add(span - 1).min(total - 1);
            segments.push((pos, end));
            pos = end + 1;
        }

        let workers = segments.len().min(PARALLEL_WORKERS);
        let next_idx = AtomicUsize::new(0);
        let downloaded = AtomicU64::new(1);
        let abort = AtomicBool::new(false);
        let first_err: Mutex<Option<AppError>> = Mutex::new(None);
        let file_lock = Mutex::new(file);
        let etag_ref = headers.strong_etag.as_deref();

        std::thread::scope(|scope| {
            for _ in 0..workers {
                scope.spawn(|| loop {
                    if abort.load(Ordering::SeqCst) {
                        break;
                    }
                    let idx = next_idx.fetch_add(1, Ordering::SeqCst);
                    if idx >= segments.len() {
                        break;
                    }
                    let (start, end) = segments[idx];
                    let mut last_err = None;
                    for attempt in 0..3 {
                        if abort.load(Ordering::SeqCst) {
                            break;
                        }
                        match download_segment(
                            url,
                            start,
                            end,
                            total,
                            etag_ref,
                            &file_lock,
                            &downloaded,
                            &abort,
                            header_timeout,
                            chunk_timeout,
                            on_progress,
                        ) {
                            Ok(()) => {
                                last_err = None;
                                break;
                            }
                            Err(err) => {
                                last_err = Some(err);
                                if attempt < 2 && !abort.load(Ordering::SeqCst) {
                                    std::thread::sleep(Duration::from_millis(
                                        250 * (attempt as u64 + 1),
                                    ));
                                }
                            }
                        }
                    }
                    if let Some(err) = last_err {
                        abort.store(true, Ordering::SeqCst);
                        let mut slot = first_err.lock().unwrap_or_else(|e| e.into_inner());
                        if slot.is_none() {
                            *slot = Some(err);
                        }
                        break;
                    }
                });
            }
        });

        if let Some(err) = first_err.into_inner().unwrap_or_else(|e| e.into_inner()) {
            return Err(err);
        }
        if downloaded.load(Ordering::SeqCst) != total {
            return Err(AppError::network(String::from(
                "Incomplete parallel stream",
            )));
        }
        let file_ref = file_lock.into_inner().unwrap_or_else(|e| e.into_inner());
        file_ref.sync_all().map_err(maintenance::io)?;
        on_progress(total, total);
        return Ok(total);
    }

    if headers.status == 200 {
        if let Some(cl) = headers.content_length {
            if cl == 0 || cl > MAX_ASSET_BYTES {
                return Err(blocked());
            }
        }
        file.set_len(0).map_err(maintenance::io)?;
        file.seek(SeekFrom::Start(0)).map_err(maintenance::io)?;
        let known_total = headers.content_length.unwrap_or(0);
        let mut written = 0_u64;
        while let Some(chunk) = recv_body_chunk(&rx, chunk_timeout)? {
            written = written.saturating_add(chunk.len() as u64);
            if written > MAX_ASSET_BYTES {
                return Err(blocked());
            }
            file.write_all(&chunk).map_err(maintenance::io)?;
            on_progress(written, known_total);
        }
        if written == 0 || headers.content_length.is_some_and(|cl| cl != written) {
            return Err(AppError::network(String::from("Truncated download body")));
        }
        file.sync_all().map_err(maintenance::io)?;
        on_progress(written, written);
        return Ok(written);
    }

    Err(AppError::network(format!("HTTP {}", headers.status)))
}

fn fetch_text_from_mirrors(urls: &[String], max_bytes: u64) -> Result<String, AppError> {
    let mut last_err = None;
    for url in urls {
        let resp = crate::cdn::client()?
            .get(url)
            .timeout(HEADER_TIMEOUT)
            .send()
            .and_then(|r| r.error_for_status());
        match resp {
            Ok(ok_resp) => {
                let mut text = String::new();
                match ok_resp.take(max_bytes + 1).read_to_string(&mut text) {
                    Ok(_) if (text.len() as u64) <= max_bytes && !text.is_empty() => {
                        return Ok(text)
                    }
                    Ok(_) => last_err = Some(blocked()),
                    Err(err) => last_err = Some(AppError::network(err.to_string())),
                }
            }
            Err(err) => {
                last_err = Some(AppError::network(err.to_string()));
            }
        }
    }
    Err(last_err.unwrap_or_else(blocked))
}

#[cfg(test)]
fn fetch_expected_checksum(
    checksum_urls: &[String],
    expected_filename: &str,
) -> Result<String, AppError> {
    let list = fetch_text_from_mirrors(checksum_urls, 8192)?;
    checksum_for(&list, expected_filename).ok_or_else(blocked)
}

fn fetch_signed_expected_checksum(
    version: &str,
    expected_filename: &str,
) -> Result<String, AppError> {
    let sums_text = fetch_text_from_mirrors(&checksum_mirror_urls(version), 8192)?;
    let sig_text = fetch_text_from_mirrors(&signature_mirror_urls(version), 2048)
        .map_err(|_| signature_invalid())?;
    if !verify_release_manifest_signature(version, &sums_text, &sig_text) {
        return Err(signature_invalid());
    }
    checksum_for(&sums_text, expected_filename).ok_or_else(signature_invalid)
}

fn download_verified_to_path(
    urls: &[String],
    expected_sha256: &str,
    dest: &Path,
    header_timeout: Duration,
    chunk_timeout: Duration,
    on_progress: &(dyn Fn(u64, u64) + Sync),
) -> Result<u64, AppError> {
    maintenance::cache_file_size(dest)?;
    let parent = dest.parent().ok_or_else(blocked)?;
    fs::create_dir_all(parent).map_err(maintenance::io)?;

    let mut last_err = None;
    for (idx, url) in urls.iter().enumerate() {
        if idx > 0 {
            on_progress(0, 0);
        }
        let mut temp = tempfile::NamedTempFile::new_in(parent).map_err(maintenance::io)?;
        match download_from_url(
            url,
            temp.as_file_mut(),
            header_timeout,
            chunk_timeout,
            on_progress,
        ) {
            Ok(size) => {
                let actual = maintenance::sha256(temp.path())?;
                if actual != expected_sha256 {
                    last_err = Some(hash_mismatch());
                    continue;
                }
                temp.persist(dest).map_err(|e| maintenance::io(e.error))?;
                if maintenance::sha256(dest)? != expected_sha256 {
                    let _ = fs::remove_file(dest);
                    return Err(hash_mismatch());
                }
                return Ok(size);
            }
            Err(err) => {
                last_err = Some(err);
            }
        }
    }
    Err(last_err.unwrap_or_else(blocked))
}

fn resolve_self_update_dir(app: &AppHandle) -> Result<PathBuf, AppError> {
    if let Some(profile_dir) = std::env::var_os("USERPROFILE") {
        let downloads = PathBuf::from(profile_dir).join("Downloads");
        if fs::symlink_metadata(&downloads).is_ok_and(|m| m.is_dir())
            && tempfile::NamedTempFile::new_in(&downloads).is_ok()
        {
            return Ok(downloads);
        }
    }
    let fallback = cmds::pkg_dir(app)?;
    fs::create_dir_all(&fallback).map_err(maintenance::io)?;
    Ok(fallback)
}

fn make_progress_emitter(app: &AppHandle) -> impl Fn(u64, u64) + '_ {
    let last_emit = Mutex::new(Instant::now() - Duration::from_secs(1));
    move |downloaded: u64, total: u64| {
        let force = downloaded == 0 || (total > 0 && downloaded >= total);
        let should_emit = if force {
            true
        } else if let Ok(mut ts) = last_emit.try_lock() {
            if ts.elapsed() >= Duration::from_millis(80) {
                *ts = Instant::now();
                true
            } else {
                false
            }
        } else {
            false
        };
        if should_emit {
            let percent = if total > 0 {
                (downloaded as f64 / total as f64 * 100.0).min(100.0)
            } else {
                0.0
            };
            let _ = app.emit(
                "self-update-progress",
                SelfUpdateProgress {
                    downloaded,
                    total,
                    percent,
                },
            );
        }
    }
}

#[cfg(windows)]
fn stage(app: &AppHandle, version: &str) -> Result<(), AppError> {
    use std::{os::windows::process::CommandExt, process::Command};
    if SELF_DOWNLOADING.swap(true, Ordering::SeqCst) {
        return Err(AppError::busy());
    }
    let _guard = SelfDownloadGuard;

    if crate::sys::is_admin()
        || crate::autoupdate::is_running()
        || !newer_release(version, env!("CARGO_PKG_VERSION"))
        || cmds::fetch_latest_self_version().as_deref() != Some(version)
    {
        return Err(blocked());
    }
    let exe = std::env::current_exe().map_err(maintenance::io)?;
    let parent = exe.parent().ok_or_else(blocked)?;
    let data_dir = crate::settings::default_data_dir(app)?;
    if parent == data_dir.join("bin") {
        return Err(blocked());
    }
    let host_arch = AssetArch::for_host();
    let is_setup = parent.join("uninstall.exe").is_file();
    let emit_progress = make_progress_emitter(app);
    let current_prof = profile(app);
    let require_authenticode = if current_prof.signature_status == "valid" {
        "yes"
    } else if current_prof.signature_status == "unsigned" || is_setup {
        "no"
    } else {
        return Err(blocked());
    };
    let original = maintenance::sha256(&exe)?;

    if is_setup {
        if tempfile::NamedTempFile::new_in(parent).is_err() {
            return Err(blocked());
        }
        let upstream_name = AssetKind::Setup.upstream_filename_for(version, host_arch);
        let expected = fetch_signed_expected_checksum(version, &upstream_name)?;
        fs::create_dir_all(&data_dir).map_err(maintenance::io)?;
        let dir = tempfile::Builder::new()
            .prefix("ChatGPT-Installer-setup-update-")
            .tempdir_in(&data_dir)
            .map_err(maintenance::io)?;
        let setup_exe = dir.path().join(&upstream_name);
        let urls = AssetKind::Setup.mirror_urls_for(version, host_arch);
        download_verified_to_path(
            &urls,
            &expected,
            &setup_exe,
            HEADER_TIMEOUT,
            CHUNK_TIMEOUT,
            &emit_progress,
        )?;
        let setup_script = concat!(
            include_str!("../windows/setup-update.ps1"),
            "\nInvoke-SetupUpdate"
        );
        let stage_dir = dir.keep();
        let log_path = data_dir.join("installer.log");
        let mut cmd = Command::new(ps::powershell_exe());
        cmd.env_remove("PSModulePath")
            .env_remove("CG_INSTALLER_READY")
            .env("CG_UPDATE_PID", std::process::id().to_string())
            .env("CG_UPDATE_REQUIRE_SIGNED", require_authenticode)
            .env("CG_UPDATE_ORIGINAL_HASH", &original)
            .env("CG_UPDATE_OLD_VERSION", env!("CARGO_PKG_VERSION"))
            .env("CG_UPDATE_NEW", &setup_exe)
            .env("CG_UPDATE_HASH", &expected)
            .env("CG_UPDATE_DIR", parent)
            .env("CG_UPDATE_OLD", &exe)
            .env("CG_UPDATE_STAGE_DIR", &stage_dir)
            .env("CG_UPDATE_LOG", &log_path)
            .args(["-NoProfile", "-NonInteractive", "-Command", setup_script])
            .creation_flags(ps::NO_WINDOW)
            .spawn()
            .map_err(maintenance::io)?;
        cmds::push_log(
            app,
            "[self-update] Ed25519-verified setup upgrade staged; launching silent installer",
        );
        app.exit(0);
        return Ok(());
    }

    let script = concat!(
        include_str!("../windows/portable-update.ps1"),
        "\nInvoke-PortableUpdate"
    );
    let make_command = || {
        let mut cmd = Command::new(ps::powershell_exe());
        cmd.env_remove("PSModulePath")
            .env_remove("CG_UPDATE_APPLY")
            .env_remove("CG_UPDATE_NEW")
            .env_remove("CG_INSTALLER_READY")
            .env("CG_UPDATE_REQUIRE_SIGNED", require_authenticode)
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
    let upstream_name = AssetKind::Portable.upstream_filename_for(version, host_arch);
    let expected = fetch_signed_expected_checksum(version, &upstream_name)?;
    let dir = tempfile::Builder::new()
        .prefix("ChatGPT-Installer-backup-")
        .tempdir_in(parent)
        .map_err(maintenance::io)?;
    let new = dir.path().join("update.exe");
    let urls = AssetKind::Portable.mirror_urls_for(version, host_arch);
    download_verified_to_path(
        &urls,
        &expected,
        &new,
        HEADER_TIMEOUT,
        CHUNK_TIMEOUT,
        &emit_progress,
    )?;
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
        "[self-update] Ed25519-verified portable replacement staged; original retained for rollback",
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

/// Download and SHA-256 verify a newer installer release in-app via multi-connection
/// HTTP/1.1 Range requests (website static edge primary -> GitHub Releases fallback).
/// Never executes the downloaded binary automatically.
#[tauri::command]
pub async fn download_self_update(
    app: AppHandle,
    version: String,
    kind: String,
) -> Result<SelfUpdateDownload, AppError> {
    cmds::blocking(move || {
        cmds::ensure_not_downloading(&app)?;
        if SELF_DOWNLOADING.swap(true, Ordering::SeqCst) {
            return Err(AppError::busy());
        }
        let _guard = SelfDownloadGuard;

        if crate::sys::is_admin()
            || crate::autoupdate::is_running()
            || !newer_release(&version, env!("CARGO_PKG_VERSION"))
            || cmds::fetch_latest_self_version().as_deref() != Some(version.as_str())
        {
            return Err(blocked());
        }
        let host_arch = AssetArch::for_host();
        let asset_kind = AssetKind::parse(&kind).ok_or_else(blocked)?;
        let upstream_name = asset_kind.upstream_filename_for(&version, host_arch);
        let expected = fetch_signed_expected_checksum(&version, &upstream_name)?;
        let dir = resolve_self_update_dir(&app)?;
        let filename = asset_kind.saved_filename_for(&version, host_arch);
        let dest = dir.join(&filename);
        let emit_progress = make_progress_emitter(&app);

        let urls = asset_kind.mirror_urls_for(&version, host_arch);
        let size = download_verified_to_path(
            &urls,
            &expected,
            &dest,
            HEADER_TIMEOUT,
            CHUNK_TIMEOUT,
            &emit_progress,
        )?;
        if let Ok(mut guard) = LAST_VERIFIED_FILE.lock() {
            *guard = Some(dest.clone());
        }
        cmds::push_log(
            &app,
            &format!(
                "[self-update] verified {} v{} ({} bytes, sha256={}) -> {}",
                asset_kind.as_str(),
                version,
                size,
                expected,
                dest.display()
            ),
        );
        Ok(SelfUpdateDownload {
            version,
            kind: asset_kind.as_str(),
            filename,
            path: dest.to_string_lossy().into_owned(),
            sha256: expected,
            size,
        })
    })
    .await
}

/// Reveal the last SHA-256 verified installer download in Windows Explorer.
/// Never accepts an arbitrary path from the frontend.
#[tauri::command]
pub async fn reveal_self_update() -> Result<(), AppError> {
    cmds::blocking(move || {
        let target = LAST_VERIFIED_FILE
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .ok_or_else(|| {
                AppError::new(
                    "FILE_NOT_FOUND",
                    pick(
                        "尚未下载新版安装助手",
                        "No downloaded installer update to reveal",
                    ),
                    "",
                )
            })?;
        crate::sys::reveal_local_file(&target)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simultaneous_signature_hints_share_a_single_query() {
        let attempts = AtomicUsize::new(0);
        let cache = Mutex::new(None);
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    assert_eq!(
                        cached_signature(&cache, || {
                            attempts.fetch_add(1, Ordering::SeqCst);
                            "valid"
                        }),
                        "valid"
                    );
                });
            }
        });
        assert_eq!(attempts.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn signature_hint_retries_component_errors_and_caches_definitive_results() {
        for known in ["valid", "unsigned"] {
            let cache = Mutex::new(None);
            assert_eq!(cached_signature(&cache, || "unknown"), "unknown");
            assert_eq!(cached_signature(&cache, || known), known);
            assert_eq!(
                cached_signature(&cache, || panic!("unnecessary recheck")),
                known
            );
        }
    }
    use sha2::{Digest, Sha256};
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;
    use std::sync::Arc;

    fn sha256_hex(data: &[u8]) -> String {
        let mut hasher = Sha256::new();
        hasher.update(data);
        let mut out = String::with_capacity(64);
        for b in hasher.finalize() {
            use std::fmt::Write;
            let _ = write!(out, "{b:02x}");
        }
        out
    }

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
            let asset = format!("{kind}:1.8.2");
            let url = super::download_url_for_arch(&asset, "1.8.1", AssetArch::X64);
            let want = format!("https://installer.zktww.cn/dl/{file}?version=1.8.2");
            assert_eq!(url, Some(want));
        }
        for (kind, file) in [
            ("setup", "chatgpt-installer-arm64-setup.exe"),
            ("portable", "chatgpt-installer-arm64.exe"),
            ("setup-arm64", "chatgpt-installer-arm64-setup.exe"),
            ("portable-arm64", "chatgpt-installer-arm64.exe"),
        ] {
            let asset = format!("{kind}:1.11.0");
            let url = super::download_url_for_arch(&asset, "1.10.2", AssetArch::Arm64);
            let want = format!("https://installer.zktww.cn/dl/{file}?version=1.11.0");
            assert_eq!(url, Some(want));
        }
    }

    #[test]
    fn ed25519_release_manifest_signature_binds_version_and_checksums() {
        let pubkey = "c2296a8d42820c1cfb1e9be6b0b797f00407a09d15b010e7da554ff390404e7d";
        let sig_hex = "28dc56a14d8d6d51e96f864f29b26cc3b5f52bb9e9dbbcf1222493881ea224f8f1b45e7c0c24bee505faa24ff585403bed6992ebf0e7a0cec506f76cdd9bce01";
        let sums = format!(
            "{}  chatgpt-installer.exe\n{}  chatgpt-installer-arm64.exe\n",
            "a".repeat(64),
            "b".repeat(64)
        );
        let sig_file = format!(
            "untrusted comment: chatgpt-installer release signature v1.11.0\ned25519:{sig_hex}\n"
        );

        assert!(super::verify_release_manifest_signature_with_keys(
            "1.11.0",
            &sums,
            &sig_file,
            &[pubkey]
        ));
        // Multi-key rotation array accepts signature matching a secondary retiring key
        let other_key = "0000000000000000000000000000000000000000000000000000000000000000";
        assert!(super::verify_release_manifest_signature_with_keys(
            "1.11.0",
            &sums,
            &sig_file,
            &[other_key, pubkey]
        ));
        // CRLF line endings normalize cleanly
        assert!(super::verify_release_manifest_signature_with_keys(
            "1.11.0",
            &sums.replace('\n', "\r\n"),
            &sig_file,
            &[pubkey]
        ));
        // Version downgrade / cross-version replay must fail
        assert!(!super::verify_release_manifest_signature_with_keys(
            "1.11.1",
            &sums,
            &sig_file,
            &[pubkey]
        ));
        // Tampered checksum must fail
        assert!(!super::verify_release_manifest_signature_with_keys(
            "1.11.0",
            &sums.replace('a', "c"),
            &sig_file,
            &[pubkey]
        ));
        // All production public keys must decode to 32 valid bytes
        assert!(!super::RELEASE_SIGNING_PUBLIC_KEYS_HEX.is_empty());
        for hex in super::RELEASE_SIGNING_PUBLIC_KEYS_HEX {
            assert!(super::decode_hex_fixed::<32>(hex).is_some());
        }
    }

    #[test]
    fn stale_update_backup_and_stage_dirs_are_swept_without_touching_fresh_or_unrelated_items() {
        let root = tempfile::tempdir().unwrap();
        let stale_backup = root.path().join("ChatGPT-Installer-backup-old");
        let fresh_backup = root.path().join("ChatGPT-Installer-backup-fresh");
        let stale_setup = root.path().join("ChatGPT-Installer-setup-update-old");
        let unrelated = root.path().join("UserFolder");
        for dir in [&stale_backup, &fresh_backup, &stale_setup, &unrelated] {
            fs::create_dir_all(dir).unwrap();
            fs::write(dir.join("file.bin"), b"x").unwrap();
        }
        let now = std::time::SystemTime::now();
        // Age >= 0s sweeps matching prefix only
        super::sweep_stale_dirs_in(
            root.path(),
            "ChatGPT-Installer-setup-update-",
            now + Duration::from_secs(10),
            Duration::from_secs(5),
        );
        assert!(!stale_setup.exists());
        assert!(stale_backup.exists());
        assert!(unrelated.exists());

        // Age < threshold (1 hour in the future threshold) keeps fresh backup dir untouched
        super::sweep_stale_dirs_in(
            root.path(),
            "ChatGPT-Installer-backup-",
            now,
            super::STALE_UPDATE_DIR_MAX_AGE,
        );
        assert!(stale_backup.exists());
        assert!(fresh_backup.exists());
        assert!(unrelated.exists());
    }

    #[test]
    fn mirror_urls_prioritize_official_site_and_fallback_to_github_release() {
        let portable = AssetKind::Portable.mirror_urls("1.9.2");
        assert_eq!(
            portable[0],
            "https://installer.zktww.cn/dl/chatgpt-installer.exe?version=1.9.2"
        );
        assert_eq!(
            portable[1],
            "https://github.com/zktww/chatgpt-installer/releases/download/v1.9.2/chatgpt-installer.exe"
        );
        assert_eq!(
            AssetKind::Portable.saved_filename("1.9.2"),
            "chatgpt-installer_v1.9.2.exe"
        );

        let setup = AssetKind::Setup.mirror_urls("1.9.2");
        assert_eq!(
            setup[0],
            "https://installer.zktww.cn/dl/chatgpt-installer-setup.exe?version=1.9.2"
        );
        assert_eq!(
            setup[1],
            "https://github.com/zktww/chatgpt-installer/releases/download/v1.9.2/chatgpt-installer_1.9.2_x64-setup.exe"
        );
        assert_eq!(
            AssetKind::Setup.saved_filename("1.9.2"),
            "chatgpt-installer_1.9.2_x64-setup.exe"
        );
    }

    #[test]
    fn scheduled_copy_is_never_the_original_or_an_update_target() {
        for signature in ["valid", "unknown", "unsigned"] {
            assert_eq!(super::classify(true, false, signature), "scheduled");
            assert_eq!(super::classify(false, true, signature), "setup");
        }
        assert_eq!(super::classify(false, false, "valid"), "signed");
        assert_eq!(super::classify(false, false, "unsigned"), "portable");
    }

    #[test]
    fn manual_help_and_checksum_links_use_the_checked_tag() {
        for invalid in [
            "release:latest",
            "checksums:1.2.3?x",
            "release:1.2.3/other",
            "checksums:1.2",
        ] {
            assert!(super::download_url(invalid, "1.8.1").is_none());
        }
        assert!(super::download_url("release:1.8.2", "1.8.1")
            .unwrap()
            .ends_with("/releases/tag/v1.8.2"));
        assert!(super::download_url("checksums:1.8.2", "1.8.1")
            .unwrap()
            .ends_with("/dl/SHA256SUMS.txt?version=1.8.2"));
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
        let setup_hash = "B".repeat(64);
        let setup = format!("{setup_hash}  chatgpt-installer_1.8.0_x64-setup.exe\r\n");
        let combined = format!("{setup}{line}");
        assert_eq!(super::checksum(&combined), Some("a".repeat(64)));
        assert_eq!(
            super::checksum_for(&combined, "chatgpt-installer_1.8.0_x64-setup.exe"),
            Some("b".repeat(64))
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

    #[test]
    fn parallel_range_downloader_recovers_via_fallback_mirror_and_verifies_sha256() {
        let raw_bytes: Vec<u8> = (0..2_400_000_usize)
            .map(|i| ((i * 31 + 7) % 251) as u8)
            .collect();
        let payload = Arc::new(raw_bytes);
        let expected_hash = sha256_hex(&payload);
        let sums_body = format!(
            "{expected_hash}  chatgpt-installer.exe\n{}  chatgpt-installer_1.9.2_x64-setup.exe\n",
            "c".repeat(64)
        );

        let bad_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let bad_url = format!("http://{}/bad.exe", bad_listener.local_addr().unwrap());
        let bad_server = std::thread::spawn(move || {
            for _ in 0..2 {
                if let Ok((mut stream, _)) = bad_listener.accept() {
                    let mut reader = BufReader::new(&stream);
                    let mut line = String::new();
                    loop {
                        line.clear();
                        if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                            break;
                        }
                    }
                    let _ = write!(
                        stream,
                        "HTTP/1.1 200 OK\r\nContent-Length: 7\r\nConnection: close\r\n\r\ncorrupt"
                    );
                }
            }
        });

        let range_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let range_addr = range_listener.local_addr().unwrap();
        let good_url = format!("http://{range_addr}/good.exe");
        let sums_url = format!("http://{range_addr}/SHA256SUMS.txt");
        let range_calls = Arc::new(AtomicUsize::new(0));
        let server_calls = Arc::clone(&range_calls);
        let server_data = Arc::clone(&payload);
        let stop_server = Arc::new(AtomicBool::new(false));
        let stop_flag = Arc::clone(&stop_server);
        let good_server = std::thread::spawn(move || {
            while !stop_flag.load(Ordering::SeqCst) {
                let Ok((mut stream, _)) = range_listener.accept() else {
                    break;
                };
                if stop_flag.load(Ordering::SeqCst) {
                    break;
                }
                let data = Arc::clone(&server_data);
                let sums = sums_body.clone();
                let calls = Arc::clone(&server_calls);
                std::thread::spawn(move || {
                    let mut reader = BufReader::new(&stream);
                    let mut req_line = String::new();
                    if reader.read_line(&mut req_line).unwrap_or(0) == 0 {
                        return;
                    }
                    let mut range_hdr = None;
                    let mut line = String::new();
                    loop {
                        line.clear();
                        if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                            break;
                        }
                        if let Some((k, v)) = line.split_once(':') {
                            if k.trim().eq_ignore_ascii_case("range") {
                                range_hdr = Some(v.trim().to_string());
                            }
                        }
                    }
                    if req_line.contains("/SHA256SUMS.txt") {
                        let _ = write!(
                            stream,
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            sums.len(),
                            sums
                        );
                        return;
                    }
                    let Some(r) = range_hdr else {
                        return;
                    };
                    let Some(spec) = r.strip_prefix("bytes=") else {
                        return;
                    };
                    let Some((s, e)) = spec.split_once('-') else {
                        return;
                    };
                    let start: usize = s.parse().unwrap();
                    let end: usize = e.parse().unwrap();
                    calls.fetch_add(1, Ordering::SeqCst);
                    let slice = &data[start..=end];
                    let _ = write!(
                        stream,
                        "HTTP/1.1 206 Partial Content\r\nETag: \"v192\"\r\nContent-Range: bytes {start}-{end}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        data.len(),
                        slice.len()
                    );
                    let _ = stream.write_all(slice);
                });
            }
        });

        let fetched_hash = fetch_expected_checksum(
            &[String::from("http://127.0.0.1:1/unreachable"), sums_url],
            "chatgpt-installer.exe",
        )
        .unwrap();
        assert_eq!(fetched_hash, expected_hash);

        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("chatgpt-installer_v1.9.2.exe");
        let last_total = AtomicU64::new(0);
        let size = download_verified_to_path(
            &[bad_url.clone(), good_url],
            &fetched_hash,
            &dest,
            Duration::from_secs(5),
            Duration::from_secs(5),
            &|done, total| {
                if total > 0 && done == total {
                    last_total.store(total, Ordering::SeqCst);
                }
            },
        )
        .unwrap();

        assert_eq!(size, payload.len() as u64);
        assert_eq!(last_total.load(Ordering::SeqCst), payload.len() as u64);
        // 1 probe (0-0) + 3 parallel segments covering [1..2_400_000) = 4 Range requests
        assert_eq!(range_calls.load(Ordering::SeqCst), 4);
        assert_eq!(fs::read(&dest).unwrap(), *payload);

        // Tampered hash must reject and never create target file
        let rejected = dir.path().join("rejected.exe");
        let err = download_verified_to_path(
            &[bad_url],
            &"f".repeat(64),
            &rejected,
            Duration::from_secs(5),
            Duration::from_secs(5),
            &|_, _| {},
        )
        .unwrap_err();
        assert!(!rejected.exists());
        assert_eq!(err.code, "HASH_MISMATCH");

        stop_server.store(true, Ordering::SeqCst);
        let _ = std::net::TcpStream::connect(range_addr);
        bad_server.join().unwrap();
        good_server.join().unwrap();
    }
}
