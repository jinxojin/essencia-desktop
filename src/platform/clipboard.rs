//! Clipboard capture adapter: Wayland `wl-paste` plus cross-platform
//! `arboard`, producing either a PNG file on disk or plain text.
//!
//! Image clipboard contents are normalised into real PNG files written into
//! the media directory: on Wayland via `wl-paste --type image/png`, and on
//! X11/macOS/Windows by encoding arboard's raw RGBA pixels into a minimal
//! uncompressed PNG (stored zlib blocks) in pure Rust, so image paste works
//! everywhere without pulling in an image-encoding crate.

use std::fmt;
use std::path::{Path, PathBuf};

/// What the clipboard held when it was read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClipboardPayload {
    /// An image normalised into a PNG file inside the media directory.
    Image(PathBuf),
    /// Plain text.
    Text(String),
}

/// What a non-destructive live clipboard probe detected without writing to disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClipboardProbePayload {
    Text(String),
    Image {
        fingerprint: String,
        dimensions: Option<(u32, u32)>,
    },
}

/// Errors surfaced by clipboard access.
#[derive(Debug)]
pub enum ClipboardError {
    /// The clipboard held no readable text or image content.
    NoContent,
    /// No clipboard backend could be opened on this platform.
    Platform(String),
    /// Writing the image file failed.
    Io(String),
}

impl fmt::Display for ClipboardError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ClipboardError::NoContent => write!(f, "clipboard has no readable content"),
            ClipboardError::Platform(message) => write!(f, "clipboard backend error: {message}"),
            ClipboardError::Io(message) => write!(f, "clipboard file error: {message}"),
        }
    }
}

impl std::error::Error for ClipboardError {}

/// `wl-paste` argument list for raw PNG image bytes.
pub fn wl_paste_image_args() -> Vec<&'static str> {
    vec!["--no-newline", "--type", "image/png"]
}

/// `wl-paste` argument list for plain text without trailing newline.
pub fn wl_paste_text_args() -> Vec<&'static str> {
    vec!["--no-newline"]
}

/// `true` when `bytes` start with the 8-byte PNG signature.
pub fn png_signature_ok(bytes: &[u8]) -> bool {
    bytes.len() >= 8 && bytes[..8] == [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]
}

/// Read big-endian PNG `(width, height)` from bytes `16..24` when `bytes`
/// starts with a valid PNG signature and has at least 24 bytes. Rejects `0`
/// width or height.
pub fn png_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if !png_signature_ok(bytes) || bytes.len() < 24 {
        return None;
    }
    let width = u32::from_be_bytes(bytes[16..20].try_into().ok()?);
    let height = u32::from_be_bytes(bytes[20..24].try_into().ok()?);
    if width == 0 || height == 0 {
        return None;
    }
    Some((width, height))
}

/// `true` when raw clipboard bytes look binary (PNG signature or interior NUL).
pub fn is_binary_clipboard_bytes(bytes: &[u8]) -> bool {
    png_signature_ok(bytes) || bytes.contains(&0)
}

/// Short lowercase SHA-256 hex prefix (sha2 0.11 output arrays do not
/// implement `LowerHex`).
fn sha256_hex_prefix(chunks: &[&[u8]], hex_len: usize) -> String {
    use sha2::{Digest, Sha256};

    let mut hasher = Sha256::new();
    for chunk in chunks {
        hasher.update(chunk);
    }
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(hex_len);
    for byte in digest.iter().take(hex_len.div_ceil(2)) {
        hex.push_str(&format!("{byte:02x}"));
    }
    hex.truncate(hex_len);
    hex
}

const IMAGE_FINGERPRINT_HEX_LEN: usize = 16;

#[cfg(any(target_os = "linux", test))]
fn format_png_image_payload(bytes: &[u8]) -> ClipboardProbePayload {
    let dimensions = png_dimensions(bytes);
    let prefix = sha256_hex_prefix(&[bytes], IMAGE_FINGERPRINT_HEX_LEN);
    let fingerprint = match dimensions {
        Some((w, h)) => format!("image:{w}x{h}:{prefix}"),
        None => format!("image:wayland:{prefix}"),
    };
    ClipboardProbePayload::Image {
        fingerprint,
        dimensions,
    }
}

fn format_rgba_image_payload(width: usize, height: usize, bytes: &[u8]) -> ClipboardProbePayload {
    let w = width as u32;
    let h = height as u32;
    let w_bytes = w.to_le_bytes();
    let h_bytes = h.to_le_bytes();
    let prefix = sha256_hex_prefix(&[&w_bytes, &h_bytes, bytes], IMAGE_FINGERPRINT_HEX_LEN);
    ClipboardProbePayload::Image {
        fingerprint: format!("image:{w}x{h}:{prefix}"),
        dimensions: Some((w, h)),
    }
}

/// Decode raw clipboard bytes into normalized text, rejecting empty payloads,
/// PNG signatures, and NUL bytes.
pub fn normalize_clipboard_bytes(bytes: &[u8]) -> Option<String> {
    if bytes.is_empty() || is_binary_clipboard_bytes(bytes) {
        return None;
    }
    let text = String::from_utf8_lossy(bytes);
    normalize_clipboard_text(&text)
}

/// Read the system clipboard: prefer a Wayland image, then text, then an
/// arboard-decoded image encoded as PNG. Returns the payload written into
/// `media_dir` (for images, named `{stem}.png`) or the clipboard text.
pub async fn read_clipboard(
    media_dir: &Path,
    stem: &str,
) -> Result<ClipboardPayload, ClipboardError> {
    #[cfg(target_os = "linux")]
    if std::env::var_os("WAYLAND_DISPLAY").is_some()
        && let Some(payload) = wayland_image_payload(media_dir, stem).await
    {
        return Ok(payload);
    }

    match arboard::Clipboard::new() {
        Ok(mut clipboard) => {
            if let Ok(text) = clipboard.get_text() {
                return Ok(ClipboardPayload::Text(text));
            }
            if let Ok(image) = clipboard.get_image()
                && let Some(png) = encode_png_rgba(image.width, image.height, &image.bytes)
            {
                let path = write_media_png(media_dir, stem, &png)?;
                return Ok(ClipboardPayload::Image(path));
            }
            Err(ClipboardError::NoContent)
        }
        Err(err) => {
            #[cfg(target_os = "linux")]
            if std::env::var_os("WAYLAND_DISPLAY").is_some()
                && let Some(text) = wayland_text_payload().await
            {
                return Ok(text);
            }
            Err(ClipboardError::Platform(err.to_string()))
        }
    }
}

/// Maximum characters kept by [`probe_clipboard_text`] (chars, not bytes).
pub const CLIPBOARD_PROBE_CHAR_CAP: usize = 4_096;

/// Trim clipboard text and cap it to [`CLIPBOARD_PROBE_CHAR_CAP`] chars so
/// a huge buffer never flows into UI state. `None` for text that is empty,
/// whitespace-only after trimming, or contains a NUL byte; the cap is
/// char-based, so multibyte text is never split mid-codepoint.
pub fn normalize_clipboard_text(text: &str) -> Option<String> {
    if text.contains('\0') {
        return None;
    }
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(trimmed.chars().take(CLIPBOARD_PROBE_CHAR_CAP).collect())
}

/// Live clipboard probe that detects both text and image fingerprints
/// without writing any image bytes to disk.
///
/// On Linux Wayland (`WAYLAND_DISPLAY` set), queries `wl-paste --list-types`
/// first so offered images are fingerprinted safely and binary/NUL bytes are
/// never decoded as text. Falls back to `arboard` (`get_text()` then
/// `get_image()`).
pub async fn probe_clipboard() -> Result<ClipboardProbePayload, ClipboardError> {
    #[cfg(target_os = "linux")]
    let wayland_available = std::env::var_os("WAYLAND_DISPLAY").is_some();
    #[cfg(target_os = "linux")]
    if wayland_available && let Some(payload) = wayland_probe().await {
        return Ok(payload);
    }

    match arboard::Clipboard::new() {
        Ok(mut clipboard) => {
            if let Ok(text) = clipboard.get_text()
                && let Some(normalized) = normalize_clipboard_text(&text)
            {
                return Ok(ClipboardProbePayload::Text(normalized));
            }
            if let Ok(image) = clipboard.get_image() {
                return Ok(format_rgba_image_payload(
                    image.width,
                    image.height,
                    &image.bytes,
                ));
            }
            Err(ClipboardError::NoContent)
        }
        Err(err) => Err(ClipboardError::Platform(err.to_string())),
    }
}

/// Text-only live clipboard probe: thin wrapper over [`probe_clipboard`]
/// returning `Err(ClipboardError::NoContent)` when the clipboard holds an
/// image or is empty.
pub async fn probe_clipboard_text() -> Result<String, ClipboardError> {
    match probe_clipboard().await {
        Ok(ClipboardProbePayload::Text(text)) => Ok(text),
        Ok(ClipboardProbePayload::Image { .. }) => Err(ClipboardError::NoContent),
        Err(err) => Err(err),
    }
}

#[cfg(target_os = "linux")]
fn wayland_offers_image(list_types_stdout: &[u8]) -> bool {
    let text = String::from_utf8_lossy(list_types_stdout);
    let mut has_png = false;
    let mut has_any_image = false;
    let mut has_plain_text = false;
    for raw in text.lines() {
        let mime = raw.trim().to_ascii_lowercase();
        if mime == "image/png" {
            has_png = true;
            has_any_image = true;
        } else if mime.starts_with("image/") {
            has_any_image = true;
        } else if mime == "text/plain" || mime.starts_with("text/plain;") {
            has_plain_text = true;
        }
    }
    has_png || (has_any_image && !has_plain_text)
}

#[cfg(target_os = "linux")]
async fn wayland_probe() -> Option<ClipboardProbePayload> {
    let offers_image = match tokio::process::Command::new("wl-paste")
        .arg("--list-types")
        .output()
        .await
    {
        Ok(output) if output.status.success() => wayland_offers_image(&output.stdout),
        _ => false,
    };

    if offers_image {
        let output = tokio::process::Command::new("wl-paste")
            .args(wl_paste_image_args())
            .output()
            .await
            .ok()?;
        if output.status.success() && png_signature_ok(&output.stdout) {
            return Some(format_png_image_payload(&output.stdout));
        }
        return None;
    }

    for mime in ["text/plain;charset=utf-8", "text/plain"] {
        let Ok(output) = tokio::process::Command::new("wl-paste")
            .args(["--no-newline", "--type", mime])
            .output()
            .await
        else {
            continue;
        };
        if !output.status.success() {
            continue;
        }
        if is_binary_clipboard_bytes(&output.stdout) {
            return None;
        }
        if let Some(normalized) = normalize_clipboard_bytes(&output.stdout) {
            return Some(ClipboardProbePayload::Text(normalized));
        }
    }
    None
}

#[cfg(target_os = "linux")]
async fn wayland_image_payload(media_dir: &Path, stem: &str) -> Option<ClipboardPayload> {
    let output = tokio::process::Command::new("wl-paste")
        .args(wl_paste_image_args())
        .output()
        .await
        .ok()?;
    if !output.status.success() || !png_signature_ok(&output.stdout) {
        return None;
    }
    let path = write_media_png(media_dir, stem, &output.stdout).ok()?;
    Some(ClipboardPayload::Image(path))
}

#[cfg(target_os = "linux")]
async fn wayland_text_payload() -> Option<ClipboardPayload> {
    let output = tokio::process::Command::new("wl-paste")
        .args(wl_paste_text_args())
        .output()
        .await
        .ok()?;
    if !output.status.success() || output.stdout.is_empty() {
        return None;
    }
    Some(ClipboardPayload::Text(
        String::from_utf8_lossy(&output.stdout).into_owned(),
    ))
}

fn write_media_png(media_dir: &Path, stem: &str, png: &[u8]) -> Result<PathBuf, ClipboardError> {
    std::fs::create_dir_all(media_dir).map_err(|err| ClipboardError::Io(err.to_string()))?;
    let path = media_dir.join(format!("{stem}.png"));
    std::fs::write(&path, png).map_err(|err| ClipboardError::Io(err.to_string()))?;
    Ok(path)
}

/// Encode raw RGBA bytes (`width * height * 4`) as a minimal, valid,
/// uncompressed PNG (8-bit RGBA, filter 0 per scanline, stored zlib blocks).
/// Returns `None` for degenerate sizes or mismatched pixel buffers.
pub fn encode_png_rgba(width: usize, height: usize, rgba: &[u8]) -> Option<Vec<u8>> {
    if width == 0 || height == 0 || rgba.len() < width * height * 4 {
        return None;
    }
    let mut raw_rows: Vec<u8> = Vec::with_capacity(height * (1 + width * 4));
    for row in 0..height {
        raw_rows.push(0); // filter byte: None
        let start = row * width * 4;
        raw_rows.extend_from_slice(&rgba[start..start + width * 4]);
    }

    let mut out: Vec<u8> = Vec::new();
    out.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&(width as u32).to_be_bytes());
    ihdr.extend_from_slice(&(height as u32).to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]); // bit depth, color type RGBA, compression, filter, interlace
    out.extend_from_slice(&png_chunk(b"IHDR", &ihdr));
    out.extend_from_slice(&png_chunk(b"IDAT", &zlib_stored(&raw_rows)));
    out.extend_from_slice(&png_chunk(b"IEND", &[]));
    Some(out)
}

/// One PNG chunk: `len | type | data | crc32(type||data)`.
fn png_chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(12 + data.len());
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let mut crc_input = Vec::with_capacity(4 + data.len());
    crc_input.extend_from_slice(kind);
    crc_input.extend_from_slice(data);
    out.extend_from_slice(&crc32(&crc_input).to_be_bytes());
    out
}

/// zlib stream of stored (uncompressed) blocks: 2-byte header, blocks of at
/// most 65 535 bytes, and a trailing adler32 checksum.
fn zlib_stored(data: &[u8]) -> Vec<u8> {
    let mut out = vec![0x78, 0x01];
    for (index, block) in data.chunks(65_535).enumerate() {
        let is_last = (index + 1) * 65_535 >= data.len();
        out.push(if is_last { 0x80 } else { 0x00 });
        let len = block.len() as u16;
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&(!len).to_le_bytes());
        out.extend_from_slice(block);
    }
    if data.is_empty() {
        out.push(0x80);
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
    }
    out.extend_from_slice(&adler32(data).to_be_bytes());
    out
}

/// CRC-32 (PNG/IEEE polynomial, bit-by-bit — no table needed for captures).
fn crc32(data: &[u8]) -> u32 {
    let mut crc: u32 = 0xffff_ffff;
    for byte in data {
        crc ^= *byte as u32;
        for _ in 0..8 {
            let mask = crc & 1;
            crc = (crc >> 1) ^ (mask * 0xed_b8_83_20);
        }
    }
    crc ^ 0xffff_ffff
}

/// Adler-32 checksum (zlib default modulus 65 521).
fn adler32(data: &[u8]) -> u32 {
    let mut a: u32 = 1;
    let mut b: u32 = 0;
    for byte in data {
        a = (a + *byte as u32) % 65_521;
        b = (b + a) % 65_521;
    }
    (b << 16) | a
}

#[cfg(test)]
mod tests {
    use super::{
        CLIPBOARD_PROBE_CHAR_CAP, ClipboardProbePayload, adler32, crc32, encode_png_rgba,
        format_png_image_payload, format_rgba_image_payload, is_binary_clipboard_bytes,
        normalize_clipboard_bytes, normalize_clipboard_text, png_dimensions, png_signature_ok,
        wl_paste_image_args, wl_paste_text_args,
    };

    #[test]
    fn normalize_clipboard_text_trims_caps_and_rejects_blank() {
        assert_eq!(normalize_clipboard_text("  hi \n"), Some("hi".to_owned()));
        assert_eq!(normalize_clipboard_text("   "), None);
        assert_eq!(normalize_clipboard_text(""), None);
        let long = "x".repeat(CLIPBOARD_PROBE_CHAR_CAP + 10);
        let capped = normalize_clipboard_text(&long).expect("capped ascii");
        assert_eq!(capped.chars().count(), CLIPBOARD_PROBE_CHAR_CAP);
        // Char-based cap: multibyte text is truncated at a codepoint
        // boundary, never mid-sequence.
        let multibyte = "é".repeat(CLIPBOARD_PROBE_CHAR_CAP + 5);
        let capped = normalize_clipboard_text(&multibyte).expect("capped multibyte");
        assert_eq!(capped.chars().count(), CLIPBOARD_PROBE_CHAR_CAP);
        assert!(capped.is_char_boundary(capped.len()));
    }

    #[test]
    fn wl_paste_argument_lists_match_contract() {
        assert_eq!(
            wl_paste_image_args(),
            vec!["--no-newline", "--type", "image/png"]
        );
        assert_eq!(wl_paste_text_args(), vec!["--no-newline"]);
    }

    #[test]
    fn png_signature_detection() {
        assert!(png_signature_ok(&[
            0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0
        ]));
        assert!(!png_signature_ok(b"GIF89a"));
        assert!(!png_signature_ok(&[0x89, 0x50, 0x4e]));
    }

    #[test]
    fn crc32_and_adler32_match_reference_vectors() {
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
        assert_eq!(adler32(b"Wikipedia"), 0x11e6_0398);
        assert_eq!(adler32(b""), 1);
    }

    #[test]
    fn encode_png_rgba_emits_valid_chunks_and_pixels() {
        let rgba: Vec<u8> = vec![
            255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 0,
        ];
        let png = encode_png_rgba(2, 2, &rgba).expect("encode 2x2 png");
        assert!(png_signature_ok(&png));

        // Walk the chunk stream: IHDR -> IDAT -> IEND, verifying CRCs.
        let mut pos = 8usize;
        let mut seen: Vec<&[u8]> = Vec::new();
        while pos < png.len() {
            let len = u32::from_be_bytes(png[pos..pos + 4].try_into().unwrap()) as usize;
            let kind = &png[pos + 4..pos + 8];
            let data = &png[pos + 8..pos + 8 + len];
            let crc = u32::from_be_bytes(png[pos + 8 + len..pos + 12 + len].try_into().unwrap());
            let mut crc_input = Vec::new();
            crc_input.extend_from_slice(kind);
            crc_input.extend_from_slice(data);
            assert_eq!(
                crc,
                crc32(&crc_input),
                "bad CRC for chunk {:?}",
                std::str::from_utf8(kind)
            );
            seen.push(kind);
            pos += 12 + len;
        }
        assert_eq!(seen, vec![b"IHDR", b"IDAT", b"IEND"]);

        // IHDR fields: 2x2, 8-bit RGBA.
        let ihdr = &png[8 + 4 + 4..8 + 12 + 13];
        assert_eq!(u32::from_be_bytes(ihdr[0..4].try_into().unwrap()), 2);
        assert_eq!(u32::from_be_bytes(ihdr[4..8].try_into().unwrap()), 2);
        assert_eq!(ihdr[8], 8);
        assert_eq!(ihdr[9], 6);

        // IDAT zlib stream: stored blocks carry the filtered scanlines.
        let idat_start = 8 + 12 + 13;
        let idat_len =
            u32::from_be_bytes(png[idat_start..idat_start + 4].try_into().unwrap()) as usize;
        let idat = &png[idat_start + 8..idat_start + 8 + idat_len];
        assert_eq!(idat[0..2], [0x78, 0x01], "zlib header");
        assert_eq!(idat[2], 0x80, "final stored block");
        let block_len = u16::from_le_bytes(idat[3..5].try_into().unwrap()) as usize;
        assert_eq!(block_len, 2 * (1 + 2 * 4), "two filtered scanlines");
        assert_eq!(
            !u16::from_le_bytes(idat[5..7].try_into().unwrap()),
            block_len as u16
        );
        let pixels = &idat[7..7 + block_len];
        let expected: Vec<u8> = vec![
            0, 255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 0, 255, 255, 255, 255, 255, 0,
        ];
        assert_eq!(pixels, expected.as_slice(), "stored pixel payload");
        assert_eq!(
            u32::from_be_bytes(idat[7 + block_len..11 + block_len].try_into().unwrap()),
            adler32(expected.as_slice()),
            "adler32 over filtered rows"
        );
    }

    #[test]
    fn encode_rejects_degenerate_inputs() {
        assert!(encode_png_rgba(0, 1, &[0, 0, 0, 0]).is_none());
        assert!(encode_png_rgba(1, 1, &[0, 0, 0]).is_none());
    }

    #[test]
    fn png_dimensions_parses_valid_ihdr_and_rejects_short_or_zero() {
        let rgba = vec![0u8; 3 * 2 * 4];
        let png = encode_png_rgba(3, 2, &rgba).expect("encode 3x2 png");
        assert_eq!(png_dimensions(&png), Some((3, 2)));

        assert_eq!(png_dimensions(&png[..23]), None);
        assert_eq!(png_dimensions(b"GIF89a01234567890123456789"), None);

        let mut zero_w = png.clone();
        zero_w[16..20].copy_from_slice(&0u32.to_be_bytes());
        assert_eq!(png_dimensions(&zero_w), None);

        let mut zero_h = png;
        zero_h[20..24].copy_from_slice(&0u32.to_be_bytes());
        assert_eq!(png_dimensions(&zero_h), None);
    }

    #[test]
    fn binary_and_nul_clipboard_inputs_are_rejected() {
        let png = encode_png_rgba(1, 1, &[255, 0, 0, 255]).expect("encode 1x1 png");
        assert!(is_binary_clipboard_bytes(&png));
        assert_eq!(normalize_clipboard_bytes(&png), None);

        assert!(is_binary_clipboard_bytes(b"hello\0world"));
        assert_eq!(normalize_clipboard_bytes(b"hello\0world"), None);
        assert_eq!(normalize_clipboard_text("hello\0world"), None);

        assert!(!is_binary_clipboard_bytes(b"plain text"));
        assert_eq!(
            normalize_clipboard_bytes(b"  plain text \n"),
            Some("plain text".to_owned())
        );
    }

    #[test]
    fn clipboard_probe_payload_formats_image_fingerprints() {
        let png = encode_png_rgba(2, 3, &[0u8; 2 * 3 * 4]).expect("encode 2x3 png");
        let payload = format_png_image_payload(&png);
        match payload {
            ClipboardProbePayload::Image {
                fingerprint,
                dimensions,
            } => {
                assert_eq!(dimensions, Some((2, 3)));
                assert!(
                    fingerprint.starts_with("image:2x3:"),
                    "unexpected fingerprint: {fingerprint}"
                );
                let suffix = fingerprint.strip_prefix("image:2x3:").unwrap();
                assert_eq!(suffix.len(), 16);
                assert!(suffix.chars().all(|c| c.is_ascii_hexdigit()));
            }
            ClipboardProbePayload::Text(_) => panic!("expected image payload"),
        }

        // Truncated PNG (signature only, no IHDR dimensions) uses wayland fallback prefix.
        let truncated = [0x89u8, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x01];
        match format_png_image_payload(&truncated) {
            ClipboardProbePayload::Image {
                fingerprint,
                dimensions,
            } => {
                assert_eq!(dimensions, None);
                assert!(
                    fingerprint.starts_with("image:wayland:"),
                    "unexpected fingerprint: {fingerprint}"
                );
            }
            ClipboardProbePayload::Text(_) => panic!("expected image payload"),
        }

        // RGBA fallback fingerprint changes with dimensions and pixels.
        let a = format_rgba_image_payload(2, 2, &[1u8; 16]);
        let b = format_rgba_image_payload(2, 2, &[2u8; 16]);
        let c = format_rgba_image_payload(4, 1, &[1u8; 16]);
        assert_ne!(a, b);
        assert_ne!(a, c);
        if let ClipboardProbePayload::Image {
            fingerprint,
            dimensions,
        } = a
        {
            assert_eq!(dimensions, Some((2, 2)));
            assert!(fingerprint.starts_with("image:2x2:"));
        } else {
            panic!("expected image payload");
        }
    }
}
