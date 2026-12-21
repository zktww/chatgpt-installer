//! 断点续传与多线程分段并发下载：Range 请求 + 本地 `.part` / `.segments.json` + 进度事件。
//!
//! - 支持 `Range` + `ETag` 且体积 ≥ 16 MiB 时启用自适应分段并发下载，按偏移无锁写入同一 `.part` 文件；
//! - 分段进度实时写入 `<dest>.segments.json`，暂停、断网或重启软件后精确从各分段游标续传；
//! - 若服务端不支持 `Range`（回 `200 OK`）或缺少 `ETag`，自动无缝回退到单连接流式续传；
//! - 全程校验 `ETag` 与 `Content-Range`：若续传期间官方发布了新版，立即丢弃旧分片重下，绝不拼接新旧版本；
//! - 每个连接均配备 25s 静默断流看门狗（`TimeoutReader`）与指数退避自动重连，暂停响应 ≤ 200ms。
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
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
/// 单次下载任务允许的累计自动重连上限，防止极端故障网络无限循环。
const MAX_TOTAL_RETRIES: u32 = 8;
/// 单次尝试推进超过该字节数视为“有实质进展”，重置连续失败计数。
const PROGRESS_RESET_BYTES: u64 = 512 * 1024;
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
}

#[derive(Debug, Clone, Serialize)]
pub struct DownloadInfo {
    pub url: String,
    pub dest: String,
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
    before: u64,
    recovering: AtomicBool,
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

/// 读取当前未完成下载的真实已下载字节数（兼容多线程 `.segments.json` 与单线程顺序 `.part`）。
pub fn resumed_bytes(dest: &Path) -> u64 {
    let part = dest.with_extension("part");
    let Ok(metadata) = fs::metadata(&part) else {
        return 0;
    };
    let meta_path = segments_meta_path(dest);
    match fs::read(&meta_path) {
        Ok(raw) => serde_json::from_slice::<SegmentsMeta>(&raw)
            .ok()
            .filter(|meta| meta.is_valid_for(metadata.len(), &meta.etag))
            .map_or(0, |meta| meta.downloaded_bytes()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => metadata.len(),
        // An unreadable checkpoint cannot establish progress for a sparse file.
        Err(_) => 0,
    }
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

fn header_u64(resp: &reqwest::blocking::Response, name: &str) -> Option<u64> {
    resp.headers()
        .get(name)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse().ok())
}

/// Validate the returned range before trusting a resume offset or mutating a checkpoint.
fn content_range_total(resp: &reqwest::blocking::Response, offset: u64) -> Option<u64> {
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

/// 云端 MSIX 的 HEAD 信息：官方版本号 + ETag。
/// 版本号来自 Azure Blob 自定义元数据 `x-ms-meta-package_version`，
/// 由官方发布流水线写入（x64/arm64 实测一致）。
pub struct CdnInfo {
    pub version: Option<String>,
    pub etag: Option<String>,
}

pub fn head_cdn_info(url: &str) -> Option<CdnInfo> {
    let meta = crate::cdn::probe(url).ok().filter(|m| m.success())?;
    Some(CdnInfo {
        version: meta.version,
        etag: meta.etag,
    })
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

fn read_etag(path: &Path) -> Option<String> {
    fs::read_to_string(path)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// 本地已完整的安装包是否已落后于云端（上次失败残留、或云端已发新版）。
/// 优先用官方版本号对比清单版本；其次对比 ETag；网络异常时保守返回 false（继续用本地包，
/// 之后的签名校验仍会兜底安全性）。
pub fn is_local_stale(url: &str, dest: &Path) -> bool {
    let Some(cdn) = head_cdn_info(url) else {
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
    match (cdn.etag, read_etag(&dest.with_extension("etag"))) {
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
    if part_etag(dest).as_deref() != Some(tag) {
        return None;
    }
    let checkpoint = segments_meta_path(dest);
    if cache_file_size(&checkpoint).ok()?.is_some() {
        let saved: SegmentsMeta = serde_json::from_slice(&fs::read(checkpoint).ok()?).ok()?;
        if len != meta.length || !saved.is_valid_for(meta.length, tag) {
            return None;
        }
        return Some(if meta.length >= MIN_PARALLEL_BYTES {
            saved.downloaded_bytes()
        } else {
            saved.contiguous_prefix()
        });
    }
    (len < meta.length).then_some(len)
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

enum AttemptFailure {
    Terminal(AppError),
    Transient(AppError),
    Restart(AppError),
}

mod reader;
use reader::*;

/// 带多线程并发加速、断点续传与断流自动重连的大文件下载。阻塞执行，调用方应在独立线程中调用。
/// `download-progress` 汇报字节数，`download-status` 汇报重试、回退和恢复传输。
pub fn run_download(app: &AppHandle, url: &str, dest: &Path) -> Result<u64, AppError> {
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
    run_download_inner(url, dest, &hooks, ParallelConfig::default())
}

fn run_download_inner(
    url: &str,
    dest: &Path,
    hooks: &DownloadHooks<'_>,
    cfg: ParallelConfig,
) -> Result<u64, AppError> {
    let client = crate::cdn::client()?;
    let mut cfg = cfg;
    let mut consecutive_retries = 0u32;
    let mut force_single = cfg.connections <= 1;
    let mut attempt = Attempt {
        hooks,
        retry: 0,
        before: 0,
        recovering: AtomicBool::new(false),
    };

    loop {
        if hooks.state.cancel.load(Ordering::SeqCst) {
            return Err(interrupted(hooks.state));
        }
        attempt.before = resumed_bytes(dest);
        let result = if force_single {
            run_single_download_once(client, url, dest, &attempt, false)
        } else {
            match run_parallel_or_fallback(client, url, dest, &attempt, cfg) {
                ParallelOutcome::Done(bytes) => Ok(bytes),
                ParallelOutcome::FallbackSingle => {
                    (hooks.on_log)(
                        "[download] server/proxy does not support multi-range, falling back to single stream",
                    );
                    force_single = true;
                    run_single_download_once(client, url, dest, &attempt, true)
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
            Err(AttemptFailure::Terminal(err)) => return Err(err),
            Err(AttemptFailure::Restart(err)) => (DownloadPhase::Restarting, err),
            Err(AttemptFailure::Transient(err)) => (DownloadPhase::Retrying, err),
        };
        if hooks.state.cancel.load(Ordering::SeqCst) {
            return Err(interrupted(hooks.state));
        }
        let after_bytes = resumed_bytes(dest);
        let saved = if phase == DownloadPhase::Restarting
            || part_etag(dest).is_none_or(|tag| tag.starts_with("W/"))
        {
            0
        } else {
            after_bytes
        };
        if after_bytes.saturating_sub(attempt.before) >= PROGRESS_RESET_BYTES {
            consecutive_retries = 0;
        }
        if consecutive_retries >= MAX_CONSECUTIVE_RETRIES || attempt.retry >= MAX_TOTAL_RETRIES {
            let retries = attempt.retry;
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
        cfg.connections = (cfg.connections / 2).max(1);
        let delay_ms = if cfg!(test) {
            5
        } else {
            1500u64 << consecutive_retries.min(2)
        };
        consecutive_retries += 1;
        attempt.retry += 1;
        attempt.report(phase, delay_ms, saved);
        (hooks.on_log)(&format!(
            "[download] transient stall/error (auto-retry {}/{} in {}ms, saved {} bytes): {}",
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
fn part_etag(dest: &Path) -> Option<String> {
    read_etag(&dest.with_extension("part.etag")).or_else(|| {
        if dest.exists() {
            None
        } else {
            read_etag(&dest.with_extension("etag"))
        }
    })
}

fn finalize(dest: &Path) -> Result<(), AttemptFailure> {
    let tag = part_etag(dest);
    fs::rename(dest.with_extension("part"), dest).map_err(io_failure)?;
    let _ = fs::remove_file(segments_meta_path(dest));
    let _ = fs::remove_file(dest.with_extension("etag"));
    if let Some(tag) = tag {
        let _ = fs::write(dest.with_extension("etag"), tag);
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
