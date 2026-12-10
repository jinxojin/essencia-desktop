//! Atomic streaming model downloader: chunked HTTP into `<dest>.part`,
//! live `AtomicU64` progress, `AtomicBool` cancellation, optional streaming
//! SHA-256 verification, and an atomic rename on success.
//!
//! Strict isolation: this module never imports the platform, UI,
//! application, service, or persistence layers.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use sha2::{Digest, Sha256};
use tokio::fs;
use tokio::io::AsyncWriteExt;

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

/// Stream `url` into `dest` atomically: bytes go to `<dest>.part`, progress
/// counters update per chunk, the shared cancel flag aborts mid-stream, an
/// optional SHA-256 is verified over the streamed bytes, and the part file
/// is renamed into place only on full success. On cancellation or any error
/// the part file is removed.
pub async fn download_file(
    url: &str,
    dest: &Path,
    expected_sha256: Option<&str>,
    progress: DownloadProgress,
) -> Result<PathBuf, DownloadError> {
    let parsed = reqwest::Url::parse(url).map_err(|_| DownloadError::InvalidUrl(url.to_owned()))?;
    let part = part_path(dest);

    if progress.cancel.load(Ordering::Relaxed) {
        return Err(DownloadError::Cancelled);
    }

    let client = reqwest::Client::builder()
        .build()
        .map_err(DownloadError::Http)?;
    let response = client
        .get(parsed)
        .send()
        .await
        .map_err(DownloadError::Http)?
        .error_for_status()
        .map_err(DownloadError::Http)?;

    if let Some(total) = response.content_length() {
        progress.total_bytes.store(total, Ordering::Relaxed);
    }

    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)
            .await
            .map_err(DownloadError::Io)?;
    }
    let mut file = fs::File::create(&part).await.map_err(DownloadError::Io)?;
    let mut hasher = Sha256::new();
    let mut response = response;

    let streamed = stream_to_file(&mut response, &mut file, &mut hasher, &progress).await;
    if let Err(err) = streamed {
        // Best-effort close, then always drop the incomplete part file.
        let _ = file.shutdown().await;
        remove_part(&part).await;
        return Err(err);
    }
    file.shutdown().await.map_err(DownloadError::Io)?;

    if let Some(expected) = expected_sha256 {
        let actual = to_hex(&hasher.finalize());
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
    hasher: &mut Sha256,
    progress: &DownloadProgress,
) -> Result<(), DownloadError> {
    loop {
        if progress.cancel.load(Ordering::Relaxed) {
            return Err(DownloadError::Cancelled);
        }
        let chunk = response.chunk().await.map_err(DownloadError::Http)?;
        let Some(bytes) = chunk else { break };
        hasher.update(&bytes);
        file.write_all(&bytes).await.map_err(DownloadError::Io)?;
        progress
            .downloaded_bytes
            .fetch_add(bytes.len() as u64, Ordering::Relaxed);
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
}
