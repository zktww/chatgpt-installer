//! A single download lease and cache policy for the GUI, CLI and scheduled updates.
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use tauri::{AppHandle, Manager};

use crate::cmds::push_log;
use crate::download::{self, DownloadInfo, DownloadState};
use crate::errors::AppError;

pub struct Transfer {
    app: AppHandle,
    url: String,
    dest: PathBuf,
    cached: Option<u64>,
}

impl Drop for Transfer {
    fn drop(&mut self) {
        self.app
            .state::<DownloadState>()
            .running
            .store(false, Ordering::SeqCst);
    }
}

impl Transfer {
    pub fn prepare(app: &AppHandle) -> Result<Self, AppError> {
        Self::for_arch(app, crate::sys::native_arch())
    }

    pub fn for_arch(app: &AppHandle, arch: &str) -> Result<Self, AppError> {
        let (url, dest) = download::target_for(app, arch)?;
        let state = app.state::<DownloadState>();
        if state.running.swap(true, Ordering::SeqCst) {
            return Err(AppError::busy());
        }
        let mut job = Self {
            app: app.clone(),
            url,
            dest,
            cached: None,
        };
        state.cancel.store(false, Ordering::SeqCst);
        state.paused.store(false, Ordering::SeqCst);
        if let Some(parent) = job.dest.parent() {
            std::fs::create_dir_all(parent).map_err(|e| {
                AppError::new(
                    "IO_ERROR",
                    crate::i18n::pick("无法创建下载目录", "Cannot create download folder"),
                    e.to_string(),
                )
            })?;
        }
        if job.dest.is_file() && !download::is_local_stale(&job.url, &job.dest) {
            job.cached = std::fs::metadata(&job.dest)
                .ok()
                .map(|m| m.len())
                .filter(|n| *n > 0);
        }
        push_log(
            app,
            &format!("[download] {} cached={:?}", job.dest.display(), job.cached),
        );
        Ok(job)
    }

    pub fn info(&self) -> DownloadInfo {
        DownloadInfo {
            url: self.url.clone(),
            dest: self.dest.to_string_lossy().into_owned(),
            resumed_from: self
                .cached
                .unwrap_or_else(|| download::resumed_bytes(&self.dest)),
            total: self.cached.unwrap_or(0),
            complete: self.cached.is_some(),
        }
    }

    pub fn finish(self) -> Result<u64, AppError> {
        match self.cached {
            Some(total) => Ok(total),
            None => download::run_download(&self.app, &self.url, &self.dest),
        }
    }
}
