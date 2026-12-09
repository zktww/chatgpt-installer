//! 断点续传与多线程分段并发下载：Range 请求 + 本地 `.part` / `.segments.json` + 进度事件。
//!
//! - 支持 `Range` + `ETag` 且体积 ≥ 16 MiB 时自动启用 4 连接分段并发加速，按偏移无锁写入同一 `.part` 文件；
//! - 分段进度实时写入 `<dest>.segments.json`，暂停、断网或重启软件后精确从各分段游标续传；
//! - 若服务端不支持 `Range`（回 `200 OK`）或缺少 `ETag`，自动无缝回退到单连接流式续传；
//! - 全程校验 `ETag` 与 `Content-Range`：若续传期间官方发布了新版，立即丢弃旧分片重下，绝不拼接新旧版本；
//! - 每个连接均配备 25s 静默断流看门狗（`TimeoutReader`）与指数退避自动重连，暂停响应 ≤ 200ms。
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};

use crate::constants::*;
use crate::errors::AppError;
use crate::i18n::{current_lang, pick, Lang};

/// 默认并发分段连接数。
const PARALLEL_CONNECTIONS: usize = 4;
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
    on_log: &'a (dyn Fn(&str) + Sync),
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
        if self.segments.is_empty() {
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
    if !part.exists() {
        return 0;
    }
    let meta_path = segments_meta_path(dest);
    if let Ok(raw) = fs::read_to_string(&meta_path) {
        if let Ok(meta) = serde_json::from_str::<SegmentsMeta>(&raw) {
            return meta.downloaded_bytes();
        }
        // segments.json 损坏时不能信任稀疏 .part 的文件大小
        return 0;
    }
    fs::metadata(&part).map(|m| m.len()).unwrap_or(0)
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
pub fn download_small_file(url: &str, dest: &Path) -> Result<(), AppError> {
    let client = reqwest::blocking::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(60))
        .build()
        .map_err(|e| AppError::network(e.to_string()))?;
    let bytes = client
        .get(url)
        .send()
        .map_err(|e| AppError::network(e.to_string()))?
        .error_for_status()
        .map_err(|e| AppError::network(e.to_string()))?
        .bytes()
        .map_err(|e| AppError::network(e.to_string()))?;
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

/// 从 `Content-Range: bytes 100-999/1234` 中解析文件总大小。
fn content_range_total(resp: &reqwest::blocking::Response) -> Option<u64> {
    let v = resp
        .headers()
        .get(reqwest::header::CONTENT_RANGE)?
        .to_str()
        .ok()?;
    v.rsplit('/').next()?.parse().ok()
}

/// 从 `Content-Range: bytes 100-999/1234` 中解析起始偏移 `100`。
fn content_range_start(resp: &reqwest::blocking::Response) -> Option<u64> {
    let v = resp
        .headers()
        .get(reqwest::header::CONTENT_RANGE)?
        .to_str()
        .ok()?
        .trim();
    let rest = v.strip_prefix("bytes")?.trim();
    let (range_part, _) = rest.split_once('/')?;
    let (start_s, _) = range_part.split_once('-')?;
    start_s.trim().parse().ok()
}

/// 云端 MSIX 的 HEAD 信息：官方版本号 + ETag。
/// 版本号来自 Azure Blob 自定义元数据 `x-ms-meta-package_version`，
/// 由官方发布流水线写入（x64/arm64 实测一致）。
pub struct CdnInfo {
    pub version: Option<String>,
    pub etag: Option<String>,
}

pub fn head_cdn_info(url: &str) -> Option<CdnInfo> {
    let client = reqwest::blocking::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(15))
        .build()
        .ok()?;
    let resp = client.head(url).send().ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let h = resp.headers();
    let version = h
        .get("x-ms-meta-package_version")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let etag = h
        .get(reqwest::header::ETAG)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string());
    Some(CdnInfo { version, etag })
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
}

struct TimeoutReader {
    rx: mpsc::Receiver<Result<Vec<u8>, std::io::Error>>,
}

impl TimeoutReader {
    fn spawn<R: Read + Send + 'static>(mut reader: R) -> Self {
        let (tx, rx) = mpsc::sync_channel(4);
        std::thread::spawn(move || {
            let mut buf = vec![0u8; 256 * 1024];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        if tx.send(Ok(buf[..n].to_vec())).is_err() {
                            break;
                        }
                    }
                    Err(e) => {
                        let _ = tx.send(Err(e));
                        break;
                    }
                }
            }
        });
        Self { rx }
    }

    /// 读取下一块数据：每 200ms 轮询取消/暂停标记，连续超过 `stall_timeout` 无数据则判定断流。
    fn next_chunk(
        &self,
        state: &DownloadState,
        stall_timeout: Duration,
    ) -> Result<Option<Vec<u8>>, AttemptFailure> {
        let idle_since = Instant::now();
        loop {
            if state.cancel.load(Ordering::SeqCst) {
                return Err(AttemptFailure::Terminal(
                    if state.paused.load(Ordering::SeqCst) {
                        AppError::paused()
                    } else {
                        AppError::cancelled()
                    },
                ));
            }
            let remain = stall_timeout.saturating_sub(idle_since.elapsed());
            if remain.is_zero() {
                let secs = stall_timeout.as_secs();
                return Err(AttemptFailure::Transient(AppError::network(
                    match current_lang() {
                        Lang::Zh => format!("连接超过 {secs} 秒无数据响应（已保留进度）"),
                        Lang::En => format!("Connection stalled for {secs}s (progress saved)"),
                    },
                )));
            }
            let tick = remain.min(Duration::from_millis(200));
            match self.rx.recv_timeout(tick) {
                Ok(Ok(chunk)) => return Ok(Some(chunk)),
                Ok(Err(e)) => {
                    return Err(AttemptFailure::Transient(AppError::network(
                        match current_lang() {
                            Lang::Zh => format!("传输中断（已保留进度）：{e}"),
                            Lang::En => format!("Transfer interrupted (progress saved): {e}"),
                        },
                    )));
                }
                Err(RecvTimeoutError::Disconnected) => return Ok(None),
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }
}

/// 带多线程并发加速、断点续传与断流自动重连的大文件下载。阻塞执行，调用方应在独立线程中调用。
/// 通过 `download-progress` 事件汇报进度，结果由调用方转成 done / paused / error 事件。
pub fn run_download(app: &AppHandle, url: &str, dest: &Path) -> Result<u64, AppError> {
    let state: State<DownloadState> = app.state();
    let emit_progress = |p: DownloadProgress| {
        let _ = app.emit("download-progress", p);
    };
    let log_fn = |msg: &str| {
        crate::cmds::push_log(app, msg);
    };
    let hooks = DownloadHooks {
        state: &state,
        on_progress: &emit_progress,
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
    let client = reqwest::blocking::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        // 大文件下载必须禁用 reqwest 默认的总时长超时，改由下方 TimeoutReader 控制单次读取空闲超时（25s）
        .timeout(None)
        .build()
        .map_err(|e| AppError::network(e.to_string()))?;

    let mut consecutive_retries = 0u32;
    let mut total_retries = 0u32;
    let mut force_single = cfg.connections <= 1;

    loop {
        let before_bytes = resumed_bytes(dest);
        let attempt = if force_single {
            run_single_download_once(&client, url, dest, hooks)
        } else {
            match run_parallel_or_fallback(&client, url, dest, hooks, cfg) {
                ParallelOutcome::Done(bytes) => Ok(bytes),
                ParallelOutcome::FallbackSingle => {
                    (hooks.on_log)(
                        "[download] server/proxy does not support multi-range, falling back to single stream",
                    );
                    force_single = true;
                    // 清理未完成的多线程稀疏文件与检查点，改走单连接顺序流
                    let _ = fs::remove_file(segments_meta_path(dest));
                    let _ = fs::remove_file(dest.with_extension("part"));
                    run_single_download_once(&client, url, dest, hooks)
                }
                ParallelOutcome::VersionChanged => {
                    (hooks.on_log)(
                        "[download] remote ETag updated mid-download, restarting clean package fetch",
                    );
                    let _ = fs::remove_file(segments_meta_path(dest));
                    let _ = fs::remove_file(dest.with_extension("part"));
                    let _ = fs::remove_file(dest.with_extension("etag"));
                    continue;
                }
                ParallelOutcome::Failed(err) => Err(err),
            }
        };

        match attempt {
            Ok(bytes) => return Ok(bytes),
            Err(AttemptFailure::Terminal(err)) => return Err(err),
            Err(AttemptFailure::Transient(err)) => {
                if hooks.state.cancel.load(Ordering::SeqCst) {
                    return Err(if hooks.state.paused.load(Ordering::SeqCst) {
                        AppError::paused()
                    } else {
                        AppError::cancelled()
                    });
                }
                let after_bytes = resumed_bytes(dest);
                if after_bytes.saturating_sub(before_bytes) >= PROGRESS_RESET_BYTES {
                    consecutive_retries = 0;
                }
                if consecutive_retries >= MAX_CONSECUTIVE_RETRIES
                    || total_retries >= MAX_TOTAL_RETRIES
                {
                    return Err(err);
                }
                let delay_ms = 1500u64 << consecutive_retries.min(2);
                consecutive_retries += 1;
                total_retries += 1;
                (hooks.on_log)(&format!(
                    "[download] transient stall/error (auto-retry {}/{} in {}ms, saved {} bytes): {}",
                    consecutive_retries, MAX_CONSECUTIVE_RETRIES, delay_ms, after_bytes, err
                ));
                wait_backoff_or_cancel(hooks.state, Duration::from_millis(delay_ms))?;
            }
        }
    }
}

/* ---------------- 4 连接分段并发下载引擎 ---------------- */

enum ParallelOutcome {
    Done(u64),
    FallbackSingle,
    VersionChanged,
    Failed(AttemptFailure),
}

enum WorkerOutcome {
    Done,
    FallbackSingle,
    VersionChanged,
    Failed(AttemptFailure),
}

fn partition_range(start_offset: u64, total: u64, parts: usize) -> Vec<SegmentRecord> {
    let mut segs = Vec::new();
    if start_offset > 0 {
        segs.push(SegmentRecord {
            start: 0,
            cursor: start_offset,
            end: start_offset,
        });
    }
    let remain = total.saturating_sub(start_offset);
    if remain == 0 {
        return segs;
    }
    let n = (parts.max(1) as u64).min(remain);
    let base = remain / n;
    let mut cur = start_offset;
    for i in 0..n {
        let end = if i + 1 == n { total } else { cur + base };
        segs.push(SegmentRecord {
            start: cur,
            cursor: cur,
            end,
        });
        cur = end;
    }
    segs
}

fn save_segments_checkpoint(path: &Path, total: u64, etag: &str, segs: &[AtomicSegment]) {
    let records: Vec<SegmentRecord> = segs
        .iter()
        .map(|s| SegmentRecord {
            start: s.start,
            cursor: s.cursor.load(Ordering::Acquire),
            end: s.end,
        })
        .collect();
    let meta = SegmentsMeta {
        total,
        etag: etag.to_string(),
        segments: records,
    };
    if let Ok(json) = serde_json::to_vec(&meta) {
        let tmp = path.with_extension("segments.json.tmp");
        if fs::write(&tmp, &json).is_ok() {
            let _ = fs::rename(&tmp, path);
        } else {
            let _ = fs::write(path, &json);
        }
    }
}

fn run_parallel_or_fallback(
    client: &reqwest::blocking::Client,
    url: &str,
    dest: &Path,
    hooks: &DownloadHooks<'_>,
    cfg: ParallelConfig,
) -> ParallelOutcome {
    let head = match client.head(url).timeout(Duration::from_secs(15)).send() {
        Ok(r) if r.status().is_success() => r,
        _ => return ParallelOutcome::FallbackSingle,
    };

    let total = header_u64(&head, reqwest::header::CONTENT_LENGTH.as_str()).unwrap_or(0);
    if total < cfg.min_parallel_bytes {
        return ParallelOutcome::FallbackSingle;
    }
    let accept_ranges = head
        .headers()
        .get(reqwest::header::ACCEPT_RANGES)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if accept_ranges == "none" {
        return ParallelOutcome::FallbackSingle;
    }
    let Some(etag) = head
        .headers()
        .get(reqwest::header::ETAG)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
    else {
        return ParallelOutcome::FallbackSingle;
    };

    let part = dest.with_extension("part");
    let etag_file = dest.with_extension("etag");
    let meta_path = segments_meta_path(dest);
    let stored_etag = read_etag(&etag_file);
    let part_len = fs::metadata(&part).map(|m| m.len()).unwrap_or(0);

    // 1. 尝试恢复已有分段检查点，或无缝接管旧版顺序 .part，否则新建分段
    let initial_records: Vec<SegmentRecord> = if let Ok(raw) = fs::read_to_string(&meta_path) {
        match serde_json::from_str::<SegmentsMeta>(&raw) {
            Ok(meta) if part_len == total && meta.is_valid_for(total, &etag) => meta.segments,
            _ => {
                let _ = fs::remove_file(&meta_path);
                let _ = fs::remove_file(&part);
                partition_range(0, total, cfg.connections)
            }
        }
    } else if part_len > 0 && part_len < total && stored_etag.as_deref() == Some(etag.as_str()) {
        // 升级兼容：旧版顺序分片前 [0..part_len) 已完整，只需把剩余区间拆成 4 段并发
        partition_range(part_len, total, cfg.connections)
    } else if part_len == total && stored_etag.as_deref() == Some(etag.as_str()) {
        // 分片早已完整且 ETag 一致
        let _ = fs::remove_file(dest);
        return match fs::rename(&part, dest) {
            Ok(()) => ParallelOutcome::Done(total),
            Err(e) => ParallelOutcome::Failed(AttemptFailure::Terminal(AppError::new(
                "IO_ERROR",
                pick("文件整理失败", "Failed to finalize downloaded file"),
                e.to_string(),
            ))),
        };
    } else {
        let _ = fs::remove_file(&part);
        partition_range(0, total, cfg.connections)
    };

    let file = match OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(&part)
    {
        Ok(f) => f,
        Err(e) => {
            return ParallelOutcome::Failed(AttemptFailure::Terminal(AppError::new(
                "IO_ERROR",
                pick("无法创建下载文件", "Unable to create download file"),
                e.to_string(),
            )))
        }
    };
    if let Err(e) = file.set_len(total) {
        return ParallelOutcome::Failed(AttemptFailure::Terminal(AppError::new(
            "IO_ERROR",
            pick("无法预分配下载空间", "Unable to pre-allocate disk space"),
            e.to_string(),
        )));
    }
    let _ = fs::write(&etag_file, &etag);

    let segments: Vec<AtomicSegment> = initial_records
        .into_iter()
        .map(|r| AtomicSegment {
            start: r.start,
            cursor: AtomicU64::new(r.cursor),
            end: r.end,
        })
        .collect();
    save_segments_checkpoint(&meta_path, total, &etag, &segments);

    let initial_downloaded: u64 = segments
        .iter()
        .map(|s| s.cursor.load(Ordering::Relaxed).saturating_sub(s.start))
        .sum();
    let downloaded_total = AtomicU64::new(initial_downloaded);
    let abort_flag = AtomicBool::new(false);
    let progress_gate = Mutex::new(Instant::now() - Duration::from_secs(1));
    let checkpoint_gate = Mutex::new(Instant::now());

    let emit_now = |dl: u64| {
        let percent = if total > 0 {
            (dl as f64 / total as f64 * 100.0).min(100.0)
        } else {
            0.0
        };
        (hooks.on_progress)(DownloadProgress {
            downloaded: dl,
            total,
            percent,
        });
    };
    emit_now(initial_downloaded);

    let active_workers = segments
        .iter()
        .filter(|s| s.cursor.load(Ordering::Relaxed) < s.end)
        .count();
    if active_workers > 0 {
        (hooks.on_log)(&format!(
            "[download] parallel range mode: {} active workers, resumed {} / {} bytes",
            active_workers, initial_downloaded, total
        ));
    }

    let outcomes: Vec<WorkerOutcome> = std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(segments.len());
        for (idx, seg) in segments.iter().enumerate() {
            if seg.cursor.load(Ordering::Relaxed) >= seg.end {
                continue;
            }
            let file_ref = &file;
            let segments_ref = &segments;
            let meta_path_ref = &meta_path;
            let etag_ref = etag.as_str();
            let dl_ref = &downloaded_total;
            let abort_ref = &abort_flag;
            let prog_gate_ref = &progress_gate;
            let ckpt_gate_ref = &checkpoint_gate;

            handles.push(scope.spawn(move || {
                let res = download_segment_worker(
                    idx,
                    seg,
                    client,
                    url,
                    etag_ref,
                    total,
                    file_ref,
                    segments_ref,
                    meta_path_ref,
                    dl_ref,
                    abort_ref,
                    prog_gate_ref,
                    ckpt_gate_ref,
                    hooks,
                );
                if !matches!(res, WorkerOutcome::Done) {
                    abort_ref.store(true, Ordering::SeqCst);
                }
                res
            }));
        }
        handles
            .into_iter()
            .map(|h| {
                h.join().unwrap_or_else(|_| {
                    WorkerOutcome::Failed(AttemptFailure::Transient(AppError::network(
                        "download worker panicked",
                    )))
                })
            })
            .collect()
    });

    // 所有工作线程均已退出：先刷盘并保存最新分段检查点
    let _ = file.sync_data();
    save_segments_checkpoint(&meta_path, total, &etag, &segments);
    let final_dl = segments
        .iter()
        .map(|s| s.cursor.load(Ordering::Acquire).saturating_sub(s.start))
        .sum::<u64>();
    emit_now(final_dl);

    // 重要（Windows 文件锁）：必须在 rename / remove 之前释放文件句柄
    drop(file);

    for outcome in outcomes {
        match outcome {
            WorkerOutcome::Done => {}
            WorkerOutcome::FallbackSingle => return ParallelOutcome::FallbackSingle,
            WorkerOutcome::VersionChanged => return ParallelOutcome::VersionChanged,
            WorkerOutcome::Failed(err) => return ParallelOutcome::Failed(err),
        }
    }

    if final_dl != total
        || segments
            .iter()
            .any(|s| s.cursor.load(Ordering::Acquire) != s.end)
    {
        return ParallelOutcome::Failed(AttemptFailure::Transient(AppError::network(
            match current_lang() {
                Lang::Zh => format!("分段传输未完成（{final_dl} / {total} 字节，已保留进度）"),
                Lang::En => format!(
                    "Segmented download incomplete ({final_dl} / {total} bytes, progress saved)"
                ),
            },
        )));
    }

    let _ = fs::remove_file(&meta_path);
    let _ = fs::remove_file(dest);
    if let Err(e) = fs::rename(&part, dest) {
        return ParallelOutcome::Failed(AttemptFailure::Terminal(AppError::new(
            "IO_ERROR",
            pick("文件整理失败", "Failed to finalize downloaded file"),
            e.to_string(),
        )));
    }
    ParallelOutcome::Done(total)
}

#[allow(clippy::too_many_arguments)]
fn download_segment_worker(
    idx: usize,
    seg: &AtomicSegment,
    client: &reqwest::blocking::Client,
    url: &str,
    expected_etag: &str,
    total: u64,
    file: &File,
    all_segments: &[AtomicSegment],
    meta_path: &Path,
    downloaded_total: &AtomicU64,
    abort_flag: &AtomicBool,
    progress_gate: &Mutex<Instant>,
    checkpoint_gate: &Mutex<Instant>,
    hooks: &DownloadHooks<'_>,
) -> WorkerOutcome {
    let mut consecutive_retries = 0u32;

    loop {
        if abort_flag.load(Ordering::SeqCst) || hooks.state.cancel.load(Ordering::SeqCst) {
            return WorkerOutcome::Failed(AttemptFailure::Terminal(
                if hooks.state.paused.load(Ordering::SeqCst) {
                    AppError::paused()
                } else {
                    AppError::cancelled()
                },
            ));
        }

        let start_cursor = seg.cursor.load(Ordering::Acquire);
        if start_cursor >= seg.end {
            return WorkerOutcome::Done;
        }

        let step = download_segment_once(
            seg,
            client,
            url,
            expected_etag,
            total,
            file,
            all_segments,
            meta_path,
            downloaded_total,
            abort_flag,
            progress_gate,
            checkpoint_gate,
            hooks,
        );

        match step {
            WorkerOutcome::Done => return WorkerOutcome::Done,
            WorkerOutcome::FallbackSingle => return WorkerOutcome::FallbackSingle,
            WorkerOutcome::VersionChanged => return WorkerOutcome::VersionChanged,
            WorkerOutcome::Failed(AttemptFailure::Terminal(e)) => {
                return WorkerOutcome::Failed(AttemptFailure::Terminal(e));
            }
            WorkerOutcome::Failed(AttemptFailure::Transient(e)) => {
                if abort_flag.load(Ordering::SeqCst) || hooks.state.cancel.load(Ordering::SeqCst) {
                    return WorkerOutcome::Failed(AttemptFailure::Terminal(
                        if hooks.state.paused.load(Ordering::SeqCst) {
                            AppError::paused()
                        } else {
                            AppError::cancelled()
                        },
                    ));
                }
                let now_cursor = seg.cursor.load(Ordering::Acquire);
                if now_cursor.saturating_sub(start_cursor) >= PROGRESS_RESET_BYTES {
                    consecutive_retries = 0;
                }
                if consecutive_retries >= MAX_CONSECUTIVE_RETRIES {
                    return WorkerOutcome::Failed(AttemptFailure::Transient(e));
                }
                let delay_ms = 1500u64 << consecutive_retries.min(2);
                consecutive_retries += 1;
                (hooks.on_log)(&format!(
                    "[download] segment #{idx} retry {consecutive_retries}/{MAX_CONSECUTIVE_RETRIES} at offset {now_cursor}: {e}"
                ));
                if let Err(cancel_err) =
                    wait_backoff_or_cancel(hooks.state, Duration::from_millis(delay_ms))
                {
                    return WorkerOutcome::Failed(AttemptFailure::Terminal(cancel_err));
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn download_segment_once(
    seg: &AtomicSegment,
    client: &reqwest::blocking::Client,
    url: &str,
    expected_etag: &str,
    total: u64,
    file: &File,
    all_segments: &[AtomicSegment],
    meta_path: &Path,
    downloaded_total: &AtomicU64,
    abort_flag: &AtomicBool,
    progress_gate: &Mutex<Instant>,
    checkpoint_gate: &Mutex<Instant>,
    hooks: &DownloadHooks<'_>,
) -> WorkerOutcome {
    let mut cursor = seg.cursor.load(Ordering::Acquire);
    if cursor >= seg.end {
        return WorkerOutcome::Done;
    }

    let range_hdr = format!("bytes={}-{}", cursor, seg.end - 1);
    let resp = match client
        .get(url)
        .header(reqwest::header::RANGE, range_hdr)
        .header("If-Range", expected_etag)
        .send()
    {
        Ok(r) => r,
        Err(e) => {
            return WorkerOutcome::Failed(AttemptFailure::Transient(AppError::network(
                e.to_string(),
            )))
        }
    };

    let status = resp.status().as_u16();
    let resp_etag = resp
        .headers()
        .get(reqwest::header::ETAG)
        .and_then(|v| v.to_str().ok())
        .map(str::trim);

    if status == 200 {
        // If-Range 未命中说明云端版本已更新；若 ETag 仍相同则说明服务端/代理忽略了 Range 头
        return if resp_etag.is_some_and(|e| e != expected_etag) {
            WorkerOutcome::VersionChanged
        } else {
            WorkerOutcome::FallbackSingle
        };
    }
    if status == 412 || status == 416 {
        return WorkerOutcome::VersionChanged;
    }
    if status != 206 {
        let err = AppError::network(format!("HTTP {status}"));
        return WorkerOutcome::Failed(if is_retryable_http_status(status) {
            AttemptFailure::Transient(err)
        } else {
            AttemptFailure::Terminal(err)
        });
    }

    if resp_etag.is_some_and(|e| e != expected_etag) {
        return WorkerOutcome::VersionChanged;
    }
    if content_range_start(&resp) != Some(cursor) {
        return WorkerOutcome::FallbackSingle;
    }

    let reader = TimeoutReader::spawn(resp);
    loop {
        if abort_flag.load(Ordering::SeqCst) {
            return WorkerOutcome::Failed(AttemptFailure::Terminal(
                if hooks.state.paused.load(Ordering::SeqCst) {
                    AppError::paused()
                } else {
                    AppError::cancelled()
                },
            ));
        }
        let chunk = match reader.next_chunk(hooks.state, READ_STALL_TIMEOUT) {
            Ok(Some(c)) => c,
            Ok(None) => break,
            Err(fail) => return WorkerOutcome::Failed(fail),
        };
        let remain = seg.end.saturating_sub(cursor) as usize;
        if remain == 0 {
            break;
        }
        let slice = &chunk[..chunk.len().min(remain)];
        if let Err(e) = write_at(file, slice, cursor) {
            return WorkerOutcome::Failed(AttemptFailure::Terminal(AppError::new(
                "IO_ERROR",
                pick("文件写入失败", "Failed to write file"),
                e.to_string(),
            )));
        }
        let written = slice.len() as u64;
        cursor += written;
        seg.cursor.store(cursor, Ordering::Release);
        let dl = downloaded_total.fetch_add(written, Ordering::Relaxed) + written;

        if let Ok(mut last) = progress_gate.try_lock() {
            if last.elapsed() >= Duration::from_millis(200) {
                let percent = (dl as f64 / total as f64 * 100.0).min(100.0);
                (hooks.on_progress)(DownloadProgress {
                    downloaded: dl,
                    total,
                    percent,
                });
                *last = Instant::now();
            }
        }
        if let Ok(mut last_ckpt) = checkpoint_gate.try_lock() {
            if last_ckpt.elapsed() >= CHECKPOINT_INTERVAL {
                save_segments_checkpoint(meta_path, total, expected_etag, all_segments);
                *last_ckpt = Instant::now();
            }
        }
    }

    if cursor < seg.end {
        return WorkerOutcome::Failed(AttemptFailure::Transient(AppError::network(
            match current_lang() {
                Lang::Zh => format!("分段连接提前结束（{cursor} / {}）", seg.end),
                Lang::En => format!("Segment stream closed early ({cursor} / {})", seg.end),
            },
        )));
    }
    WorkerOutcome::Done
}

/* ---------------- 单连接流式续传回退引擎 ---------------- */

fn run_single_download_once(
    client: &reqwest::blocking::Client,
    url: &str,
    dest: &Path,
    hooks: &DownloadHooks<'_>,
) -> Result<u64, AttemptFailure> {
    let part = dest.with_extension("part");
    let etag_file = dest.with_extension("etag");
    let meta_path = segments_meta_path(dest);
    // 若残留有未完成的多线程稀疏文件，不能按文件末尾直接 append，必须清理后重下
    if meta_path.exists() {
        let _ = fs::remove_file(&meta_path);
        let _ = fs::remove_file(&part);
    }

    let mut downloaded: u64 = fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
    let stored_etag = read_etag(&etag_file);

    // 有分片但没有 ETag 记录：无法用 If-Range 保证新旧版本不被拼接，直接从头下载
    if downloaded > 0 && stored_etag.is_none() {
        let _ = fs::remove_file(&part);
        downloaded = 0;
    }

    let head = client
        .head(url)
        .timeout(Duration::from_secs(15))
        .send()
        .ok();
    let mut total: u64 = head
        .as_ref()
        .and_then(|r| header_u64(r, reqwest::header::CONTENT_LENGTH.as_str()))
        .unwrap_or(0);
    let head_etag: Option<String> = head
        .as_ref()
        .and_then(|r| r.headers().get(reqwest::header::ETAG))
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string());

    if total > 0 && downloaded >= total && head_etag.is_some() && head_etag == stored_etag {
        let _ = fs::remove_file(dest);
        fs::rename(&part, dest).map_err(|e| {
            AttemptFailure::Terminal(AppError::new(
                "IO_ERROR",
                pick("文件整理失败", "Failed to finalize downloaded file"),
                e.to_string(),
            ))
        })?;
        return Ok(total);
    }

    let mut req = client.get(url);
    let mut resume = false;
    if downloaded > 0 {
        req = req.header(reqwest::header::RANGE, format!("bytes={downloaded}-"));
        if let Some(ref etag) = stored_etag {
            req = req.header("If-Range", etag);
        }
        resume = true;
    }
    let mut resp = req
        .send()
        .map_err(|e| AttemptFailure::Transient(AppError::network(e.to_string())))?;
    let mut status = resp.status().as_u16();

    if status == 416 {
        let _ = fs::remove_file(&part);
        let _ = fs::remove_file(&etag_file);
        downloaded = 0;
        resume = false;
        resp = client
            .get(url)
            .send()
            .map_err(|e| AttemptFailure::Transient(AppError::network(e.to_string())))?;
        status = resp.status().as_u16();
    }

    if status == 206 {
        if total == 0 {
            total = content_range_total(&resp).unwrap_or(0);
        }
    } else if status == 200 {
        if resume {
            downloaded = 0;
            let _ = fs::remove_file(&part);
        }
        total = header_u64(&resp, reqwest::header::CONTENT_LENGTH.as_str()).unwrap_or(total);
        match resp
            .headers()
            .get(reqwest::header::ETAG)
            .and_then(|v| v.to_str().ok())
        {
            Some(etag) => {
                let _ = fs::write(&etag_file, etag);
            }
            None => {
                let _ = fs::remove_file(&etag_file);
            }
        }
    } else {
        let err = AppError::network(format!("HTTP {status}"));
        return Err(if is_retryable_http_status(status) {
            AttemptFailure::Transient(err)
        } else {
            AttemptFailure::Terminal(err)
        });
    }

    let mut file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(downloaded == 0)
        .append(downloaded > 0)
        .open(&part)
        .map_err(|e| {
            AttemptFailure::Terminal(AppError::new(
                "IO_ERROR",
                pick("无法写入下载文件", "Unable to write download file"),
                e.to_string(),
            ))
        })?;

    let mut last_emit = Instant::now();
    let emit = |dl: u64| {
        let percent = if total > 0 {
            (dl as f64 / total as f64 * 100.0).min(100.0)
        } else {
            0.0
        };
        (hooks.on_progress)(DownloadProgress {
            downloaded: dl,
            total,
            percent,
        });
    };
    emit(downloaded);

    let reader = TimeoutReader::spawn(resp);
    loop {
        let chunk = match reader.next_chunk(hooks.state, READ_STALL_TIMEOUT) {
            Ok(Some(c)) => c,
            Ok(None) => break,
            Err(fail) => {
                let _ = file.flush();
                return Err(fail);
            }
        };
        file.write_all(&chunk).map_err(|e| {
            AttemptFailure::Terminal(AppError::new(
                "IO_ERROR",
                pick("文件写入失败", "Failed to write file"),
                e.to_string(),
            ))
        })?;
        downloaded += chunk.len() as u64;
        if last_emit.elapsed() >= Duration::from_millis(250) {
            emit(downloaded);
            last_emit = Instant::now();
        }
    }
    emit(downloaded);
    file.flush().map_err(|e| {
        AttemptFailure::Terminal(AppError::new(
            "IO_ERROR",
            pick("文件写入失败", "Failed to write file"),
            e.to_string(),
        ))
    })?;
    drop(file);
    if total > 0 && downloaded < total {
        return Err(AttemptFailure::Transient(AppError::network(
            match current_lang() {
                Lang::Zh => format!("传输提前结束（{downloaded} / {total} 字节，已保留进度）"),
                Lang::En => {
                    format!("Transfer closed early ({downloaded} / {total} bytes, progress saved)")
                }
            },
        )));
    }
    let _ = fs::remove_file(dest);
    fs::rename(&part, dest).map_err(|e| {
        AttemptFailure::Terminal(AppError::new(
            "IO_ERROR",
            pick("文件整理失败", "Failed to finalize downloaded file"),
            e.to_string(),
        ))
    })?;
    Ok(downloaded)
}

/// 解析本机应下载的包地址与目标路径（按**原生**架构选包）。
pub fn resolve_target(app: &AppHandle) -> Result<(String, PathBuf), AppError> {
    let arch = crate::sys::native_arch();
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
mod tests {
    use super::*;
    use std::cmp::Ordering::*;
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;
    use std::sync::Arc;

    #[test]
    fn version_compare() {
        assert_eq!(
            cmp_versions("26.1007.2314.0", "1.2025.301.0"),
            Some(Greater)
        );
        assert_eq!(cmp_versions("1.2.0", "1.2.0.0"), Some(Equal));
        assert_eq!(cmp_versions("v1.5.0", "1.4.0"), Some(Greater));
        assert_eq!(cmp_versions("V1.4.0", "v1.4.0"), Some(Equal));
        assert_eq!(cmp_versions("1.2.3.4", "1.2.10.0"), Some(Less));
        assert_eq!(cmp_versions("1.x", "1.0"), None);
        assert_eq!(cmp_versions("v", "1.0.0"), None);
    }

    #[test]
    fn retryable_statuses_and_interruptible_backoff() {
        assert!(is_retryable_http_status(408));
        assert!(is_retryable_http_status(429));
        assert!(is_retryable_http_status(502));
        assert!(is_retryable_http_status(504));
        assert!(!is_retryable_http_status(403));
        assert!(!is_retryable_http_status(404));

        let st = DownloadState::default();
        assert!(wait_backoff_or_cancel(&st, Duration::from_millis(20)).is_ok());

        st.paused.store(true, Ordering::SeqCst);
        st.cancel.store(true, Ordering::SeqCst);
        let err = wait_backoff_or_cancel(&st, Duration::from_secs(5)).unwrap_err();
        assert_eq!(err.code, "PAUSED");
    }

    #[test]
    fn timeout_reader_detects_stall() {
        struct HangingReader;
        impl Read for HangingReader {
            fn read(&mut self, _buf: &mut [u8]) -> std::io::Result<usize> {
                std::thread::sleep(Duration::from_secs(5));
                Ok(0)
            }
        }
        let st = DownloadState::default();
        let reader = TimeoutReader::spawn(HangingReader);
        let res = reader.next_chunk(&st, Duration::from_millis(120));
        assert!(matches!(res, Err(AttemptFailure::Transient(_))));
    }

    #[test]
    fn partitions_and_validates_segments() {
        let segs = partition_range(100, 1100, 4);
        assert_eq!(segs.len(), 5);
        let meta = SegmentsMeta {
            total: 1100,
            etag: "\"v1\"".into(),
            segments: segs,
        };
        assert!(meta.is_valid_for(1100, "\"v1\""));
        assert!(!meta.is_valid_for(1100, "\"v2\""));
        assert_eq!(meta.downloaded_bytes(), 100);
    }

    fn handle_test_conn(stream: std::net::TcpStream, data: &[u8], support_range: bool) {
        let mut reader = BufReader::new(&stream);
        let mut req_line = String::new();
        if reader.read_line(&mut req_line).is_err() || req_line.is_empty() {
            return;
        }
        let is_head = req_line.starts_with("HEAD ");
        let mut range_hdr: Option<String> = None;
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                break;
            }
            if let Some((k, v)) = line.split_once(':') {
                if k.eq_ignore_ascii_case("range") {
                    range_hdr = Some(v.trim().to_string());
                }
            }
        }
        let mut out = &stream;
        let total = data.len();
        if is_head {
            let accept = if support_range { "bytes" } else { "none" };
            let hdr = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {total}\r\nETag: \"test-etag-1\"\r\nAccept-Ranges: {accept}\r\nConnection: close\r\n\r\n"
            );
            let _ = out.write_all(hdr.as_bytes());
            return;
        }
        let parsed_range = range_hdr
            .as_deref()
            .filter(|_| support_range)
            .and_then(|s| s.strip_prefix("bytes="))
            .and_then(|r| r.split_once('-'));
        if let Some((s_str, e_str)) = parsed_range {
            let start: usize = s_str.parse().unwrap_or(0);
            let end: usize = if e_str.is_empty() {
                total - 1
            } else {
                e_str.parse().unwrap_or(total - 1).min(total - 1)
            };
            let slice = &data[start..=end];
            let len = slice.len();
            let hdr = format!(
                "HTTP/1.1 206 Partial Content\r\nContent-Length: {len}\r\nContent-Range: bytes {start}-{end}/{total}\r\nETag: \"test-etag-1\"\r\nConnection: close\r\n\r\n"
            );
            let _ = out.write_all(hdr.as_bytes());
            let _ = out.write_all(slice);
            return;
        }
        let hdr = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {total}\r\nETag: \"test-etag-1\"\r\nConnection: close\r\n\r\n"
        );
        let _ = out.write_all(hdr.as_bytes());
        let _ = out.write_all(data);
    }

    fn spawn_test_server(data: Arc<Vec<u8>>, support_range: bool) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let data = Arc::clone(&data);
                std::thread::spawn(move || handle_test_conn(stream, &data, support_range));
            }
        });
        format!("http://{addr}/ChatGPT-x64.msix")
    }

    #[test]
    fn parallel_download_and_single_fallback_match_exact_bytes() {
        let payload: Arc<Vec<u8>> = Arc::new((0..300_000u32).map(|i| (i % 251) as u8).collect());
        let tmp = std::env::temp_dir().join(format!("chatgpt-dl-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();

        // 1. 4 连接分段并发下载校验字节完全一致
        let url_parallel = spawn_test_server(Arc::clone(&payload), true);
        let dest1 = tmp.join("parallel.msix");
        let st = DownloadState::default();
        let hooks = DownloadHooks {
            state: &st,
            on_progress: &|_| {},
            on_log: &|_| {},
        };
        let n1 = run_download_inner(
            &url_parallel,
            &dest1,
            &hooks,
            ParallelConfig {
                connections: 4,
                min_parallel_bytes: 64 * 1024,
            },
        )
        .unwrap();
        assert_eq!(n1, payload.len() as u64);
        assert_eq!(fs::read(&dest1).unwrap(), *payload);
        assert!(!segments_meta_path(&dest1).exists());

        // 2. 不支持 Range 的服务器自动无缝回退到单流下载并完整落盘
        let url_single = spawn_test_server(Arc::clone(&payload), false);
        let dest2 = tmp.join("fallback.msix");
        let n2 = run_download_inner(
            &url_single,
            &dest2,
            &hooks,
            ParallelConfig {
                connections: 4,
                min_parallel_bytes: 64 * 1024,
            },
        )
        .unwrap();
        assert_eq!(n2, payload.len() as u64);
        assert_eq!(fs::read(&dest2).unwrap(), *payload);

        let _ = fs::remove_dir_all(&tmp);
    }
}
