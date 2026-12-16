//! Pure-Rust GGUF header-tensor kind probe for Custom Local AI models.
//!
//! Mirrors the Mobile probe (`ModelImport.probeGguf` in essencia-mobile):
//! validates the `GGUF` magic and version (2 or 3), walks the metadata
//! key/value section (skipping values), then scans tensor *names* only —
//! text models carry `token_embd.weight`, vision projectors carry
//! vision-tower tensors (`v.*` / `mm.*` / `mm_in_proj.weight`) and no
//! embedding. Combined files (both signals) classify as text. Both accepted
//! versions share the 64-bit counts/dimensions/offset layout — v2 already
//! widened them, only v1 reads 32 bits — so probing v2 with 32-bit reads
//! misaligns the whole walk.
//!
//! Every structural surprise (truncated window, bad magic/version, absurd
//! counts, unknown value type) yields [`GgufProbe::Unknown`] instead of
//! panicking, so a header window can be probed without trusting the file.
//! Zero new dependencies: std only.
//!
//! Divergence from Mobile: desktop Custom slots are typed (LLM model vs
//! `--mmproj` vision projector), so [`GgufKind::Unknown`] serves neither
//! slot until the file is replaced — there is no legacy both-slots kind.

use std::fs::File;
use std::io::Read;
use std::path::Path;

/// Header window read from disk when probing a file (16 MiB, mirroring
/// Mobile's bounded header window).
pub const GGUF_HEADER_WINDOW_BYTES: u64 = 16 * 1024 * 1024;

/// Tensor/metadata count caps from Mobile's bounded walker: anything
/// beyond these is structural nonsense, not a real model header.
const MAX_TENSORS: u64 = 100_000;
const MAX_KV_PAIRS: u64 = 1_000_000;
const MAX_STRING_BYTES: u64 = 1_000_000;
const MAX_ARRAY_ELEMENTS: u64 = 10_000_000;
const MAX_TENSOR_DIMS: u32 = 8;

/// Classification of a Custom GGUF file by its header tensor names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GgufKind {
    /// Text LLM GGUF (carries `token_embd.weight`).
    Text,
    /// Vision projector GGUF (`--mmproj`): vision-tower tensors, no
    /// embedding — or an unparseable header whose file name says `mmproj`.
    Vision,
    /// Truncated, non-GGUF, unsupported-version, or tensor-name silent.
    Unknown,
}

impl GgufKind {
    /// Human badge label for the Settings kind badge (never the enum name).
    pub fn label(self) -> &'static str {
        match self {
            Self::Text => "Text GGUF",
            Self::Vision => "Vision GGUF",
            Self::Unknown => "Unknown GGUF",
        }
    }

    /// Whether this kind may serve the Custom LLM (text) slot.
    pub fn supports_text_model(self) -> bool {
        matches!(self, Self::Text)
    }

    /// Whether this kind may serve the Custom `--mmproj` vision slot.
    pub fn supports_mmproj(self) -> bool {
        matches!(self, Self::Vision)
    }
}

/// Raw header-probe outcome before the file-name fallback is applied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GgufProbe {
    /// `token_embd.weight` observed (wins over vision signals).
    Text,
    /// Vision-tower tensors observed (`v.*` / `mm.*` / `mm_in_proj.weight`).
    Vision,
    /// Bad magic/version, truncated window, or no classifying tensor.
    Unknown,
}

/// `true` when the bytes start with the ASCII GGUF magic.
pub fn is_gguf_header(bytes: &[u8]) -> bool {
    bytes.len() >= 4 && &bytes[..4] == b"GGUF"
}

/// Classifies a GGUF header window (first bytes of the file, up to
/// [`GGUF_HEADER_WINDOW_BYTES`]) as text or vision-projector by tensor
/// names, applying Mobile's file-name fallback: an unparseable window
/// whose name contains `mmproj` (case-insensitive) is vision, anything
/// else unparseable stays unknown.
pub fn classify_gguf_header(bytes: &[u8], file_name: &str) -> GgufKind {
    match probe_gguf_header(bytes) {
        GgufProbe::Text => GgufKind::Text,
        GgufProbe::Vision => GgufKind::Vision,
        GgufProbe::Unknown => {
            if file_name.to_lowercase().contains("mmproj") {
                GgufKind::Vision
            } else {
                GgufKind::Unknown
            }
        }
    }
}

/// Probes a GGUF file on disk: reads only the bounded header window, then
/// classifies via [`classify_gguf_header`]. Unreadable files fall back to
/// the file name alone (missing files classify [`GgufKind::Unknown`]
/// unless named like a projector).
pub fn probe_gguf_path(path: &Path) -> GgufKind {
    let file_name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let window = File::open(path).and_then(|mut file| {
        let mut bytes = Vec::new();
        file.by_ref()
            .take(GGUF_HEADER_WINDOW_BYTES)
            .read_to_end(&mut bytes)?;
        Ok(bytes)
    });
    match window {
        Ok(bytes) => classify_gguf_header(&bytes, &file_name),
        Err(_) => classify_gguf_header(&[], &file_name),
    }
}

/// Minimal bounded GGUF v2/v3 header walker (metadata skipped, tensor
/// names scanned). Any structural surprise → [`GgufProbe::Unknown`].
pub fn probe_gguf_header(bytes: &[u8]) -> GgufProbe {
    let mut reader = Reader::new(bytes);
    let probe = (|| -> Option<GgufProbe> {
        if reader.bytes(4)? != b"GGUF" {
            return Some(GgufProbe::Unknown);
        }
        let version = reader.u32()?;
        // GGUF v1 used 32-bit string lengths and a different tensor-info
        // layout; only v2/v3 share the walker Mobile accepts.
        if version != 2 && version != 3 {
            return Some(GgufProbe::Unknown);
        }
        // v2 and v3 share the wide layout: tensor/metadata counts, tensor
        // dimensions and tensor offsets are all 64-bit, so `wide` keys on
        // `version >= 2`, not `>= 3`. The 32-bit arms document v1's shape,
        // which the version gate above already rejects.
        let wide = version >= 2;
        let tensor_count = if wide {
            reader.u64()?
        } else {
            reader.u32()? as u64
        };
        let kv_count = if wide {
            reader.u64()?
        } else {
            reader.u32()? as u64
        };
        if tensor_count > MAX_TENSORS || kv_count > MAX_KV_PAIRS {
            return Some(GgufProbe::Unknown);
        }
        for _ in 0..kv_count {
            reader.gguf_string()?; // key (discarded — values drive the walk)
            reader.skip_value()?;
        }
        let mut has_embedding = false;
        let mut has_vision = false;
        for _ in 0..tensor_count {
            let name = reader.gguf_string()?;
            let n_dims = reader.u32()?;
            if n_dims > MAX_TENSOR_DIMS {
                return Some(GgufProbe::Unknown);
            }
            for _ in 0..n_dims {
                if wide {
                    reader.u64()?;
                } else {
                    reader.u32()?;
                }
            }
            reader.u32()?; // tensor type
            if wide {
                reader.u64()?;
            } else {
                reader.u32()?;
            } // offset
            if name == "token_embd.weight" {
                has_embedding = true;
            } else if name.starts_with("v.")
                || name.starts_with("mm.")
                || name == "mm_in_proj.weight"
            {
                has_vision = true;
            }
            if has_embedding && has_vision {
                break;
            }
        }
        Some(match (has_embedding, has_vision) {
            (true, _) => GgufProbe::Text,
            (false, true) => GgufProbe::Vision,
            (false, false) => GgufProbe::Unknown,
        })
    })();
    probe.unwrap_or(GgufProbe::Unknown)
}

/// Little-endian bounded cursor over a header window; every read returns
/// `None` on truncation so the walker can bail out to `Unknown`.
struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, pos: 0 }
    }

    fn bytes(&mut self, len: usize) -> Option<&'a [u8]> {
        let end = self.pos.checked_add(len)?;
        if end > self.bytes.len() {
            return None;
        }
        let out = &self.bytes[self.pos..end];
        self.pos = end;
        Some(out)
    }

    fn u8(&mut self) -> Option<u8> {
        let byte = *self.bytes.get(self.pos)?;
        self.pos += 1;
        Some(byte)
    }

    fn u16(&mut self) -> Option<u16> {
        let lo = self.u8()? as u16;
        let hi = self.u8()? as u16;
        Some(lo | (hi << 8))
    }

    fn u32(&mut self) -> Option<u32> {
        let mut value = 0u32;
        for shift in [0, 8, 16, 24] {
            value |= (self.u8()? as u32) << shift;
        }
        Some(value)
    }

    fn u64(&mut self) -> Option<u64> {
        let mut value = 0u64;
        for shift in [0, 8, 16, 24, 32, 40, 48, 56] {
            value |= (self.u8()? as u64) << shift;
        }
        Some(value)
    }

    fn gguf_string(&mut self) -> Option<String> {
        let len = self.u64()?;
        if len > MAX_STRING_BYTES {
            return None;
        }
        let raw = self.bytes(len as usize)?;
        Some(String::from_utf8_lossy(raw).into_owned())
    }

    fn skip_bytes(&mut self, len: u64) -> Option<()> {
        let len = usize::try_from(len).ok()?;
        self.bytes(len)?;
        Some(())
    }

    /// Skips one metadata value by its GGUF type id (v2/v3 encoding).
    fn skip_value(&mut self) -> Option<()> {
        match self.u32()? {
            0 | 1 | 7 => {
                self.u8()?; // UINT8, INT8, BOOL
            }
            2 | 3 => {
                self.u16()?; // UINT16, INT16
            }
            4..=6 => {
                self.u32()?; // UINT32, INT32, FLOAT32
            }
            10..=12 => {
                self.u64()?; // UINT64, INT64, FLOAT64
            }
            8 => {
                self.gguf_string()?; // STRING
            }
            9 => {
                // ARRAY: element type + count + elements.
                let elem_type = self.u32()?;
                let count = self.u64()?;
                if count > MAX_ARRAY_ELEMENTS {
                    return None;
                }
                match elem_type {
                    8 => {
                        for _ in 0..count {
                            self.gguf_string()?;
                        }
                    }
                    0 | 1 | 7 => self.skip_bytes(count)?,
                    2 | 3 => self.skip_bytes(count.checked_mul(2)?)?,
                    4..=6 => self.skip_bytes(count.checked_mul(4)?)?,
                    10..=12 => self.skip_bytes(count.checked_mul(8)?)?,
                    _ => return None,
                }
            }
            _ => return None,
        }
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn push_gguf_string(out: &mut Vec<u8>, value: &str) {
        out.extend_from_slice(&(value.len() as u64).to_le_bytes());
        out.extend_from_slice(value.as_bytes());
    }

    /// Builds a synthetic GGUF header: magic + version + counts, a string
    /// KV, a u32 KV, and a u32-array KV (exercising `skip_value`), then
    /// tensor infos for `tensors` (2 dims each). Versions 2 and 3 encode
    /// the counts, dimensions and offsets as `u64` — v2 already widened
    /// them — while v1 (and any older version) keeps the `u32` shape the
    /// probe must reject.
    fn synthetic_gguf(version: u32, tensors: &[&str]) -> Vec<u8> {
        let wide = version >= 2;
        let mut out = Vec::new();
        out.extend_from_slice(b"GGUF");
        out.extend_from_slice(&version.to_le_bytes());
        if wide {
            out.extend_from_slice(&(tensors.len() as u64).to_le_bytes());
            out.extend_from_slice(&3u64.to_le_bytes());
        } else {
            out.extend_from_slice(&(tensors.len() as u32).to_le_bytes());
            out.extend_from_slice(&3u32.to_le_bytes());
        }
        push_gguf_string(&mut out, "general.name");
        out.extend_from_slice(&8u32.to_le_bytes()); // STRING
        push_gguf_string(&mut out, "synthetic-test");
        push_gguf_string(&mut out, "general.quantization_version");
        out.extend_from_slice(&4u32.to_le_bytes()); // UINT32
        out.extend_from_slice(&2u32.to_le_bytes());
        push_gguf_string(&mut out, "tokenizer.ggml.merges");
        out.extend_from_slice(&9u32.to_le_bytes()); // ARRAY
        out.extend_from_slice(&4u32.to_le_bytes()); // elem UINT32
        out.extend_from_slice(&2u64.to_le_bytes()); // count
        out.extend_from_slice(&7u32.to_le_bytes());
        out.extend_from_slice(&9u32.to_le_bytes());
        for name in tensors {
            push_gguf_string(&mut out, name);
            out.extend_from_slice(&2u32.to_le_bytes()); // n_dims
            if wide {
                out.extend_from_slice(&4u64.to_le_bytes());
                out.extend_from_slice(&4u64.to_le_bytes());
            } else {
                out.extend_from_slice(&4u32.to_le_bytes());
                out.extend_from_slice(&4u32.to_le_bytes());
            }
            out.extend_from_slice(&0u32.to_le_bytes()); // tensor type
            if wide {
                out.extend_from_slice(&0u64.to_le_bytes());
            } else {
                out.extend_from_slice(&0u32.to_le_bytes());
            }
        }
        out
    }

    #[test]
    fn valid_text_gguf_classifies_as_text() {
        for version in [2, 3] {
            let bytes = synthetic_gguf(version, &["token_embd.weight", "blk.0.attn.weight"]);
            assert_eq!(probe_gguf_header(&bytes), GgufProbe::Text, "v{version}");
            assert_eq!(
                classify_gguf_header(&bytes, "model.gguf"),
                GgufKind::Text,
                "v{version}"
            );
            assert!(GgufKind::Text.supports_text_model());
            assert!(!GgufKind::Text.supports_mmproj());
        }
    }

    #[test]
    fn vision_and_mmproj_gguf_classify_as_vision() {
        for tensors in [
            &["v.conv.weight", "mm_in_proj.weight"][..],
            &["mm.0.weight"][..],
            &["mm_in_proj.weight"][..],
        ] {
            for version in [2, 3] {
                let bytes = synthetic_gguf(version, tensors);
                assert_eq!(
                    probe_gguf_header(&bytes),
                    GgufProbe::Vision,
                    "{tensors:?} v{version}"
                );
                assert_eq!(
                    classify_gguf_header(&bytes, "projector.gguf"),
                    GgufKind::Vision,
                    "{tensors:?} v{version}"
                );
            }
        }
        assert!(GgufKind::Vision.supports_mmproj());
        assert!(!GgufKind::Vision.supports_text_model());
        assert_eq!(GgufKind::Vision.label(), "Vision GGUF");
        assert_eq!(GgufKind::Text.label(), "Text GGUF");
    }

    #[test]
    fn gguf_v2_reads_the_64_bit_counts_dims_and_offsets() {
        // Regression: a v2 header stores counts, dimensions and offsets as
        // 64-bit values. Build one whose dims and offset only fit in `u64` —
        // a 32-bit walk would misalign here and fall off the end instead of
        // classifying.
        let mut out = Vec::new();
        out.extend_from_slice(b"GGUF");
        out.extend_from_slice(&2u32.to_le_bytes());
        out.extend_from_slice(&1u64.to_le_bytes()); // tensor count
        out.extend_from_slice(&0u64.to_le_bytes()); // kv count
        push_gguf_string(&mut out, "token_embd.weight");
        out.extend_from_slice(&2u32.to_le_bytes()); // n_dims
        out.extend_from_slice(&5_000_000_000u64.to_le_bytes()); // dim beyond u32
        out.extend_from_slice(&3_000_000_000u64.to_le_bytes()); // dim beyond u32
        out.extend_from_slice(&0u32.to_le_bytes()); // tensor type
        out.extend_from_slice(&9_000_000_000u64.to_le_bytes()); // offset beyond u32
        assert_eq!(probe_gguf_header(&out), GgufProbe::Text);
        assert_eq!(
            classify_gguf_header(&out, "custom-v2-model.gguf"),
            GgufKind::Text
        );
        assert_eq!(
            probe_gguf_header(&out[..out.len() - 1]),
            GgufProbe::Unknown,
            "truncated u64 offset is structural nonsense"
        );
    }

    #[test]
    fn combined_text_and_vision_tensors_classify_as_text() {
        // Mirrors Mobile: the embedding signal wins over vision tensors.
        for version in [2, 3] {
            let bytes = synthetic_gguf(version, &["v.conv.weight", "token_embd.weight"]);
            assert_eq!(probe_gguf_header(&bytes), GgufProbe::Text, "v{version}");
            assert_eq!(
                classify_gguf_header(&bytes, "mmproj-model.gguf"),
                GgufKind::Text,
                "v{version}"
            );
        }
    }

    #[test]
    fn truncated_and_non_gguf_inputs_are_rejected_as_unknown() {
        assert_eq!(probe_gguf_header(&[]), GgufProbe::Unknown);
        assert_eq!(probe_gguf_header(b"GGU"), GgufProbe::Unknown);
        assert_eq!(
            probe_gguf_header(b"NOPE not a gguf at all"),
            GgufProbe::Unknown
        );
        assert!(!is_gguf_header(b"NOPE"));
        assert!(is_gguf_header(b"GGUF...."));

        // Unsupported versions are invalid files for this walker.
        for version in [0, 1, 4, 99] {
            let bytes = synthetic_gguf(version, &["token_embd.weight"]);
            assert_eq!(
                probe_gguf_header(&bytes),
                GgufProbe::Unknown,
                "version {version} must be rejected"
            );
        }

        // Truncation at several depths of a valid header never classifies.
        for version in [2, 3] {
            let full = synthetic_gguf(version, &["token_embd.weight", "v.conv.weight"]);
            for cut in [4, 8, 12, 20, full.len() / 2, full.len() - 1] {
                assert_eq!(
                    probe_gguf_header(&full[..cut]),
                    GgufProbe::Unknown,
                    "v{version} truncated at {cut} bytes"
                );
            }
            // Sanity: the untruncated original does classify.
            assert_eq!(probe_gguf_header(&full), GgufProbe::Text, "v{version}");
        }
    }

    #[test]
    fn tensor_silent_header_is_unknown_and_mmproj_name_falls_back_to_vision() {
        let bytes = synthetic_gguf(3, &["blk.0.ffn.weight"]);
        assert_eq!(probe_gguf_header(&bytes), GgufProbe::Unknown);
        assert_eq!(
            classify_gguf_header(&bytes, "model.gguf"),
            GgufKind::Unknown
        );
        assert_eq!(
            classify_gguf_header(&bytes, "mmproj-model-f16.gguf"),
            GgufKind::Vision
        );
        assert_eq!(
            classify_gguf_header(&bytes, "MMPROJ-f16.gguf"),
            GgufKind::Vision,
            "fallback is case-insensitive"
        );
        // Garbage bytes with a projector name still fall back to vision.
        assert_eq!(
            classify_gguf_header(b"garbage", "mmproj.gguf"),
            GgufKind::Vision
        );
        assert_eq!(
            classify_gguf_header(b"garbage", "model.gguf"),
            GgufKind::Unknown
        );
    }

    #[test]
    fn probe_gguf_path_reads_the_header_window_on_disk() {
        let dir = std::env::temp_dir().join(format!("essencia-gguf-probe-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("create probe temp dir");
        let text_path = dir.join("custom-text.gguf");
        let vision_path = dir.join("custom-mmproj.gguf");
        let junk_path = dir.join("not-a-model.gguf");
        let mut text_file = File::create(&text_path).expect("create text probe file");
        text_file
            .write_all(&synthetic_gguf(3, &["token_embd.weight"]))
            .expect("write text probe header");
        drop(text_file);
        let mut vision_file = File::create(&vision_path).expect("create vision probe file");
        vision_file
            .write_all(&synthetic_gguf(2, &["v.conv.weight"]))
            .expect("write vision probe header (v2)");
        drop(vision_file);
        std::fs::write(&junk_path, b"definitely not gguf").expect("write junk probe file");

        assert_eq!(probe_gguf_path(&text_path), GgufKind::Text);
        assert_eq!(probe_gguf_path(&vision_path), GgufKind::Vision);
        assert_eq!(probe_gguf_path(&junk_path), GgufKind::Unknown);
        assert_eq!(
            probe_gguf_path(&dir.join("missing.gguf")),
            GgufKind::Unknown,
            "missing files are unknown, never a panic"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
