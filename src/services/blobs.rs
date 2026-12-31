//! Layer 5 — BLAKE3 content-addressed media blob store (Phase B3 / D9).
//!
//! Blobs are addressed by the lowercase hex BLAKE3 digest of their bytes
//! ([`crate::services::core::crypto::content_hash`]), so a hash alone is a
//! complete, unforgeable locator: a peer that received only the hash in a
//! sealed sync payload can fetch+verify the bytes against it, and this
//! device resolves the hash to its own local file only after the same
//! validation. Writes are atomic (temp file in the store root + rename) and
//! idempotent — re-putting identical bytes returns the same hash without
//! rewriting a verified file. Hash strings are validated strictly (exactly
//! 64 lowercase hex chars) before they ever touch a filesystem path, which
//! rejects path traversal (`../`, separators) by construction.

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::services::core::crypto::{content_hash, verify_content};

/// Failures of blob-store operations.
#[derive(Debug)]
pub enum BlobError {
    /// Hash is not exactly 64 lowercase hex characters (traversal, wrong
    /// length, non-hex, or non-canonical case).
    InvalidHash(String),
    /// The blob addressed by a valid hash is not present in the store.
    Missing(String),
    /// Stored bytes do not hash to their content address.
    Tampered(String),
    /// Underlying filesystem failure.
    Io(io::Error),
}

impl std::fmt::Display for BlobError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidHash(hash) => write!(f, "invalid blob hash: {hash:?}"),
            Self::Missing(hash) => write!(f, "blob not present: {hash}"),
            Self::Tampered(hash) => write!(f, "blob content failed hash verification: {hash}"),
            Self::Io(err) => write!(f, "blob store io error: {err}"),
        }
    }
}

impl std::error::Error for BlobError {}

impl From<io::Error> for BlobError {
    fn from(err: io::Error) -> Self {
        Self::Io(err)
    }
}

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// `true` when `hash` is a canonical BLAKE3 content address: exactly 64
/// lowercase hex characters. Anything else (path traversal, separators,
/// uppercase, wrong length) is rejected before path construction.
pub fn is_blob_hash(hash: &str) -> bool {
    hash.len() == 64
        && hash
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Content-addressed blob store rooted at one directory. The root is created
/// lazily on the first write, so constructing a store (e.g. the production
/// default for an in-memory database) has no filesystem side effects.
#[derive(Debug, Clone)]
pub struct BlobStore {
    root: PathBuf,
}

impl BlobStore {
    /// A store rooted at `root` (created on first write).
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// A store at the OS-native default blobs directory
    /// (`crate::platform::default_blobs_dir`).
    pub fn at_default_dir() -> Self {
        Self::new(crate::platform::default_blobs_dir())
    }

    /// The store root directory.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Validate `hash` as a canonical content address.
    pub fn validate_hash(hash: &str) -> Result<(), BlobError> {
        if is_blob_hash(hash) {
            Ok(())
        } else {
            Err(BlobError::InvalidHash(hash.to_owned()))
        }
    }

    /// Local path of the blob addressed by `hash`. Errors on any non-canonical
    /// hash, so no caller can escape the store root via traversal.
    pub fn get_path(&self, hash: &str) -> Result<PathBuf, BlobError> {
        Self::validate_hash(hash)?;
        Ok(self.root.join(hash))
    }

    /// `true` when a valid hash addresses an existing file in the store.
    /// Invalid hashes and missing blobs both read as `false` (graceful
    /// degradation for not-yet-fetched blobs).
    pub fn exists(&self, hash: &str) -> bool {
        self.get_path(hash).is_ok_and(|path| path.is_file())
    }

    /// Local path of `hash` when the blob is present locally, else `None`.
    /// This is the per-device resolution used on read: a synced hash with no
    /// local blob degrades to `None` instead of an error.
    pub fn resolve_local_path(&self, hash: &str) -> Option<PathBuf> {
        let path = self.get_path(hash).ok()?;
        path.is_file().then_some(path)
    }

    /// Store `bytes` under their BLAKE3 hash and return the hash. Atomic:
    /// bytes land in a temp file inside the store root and are renamed onto
    /// the content address, so readers never observe a partial blob. Putting
    /// bytes whose verified blob already exists is a no-op (idempotent); a
    /// tampered existing file is replaced atomically.
    pub fn put_bytes(&self, bytes: &[u8]) -> Result<String, BlobError> {
        let hash = content_hash(bytes);
        let dest = self.get_path(&hash)?;
        if dest.is_file()
            && let Ok(existing) = std::fs::read(&dest)
            && verify_content(&hash, &existing)
        {
            return Ok(hash);
        }
        std::fs::create_dir_all(&self.root)?;
        let tmp = self.temp_path(&hash);
        let write_result = (|| -> io::Result<()> {
            // `create_new`: a colliding temp name is an error, never a
            // silent truncate of another writer's in-flight bytes.
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&tmp)?;
            file.write_all(bytes)?;
            file.sync_all()
        })();
        if let Err(err) = write_result {
            let _ = std::fs::remove_file(&tmp);
            return Err(BlobError::Io(err));
        }
        if let Err(err) = std::fs::rename(&tmp, &dest) {
            let _ = std::fs::remove_file(&tmp);
            // A concurrent/previous identical put may have landed first;
            // that is success, not failure.
            if dest.is_file()
                && std::fs::read(&dest).is_ok_and(|existing| verify_content(&hash, &existing))
            {
                return Ok(hash);
            }
            return Err(BlobError::Io(err));
        }
        Ok(hash)
    }

    /// Store the file at `path` under its content hash and return the hash.
    pub fn put_file(&self, path: &Path) -> Result<String, BlobError> {
        let bytes = std::fs::read(path)?;
        self.put_bytes(&bytes)
    }

    /// Read the blob addressed by `hash`, verifying its bytes against the
    /// content address first. Tampered bytes are an error, never data.
    pub fn verify_and_read(&self, hash: &str) -> Result<Vec<u8>, BlobError> {
        let path = self.get_path(hash)?;
        let bytes = std::fs::read(&path).map_err(|err| {
            if err.kind() == io::ErrorKind::NotFound {
                BlobError::Missing(hash.to_owned())
            } else {
                BlobError::Io(err)
            }
        })?;
        if verify_content(hash, &bytes) {
            Ok(bytes)
        } else {
            Err(BlobError::Tampered(hash.to_owned()))
        }
    }

    /// Remove the blob addressed by `hash`. `true` when a file was removed,
    /// `false` when no such blob was present. Invalid hashes are errors.
    pub fn delete(&self, hash: &str) -> Result<bool, BlobError> {
        let path = self.get_path(hash)?;
        match std::fs::remove_file(&path) {
            Ok(()) => Ok(true),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(err) => Err(BlobError::Io(err)),
        }
    }

    fn temp_path(&self, hash: &str) -> PathBuf {
        let n = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        self.root
            .join(format!(".{hash}.tmp-{}-{nanos}-{n}", std::process::id()))
    }
}

/// Atomic sibling write shared by the backup export paths: bytes land in a
/// unique `.{file_name}.tmp-{pid}-{nanos}-{counter}` sibling of `dest`
/// (`create_new` + `write_all` + `sync_all` + `rename`), so readers never
/// observe a partial file and any failure removes the temp sibling.
pub(crate) fn write_file_atomic(dest: &Path, bytes: &[u8]) -> io::Result<()> {
    let file_name = dest.file_name().ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidInput, "destination has no file name")
    })?;
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let n = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp = dest.with_file_name(format!(
        ".{}.tmp-{}-{nanos}-{n}",
        file_name.to_string_lossy(),
        std::process::id()
    ));
    let write_result = (|| -> io::Result<()> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()
    })();
    if let Err(err) = write_result {
        let _ = std::fs::remove_file(&tmp);
        return Err(err);
    }
    if let Err(err) = std::fs::rename(&tmp, dest) {
        let _ = std::fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(())
}

/// Async wrapper around [`write_file_atomic`]: the blocking write + fsync
/// runs off the executor thread (`spawn_blocking`), for callers on async
/// runtimes (backup export).
pub(crate) async fn write_file_atomic_async(dest: PathBuf, bytes: Vec<u8>) -> io::Result<()> {
    tokio::task::spawn_blocking(move || write_file_atomic(&dest, &bytes))
        .await
        .map_err(io::Error::other)?
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU64;

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    fn temp_store(tag: &str) -> (BlobStore, PathBuf) {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("wall clock after 1970")
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "essencia-blobs-test-{tag}-{}-{nanos}-{n}",
            std::process::id()
        ));
        (BlobStore::new(root.clone()), root)
    }

    fn cleanup(root: &Path) {
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn put_bytes_is_content_addressed_atomic_and_idempotent() {
        let (store, root) = temp_store("put");
        let hash = store.put_bytes(b"voice memo bytes").expect("put");
        assert!(is_blob_hash(&hash));
        assert_eq!(hash, content_hash(b"voice memo bytes"));
        let path = store.get_path(&hash).expect("path");
        assert_eq!(path, root.join(&hash));
        assert_eq!(
            store.verify_and_read(&hash).expect("read"),
            b"voice memo bytes"
        );

        // Idempotent: same bytes, same hash, exactly one blob file and no
        // temp-file litter left by the atomic rename.
        let again = store.put_bytes(b"voice memo bytes").expect("re-put");
        assert_eq!(again, hash);
        let entries: Vec<_> = std::fs::read_dir(&root)
            .expect("root")
            .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(entries, vec![hash.clone()]);

        // Different bytes address a different blob.
        let other = store.put_bytes(b"other").expect("put other");
        assert_ne!(other, hash);
        cleanup(&root);
    }

    #[test]
    fn put_file_hashes_existing_local_file() {
        let (store, root) = temp_store("file");
        let src = root.with_extension("src");
        std::fs::write(&src, b"png-bytes").expect("write src");
        let hash = store.put_file(&src).expect("put_file");
        assert_eq!(hash, content_hash(b"png-bytes"));
        assert_eq!(store.verify_and_read(&hash).expect("read"), b"png-bytes");
        let _ = std::fs::remove_file(&src);
        cleanup(&root);
    }

    #[test]
    fn tampered_blob_is_detected_and_repaired_by_reput() {
        let (store, root) = temp_store("tamper");
        let hash = store.put_bytes(b"original").expect("put");
        std::fs::write(store.get_path(&hash).expect("path"), b"tampered").expect("tamper");
        assert!(matches!(
            store.verify_and_read(&hash),
            Err(BlobError::Tampered(_))
        ));
        // Re-putting the good bytes atomically repairs the damaged blob.
        assert_eq!(store.put_bytes(b"original").expect("repair"), hash);
        assert_eq!(store.verify_and_read(&hash).expect("read"), b"original");
        cleanup(&root);
    }

    #[test]
    fn invalid_hashes_are_rejected_before_any_path_is_built() {
        let (store, root) = temp_store("traversal");
        for bad in [
            "../escape",
            "..",
            "a/b",
            "aa\\bb",
            "",
            "abc",
            &"a".repeat(63),
            &"a".repeat(65),
            &"A".repeat(64),
            &"g".repeat(64),
            &"z".repeat(64),
        ] {
            assert!(!is_blob_hash(bad), "accepted invalid hash {bad:?}");
            assert!(matches!(
                store.get_path(bad),
                Err(BlobError::InvalidHash(_))
            ));
            assert!(store.verify_and_read(bad).is_err(), "read {bad:?}");
            assert!(store.delete(bad).is_err(), "delete {bad:?}");
            assert!(!store.exists(bad));
            assert_eq!(store.resolve_local_path(bad), None);
        }
        // Nothing was created outside (or inside) the store root.
        assert!(!root.exists(), "rejected hashes created no directories");
        cleanup(&root);
    }

    #[test]
    fn missing_blob_reads_as_missing_error_and_resolves_to_none() {
        let (store, root) = temp_store("missing");
        let hash = content_hash(b"never stored");
        assert!(matches!(
            store.verify_and_read(&hash),
            Err(BlobError::Missing(_))
        ));
        assert!(!store.exists(&hash));
        assert_eq!(store.resolve_local_path(&hash), None);
        assert!(!store.delete(&hash).expect("delete missing"));
        cleanup(&root);
    }

    #[test]
    fn delete_removes_present_blob_once() {
        let (store, root) = temp_store("delete");
        let hash = store.put_bytes(b"bye").expect("put");
        assert!(store.exists(&hash));
        assert!(store.delete(&hash).expect("delete"));
        assert!(!store.exists(&hash));
        assert!(!store.delete(&hash).expect("delete again"));
        cleanup(&root);
    }
}
