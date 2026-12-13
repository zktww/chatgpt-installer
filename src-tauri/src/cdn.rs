//! Reuse a connection pool and collapse overlapping probes for the same package.
//! Only successful HEAD responses are cached. Range requests still use If-Range.
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use reqwest::blocking::Client;
use reqwest::header::{ACCEPT_RANGES, CONTENT_LENGTH, ETAG};

use crate::errors::AppError;

const TTL: Duration = Duration::from_secs(30);
static CLIENT: LazyLock<Result<Client, AppError>> = LazyLock::new(|| {
    Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|e| AppError::network(e.to_string()))
});

pub fn client() -> Result<&'static Client, AppError> {
    CLIENT.as_ref().map_err(Clone::clone)
}

#[derive(Clone, Debug)]
pub struct Metadata {
    pub status: u16,
    pub version: Option<String>,
    pub etag: Option<String>,
    pub length: u64,
    pub ranges: bool,
    pub latency_ms: u128,
}

impl Metadata {
    pub fn success(&self) -> bool {
        (200..300).contains(&self.status)
    }
}

// One architecture and one package per process. Never retain arbitrary URLs.
type Cache = Mutex<Option<(String, Instant, Metadata)>>;
static LAST: Cache = Mutex::new(None);

pub fn cached_version(url: &str) -> Option<String> {
    let cache = LAST.lock().ok()?;
    let (key, time, meta) = cache.as_ref()?;
    if key == url && time.elapsed() < TTL {
        meta.version.clone()
    } else {
        None
    }
}

pub fn invalidate(url: &str) {
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if last.as_ref().is_some_and(|(key, _, _)| key == url) {
        *last = None;
    }
}

pub fn probe(url: &str) -> Result<Metadata, AppError> {
    cached_probe(url, &LAST)
}

fn cached_probe(url: &str, cache: &Cache) -> Result<Metadata, AppError> {
    let mut last = cache.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((key, when, meta)) = &*last {
        if key == url && when.elapsed() < TTL {
            return Ok(meta.clone());
        }
    }
    let start = Instant::now();
    let resp = client()?
        .head(url)
        .timeout(Duration::from_secs(15))
        .send()
        .map_err(|e| AppError::network(e.to_string()))?;
    let header = |name: &str| {
        resp.headers()
            .get(name)?
            .to_str()
            .ok()
            .map(str::trim)
            .filter(|s| !s.is_empty())
    };
    let meta = Metadata {
        status: resp.status().as_u16(),
        version: header("x-ms-meta-package_version").map(String::from),
        etag: header(ETAG.as_str()).map(String::from),
        length: header(CONTENT_LENGTH.as_str())
            .and_then(|v| v.parse().ok())
            .unwrap_or(0),
        ranges: !header(ACCEPT_RANGES.as_str()).is_some_and(|s| s.eq_ignore_ascii_case("none")),
        latency_ms: start.elapsed().as_millis(),
    };
    if meta.success() {
        *last = Some((url.into(), Instant::now(), meta.clone()));
    }
    Ok(meta)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;

    #[test]
    fn overlapping_checks_share_one_successful_head_and_expired_entries_refresh() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/package", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            for version in ["1.0", "2.0"] {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(&stream);
                let mut line = String::new();
                loop {
                    line.clear();
                    if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                        break;
                    }
                }
                write!(stream,"HTTP/1.1 200 OK\r\nContent-Length: 120\r\nx-ms-meta-package_version: {version}\r\nConnection: close\r\n\r\n").unwrap();
            }
        });
        let cache = Cache::default();
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    let meta = cached_probe(&url, &cache).unwrap();
                    assert_eq!(meta.version.as_deref(), Some("1.0"));
                    assert_eq!(meta.length, 120);
                });
            }
        });
        cache.lock().unwrap().as_mut().unwrap().1 -= TTL;
        assert_eq!(
            cached_probe(&url, &cache).unwrap().version.as_deref(),
            Some("2.0")
        );
        server.join().unwrap();
    }
}
