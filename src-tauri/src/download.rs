//! 断点续传与多线程分段并发下载：Range 请求 + 本地 `.part` / `.segments.json` + 进度事件。
//!
//! - 支持 `Range` + `ETag` 且体积 ≥ 16 MiB 时启用自适应分段并发下载，按偏移无锁写入同一 `.part` 文件；
//! - 分段进度实时写入 `<dest>.segments.json`，暂停、断网或重启软件后精确从各分段游标续传；
//! - 若服务端不支持 `Range`（回 `200 OK`）或缺少 `ETag`，自动无缝回退到单连接流式续传；
//! - 全程校验 `ETag` 与 `Content-Range`：若续传期间官方发布了新版，立即丢弃旧分片重下，绝不拼接新旧版本；
//! - 每个连接均配备 25s 静默断流看门狗（响应头和正文）与指数退避自动重连，暂停响应 ≤ 200ms。
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};

use crate::constants::*;
use crate::errors::AppError;
use crate::i18n::{current_lang, pick, Lang};

/// Adaptive upper bound. Retry with fewer connections on unstable links.
const PARALLEL_CONNECTIONS: usize = 8;
/// 启用多线程分段下载的最小包体积（16 MiB）。
const MIN_PARALLEL_BYTES: u64 = 16 * 1024 * 1024;
/// 单次 socket 读取无数据超时：防止代理切节点或跨境链路静默假死导致下载永远停在 0 B/s。
const READ_STALL_TIMEOUT: Duration = Duration::from_secs(25);
/// 连续无有效进展时的最大自动重试次数（退避：1.5s → 3s → 6s）。
const MAX_CONSECUTIVE_RETRIES: u32 = 3;
/// 单个滑动进度窗口内的最大自动重连次数；每新增推进 4 MiB 净进度自动重置窗口。
const MAX_TOTAL_RETRIES: u32 = 8;
/// 极端摇摆网络下的全局自动重试硬上限，防止大文件持续微量推进时无限循环。
const MAX_LIFETIME_RETRIES: u32 = 256;
/// 单次尝试推进超过该字节数视为“有实质进展”，重置连续失败计数。
const PROGRESS_RESET_BYTES: u64 = 512 * 1024;
/// 单轮尝试稳定推进超过 4 MiB 时保持/阶梯恢复并发连接数，并推进重试预算水位线。
const KEEP_CONCURRENCY_BYTES: u64 = 4 * 1024 * 1024;
/// 多线程模式下落盘保存 `.segments.json` 检查点的最小间隔。
const CHECKPOINT_INTERVAL: Duration = Duration::from_millis(800);

#[derive(Default)]
pub struct DownloadState {
    pub cancel: AtomicBool,
    pub running: AtomicBool,
    /// 暂停标记：与 cancel 共用停掉工作线程，但事件走 download-paused 而非 download-error
    pub paused: AtomicBool,
    limit: AtomicU64,
    next_slot: Mutex<Option<Instant>>,
}

impl DownloadState {
    // Reserve bandwidth on one clock shared by all workers. No lock is held while sleeping.
    fn throttle(&self, bytes: usize) -> Result<(), AttemptFailure> {
        let rate = self.limit.load(Ordering::Relaxed);
        if rate == 0 {
            return Ok(());
        }
        let delay = {
            let mut slot = self.next_slot.lock().unwrap_or_else(|e| e.into_inner());
            let now = Instant::now();
            let until =
                slot.unwrap_or(now).max(now) + Duration::from_secs_f64(bytes as f64 / rate as f64);
            *slot = Some(until);
            until.duration_since(now)
        };
        wait_backoff_or_cancel(self, delay).map_err(AttemptFailure::Terminal)
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct DownloadProgress {
    pub downloaded: u64,
    pub total: u64,
    pub percent: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<&'static str>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DownloadInfo {
    pub url: String,
    pub dest: String,
    pub source: &'static str,
    pub source_label: &'static str,
    /// 本次启动时已存在的有效已下载字节数（续传起点）
    pub resumed_from: u64,
    pub total: u64,
    /// 安装包已完整存在（且与云端一致），无需再下载
    pub complete: bool,
}

#[derive(Debug, Clone, Copy)]
struct ParallelConfig {
    connections: usize,
    min_parallel_bytes: u64,
}

impl Default for ParallelConfig {
    fn default() -> Self {
        Self {
            connections: PARALLEL_CONNECTIONS,
            min_parallel_bytes: MIN_PARALLEL_BYTES,
        }
    }
}

struct DownloadHooks<'a> {
    state: &'a DownloadState,
    on_progress: &'a (dyn Fn(DownloadProgress) + Sync),
    on_status: &'a (dyn Fn(DownloadStatus) + Sync),
    on_log: &'a (dyn Fn(&str) + Sync),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
enum DownloadPhase {
    Retrying,
    Fallback,
    Restarting,
    Transferring,
}

#[derive(Debug, Clone, Copy, Serialize)]
struct DownloadStatus {
    phase: DownloadPhase,
    retry: u32,
    max_retries: u32,
    delay_ms: u64,
    saved: u64,
}

// One coordinator per transfer. A loaded checkpoint is not a successful reconnection:
// only the first worker that writes new data can clear the recovery notice.
struct Attempt<'a> {
    hooks: &'a DownloadHooks<'a>,
    retry: u32,
    consecutive: u32,
    before: u64,
    recovering: AtomicBool,
}

struct RetryController {
    max_connections: usize,
    consecutive_retries: u32,
    window_retries: u32,
    total_retries: u32,
    high_water: u64,
}

impl RetryController {
    fn new(max_connections: usize) -> Self {
        Self {
            max_connections: max_connections.max(1),
            consecutive_retries: 0,
            window_retries: 0,
            total_retries: 0,
            high_water: 0,
        }
    }

    fn latch_initial(&mut self, before: u64) {
        if self.total_retries == 0 && before > self.high_water {
            self.high_water = before;
        }
    }

    fn record_progress(&mut self, after: u64, gained: u64, connections: &mut usize) {
        if gained >= PROGRESS_RESET_BYTES {
            self.consecutive_retries = 0;
        }
        if after.saturating_sub(self.high_water) >= KEEP_CONCURRENCY_BYTES {
            self.high_water = after;
            self.window_retries = 0;
        }
        if gained >= KEEP_CONCURRENCY_BYTES && *connections < self.max_connections {
            *connections = (*connections * 2).min(self.max_connections);
        }
    }

    fn is_exhausted(&self) -> bool {
        self.consecutive_retries >= MAX_CONSECUTIVE_RETRIES
            || self.window_retries >= MAX_TOTAL_RETRIES
            || self.total_retries >= MAX_LIFETIME_RETRIES
    }

    fn tune_concurrency(&self, gained: u64, preserve: bool, connections: &mut usize) {
        if !preserve && gained < KEEP_CONCURRENCY_BYTES {
            *connections = (*connections / 2).max(1);
        }
    }

    fn next_delay_ms(&self, fast_refresh: bool) -> u64 {
        if cfg!(test) {
            5
        } else if fast_refresh {
            200
        } else {
            1500u64 << self.consecutive_retries.min(2)
        }
    }

    fn advance(&mut self) -> u32 {
        self.consecutive_retries += 1;
        self.window_retries += 1;
        self.total_retries += 1;
        self.window_retries
    }
}

impl Attempt<'_> {
    fn report(&self, phase: DownloadPhase, delay_ms: u64, saved: u64) {
        if self.hooks.state.cancel.load(Ordering::SeqCst) {
            return;
        }
        if phase != DownloadPhase::Transferring {
            self.recovering.store(true, Ordering::Relaxed);
        }
        (self.hooks.on_status)(DownloadStatus {
            phase,
            retry: self.retry,
            max_retries: MAX_TOTAL_RETRIES,
            delay_ms,
            saved,
        });
    }

    fn wrote_bytes(&self, downloaded: u64) {
        if self.recovering.load(Ordering::Relaxed) && self.recovering.swap(false, Ordering::Relaxed)
        {
            self.report(DownloadPhase::Transferring, 0, downloaded);
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct SegmentRecord {
    start: u64,
    cursor: u64,
    end: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SegmentsMeta {
    total: u64,
    etag: String,
    segments: Vec<SegmentRecord>,
}

impl SegmentsMeta {
    fn is_valid_for(&self, total: u64, etag: &str) -> bool {
        if self.total != total || total == 0 || etag.is_empty() || self.etag != etag {
            return false;
        }
        if self.segments.is_empty() || self.segments.len() > 129 {
            return false;
        }
        let mut expected_start = 0u64;
        for seg in &self.segments {
            if seg.start != expected_start || seg.cursor < seg.start || seg.cursor > seg.end {
                return false;
            }
            expected_start = seg.end;
        }
        expected_start == total
    }

    // A sequential stream may reuse only bytes before the first gap.
    fn contiguous_prefix(&self) -> u64 {
        self.segments
            .iter()
            .find(|s| s.cursor < s.end)
            .map_or(self.total, |s| s.cursor)
    }

    fn downloaded_bytes(&self) -> u64 {
        self.segments
            .iter()
            .map(|s| s.cursor.saturating_sub(s.start))
            .sum()
    }
}

struct AtomicSegment {
    start: u64,
    cursor: AtomicU64,
    end: u64,
}

pub fn segments_meta_path(dest: &Path) -> PathBuf {
    dest.with_extension("segments.json")
}

// A parallel checkpoint records actual writes and its own validator before
// the separate tag file. Never treat a preallocated file's length as progress.
#[derive(Default)]
struct Checkpoint {
    file_len: u64,
    bytes: u64,
    prefix: u64,
    tag: Option<String>,
    segments: Option<Vec<SegmentRecord>>,
}

pub(crate) fn parse_openai_checkpoint_tag(tag: &str) -> Option<(&str, &str)> {
    let rest = tag.strip_prefix("openai:")?;
    let (ver, wire) = rest.split_once(':')?;
    if !crate::verify::valid_package_version(ver) || wire.is_empty() || wire.starts_with("W/") {
        return None;
    }
    Some((ver, wire))
}

pub(crate) fn format_openai_checkpoint_tag(version: &str, wire_etag: &str) -> String {
    format!("openai:{version}:{wire_etag}")
}

impl Checkpoint {
    fn source(&self) -> Option<crate::store::PackageSource> {
        use crate::store::PackageSource;
        if self.bytes == 0 {
            return None;
        }
        match self.tag.as_deref()? {
            tag if tag.starts_with("store:") => Some(PackageSource::Store),
            tag if parse_openai_checkpoint_tag(tag).is_some() => Some(PackageSource::OpenAi),
            tag if tag.starts_with("openai:") || tag.starts_with("W/") => None,
            _ => Some(PackageSource::OpenAi),
        }
    }

    fn openai_version(&self) -> Option<&str> {
        self.tag
            .as_deref()
            .and_then(parse_openai_checkpoint_tag)
            .map(|(ver, _)| ver)
    }

    fn wire_etag(&self) -> Option<&str> {
        let tag = self.tag.as_deref()?;
        if let Some((_, wire)) = parse_openai_checkpoint_tag(tag) {
            return Some(wire);
        }
        (!tag.starts_with("store:") && !tag.starts_with("openai:") && !tag.starts_with("W/"))
            .then_some(tag)
    }

    fn resumable_source(
        &self,
        current_version: Option<&str>,
        current_etag: Option<&str>,
    ) -> Option<crate::store::PackageSource> {
        use crate::store::PackageSource;
        let saved = self.source()?;
        if saved == PackageSource::OpenAi {
            if let Some(ver) = self.openai_version() {
                if current_version
                    .is_some_and(|cur| !cmp_versions(ver, cur).is_some_and(|o| o.is_eq()))
                {
                    return None;
                }
                return Some(PackageSource::OpenAi);
            }
            if current_etag
                .is_some_and(|tag| !tag.starts_with("W/") && self.tag.as_deref() != Some(tag))
            {
                return None;
            }
        }
        Some(saved)
    }
}

// A sharing violation is temporary. Only a missing map allows us to interpret
// the file as a sequential prefix and use its separate validator.
fn checkpoint(dest: &Path) -> Result<Checkpoint, AppError> {
    let Some(file_len) = crate::maintenance::cache_file_size(&dest.with_extension("part"))? else {
        return Ok(Checkpoint::default());
    };
    match fs::read(segments_meta_path(dest)) {
        Ok(raw) => Ok(serde_json::from_slice::<SegmentsMeta>(&raw)
            .ok()
            .filter(|meta| meta.is_valid_for(file_len, &meta.etag))
            .map(|meta| Checkpoint {
                file_len,
                bytes: meta.downloaded_bytes(),
                prefix: meta.contiguous_prefix(),
                tag: Some(meta.etag),
                segments: Some(meta.segments),
            })
            .unwrap_or_default()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Checkpoint {
            file_len,
            bytes: file_len,
            prefix: file_len,
            tag: part_etag(dest)?,
            segments: None,
        }),
        Err(e) => Err(crate::maintenance::io(e)),
    }
}

pub fn resumed_bytes(dest: &Path) -> u64 {
    checkpoint(dest).map_or(0, |saved| saved.bytes)
}

#[cfg(windows)]
fn write_at(file: &File, mut buf: &[u8], mut offset: u64) -> std::io::Result<()> {
    use std::os::windows::fs::FileExt;
    while !buf.is_empty() {
        let n = file.seek_write(buf, offset)?;
        if n == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::WriteZero,
                "failed to write whole buffer at offset",
            ));
        }
        buf = &buf[n..];
        offset += n as u64;
    }
    Ok(())
}

#[cfg(unix)]
fn write_at(file: &File, buf: &[u8], offset: u64) -> std::io::Result<()> {
    use std::os::unix::fs::FileExt;
    file.write_all_at(buf, offset)
}

/// 简单的一次性小文件下载（离线授权 xml 等），无进度事件。
pub fn download_license(url: &str, dest: &Path) -> Result<(), AppError> {
    let client = crate::cdn::client()?;
    let response = client
        .get(url)
        .timeout(Duration::from_secs(30))
        .send()
        .map_err(|e| AppError::network(e.to_string()))?
        .error_for_status()
        .map_err(|e| AppError::network(e.to_string()))?;
    const MAX_LICENSE: usize = 1024 * 1024;
    let mut bytes = Vec::new();
    response
        .take((MAX_LICENSE + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|e| AppError::network(e.to_string()))?;
    if bytes.len() > MAX_LICENSE || !crate::maintenance::valid_license_xml(&bytes) {
        return Err(AppError::new(
            "BAD_LICENSE",
            pick("授权文件格式异常", "Invalid license document"),
            "",
        ));
    }
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|e| {
            AppError::new(
                "IO_ERROR",
                pick("无法创建目录", "Unable to create directory"),
                e.to_string(),
            )
        })?;
    }
    fs::write(dest, &bytes).map_err(|e| {
        AppError::new(
            "IO_ERROR",
            pick("文件写入失败", "Failed to write file"),
            e.to_string(),
        )
    })?;
    Ok(())
}

fn header_u64(resp: &reqwest::Response, name: &str) -> Option<u64> {
    resp.headers()
        .get(name)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse().ok())
}

/// Validate the returned range before trusting a resume offset or mutating a checkpoint.
pub(crate) fn content_range_total(resp: &reqwest::Response, offset: u64) -> Option<u64> {
    let range = resp
        .headers()
        .get(reqwest::header::CONTENT_RANGE)?
        .to_str()
        .ok()?;
    let (span, total) = range.trim().strip_prefix("bytes ")?.split_once('/')?;
    let (first, last) = span.split_once('-')?;
    let first = first.parse::<u64>().ok()?;
    let last = last.parse::<u64>().ok()?;
    let total = total.parse::<u64>().ok()?;
    if first != offset || first > last || last >= total {
        return None;
    }
    header_u64(resp, reqwest::header::CONTENT_LENGTH.as_str())
        .is_none_or(|len| len == last - first + 1)
        .then_some(total)
}

/// 云端 MSIX 的元信息：官方四段版本号 + 校验标识（HTTP ETag 或商店包摘要键）。
pub struct CdnInfo {
    pub version: Option<String>,
    pub etag: Option<String>,
}

/// 比较点分数字版本号（如 `26.1007.2314.0` 或 `v1.4.0`）；解析失败返回 None。
pub fn cmp_versions(a: &str, b: &str) -> Option<std::cmp::Ordering> {
    let parse = |s: &str| -> Option<Vec<u64>> {
        s.trim()
            .trim_start_matches(['v', 'V'])
            .split('.')
            .map(|p| p.parse::<u64>().ok())
            .collect()
    };
    let mut va = parse(a)?;
    let mut vb = parse(b)?;
    let n = va.len().max(vb.len());
    va.resize(n, 0);
    vb.resize(n, 0);
    Some(va.cmp(&vb))
}

fn read_etag(path: &Path) -> Result<Option<String>, AppError> {
    match fs::read_to_string(path) {
        Ok(raw) => Ok(Some(raw.trim().to_owned()).filter(|s| !s.is_empty())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(crate::maintenance::io(e)),
    }
}

/// 本地已完整的安装包是否已落后于双源（OpenAI CDN + Microsoft Store）中的最高版本。
/// 优先用官方四段版本号对比清单版本；其次对比 ETag；双源均不可达时保守返回 false（继续用本地包，
/// 之后的数字签名与 SHA-256 校验仍会兜底安全性）。
pub fn is_local_stale_for_arch(arch: &str, dest: &Path, mode: crate::store::ProbeMode) -> bool {
    let Some((_, cdn)) = crate::store::best_remote_cdn_info(arch, mode) else {
        return false;
    };
    stale_for(dest, cdn)
}

fn stale_for(dest: &Path, cdn: CdnInfo) -> bool {
    if let Some(cdn_ver) = cdn.version.as_deref() {
        return match crate::verify::read_manifest_identity(dest) {
            // 本地包清单读不出来：文件已坏，按过期处理重新下载
            Err(_) => true,
            Ok((_, local_ver)) => {
                matches!(
                    cmp_versions(cdn_ver, &local_ver),
                    Some(std::cmp::Ordering::Greater)
                )
            }
        };
    }
    match (
        cdn.etag,
        read_etag(&dest.with_extension("etag")).ok().flatten(),
    ) {
        (Some(cur), Some(stored)) => cur != stored,
        _ => false,
    }
}

// Estimate writes, never the logical length of a preallocated .part file.
// A missing or invalid checkpoint gets no credit. Installation has a separate
// system-drive budget that must not be reduced by a resumable download.
fn reusable_progress(dest: &Path, meta: &crate::cdn::Metadata) -> Option<u64> {
    use crate::maintenance::cache_file_size;
    let tag = meta.etag.as_deref()?;
    if !meta.ranges || tag.is_empty() || tag.starts_with("W/") || meta.length == 0 {
        return None;
    }
    let len = cache_file_size(&dest.with_extension("part")).ok()??;
    for ext in ["part.etag", "etag"] {
        cache_file_size(&dest.with_extension(ext)).ok()?;
    }
    let sparse = cache_file_size(&segments_meta_path(dest)).ok()?.is_some();
    let saved = checkpoint(dest).ok()?;
    let ver_matches = saved
        .openai_version()
        .is_some_and(|ver| Some(ver) == meta.version.as_deref());
    if saved.tag.as_deref() != Some(tag) && !ver_matches {
        return None;
    }
    if sparse {
        if len != meta.length {
            return None;
        }
        return Some(if meta.length >= MIN_PARALLEL_BYTES {
            saved.bytes
        } else {
            saved.prefix
        });
    }
    (len < meta.length).then_some(len)
}

pub(crate) fn selected_store_entry(
    arch: &str,
    dest: &Path,
) -> Option<crate::store::StoreCatalogEntry> {
    let store = crate::store::cached_store_entry(arch)?;
    let meta = msix_url_for_arch(arch).and_then(crate::cdn::cached_metadata);
    let etag = meta.as_ref().and_then(|m| m.etag.as_deref());
    let version = meta.as_ref().and_then(|m| m.version.as_deref());
    let saved = checkpoint(dest).ok()?.resumable_source(version, etag);
    crate::store::prefer_store(&store.version, version, saved).then_some(store)
}

// A grace timeout may hide the original source. Before rejecting a
// download-only resume for lack of space, check for reusable bytes there.
pub(crate) fn resume_space(
    dest: &Path,
    free: Option<u64>,
    estimate: impl Fn() -> u64,
    refresh: impl FnOnce(crate::store::PackageSource),
) -> u64 {
    let required = estimate();
    if free.is_some_and(|n| n < required) {
        if let Some(source) = checkpoint(dest).ok().and_then(|c| c.source()) {
            refresh(source);
            return estimate();
        }
    }
    required
}

pub(crate) fn refresh_versioned_resume_metadata(openai_url: &str, dest: &Path) {
    let Some(ver) = checkpoint(dest)
        .ok()
        .and_then(|c| c.openai_version().map(str::to_owned))
    else {
        return;
    };
    if let Some(ver_url) = crate::constants::versioned_openai_url(openai_url, &ver) {
        let _ = tauri::async_runtime::block_on(crate::cdn::probe(&ver_url, true));
    }
}

pub(crate) fn download_space_for_arch(arch: &str, openai_url: &str, dest: &Path) -> u64 {
    if let Ok(saved) = checkpoint(dest) {
        if let Some(ver) = saved.openai_version() {
            let upgrades_local = crate::install::installed_app_version()
                .ok()
                .flatten()
                .is_none_or(|local| cmp_versions(ver, &local).is_some_and(|o| o.is_gt()));
            if upgrades_local {
                let ver_meta = crate::constants::versioned_openai_url(openai_url, ver)
                    .and_then(|u| crate::cdn::cached_metadata(&u))
                    .map(|mut m| {
                        if m.version.is_none() {
                            m.version = Some(ver.to_owned());
                        }
                        m
                    });
                if let Some(meta) = ver_meta.filter(|m| {
                    m.success()
                        && m.length >= MIN_PARALLEL_BYTES
                        && saved.bytes < m.length
                        && saved.bytes * 2 >= m.length
                }) {
                    return download_space(dest, Some(&meta));
                }
            }
        }
    }
    if let Some(store) = selected_store_entry(arch, dest) {
        let synthetic = crate::cdn::Metadata {
            status: 200,
            version: Some(store.version.clone()),
            etag: Some(store.checkpoint_prefix()),
            length: store.max_download_bytes,
            ranges: store.max_download_bytes > 0,
            latency_ms: 0,
        };
        return download_space(dest, Some(&synthetic));
    }
    download_space(dest, crate::cdn::cached_metadata(openai_url).as_ref())
}

pub(crate) fn download_space(dest: &Path, head: Option<&crate::cdn::Metadata>) -> u64 {
    let head = head.filter(|m| m.success());
    if let Ok(Some(_)) = crate::transfer::reusable_cache_size(dest) {
        // Match the transfer's offline cache policy without a second network probe.
        if head.is_none_or(|m| {
            !stale_for(
                dest,
                CdnInfo {
                    version: m.version.clone(),
                    etag: m.etag.clone(),
                },
            )
        }) {
            return 0;
        }
    }
    let Some(meta) = head else {
        return DOWNLOAD_DRIVE_BYTES;
    };
    let saved = reusable_progress(dest, meta).unwrap_or_default();
    // Reserve space for checkpoints, filesystem overhead and small concurrent writes.
    let needed = meta
        .length
        .saturating_sub(saved)
        .saturating_add(64 * 1024 * 1024);
    if saved == 0 {
        needed.max(DOWNLOAD_DRIVE_BYTES)
    } else {
        needed
    }
}

fn is_retryable_http_status(status: u16) -> bool {
    status == 408 || status == 429 || (500..=599).contains(&status)
}

/// 可被「暂停 / 取消」在 100ms 内打断的退避等待；若期间收到取消信号则立即返回对应错误。
fn wait_backoff_or_cancel(state: &DownloadState, delay: Duration) -> Result<(), AppError> {
    let start = Instant::now();
    while start.elapsed() < delay {
        if state.cancel.load(Ordering::SeqCst) {
            return Err(if state.paused.load(Ordering::SeqCst) {
                AppError::paused()
            } else {
                AppError::cancelled()
            });
        }
        let remain = delay.saturating_sub(start.elapsed());
        std::thread::sleep(remain.min(Duration::from_millis(100)));
    }
    Ok(())
}

#[derive(Debug)]
enum AttemptFailure {
    Terminal(AppError),
    Transient(AppError),
    Restart(AppError),
    AuthExpired(AppError),
}

#[derive(Clone, Copy)]
enum ActiveTarget<'a> {
    OpenAi {
        url: &'a str,
        pinned_version: Option<&'a str>,
    },
    Store {
        plan: &'a crate::store::StoreDownloadPlan,
    },
}

impl<'a> ActiveTarget<'a> {
    fn url(self) -> &'a str {
        match self {
            Self::OpenAi { url, .. } => url,
            Self::Store { plan } => &plan.url,
        }
    }

    fn pinned_openai_version(self) -> Option<&'a str> {
        match self {
            Self::OpenAi { pinned_version, .. } => pinned_version,
            Self::Store { .. } => None,
        }
    }

    fn openai_checkpoint_tag(self, wire_etag: &str) -> String {
        match self.pinned_openai_version() {
            Some(ver) => format_openai_checkpoint_tag(ver, wire_etag),
            None => wire_etag.to_owned(),
        }
    }

    fn source_id(self) -> &'static str {
        match self {
            Self::OpenAi { .. } => "openai",
            Self::Store { .. } => "store",
        }
    }

    fn is_store(self) -> bool {
        matches!(self, Self::Store { .. })
    }

    fn store_plan(self) -> Option<&'a crate::store::StoreDownloadPlan> {
        match self {
            Self::OpenAi { .. } => None,
            Self::Store { plan } => Some(plan),
        }
    }

    fn invalidate(self) {
        match self {
            Self::OpenAi { url, .. } => crate::cdn::invalidate(url),
            Self::Store { plan } => crate::store::invalidate_all_sources(plan.catalog.arch),
        }
    }
}

mod reader;
mod sources;
use reader::*;

/// 双源（OpenAI CDN + Microsoft Store）自适应选源、多线程并发加速、断点续传与断流自动重连下载。
/// 优先更高版本，同版本优先续传原来源。
pub fn run_download_for_arch(
    app: &AppHandle,
    arch: &str,
    openai_url: &str,
    dest: &Path,
    exact_version: Option<&str>,
    scope: crate::deployment::Scope,
    probe_mode: crate::store::ProbeMode,
) -> Result<u64, AppError> {
    let state: State<DownloadState> = app.state();
    state.limit.store(
        crate::maintenance::limit(app) * 1024 * 1024,
        Ordering::Relaxed,
    );
    *state.next_slot.lock().unwrap_or_else(|e| e.into_inner()) = None;
    let emit_progress = |p: DownloadProgress| {
        let _ = app.emit("download-progress", p);
    };
    let log_fn = |msg: &str| {
        crate::cmds::push_log(app, msg);
    };
    let hooks = DownloadHooks {
        state: &state,
        on_progress: &emit_progress,
        on_status: &|status| {
            let _ = app.emit("download-status", status);
        },
        on_log: &log_fn,
    };

    let sources = sources::Sources {
        probe_mode,
        openai_url,
        dest,
        exact_version,
        hooks: &hooks,
        on_source: &|source| {
            let _ = app.emit("download-source", source);
        },
    };
    let installed = move || match scope {
        crate::deployment::Scope::Machine => crate::deployment::provisioned_version(),
        _ => crate::install::installed_app_version(),
    };
    sources.run(
        |mode| {
            let probe = crate::store::probe_for_transfer(arch, mode, installed);
            interruptible(probe, &state, None)?
        },
        &|entry| {
            interruptible(
                crate::store::resolve_store_download_plan(arch, entry),
                &state,
                None,
            )?
        },
        installed,
    )
}

fn run_download_inner(
    url: &str,
    dest: &Path,
    hooks: &DownloadHooks<'_>,
    cfg: ParallelConfig,
) -> Result<u64, AppError> {
    run_openai_download_inner(url, None, dest, hooks, cfg)
}

fn run_openai_download_inner(
    url: &str,
    pinned_version: Option<&str>,
    dest: &Path,
    hooks: &DownloadHooks<'_>,
    cfg: ParallelConfig,
) -> Result<u64, AppError> {
    let client = crate::cdn::download_client()?;
    let mut cfg = cfg;
    let mut retry_ctrl = RetryController::new(cfg.connections);
    let mut force_single = cfg.connections <= 1;
    let mut attempt = Attempt {
        hooks,
        retry: 0,
        consecutive: 0,
        before: 0,
        recovering: AtomicBool::new(false),
    };
    let target = ActiveTarget::OpenAi {
        url,
        pinned_version,
    };

    loop {
        if hooks.state.cancel.load(Ordering::SeqCst) {
            return Err(interrupted(hooks.state));
        }
        attempt.before = checkpoint(dest)?.bytes;
        retry_ctrl.latch_initial(attempt.before);
        attempt.consecutive = retry_ctrl.consecutive_retries;
        let result = if force_single {
            run_single_download_once(client, target, dest, &attempt, false)
        } else {
            match run_parallel_or_fallback(client, target, dest, &attempt, cfg) {
                ParallelOutcome::Done(bytes) => Ok(bytes),
                ParallelOutcome::FallbackSingle => {
                    (hooks.on_log)(
                        "[download] server/proxy does not support multi-range, falling back to single stream",
                    );
                    force_single = true;
                    run_single_download_once(client, target, dest, &attempt, true)
                }
                ParallelOutcome::VersionChanged => {
                    (hooks.on_log)("[download] validator or range changed, rechecking the package");
                    // A proxy can reject a valid range. Let the next successful
                    // probe revalidate the checkpoint before discarding bytes.
                    crate::cdn::invalidate(url);
                    Err(AttemptFailure::Restart(AppError::network(pick(
                        "官方安装包版本或分段范围发生变化",
                        "Package version or byte range changed",
                    ))))
                }
                ParallelOutcome::Failed(err) => Err(err),
            }
        };

        let (phase, mut err) = match result {
            Ok(bytes) => return Ok(bytes),
            Err(AttemptFailure::Terminal(err) | AttemptFailure::AuthExpired(err)) => {
                return Err(err)
            }
            Err(AttemptFailure::Restart(err)) => (DownloadPhase::Restarting, err),
            Err(AttemptFailure::Transient(err)) => (DownloadPhase::Retrying, err),
        };
        if hooks.state.cancel.load(Ordering::SeqCst) {
            return Err(interrupted(hooks.state));
        }
        let progress = checkpoint(dest)?;
        let after_bytes = progress.bytes;
        let saved = if progress.source() == Some(crate::store::PackageSource::OpenAi) {
            after_bytes
        } else {
            0
        };
        let gained = after_bytes.saturating_sub(attempt.before);
        retry_ctrl.record_progress(after_bytes, gained, &mut cfg.connections);
        if retry_ctrl.is_exhausted() {
            let retries = retry_ctrl.total_retries;
            (hooks.on_log)(&format!(
                "[download] exhausted {retries} retries: {}",
                err.hint
            ));
            err.hint = match current_lang() {
                Lang::Zh => format!("已自动重试 {retries} 次。可续传数据：{saved} 字节。请检查网络或代理后重试。"),
                Lang::En => format!("Retried {retries} times. Resumable data: {saved} bytes. Check the network or proxy and retry."),
            };
            return Err(err);
        }
        retry_ctrl.tune_concurrency(gained, false, &mut cfg.connections);
        let delay_ms = retry_ctrl.next_delay_ms(false);
        attempt.retry = retry_ctrl.advance();
        attempt.report(phase, delay_ms, saved);
        (hooks.on_log)(&format!(
            "[download] transient stall/error (auto-retry {}/{} in {}ms, saved {} bytes): {}",
            attempt.retry, MAX_TOTAL_RETRIES, delay_ms, saved, err
        ));
        wait_backoff_or_cancel(hooks.state, Duration::from_millis(delay_ms))?;
    }
}

fn run_store_download_inner(
    initial_plan: crate::store::StoreDownloadPlan,
    refresh_plan: &(dyn Fn() -> Result<crate::store::StoreDownloadPlan, AppError> + Sync),
    dest: &Path,
    hooks: &DownloadHooks<'_>,
    cfg: ParallelConfig,
) -> Result<u64, AppError> {
    let client = crate::store::store_download_client()?;
    let mut plan = initial_plan;
    let mut cfg = cfg;
    let mut retry_ctrl = RetryController::new(cfg.connections);
    let mut force_single = cfg.connections <= 1;
    let mut attempt = Attempt {
        hooks,
        retry: 0,
        consecutive: 0,
        before: 0,
        recovering: AtomicBool::new(false),
    };
    (hooks.on_log)(&format!(
        "[download] source={} pkg={} size={} url={}",
        crate::store::PackageSource::Store.host_hint(),
        plan.catalog.package_full_name,
        plan.size,
        plan.display_url
    ));

    loop {
        if hooks.state.cancel.load(Ordering::SeqCst) {
            return Err(interrupted(hooks.state));
        }
        attempt.before = checkpoint(dest)?.bytes;
        retry_ctrl.latch_initial(attempt.before);
        attempt.consecutive = retry_ctrl.consecutive_retries;
        let result = {
            let target = ActiveTarget::Store { plan: &plan };
            if force_single {
                run_single_download_once(client, target, dest, &attempt, false)
            } else {
                match run_parallel_or_fallback(client, target, dest, &attempt, cfg) {
                    ParallelOutcome::Done(bytes) => Ok(bytes),
                    ParallelOutcome::FallbackSingle => {
                        (hooks.on_log)(
                            "[download] Store server/proxy does not support multi-range, falling back to single stream",
                        );
                        force_single = true;
                        run_single_download_once(client, target, dest, &attempt, true)
                    }
                    ParallelOutcome::VersionChanged => {
                        (hooks.on_log)(
                            "[download] Store range or validator changed, refreshing SFS plan",
                        );
                        Err(AttemptFailure::AuthExpired(AppError::network(pick(
                            "微软商店分发链接或包版本已变更",
                            "Microsoft Store delivery URL or package changed",
                        ))))
                    }
                    ParallelOutcome::Failed(err) => Err(err),
                }
            }
        };

        let failure = match result {
            Ok(bytes) => return Ok(bytes),
            Err(AttemptFailure::Terminal(err)) => return Err(err),
            Err(other) => other,
        };
        if hooks.state.cancel.load(Ordering::SeqCst) {
            return Err(interrupted(hooks.state));
        }
        let mut progress = checkpoint(dest)?;
        let gained = progress.bytes.saturating_sub(attempt.before);
        retry_ctrl.record_progress(progress.bytes, gained, &mut cfg.connections);

        let (phase, mut err, auth_refreshed) = match failure {
            AttemptFailure::Terminal(err) => return Err(err),
            AttemptFailure::Restart(err) => (DownloadPhase::Restarting, err, false),
            AttemptFailure::Transient(err) => (DownloadPhase::Retrying, err, false),
            AttemptFailure::AuthExpired(auth_err) => {
                if retry_ctrl.is_exhausted() {
                    (DownloadPhase::Retrying, auth_err, false)
                } else {
                    (hooks.on_log)(
                        "[download] Store temporary URL expired, requesting a fresh SFS URL",
                    );
                    match refresh_plan() {
                        Ok(new_plan) => {
                            let same_pkg = new_plan
                                .catalog
                                .package_full_name
                                .eq_ignore_ascii_case(&plan.catalog.package_full_name)
                                && new_plan
                                    .catalog
                                    .sha256_hex
                                    .eq_ignore_ascii_case(&plan.catalog.sha256_hex)
                                && new_plan.size == plan.size;
                            plan = new_plan;
                            if same_pkg {
                                (DownloadPhase::Retrying, auth_err, true)
                            } else {
                                discard_corrupt_part(dest);
                                progress = Checkpoint::default();
                                retry_ctrl.high_water = 0;
                                (hooks.on_log)(&format!(
                                    "[download] Store package updated to {} during refresh; restarting cleanly",
                                    plan.catalog.package_full_name
                                ));
                                (DownloadPhase::Restarting, auth_err, true)
                            }
                        }
                        Err(refresh_err) if refresh_err.code == "PACKAGE_VERSION_CHANGED" => {
                            return Err(refresh_err)
                        }
                        Err(refresh_err) => (DownloadPhase::Retrying, refresh_err, false),
                    }
                }
            }
        };

        if hooks.state.cancel.load(Ordering::SeqCst) {
            return Err(interrupted(hooks.state));
        }
        let expected_tag = plan.checkpoint_prefix();
        let saved = if progress.tag.as_deref() != Some(expected_tag.as_str()) {
            0
        } else {
            progress.bytes
        };
        if retry_ctrl.is_exhausted() {
            let retries = retry_ctrl.total_retries;
            (hooks.on_log)(&format!(
                "[download] Store download exhausted {retries} retries: {}",
                err.hint
            ));
            err.hint = match current_lang() {
                Lang::Zh => format!("已自动重试 {retries} 次。可续传数据：{saved} 字节。请检查网络或代理后重试。"),
                Lang::En => format!("Retried {retries} times. Resumable data: {saved} bytes. Check the network or proxy and retry."),
            };
            return Err(err);
        }
        retry_ctrl.tune_concurrency(gained, auth_refreshed, &mut cfg.connections);
        let delay_ms = retry_ctrl.next_delay_ms(auth_refreshed);
        attempt.retry = retry_ctrl.advance();
        attempt.report(phase, delay_ms, saved);
        (hooks.on_log)(&format!(
            "[download] Store retry {}/{} in {}ms (saved {} bytes): {}",
            attempt.retry, MAX_TOTAL_RETRIES, delay_ms, saved, err
        ));
        wait_backoff_or_cancel(hooks.state, Duration::from_millis(delay_ms))?;
    }
}

fn interrupted(state: &DownloadState) -> AppError {
    if state.paused.load(Ordering::SeqCst) {
        AppError::paused()
    } else {
        AppError::cancelled()
    }
}

// Keep the old complete package and its ETag together until replacement succeeds.
// Acquire write access before changing the partial file. A concurrent reader
// may permit looking up the old validator while denying its replacement.
fn open_part_tag(path: &Path) -> Result<File, AttemptFailure> {
    OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .map_err(io_failure)
}

fn save_part_tag(mut file: File, tag: &[u8]) -> Result<(), AttemptFailure> {
    file.set_len(0).map_err(io_failure)?;
    file.write_all(tag).map_err(io_failure)
}

fn part_etag(dest: &Path) -> Result<Option<String>, AppError> {
    let tag = read_etag(&dest.with_extension("part.etag"))?;
    if tag.is_some() || dest.try_exists().map_err(crate::maintenance::io)? {
        return Ok(tag);
    }
    read_etag(&dest.with_extension("etag"))
}

fn discard_corrupt_part(dest: &Path) {
    let _ = fs::remove_file(dest.with_extension("part"));
    let _ = fs::remove_file(dest.with_extension("part.etag"));
    let _ = fs::remove_file(segments_meta_path(dest));
}

fn finalize(
    dest: &Path,
    store_plan: Option<&crate::store::StoreDownloadPlan>,
) -> Result<(), AttemptFailure> {
    let part_path = dest.with_extension("part");
    if let Some(plan) = store_plan {
        let actual_len = fs::metadata(&part_path).map_err(io_failure)?.len();
        if actual_len != plan.size {
            discard_corrupt_part(dest);
            return Err(AttemptFailure::Terminal(AppError::new(
                "HASH_MISMATCH",
                pick(
                    "下载文件大小与微软商店目录不一致",
                    "Downloaded file size does not match Microsoft Store metadata",
                ),
                format!("expected {} bytes, got {actual_len} bytes", plan.size),
            )));
        }
        let actual_sha =
            crate::maintenance::sha256(&part_path).map_err(AttemptFailure::Terminal)?;
        if !actual_sha.eq_ignore_ascii_case(&plan.catalog.sha256_hex) {
            discard_corrupt_part(dest);
            return Err(AttemptFailure::Terminal(AppError::new(
                "HASH_MISMATCH",
                pick(
                    "安装包 SHA-256 校验未通过",
                    "Package SHA-256 verification failed",
                ),
                pick(
                    "下载数据与微软商店官方摘要不一致，已自动清理损坏分片，请重新下载。",
                    "Downloaded bytes did not match the official Microsoft Store SHA-256 digest. Corrupted partial files were removed; please retry.",
                ),
            )));
        }
    }

    let tag = match store_plan {
        Some(plan) => Some(plan.checkpoint_prefix()),
        None => part_etag(dest).map_err(AttemptFailure::Terminal)?,
    };
    fs::rename(&part_path, dest).map_err(io_failure)?;
    let _ = fs::remove_file(segments_meta_path(dest));
    let _ = fs::remove_file(dest.with_extension("etag"));
    if let Some(tag) = tag {
        let _ = fs::write(dest.with_extension("etag"), tag);
    }
    if let Some(plan) = store_plan {
        let _ = fs::write(dest.with_extension("sha256"), &plan.catalog.sha256_hex);
    } else {
        let _ = fs::remove_file(dest.with_extension("sha256"));
    }
    let _ = fs::remove_file(dest.with_extension("part.etag"));
    Ok(())
}

fn io_failure(e: std::io::Error) -> AttemptFailure {
    AttemptFailure::Terminal(AppError::new(
        "IO_ERROR",
        pick("无法保存下载文件", "Failed to save download"),
        e.to_string(),
    ))
}

/* ---------------- 分段并发下载引擎 ---------------- */

mod parallel;
use parallel::*;

/* ---------------- 单连接流式续传回退引擎 ---------------- */

mod stream;
use stream::*;

/// 解析本机应下载的包地址与目标路径（按**原生**架构选包）。
pub fn resolve_target(app: &AppHandle) -> Result<(String, PathBuf), AppError> {
    target_for(app, crate::sys::native_arch())
}

pub fn target_for(app: &AppHandle, arch: &str) -> Result<(String, PathBuf), AppError> {
    let (Some(url), Some(filename)) = (msix_url_for_arch(arch), msix_filename_for_arch(arch))
    else {
        return Err(AppError::new(
            "UNSUPPORTED_ARCH",
            pick("不支持的 CPU 架构", "Unsupported CPU architecture"),
            match current_lang() {
                Lang::Zh => format!("当前架构 {arch} 仅支持 x64 / ARM64"),
                Lang::En => format!("Architecture {arch} is not supported (x64 / ARM64 only)"),
            },
        ));
    };
    let dir = crate::cmds::pkg_dir(app)?;
    Ok((url.to_string(), dir.join(filename)))
}

#[cfg(test)]
mod tests;
