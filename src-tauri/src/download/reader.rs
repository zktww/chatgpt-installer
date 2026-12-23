use super::*;
use std::future::Future;

// Poll the same request across ticks. Dropping the future cancels the pending
// operation, so a stalled peer cannot leave a blocked reader behind on retry.
pub(super) fn interruptible<T>(
    operation: impl Future<Output = T>,
    state: &DownloadState,
    abort: Option<&AtomicBool>,
) -> Result<T, AppError> {
    tauri::async_runtime::block_on(async {
        let mut pending = std::pin::pin!(operation);
        loop {
            if state.cancel.load(Ordering::SeqCst)
                || abort.is_some_and(|flag| flag.load(Ordering::Acquire))
            {
                return Err(interrupted(state));
            }
            if let Ok(result) =
                tokio::time::timeout(Duration::from_millis(200), pending.as_mut()).await
            {
                return Ok(result);
            }
        }
    })
}

pub(super) fn watched<T>(
    operation: impl Future<Output = reqwest::Result<T>>,
    state: &DownloadState,
    abort: Option<&AtomicBool>,
    stall_timeout: Duration,
) -> Result<T, AttemptFailure> {
    let timed = async { tokio::time::timeout(stall_timeout, operation).await };
    match interruptible(timed, state, abort).map_err(AttemptFailure::Terminal)? {
        Ok(result) => result
            .map_err(|e| AttemptFailure::Transient(AppError::network(e.without_url().to_string()))),
        Err(_) => {
            let secs = stall_timeout.as_secs();
            Err(AttemptFailure::Transient(AppError::network(
                match current_lang() {
                    Lang::Zh => format!("连接超过 {secs} 秒无数据响应（已保留进度）"),
                    Lang::En => format!("Connection stalled for {secs}s (progress saved)"),
                },
            )))
        }
    }
}

pub(super) fn next_chunk(
    response: &mut reqwest::Response,
    state: &DownloadState,
    abort: Option<&AtomicBool>,
    stall_timeout: Duration,
) -> Result<Option<bytes::Bytes>, AttemptFailure> {
    let chunk = watched(response.chunk(), state, abort, stall_timeout)?;
    if let Some(bytes) = &chunk {
        state.throttle(bytes.len())?;
    }
    Ok(chunk)
}
