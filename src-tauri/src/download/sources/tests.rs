use super::*;
use crate::download::tests::{make_store_plan, scripted_server, NO_HEAD, UNAVAILABLE};
use crate::store::OpenAiSourceInfo;
use std::io::{BufRead, BufReader};
use std::net::TcpListener;
use std::sync::Arc;

const VERSION: &str = "2.0.0.0";
const NEWER: &str = "3.0.0.0";
const FULL: &str = "200 OK\r\nContent-Length: 6\r\nETag: v1\r\nConnection: close\r\n\r\nabcdef";
const RESUME: &str = "206 Partial Content\r\nContent-Range: bytes 3-5/6\r\nContent-Length: 3\r\nETag: v1\r\nConnection: close\r\n\r\ndef";
const NOT_FOUND: &str = "404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";

fn report(openai: &str, plan: &StoreDownloadPlan) -> DualSourceReport {
    DualSourceReport {
        openai: Ok(OpenAiSourceInfo {
            version: Some(openai.into()),
            etag: Some("v1".into()),
            latency_ms: 1,
        }),
        store: Ok(plan.catalog.clone()),
        store_latency_ms: 1,
    }
}

fn quiet(state: &DownloadState) -> DownloadHooks<'_> {
    DownloadHooks {
        state,
        on_progress: &|_| {},
        on_status: &|_| {},
        on_log: &|_| {},
    }
}

fn source_job<'a>(url: &'a str, dest: &'a Path, hooks: &'a DownloadHooks<'a>) -> Sources<'a> {
    Sources {
        probe_mode: ProbeMode::Interactive,
        openai_url: url,
        dest,
        hooks,
        exact_version: None,
        on_source: &|_| {},
    }
}

#[test]
fn only_unpinned_downloads_without_checkpoints_use_a_grace_period() {
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("test.msix");
    let state = DownloadState::default();
    let hooks = quiet(&state);
    let mut job = source_job("", &dest, &hooks);
    for (initial, pinned, expected) in [
        (ProbeMode::Interactive, None, ProbeMode::Interactive),
        (ProbeMode::Interactive, Some(VERSION), ProbeMode::Complete),
        (ProbeMode::Complete, None, ProbeMode::Complete),
    ] {
        job.probe_mode = initial;
        job.exact_version = pinned;
        let probe = |mode| {
            assert_eq!(mode, expected);
            Err(AppError::network("test"))
        };
        let err = job.select(probe, &mut || Ok(None)).unwrap_err();
        assert_eq!(err.code, "NETWORK_ERROR");
    }
}

#[test]
fn interrupted_equal_version_download_preserves_sparse_progress_and_original_error() {
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("test.msix");
    let plan = make_store_plan(String::new(), VERSION, b"abcdef");
    let meta = SegmentsMeta {
        total: 6,
        etag: "v1".into(),
        segments: partition_range(3, 6, 2),
    };
    let bytes = serde_json::to_vec(&meta).unwrap();
    fs::write(dest.with_extension("part"), b"abc...").unwrap();
    fs::write(dest.with_extension("part.etag"), "v1").unwrap();
    fs::write(segments_meta_path(&dest), &bytes).unwrap();
    let mut replies = vec![("head ", NO_HEAD)];
    replies.extend([("range: bytes=3-", UNAVAILABLE); 4]);
    let (url, server) = scripted_server(replies);
    let state = DownloadState::default();
    let hooks = quiet(&state);
    let error = source_job(&url, &dest, &hooks)
        .run(
            |_| Ok(report(VERSION, &plan)),
            &|_| panic!("must not request a Store plan"),
            || panic!("unexpected registration query"),
        )
        .unwrap_err();
    assert_eq!(error.code, "NETWORK_ERROR");
    assert!(error.hint.contains("3 bytes") || error.hint.contains("3 字节"));
    assert_eq!(fs::read(dest.with_extension("part")).unwrap(), b"abc...");
    assert_eq!(fs::read(dest.with_extension("part.etag")).unwrap(), b"v1");
    assert_eq!(fs::read(segments_meta_path(&dest)).unwrap(), bytes);
    server.join().unwrap();
}

#[test]
fn missing_alternate_is_probed_in_full_if_the_first_source_fails_before_progress() {
    for first in [PackageSource::Store, PackageSource::OpenAi] {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("test.msix");
        let (url, server) = scripted_server(vec![
            ("head ", NO_HEAD),
            (
                "get ",
                if first == PackageSource::OpenAi {
                    NOT_FOUND
                } else {
                    FULL
                },
            ),
        ]);
        let (store_url, store_server) = scripted_server(if first == PackageSource::OpenAi {
            vec![("get ", FULL)]
        } else {
            vec![]
        });
        let plan = make_store_plan(store_url, VERSION, b"abcdef");
        let state = DownloadState::default();
        let hooks = quiet(&state);
        let mut probes = Vec::new();
        let result = source_job(&url, &dest, &hooks).run(
            |mode| {
                probes.push(mode);
                let mut r = report(VERSION, &plan);
                if mode == ProbeMode::Interactive {
                    match first {
                        PackageSource::OpenAi => r.store = Err("timeout".into()),
                        PackageSource::Store => r.openai = Err("timeout".into()),
                    }
                }
                Ok(r)
            },
            &|_| {
                if first == PackageSource::Store {
                    Err(AppError::network("SFS offline"))
                } else {
                    Ok(plan.clone())
                }
            },
            || Ok(None),
        );
        assert_eq!(probes, [ProbeMode::Interactive, ProbeMode::Complete]);
        assert_eq!(result.unwrap(), 6);
        assert_eq!(fs::read(&dest).unwrap(), b"abcdef");
        server.join().unwrap();
        store_server.join().unwrap();
    }
}

#[test]
fn delayed_newer_store_release_can_rescue_a_failed_unpinned_cdn_download() {
    for (cdn, version, pinned, allowed) in [
        (Some(VERSION), NEWER, None, true),
        (None, NEWER, None, true),
        (Some(VERSION), NEWER, Some(VERSION), false),
        (Some(VERSION), "1.0.0.0", None, false),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("test.msix");
        let (url, server) = scripted_server(vec![("head ", NO_HEAD), ("get ", NOT_FOUND)]);
        let (store_url, store_server) = scripted_server(if allowed {
            vec![("get ", FULL)]
        } else {
            vec![]
        });
        let plan = make_store_plan(store_url, version, b"abcdef");
        let state = DownloadState::default();
        let hooks = quiet(&state);
        let mut job = source_job(&url, &dest, &hooks);
        job.exact_version = pinned;
        let mut calls = 0;
        let result = job.run(
            |_| {
                calls += 1;
                let mut sources = report(VERSION, &plan);
                sources.openai.as_mut().unwrap().version = cdn.map(str::to_owned);
                if calls == 1 {
                    sources.store = Err("timeout".into());
                }
                Ok(sources)
            },
            &|entry| {
                assert!(allowed);
                assert_eq!(entry.unwrap().version, NEWER);
                Ok(plan.clone())
            },
            || panic!("unexpected registration query"),
        );
        if allowed {
            assert_eq!(result.unwrap(), 6);
            assert!(dest.with_extension("sha256").is_file());
        } else {
            assert_eq!(result.unwrap_err().code, "NETWORK_ERROR");
            assert!(!dest.exists());
        }
        server.join().unwrap();
        store_server.join().unwrap();
    }
}

#[test]
fn equal_version_fallback_resolves_store_before_switching_and_keeps_original_failure() {
    for store_available in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("test.msix");
        let (url, server) = scripted_server(vec![("head ", NO_HEAD), ("get ", NOT_FOUND)]);
        let (store_url, store_server) = scripted_server(if store_available {
            vec![("get ", FULL)]
        } else {
            vec![]
        });
        let plan = make_store_plan(store_url, VERSION, b"abcdef");
        let state = DownloadState::default();
        let hooks = quiet(&state);
        let result = source_job(&url, &dest, &hooks).run(
            |_| Ok(report(VERSION, &plan)),
            &|_| {
                if store_available {
                    Ok(plan.clone())
                } else {
                    Err(AppError::new("STORE_SYNC_MISMATCH", "", ""))
                }
            },
            || panic!("unexpected registration query"),
        );
        if store_available {
            assert_eq!(result.unwrap(), 6);
            assert_eq!(fs::read(&dest).unwrap(), b"abcdef");
            assert!(dest.with_extension("sha256").is_file());
        } else {
            let error = result.unwrap_err();
            assert_eq!(error.code, "NETWORK_ERROR");
            assert!(error.hint.contains("HTTP 404"));
        }
        server.join().unwrap();
        store_server.join().unwrap();
    }
}

#[test]
fn both_sources_retry_the_original_probe_and_resume_from_the_same_offset_on_ties() {
    for original in [PackageSource::Store, PackageSource::OpenAi] {
        for recovers in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let dest = dir.path().join("test.msix");
            let mut replies = Vec::new();
            if recovers {
                if original == PackageSource::OpenAi {
                    replies.push(("head ", NO_HEAD));
                }
                replies.push(("range: bytes=3-", RESUME));
            }
            let (url, server) = scripted_server(replies);
            let plan = make_store_plan(url.clone(), VERSION, b"abcdef");
            let tag = match original {
                PackageSource::Store => plan.checkpoint_prefix(),
                PackageSource::OpenAi => "v1".into(),
            };
            fs::write(dest.with_extension("part"), b"abc").unwrap();
            fs::write(dest.with_extension("part.etag"), &tag).unwrap();
            let mut probes = 0;
            let state = DownloadState::default();
            let events = Mutex::new(Vec::new());
            let hooks = DownloadHooks {
                on_status: &|event| events.lock().unwrap().push(event),
                ..quiet(&state)
            };
            let result = source_job(&url, &dest, &hooks).run(
                |mode| {
                    assert_eq!(mode, crate::store::ProbeMode::Complete);
                    probes += 1;
                    let mut current = report(VERSION, &plan);
                    if probes == 1 || !recovers {
                        match original {
                            PackageSource::Store => current.store = Err("offline".into()),
                            PackageSource::OpenAi => current.openai = Err("offline".into()),
                        }
                    }
                    Ok(current)
                },
                &|_| {
                    assert_eq!(original, PackageSource::Store);
                    assert!(recovers);
                    Ok(plan.clone())
                },
                || panic!("unexpected registration query"),
            );
            let events = events.lock().unwrap();
            assert_eq!(events[0].phase, DownloadPhase::Retrying);
            assert_eq!(events[0].saved, 3);
            assert!(events[0].delay_ms > 0);
            if recovers {
                assert_eq!(events[1].phase, DownloadPhase::Transferring);
                assert_eq!(probes, 2);
                assert_eq!(result.unwrap(), 6);
                assert_eq!(fs::read(&dest).unwrap(), b"abcdef");
            } else {
                assert_eq!(probes, 3);
                assert_eq!(result.unwrap_err().code, "NETWORK_ERROR");
                assert_eq!(fs::read(dest.with_extension("part")).unwrap(), b"abc");
                assert_eq!(part_etag(&dest).unwrap(), Some(tag));
            }
            server.join().unwrap();
        }
    }
}

#[test]
fn confirmed_newer_source_restarts_without_sending_the_other_sources_validator() {
    for newer in [PackageSource::Store, PackageSource::OpenAi] {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("test.msix");
        let store_newer = newer == PackageSource::Store;
        let mut replies = vec![];
        if !store_newer {
            replies.push(("head ", NO_HEAD));
        }
        replies.push(("get ", FULL));
        let (url, server) = scripted_server(replies);
        let plan = make_store_plan(
            url.clone(),
            if store_newer { NEWER } else { VERSION },
            b"abcdef",
        );
        let tag = if store_newer {
            "v1".into()
        } else {
            plan.checkpoint_prefix()
        };
        fs::write(dest.with_extension("part"), b"old").unwrap();
        fs::write(dest.with_extension("part.etag"), tag).unwrap();
        let state = DownloadState::default();
        let hooks = quiet(&state);
        let mut job = source_job(&url, &dest, &hooks);
        let check = |DownloadSource {
                         source, version, ..
                     }: DownloadSource<'_>| {
            assert_eq!(source, newer);
            assert_eq!(version, NEWER);
        };
        job.on_source = &check;
        job.run(
            |_| Ok(report(if store_newer { VERSION } else { NEWER }, &plan)),
            &|_| Ok(plan.clone()),
            || Ok(None),
        )
        .unwrap();
        assert_eq!(fs::read(&dest).unwrap(), b"abcdef");
        server.join().unwrap();
    }
}

#[test]
fn store_fallback_obeys_version_registration_and_error_guards() {
    let plan = make_store_plan(String::new(), NEWER, b"abcdef");
    let state = DownloadState::default();
    let hooks = quiet(&state);
    for (error, candidate, local, exact) in [
        ("STORE_SYNC_MISMATCH", VERSION, Some(VERSION), None),
        ("NETWORK_ERROR", VERSION, Some(NEWER), None),
        ("NETWORK_ERROR", VERSION, None, Some(NEWER)),
        ("NETWORK_ERROR", "2.0", None, None),
        ("NETWORK_ERROR", "2.0.0.70000", None, None),
        ("IO_ERROR", VERSION, None, None),
        ("PAUSED", VERSION, None, None),
        ("CANCELLED", VERSION, None, None),
        ("HASH_MISMATCH", VERSION, None, None),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("test.msix");
        let mut job = source_job("", &dest, &hooks);
        job.exact_version = exact;
        job.on_source = &|_| panic!("unexpected fallback");
        let result = job.run(
            |_| Ok(report(candidate, &plan)),
            &|_| Err(AppError::new(error, "", "original")),
            || Ok(local.map(str::to_owned)),
        );
        assert_eq!(result.unwrap_err().hint, "original");
    }
}

#[test]
fn store_plan_and_transfer_outages_fall_back_only_without_progress() {
    for (plan_error, partial, local) in [
        (Some("STORE_SYNC_MISMATCH"), false, None),
        (Some("STORE_BAD_URL"), false, None),
        (Some("STORE_BAD_SIZE"), false, None),
        (None, false, Some("1.0.0.0")),
        (None, true, None),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("test.msix");
        let (url, server) = scripted_server(if partial {
            vec![]
        } else {
            vec![("head ", NO_HEAD), ("get ", FULL)]
        });
        let store_replies = if plan_error.is_some() {
            vec![]
        } else if partial {
            vec![("range: bytes=3-", UNAVAILABLE); 4]
        } else {
            vec![("get ", NOT_FOUND)]
        };
        let (store_url, store_server) = scripted_server(store_replies);
        let plan = make_store_plan(store_url, NEWER, b"abcdef");
        if partial {
            fs::write(dest.with_extension("part"), b"abc").unwrap();
            fs::write(dest.with_extension("part.etag"), plan.checkpoint_prefix()).unwrap();
        }
        let state = DownloadState::default();
        let hooks = quiet(&state);
        let result = source_job(&url, &dest, &hooks).run(
            |_| Ok(report(VERSION, &plan)),
            &|_| {
                if let Some(code) = plan_error {
                    Err(AppError::new(code, "", ""))
                } else {
                    Ok(plan.clone())
                }
            },
            || Ok(local.map(str::to_owned)),
        );
        if partial {
            assert_eq!(result.unwrap_err().code, "NETWORK_ERROR");
            assert_eq!(fs::read(dest.with_extension("part")).unwrap(), b"abc");
        } else {
            assert_eq!(result.unwrap(), 6);
            assert_eq!(fs::read(&dest).unwrap(), b"abcdef");
        }
        server.join().unwrap();
        store_server.join().unwrap();
    }
}

fn write_cached_package(dest: &Path) -> u64 {
    let mut archive = zip::ZipWriter::new(File::create(dest).unwrap());
    archive
        .start_file("AppxManifest.xml", zip::write::SimpleFileOptions::default())
        .unwrap();
    write!(archive, r#"<Package><Identity Name="OpenAI.Codex" Version="{VERSION}" ProcessorArchitecture="x64" Publisher="CN={EXPECTED_PUBLISHER_CN}"/></Package>"#).unwrap();
    archive
        .start_file(
            "payload",
            zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored),
        )
        .unwrap();
    archive
        .write_all(&vec![0; crate::verify::MIN_PACKAGE_BYTES as usize])
        .unwrap();
    archive.finish().unwrap().metadata().unwrap().len()
}

#[test]
fn interactive_cache_reuse_checks_the_same_report_as_source_selection() {
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("test.msix");
    let size = write_cached_package(&dest);
    let state = DownloadState::default();
    let hooks = quiet(&state);
    let mut job = source_job("", &dest, &hooks);
    let cached = AtomicBool::new(false);
    let record = |s: DownloadSource<'_>| cached.store(s.cached, Ordering::SeqCst);
    job.on_source = &record;
    let current = make_store_plan(String::new(), VERSION, b"abcdef");
    let bytes = job
        .run(
            |_| Ok(report(VERSION, &current)),
            &|_| panic!("the cached package is current"),
            || panic!("unexpected fallback"),
        )
        .unwrap();
    assert_eq!(bytes, size);
    assert!(cached.swap(false, Ordering::SeqCst));

    // A late, newer Store catalog supersedes both the CDN and the local file.
    let (url, server) = scripted_server(vec![("get ", FULL)]);
    let newer = make_store_plan(url, NEWER, b"abcdef");
    let mut calls = 0;
    let bytes = job
        .run(
            |_| {
                calls += 1;
                Ok(report(VERSION, &newer))
            },
            &|entry| {
                assert_eq!(entry.unwrap().version, NEWER);
                Ok(newer.clone())
            },
            || panic!("unexpected fallback"),
        )
        .unwrap();
    assert_eq!(calls, 1);
    assert!(!cached.load(Ordering::SeqCst));
    assert_eq!(bytes, 6);
    assert_eq!(fs::read(&dest).unwrap(), b"abcdef");
    server.join().unwrap();
}

#[test]
fn store_failure_reuses_matching_complete_openai_package_without_a_get() {
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("test.msix");
    let size = write_cached_package(&dest);
    let plan = make_store_plan(String::new(), NEWER, b"abcdef");
    let state = DownloadState::default();
    let hooks = quiet(&state);
    let mut job = source_job("", &dest, &hooks);
    job.on_source = &|DownloadSource {
                          source,
                          version,
                          cached,
                      }| {
        assert_eq!(source, PackageSource::OpenAi);
        assert_eq!(version, VERSION);
        assert!(cached);
    };
    let bytes = job
        .run(
            |_| Ok(report(VERSION, &plan)),
            &|_| Err(AppError::network("offline")),
            || Ok(None),
        )
        .unwrap();
    assert_eq!(bytes, size);

    fs::write(dest.with_extension("part"), []).unwrap();
    let reused = job
        .run(
            |_| Ok(report(VERSION, &plan)),
            &|_| Err(AppError::network("offline")),
            || Ok(None),
        )
        .unwrap();
    assert_eq!(reused, size);
    assert!(!dest.with_extension("part").exists());

    // The Store range probe can succeed and preallocate the entire file before
    // the first real worker request fails. No useful bytes have been written.
    let (url, server) = scripted_server(vec![
        ("range: bytes=0-0", "206 Partial Content\r\nContent-Range: bytes 0-0/16777216\r\nContent-Length: 1\r\nConnection: close\r\n\r\na"),
        ("range: bytes=", NOT_FOUND),
    ]);
    let mut delivery = make_store_plan(url, NEWER, b"abcdef");
    delivery.size = MIN_PARALLEL_BYTES;
    delivery.catalog.max_download_bytes = delivery.size;
    let reused = AtomicBool::new(false);
    let record = |DownloadSource {
                      source,
                      version,
                      cached,
                  }: DownloadSource<'_>| {
        if source == PackageSource::OpenAi {
            assert_eq!(version, VERSION);
            assert!(cached);
            reused.store(true, Ordering::SeqCst);
        }
    };
    job.on_source = &record;
    let bytes = job
        .run(
            |_| Ok(report(VERSION, &delivery)),
            &|_| Ok(delivery.clone()),
            || Ok(None),
        )
        .unwrap();
    assert!(reused.load(Ordering::SeqCst));
    assert_eq!(bytes, size);
    assert!(!dest.with_extension("part").exists());
    server.join().unwrap();
}

#[test]
fn a_versionless_cdn_cannot_override_a_pinned_store_target_or_reuse_a_changed_etag() {
    for (exact_version, tag) in [(Some(NEWER), "v1"), (None, "old")] {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("test.msix");
        fs::write(dest.with_extension("part"), b"abc").unwrap();
        fs::write(dest.with_extension("part.etag"), tag).unwrap();
        let (url, server) = scripted_server(vec![("get ", FULL)]);
        let plan = make_store_plan(url, NEWER, b"abcdef");
        let state = DownloadState::default();
        let hooks = quiet(&state);
        let mut job = source_job("", &dest, &hooks);
        job.exact_version = exact_version;
        job.run(
            |_| {
                let mut sources = report(VERSION, &plan);
                sources.openai.as_mut().unwrap().version = None;
                Ok(sources)
            },
            &|_| Ok(plan.clone()),
            || panic!("unexpected fallback"),
        )
        .unwrap();
        assert_eq!(fs::read(&dest).unwrap(), b"abcdef");
        assert!(dest.with_extension("sha256").is_file());
        server.join().unwrap();
    }
}

#[test]
fn get_only_proxies_validate_the_origin_and_resume_even_without_a_version_header() {
    for status in [
        NO_HEAD,
        "501 Not Implemented\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
    ] {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("test.msix");
        fs::write(dest.with_extension("part"), b"abc").unwrap();
        fs::write(dest.with_extension("part.etag"), "v1").unwrap();
        let (url, server) = scripted_server(vec![
            ("head ", status),
            ("range: bytes=0-0", "206 Partial Content\r\nContent-Range: bytes 0-0/6\r\nContent-Length: 1\r\nETag: v1\r\nConnection: close\r\n\r\na"),
            ("head ", status),
            ("range: bytes=3-", RESUME),
        ]);
        let plan = make_store_plan(String::new(), NEWER, b"abcdef");
        let state = DownloadState::default();
        let hooks = quiet(&state);
        source_job(&url, &dest, &hooks)
            .run(
                |_| {
                    let meta = interruptible(crate::cdn::probe(&url, true), &state, None)??;
                    assert!(meta.success());
                    assert_eq!(meta.length, 6);
                    let mut sources = report(VERSION, &plan);
                    sources.openai.as_mut().unwrap().version = meta.version;
                    Ok(sources)
                },
                &|_| panic!("the other source cannot prove it is newer"),
                || Ok(None),
            )
            .unwrap();
        assert_eq!(fs::read(&dest).unwrap(), b"abcdef");
        server.join().unwrap();
    }
}

#[cfg(windows)]
#[test]
fn an_exclusive_metadata_lock_never_turns_a_resume_into_a_full_overwrite() {
    use std::os::windows::fs::OpenOptionsExt;
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("test.msix");
    let part = dest.with_extension("part");
    let metadata = segments_meta_path(&dest);
    let record = serde_json::to_vec(&SegmentsMeta {
        total: 6,
        etag: "v1".into(),
        segments: partition_range(3, 6, 2),
    })
    .unwrap();
    fs::write(&part, b"abc...").unwrap();
    fs::write(&metadata, &record).unwrap();
    let lock = OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&metadata)
        .unwrap();
    let url = crate::download::tests::spawn_test_server(Arc::new(b"abcdef".to_vec()), true);
    let state = DownloadState::default();
    for connections in [1, 2] {
        let result = run_download_inner(
            &url,
            &dest,
            &quiet(&state),
            ParallelConfig {
                connections,
                min_parallel_bytes: 1,
            },
        );
        assert_eq!(result.unwrap_err().code, "IO_ERROR");
    }
    drop(lock);
    assert_eq!(fs::read(&part).unwrap(), b"abc...");
    assert_eq!(fs::read(&metadata).unwrap(), record);
    assert_eq!(resumed_bytes(&dest), 3);
}

#[cfg(windows)]
#[test]
fn a_readable_but_locked_segment_map_preserves_noncontiguous_bytes() {
    use std::os::windows::fs::OpenOptionsExt;
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("test.msix");
    let part = dest.with_extension("part");
    let metadata = segments_meta_path(&dest);
    let mut segments = partition_range(3, 6, 2);
    segments.last_mut().unwrap().cursor = 6;
    let record = serde_json::to_vec(&SegmentsMeta {
        total: 6,
        etag: "v1".into(),
        segments,
    })
    .unwrap();
    fs::write(&part, b"abc.ef").unwrap();
    fs::write(&metadata, &record).unwrap();
    let lock = OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(&metadata)
        .unwrap();
    let state = DownloadState::default();
    let smaller = "200 OK\r\nContent-Length: 4\r\nETag: v2\r\nConnection: close\r\n\r\n";
    let larger = "200 OK\r\nContent-Length: 10\r\nETag: v2\r\nConnection: close\r\n\r\n";
    for (connections, response) in [
        (1, ("range: bytes=3-", RESUME)),
        (2, ("head ", smaller)),
        (2, ("head ", larger)),
    ] {
        let (url, server) = scripted_server(vec![response]);
        let result = run_download_inner(
            &url,
            &dest,
            &quiet(&state),
            ParallelConfig {
                connections,
                min_parallel_bytes: 1,
            },
        );
        assert_eq!(result.unwrap_err().code, "IO_ERROR");
        assert_eq!(fs::read(&part).unwrap(), b"abc.ef");
        assert_eq!(fs::read(&metadata).unwrap(), record);
        assert_eq!(resumed_bytes(&dest), 5);
        server.join().unwrap();
    }
    drop(lock);
}

#[cfg(windows)]
#[test]
fn a_locked_validator_keeps_the_original_bytes_when_the_server_ignores_range() {
    use std::os::windows::fs::OpenOptionsExt;
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("test.msix");
    let part = dest.with_extension("part");
    let tag = dest.with_extension("part.etag");
    fs::write(&part, b"abc").unwrap();
    fs::write(&tag, "old").unwrap();
    let _lock = OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(&tag)
        .unwrap();
    let state = DownloadState::default();
    let head = "200 OK\r\nContent-Length: 6\r\nETag: v1\r\nConnection: close\r\n\r\n";
    for (connections, reply) in [(1, ("range: bytes=3-", FULL)), (2, ("head ", head))] {
        let (url, server) = scripted_server(vec![reply]);
        let result = run_download_inner(
            &url,
            &dest,
            &quiet(&state),
            ParallelConfig {
                connections,
                min_parallel_bytes: 1,
            },
        );
        assert_eq!(result.unwrap_err().code, "IO_ERROR");
        assert_eq!(fs::read(&part).unwrap(), b"abc");
        assert_eq!(fs::read(&tag).unwrap(), b"old");
        assert!(!segments_meta_path(&dest).exists());
        server.join().unwrap();
    }
}

#[cfg(windows)]
#[test]
fn pause_and_disk_errors_preserve_equal_version_checkpoints_without_switching() {
    use std::os::windows::fs::OpenOptionsExt;
    for pause in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("test.msix");
        let part = dest.with_extension("part");
        let tag = dest.with_extension("part.etag");
        let metadata = segments_meta_path(&dest);
        let record = serde_json::to_vec(&SegmentsMeta {
            total: 6,
            etag: "v1".into(),
            segments: partition_range(3, 6, 2),
        })
        .unwrap();
        fs::write(&part, b"abc...").unwrap();
        fs::write(&tag, "v1").unwrap();
        fs::write(&metadata, &record).unwrap();
        let lock = (!pause).then(|| {
            OpenOptions::new()
                .read(true)
                .share_mode(1)
                .open(&part)
                .unwrap()
        });
        let (url, server) = scripted_server(vec![("head ", NO_HEAD), ("range: bytes=3-", RESUME)]);
        let state = DownloadState::default();
        let plan = make_store_plan(String::new(), VERSION, b"abcdef");
        let hooks = DownloadHooks {
            on_status: &|event| {
                if pause && event.phase == DownloadPhase::Fallback {
                    state.paused.store(true, Ordering::SeqCst);
                    state.cancel.store(true, Ordering::SeqCst);
                }
            },
            ..quiet(&state)
        };
        let result = source_job(&url, &dest, &hooks).run(
            |_| Ok(report(VERSION, &plan)),
            &|_| panic!("non-network failures must not switch sources"),
            || Ok(None),
        );
        drop(lock);
        assert_eq!(
            result.unwrap_err().code,
            if pause { "PAUSED" } else { "IO_ERROR" }
        );
        assert_eq!(fs::read(&part).unwrap(), b"abc...");
        assert_eq!(fs::read(&tag).unwrap(), b"v1");
        assert_eq!(fs::read(&metadata).unwrap(), record);
        server.join().unwrap();
    }
}

#[test]
fn pausing_cancels_inflight_cdn_and_store_metadata_requests() {
    for store in [false, true] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/metadata", listener.local_addr().unwrap());
        let state = Arc::new(DownloadState::default());
        let control = Arc::clone(&state);
        let (release, wait) = std::sync::mpsc::channel();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let first = BufReader::new(&stream).lines().next().unwrap().unwrap();
            assert!(first.starts_with(if store { "POST " } else { "HEAD " }));
            control.paused.store(true, Ordering::SeqCst);
            control.cancel.store(true, Ordering::SeqCst);
            let start = Instant::now();
            let _ = wait.recv_timeout(Duration::from_secs(2));
            start.elapsed()
        });
        let result = if store {
            let plan = make_store_plan(String::new(), NEWER, b"abcdef");
            let client = reqwest::Client::builder().no_proxy().build().unwrap();
            let task = crate::store::resolve_store_download_plan_with_bases(
                &client,
                &url,
                &url,
                "x64",
                Some(plan.catalog),
            );
            interruptible(task, &state, None).map(|_| ())
        } else {
            interruptible(crate::cdn::probe(&url, true), &state, None).map(|_| ())
        };
        let _ = release.send(());
        assert_eq!(result.unwrap_err().code, "PAUSED");
        assert!(server.join().unwrap() < Duration::from_secs(1));
    }
}

#[test]
fn stalled_response_headers_time_out_and_retry_the_saved_range() {
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("test.msix");
    fs::write(dest.with_extension("part"), b"abc").unwrap();
    fs::write(dest.with_extension("part.etag"), "v1").unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/stalled", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let request = || {
            let (stream, _) = listener.accept().unwrap();
            let headers = BufReader::new(&stream)
                .lines()
                .map(Result::unwrap)
                .take_while(|line| !line.is_empty())
                .collect::<Vec<_>>()
                .join("\n")
                .to_lowercase();
            assert!(headers.contains("range: bytes=3-"));
            assert!(headers.contains("if-range: v1"));
            stream
        };
        let _stalled = request();
        let mut retry = request();
        write!(retry, "HTTP/1.1 {RESUME}").unwrap();
    });
    let start = Instant::now();
    let state = DownloadState::default();
    let hooks = DownloadHooks {
        on_status: &|event| {
            if event.phase == DownloadPhase::Retrying {
                assert_eq!(event.saved, 3);
                assert_eq!(event.retry, 1);
                assert!(start.elapsed() >= READ_STALL_TIMEOUT);
            }
        },
        ..quiet(&state)
    };
    run_download_inner(
        &url,
        &dest,
        &hooks,
        ParallelConfig {
            connections: 1,
            min_parallel_bytes: 1,
        },
    )
    .unwrap();
    assert_eq!(fs::read(&dest).unwrap(), b"abcdef");
    server.join().unwrap();
}

#[test]
fn versioned_openai_release_url_resumes_across_distinct_etags_and_falls_back_on_404() {
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("ChatGPT-x64.msix");
    let plan = make_store_plan(String::new(), "26.1215.1.0", b"abcdef");

    // 1. Versioned release URL responds 200 with its own ETag ("ver-tag" != rolling "v1"),
    //    writes openai:<ver>:<wire_etag> checkpoint, and resumes even after rolling URL advances!
    let (base, server) = scripted_server(vec![
        (
            "head /resume/codex-app-prod/releases/26.1218.14179.0/chatgpt-x64.msix",
            "200 OK\r\nContent-Length: 6\r\nAccept-Ranges: bytes\r\nETag: \"ver-tag\"\r\nConnection: close\r\n\r\n",
        ),
        (
            "head /resume/codex-app-prod/releases/26.1218.14179.0/chatgpt-x64.msix",
            NO_HEAD,
        ),
        (
            "range: bytes=3-",
            "206 Partial Content\r\nContent-Range: bytes 3-5/6\r\nContent-Length: 3\r\nETag: \"ver-tag\"\r\nConnection: close\r\n\r\ndef",
        ),
    ]);
    let rolling_url = format!("{base}/codex-app-prod/ChatGPT-x64.msix");
    let tag = "openai:26.1218.14179.0:\"ver-tag\"";
    fs::write(dest.with_extension("part"), b"abc").unwrap();
    fs::write(dest.with_extension("part.etag"), tag).unwrap();

    let state = DownloadState::default();
    let hooks = quiet(&state);
    let mut job = source_job(&rolling_url, &dest, &hooks);
    job.exact_version = Some("26.1218.14179.0");
    // Rolling latest URL has ALREADY moved on to 26.1225.9999.0 with ETag "newer-tag"!
    let bytes = job
        .run(
            |_| {
                Ok(DualSourceReport {
                    openai: Ok(OpenAiSourceInfo {
                        version: Some("26.1225.9999.0".into()),
                        etag: Some("\"newer-tag\"".into()),
                        latency_ms: 1,
                    }),
                    store: Ok(plan.catalog.clone()),
                    store_latency_ms: 1,
                })
            },
            &|_| panic!("must not use Store when versioned OpenAI URL serves pinned target"),
            || Ok(None),
        )
        .unwrap();
    assert_eq!(bytes, 6);
    assert_eq!(fs::read(&dest).unwrap(), b"abcdef");
    server.join().unwrap();

    // 2. If versioned URL returns 404 before progress, transparently fall back to rolling URL
    let dest_fallback = dir.path().join("fallback.msix");
    let (fb_base, fb_server) = scripted_server(vec![
        (
            "head /resume/codex-app-prod/releases/26.1218.14179.0/chatgpt-x64.msix",
            NOT_FOUND,
        ),
        ("head /resume/codex-app-prod/chatgpt-x64.msix", NO_HEAD),
        ("get /resume/codex-app-prod/chatgpt-x64.msix", FULL),
    ]);
    let fb_rolling = format!("{fb_base}/codex-app-prod/ChatGPT-x64.msix");
    let got = source_job(&fb_rolling, &dest_fallback, &hooks)
        .run(
            |_| Ok(report("26.1218.14179.0", &plan)),
            &|_| panic!("must fall back to rolling OpenAI URL before Store"),
            || Ok(None),
        )
        .unwrap();
    assert_eq!(got, 6);
    assert_eq!(fs::read(&dest_fallback).unwrap(), b"abcdef");
    fb_server.join().unwrap();

    // 3. Pinned fresh download (0 bytes saved) does NOT send a duplicate HEAD probe in try_versioned_openai
    let dest_fresh = dir.path().join("fresh-pinned.msix");
    let (fresh_base, fresh_server) = scripted_server(vec![
        (
            "head /resume/codex-app-prod/releases/26.1218.14179.0/chatgpt-x64.msix",
            "200 OK\r\nContent-Length: 6\r\nAccept-Ranges: none\r\nETag: \"ver-tag\"\r\nConnection: close\r\n\r\n",
        ),
        (
            "head /resume/codex-app-prod/releases/26.1218.14179.0/chatgpt-x64.msix",
            NO_HEAD,
        ),
        (
            "get /resume/codex-app-prod/releases/26.1218.14179.0/chatgpt-x64.msix",
            FULL,
        ),
    ]);
    let fresh_rolling = format!("{fresh_base}/codex-app-prod/ChatGPT-x64.msix");
    let mut fresh_job = source_job(&fresh_rolling, &dest_fresh, &hooks);
    fresh_job.exact_version = Some("26.1218.14179.0");
    let fresh_bytes = fresh_job
        .run(
            |_| {
                Ok(DualSourceReport {
                    openai: Ok(OpenAiSourceInfo {
                        version: Some("26.1225.9999.0".into()),
                        etag: Some("\"newer-tag\"".into()),
                        latency_ms: 1,
                    }),
                    store: Ok(plan.catalog.clone()),
                    store_latency_ms: 1,
                })
            },
            &|_| panic!("must not use Store"),
            || Ok(None),
        )
        .unwrap();
    assert_eq!(fresh_bytes, 6);
    fresh_server.join().unwrap();
}

#[test]
fn halfway_versioned_checkpoint_finishes_across_upstream_rollout_unless_already_installed() {
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("halfway.msix");
    let total = MIN_PARALLEL_BYTES;
    let done = total - 3;
    let part_path = dest.with_extension("part");
    let f = File::create(&part_path).unwrap();
    f.set_len(total).unwrap();
    drop(f);
    let meta = SegmentsMeta {
        total,
        etag: String::from("openai:26.1218.14179.0:\"ver-tag\""),
        segments: vec![SegmentRecord {
            start: 0,
            cursor: done,
            end: total,
        }],
    };
    let meta_json = serde_json::to_vec(&meta).unwrap();
    fs::write(segments_meta_path(&dest), meta_json).unwrap();

    let (base, server) = scripted_server(vec![
        (
            "head /resume/codex-app-prod/releases/26.1218.14179.0/chatgpt-x64.msix",
            "200 OK\r\nContent-Length: 16777216\r\nAccept-Ranges: bytes\r\nETag: \"ver-tag\"\r\nConnection: close\r\n\r\n",
        ),
        (
            "head /resume/codex-app-prod/releases/26.1218.14179.0/chatgpt-x64.msix",
            NO_HEAD,
        ),
        (
            "range: bytes=16777213-",
            "206 Partial Content\r\nContent-Range: bytes 16777213-16777215/16777216\r\nContent-Length: 3\r\nETag: \"ver-tag\"\r\nConnection: close\r\n\r\nxyz",
        ),
    ]);
    let rolling_url = format!("{base}/codex-app-prod/ChatGPT-x64.msix");
    let plan = make_store_plan(String::new(), "26.1225.9999.0", b"abcdef");
    let state = DownloadState::default();
    let hooks = quiet(&state);
    let reported_newer = Mutex::new(None);
    let mut halfway_job = source_job(&rolling_url, &dest, &hooks);
    let capture = |src: DownloadSource<'_>| {
        *reported_newer.lock().unwrap() = src.newer_available.map(str::to_owned);
    };
    halfway_job.on_source = &capture;
    let bytes = halfway_job
        .run(
            |_| Ok(report("26.1225.9999.0", &plan)),
            &|_| panic!("must preserve >=50% checkpoint via versioned OpenAI URL"),
            || Ok(Some(String::from("26.1210.1.0"))),
        )
        .unwrap();
    assert_eq!(bytes, total);
    assert_eq!(
        reported_newer.lock().unwrap().as_deref(),
        Some("26.1225.9999.0")
    );
    server.join().unwrap();

    // Single-stream .part with 9 MiB out of 24 MiB (<50%, even though file_len == bytes >= 8 MiB)
    // must NOT be treated as >=50%; it upgrades cleanly to the newer release!
    let dest_single_under = dir.path().join("single-under-half.msix");
    let single_under_part = dest_single_under.with_extension("part");
    let under_bytes = 9 * 1024 * 1024;
    let f_under = File::create(&single_under_part).unwrap();
    f_under.set_len(under_bytes).unwrap();
    drop(f_under);
    let ver_tag = "openai:26.1218.14179.0:\"ver-tag\"";
    fs::write(dest_single_under.with_extension("part.etag"), ver_tag).unwrap();

    let (u_base, u_server) = scripted_server(vec![
        (
            "head /resume/codex-app-prod/releases/26.1218.14179.0/chatgpt-x64.msix",
            "200 OK\r\nContent-Length: 25165824\r\nAccept-Ranges: bytes\r\nETag: \"ver-tag\"\r\nConnection: close\r\n\r\n",
        ),
        (
            "head /resume/codex-app-prod/releases/26.1225.9999.0/chatgpt-x64.msix",
            "200 OK\r\nContent-Length: 6\r\nAccept-Ranges: none\r\nETag: \"new-ver\"\r\nConnection: close\r\n\r\n",
        ),
        (
            "head /resume/codex-app-prod/releases/26.1225.9999.0/chatgpt-x64.msix",
            NO_HEAD,
        ),
        (
            "get /resume/codex-app-prod/releases/26.1225.9999.0/chatgpt-x64.msix",
            FULL,
        ),
    ]);
    let u_rolling = format!("{u_base}/codex-app-prod/ChatGPT-x64.msix");
    let u_got = source_job(&u_rolling, &dest_single_under, &hooks)
        .run(
            |_| Ok(report("26.1225.9999.0", &plan)),
            &|_| panic!("must download newer OpenAI release when single-stream part is <50%"),
            || Ok(None),
        )
        .unwrap();
    assert_eq!(u_got, 6);
    assert_eq!(fs::read(&dest_single_under).unwrap(), b"abcdef");
    u_server.join().unwrap();
}
