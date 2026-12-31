use super::*;
/* ---------------- 检查更新 ---------------- */

#[derive(Debug, Clone, Serialize)]
pub struct UpdateCheck {
    pub installed: bool,
    pub installed_version: Option<String>,
    pub latest_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_label: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub degraded_source: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub degraded_reason: Option<String>,
    pub has_update: bool,
    pub remote_confirmed: bool,
    pub note: String,
}

#[tauri::command]
pub async fn check_update(app: AppHandle, fresh: Option<bool>) -> Result<UpdateCheck, AppError> {
    blocking(move || {
        let check = if fresh.unwrap_or(false) {
            crate::store::invalidate_all_sources(crate::sys::native_arch());
            run_confirmed_check(&app)
        } else {
            run_check_update(&app)
        };
        let result = check.inspect_err(|err| {
            crate::maintenance::record(&app, "check", "failed", None, Some(&err.code));
        })?;
        let status = if !result.remote_confirmed {
            "unknown"
        } else if !result.installed {
            "absent"
        } else if result.has_update {
            "available"
        } else {
            "current"
        };
        crate::maintenance::record(
            &app,
            "check",
            status,
            result.latest_version.as_deref(),
            None,
        );
        Ok(result)
    })
    .await
}

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn evaluate_update_check(
    installed_version: Option<String>,
    record: Option<crate::settings::InstallRecord>,
    cdn: Option<crate::download::CdnInfo>,
    lang: Lang,
) -> UpdateCheck {
    let cdn = cdn.map(|mut info| {
        info.version = info.version.filter(|v| {
            !v.is_empty()
                && v.split('.').all(|part| {
                    part.bytes().all(|b| b.is_ascii_digit()) && part.parse::<u64>().is_ok()
                })
        });
        info
    });
    let Some(ver) = installed_version else {
        let remote_confirmed = cdn.is_some();
        let latest_version = cdn.and_then(|i| i.version);
        let note = match (&latest_version, lang) {
            (Some(v), Lang::Zh) => {
                format!("官方最新可用版本 v{v} · 支持在线直装或拖入本地 .msix")
            }
            (Some(v), Lang::En) => {
                format!("Latest official release v{v} · Install online or drop a local .msix")
            }
            (None, _) => String::from(crate::i18n::tr(
                lang,
                "本机尚未安装 ChatGPT",
                "ChatGPT is not installed on this PC",
            )),
        };
        return UpdateCheck {
            installed: false,
            installed_version: None,
            latest_version,
            source: remote_confirmed.then_some("openai"),
            source_label: remote_confirmed.then_some("OpenAI CDN"),
            degraded_source: None,
            degraded_reason: None,
            has_update: false,
            remote_confirmed,
            note,
        };
    };

    let record_ver = record.as_ref().and_then(|r| r.version.as_deref());
    let same_install = record_ver
        .and_then(|rv| cmp_versions(rv, &ver))
        .is_some_and(|ord| ord.is_eq());
    let suffix = match (record_ver.filter(|_| !same_install), lang) {
        (Some(rv), Lang::Zh) => {
            format!("（本工具上次安装的是 v{rv}，可能已通过其他渠道更新）")
        }
        (Some(rv), Lang::En) => {
            format!(" (last installed v{rv} via this tool; updated elsewhere)")
        }
        (None, _) => String::new(),
    };

    let Some(info) = cdn else {
        return UpdateCheck {
            installed: true,
            installed_version: Some(ver.clone()),
            latest_version: None,
            source: None,
            source_label: None,
            degraded_source: None,
            degraded_reason: None,
            has_update: false,
            remote_confirmed: false,
            note: match lang {
                Lang::Zh => format!("本机已安装 v{ver}，暂时无法获取云端版本{suffix}"),
                Lang::En => {
                    format!("Installed v{ver}; unable to reach OpenAI CDN right now{suffix}")
                }
            },
        };
    };

    if let Some((cdn_ver, ord)) = info
        .version
        .and_then(|v| cmp_versions(&v, &ver).map(|ord| (v, ord)))
    {
        let (has_update, note) = match ord {
            std::cmp::Ordering::Greater => (
                true,
                match lang {
                    Lang::Zh => format!("发现新版本 v{cdn_ver}（本机 v{ver}）{suffix}"),
                    Lang::En => format!("Update available: v{cdn_ver} (installed v{ver}){suffix}"),
                },
            ),
            std::cmp::Ordering::Less => (
                false,
                match lang {
                    Lang::Zh => {
                        format!("本机 v{ver} 高于官方下载源 v{cdn_ver}，保留当前版本{suffix}")
                    }
                    Lang::En => {
                        format!("Keeping installed v{ver}, newer than CDN v{cdn_ver}{suffix}")
                    }
                },
            ),
            std::cmp::Ordering::Equal => (
                false,
                match lang {
                    Lang::Zh => format!("本机 v{ver} 已是最新{suffix}"),
                    Lang::En => format!("Installed v{ver} is up to date{suffix}"),
                },
            ),
        };
        return UpdateCheck {
            installed: true,
            installed_version: Some(ver),
            latest_version: Some(cdn_ver),
            source: Some("openai"),
            source_label: Some("OpenAI CDN"),
            degraded_source: None,
            degraded_reason: None,
            has_update,
            remote_confirmed: true,
            note,
        };
    }

    // A legacy record without a version cannot identify the installed package.
    let stored_etag = record
        .filter(|_| same_install)
        .and_then(|r| r.etag)
        .filter(|tag| !tag.trim().is_empty());
    // A different ETag can also describe a repackaged or older build.
    // Only comparable version numbers can establish that an update exists.
    let (remote_confirmed, note) = match (info.etag, stored_etag) {
        (Some(cur), Some(stored)) if cur == stored => (
            true,
            match lang {
                Lang::Zh => format!("本机 v{ver} 已是最新{suffix}"),
                Lang::En => format!("Installed v{ver} is up to date{suffix}"),
            },
        ),
        (Some(_), Some(_)) => (
            false,
            match lang {
                Lang::Zh => format!(
                    "官方下载包有变化，暂时无法确认新版（本机 v{ver}），请稍后重新检查{suffix}"
                ),
                Lang::En => {
                    format!("CDN package changed. Version unknown (installed v{ver}). Check again later{suffix}")
                }
            },
        ),
        _ => (
            false,
            match lang {
                Lang::Zh => {
                    format!("本机已安装 v{ver}，暂时无法确认新版，请稍后重新检查{suffix}")
                }
                Lang::En => format!(
                    "Installed v{ver}. Cannot confirm the latest version. Check again later{suffix}"
                ),
            },
        ),
    };
    UpdateCheck {
        installed: true,
        installed_version: Some(ver),
        latest_version: None,
        source: remote_confirmed.then_some("openai"),
        source_label: remote_confirmed.then_some("OpenAI CDN"),
        degraded_source: None,
        degraded_reason: None,
        has_update: false,
        remote_confirmed,
        note,
    }
}

pub(crate) fn evaluate_dual_update_check(
    installed_version: Option<String>,
    record: Option<crate::settings::InstallRecord>,
    report: &crate::store::DualSourceReport,
    lang: Lang,
) -> UpdateCheck {
    use crate::store::SelectedRemote;

    let selected = crate::store::select_remote_source(report, lang);
    let format_scope = |checked: crate::store::PackageSource,
                        degraded: &Option<(crate::store::PackageSource, String)>|
     -> (Option<&'static str>, Option<String>, String) {
        match degraded {
            Some((failed_src, reason)) => {
                let text = match lang {
                    Lang::Zh => format!(
                        "（仅核对 {}；{} {}）",
                        checked.label(),
                        failed_src.label(),
                        reason
                    ),
                    Lang::En => format!(
                        " (checked {} only; {} {})",
                        checked.label(),
                        failed_src.label(),
                        reason
                    ),
                };
                (Some(failed_src.label()), Some(reason.clone()), text)
            }
            None => (None, None, String::new()),
        }
    };

    let Some(ver) = installed_version else {
        return match selected {
            SelectedRemote::Versioned {
                source,
                version,
                degraded,
                ..
            } => {
                let (degraded_source, degraded_reason, scope_note) =
                    format_scope(source, &degraded);
                let note = match lang {
                    Lang::Zh => format!(
                        "官方最新可用版本 v{version}（{}）{scope_note} · 支持在线直装或拖入本地 .msix",
                        source.label()
                    ),
                    Lang::En => format!(
                        "Latest official release v{version} ({}){scope_note} · Install online or drop a local .msix",
                        source.label()
                    ),
                };
                UpdateCheck {
                    installed: false,
                    installed_version: None,
                    latest_version: Some(version),
                    source: Some(source.id()),
                    source_label: Some(source.label()),
                    degraded_source,
                    degraded_reason,
                    has_update: false,
                    remote_confirmed: true,
                    note,
                }
            }
            SelectedRemote::EtagOnly { degraded, .. } => {
                let (degraded_source, degraded_reason, scope_note) =
                    format_scope(crate::store::PackageSource::OpenAi, &degraded);
                let base = crate::i18n::tr(
                    lang,
                    "本机尚未安装 ChatGPT",
                    "ChatGPT is not installed on this PC",
                );
                UpdateCheck {
                    installed: false,
                    installed_version: None,
                    latest_version: None,
                    source: Some("openai"),
                    source_label: Some("OpenAI CDN"),
                    degraded_source,
                    degraded_reason,
                    has_update: false,
                    remote_confirmed: true,
                    note: format!("{base}{scope_note}"),
                }
            }
            SelectedRemote::Unavailable { .. } => UpdateCheck {
                installed: false,
                installed_version: None,
                latest_version: None,
                source: None,
                source_label: None,
                degraded_source: None,
                degraded_reason: None,
                has_update: false,
                remote_confirmed: false,
                note: String::from(crate::i18n::tr(
                    lang,
                    "本机尚未安装 ChatGPT",
                    "ChatGPT is not installed on this PC",
                )),
            },
        };
    };

    let record_ver = record.as_ref().and_then(|r| r.version.as_deref());
    let same_install = record_ver
        .and_then(|rv| cmp_versions(rv, &ver))
        .is_some_and(|ord| ord.is_eq());
    let suffix = match (record_ver.filter(|_| !same_install), lang) {
        (Some(rv), Lang::Zh) => {
            format!("（本工具上次安装的是 v{rv}，可能已通过其他渠道更新）")
        }
        (Some(rv), Lang::En) => {
            format!(" (last installed v{rv} via this tool; updated elsewhere)")
        }
        (None, _) => String::new(),
    };

    match selected {
        SelectedRemote::Unavailable {
            openai_err,
            store_err,
        } => UpdateCheck {
            installed: true,
            installed_version: Some(ver.clone()),
            latest_version: None,
            source: None,
            source_label: None,
            degraded_source: None,
            degraded_reason: None,
            has_update: false,
            remote_confirmed: false,
            note: match lang {
                Lang::Zh => format!(
                    "本机已安装 v{ver}，暂时无法确认云端版本（OpenAI CDN {openai_err}；Microsoft Store {store_err}）{suffix}"
                ),
                Lang::En => format!(
                    "Installed v{ver}; unable to confirm latest version (OpenAI CDN {openai_err}; Microsoft Store {store_err}){suffix}"
                ),
            },
        },
        SelectedRemote::Versioned {
            source,
            version: remote_ver,
            degraded,
            ..
        } => {
            let (degraded_source, degraded_reason, scope_note) = format_scope(source, &degraded);
            let Some(ord) = cmp_versions(&remote_ver, &ver) else {
                return UpdateCheck {
                    installed: true,
                    installed_version: Some(ver.clone()),
                    latest_version: Some(remote_ver),
                    source: Some(source.id()),
                    source_label: Some(source.label()),
                    degraded_source,
                    degraded_reason,
                    has_update: false,
                    remote_confirmed: false,
                    note: match lang {
                        Lang::Zh => {
                            format!("本机版本格式异常（v{ver}），请重新检查或覆盖安装{suffix}")
                        }
                        Lang::En => format!(
                            "Installed version format is unrecognized (v{ver}); re-check or reinstall{suffix}"
                        ),
                    },
                };
            };
            let (has_update, note) = match ord {
                std::cmp::Ordering::Greater => (
                    true,
                    match lang {
                        Lang::Zh => format!(
                            "发现新版本 v{remote_ver}（{}，本机 v{ver}）{scope_note}{suffix}",
                            source.label()
                        ),
                        Lang::En => format!(
                            "Update available: v{remote_ver} via {} (installed v{ver}){scope_note}{suffix}",
                            source.label()
                        ),
                    },
                ),
                std::cmp::Ordering::Less => (
                    false,
                    match lang {
                        Lang::Zh => format!(
                            "本机 v{ver} 高于当前官方下载源 v{remote_ver}（{}），保留当前版本{scope_note}{suffix}",
                            source.label()
                        ),
                        Lang::En => format!(
                            "Keeping installed v{ver}, newer than {} v{remote_ver}{scope_note}{suffix}",
                            source.label()
                        ),
                    },
                ),
                std::cmp::Ordering::Equal => (
                    false,
                    match lang {
                        Lang::Zh => format!("本机 v{ver} 已是最新{scope_note}{suffix}"),
                        Lang::En => format!("Installed v{ver} is up to date{scope_note}{suffix}"),
                    },
                ),
            };
            UpdateCheck {
                installed: true,
                installed_version: Some(ver),
                latest_version: Some(remote_ver),
                source: Some(source.id()),
                source_label: Some(source.label()),
                degraded_source,
                degraded_reason,
                has_update,
                remote_confirmed: true,
                note,
            }
        }
        SelectedRemote::EtagOnly { etag, degraded } => {
            let (degraded_source, degraded_reason, scope_note) =
                format_scope(crate::store::PackageSource::OpenAi, &degraded);
            let stored_etag = record
                .filter(|_| same_install)
                .and_then(|r| r.etag)
                .filter(|tag| !tag.trim().is_empty());
            let (remote_confirmed, note) = match (etag, stored_etag) {
                (Some(cur), Some(stored)) if cur == stored => (
                    true,
                    match lang {
                        Lang::Zh => format!("本机 v{ver} 已是最新{scope_note}{suffix}"),
                        Lang::En => {
                            format!("Installed v{ver} is up to date{scope_note}{suffix}")
                        }
                    },
                ),
                (Some(_), Some(_)) => (
                    false,
                    match lang {
                        Lang::Zh => format!(
                            "官方下载包有变化，暂时无法确认新版（本机 v{ver}）{scope_note}，请稍后重新检查{suffix}"
                        ),
                        Lang::En => format!(
                            "CDN package changed. Version unknown (installed v{ver}){scope_note}. Check again later{suffix}"
                        ),
                    },
                ),
                _ => (
                    false,
                    match lang {
                        Lang::Zh => format!(
                            "本机已安装 v{ver}，暂时无法确认新版{scope_note}，请稍后重新检查{suffix}"
                        ),
                        Lang::En => format!(
                            "Installed v{ver}. Cannot confirm the latest version{scope_note}. Check again later{suffix}"
                        ),
                    },
                ),
            };
            UpdateCheck {
                installed: true,
                installed_version: Some(ver),
                latest_version: None,
                source: remote_confirmed.then_some("openai"),
                source_label: remote_confirmed.then_some("OpenAI CDN"),
                degraded_source,
                degraded_reason,
                has_update: false,
                remote_confirmed,
                note,
            }
        }
    }
}

pub(crate) fn run_check_update(app: &AppHandle) -> Result<UpdateCheck, AppError> {
    check_for_installation(app, RegistrationQuery::Startup)
}

/// Explicit checks and silent installs must see the current AppX registration.
pub(crate) fn run_confirmed_check(app: &AppHandle) -> Result<UpdateCheck, AppError> {
    check_for_installation(app, RegistrationQuery::Confirmed)
}

enum RegistrationQuery {
    Startup,
    Confirmed,
}

fn check_for_installation(
    app: &AppHandle,
    query: RegistrationQuery,
) -> Result<UpdateCheck, AppError> {
    let arch = crate::sys::native_arch();
    let remote = || crate::store::probe_dual_sources(arch);
    // The scheduler must skip network access if the app was removed.
    let (installed_version, report) =
        if matches!(query, RegistrationQuery::Confirmed) && !crate::autoupdate::is_running() {
            std::thread::scope(|scope| {
                let local = scope.spawn(crate::install::confirmed_user_version);
                let report = remote();
                let version = local
                    .join()
                    .map_err(|_| crate::install::unknown_registration())??;
                Ok::<_, AppError>((version, report?))
            })?
        } else {
            let version = match query {
                RegistrationQuery::Startup => installed_app_version()?,
                RegistrationQuery::Confirmed => crate::install::confirmed_user_version()?,
            };
            if version.is_none() && crate::autoupdate::is_running() {
                let skipped = crate::store::DualSourceReport {
                    openai: Err("skipped".into()),
                    store: Err("skipped".into()),
                    store_latency_ms: 0,
                };
                return Ok(evaluate_dual_update_check(
                    None,
                    None,
                    &skipped,
                    current_lang(),
                ));
            }
            (version, remote()?)
        };
    let record = installed_version
        .as_ref()
        .and_then(|_| crate::settings::load_install_record(app));
    log_unavailable_sources(app, &report);
    Ok(evaluate_dual_update_check(
        installed_version,
        record,
        &report,
        current_lang(),
    ))
}

/// The home screen shows only a short reason. Keep the underlying error in
/// the log so a report can tell a timeout from a blocked proxy.
fn log_unavailable_sources(app: &AppHandle, report: &crate::store::DualSourceReport) {
    let failures = [
        ("OpenAI CDN", report.openai.as_ref().err()),
        ("Microsoft Store", report.store.as_ref().err()),
    ];
    for (label, error) in failures {
        let Some(error) = error else { continue };
        let reason = crate::store::concise_error_reason(error, Lang::En);
        let detail: String = error.chars().take(300).collect();
        push_log(app, &format!("[check] {label} {reason}: {detail}"));
    }
}

/* ---------------- 定时自动更新 ---------------- */

#[tauri::command]
pub async fn get_auto_update(
    app: AppHandle,
) -> Result<crate::autoupdate::AutoUpdateInfo, AppError> {
    blocking(move || Ok(crate::autoupdate::get(&app))).await
}

#[tauri::command]
pub async fn set_auto_update(
    app: AppHandle,
    mode: String,
    days: Option<u8>,
) -> Result<crate::autoupdate::AutoUpdateInfo, AppError> {
    blocking(move || {
        crate::autoupdate::set(
            &app,
            &mode,
            days.unwrap_or_else(|| crate::settings::interval(&app)),
        )
    })
    .await
}

/* ---------------- 安装助手自身版本提醒与官方站点 ---------------- */

#[derive(Debug, Clone, Serialize)]
pub struct SelfUpdateInfo {
    pub enabled: bool,
    pub current_version: &'static str,
    #[serde(flatten)]
    pub profile: Option<crate::self_update::Profile>,
    pub latest_version: Option<String>,
    pub has_update: bool,
}

#[derive(Debug, Deserialize)]
struct SiteLatestPayload {
    #[serde(default)]
    version: Option<String>,
    #[serde(default)]
    tag: Option<String>,
}

/// 清洗并校验纯数字点分版本号（如 `"v1.5.1"` -> `Some("1.5.1")`；预发布如 `"1.6.0-rc1"` 返回 `None`）。
pub(crate) fn clean_version_tag(raw: &str) -> Option<String> {
    let ver = raw.trim().trim_start_matches(['v', 'V']);
    if ver.is_empty() {
        return None;
    }
    cmp_versions(ver, "0.0.0")?;
    Some(ver.to_string())
}

/// 解析官网 `/api/latest` JSON 响应中的最新安装助手版本号。
pub(crate) fn parse_site_latest_json(raw: &str) -> Option<String> {
    let payload: SiteLatestPayload = serde_json::from_str(raw).ok()?;
    payload
        .version
        .as_deref()
        .and_then(clean_version_tag)
        .or_else(|| payload.tag.as_deref().and_then(clean_version_tag))
}

/// 从 GitHub `/releases/latest` 的 302 `Location` 头中提取正式版本号（去掉前导 `v`/`V`）。
pub(crate) fn parse_release_tag(location: &str) -> Option<String> {
    let (_, tail) = location.trim().split_once("/releases/tag/")?;
    let raw_tag = tail.split(['?', '#', '/']).next()?;
    clean_version_tag(raw_tag)
}

/// 优先请求官网边缘高速接口 `installer.zktww.cn/api/latest`（国内毫秒级可达），失败或超时回退 GitHub Releases。
pub(crate) fn fetch_latest_self_version() -> Option<String> {
    let ua = concat!("chatgpt-installer/", env!("CARGO_PKG_VERSION"));
    if let Ok(site_client) = reqwest::blocking::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(3))
        .timeout(std::time::Duration::from_secs(4))
        .user_agent(ua)
        .build()
    {
        if let Ok(resp) = site_client.get(SITE_LATEST_API_URL).send() {
            if resp.status().is_success() {
                if let Ok(body) = resp.text() {
                    if let Some(ver) = parse_site_latest_json(&body) {
                        return Some(ver);
                    }
                }
            }
        }
    }

    let gh_client = reqwest::blocking::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(std::time::Duration::from_secs(4))
        .timeout(std::time::Duration::from_secs(5))
        .user_agent(ua)
        .build()
        .ok()?;
    let resp = gh_client.head(REPO_RELEASES_LATEST_URL).send().ok()?;
    if !resp.status().is_redirection() {
        return None;
    }
    let loc = resp
        .headers()
        .get(reqwest::header::LOCATION)?
        .to_str()
        .ok()?;
    parse_release_tag(loc)
}

#[tauri::command]
pub async fn check_self_update(
    app: AppHandle,
    manual: Option<bool>,
) -> Result<SelfUpdateInfo, AppError> {
    blocking(move || {
        let enabled = crate::settings::load_check_self_update(&app);
        let current_version = env!("CARGO_PKG_VERSION");
        if !enabled && manual != Some(true) {
            return Ok(SelfUpdateInfo {
                enabled: false,
                current_version,
                profile: None,
                latest_version: None,
                has_update: false,
            });
        }
        let (latest_version, profile) = std::thread::scope(|scope| {
            let profile = scope.spawn(|| crate::self_update::profile(&app));
            let latest = fetch_latest_self_version();
            (latest, profile.join().unwrap_or_else(|_| crate::self_update::unknown_profile()))
        });
        let has_update = latest_version
            .as_deref()
            .and_then(|latest| cmp_versions(latest, current_version))
            .is_some_and(|ord| ord == std::cmp::Ordering::Greater);
        if let Some(ref latest) = latest_version {
            push_log(
                &app,
                &format!(
                    "[self-update] latest=v{latest} current=v{current_version} has_update={has_update}"
                ),
            );
        }
        Ok(SelfUpdateInfo {
            enabled,
            current_version,
            profile: Some(profile),
            latest_version,
            has_update,
        })
    })
    .await
}

#[tauri::command]
pub fn set_self_update_check(app: AppHandle, enabled: bool) -> Result<(), AppError> {
    crate::settings::save_check_self_update(&app, enabled)?;
    push_log(&app, &format!("[settings] check_self_update -> {enabled}"));
    Ok(())
}

#[cfg(test)]
mod check_tests {
    use super::*;
    use crate::download::CdnInfo;
    use crate::settings::InstallRecord;

    #[test]
    fn version_metadata_wins_over_etags_even_when_the_cdn_lags() {
        for lang in [Lang::Zh, Lang::En] {
            for (remote, newer) in [("2.1", false), ("2.8", false), ("2.11", true)] {
                let check = evaluate_update_check(
                    Some("2.8.0".into()),
                    Some(InstallRecord {
                        version: Some("2.8".into()),
                        etag: Some("previous".into()),
                    }),
                    Some(CdnInfo {
                        version: Some(remote.into()),
                        etag: Some("changed".into()),
                    }),
                    lang,
                );
                assert_eq!(check.has_update, newer);
                assert!(check.remote_confirmed);
                assert_eq!(check.latest_version.as_deref(), Some(remote));
                if remote == "2.1" {
                    assert!(check.note.contains("v2.1") && check.note.contains("v2.8.0"));
                }
            }
        }
    }

    #[test]
    fn etag_fallback_requires_a_record_tied_to_the_registered_version() {
        for (recorded, etag, confirmed) in [
            (None, "same", false),
            (Some("2.0"), " ", false),
            (Some("3"), "same", false),
            (Some("2.0"), "changed", false),
            (Some("2.0"), "same", true),
        ] {
            let check = evaluate_update_check(
                Some("2.0.0".into()),
                Some(InstallRecord {
                    version: recorded.map(String::from),
                    etag: Some(etag.into()),
                }),
                Some(CdnInfo {
                    version: Some("invalid".into()),
                    etag: Some("same".into()),
                }),
                Lang::En,
            );
            assert_eq!(check.remote_confirmed, confirmed);
            assert!(!check.has_update);
            assert!(check.latest_version.is_none());
        }
    }

    #[test]
    fn invalid_cdn_version_is_never_advertised_on_first_install() {
        for version in ["1.2-beta", "+1.2", "2..0", "", "unexpected"] {
            let check = evaluate_update_check(
                None,
                None,
                Some(CdnInfo {
                    version: Some(version.into()),
                    etag: None,
                }),
                Lang::En,
            );
            assert!(!check.installed);
            assert!(check.latest_version.is_none());
            assert!(!check.note.contains("Latest official"));
        }
    }

    #[test]
    fn dual_update_check_picks_higher_source_never_downgrades_and_discloses_single_source_scope() {
        use crate::store::{DualSourceReport, OpenAiSourceInfo, StoreCatalogEntry};

        let mk_oa = |ver: &str| {
            Ok(OpenAiSourceInfo {
                version: Some(ver.into()),
                etag: Some("\"oa\"".into()),
                latency_ms: 42,
            })
        };
        let mk_st = |ver: &str| {
            Ok(StoreCatalogEntry {
                package_full_name: format!("OpenAI.Codex_{ver}_x64__2p2nqsd0c76g0"),
                version: ver.into(),
                arch: "x64",
                wu_category_id: "fdf7dba1-a7bc-4592-ad8e-04aa3b974675".into(),
                sha256_hex: "94e91e1f0d3318642286d84720d126df787ae108da14a0a96cb6b9d44c8229f0"
                    .into(),
                max_download_bytes: 855_617_695,
            })
        };

        // 1. Installed matches OpenAI (26.1215.2850.0) while Store is newer (26.1215.5372.0) -> upgrade via Store!
        let r_store_newer = DualSourceReport {
            openai: mk_oa("26.1215.2850.0"),
            store: mk_st("26.1215.5372.0"),
            store_latency_ms: 95,
        };
        for lang in [Lang::Zh, Lang::En] {
            let check = evaluate_dual_update_check(
                Some("26.1215.2850.0".into()),
                None,
                &r_store_newer,
                lang,
            );
            assert!(check.has_update);
            assert!(check.remote_confirmed);
            assert_eq!(check.latest_version.as_deref(), Some("26.1215.5372.0"));
            assert_eq!(check.source, Some("store"));
            assert_eq!(check.source_label, Some("Microsoft Store"));
            assert!(check.degraded_source.is_none());
            assert!(check.note.contains("Microsoft Store"));
        }

        // 2. Same version on both sources -> prefers OpenAI CDN
        let r_tie = DualSourceReport {
            openai: mk_oa("26.1215.5372.0"),
            store: mk_st("26.1215.5372.0"),
            store_latency_ms: 95,
        };
        let tie_check =
            evaluate_dual_update_check(Some("26.1215.2850.0".into()), None, &r_tie, Lang::Zh);
        assert!(tie_check.has_update);
        assert_eq!(tie_check.source, Some("openai"));
        assert_eq!(tie_check.source_label, Some("OpenAI CDN"));

        // 3. Installed version newer than BOTH sources -> never downgrades!
        let no_downgrade = evaluate_dual_update_check(
            Some("26.1230.100.0".into()),
            None,
            &r_store_newer,
            Lang::En,
        );
        assert!(!no_downgrade.has_update);
        assert!(no_downgrade.remote_confirmed);
        assert!(no_downgrade.note.contains("Keeping installed"));

        // 4. Single-source failure (Store timed out) -> clearly discloses checked scope!
        let r_store_timeout = DualSourceReport {
            openai: mk_oa("26.1215.2850.0"),
            store: Err("request timed out".into()),
            store_latency_ms: 0,
        };
        let single_scope = evaluate_dual_update_check(
            Some("26.1215.2850.0".into()),
            None,
            &r_store_timeout,
            Lang::Zh,
        );
        assert!(!single_scope.has_update);
        assert!(single_scope.remote_confirmed);
        assert_eq!(single_scope.source, Some("openai"));
        assert_eq!(single_scope.degraded_source, Some("Microsoft Store"));
        assert!(single_scope.note.contains("仅核对 OpenAI CDN"));
        assert!(single_scope.note.contains("Microsoft Store"));

        // 5. Both sources fail -> remote_confirmed MUST be false and never claim up to date!
        let r_both_down = DualSourceReport {
            openai: Err("HTTP 503".into()),
            store: Err("timed out".into()),
            store_latency_ms: 0,
        };
        for lang in [Lang::Zh, Lang::En] {
            let down =
                evaluate_dual_update_check(Some("26.1215.2850.0".into()), None, &r_both_down, lang);
            assert!(!down.remote_confirmed);
            assert!(!down.has_update);
            assert!(!down.note.contains("已是最新"));
            assert!(!down.note.contains("up to date"));
        }
    }
}
