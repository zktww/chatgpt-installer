use super::*;
/* ---------------- 检查更新 ---------------- */

#[derive(Debug, Clone, Serialize)]
pub struct UpdateCheck {
    pub installed: bool,
    pub installed_version: Option<String>,
    pub latest_version: Option<String>,
    pub has_update: bool,
    pub remote_confirmed: bool,
    pub note: String,
}

#[tauri::command]
pub async fn check_update(app: AppHandle, fresh: Option<bool>) -> Result<UpdateCheck, AppError> {
    blocking(move || {
        let check = if fresh.unwrap_or(false) {
            if let Some(url) = msix_url_for_arch(crate::sys::native_arch()) {
                crate::cdn::invalidate(url);
            }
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
        has_update: false,
        remote_confirmed,
        note,
    }
}

pub(crate) fn run_check_update(app: &AppHandle) -> Result<UpdateCheck, AppError> {
    check_for_installation(app, installed_app_version()?)
}

/// Explicit checks and silent installs must see the current AppX registration.
pub(crate) fn run_confirmed_check(app: &AppHandle) -> Result<UpdateCheck, AppError> {
    check_for_installation(app, crate::install::confirmed_user_version()?)
}

fn check_for_installation(
    app: &AppHandle,
    installed_version: Option<String>,
) -> Result<UpdateCheck, AppError> {
    let lang = current_lang();
    let url = msix_url_for_arch(crate::sys::native_arch()).ok_or_else(|| {
        AppError::new(
            "NO_PACKAGE",
            pick("不支持的 CPU 架构", "Unsupported CPU architecture"),
            pick(
                "当前架构没有对应的官方安装包。",
                "No official package is available for this CPU architecture.",
            ),
        )
    })?;
    let record = if installed_version.is_some() {
        crate::settings::load_install_record(app)
    } else {
        None
    };
    let cdn = if installed_version.is_none() && crate::autoupdate::is_running() {
        None
    } else {
        head_cdn_info(url)
    };
    Ok(evaluate_update_check(installed_version, record, cdn, lang))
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
        let latest_version = fetch_latest_self_version();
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
            profile: Some(crate::self_update::profile(&app)),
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
}
