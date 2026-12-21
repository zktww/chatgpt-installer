use super::*;
use std::io::{Seek, SeekFrom};

pub(super) fn run_single_download_once(
    client: &reqwest::blocking::Client,
    target: ActiveTarget<'_>,
    dest: &Path,
    attempt: &Attempt<'_>,
    fallback: bool,
) -> Result<u64, AttemptFailure> {
    let hooks = attempt.hooks;
    let part = dest.with_extension("part");
    let etag_file = dest.with_extension("part.etag");
    let meta_path = segments_meta_path(dest);
    let stored_etag = part_etag(dest).filter(|v| !v.starts_with("W/"));
    let part_len = fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
    let sparse = meta_path.try_exists().map_err(io_failure)?;
    // Plan a sequential resume without truncating data beyond the first gap.
    let mut downloaded = if let Some(plan) = target.store_plan() {
        let expected_tag = plan.checkpoint_prefix();
        if stored_etag.as_deref() != Some(expected_tag.as_str()) {
            0
        } else if sparse {
            serde_json::from_slice::<SegmentsMeta>(&fs::read(&meta_path).map_err(io_failure)?)
                .ok()
                .filter(|m| m.is_valid_for(part_len, &expected_tag))
                .map_or(0, |m| m.contiguous_prefix())
        } else if part_len < plan.size {
            part_len
        } else {
            0
        }
    } else if stored_etag.is_none() {
        0
    } else if sparse {
        serde_json::from_slice::<SegmentsMeta>(&fs::read(&meta_path).map_err(io_failure)?)
            .ok()
            .filter(|m| m.is_valid_for(part_len, stored_etag.as_deref().unwrap_or("")))
            .map_or(0, |m| m.contiguous_prefix())
    } else {
        part_len
    };
    if hooks.state.cancel.load(Ordering::SeqCst) {
        return Err(AttemptFailure::Terminal(interrupted(hooks.state)));
    }
    let mut req = client.get(target.url());
    if downloaded > 0 {
        req = req.header(reqwest::header::RANGE, format!("bytes={downloaded}-"));
        if let Some(etag) = stored_etag.as_deref().filter(|_| !target.is_store()) {
            req = req.header("If-Range", etag);
        }
    }
    let mut resp = req
        .send()
        .map_err(|e| AttemptFailure::Transient(AppError::network(e.to_string())))?;
    let status = resp.status().as_u16();
    if target.is_store() && matches!(status, 401 | 403) {
        return Err(AttemptFailure::AuthExpired(AppError::network(format!(
            "Store HTTP {status}"
        ))));
    }
    let range_total = content_range_total(&resp, downloaded).filter(|&total| {
        (!sparse || total == part_len)
            && match target.store_plan() {
                Some(plan) => total == plan.size,
                None => resp
                    .headers()
                    .get(reqwest::header::ETAG)
                    .is_none_or(|v| v.to_str().ok() == stored_etag.as_deref()),
            }
    });
    if downloaded > 0 && (matches!(status, 412 | 416) || (status == 206 && range_total.is_none())) {
        // Try one full response. A rejected range followed by an outage must
        // leave both the checkpoint and its validator available for a retry.
        target.invalidate();
        if hooks.state.cancel.load(Ordering::SeqCst) {
            return Err(AttemptFailure::Terminal(interrupted(hooks.state)));
        }
        drop(resp);
        downloaded = 0;
        resp = client
            .get(target.url())
            .send()
            .map_err(|e| AttemptFailure::Transient(AppError::network(e.to_string())))?;
    }

    let status = resp.status().as_u16();
    if target.is_store() && matches!(status, 401 | 403) {
        return Err(AttemptFailure::AuthExpired(AppError::network(format!(
            "Store HTTP {status}"
        ))));
    }
    let total = if status == 206 && downloaded > 0 {
        range_total.unwrap_or(0)
    } else if status == 200 {
        downloaded = 0;
        let hdr_len = header_u64(&resp, reqwest::header::CONTENT_LENGTH.as_str()).unwrap_or(0);
        if let Some(plan) = target.store_plan() {
            if hdr_len > 0 && hdr_len != plan.size {
                return Err(AttemptFailure::Terminal(AppError::new(
                    "STORE_BAD_SIZE",
                    pick(
                        "微软分发文件大小与目录不一致",
                        "Microsoft Store delivery size mismatch",
                    ),
                    format!("expected {}, got {hdr_len}", plan.size),
                )));
            }
            plan.size
        } else {
            hdr_len
        }
    } else {
        let err = AppError::network(format!("HTTP {status}"));
        return Err(if is_retryable_http_status(status) {
            AttemptFailure::Transient(err)
        } else {
            AttemptFailure::Terminal(err)
        });
    };

    let response_etag = resp.headers().get(reqwest::header::ETAG).cloned();
    let reader = TimeoutReader::spawn(resp);
    // Even a 200/206 response can stall or close immediately after headers.
    let mut chunk = reader
        .next_chunk(hooks.state, READ_STALL_TIMEOUT)?
        .filter(|bytes| total == 0 || bytes.len() as u64 <= total - downloaded)
        .ok_or_else(|| {
            AttemptFailure::Transient(AppError::network(pick(
                "下载响应为空或超出请求范围",
                "Empty or oversized download response",
            )))
        })?;
    if downloaded == 0 && attempt.before > 0 {
        attempt.report(DownloadPhase::Restarting, 0, 0);
    } else if fallback {
        attempt.report(DownloadPhase::Fallback, 0, downloaded);
    }
    if hooks.state.cancel.load(Ordering::SeqCst) {
        return Err(AttemptFailure::Terminal(interrupted(hooks.state)));
    }
    let mut file = OpenOptions::new()
        .create(downloaded == 0)
        .write(true)
        .truncate(downloaded == 0)
        .open(&part)
        .map_err(|e| {
            AttemptFailure::Terminal(AppError::new(
                "IO_ERROR",
                pick("无法写入下载文件", "Unable to write download file"),
                e.to_string(),
            ))
        })?;
    if downloaded > 0 {
        if sparse {
            file.set_len(downloaded).map_err(io_failure)?;
        }
        file.seek(SeekFrom::Start(downloaded)).map_err(io_failure)?;
    }
    if sparse {
        fs::remove_file(&meta_path).map_err(io_failure)?;
    }
    if downloaded == 0 {
        if !dest.exists() {
            let _ = fs::remove_file(dest.with_extension("etag"));
        }
        if let Some(plan) = target.store_plan() {
            fs::write(&etag_file, plan.checkpoint_prefix()).map_err(io_failure)?;
        } else {
            match response_etag {
                Some(etag) => fs::write(&etag_file, etag.as_bytes()).map_err(io_failure)?,
                None if etag_file.exists() => fs::remove_file(&etag_file).map_err(io_failure)?,
                None => {}
            }
        }
    }

    let source_id = Some(target.source_id());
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
            source: source_id,
        });
    };
    emit(downloaded);

    loop {
        file.write_all(&chunk).map_err(|e| {
            AttemptFailure::Terminal(AppError::new(
                "IO_ERROR",
                pick("文件写入失败", "Failed to write file"),
                e.to_string(),
            ))
        })?;
        downloaded += chunk.len() as u64;
        attempt.wrote_bytes(downloaded);
        if last_emit.elapsed() >= Duration::from_millis(250) {
            emit(downloaded);
            last_emit = Instant::now();
        }
        let Some(next) = reader.next_chunk(hooks.state, READ_STALL_TIMEOUT)? else {
            break;
        };
        chunk = next;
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
    if downloaded == 0 || (total > 0 && downloaded != total) {
        return Err(AttemptFailure::Transient(AppError::network(
            match current_lang() {
                Lang::Zh => format!("传输提前结束（{downloaded} / {total} 字节，已保留进度）"),
                Lang::En => {
                    format!("Transfer closed early ({downloaded} / {total} bytes, progress saved)")
                }
            },
        )));
    }
    finalize(dest, target.store_plan())?;
    Ok(downloaded)
}
