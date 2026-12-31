//! Select a source before touching its checkpoint. A failed probe is never
//! evidence that the other source has published a newer package.
use super::*;
use crate::deployment::verify_upgrade_target;
use crate::store::{
    select_for_download, DualSourceReport, PackageSource, ProbeMode, SelectedRemote,
    StoreCatalogEntry, StoreDownloadPlan,
};

#[cfg(test)]
mod tests;

type ResolvePlan<'a> =
    dyn Fn(Option<StoreCatalogEntry>) -> Result<StoreDownloadPlan, AppError> + Sync + 'a;

pub(super) struct Sources<'a> {
    pub probe_mode: ProbeMode,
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub newer_available: Option<&'a str>,
}

#[derive(Debug)]
pub(super) struct SelectOutcome {
    pub remote: SelectedRemote,
    pub ver_probed: bool,
    pub newer_available: Option<String>,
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

    fn probe_versioned_openai(
        &self,
        want: &str,
        store_entry: Option<StoreCatalogEntry>,
    ) -> Result<Option<SelectedRemote>, AppError> {
        let Some(ver_url) = crate::constants::versioned_openai_url(self.openai_url, want) else {
            return Ok(None);
        };
        let probed = interruptible(crate::cdn::probe(&ver_url, true), self.hooks.state, None)?;
        let Ok(meta) = probed else {
            return Ok(None);
        };
        if !meta.success() {
            return Ok(None);
        }
        Ok(Some(SelectedRemote::Versioned {
            source: PackageSource::OpenAi,
            version: want.to_owned(),
            degraded: None,
            store_entry,
            openai_info: Some(crate::store::OpenAiSourceInfo {
                version: Some(want.to_owned()),
                etag: meta.etag,
                latency_ms: meta.latency_ms,
            }),
        }))
    }

    fn probe_pinned_openai_release(
        &self,
        want: &str,
        oa_version: Option<&str>,
        store_entry: Option<StoreCatalogEntry>,
    ) -> Result<Option<SelectedRemote>, AppError> {
        let same_ver = |v: &str| cmp_versions(v, want).is_some_and(|o| o.is_eq());
        let st_matches = store_entry.as_ref().is_some_and(|s| same_ver(&s.version));
        if oa_version.is_some_and(same_ver) || st_matches {
            return Ok(None);
        }
        self.probe_versioned_openai(want, store_entry)
    }

    fn preserve_halfway_checkpoint(
        &self,
        progress: &Checkpoint,
        report: &DualSourceReport,
        installed: &mut dyn FnMut() -> Result<Option<String>, AppError>,
    ) -> Result<Option<(SelectedRemote, String)>, AppError> {
        let Some(saved_ver) = progress.openai_version() else {
            return Ok(None);
        };
        if progress.bytes < MIN_PARALLEL_BYTES / 2 {
            return Ok(None);
        }
        if progress.segments.is_some()
            && (progress.file_len < MIN_PARALLEL_BYTES || progress.bytes * 2 < progress.file_len)
        {
            return Ok(None);
        }
        let oa_newer = report
            .openai
            .as_ref()
            .ok()
            .and_then(|i| i.version.as_deref())
            .filter(|v| cmp_versions(v, saved_ver).is_some_and(|o| o.is_gt()));
        let st_newer = report
            .store
            .as_ref()
            .ok()
            .map(|s| s.version.as_str())
            .filter(|v| cmp_versions(v, saved_ver).is_some_and(|o| o.is_gt()));
        let newest = match (oa_newer, st_newer) {
            (Some(oa), Some(st)) => {
                if cmp_versions(st, oa).is_some_and(|o| o.is_gt()) {
                    st
                } else {
                    oa
                }
            }
            (Some(oa), None) => oa,
            (None, Some(st)) => st,
            (None, None) => return Ok(None),
        };
        let upgrades_local = match installed() {
            Ok(None) => true,
            Ok(Some(local)) => cmp_versions(saved_ver, &local).is_some_and(|o| o.is_gt()),
            Err(_) => false,
        };
        if !upgrades_local {
            return Ok(None);
        }
        let Some(ver_url) = versioned_openai_url(self.openai_url, saved_ver) else {
            return Ok(None);
        };
        let probed = interruptible(crate::cdn::probe(&ver_url, true), self.hooks.state, None)?;
        let Ok(meta) = probed else {
            return Ok(None);
        };
        let valid_len = meta.success()
            && meta.length >= MIN_PARALLEL_BYTES
            && progress.bytes < meta.length
            && progress.bytes * 2 >= meta.length
            && (progress.segments.is_none() || progress.file_len == meta.length);
        if !valid_len {
            return Ok(None);
        }
        (self.hooks.on_log)(&format!(
            "[download] preserving >=50% checkpoint ({} / {} bytes) for v{saved_ver} (latest v{newest})",
            progress.bytes, meta.length
        ));
        let remote = SelectedRemote::Versioned {
            source: PackageSource::OpenAi,
            version: saved_ver.to_owned(),
            degraded: None,
            store_entry: report.store.as_ref().ok().cloned(),
            openai_info: Some(crate::store::OpenAiSourceInfo {
                version: Some(saved_ver.to_owned()),
                etag: meta.etag,
                latency_ms: meta.latency_ms,
            }),
        };
        Ok(Some((remote, newest.to_owned())))
    }

    fn select(
        &self,
        mut probe: impl FnMut(ProbeMode) -> Result<DualSourceReport, AppError>,
        installed: &mut dyn FnMut() -> Result<Option<String>, AppError>,
    ) -> Result<SelectOutcome, AppError> {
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
            let mode = if saved.is_none() && self.exact_version.is_none() && attempt == 0 {
                self.probe_mode
            } else {
                ProbeMode::Complete
            };
            let report = probe(mode)?;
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
            // A pinned update needs a versioned source. An unversioned legacy OpenAI
            // checkpoint cannot establish the target version when the CDN omits it.
            let oa_version = report
                .openai
                .as_ref()
                .ok()
                .and_then(|info| info.version.as_deref());
            let etag = report
                .openai
                .as_ref()
                .ok()
                .and_then(|info| info.etag.as_deref());
            // If exact_version is pinned and OpenAI's rolling URL already advanced to a
            // newer version, check whether the immutable versioned release URL can serve
            // the pinned target directly (including resuming a matching versioned checkpoint).
            if let Some(want) = self.exact_version {
                let st_copy = report.store.as_ref().ok().cloned();
                if let Some(pinned) = self.probe_pinned_openai_release(want, oa_version, st_copy)? {
                    return Ok(SelectOutcome {
                        remote: pinned,
                        ver_probed: true,
                        newer_available: None,
                    });
                }
            } else if let Some((kept, newest)) =
                self.preserve_halfway_checkpoint(&progress, &report, installed)?
            {
                return Ok(SelectOutcome {
                    remote: kept,
                    ver_probed: true,
                    newer_available: Some(newest),
                });
            }
            let resumable = progress
                .resumable_source(oa_version, etag)
                .filter(|source| {
                    *source != PackageSource::OpenAi
                        || self.exact_version.is_none()
                        || progress.openai_version().is_some()
                });
            return Ok(SelectOutcome {
                remote: select_for_download(&report, current_lang(), resumable),
                ver_probed: false,
                newer_available: None,
            });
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
        mut probe: impl FnMut(ProbeMode) -> Result<DualSourceReport, AppError>,
        resolve: &ResolvePlan<'_>,
        mut installed: impl FnMut() -> Result<Option<String>, AppError>,
    ) -> Result<u64, AppError> {
        let SelectOutcome {
            remote: selected,
            ver_probed,
            newer_available,
        } = self.select(&mut probe, &mut installed)?;
        if self.probe_mode == ProbeMode::Interactive && self.exact_version.is_none() {
            if let Some(bytes) = self.reuse_current_package(&selected)? {
                return Ok(bytes);
            }
        }
        match selected {
            SelectedRemote::Versioned {
                source: PackageSource::OpenAi,
                version,
                store_entry,
                ..
            } => {
                verify_upgrade_target(&version, self.exact_version)?;
                (self.hooks.on_log)(&format!(
                    "[download] source={} v{version}",
                    PackageSource::OpenAi.host_hint()
                ));
                (self.on_source)(DownloadSource {
                    source: PackageSource::OpenAi,
                    version: &version,
                    cached: false,
                    newer_available: newer_available.as_deref(),
                });
                self.openai_or_store(Some(&version), ver_probed, store_entry, probe, resolve)
            }
            SelectedRemote::Versioned {
                source: PackageSource::Store,
                version,
                store_entry,
                openai_info,
                ..
            } => {
                verify_upgrade_target(&version, self.exact_version)?;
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
                if self.exact_version.is_some()
                    || !can_switch(&err, self.dest, PackageSource::Store)?
                {
                    return Err(err);
                }
                let openai_info =
                    openai_info.or_else(|| probe(ProbeMode::Complete).ok()?.openai.ok());
                self.check_cancel()?;
                let Some(candidate) = openai_info
                    .and_then(|oa| oa.version)
                    .filter(|v| crate::verify::valid_package_version(v))
                else {
                    return Err(err);
                };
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
                    newer_available: None,
                });
                cached.map_or_else(|| self.openai(Some(&candidate), false), Ok)
            }
            _ if self.exact_version.is_some() => Err(AppError::network(pick(
                "无法确认指定版本",
                "Cannot confirm the requested version",
            ))),
            SelectedRemote::EtagOnly { .. } => {
                self.openai_or_store(None, false, None, probe, resolve)
            }
            SelectedRemote::Unavailable { .. } => self.openai(None, false),
        }
    }

    // A transfer that resumes a checkpoint must never be replaced by the
    // previous complete package, even when its manifest has the same version.
    fn reuse_current_package(&self, selected: &SelectedRemote) -> Result<Option<u64>, AppError> {
        let Some(bytes) = crate::transfer::reusable_cache_size(self.dest)? else {
            return Ok(None);
        };
        let source = match crate::store::remote_cdn_info(selected.clone()) {
            Some((source, info)) => {
                if stale_for(self.dest, info) {
                    return Ok(None);
                }
                source
            }
            None => PackageSource::OpenAi,
        };
        self.check_cancel()?;
        (self.hooks.on_log)(&format!("[download] reusing cached package, {bytes} bytes"));
        // As before, show the local version only once verification confirms it.
        (self.on_source)(DownloadSource {
            source,
            version: "",
            cached: true,
            newer_available: None,
        });
        Ok(Some(bytes))
    }

    fn openai_or_store(
        &self,
        version: Option<&str>,
        ver_probed: bool,
        store_entry: Option<StoreCatalogEntry>,
        mut probe: impl FnMut(ProbeMode) -> Result<DualSourceReport, AppError>,
        resolve: &ResolvePlan<'_>,
    ) -> Result<u64, AppError> {
        let err = match self.openai(version, ver_probed) {
            Ok(bytes) => return Ok(bytes),
            Err(err) => err,
        };
        self.check_cancel()?;
        if !can_switch(&err, self.dest, PackageSource::OpenAi)? {
            return Err(err);
        }
        // The first probe may have stopped waiting for a slow but usable
        // alternate. Recover it only when switching cannot lose progress.
        let store_entry = store_entry.or_else(|| probe(ProbeMode::Complete).ok()?.store.ok());
        self.check_cancel()?;
        let Some(entry) = store_entry else {
            return Err(err);
        };
        match version.map(|v| cmp_versions(&entry.version, v)) {
            Some(Some(std::cmp::Ordering::Equal)) => {}
            // A late catalog may reveal a newer release. Never change a
            // pinned target or discard a checkpoint to switch versions.
            None | Some(Some(std::cmp::Ordering::Greater))
                if self.exact_version.is_none() && checkpoint(self.dest)?.bytes == 0 => {}
            _ => return Err(err),
        }
        let version = entry.version.clone();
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

    fn try_versioned_openai(
        &self,
        version: Option<&str>,
        already_probed: bool,
    ) -> Result<Option<u64>, AppError> {
        let Some(ver) = version else {
            return Ok(None);
        };
        let saved = checkpoint(self.dest)?;
        if saved.source() == Some(PackageSource::OpenAi) && saved.openai_version().is_none() {
            return Ok(None);
        }
        let Some(ver_url) = crate::constants::versioned_openai_url(self.openai_url, ver) else {
            return Ok(None);
        };
        let cfg = ParallelConfig::default();
        let hooks = self.hooks;
        let run = || run_openai_download_inner(&ver_url, Some(ver), self.dest, hooks, cfg);
        if already_probed || saved.openai_version() == Some(ver) {
            return run().map(Some);
        }
        let probed = interruptible(crate::cdn::probe(&ver_url, true), hooks.state, None)?;
        match probed {
            Ok(meta) if meta.success() => run().map(Some),
            Ok(meta) => {
                (hooks.on_log)(&format!(
                    "[download] versioned OpenAI URL HTTP {}, falling back to rolling URL",
                    meta.status
                ));
                Ok(None)
            }
            Err(err) => {
                (hooks.on_log)(&format!(
                    "[download] versioned OpenAI probe failed ({}), falling back to rolling URL",
                    err.code
                ));
                Ok(None)
            }
        }
    }

    fn openai(&self, version: Option<&str>, ver_probed: bool) -> Result<u64, AppError> {
        if let Some(bytes) = self.try_versioned_openai(version, ver_probed)? {
            return Ok(bytes);
        }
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
                newer_available: None,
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
