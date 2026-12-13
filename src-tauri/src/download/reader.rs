use super::*;
pub(super) struct TimeoutReader {
    rx: mpsc::Receiver<Result<Vec<u8>, std::io::Error>>,
}

impl TimeoutReader {
    pub(super) fn spawn<R: Read + Send + 'static>(mut reader: R) -> Self {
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
    pub(super) fn next_chunk(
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
                Ok(Ok(chunk)) => {
                    state.throttle(chunk.len())?;
                    return Ok(Some(chunk));
                }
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
