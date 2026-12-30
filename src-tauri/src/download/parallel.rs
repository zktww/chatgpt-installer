use super::*;
pub(super) enum ParallelOutcome {
    Done(u64),
    FallbackSingle,
    VersionChanged,
    Failed(AttemptFailure),
}

/// 单个分片工作线程在断流或瞬断时的独立原地重连上限（不打断其余正常流式线程）。
const MAX_SEGMENT_RETRIES: u32 = 3;
/// 单次分片尝试推进达到该字节数时重置该分片的本地重连计数。
const SEGMENT_PROGRESS_RESET_BYTES: u64 = 256 * 1024;

enum WorkerOutcome {
    Done,
    Aborted,
    FallbackSingle,
    VersionChanged,
    Failed(AttemptFailure),
}

fn cancelled_worker(state: &DownloadState) -> WorkerOutcome {
    let err = interrupted(state);
    WorkerOutcome::Failed(AttemptFailure::Terminal(err))
}

fn wait_segment_retry_or_abort(
    state: &DownloadState,
    abort_flag: &AtomicBool,
    delay: Duration,
) -> Result<(), WorkerOutcome> {
    let start = Instant::now();
    while start.elapsed() < delay {
        if state.cancel.load(Ordering::SeqCst) {
            return Err(cancelled_worker(state));
        }
        if abort_flag.load(Ordering::Acquire) {
            return Err(WorkerOutcome::Aborted);
        }
        let remain = delay.saturating_sub(start.elapsed());
        std::thread::sleep(remain.min(Duration::from_millis(50)));
    }
    if state.cancel.load(Ordering::SeqCst) {
        return Err(cancelled_worker(state));
    }
    if abort_flag.load(Ordering::Acquire) {
        return Err(WorkerOutcome::Aborted);
    }
    Ok(())
}

pub(super) fn partition_range(start_offset: u64, total: u64, parts: usize) -> Vec<SegmentRecord> {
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

fn save_segments_checkpoint(
    path: &Path,
    total: u64,
    etag: &str,
    segs: &[AtomicSegment],
) -> std::io::Result<()> {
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
    let mut tmp = tempfile::NamedTempFile::new_in(path.parent().unwrap_or(Path::new(".")))?;
    serde_json::to_writer(&mut tmp, &meta)?;
    tmp.persist(path)?;
    Ok(())
}

// On Windows even a shared reader can prevent atomic replacement. Never
// shrink the old file until the new map is in place. Undo any extension
// if the old map must stay in use, including legacy sequential prefixes.
fn prepare_partial_file(
    file: &File,
    meta_path: &Path,
    total: u64,
    etag: &str,
    segments: &[AtomicSegment],
) -> Result<(), AttemptFailure> {
    let previous_len = file.metadata().map_err(io_failure)?.len();
    if total > previous_len {
        file.set_len(total).map_err(|e| {
            AttemptFailure::Terminal(AppError::new(
                "IO_ERROR",
                pick("无法预分配下载空间", "Unable to pre-allocate disk space"),
                e.to_string(),
            ))
        })?;
    }
    if let Err(e) = save_segments_checkpoint(meta_path, total, etag, segments) {
        if total > previous_len {
            file.set_len(previous_len).map_err(io_failure)?;
        }
        return Err(io_failure(e));
    }
    if total < previous_len {
        file.set_len(total).map_err(io_failure)?;
    }
    Ok(())
}

struct ParallelProbe {
    total: u64,
    checkpoint_tag: String,
    wire_etag: Option<String>,
}

fn probe_parallel_target(
    client: &reqwest::Client,
    target: ActiveTarget<'_>,
    cfg: ParallelConfig,
    state: &DownloadState,
    retry_probe: impl Fn() -> bool,
) -> Result<ParallelProbe, ParallelOutcome> {
    match target {
        ActiveTarget::OpenAi { url, .. } => {
            let result = interruptible(crate::cdn::probe(url, false), state, None)
                .map_err(|err| ParallelOutcome::Failed(AttemptFailure::Terminal(err)))?;
            let head = match result {
                Ok(head)
                    if head.success() && head.ranges && head.length >= cfg.min_parallel_bytes =>
                {
                    head
                }
                Err(err) if retry_probe() => {
                    return Err(ParallelOutcome::Failed(AttemptFailure::Transient(err)))
                }
                Ok(head)
                    if !head.head_unsupported()
                        && is_retryable_http_status(head.status)
                        && retry_probe() =>
                {
                    return Err(ParallelOutcome::Failed(AttemptFailure::Transient(
                        AppError::network(format!("HEAD HTTP {}", head.status)),
                    )))
                }
                _ => return Err(ParallelOutcome::FallbackSingle),
            };
            let Some(etag) = head.etag.filter(|v| !v.starts_with("W/")) else {
                return Err(ParallelOutcome::FallbackSingle);
            };
            let checkpoint_tag = target.openai_checkpoint_tag(&etag);
            Ok(ParallelProbe {
                total: head.length,
                checkpoint_tag,
                wire_etag: Some(etag),
            })
        }
        ActiveTarget::Store { plan } => {
            if plan.size < cfg.min_parallel_bytes {
                return Err(ParallelOutcome::FallbackSingle);
            }
            let probe = client
                .get(&plan.url)
                .header(reqwest::header::RANGE, "bytes=0-0");
            let resp = match watched(probe.send(), state, None, Duration::from_secs(15)) {
                Ok(r) => r,
                Err(AttemptFailure::Transient(_)) if !retry_probe() => {
                    return Err(ParallelOutcome::FallbackSingle)
                }
                Err(err) => return Err(ParallelOutcome::Failed(err)),
            };
            let status = resp.status().as_u16();
            if matches!(status, 401 | 403) {
                return Err(ParallelOutcome::Failed(AttemptFailure::AuthExpired(
                    AppError::network(format!("Store probe HTTP {status}")),
                )));
            }
            if status == 206 {
                match content_range_total(&resp, 0) {
                    Some(total) if total == plan.size => {
                        let wire_etag = resp
                            .headers()
                            .get(reqwest::header::ETAG)
                            .and_then(|v| v.to_str().ok())
                            .map(str::trim)
                            .filter(|v| !v.is_empty() && !v.starts_with("W/"))
                            .map(str::to_owned);
                        return Ok(ParallelProbe {
                            total: plan.size,
                            checkpoint_tag: plan.checkpoint_prefix(),
                            wire_etag,
                        });
                    }
                    Some(other) => {
                        return Err(ParallelOutcome::Failed(AttemptFailure::Terminal(
                            AppError::new(
                                "STORE_BAD_SIZE",
                                pick(
                                    "微软分发文件大小与目录不一致",
                                    "Microsoft Store delivery size mismatch",
                                ),
                                format!("expected {}, got {other}", plan.size),
                            ),
                        )));
                    }
                    None => return Err(ParallelOutcome::FallbackSingle),
                }
            }
            if is_retryable_http_status(status) && retry_probe() {
                return Err(ParallelOutcome::Failed(AttemptFailure::Transient(
                    AppError::network(format!("Store probe HTTP {status}")),
                )));
            }
            Err(ParallelOutcome::FallbackSingle)
        }
    }
}

pub(super) fn plan_parallel_layout(total: u64, max_connections: usize) -> (usize, usize) {
    let lanes = max_connections.min(total.div_ceil(64 * 1024 * 1024).clamp(2, 8) as usize);
    let parts = (total.div_ceil(8 * 1024 * 1024) as usize).clamp(max_connections, 128);
    (lanes, parts)
}

pub(super) fn run_parallel_or_fallback(
    client: &reqwest::Client,
    target: ActiveTarget<'_>,
    dest: &Path,
    attempt: &Attempt<'_>,
    cfg: ParallelConfig,
) -> ParallelOutcome {
    let hooks = attempt.hooks;
    let meta_path = segments_meta_path(dest);
    // A temporary probe failure says nothing about range support. Retry the
    // checkpoint first, but still allow GET-only hosts on the last attempt.
    let has_progress = attempt.before > 0 && attempt.consecutive < MAX_CONSECUTIVE_RETRIES;
    let retry_probe = || has_progress && meta_path.is_file();
    let ParallelProbe {
        total,
        checkpoint_tag: etag,
        wire_etag,
    } = match probe_parallel_target(client, target, cfg, hooks.state, retry_probe) {
        Ok(p) => p,
        Err(outcome) => return outcome,
    };
    // Queue 8 MiB ranges across up to 8 independent HTTP/1.1 TCP connections so a slow
    // cold-cache edge slice cannot stall the tail of an 800 MiB package.
    let (lanes, parts) = plan_parallel_layout(total, cfg.connections);
    let part = dest.with_extension("part");
    let etag_file = dest.with_extension("part.etag");
    let saved = match checkpoint(dest) {
        Ok(saved) => saved,
        Err(error) => return ParallelOutcome::Failed(AttemptFailure::Terminal(error)),
    };
    let tag_matches = saved.tag.as_deref() == Some(etag.as_str());
    let initial_records = match saved.segments {
        Some(records) if tag_matches && saved.file_len == total => records,
        None if tag_matches && saved.bytes < total => partition_range(saved.bytes, total, parts),
        _ => partition_range(0, total, parts),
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
    let segments: Vec<AtomicSegment> = initial_records
        .into_iter()
        .map(|r| AtomicSegment {
            start: r.start,
            cursor: AtomicU64::new(r.cursor),
            end: r.end,
        })
        .collect();
    let validator = match open_part_tag(&etag_file) {
        Ok(file) => file,
        Err(err) => return ParallelOutcome::Failed(err),
    };
    if let Err(err) = prepare_partial_file(&file, &meta_path, total, &etag, &segments) {
        return ParallelOutcome::Failed(err);
    }
    if let Err(err) = save_part_tag(validator, etag.as_bytes()) {
        return ParallelOutcome::Failed(err);
    }

    let initial_downloaded: u64 = segments
        .iter()
        .map(|s| s.cursor.load(Ordering::Relaxed).saturating_sub(s.start))
        .sum();
    if attempt.before > 0 && initial_downloaded == 0 {
        attempt.report(DownloadPhase::Restarting, 0, 0);
    }
    let downloaded_total = AtomicU64::new(initial_downloaded);
    let abort_flag = AtomicBool::new(false);
    let progress_gate = Mutex::new(Instant::now() - Duration::from_secs(1));
    let checkpoint_gate = Mutex::new(Instant::now());

    let source_id = Some(target.source_id());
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
            source: source_id,
        });
    };
    emit_now(initial_downloaded);

    let active_workers = lanes.min(
        segments
            .iter()
            .filter(|s| s.cursor.load(Ordering::Relaxed) < s.end)
            .count(),
    );
    if active_workers > 0 {
        (hooks.on_log)(&format!(
            "[download] parallel range mode: {} active workers, resumed {} / {} bytes",
            active_workers, initial_downloaded, total
        ));
    }

    let next = AtomicUsize::new(0);
    let worker = || {
        loop {
            if abort_flag.load(Ordering::Acquire) {
                return WorkerOutcome::Aborted;
            }
            if hooks.state.cancel.load(Ordering::SeqCst) {
                return cancelled_worker(hooks.state);
            }
            let idx = next.fetch_add(1, Ordering::Relaxed);
            let Some(seg) = segments.get(idx) else {
                return WorkerOutcome::Done;
            };
            if seg.cursor.load(Ordering::Acquire) >= seg.end {
                continue;
            }
            let mut local_retries = 0u32;
            loop {
                let before_seg = seg.cursor.load(Ordering::Acquire);
                if before_seg >= seg.end {
                    break;
                }
                let result = download_segment_once(
                    seg,
                    client,
                    target,
                    &etag,
                    wire_etag.as_deref(),
                    total,
                    &file,
                    &segments,
                    &meta_path,
                    &downloaded_total,
                    &abort_flag,
                    &progress_gate,
                    &checkpoint_gate,
                    attempt,
                );
                if matches!(result, WorkerOutcome::Done) {
                    break;
                }
                if hooks.state.cancel.load(Ordering::SeqCst) {
                    abort_flag.store(true, Ordering::Release);
                    return cancelled_worker(hooks.state);
                }
                if abort_flag.load(Ordering::Acquire) {
                    return WorkerOutcome::Aborted;
                }
                let WorkerOutcome::Failed(AttemptFailure::Transient(err)) = result else {
                    // Only the first failed worker owns the error. Siblings exiting early
                    // must never turn a retry/fallback into a user cancellation.
                    return if abort_flag.swap(true, Ordering::AcqRel) {
                        WorkerOutcome::Aborted
                    } else {
                        result
                    };
                };
                let after_seg = seg.cursor.load(Ordering::Acquire);
                if let Ok(mut last_ckpt) = checkpoint_gate.try_lock() {
                    if after_seg > before_seg {
                        let _ = save_segments_checkpoint(&meta_path, total, &etag, &segments);
                        *last_ckpt = Instant::now();
                    }
                }
                if after_seg.saturating_sub(before_seg) >= SEGMENT_PROGRESS_RESET_BYTES {
                    local_retries = 0;
                }
                local_retries += 1;
                if local_retries > MAX_SEGMENT_RETRIES {
                    let failed = WorkerOutcome::Failed(AttemptFailure::Transient(err));
                    return if abort_flag.swap(true, Ordering::AcqRel) {
                        WorkerOutcome::Aborted
                    } else {
                        failed
                    };
                }
                let delay_ms = if cfg!(test) {
                    20u64 << (local_retries - 1).min(2)
                } else {
                    1000u64 << (local_retries - 1).min(2)
                };
                (hooks.on_log)(&format!(
                    "[download] segment {} retry {}/{MAX_SEGMENT_RETRIES} in {}ms ({} / {} bytes): {}",
                    idx, local_retries, delay_ms, after_seg, seg.end, err
                ));
                let delay = Duration::from_millis(delay_ms);
                let wait = wait_segment_retry_or_abort(hooks.state, &abort_flag, delay);
                if let Err(aborted) = wait {
                    return aborted;
                }
            }
        }
    };
    let outcomes: Vec<_> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..active_workers).map(|_| scope.spawn(worker)).collect();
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
    if let Err(e) = file
        .sync_data()
        .and_then(|_| save_segments_checkpoint(&meta_path, total, &etag, &segments))
    {
        return ParallelOutcome::Failed(io_failure(e));
    }
    let final_dl = segments
        .iter()
        .map(|s| s.cursor.load(Ordering::Acquire).saturating_sub(s.start))
        .sum::<u64>();
    emit_now(final_dl);

    // 重要（Windows 文件锁）：必须在 rename / remove 之前释放文件句柄
    drop(file);

    if hooks.state.cancel.load(Ordering::SeqCst) {
        return ParallelOutcome::Failed(AttemptFailure::Terminal(interrupted(hooks.state)));
    }
    for outcome in outcomes {
        match outcome {
            WorkerOutcome::Done | WorkerOutcome::Aborted => {}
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

    match finalize(dest, target.store_plan()) {
        Ok(()) => ParallelOutcome::Done(total),
        Err(e) => ParallelOutcome::Failed(e),
    }
}

#[allow(clippy::too_many_arguments)]
fn download_segment_once(
    seg: &AtomicSegment,
    client: &reqwest::Client,
    target: ActiveTarget<'_>,
    checkpoint_tag: &str,
    wire_etag: Option<&str>,
    total: u64,
    file: &File,
    all_segments: &[AtomicSegment],
    meta_path: &Path,
    downloaded_total: &AtomicU64,
    abort_flag: &AtomicBool,
    progress_gate: &Mutex<Instant>,
    checkpoint_gate: &Mutex<Instant>,
    attempt: &Attempt<'_>,
) -> WorkerOutcome {
    let hooks = attempt.hooks;
    let mut cursor = seg.cursor.load(Ordering::Acquire);
    if cursor >= seg.end {
        return WorkerOutcome::Done;
    }

    let range_hdr = format!("bytes={}-{}", cursor, seg.end - 1);
    let mut req = client
        .get(target.url())
        .header(reqwest::header::RANGE, range_hdr);
    if let Some(etag) = wire_etag {
        req = req.header("If-Range", etag);
    }
    let mut resp = match watched(
        req.send(),
        hooks.state,
        Some(abort_flag),
        READ_STALL_TIMEOUT,
    ) {
        Ok(r) => r,
        Err(err) => return WorkerOutcome::Failed(err),
    };

    let status = resp.status().as_u16();
    if target.is_store() && matches!(status, 401 | 403) {
        return WorkerOutcome::Failed(AttemptFailure::AuthExpired(AppError::network(format!(
            "Store HTTP {status}"
        ))));
    }
    let resp_etag = resp
        .headers()
        .get(reqwest::header::ETAG)
        .and_then(|v| v.to_str().ok())
        .map(str::trim);

    if status == 200 {
        // If-Range 未命中说明云端版本已更新；若 ETag 仍相同则说明服务端/代理忽略了 Range 头
        return if wire_etag
            .zip(resp_etag)
            .is_some_and(|(exp, got)| exp != got)
        {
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

    if wire_etag
        .zip(resp_etag)
        .is_some_and(|(exp, got)| exp != got)
    {
        return WorkerOutcome::VersionChanged;
    }
    if content_range_total(&resp, cursor) != Some(total) {
        return WorkerOutcome::FallbackSingle;
    }

    loop {
        let chunk = match next_chunk(&mut resp, hooks.state, Some(abort_flag), READ_STALL_TIMEOUT) {
            Ok(Some(c)) => c,
            Ok(None) => break,
            Err(fail) => return WorkerOutcome::Failed(fail),
        };
        let remain = seg.end.saturating_sub(cursor) as usize;
        if remain == 0 {
            break;
        }
        if chunk.len() > remain {
            return WorkerOutcome::FallbackSingle;
        }
        let slice = &chunk[..];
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
        attempt.wrote_bytes(dl);

        if let Ok(mut last) = progress_gate.try_lock() {
            if last.elapsed() >= Duration::from_millis(200) {
                let percent = (dl as f64 / total as f64 * 100.0).min(100.0);
                (hooks.on_progress)(DownloadProgress {
                    downloaded: dl,
                    total,
                    percent,
                    source: Some(target.source_id()),
                });
                *last = Instant::now();
            }
        }
        if let Ok(mut last_ckpt) = checkpoint_gate.try_lock() {
            if last_ckpt.elapsed() >= CHECKPOINT_INTERVAL {
                let _ = save_segments_checkpoint(meta_path, total, checkpoint_tag, all_segments);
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
