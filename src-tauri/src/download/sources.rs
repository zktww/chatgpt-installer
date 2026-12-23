//! Select a source before touching its checkpoint. A failed probe is never
//! evidence that the other source has published a newer package.
use super::*;
use crate::deployment::verify_upgrade_target;
use crate::store::{
    select_for_download, DualSourceReport, PackageSource, SelectedRemote, StoreCatalogEntry,
    StoreDownloadPlan,
};

#[cfg(test)]
mod tests;

type ResolvePlan<'a> =
    dyn Fn(Option<StoreCatalogEntry>) -> Result<StoreDownloadPlan, AppError> + Sync + 'a;

pub(super) struct Sources<'a> {
    pub openai_url: &'a str,
    pub dest: &'a Path,
    pub exact_version: Option<&'a str>,
    pub hooks: &'a DownloadHooks<'a>,
    pub on_source: &'a (dyn Fn(DownloadSource<'_>) + Sync),
}

#[derive(Clone, Serialize)]
pub(super) struct DownloadSource<'a> {
    pub source: PackageSource,
    pub version: &'a str,
    pub cached: bool,
}

fn can_switch(error: &AppError, dest: &Path, failed: PackageSource) -> Result<bool, AppError> {
    Ok(matches!(
        error.code.as_str(),
        "NETWORK_ERROR"
            | "STORE_SYNC_MISMATCH"
            | "STORE_BAD_SFS"
            | "STORE_BAD_URL"
            | "STORE_BAD_SIZE"
            | "STORE_NO_PACKAGE"
            | "STORE_BAD_CATALOG"
    ) && checkpoint(dest)?.source() != Some(failed))
}

impl Sources<'_> {
    fn check_cancel(&self) -> Result<(), AppError> {
        if self.hooks.state.cancel.load(Ordering::SeqCst) {
            return Err(interrupted(self.hooks.state));
        }
        Ok(())
    }

    fn select(
        &self,
        mut probe: impl FnMut() -> Result<DualSourceReport, AppError>,
    ) -> Result<SelectedRemote, AppError> {
        let progress = checkpoint(self.dest)?;
        let saved = progress.source();
        for attempt in 0..=2 {
            if attempt > 0 {
                let delay = if cfg!(test) { 5 } else { 1500 };
                (self.hooks.on_status)(DownloadStatus {
                    phase: DownloadPhase::Retrying,
                    retry: attempt,
                    max_retries: 2,
                    delay_ms: delay,
                    saved: progress.bytes,
                });
                wait_backoff_or_cancel(self.hooks.state, Duration::from_millis(delay))?;
            }
            self.check_cancel()?;
            let report = probe()?;
            self.check_cancel()?;
            let available = match saved {
                Some(PackageSource::OpenAi) => report.openai.is_ok(),
                Some(PackageSource::Store) => report.store.is_ok(),
                None => true,
            };
            if !available {
                continue;
            }
            if attempt > 0 {
                (self.hooks.on_status)(DownloadStatus {
                    phase: DownloadPhase::Transferring,
                    retry: attempt,
                    max_retries: 2,
                    delay_ms: 0,
                    saved: progress.bytes,
                });
            }
            // A pinned update needs a versioned source. An OpenAI checkpoint
            // cannot establish the target version when the CDN omits it.
            let etag = report
                .openai
                .as_ref()
                .ok()
                .and_then(|info| info.etag.as_deref());
            let resumable = progress
                .resumable_source(etag)
                .filter(|source| *source != PackageSource::OpenAi || self.exact_version.is_none());
            return Ok(select_for_download(&report, current_lang(), resumable));
        }
        Err(AppError::new(
            "NETWORK_ERROR",
            pick(
                "原下载源暂时不可用，下载进度已保留",
                "Original source unavailable. Progress saved.",
            ),
            pick(
                "请稍后继续，或在缓存管理中清理分片后切换下载源。",
                "Retry later, or clear the partial download in cache settings to switch sources.",
            ),
        ))
    }

    pub(super) fn run(
        &self,
        probe: impl FnMut() -> Result<DualSourceReport, AppError>,
        resolve: &ResolvePlan<'_>,
        installed: impl FnOnce() -> Result<Option<String>, AppError>,
    ) -> Result<u64, AppError> {
        let SelectedRemote::Versioned {
            source,
            version,
            store_entry,
            openai_info,
            ..
        } = self.select(probe)?
        else {
            if self.exact_version.is_some() {
                return Err(AppError::network(pick(
                    "无法确认指定版本",
                    "Cannot confirm the requested version",
                )));
            }
            return self.openai();
        };
        verify_upgrade_target(&version, self.exact_version)?;
        match source {
            PackageSource::OpenAi => {
                (self.hooks.on_log)(&format!(
                    "[download] source={} v{version}",
                    source.host_hint()
                ));
                (self.on_source)(DownloadSource {
                    source,
                    version: &version,
                    cached: false,
                });
                let err = match self.openai() {
                    Ok(bytes) => return Ok(bytes),
                    Err(err) => err,
                };
                self.check_cancel()?;
                let Some(entry) = store_entry
                    .filter(|st| cmp_versions(&st.version, &version).is_some_and(|v| v.is_eq()))
                else {
                    return Err(err);
                };
                if !can_switch(&err, self.dest, source)? {
                    return Err(err);
                }
                let plan = match resolve(Some(entry)) {
                    Ok(plan) => plan,
                    Err(failure) => {
                        self.check_cancel()?;
                        (self.hooks.on_log)(&format!(
                            "[download] Store fallback unavailable: {}",
                            failure.code
                        ));
                        return Err(err);
                    }
                };
                self.check_cancel()?;
                verify_upgrade_target(&plan.catalog.version, Some(&version))?;
                (self.hooks.on_log)(&format!(
                    "[download] OpenAI CDN failed ({}), switching to Store v{version}",
                    err.code
                ));
                self.store(plan, resolve)
            }
            PackageSource::Store => {
                let Some(entry) = store_entry else {
                    return Err(AppError::network(pick(
                        "缺少商店目录信息",
                        "Missing Store catalog entry",
                    )));
                };
                let arch = entry.arch;
                let err = match resolve(Some(entry)).and_then(|plan| self.store(plan, resolve)) {
                    Ok(bytes) => return Ok(bytes),
                    Err(err) => err,
                };
                self.check_cancel()?;
                let Some(candidate) = openai_info
                    .and_then(|oa| oa.version)
                    .filter(|v| crate::verify::valid_package_version(v))
                else {
                    return Err(err);
                };
                if self.exact_version.is_some() || !can_switch(&err, self.dest, source)? {
                    return Err(err);
                }
                match installed() {
                    Ok(None) => {}
                    Ok(Some(local))
                        if cmp_versions(&candidate, &local).is_some_and(|v| v.is_gt()) => {}
                    _ => return Err(err),
                }
                self.check_cancel()?;
                let cached = self.cached_fallback(arch, &candidate)?;
                (self.hooks.on_log)(&format!(
                    "[download] Store failed ({}), switching to OpenAI CDN v{candidate}, cached={}",
                    err.code,
                    cached.is_some()
                ));
                (self.on_source)(DownloadSource {
                    source: PackageSource::OpenAi,
                    version: &candidate,
                    cached: cached.is_some(),
                });
                cached.map_or_else(|| self.openai(), Ok)
            }
        }
    }

    fn openai(&self) -> Result<u64, AppError> {
        run_download_inner(
            self.openai_url,
            self.dest,
            self.hooks,
            ParallelConfig::default(),
        )
    }

    fn store(&self, plan: StoreDownloadPlan, resolve: &ResolvePlan<'_>) -> Result<u64, AppError> {
        self.check_cancel()?;
        let report = |plan: &StoreDownloadPlan| {
            verify_upgrade_target(&plan.catalog.version, self.exact_version)?;
            (self.on_source)(DownloadSource {
                source: PackageSource::Store,
                version: &plan.catalog.version,
                cached: false,
            });
            Ok(())
        };
        report(&plan)?;
        run_store_download_inner(
            plan,
            &|| {
                let next = resolve(None)?;
                self.check_cancel()?;
                report(&next)?;
                Ok(next)
            },
            self.dest,
            self.hooks,
            ParallelConfig::default(),
        )
    }

    // The usual signature, publisher and digest checks still run before deployment.
    fn cached_fallback(&self, arch: &str, version: &str) -> Result<Option<u64>, AppError> {
        let Some(bytes) = crate::transfer::complete_cache_size(self.dest)? else {
            return Ok(None);
        };
        if bytes < crate::verify::MIN_PACKAGE_BYTES {
            return Ok(None);
        }
        let manifest = match crate::verify::read_manifest(self.dest) {
            Ok(manifest) => manifest,
            Err(err) if err.code == "IO_ERROR" => return Err(err),
            Err(_) => return Ok(None),
        };
        if manifest.name != EXPECTED_IDENTITY
            || !crate::verify::arch_matches_host(&manifest.arch, arch)
            || !cmp_versions(&manifest.version, version).is_some_and(|v| v.is_eq())
        {
            return Ok(None);
        }
        // A successful probe can reserve a full-size sparse file even when all
        // workers fail before writing. Only discard a proven empty reservation.
        if let Some(len) = crate::maintenance::cache_file_size(&self.dest.with_extension("part"))? {
            let saved = checkpoint(self.dest)?;
            if len > 0 && (saved.bytes != 0 || saved.tag.is_none()) {
                return Ok(None);
            }
            crate::maintenance::clean_partial(self.dest)?;
        }
        Ok(Some(bytes))
    }
}
