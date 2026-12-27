use super::*;
use std::cmp::Ordering::*;
use std::io::{BufRead, BufReader};
use std::net::TcpListener;
use std::sync::Arc;

#[test]
fn throttled_workers_share_deadlines_and_can_pause() {
    let state = DownloadState::default();
    assert!(state.throttle(1024).is_ok());
    assert!(state.next_slot.lock().unwrap().is_none());
    state.limit.store(1024, Ordering::Relaxed);
    state.paused.store(true, Ordering::SeqCst);
    state.cancel.store(true, Ordering::SeqCst);
    assert!(matches!(state.throttle(1024), Err(AttemptFailure::Terminal(e)) if e.code == "PAUSED"));
    let first = state.next_slot.lock().unwrap().unwrap();
    assert!(state.throttle(1024).is_err());
    assert_eq!(
        state
            .next_slot
            .lock()
            .unwrap()
            .unwrap()
            .duration_since(first),
        Duration::from_secs(1)
    );
}

#[test]
fn version_compare() {
    assert_eq!(
        cmp_versions("26.1007.2314.0", "1.2025.301.0"),
        Some(Greater)
    );
    assert_eq!(cmp_versions("1.2.0", "1.2.0.0"), Some(Equal));
    assert_eq!(cmp_versions("v1.5.0", "1.4.0"), Some(Greater));
    assert_eq!(cmp_versions("V1.4.0", "v1.4.0"), Some(Equal));
    assert_eq!(cmp_versions("1.2.3.4", "1.2.10.0"), Some(Less));
    assert_eq!(cmp_versions("1.x", "1.0"), None);
    assert_eq!(cmp_versions("v", "1.0.0"), None);
}

#[test]
fn retryable_statuses_and_interruptible_backoff() {
    assert!(is_retryable_http_status(408));
    assert!(is_retryable_http_status(429));
    assert!(is_retryable_http_status(502));
    assert!(is_retryable_http_status(504));
    assert!(!is_retryable_http_status(403));
    assert!(!is_retryable_http_status(404));

    let st = DownloadState::default();
    assert!(wait_backoff_or_cancel(&st, Duration::from_millis(20)).is_ok());

    st.paused.store(true, Ordering::SeqCst);
    st.cancel.store(true, Ordering::SeqCst);
    let err = wait_backoff_or_cancel(&st, Duration::from_secs(5)).unwrap_err();
    assert_eq!(err.code, "PAUSED");
}

#[test]
fn stalled_request_is_transient_and_sibling_abort_is_prompt() {
    let state = DownloadState::default();
    let pending = std::future::pending::<reqwest::Result<()>>;
    let result = watched(pending(), &state, None, Duration::from_millis(120));
    assert!(matches!(result, Err(AttemptFailure::Transient(e)) if e.code == "NETWORK_ERROR"));
    let abort = AtomicBool::new(true);
    let result = watched(pending(), &state, Some(&abort), READ_STALL_TIMEOUT);
    assert!(matches!(result, Err(AttemptFailure::Terminal(e)) if e.code == "CANCELLED"));
}

#[test]
fn pause_interrupts_pending_headers_including_range_retry_and_parallel_workers() {
    for (connections, rejected) in [(1, false), (1, true), (2, false)] {
        let tmp = tempfile::tempdir().unwrap();
        let dest = tmp.path().join("pause.msix");
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/headers", listener.local_addr().unwrap());
        let state = Arc::new(DownloadState::default());
        let control = Arc::clone(&state);
        if rejected {
            fs::write(dest.with_extension("part"), b"abc").unwrap();
            fs::write(dest.with_extension("part.etag"), "v1").unwrap();
        }
        let (release, wait) = std::sync::mpsc::channel();
        let server = std::thread::spawn(move || {
            if connections > 1 {
                handle_test_conn(listener.accept().unwrap().0, b"12345678", true);
            }
            if rejected {
                let (mut stream, _) = listener.accept().unwrap();
                let headers = BufReader::new(&stream)
                    .lines()
                    .map(Result::unwrap)
                    .take_while(|l| !l.is_empty())
                    .collect::<Vec<_>>();
                assert!(headers
                    .iter()
                    .any(|h| h.to_lowercase().contains("range: bytes=3-")));
                stream.write_all(b"HTTP/1.1 416 Invalid Range\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
            }
            let mut held = Vec::new();
            for _ in 0..connections {
                let (stream, _) = listener.accept().unwrap();
                let headers: Vec<_> = BufReader::new(&stream)
                    .lines()
                    .map(Result::unwrap)
                    .take_while(|l| !l.is_empty())
                    .collect();
                assert!(headers[0].starts_with("GET "));
                held.push(stream);
            }
            control.paused.store(true, Ordering::SeqCst);
            control.cancel.store(true, Ordering::SeqCst);
            let start = Instant::now();
            let _ = wait.recv_timeout(Duration::from_secs(2));
            start.elapsed()
        });
        let hooks = DownloadHooks {
            state: &state,
            on_progress: &|_| {},
            on_status: &|_| {},
            on_log: &|_| {},
        };
        let cfg = ParallelConfig {
            connections,
            min_parallel_bytes: 1,
        };
        let err = run_download_inner(&url, &dest, &hooks, cfg).unwrap_err();
        let _ = release.send(());
        assert_eq!(err.code, "PAUSED");
        assert!(server.join().unwrap() < Duration::from_secs(1));
        if rejected {
            assert_eq!(fs::read(dest.with_extension("part")).unwrap(), b"abc");
        }
    }
}

#[test]
fn partitions_and_validates_segments() {
    let segs = partition_range(100, 1100, 4);
    assert_eq!(segs.len(), 5);
    let meta = SegmentsMeta {
        total: 1100,
        etag: "\"v1\"".into(),
        segments: segs,
    };
    assert!(meta.is_valid_for(1100, "\"v1\""));
    assert!(!meta.is_valid_for(1100, "\"v2\""));
    assert_eq!(meta.downloaded_bytes(), 100);
}

fn handle_test_conn(stream: std::net::TcpStream, data: &[u8], support_range: bool) {
    let mut reader = BufReader::new(&stream);
    let mut req_line = String::new();
    if reader.read_line(&mut req_line).is_err() || req_line.is_empty() {
        return;
    }
    let is_head = req_line.starts_with("HEAD ");
    let mut range_hdr: Option<String> = None;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            if k.eq_ignore_ascii_case("range") {
                range_hdr = Some(v.trim().to_string());
            }
        }
    }
    let mut out = &stream;
    let total = data.len();
    if is_head {
        let accept = if support_range { "bytes" } else { "none" };
        let hdr = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {total}\r\nETag: \"test-etag-1\"\r\nAccept-Ranges: {accept}\r\nConnection: close\r\n\r\n"
            );
        let _ = out.write_all(hdr.as_bytes());
        return;
    }
    let parsed_range = range_hdr
        .as_deref()
        .filter(|_| support_range)
        .and_then(|s| s.strip_prefix("bytes="))
        .and_then(|r| r.split_once('-'));
    if let Some((s_str, e_str)) = parsed_range {
        let start: usize = s_str.parse().unwrap_or(0);
        let end: usize = if e_str.is_empty() {
            total - 1
        } else {
            e_str.parse().unwrap_or(total - 1).min(total - 1)
        };
        let slice = &data[start..=end];
        let len = slice.len();
        let hdr = format!(
                "HTTP/1.1 206 Partial Content\r\nContent-Length: {len}\r\nContent-Range: bytes {start}-{end}/{total}\r\nETag: \"test-etag-1\"\r\nConnection: close\r\n\r\n"
            );
        let _ = out.write_all(hdr.as_bytes());
        let _ = out.write_all(slice);
        return;
    }
    let hdr = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {total}\r\nETag: \"test-etag-1\"\r\nConnection: close\r\n\r\n"
        );
    let _ = out.write_all(hdr.as_bytes());
    let _ = out.write_all(data);
}

pub(super) fn spawn_test_server(data: Arc<Vec<u8>>, support_range: bool) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let data = Arc::clone(&data);
            std::thread::spawn(move || handle_test_conn(stream, &data, support_range));
        }
    });
    format!("http://{addr}/ChatGPT-x64.msix")
}

#[test]
fn parallel_download_and_single_fallback_match_exact_bytes() {
    let payload: Arc<Vec<u8>> = Arc::new((0..300_000u32).map(|i| (i % 251) as u8).collect());
    let tmp = std::env::temp_dir().join(format!("chatgpt-dl-test-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();

    // 1. 分段并发下载校验字节完全一致
    let url_parallel = spawn_test_server(Arc::clone(&payload), true);
    let dest1 = tmp.join("parallel.msix");
    let st = DownloadState::default();
    let events = Mutex::new(Vec::new());
    let hooks = DownloadHooks {
        state: &st,
        on_progress: &|_| {},
        on_status: &|event| events.lock().unwrap().push(event.phase),
        on_log: &|_| {},
    };
    let n1 = run_download_inner(
        &url_parallel,
        &dest1,
        &hooks,
        ParallelConfig {
            connections: 4,
            min_parallel_bytes: 64 * 1024,
        },
    )
    .unwrap();
    assert_eq!(n1, payload.len() as u64);
    assert_eq!(fs::read(&dest1).unwrap(), *payload);
    assert!(!segments_meta_path(&dest1).exists());
    assert!(events.lock().unwrap().is_empty());

    // 2. 不支持 Range 的服务器自动无缝回退到单流下载并完整落盘
    let url_single = spawn_test_server(Arc::clone(&payload), false);
    let dest2 = tmp.join("fallback.msix");
    let n2 = run_download_inner(
        &url_single,
        &dest2,
        &hooks,
        ParallelConfig {
            connections: 4,
            min_parallel_bytes: 64 * 1024,
        },
    )
    .unwrap();
    assert_eq!(n2, payload.len() as u64);
    assert_eq!(fs::read(&dest2).unwrap(), *payload);
    assert_eq!(
        *events.lock().unwrap(),
        [DownloadPhase::Fallback, DownloadPhase::Transferring]
    );

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn single_stream_fallback_reuses_only_contiguous_bytes() {
    let payload = Arc::new((0..64_000).map(|n| (n % 251) as u8).collect::<Vec<_>>());
    let url = spawn_test_server(Arc::clone(&payload), true);
    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("fallback.msix");
    let mut sparse = vec![0; payload.len()];
    sparse[..2000].copy_from_slice(&payload[..2000]);
    fs::write(dest.with_extension("part"), sparse).unwrap();
    // A crash may have saved the segment map before replacing a stale tag.
    fs::write(dest.with_extension("part.etag"), "stale").unwrap();
    let mut segments = partition_range(0, payload.len() as u64, 4);
    segments[0].cursor = 2000;
    segments[2].cursor = segments[2].end;
    let meta = SegmentsMeta {
        total: payload.len() as u64,
        etag: "\"test-etag-1\"".into(),
        segments,
    };
    fs::write(
        segments_meta_path(&dest),
        serde_json::to_vec(&meta).unwrap(),
    )
    .unwrap();
    let first = AtomicU64::new(u64::MAX);
    let transitions = Mutex::new(Vec::new());
    let hooks = DownloadHooks {
        state: &DownloadState::default(),
        on_status: &|event| transitions.lock().unwrap().push(event),
        on_log: &|_| {},
        on_progress: &|p| {
            first.fetch_min(p.downloaded, Ordering::Relaxed);
        },
    };
    run_download_inner(
        &url,
        &dest,
        &hooks,
        ParallelConfig {
            connections: 4,
            min_parallel_bytes: MIN_PARALLEL_BYTES,
        },
    )
    .unwrap();
    assert_eq!(first.load(Ordering::Relaxed), 2000);
    let transitions = transitions.lock().unwrap();
    assert_eq!(transitions.len(), 2);
    assert_eq!(transitions[0].phase, DownloadPhase::Fallback);
    assert_eq!(transitions[0].saved, 2000);
    assert_eq!(transitions[1].phase, DownloadPhase::Transferring);
    assert_eq!(fs::read(&dest).unwrap(), *payload);
    assert_eq!(
        read_etag(&dest.with_extension("etag")).unwrap().as_deref(),
        Some("\"test-etag-1\"")
    );
    assert!(!dest.with_extension("part.etag").exists());
}

#[test]
fn unreadable_or_truncated_checkpoint_does_not_claim_progress() {
    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("truncated.msix");
    let path = segments_meta_path(&dest);
    fs::write(dest.with_extension("part"), [0; 10]).unwrap();
    let meta = SegmentsMeta {
        total: 1024,
        etag: "one".into(),
        segments: partition_range(100, 1024, 4),
    };
    fs::write(&path, serde_json::to_vec(&meta).unwrap()).unwrap();
    assert_eq!(resumed_bytes(&dest), 0);
    fs::write(&path, [0xff]).unwrap();
    assert_eq!(resumed_bytes(&dest), 0);
}

// Script the wire responses and check the actual range requested after each
// failure. A successful final hash alone would not catch a full re-download.
pub(super) fn scripted_server(
    replies: Vec<(&'static str, &'static str)>,
) -> (String, std::thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/resume", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        for (expected, response) in replies {
            let (mut stream, _) = listener.accept().unwrap();
            let headers = BufReader::new(&stream)
                .lines()
                .map(Result::unwrap)
                .take_while(|line| !line.is_empty())
                .collect::<Vec<_>>()
                .join("\n")
                .to_lowercase();
            assert!(headers.contains(expected), "{headers}");
            if expected == "get " {
                assert!(!headers.contains("\nrange:"));
            }
            write!(stream, "HTTP/1.1 {response}").unwrap();
        }
    });
    (url, server)
}

pub(super) const UNAVAILABLE: &str =
    "503 Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
pub(super) const NO_HEAD: &str =
    "405 Method Not Allowed\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";

#[test]
fn transient_probes_retry_missing_ranges_and_fallback_waits_for_body() {
    let probe_errors = vec![
        ("head ", UNAVAILABLE),
        ("head ", UNAVAILABLE),
        ("head ", "200 OK\r\nContent-Length: 16\r\nETag: \"v1\"\r\nAccept-Ranges: bytes\r\nConnection: close\r\n\r\n"),
        ("range: bytes=2-7", "206 Partial Content\r\nContent-Length: 6\r\nContent-Range: bytes 2-7/16\r\nETag: \"v1\"\r\nConnection: close\r\n\r\n234567"),
    ];
    let fallback_errors = vec![
        ("head ", NO_HEAD),
        ("range: bytes=2-", UNAVAILABLE),
        ("range: bytes=2-", "206 Partial Content\r\nContent-Length: 14\r\nContent-Range: bytes 2-15/16\r\nETag: \"v1\"\r\nConnection: close\r\n\r\n"),
        ("range: bytes=2-", "206 Partial Content\r\nContent-Length: 14\r\nContent-Range: bytes 2-15/16\r\nETag: \"v1\"\r\nConnection: close\r\n\r\n23456789abcdef"),
    ];
    let no_prefix = vec![
        ("head ", "501 Not Implemented\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"),
        ("get ", UNAVAILABLE),
        ("get ", "200 OK\r\nContent-Length: 16\r\nETag: \"v2\"\r\nConnection: close\r\n\r\n"),
        ("get ", "200 OK\r\nContent-Length: 16\r\nETag: \"v2\"\r\nConnection: close\r\n\r\n0123456789abcdef"),
    ];
    for (prefix, replies) in [(2, probe_errors), (2, fallback_errors), (0, no_prefix)] {
        let (url, server) = scripted_server(replies);
        let tmp = tempfile::tempdir().unwrap();
        let dest = tmp.path().join("resume.msix");
        let part = dest.with_extension("part");
        let bytes = if prefix == 2 {
            b"01......89abcdef"
        } else {
            b"........89abcdef"
        };
        fs::write(&part, bytes).unwrap();
        fs::write(dest.with_extension("part.etag"), "\"v1\"").unwrap();
        let mut segments = partition_range(0, 16, 2);
        segments[0].cursor = prefix;
        segments[1].cursor = 16;
        let meta = SegmentsMeta {
            total: 16,
            etag: "\"v1\"".into(),
            segments,
        };
        fs::write(
            segments_meta_path(&dest),
            serde_json::to_vec(&meta).unwrap(),
        )
        .unwrap();
        let retries = AtomicUsize::new(0);
        let hooks = DownloadHooks {
            state: &DownloadState::default(),
            on_progress: &|_| {},
            on_status: &|event| {
                if event.phase == DownloadPhase::Retrying {
                    retries.fetch_add(1, Ordering::Relaxed);
                    assert_eq!(event.saved, 8 + prefix);
                    assert_eq!(resumed_bytes(&dest), event.saved);
                    assert_eq!(fs::read(&part).unwrap(), bytes);
                    assert_eq!(part_etag(&dest).unwrap().as_deref(), Some("\"v1\""));
                }
            },
            on_log: &|_| {},
        };
        let cfg = ParallelConfig {
            connections: 4,
            min_parallel_bytes: 1,
        };
        run_download_inner(&url, &dest, &hooks, cfg).unwrap();
        assert_eq!(retries.load(Ordering::Relaxed), 2);
        assert_eq!(fs::read(&dest).unwrap(), b"0123456789abcdef");
        assert!(!segments_meta_path(&dest).exists());
        server.join().unwrap();
    }
}

#[test]
fn rejected_range_then_failed_full_fetch_keeps_sequential_bytes() {
    for rejected in [
        "416 Range Not Satisfiable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        "206 Partial Content\r\nContent-Length: 3\r\nContent-Range: bytes 3-5/6\r\nETag: \"other\"\r\nConnection: close\r\n\r\ndef",
        "206 Partial Content\r\nContent-Length: 3\r\nContent-Range: bytes 3-4/6\r\nETag: \"v1\"\r\nConnection: close\r\n\r\ndef",
    ] {
        let (url, server) = scripted_server(vec![
            ("range: bytes=3-", rejected),
            ("get ", UNAVAILABLE),
        ]);
        let tmp = tempfile::tempdir().unwrap();
        let dest = tmp.path().join("sequential.msix");
        fs::write(dest.with_extension("part"), b"abc").unwrap();
        fs::write(dest.with_extension("part.etag"), "\"v1\"").unwrap();
        let state = DownloadState::default();
        let hooks = DownloadHooks {
            state: &state,
            on_progress: &|_| {},
            on_log: &|_| {},
            on_status: &|event| {
                assert_eq!(event.phase, DownloadPhase::Retrying);
                assert_eq!(event.saved, 3);
                state.paused.store(true, Ordering::SeqCst);
                state.cancel.store(true, Ordering::SeqCst);
            },
        };
        let cfg = ParallelConfig { connections: 1, min_parallel_bytes: 1 };
        assert_eq!(run_download_inner(&url, &dest, &hooks, cfg).unwrap_err().code, "PAUSED");
        assert_eq!(fs::read(dest.with_extension("part")).unwrap(), b"abc");
        assert_eq!(part_etag(&dest).unwrap().as_deref(), Some("\"v1\""));
        server.join().unwrap();
    }
}

#[test]
fn transient_failure_reports_saved_prefix_and_waits_for_data_or_pause() {
    for pause in [false, true] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/recover", listener.local_addr().unwrap());
        let payload = b"previous-bytes-plus-new-data";
        let prefix = b"previous-bytes";
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            for line in BufReader::new(&stream).lines() {
                if line.unwrap().is_empty() {
                    break;
                }
            }
            stream
                .write_all(
                    b"HTTP/1.1 503 Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                )
                .unwrap();
            drop(stream);
            if !pause {
                handle_test_conn(listener.accept().unwrap().0, payload, true);
            }
        });
        let tmp = tempfile::tempdir().unwrap();
        let dest = tmp.path().join("resume.msix");
        fs::write(dest.with_extension("part"), prefix).unwrap();
        fs::write(dest.with_extension("part.etag"), "\"test-etag-1\"").unwrap();
        let state = DownloadState::default();
        let events = Mutex::new(Vec::new());
        let hooks = DownloadHooks {
            state: &state,
            on_log: &|_| {},
            on_progress: &|_| {},
            on_status: &|event| {
                events.lock().unwrap().push(event);
                if pause && event.phase == DownloadPhase::Retrying {
                    state.paused.store(true, Ordering::SeqCst);
                    state.cancel.store(true, Ordering::SeqCst);
                }
            },
        };
        let cfg = ParallelConfig {
            connections: 1,
            min_parallel_bytes: 1,
        };
        let result = run_download_inner(&url, &dest, &hooks, cfg);
        let events = events.lock().unwrap();
        assert_eq!(events[0].phase, DownloadPhase::Retrying);
        assert_eq!(events[0].retry, 1);
        assert!(events[0].delay_ms > 0);
        assert_eq!(events[0].saved, prefix.len() as u64);
        if pause {
            assert_eq!(result.unwrap_err().code, "PAUSED");
            assert_eq!(events.len(), 1);
            assert_eq!(fs::read(dest.with_extension("part")).unwrap(), prefix);
        } else {
            assert_eq!(result.unwrap(), payload.len() as u64);
            assert_eq!(events.len(), 2);
            assert_eq!(events[1].phase, DownloadPhase::Transferring);
            assert!(events[1].saved > events[0].saved);
            assert_eq!(events[1].delay_ms, 0);
            assert_eq!(fs::read(&dest).unwrap(), payload);
        }
        server.join().unwrap();
    }
}

#[test]
fn repeated_416_is_bounded_and_preserves_previous_package() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/package", listener.local_addr().unwrap());
    let hits = Arc::new(AtomicUsize::new(0));
    let hits_server = hits.clone();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten().take(20) {
            let mut reader = BufReader::new(&stream);
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let head = line.starts_with("HEAD ");
            loop {
                line.clear();
                if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                    break;
                }
            }
            let response = if head {
                hits_server.fetch_add(1, Ordering::Relaxed);
                "HTTP/1.1 200 OK\r\nContent-Length: 64000\r\nAccept-Ranges: bytes\r\nETag: \"new\"\r\nConnection: close\r\n\r\n"
            } else {
                "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            };
            let _ = stream.write_all(response.as_bytes());
        }
    });
    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("keep.msix");
    fs::write(&dest, b"previous").unwrap();
    fs::write(dest.with_extension("etag"), "old").unwrap();
    let statuses = Mutex::new(Vec::new());
    let hooks = DownloadHooks {
        state: &DownloadState::default(),
        on_progress: &|_| {},
        on_status: &|event| statuses.lock().unwrap().push(event),
        on_log: &|_| {},
    };
    let result = run_download_inner(
        &url,
        &dest,
        &hooks,
        ParallelConfig {
            connections: 4,
            min_parallel_bytes: 1,
        },
    );
    assert_eq!(result.unwrap_err().code, "NETWORK_ERROR");
    let statuses = statuses.lock().unwrap();
    assert_eq!(statuses.len(), MAX_CONSECUTIVE_RETRIES as usize);
    for (n, event) in statuses.iter().enumerate() {
        assert_eq!(event.phase, DownloadPhase::Restarting);
        assert_eq!(event.retry, n as u32 + 1);
        assert_eq!(event.max_retries, MAX_TOTAL_RETRIES);
        assert!(event.delay_ms > 0);
        assert_eq!(event.saved, 0);
    }
    assert_eq!(
        hits.load(Ordering::Relaxed),
        MAX_CONSECUTIVE_RETRIES as usize + 1
    );
    assert_eq!(fs::read(&dest).unwrap(), b"previous");
    assert_eq!(
        read_etag(&dest.with_extension("etag")).unwrap().as_deref(),
        Some("old")
    );
}

#[test]
fn pause_and_resume_retain_verified_segment_boundaries() {
    let payload = Arc::new((0..300_000).map(|n| (n % 251) as u8).collect::<Vec<_>>());
    let url = spawn_test_server(Arc::clone(&payload), true);
    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("paused.msix");
    let state = DownloadState::default();
    let hooks = DownloadHooks {
        state: &state,
        on_status: &|_| {},
        on_log: &|_| {},
        on_progress: &|p| {
            if p.downloaded > 0 {
                state.paused.store(true, Ordering::SeqCst);
                state.cancel.store(true, Ordering::SeqCst);
            }
        },
    };
    let cfg = ParallelConfig {
        connections: 4,
        min_parallel_bytes: 1,
    };
    assert_eq!(
        run_download_inner(&url, &dest, &hooks, cfg)
            .unwrap_err()
            .code,
        "PAUSED"
    );
    assert!(resumed_bytes(&dest) > 0);
    let resume = DownloadHooks {
        state: &DownloadState::default(),
        on_status: &|_| {},
        on_log: &|_| {},
        on_progress: &|_| {},
    };
    run_download_inner(&url, &dest, &resume, cfg).unwrap();
    assert_eq!(fs::read(&dest).unwrap(), *payload);
}

#[test]
fn download_only_space_credits_matching_progress_and_never_sparse_reservations() {
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("ChatGPT-arm64.msix");
    let part = dest.with_extension("part");
    let mib = 1024 * 1024;
    let mut head = crate::cdn::Metadata {
        status: 200,
        version: None,
        etag: Some("\"current\"".into()),
        length: 32 * mib,
        ranges: true,
        latency_ms: 10,
    };
    let file = File::create(&part).unwrap();
    file.set_len(30 * mib).unwrap();
    fs::write(dest.with_extension("part.etag"), "\"old\"").unwrap();
    assert_eq!(download_space(&dest, Some(&head)), DOWNLOAD_DRIVE_BYTES);
    fs::write(dest.with_extension("part.etag"), "\"current\"").unwrap();
    assert_eq!(download_space(&dest, Some(&head)), 66 * mib);
    assert_eq!(download_space(&dest, None), DOWNLOAD_DRIVE_BYTES);
    head.ranges = false;
    assert_eq!(download_space(&dest, Some(&head)), DOWNLOAD_DRIVE_BYTES);
    head.ranges = true;
    file.set_len(head.length).unwrap();
    drop(file);
    assert_eq!(download_space(&dest, Some(&head)), DOWNLOAD_DRIVE_BYTES);
    let checkpoint = segments_meta_path(&dest);
    fs::write(&checkpoint, "damaged").unwrap();
    assert_eq!(download_space(&dest, Some(&head)), DOWNLOAD_DRIVE_BYTES);
    let mut saved = SegmentsMeta {
        total: head.length,
        etag: "\"old\"".into(),
        segments: vec![
            SegmentRecord {
                start: 0,
                cursor: 14 * mib,
                end: 16 * mib,
            },
            SegmentRecord {
                start: 16 * mib,
                cursor: 31 * mib,
                end: 32 * mib,
            },
        ],
    };
    fs::write(&checkpoint, serde_json::to_vec(&saved).unwrap()).unwrap();
    assert_eq!(download_space(&dest, Some(&head)), DOWNLOAD_DRIVE_BYTES);
    saved.etag = "\"current\"".into();
    fs::write(&checkpoint, serde_json::to_vec(&saved).unwrap()).unwrap();
    assert_eq!(download_space(&dest, Some(&head)), 67 * mib);
    fs::rename(&part, &dest).unwrap();
    assert_eq!(download_space(&dest, None), 0);
    fs::write(dest.with_extension("etag"), "\"old\"").unwrap();
    assert_eq!(download_space(&dest, Some(&head)), DOWNLOAD_DRIVE_BYTES);
}

#[test]
fn only_a_space_shortfall_with_a_checkpoint_requires_an_extra_lookup() {
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("test.msix");
    let no_query = |_| panic!("unnecessary network wait");
    for bytes in [b"".as_slice(), b"partial"] {
        fs::write(dest.with_extension("part"), bytes).unwrap();
        assert_eq!(resume_space(&dest, Some(1), || 2, no_query), 2);
    }
    for (tag, expected) in [
        ("v1", crate::store::PackageSource::OpenAi),
        ("store:identity:hash", crate::store::PackageSource::Store),
    ] {
        fs::write(dest.with_extension("part.etag"), tag).unwrap();
        assert_eq!(resume_space(&dest, Some(2), || 2, no_query), 2);
        let required = std::cell::Cell::new(2);
        assert_eq!(
            resume_space(
                &dest,
                Some(1),
                || required.get(),
                |source| {
                    assert_eq!(source, expected);
                    required.set(1);
                }
            ),
            1
        );
    }
}

fn sha256_bytes(data: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(data);
    let mut hex = String::with_capacity(64);
    for b in h.finalize() {
        use std::fmt::Write;
        let _ = write!(hex, "{b:02x}");
    }
    hex
}

pub(super) fn make_store_plan(
    url: String,
    version: &str,
    data: &[u8],
) -> crate::store::StoreDownloadPlan {
    let sha256_hex = sha256_bytes(data);
    let display_url = url.split('?').next().unwrap_or(&url).to_string();
    crate::store::StoreDownloadPlan {
        catalog: crate::store::StoreCatalogEntry {
            package_full_name: format!("OpenAI.Codex_{version}_x64__2p2nqsd0c76g0"),
            version: version.to_string(),
            arch: "x64",
            wu_category_id: "fdf7dba1-a7bc-4592-ad8e-04aa3b974675".into(),
            sha256_hex,
            max_download_bytes: data.len() as u64,
        },
        size: data.len() as u64,
        url,
        display_url,
    }
}

#[test]
fn store_parallel_download_verifies_sha256_writes_sidecar_and_redacts_query_from_logs() {
    let payload: Arc<Vec<u8>> = Arc::new((0..200_000u32).map(|i| ((i * 7) % 251) as u8).collect());
    let base_url = spawn_test_server(Arc::clone(&payload), true);
    let signed_url = format!("{base_url}?P1=1797840000&P4=topSecretSigToken999");
    let plan = make_store_plan(signed_url, "26.1215.5372.0", &payload);
    let expected_sha = plan.catalog.sha256_hex.clone();
    let expected_ckpt = plan.checkpoint_prefix();

    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("ChatGPT-x64.msix");
    let logs = Mutex::new(String::new());
    let hooks = DownloadHooks {
        state: &DownloadState::default(),
        on_progress: &|p| assert_eq!(p.source, Some("store")),
        on_status: &|_| {},
        on_log: &|line| {
            let mut buf = logs.lock().unwrap();
            buf.push_str(line);
            buf.push('\n');
        },
    };
    let n = run_store_download_inner(
        plan,
        &|| panic!("unexpected SFS URL refresh"),
        &dest,
        &hooks,
        ParallelConfig {
            connections: 4,
            min_parallel_bytes: 32 * 1024,
        },
    )
    .unwrap();
    assert_eq!(n, payload.len() as u64);
    assert_eq!(fs::read(&dest).unwrap(), *payload);
    assert_eq!(
        fs::read_to_string(dest.with_extension("sha256")).unwrap(),
        expected_sha
    );
    assert_eq!(
        read_etag(&dest.with_extension("etag")).unwrap().as_deref(),
        Some(expected_ckpt.as_str())
    );
    let log_text = logs.lock().unwrap();
    assert!(!log_text.contains("topSecretSigToken999"));
}

#[test]
fn store_expired_url_refreshes_and_resumes_same_package_or_restarts_on_version_change() {
    // Part A: Same package + hash -> refreshes expired 403 URL and resumes remaining bytes only
    let payload = b"0123456789abcdef";
    let (expired_url, srv1) = scripted_server(vec![(
        "range: bytes=8-",
        "403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
    )]);
    let (fresh_url, srv2) = scripted_server(vec![(
        "range: bytes=8-",
        "206 Partial Content\r\nContent-Length: 8\r\nContent-Range: bytes 8-15/16\r\nConnection: close\r\n\r\n89abcdef",
    )]);
    let initial_plan = make_store_plan(
        format!("{expired_url}?P4=expiredSig"),
        "26.1215.5372.0",
        payload,
    );
    let refreshed_plan = make_store_plan(
        format!("{fresh_url}?P4=freshSig"),
        "26.1215.5372.0",
        payload,
    );

    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("ChatGPT-x64.msix");
    fs::write(dest.with_extension("part"), &payload[..8]).unwrap();
    fs::write(
        dest.with_extension("part.etag"),
        initial_plan.checkpoint_prefix(),
    )
    .unwrap();

    let refresh_calls = AtomicUsize::new(0);
    let phases = Mutex::new(Vec::new());
    let hooks = DownloadHooks {
        state: &DownloadState::default(),
        on_progress: &|_| {},
        on_status: &|ev| phases.lock().unwrap().push((ev.phase, ev.saved)),
        on_log: &|_| {},
    };
    let done = run_store_download_inner(
        initial_plan,
        &|| {
            refresh_calls.fetch_add(1, Ordering::SeqCst);
            Ok(refreshed_plan.clone())
        },
        &dest,
        &hooks,
        ParallelConfig {
            connections: 1,
            min_parallel_bytes: 1024,
        },
    )
    .unwrap();
    assert_eq!(done, 16);
    assert_eq!(refresh_calls.load(Ordering::SeqCst), 1);
    assert_eq!(fs::read(&dest).unwrap(), payload);
    assert_eq!(phases.lock().unwrap()[0], (DownloadPhase::Retrying, 8));
    srv1.join().unwrap();
    srv2.join().unwrap();

    // Part B: Newer version published during URL refresh -> discards old .part and restarts cleanly
    let new_payload = b"NEW_VERSION_DATA_20B";
    let (expired_url_b, srv_b1) = scripted_server(vec![(
        "range: bytes=8-",
        "401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
    )]);
    let (fresh_url_b, srv_b2) = scripted_server(vec![(
        "get ",
        "200 OK\r\nContent-Length: 20\r\nConnection: close\r\n\r\nNEW_VERSION_DATA_20B",
    )]);
    let old_plan = make_store_plan(expired_url_b, "26.1215.5372.0", payload);
    let newer_plan = make_store_plan(fresh_url_b, "26.1220.100.0", new_payload);
    let dest_b = tmp.path().join("ChatGPT-arm64.msix");
    fs::write(dest_b.with_extension("part"), &payload[..8]).unwrap();
    fs::write(
        dest_b.with_extension("part.etag"),
        old_plan.checkpoint_prefix(),
    )
    .unwrap();
    let phases_b = Mutex::new(Vec::new());
    let hooks_b = DownloadHooks {
        state: &DownloadState::default(),
        on_progress: &|_| {},
        on_status: &|ev| phases_b.lock().unwrap().push((ev.phase, ev.saved)),
        on_log: &|_| {},
    };
    let done_b = run_store_download_inner(
        old_plan,
        &|| Ok(newer_plan.clone()),
        &dest_b,
        &hooks_b,
        ParallelConfig {
            connections: 1,
            min_parallel_bytes: 1024,
        },
    )
    .unwrap();
    assert_eq!(done_b, 20);
    assert_eq!(fs::read(&dest_b).unwrap(), new_payload);
    assert_eq!(
        fs::read_to_string(dest_b.with_extension("sha256")).unwrap(),
        newer_plan.catalog.sha256_hex
    );
    assert_eq!(phases_b.lock().unwrap()[0], (DownloadPhase::Restarting, 0));
    srv_b1.join().unwrap();
    srv_b2.join().unwrap();
}

#[test]
fn store_sha256_mismatch_removes_corrupt_part_and_preserves_existing_package() {
    let expected = vec![0xAAu8; 4096];
    let url = spawn_test_server(Arc::new(vec![0xBBu8; 4096]), true);
    let plan = make_store_plan(url, "26.1215.5372.0", &expected);

    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("ChatGPT-x64.msix");
    fs::write(&dest, b"previous-good-msix").unwrap();

    let hooks = DownloadHooks {
        state: &DownloadState::default(),
        on_progress: &|_| {},
        on_status: &|_| {},
        on_log: &|_| {},
    };
    let err = run_store_download_inner(
        plan,
        &|| panic!("unexpected refresh"),
        &dest,
        &hooks,
        ParallelConfig {
            connections: 2,
            min_parallel_bytes: 1024,
        },
    )
    .unwrap_err();
    assert_eq!(err.code, "HASH_MISMATCH");
    assert!(!dest.with_extension("part").exists());
    assert!(!dest.with_extension("part.etag").exists());
    assert!(!segments_meta_path(&dest).exists());
    assert_eq!(fs::read(&dest).unwrap(), b"previous-good-msix");
}

#[test]
fn slow_trickle_exceeds_per_read_timeout_and_800mb_packages_use_full_8_worker_8mib_layout() {
    let store_len = 855_690_812u64;
    let (lanes, parts) = plan_parallel_layout(store_len, 8);
    assert_eq!(lanes, 8);
    assert_eq!(parts, 103);
    let meta = SegmentsMeta {
        total: store_len,
        etag: "store:pkg:sha".into(),
        segments: partition_range(0, store_len, parts),
    };
    assert!(meta.is_valid_for(store_len, "store:pkg:sha"));

    // The idle deadline resets per chunk so slow streams are not cut off.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/trickle", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(&stream);
        let mut line = String::new();
        loop {
            line.clear();
            if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                break;
            }
        }
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 20\r\nConnection: close\r\n\r\n")
            .unwrap();
        for chunk in [b"aaaa", b"bbbb", b"cccc", b"dddd", b"eeee"] {
            std::thread::sleep(Duration::from_millis(60));
            stream.write_all(chunk).unwrap();
        }
    });

    let client = crate::cdn::download_client().unwrap();
    let st = DownloadState::default();
    let mut resp = watched(client.get(&url).send(), &st, None, READ_STALL_TIMEOUT).unwrap();
    let mut body = Vec::new();
    let stall = Duration::from_millis(200);
    while let Some(chunk) = next_chunk(&mut resp, &st, None, stall).unwrap() {
        body.extend_from_slice(&chunk);
    }
    assert_eq!(body, b"aaaabbbbccccddddeeee");
    server.join().unwrap();
}

fn read_request_range(stream: &std::net::TcpStream) -> Option<(usize, usize)> {
    let mut reader = BufReader::new(stream);
    let mut range = None;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            if k.eq_ignore_ascii_case("range") {
                if let Some(span) = v.trim().strip_prefix("bytes=") {
                    if let Some((s, e)) = span.split_once('-') {
                        let start = s.parse::<usize>().ok();
                        let end = e.parse::<usize>().ok();
                        range = start.zip(end);
                    }
                }
            }
        }
    }
    range
}

#[test]
fn single_segment_transient_drops_reconnect_locally_without_aborting_swarm() {
    let data: Arc<Vec<u8>> = Arc::new((0..1_200_000u32).map(|i| (i % 251) as u8).collect());
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/store.msix", listener.local_addr().unwrap());
    let seg0_hits = Arc::new(AtomicUsize::new(0));
    let seg0_srv = Arc::clone(&seg0_hits);
    let srv_data = Arc::clone(&data);
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let data = Arc::clone(&srv_data);
            let hits = Arc::clone(&seg0_srv);
            std::thread::spawn(move || {
                let mut stream = stream;
                let Some((start, end)) = read_request_range(&stream) else {
                    return;
                };
                let total = data.len();
                let end = end.min(total - 1);
                if end > 0 && start < 300_000 {
                    let hit = hits.fetch_add(1, Ordering::SeqCst);
                    if matches!(hit, 0 | 1 | 3) {
                        let _ = write!(stream, "HTTP/1.1 {UNAVAILABLE}");
                        return;
                    }
                    if hit == 2 {
                        let len = end - start + 1;
                        let hdr = format!(
                            "HTTP/1.1 206 Partial Content\r\nContent-Length: {len}\r\nContent-Range: bytes {start}-{end}/{total}\r\nConnection: close\r\n\r\n"
                        );
                        let _ = stream.write_all(hdr.as_bytes());
                        let _ = stream.write_all(&data[start..start + 270_000]);
                        let _ = stream.flush();
                        let _ = stream.shutdown(std::net::Shutdown::Write);
                        std::thread::sleep(Duration::from_millis(30));
                        return;
                    }
                    assert_eq!(start, 270_000);
                }
                let slice = &data[start..=end];
                let len = slice.len();
                let hdr = format!(
                    "HTTP/1.1 206 Partial Content\r\nContent-Length: {len}\r\nContent-Range: bytes {start}-{end}/{total}\r\nConnection: close\r\n\r\n"
                );
                let _ = stream.write_all(hdr.as_bytes());
                let _ = stream.write_all(slice);
            });
        }
    });

    let plan = make_store_plan(url, "26.1218.5643.0", &data);
    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("ChatGPT-x64.msix");
    let outer_statuses = Mutex::new(Vec::new());
    let logs = Mutex::new(Vec::new());
    let hooks = DownloadHooks {
        state: &DownloadState::default(),
        on_progress: &|_| {},
        on_status: &|ev| outer_statuses.lock().unwrap().push(ev.phase),
        on_log: &|line| logs.lock().unwrap().push(line.to_string()),
    };
    let cfg = ParallelConfig {
        connections: 4,
        min_parallel_bytes: 64 * 1024,
    };
    let written = run_store_download_inner(
        plan,
        &|| panic!("unexpected URL refresh"),
        &dest,
        &hooks,
        cfg,
    )
    .unwrap();

    assert_eq!(written, data.len() as u64);
    assert_eq!(fs::read(&dest).unwrap(), *data);
    assert!(outer_statuses.lock().unwrap().is_empty());
    assert_eq!(seg0_hits.load(Ordering::SeqCst), 5);
    let logs = logs.lock().unwrap();
    let starts = logs.iter().filter(|l| l.contains("range mode")).count();
    assert_eq!(starts, 1);
    assert!(logs.iter().any(|l| l.contains("segment 0 retry")));
}

#[test]
fn sliding_retry_budget_recovers_concurrency_and_protects_sparse_probes() {
    let mib = 1024 * 1024u64;
    let mut ctrl = RetryController::new(8);
    let mut conns = 8usize;
    ctrl.latch_initial(0);

    // Two low-progress outer blips step concurrency down 8 -> 4 -> 2.
    for expected in [4, 2] {
        ctrl.record_progress(0, 0, &mut conns);
        assert!(!ctrl.is_exhausted());
        ctrl.tune_concurrency(0, false, &mut conns);
        assert_eq!(conns, expected);
        ctrl.advance();
    }
    assert_eq!(ctrl.window_retries, 2);

    // Sustained >= 4 MiB rounds step concurrency back up 2 -> 4 -> 8 and reset window.
    let mut saved = 0u64;
    for expected in [4, 8] {
        saved += 8 * mib;
        ctrl.record_progress(saved, 8 * mib, &mut conns);
        assert_eq!(ctrl.window_retries, 0);
        assert_eq!(ctrl.consecutive_retries, 0);
        ctrl.tune_concurrency(8 * mib, false, &mut conns);
        assert_eq!(conns, expected);
        assert_eq!(ctrl.advance(), 1);
    }

    // Large 850+ MiB transfer survives > 8 outer interruptions when making real progress.
    for _ in 0..20 {
        saved += 40 * mib;
        ctrl.record_progress(saved, 40 * mib, &mut conns);
        assert!(!ctrl.is_exhausted());
        ctrl.tune_concurrency(40 * mib, false, &mut conns);
        assert_eq!(conns, 8);
        ctrl.advance();
    }
    assert!(ctrl.total_retries > MAX_TOTAL_RETRIES);

    // Adversarial flip-flopping (600 KiB -> reset to 0) cannot reset high-water window.
    for _ in 1..MAX_TOTAL_RETRIES {
        ctrl.record_progress(600 * 1024, 600 * 1024, &mut conns);
        assert!(!ctrl.is_exhausted());
        ctrl.advance();
    }
    ctrl.record_progress(600 * 1024, 600 * 1024, &mut conns);
    assert!(ctrl.is_exhausted());

    // Sparse checkpoint after >= 3 prior outer retries still retries transient Store probe
    // instead of collapsing to single-stream fallback when consecutive == 0.
    let payload = [0x5Au8; 16];
    let (probe_url, srv) = scripted_server(vec![("range: bytes=0-0", UNAVAILABLE)]);
    let plan = make_store_plan(probe_url, "26.1218.5643.0", &payload);
    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("sparse.msix");
    fs::write(dest.with_extension("part"), b"01......89abcdef").unwrap();
    let tag = plan.checkpoint_prefix();
    fs::write(dest.with_extension("part.etag"), &tag).unwrap();
    let mut segments = partition_range(0, 16, 2);
    segments[0].cursor = 2;
    segments[1].cursor = 16;
    let meta = SegmentsMeta {
        total: 16,
        etag: tag,
        segments,
    };
    let meta_bytes = serde_json::to_vec(&meta).unwrap();
    fs::write(segments_meta_path(&dest), &meta_bytes).unwrap();

    let state = DownloadState::default();
    let hooks = DownloadHooks {
        state: &state,
        on_progress: &|_| {},
        on_status: &|_| {},
        on_log: &|_| {},
    };
    let attempt = Attempt {
        hooks: &hooks,
        retry: 5,
        consecutive: 0,
        before: 10,
        recovering: AtomicBool::new(false),
    };
    let client = crate::store::store_download_client().unwrap();
    let target = ActiveTarget::Store { plan: &plan };
    let cfg = ParallelConfig {
        connections: 4,
        min_parallel_bytes: 1,
    };
    let outcome = run_parallel_or_fallback(client, target, &dest, &attempt, cfg);
    assert!(matches!(
        outcome,
        ParallelOutcome::Failed(AttemptFailure::Transient(_))
    ));
    assert_eq!(fs::read(segments_meta_path(&dest)).unwrap(), meta_bytes);
    srv.join().unwrap();
}
