//! Atomic streaming model downloader: chunked HTTP into `<dest>.part`,
//! live `AtomicU64` progress, `AtomicBool` cancellation, optional streaming
//! SHA-256 verification, and an atomic rename on success.
//!
//! Strict isolation: this module never imports the platform, UI,
//! application, service, or persistence layers.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use reqwest::StatusCode;
use reqwest::header::{CONTENT_RANGE, RANGE};
use sha2::{Digest, Sha256};
use tokio::fs::{self, OpenOptions};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// Maximum automatic resume retries after transient mid-stream disconnects or
/// 5xx responses (HuggingFace CDN / CloudFront frequently closes long-lived
/// streams mid-body on multi-GB GGUF downloads).
const MAX_DOWNLOAD_RETRIES: u32 = 5;

/// Base backoff between retries in milliseconds (doubled per attempt, capped at
/// 16 s; overridden to 10 ms in unit tests via `download_file_with_backoff`).
const RETRY_BASE_DELAY_MS: u64 = 1_000;
const RETRY_MAX_DELAY_MS: u64 = 16_000;

/// Thread-safe progress handle shared between the downloader and the UI.
#[derive(Debug, Clone)]
pub struct DownloadProgress {
    /// Bytes written so far.
    pub downloaded_bytes: Arc<AtomicU64>,
    /// Expected total bytes (0 until the server reports `Content-Length`).
    pub total_bytes: Arc<AtomicU64>,
    /// Cooperative cancellation flag.
    pub cancel: Arc<AtomicBool>,
}

impl DownloadProgress {
    /// A fresh zeroed progress handle.
    pub fn new() -> Self {
        Self::default()
    }

    /// Completion fraction in `0.0..=1.0` (0 when the total is unknown).
    pub fn fraction(&self) -> f32 {
        let total = self.total_bytes.load(Ordering::Relaxed);
        if total == 0 {
            return 0.0;
        }
        let done = self.downloaded_bytes.load(Ordering::Relaxed);
        (done as f64 / total as f64).clamp(0.0, 1.0) as f32
    }

    /// Request cancellation of the download.
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl Default for DownloadProgress {
    fn default() -> Self {
        Self {
            downloaded_bytes: Arc::new(AtomicU64::new(0)),
            total_bytes: Arc::new(AtomicU64::new(0)),
            cancel: Arc::new(AtomicBool::new(false)),
        }
    }
}

/// Failure modes of [`download_file`] / [`delete_file`].
#[derive(Debug)]
pub enum DownloadError {
    /// HTTP-level failure (bad status, transport error, early disconnect).
    Http(reqwest::Error),
    /// Filesystem failure writing, renaming, or removing files.
    Io(std::io::Error),
    /// The shared `cancel` flag was set mid-download.
    Cancelled,
    /// The streamed SHA-256 digest did not match the expected value.
    ChecksumMismatch {
        /// Expected hex digest.
        expected: String,
        /// Actual hex digest of the received bytes.
        actual: String,
    },
    /// The URL could not be parsed.
    InvalidUrl(String),
}

impl std::fmt::Display for DownloadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Http(err) => write!(f, "download HTTP failure: {err}"),
            Self::Io(err) => write!(f, "download I/O failure: {err}"),
            Self::Cancelled => write!(f, "download cancelled"),
            Self::ChecksumMismatch { expected, actual } => {
                write!(f, "checksum mismatch: expected {expected}, got {actual}")
            }
            Self::InvalidUrl(url) => write!(f, "invalid download URL: {url}"),
        }
    }
}

impl std::error::Error for DownloadError {}

impl From<reqwest::Error> for DownloadError {
    fn from(err: reqwest::Error) -> Self {
        Self::Http(err)
    }
}

impl From<std::io::Error> for DownloadError {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err)
    }
}

/// Lowercase hex encoding of a digest output (sha2 0.11 output arrays do
/// not implement `LowerHex`).
fn to_hex(bytes: &[u8]) -> String {
    let mut hex = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        hex.push_str(&format!("{byte:02x}"));
    }
    hex
}

/// Path of the incomplete staging file for `dest` (`<dest>.part`).
pub fn part_path(dest: &Path) -> PathBuf {
    let mut part = dest.as_os_str().to_owned();
    part.push(".part");
    PathBuf::from(part)
}

/// Parse the total entity size from a `Content-Range: bytes start-end/total`
/// header (returns `None` for `*` or malformed headers).
fn parse_content_range_total(header_value: &str) -> Option<u64> {
    let (_, total_part) = header_value.rsplit_once('/')?;
    total_part.trim().parse::<u64>().ok()
}

/// True for HTTP errors worth retrying (transport/body-decode/timeout/5xx);
/// false for permanent 4xx responses (404, 403, 401, etc.).
fn is_retryable_http_error(err: &reqwest::Error) -> bool {
    if let Some(status) = err.status() {
        status.is_server_error() || status == StatusCode::TOO_MANY_REQUESTS
    } else {
        true
    }
}

/// Sleep up to `delay` while waking every 25 ms to honour cooperative cancel.
async fn cancellable_sleep(delay: Duration, cancel: &AtomicBool) -> Result<(), DownloadError> {
    let step = Duration::from_millis(25);
    let mut remaining = delay;
    while !remaining.is_zero() {
        if cancel.load(Ordering::Relaxed) {
            return Err(DownloadError::Cancelled);
        }
        let nap = remaining.min(step);
        tokio::time::sleep(nap).await;
        remaining = remaining.saturating_sub(nap);
    }
    if cancel.load(Ordering::Relaxed) {
        return Err(DownloadError::Cancelled);
    }
    Ok(())
}

/// Stream-hash a completed file on disk in 64 KiB chunks so resumed multi-part
/// downloads verify their SHA-256 identically to single-shot streams.
async fn sha256_file(path: &Path, cancel: &AtomicBool) -> Result<String, DownloadError> {
    let mut file = fs::File::open(path).await.map_err(DownloadError::Io)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0_u8; 64 * 1024];
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(DownloadError::Cancelled);
        }
        let n = file.read(&mut buf).await.map_err(DownloadError::Io)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(to_hex(&hasher.finalize()))
}

/// Stream `url` into `dest` atomically: bytes go to `<dest>.part`, progress
/// counters update per chunk, the shared cancel flag aborts mid-stream,
/// transient mid-stream disconnects automatically resume via HTTP `Range`, an
/// optional SHA-256 is verified over the completed bytes, and the part file
/// is renamed into place only on full success. On cancellation, non-retryable
/// errors, or checksum/size mismatch the part file is removed; exhausted
/// retryable failures and earlier crashed/cancelled attempts keep a plausible
/// `.part` so a later manual `download_file` call can resume via `Range`.
pub async fn download_file(
    url: &str,
    dest: &Path,
    expected_sha256: Option<&str>,
    progress: DownloadProgress,
) -> Result<PathBuf, DownloadError> {
    download_file_with_backoff(
        url,
        dest,
        expected_sha256,
        progress,
        RETRY_BASE_DELAY_MS,
        RETRY_MAX_DELAY_MS,
    )
    .await
}

async fn download_file_with_backoff(
    url: &str,
    dest: &Path,
    expected_sha256: Option<&str>,
    progress: DownloadProgress,
    base_delay_ms: u64,
    max_delay_ms: u64,
) -> Result<PathBuf, DownloadError> {
    let parsed = reqwest::Url::parse(url).map_err(|_| DownloadError::InvalidUrl(url.to_owned()))?;
    let part = part_path(dest);

    if progress.cancel.load(Ordering::Relaxed) {
        return Err(DownloadError::Cancelled);
    }

    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)
            .await
            .map_err(DownloadError::Io)?;
    }

    // HTTP/1.1 + TCP keepalive + bounded read timeout avoids HuggingFace CDN
    // HTTP/2 mid-stream resets ("error decoding response body") and lets
    // stalled sockets fail fast into a Range resume.
    let client = reqwest::Client::builder()
        .http1_only()
        .tcp_keepalive(Some(Duration::from_secs(30)))
        .connect_timeout(Duration::from_secs(30))
        .read_timeout(Duration::from_secs(60))
        .user_agent("essencia/0.1")
        .build()
        .map_err(DownloadError::Http)?;

    let mut written: u64 = 0;
    let mut attempt: u32 = 0;
    // Keep a plausible leftover `.part` from an earlier cancelled or crashed
    // attempt so a manual retry resumes via `Range` instead of re-downloading
    // from byte 0; remove it only when it is obviously not resumable (empty,
    // or longer than the expected total — a stale `Range` past EOF is handled
    // as HTTP 416 inside the loop).
    if let Ok(meta) = fs::metadata(&part).await {
        let part_len = meta.len();
        let expected_total = progress.total_bytes.load(Ordering::Relaxed);
        if part_len == 0 || (expected_total > 0 && part_len > expected_total) {
            remove_part(&part).await;
        } else {
            written = part_len;
            progress.downloaded_bytes.store(part_len, Ordering::Relaxed);
        }
    }

    loop {
        if progress.cancel.load(Ordering::Relaxed) {
            remove_part(&part).await;
            return Err(DownloadError::Cancelled);
        }

        let mut req = client.get(parsed.clone());
        if written > 0 {
            req = req.header(RANGE, format!("bytes={written}-"));
        }

        let response = match req.send().await {
            Ok(resp) => resp,
            Err(err) => {
                if attempt < MAX_DOWNLOAD_RETRIES && is_retryable_http_error(&err) {
                    attempt += 1;
                    let delay_ms = base_delay_ms
                        .saturating_mul(1_u64 << (attempt - 1).min(4))
                        .min(max_delay_ms);
                    if let Err(cancel_err) =
                        cancellable_sleep(Duration::from_millis(delay_ms), &progress.cancel).await
                    {
                        remove_part(&part).await;
                        return Err(cancel_err);
                    }
                    continue;
                }
                if !is_retryable_http_error(&err) {
                    remove_part(&part).await;
                }
                return Err(DownloadError::Http(err));
            }
        };

        let status = response.status();
        // If we asked for a Range past the end because the previous attempt
        // finished right before a socket close, accept the completed file.
        if status == StatusCode::RANGE_NOT_SATISFIABLE && written > 0 {
            let mut known_total = progress.total_bytes.load(Ordering::Relaxed);
            if known_total == 0
                && let Some(total) = response
                    .headers()
                    .get(CONTENT_RANGE)
                    .and_then(|v| v.to_str().ok())
                    .and_then(parse_content_range_total)
            {
                progress.total_bytes.store(total, Ordering::Relaxed);
                known_total = total;
            }
            if known_total > 0 && written == known_total {
                break;
            }
            // Otherwise restart from byte 0.
            written = 0;
            progress.downloaded_bytes.store(0, Ordering::Relaxed);
            remove_part(&part).await;
            attempt += 1;
            if attempt > MAX_DOWNLOAD_RETRIES {
                return Err(DownloadError::Http(
                    response.error_for_status().unwrap_err(),
                ));
            }
            continue;
        }

        let response = match response.error_for_status() {
            Ok(resp) => resp,
            Err(err) => {
                if attempt < MAX_DOWNLOAD_RETRIES && is_retryable_http_error(&err) {
                    attempt += 1;
                    let delay_ms = base_delay_ms
                        .saturating_mul(1_u64 << (attempt - 1).min(4))
                        .min(max_delay_ms);
                    if let Err(cancel_err) =
                        cancellable_sleep(Duration::from_millis(delay_ms), &progress.cancel).await
                    {
                        remove_part(&part).await;
                        return Err(cancel_err);
                    }
                    continue;
                }
                if !is_retryable_http_error(&err) {
                    remove_part(&part).await;
                }
                return Err(DownloadError::Http(err));
            }
        };

        let resuming = written > 0 && status == StatusCode::PARTIAL_CONTENT;
        let mut file = if resuming {
            if let Some(total) = response
                .headers()
                .get(CONTENT_RANGE)
                .and_then(|v| v.to_str().ok())
                .and_then(parse_content_range_total)
                .or_else(|| response.content_length().map(|rem| written + rem))
            {
                progress.total_bytes.store(total, Ordering::Relaxed);
            }
            OpenOptions::new()
                .append(true)
                .open(&part)
                .await
                .map_err(DownloadError::Io)?
        } else {
            written = 0;
            progress.downloaded_bytes.store(0, Ordering::Relaxed);
            if let Some(total) = response.content_length() {
                progress.total_bytes.store(total, Ordering::Relaxed);
            }
            fs::File::create(&part).await.map_err(DownloadError::Io)?
        };

        let mut response = response;
        match stream_to_file(&mut response, &mut file, &progress, &mut written).await {
            Ok(()) => {
                file.shutdown().await.map_err(DownloadError::Io)?;
                break;
            }
            Err(DownloadError::Http(err))
                if attempt < MAX_DOWNLOAD_RETRIES && is_retryable_http_error(&err) =>
            {
                let _ = file.flush().await;
                let _ = file.shutdown().await;
                attempt += 1;
                let delay_ms = base_delay_ms
                    .saturating_mul(1_u64 << (attempt - 1).min(4))
                    .min(max_delay_ms);
                if let Err(cancel_err) =
                    cancellable_sleep(Duration::from_millis(delay_ms), &progress.cancel).await
                {
                    remove_part(&part).await;
                    return Err(cancel_err);
                }
            }
            Err(DownloadError::Http(err)) if is_retryable_http_error(&err) => {
                let _ = file.shutdown().await;
                return Err(DownloadError::Http(err));
            }
            Err(err) => {
                let _ = file.shutdown().await;
                remove_part(&part).await;
                return Err(err);
            }
        }
    }

    if let Some(expected) = expected_sha256 {
        let actual = match sha256_file(&part, &progress.cancel).await {
            Ok(digest) => digest,
            Err(err) => {
                remove_part(&part).await;
                return Err(err);
            }
        };
        if !actual.eq_ignore_ascii_case(expected.trim()) {
            remove_part(&part).await;
            return Err(DownloadError::ChecksumMismatch {
                expected: expected.to_owned(),
                actual,
            });
        }
    }

    if let Err(err) = fs::rename(&part, dest).await {
        remove_part(&part).await;
        return Err(DownloadError::Io(err));
    }
    Ok(dest.to_path_buf())
}

async fn stream_to_file(
    response: &mut reqwest::Response,
    file: &mut fs::File,
    progress: &DownloadProgress,
    written: &mut u64,
) -> Result<(), DownloadError> {
    loop {
        if progress.cancel.load(Ordering::Relaxed) {
            return Err(DownloadError::Cancelled);
        }
        let chunk = response.chunk().await.map_err(DownloadError::Http)?;
        let Some(bytes) = chunk else { break };
        file.write_all(&bytes).await.map_err(DownloadError::Io)?;
        let len = bytes.len() as u64;
        *written += len;
        progress.downloaded_bytes.fetch_add(len, Ordering::Relaxed);
    }
    Ok(())
}

async fn remove_part(part: &Path) {
    let _ = fs::remove_file(part).await;
}

/// Delete a model file; a missing file is reported as success.
pub async fn delete_file(path: &Path) -> Result<(), DownloadError> {
    match fs::remove_file(path).await {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(DownloadError::Io(err)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    /// Minimal HTTP/1.1 origin serving one fixed body with Content-Length.
    /// The listener lives on inside the spawned accept task, so only the
    /// URL is returned.
    async fn serve(body: Vec<u8>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/file", listener.local_addr().unwrap());
        let headers = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let mut drain = [0_u8; 512];
                let _ = socket.read(&mut drain).await;
                let _ = socket.write_all(headers.as_bytes()).await;
                let _ = socket.write_all(&body).await;
                let _ = socket.shutdown().await;
            }
        });
        url
    }

    /// Server that stalls the body so cancellation can land mid-stream.
    async fn serve_stalled(body: Vec<u8>, stall: std::time::Duration) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/file", listener.local_addr().unwrap());
        let headers = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let mut drain = [0_u8; 512];
                let _ = socket.read(&mut drain).await;
                let _ = socket.write_all(headers.as_bytes()).await;
                tokio::time::sleep(stall).await;
                let _ = socket.write_all(&body).await;
                let _ = socket.shutdown().await;
            }
        });
        url
    }

    /// Server that honors `Range: bytes=<offset>-` with `206 Partial Content`
    /// on every request (and answers plain `200 OK` for no `Range`), like a
    /// Hugging Face CDN that kept a fully downloaded `.part` between separate
    /// manual `download_file` calls.
    async fn serve_range_always(body: Vec<u8>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/file", listener.local_addr().unwrap());
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let mut req_buf = [0_u8; 2048];
                let n = socket.read(&mut req_buf).await.unwrap_or(0);
                let req_text = String::from_utf8_lossy(&req_buf[..n]);
                let range_start = req_text
                    .lines()
                    .find_map(|line| {
                        let lower = line.to_ascii_lowercase();
                        lower
                            .strip_prefix("range: bytes=")
                            .and_then(|rest| rest.split('-').next())
                            .and_then(|num| num.trim().parse::<usize>().ok())
                    })
                    .unwrap_or(0);
                if range_start > 0 && range_start < body.len() {
                    let slice = &body[range_start..];
                    let headers = format!(
                        "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {}-{}/{}\r\nConnection: close\r\n\r\n",
                        slice.len(),
                        range_start,
                        body.len() - 1,
                        body.len()
                    );
                    let _ = socket.write_all(headers.as_bytes()).await;
                    let _ = socket.write_all(slice).await;
                } else if range_start >= body.len() {
                    let headers = format!(
                        "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = socket.write_all(headers.as_bytes()).await;
                } else {
                    let headers = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = socket.write_all(headers.as_bytes()).await;
                    let _ = socket.write_all(&body).await;
                }
                let _ = socket.shutdown().await;
            }
        });
        url
    }

    fn temp_dest(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("oe-downloader-test-{name}"))
    }

    #[tokio::test]
    async fn full_download_streams_verifies_and_renames() {
        let body = b"gguf-model-bytes-0123456789".to_vec();
        let url = serve(body.clone()).await;
        let dest = temp_dest("full.bin");
        let _ = tokio::fs::remove_file(&dest).await;
        let progress = DownloadProgress::new();

        let out = download_file(
            &url,
            &dest,
            None,
            DownloadProgress {
                downloaded_bytes: progress.downloaded_bytes.clone(),
                total_bytes: progress.total_bytes.clone(),
                cancel: progress.cancel.clone(),
            },
        )
        .await
        .unwrap();
        assert_eq!(out, dest);
        assert_eq!(tokio::fs::read(&dest).await.unwrap(), body);
        assert_eq!(
            progress.downloaded_bytes.load(Ordering::Relaxed),
            body.len() as u64
        );
        assert_eq!(
            progress.total_bytes.load(Ordering::Relaxed),
            body.len() as u64
        );
        assert!((progress.fraction() - 1.0).abs() < f32::EPSILON);
        assert!(!part_path(&dest).exists());

        // Correct SHA-256 passes verification.
        let digest = to_hex(&Sha256::digest(&body));
        let dest2 = temp_dest("sha-pass.bin");
        let _ = tokio::fs::remove_file(&dest2).await;
        download_file(&url, &dest2, Some(&digest), DownloadProgress::new())
            .await
            .unwrap();
        assert_eq!(tokio::fs::read(&dest2).await.unwrap(), body);
        let _ = tokio::fs::remove_file(&dest2).await;
    }

    #[tokio::test]
    async fn checksum_mismatch_is_rejected_and_part_cleaned() {
        let body = b"tampered-payload".to_vec();
        let url = serve(body.clone()).await;
        let dest = temp_dest("sha-fail.bin");
        let _ = tokio::fs::remove_file(&dest).await;

        let err = download_file(
            &url,
            &dest,
            Some("0000000000000000000000000000000000000000000000000000000000000000"),
            DownloadProgress::new(),
        )
        .await
        .expect_err("mismatch must fail");
        assert!(matches!(err, DownloadError::ChecksumMismatch { .. }));
        assert!(!dest.exists());
        assert!(!part_path(&dest).exists(), ".part must be cleaned up");

        let _ = tokio::fs::remove_file(&dest).await;
    }

    #[tokio::test]
    async fn cancellation_returns_cancelled_and_removes_part() {
        let body = vec![7_u8; 4096];
        let url = serve(body).await;
        let dest = temp_dest("cancelled.bin");
        let _ = tokio::fs::remove_file(&dest).await;

        let progress = DownloadProgress::new();
        progress.cancel();
        let err = download_file(&url, &dest, None, progress.clone())
            .await
            .expect_err("pre-cancelled download must abort");
        assert!(matches!(err, DownloadError::Cancelled));
        assert!(!dest.exists());
        assert!(!part_path(&dest).exists());

        // Cancel mid-stream: the flag flips deterministically while the
        // stalled server holds the body open (cancel at 30 ms, body at 400 ms).
        let progress2 = DownloadProgress::new();
        let cancel_flag = progress2.cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(30)).await;
            cancel_flag.store(true, Ordering::Relaxed);
        });
        let stall_url =
            serve_stalled(vec![9_u8; 4096], std::time::Duration::from_millis(400)).await;
        let dest2 = temp_dest("cancelled-mid.bin");
        let _ = tokio::fs::remove_file(&dest2).await;
        let err = download_file(&stall_url, &dest2, None, progress2)
            .await
            .expect_err("mid-stream cancel must abort");
        assert!(matches!(err, DownloadError::Cancelled));
        assert!(!part_path(&dest2).exists());
        let _ = tokio::fs::remove_file(&dest2).await;
    }

    #[tokio::test]
    async fn invalid_url_and_delete_file_semantics() {
        let progress = DownloadProgress::new();
        let dest = temp_dest("invalid.bin");
        let err = download_file("not a url", &dest, None, progress)
            .await
            .expect_err("unparseable URL must fail");
        assert!(matches!(err, DownloadError::InvalidUrl(_)));

        let gone = temp_dest("missing.bin");
        let _ = tokio::fs::remove_file(&gone).await;
        delete_file(&gone).await.unwrap(); // NotFound is Ok

        let present = temp_dest("present.bin");
        tokio::fs::write(&present, b"x").await.unwrap();
        delete_file(&present).await.unwrap();
        assert!(!present.exists());
    }

    /// Server that drops the TCP connection after `cut_at` bytes on the first
    /// request (triggering `error decoding response body`) and then honors
    /// `Range: bytes=<offset>-` with `206 Partial Content` on subsequent tries.
    async fn serve_flaky_range(body: Vec<u8>, cut_at: usize, support_range: bool) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/file", listener.local_addr().unwrap());
        let first_served = Arc::new(AtomicBool::new(false));
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let mut req_buf = [0_u8; 2048];
                let n = socket.read(&mut req_buf).await.unwrap_or(0);
                let req_text = String::from_utf8_lossy(&req_buf[..n]);
                let range_start = req_text
                    .lines()
                    .find_map(|line| {
                        let lower = line.to_ascii_lowercase();
                        lower
                            .strip_prefix("range: bytes=")
                            .and_then(|rest| rest.split('-').next())
                            .and_then(|num| num.trim().parse::<usize>().ok())
                    })
                    .unwrap_or(0);

                if !first_served.swap(true, Ordering::SeqCst) {
                    let headers = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = socket.write_all(headers.as_bytes()).await;
                    let _ = socket.write_all(&body[..cut_at]).await;
                    let _ = socket.shutdown().await;
                } else if support_range && range_start > 0 && range_start < body.len() {
                    let slice = &body[range_start..];
                    let headers = format!(
                        "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {}-{}/{}\r\nConnection: close\r\n\r\n",
                        slice.len(),
                        range_start,
                        body.len() - 1,
                        body.len()
                    );
                    let _ = socket.write_all(headers.as_bytes()).await;
                    let _ = socket.write_all(slice).await;
                    let _ = socket.shutdown().await;
                } else {
                    let headers = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = socket.write_all(headers.as_bytes()).await;
                    let _ = socket.write_all(&body).await;
                    let _ = socket.shutdown().await;
                }
            }
        });
        url
    }

    #[tokio::test]
    async fn mid_stream_disconnect_resumes_via_range_206_and_verifies_sha256() {
        let body: Vec<u8> = (0..16_384).map(|i| (i % 251) as u8).collect();
        let digest = to_hex(&Sha256::digest(&body));
        let url = serve_flaky_range(body.clone(), 4096, true).await;
        let dest = temp_dest("resume-206.bin");
        let _ = tokio::fs::remove_file(&dest).await;
        let progress = DownloadProgress::new();

        let out = download_file_with_backoff(&url, &dest, Some(&digest), progress.clone(), 5, 20)
            .await
            .expect("Range 206 resume must recover from mid-stream EOF");
        assert_eq!(out, dest);
        assert_eq!(tokio::fs::read(&dest).await.unwrap(), body);
        assert_eq!(
            progress.downloaded_bytes.load(Ordering::Relaxed),
            body.len() as u64
        );
        assert_eq!(
            progress.total_bytes.load(Ordering::Relaxed),
            body.len() as u64
        );
        assert!(!part_path(&dest).exists());
        let _ = tokio::fs::remove_file(&dest).await;
    }

    #[tokio::test]
    async fn mid_stream_disconnect_restarts_cleanly_when_server_ignores_range() {
        let body: Vec<u8> = (0..8_192).map(|i| ((i * 7) % 251) as u8).collect();
        let digest = to_hex(&Sha256::digest(&body));
        let url = serve_flaky_range(body.clone(), 2048, false).await;
        let dest = temp_dest("resume-200.bin");
        let _ = tokio::fs::remove_file(&dest).await;
        let progress = DownloadProgress::new();

        let out = download_file_with_backoff(&url, &dest, Some(&digest), progress.clone(), 5, 20)
            .await
            .expect("200 OK fallback must recover cleanly");
        assert_eq!(out, dest);
        assert_eq!(tokio::fs::read(&dest).await.unwrap(), body);
        assert_eq!(
            progress.downloaded_bytes.load(Ordering::Relaxed),
            body.len() as u64
        );
        assert!(!part_path(&dest).exists());
        let _ = tokio::fs::remove_file(&dest).await;
    }

    #[tokio::test]
    async fn manual_retry_resumes_pre_existing_part_file_via_range() {
        let body: Vec<u8> = (0..16_384).map(|i| (i % 253) as u8).collect();
        let digest = to_hex(&Sha256::digest(&body));
        let url = serve_range_always(body.clone()).await;
        let dest = temp_dest("manual-resume.bin");
        let part = part_path(&dest);
        let _ = tokio::fs::remove_file(&dest).await;

        // Simulate a prior attempt that was interrupted at 4 KiB: the valid
        // prefix `.part` must survive and be resumed, not removed.
        tokio::fs::write(&part, &body[..4_096]).await.unwrap();
        let progress = DownloadProgress::new();
        let out = download_file_with_backoff(&url, &dest, Some(&digest), progress.clone(), 5, 20)
            .await
            .expect("pre-existing .part must resume via Range 206");
        assert_eq!(out, dest);
        assert_eq!(tokio::fs::read(&dest).await.unwrap(), body);
        assert_eq!(
            progress.downloaded_bytes.load(Ordering::Relaxed),
            body.len() as u64
        );
        assert_eq!(
            progress.total_bytes.load(Ordering::Relaxed),
            body.len() as u64
        );
        assert!(!part.exists());

        // A complete `.part` (crashed just before the rename) is accepted via
        // HTTP 416 without re-downloading a single byte.
        let dest2 = temp_dest("manual-resume-complete.bin");
        let part2 = part_path(&dest2);
        let _ = tokio::fs::remove_file(&dest2).await;
        tokio::fs::write(&part2, &body).await.unwrap();
        let progress2 = DownloadProgress {
            total_bytes: progress.total_bytes.clone(),
            ..DownloadProgress::new()
        };
        let out2 = download_file_with_backoff(&url, &dest2, Some(&digest), progress2, 5, 20)
            .await
            .expect("complete .part must be accepted via 416");
        assert_eq!(out2, dest2);
        assert_eq!(tokio::fs::read(&dest2).await.unwrap(), body);
        assert!(!part2.exists());
        let _ = tokio::fs::remove_file(&dest2).await;
    }

    #[tokio::test]
    async fn manual_retry_removes_part_oversized_and_empty() {
        let body = b"tiny-body".to_vec();
        let url = serve_range_always(body.clone()).await;
        let digest = to_hex(&Sha256::digest(&body));

        // Oversized part (longer than the reported total) is obviously stale
        // and must be removed, then the fresh download completes from byte 0.
        let dest = temp_dest("oversized.bin");
        let part = part_path(&dest);
        let _ = tokio::fs::remove_file(&dest).await;
        tokio::fs::write(&part, vec![0_u8; 4_096]).await.unwrap();
        let progress = DownloadProgress {
            total_bytes: Arc::new(AtomicU64::new(body.len() as u64)),
            ..DownloadProgress::new()
        };
        download_file_with_backoff(&url, &dest, Some(&digest), progress, 5, 20)
            .await
            .expect("oversized part must be discarded and re-downloaded");
        assert_eq!(tokio::fs::read(&dest).await.unwrap(), body);
        assert!(!part.exists());

        // An empty part is removed up front too.
        let dest2 = temp_dest("empty-part.bin");
        let part2 = part_path(&dest2);
        let _ = tokio::fs::remove_file(&dest2).await;
        tokio::fs::write(&part2, b"").await.unwrap();
        download_file_with_backoff(&url, &dest2, Some(&digest), DownloadProgress::new(), 5, 20)
            .await
            .expect("empty part must be discarded and re-downloaded");
        assert_eq!(tokio::fs::read(&dest2).await.unwrap(), body);
        assert!(!part2.exists());
        let _ = tokio::fs::remove_file(&dest2).await;
    }

    #[tokio::test]
    async fn exhausted_retryable_drops_preserve_part_for_manual_retry() {
        let body: Vec<u8> = (0..16_384).map(|i| (i % 251) as u8).collect();
        let digest = to_hex(&Sha256::digest(&body));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/file", listener.local_addr().unwrap());
        let drop_mode = Arc::new(AtomicBool::new(true));
        let server_drop_mode = drop_mode.clone();
        let server_body = body.clone();
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let mut req_buf = [0_u8; 2048];
                let n = socket.read(&mut req_buf).await.unwrap_or(0);
                let req_text = String::from_utf8_lossy(&req_buf[..n]);
                let range_start = req_text
                    .lines()
                    .find_map(|line| {
                        let lower = line.to_ascii_lowercase();
                        lower
                            .strip_prefix("range: bytes=")
                            .and_then(|rest| rest.split('-').next())
                            .and_then(|num| num.trim().parse::<usize>().ok())
                    })
                    .unwrap_or(0);
                if server_drop_mode.load(Ordering::SeqCst) {
                    let headers = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        server_body.len()
                    );
                    let _ = socket.write_all(headers.as_bytes()).await;
                    let _ = socket.write_all(&server_body[..4_096]).await;
                } else {
                    let slice = &server_body[range_start..];
                    let headers = format!(
                        "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {}-{}/{}\r\nConnection: close\r\n\r\n",
                        slice.len(),
                        range_start,
                        server_body.len() - 1,
                        server_body.len()
                    );
                    let _ = socket.write_all(headers.as_bytes()).await;
                    let _ = socket.write_all(slice).await;
                }
                let _ = socket.shutdown().await;
            }
        });

        let dest = temp_dest("exhausted-retryable.bin");
        let part = part_path(&dest);
        let _ = tokio::fs::remove_file(&dest).await;
        let _ = tokio::fs::remove_file(&part).await;

        let progress = DownloadProgress::new();
        let err = download_file_with_backoff(&url, &dest, Some(&digest), progress, 5, 20)
            .await
            .expect_err("exhausted retryable drops must fail the download");
        assert!(matches!(err, DownloadError::Http(_)));
        assert!(
            part.exists(),
            ".part must survive exhausted retryable HTTP errors"
        );
        assert_eq!(tokio::fs::metadata(&part).await.unwrap().len(), 4_096);

        drop_mode.store(false, Ordering::SeqCst);

        let progress2 = DownloadProgress::new();
        download_file_with_backoff(&url, &dest, Some(&digest), progress2, 5, 20)
            .await
            .expect("manual retry must resume preserved .part via Range 206");
        assert!(!part.exists());
        assert_eq!(
            to_hex(&Sha256::digest(tokio::fs::read(&dest).await.unwrap())),
            digest
        );
        let _ = tokio::fs::remove_file(&dest).await;
    }

    #[tokio::test]
    async fn http_416_with_content_range_accepts_completed_part_on_fresh_progress() {
        let body: Vec<u8> = (0..16_384).map(|i| ((i * 11) % 251) as u8).collect();
        let digest = to_hex(&Sha256::digest(&body));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/file", listener.local_addr().unwrap());
        let requests = Arc::new(AtomicUsize::new(0));
        let server_requests = requests.clone();
        let total = body.len();
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                server_requests.fetch_add(1, Ordering::SeqCst);
                let mut req_buf = [0_u8; 2048];
                let _ = socket.read(&mut req_buf).await;
                let headers = format!(
                    "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{total}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                );
                let _ = socket.write_all(headers.as_bytes()).await;
                let _ = socket.shutdown().await;
            }
        });

        let dest = temp_dest("fresh-progress-416.bin");
        let part = part_path(&dest);
        let _ = tokio::fs::remove_file(&dest).await;
        tokio::fs::write(&part, &body).await.unwrap();
        let progress = DownloadProgress::new();

        let out = download_file_with_backoff(&url, &dest, Some(&digest), progress.clone(), 5, 20)
            .await
            .expect("completed .part must be accepted via HTTP 416 Content-Range");
        assert_eq!(out, dest);
        assert_eq!(tokio::fs::read(&dest).await.unwrap(), body);
        assert_eq!(progress.total_bytes.load(Ordering::Relaxed), total as u64);
        assert_eq!(
            progress.downloaded_bytes.load(Ordering::Relaxed),
            total as u64
        );
        assert!(!part.exists());
        assert_eq!(requests.load(Ordering::SeqCst), 1);
        let _ = tokio::fs::remove_file(&dest).await;
    }
}
