use super::*;
pub(super) fn run_single_download_once(
    client: &reqwest::blocking::Client,
    url: &str,
    dest: &Path,
    attempt: &Attempt<'_>,
    fallback: bool,
) -> Result<u64, AttemptFailure> {
    let hooks = attempt.hooks;
    let part = dest.with_extension("part");
    let etag_file = dest.with_extension("part.etag");
    let meta_path = segments_meta_path(dest);
    let stored_etag = part_etag(dest).filter(|v| !v.starts_with("W/"));
    let mut downloaded = fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
    if meta_path.exists() {
        let prefix = fs::read(&meta_path)
            .ok()
            .and_then(|raw| serde_json::from_slice::<SegmentsMeta>(&raw).ok())
            .filter(|m| m.is_valid_for(downloaded, stored_etag.as_deref().unwrap_or("")))
            .map_or(0, |m| m.contiguous_prefix());
        if downloaded > 0 {
            OpenOptions::new()
                .write(true)
                .open(&part)
                .and_then(|f| f.set_len(prefix))
                .map_err(io_failure)?;
        }
        fs::remove_file(&meta_path).map_err(io_failure)?;
        downloaded = prefix;
    }
    if stored_etag.is_none() {
        downloaded = 0;
    }
    // A sparse file can resume only from its contiguous prefix. Never report its
    // pre-allocated file length as saved progress when changing transport.
    if downloaded == 0 && attempt.before > 0 {
        attempt.report(DownloadPhase::Restarting, 0, 0);
    } else if fallback {
        attempt.report(DownloadPhase::Fallback, 0, downloaded);
    }
    if hooks.state.cancel.load(Ordering::SeqCst) {
        return Err(AttemptFailure::Terminal(interrupted(hooks.state)));
    }
    let total: u64;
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

    if resume && matches!(status, 412 | 416) {
        let _ = fs::remove_file(&part);
        let _ = fs::remove_file(&etag_file);
        downloaded = 0;
        resume = false;
        attempt.report(DownloadPhase::Restarting, 0, 0);
        if hooks.state.cancel.load(Ordering::SeqCst) {
            return Err(AttemptFailure::Terminal(interrupted(hooks.state)));
        }
        resp = client
            .get(url)
            .send()
            .map_err(|e| AttemptFailure::Transient(AppError::network(e.to_string())))?;
        status = resp.status().as_u16();
    }

    if status == 206 {
        let etag = resp
            .headers()
            .get(reqwest::header::ETAG)
            .and_then(|v| v.to_str().ok());
        total = content_range_total(&resp).unwrap_or(0);
        if !resume
            || total <= downloaded
            || content_range_start(&resp) != Some(downloaded)
            || etag.is_some_and(|v| Some(v) != stored_etag.as_deref())
        {
            let _ = fs::remove_file(&part);
            let _ = fs::remove_file(&etag_file);
            crate::cdn::invalidate(url);
            return Err(AttemptFailure::Restart(AppError::network(pick(
                "下载续传响应与已保存的数据不一致",
                "Invalid resume response",
            ))));
        }
    } else if status == 200 {
        if resume {
            downloaded = 0;
            let _ = fs::remove_file(&part);
            attempt.report(DownloadPhase::Restarting, 0, 0);
        }
        total = header_u64(&resp, reqwest::header::CONTENT_LENGTH.as_str()).unwrap_or(0);
        if !dest.exists() {
            let _ = fs::remove_file(dest.with_extension("etag"));
        }
        match resp
            .headers()
            .get(reqwest::header::ETAG)
            .and_then(|v| v.to_str().ok())
        {
            Some(etag) => {
                fs::write(&etag_file, etag).map_err(io_failure)?;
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
        attempt.wrote_bytes(downloaded);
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
    finalize(dest)?;
    Ok(downloaded)
}
