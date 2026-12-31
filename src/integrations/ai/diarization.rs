//! Layer 4 — offline speaker diarization and voiceprint extraction over
//! `sherpa-onnx` 2.0.4 (Desktop ADR-0011 Slice 2).
//!
//! Uses only `sherpa-onnx-pyannote-segmentation-3-0.onnx` and
//! `wespeaker_en_voxceleb_resnet34_LM.onnx` (`CAM++` explicitly rejected).
//! Engines are constructed per run and dropped immediately afterward so ~52 MB
//! RAM returns to the OS. Strict Layer 4: no `iced`, `app`, `services`, or
//! `database` imports.

use std::collections::BTreeMap;
use std::path::Path;

use essencia_core::diarization::{
    ClusterEmbedding, EMBEDDING_DIM, MIN_PROFILE_SPEECH_MS, SpeakerTurn,
    consolidate_micro_clusters, l2_normalize, merge_embedding_running_avg,
};
use sherpa_onnx::{
    FastClusteringConfig, OfflineSpeakerDiarization, OfflineSpeakerDiarizationConfig,
    OfflineSpeakerSegmentationModelConfig, OfflineSpeakerSegmentationPyannoteModelConfig,
    SpeakerEmbeddingExtractor, SpeakerEmbeddingExtractorConfig,
};

use super::AiError;

/// Canonical sample rate expected by pyannote 3.0 and WeSpeaker ResNet34-LM.
pub const DIARIZATION_SAMPLE_RATE: u32 = 16_000;
/// Fast-clustering cosine distance threshold (shared with Android wrapper).
pub const DIARIZATION_CLUSTER_THRESHOLD: f32 = 0.90;
/// Minimum speech turn duration kept by segmentation (seconds).
pub const DIARIZATION_MIN_DURATION_ON: f32 = 0.5;
/// Minimum silence gap splitting turns (seconds).
pub const DIARIZATION_MIN_DURATION_OFF: f32 = 0.5;
/// Maximum audio sampled per speaker cluster centroid (20 s @ 16 kHz).
const MAX_CLUSTER_SAMPLES: usize = 20 * DIARIZATION_SAMPLE_RATE as usize;
/// Minimum per-slice length fed individually into the embedding extractor (0.5 s).
const MIN_EMBED_SLICE_SAMPLES: usize = (DIARIZATION_SAMPLE_RATE / 2) as usize;

/// Output of one offline speaker diarization run.
#[derive(Debug, Clone, PartialEq)]
pub struct DiarizationOutput {
    /// Diarized speaker turns ordered by `start_ms`.
    pub turns: Vec<SpeakerTurn>,
    /// L2-normalized 256-dim cluster centroids for clusters with >= 1.5 s speech.
    pub clusters: Vec<ClusterEmbedding>,
}

/// Honest extension + existence validation for a speaker ONNX model path
/// (Pass 1.7): rejects non-`.onnx` names with a clear actionable error.
pub fn validate_speaker_onnx_file(label: &str, path: &Path) -> Result<(), AiError> {
    if !path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("onnx"))
    {
        return Err(AiError::Parse(format!(
            "{label} must be a .onnx model file (got {}).",
            path.display()
        )));
    }
    if !path.is_file() {
        return Err(AiError::Unavailable(format!(
            "{label} not found at {}.",
            path.display()
        )));
    }
    Ok(())
}

/// Honest 256-dim voiceprint contract guard (Pass 1.7):
/// `essencia_core::diarization::EMBEDDING_DIM` little-endian f32 values.
pub fn validate_embedding_dim(raw: &[f32]) -> Result<(), AiError> {
    if raw.len() != EMBEDDING_DIM {
        return Err(AiError::Parse(format!(
            "Custom speaker embedding model must output 256-dim vectors (got {}).",
            raw.len()
        )));
    }
    Ok(())
}

fn clamp_threads(requested: i32) -> i32 {
    let available = std::thread::available_parallelism()
        .map(|n| n.get() as i32)
        .unwrap_or(4)
        .clamp(1, 4);
    requested.clamp(1, available)
}

/// Decodes a WAV file (PCM 8/16/24/32-bit or IEEE float 32/64-bit, mono or
/// multi-channel, including `WAVE_FORMAT_EXTENSIBLE`) and linearly resamples
/// to 16 kHz mono `f32` in `[-1.0, 1.0]`.
pub fn decode_wav_16k_mono(wav_path: &Path) -> Result<Vec<f32>, AiError> {
    let bytes = std::fs::read(wav_path).map_err(AiError::Io)?;
    decode_wav_bytes_16k_mono(&bytes)
}

/// Pure byte-slice decoder backing [`decode_wav_16k_mono`] (unit-testable).
pub fn decode_wav_bytes_16k_mono(bytes: &[u8]) -> Result<Vec<f32>, AiError> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(AiError::Parse("not a RIFF/WAVE file".to_owned()));
    }
    let mut fmt: Option<(u16, u16, u16, u32)> = None;
    let mut data: Option<&[u8]> = None;
    let mut cursor = 12usize;
    while cursor + 8 <= bytes.len() {
        let id = &bytes[cursor..cursor + 4];
        let size = read_u32_le(&bytes[cursor + 4..cursor + 8])
            .ok_or_else(|| AiError::Parse("truncated WAV chunk size".to_owned()))?
            as usize;
        let start = cursor + 8;
        let end = start
            .checked_add(size)
            .ok_or_else(|| AiError::Parse("WAV chunk overflow".to_owned()))?
            .min(bytes.len());
        match id {
            b"fmt " if fmt.is_none() && end - start >= 16 => {
                let raw_code = read_u16_le(&bytes[start..start + 2]).unwrap_or(0);
                let channels = read_u16_le(&bytes[start + 2..start + 4]).unwrap_or(0);
                let sample_rate = read_u32_le(&bytes[start + 4..start + 8]).unwrap_or(0);
                let bits = read_u16_le(&bytes[start + 14..start + 16]).unwrap_or(0);
                let code = if raw_code == 0xFFFE && end - start >= 26 {
                    read_u16_le(&bytes[start + 24..start + 26]).unwrap_or(raw_code)
                } else {
                    raw_code
                };
                fmt = Some((code, channels, bits, sample_rate));
            }
            b"data" if data.is_none() => data = Some(&bytes[start..end]),
            _ => {}
        }
        cursor = end + (size & 1);
    }
    let (code, channels, bits, sample_rate) =
        fmt.ok_or_else(|| AiError::Parse("WAV file missing fmt chunk".to_owned()))?;
    let data = data.ok_or_else(|| AiError::Parse("WAV file missing data chunk".to_owned()))?;
    if channels == 0 || sample_rate == 0 {
        return Err(AiError::Parse(
            "invalid WAV channel count or rate".to_owned(),
        ));
    }
    let sample_bytes = match (code, bits) {
        (1, 8) => 1usize,
        (1, 16) => 2usize,
        (1, 24) => 3usize,
        (1, 32) | (3, 32) => 4usize,
        (3, 64) => 8usize,
        _ => {
            return Err(AiError::Unavailable(format!(
                "unsupported WAV encoding (format={code}, bits={bits})"
            )));
        }
    };
    let channels_usize = channels as usize;
    let frame_bytes = sample_bytes * channels_usize;
    let frames = data.len() / frame_bytes;
    let mut mono = Vec::with_capacity(frames);
    for frame in 0..frames {
        let base = frame * frame_bytes;
        let mut sum = 0.0f32;
        for ch in 0..channels_usize {
            let at = base + ch * sample_bytes;
            let s = match (code, bits) {
                (1, 8) => (f32::from(data[at]) - 128.0) / 128.0,
                (1, 16) => f32::from(i16::from_le_bytes([data[at], data[at + 1]])) / 32_768.0,
                (1, 24) => {
                    let raw = (i32::from(data[at])
                        | (i32::from(data[at + 1]) << 8)
                        | (i32::from(data[at + 2]) << 16))
                        << 8
                        >> 8;
                    raw as f32 / 8_388_608.0
                }
                (1, 32) => {
                    i32::from_le_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]]) as f32
                        / 2_147_483_648.0
                }
                (3, 32) => f32::from_le_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]]),
                (3, 64) => f64::from_le_bytes([
                    data[at],
                    data[at + 1],
                    data[at + 2],
                    data[at + 3],
                    data[at + 4],
                    data[at + 5],
                    data[at + 6],
                    data[at + 7],
                ]) as f32,
                _ => unreachable!(),
            };
            sum += s;
        }
        mono.push(sum / channels_usize as f32);
    }
    if sample_rate == DIARIZATION_SAMPLE_RATE || mono.is_empty() {
        return Ok(mono);
    }
    Ok(resample_linear(&mono, sample_rate, DIARIZATION_SAMPLE_RATE))
}

fn resample_linear(input: &[f32], src_rate: u32, dst_rate: u32) -> Vec<f32> {
    if input.len() <= 1 || src_rate == dst_rate {
        return input.to_vec();
    }
    let ratio = f64::from(src_rate) / f64::from(dst_rate);
    let out_len =
        ((input.len() as f64) * f64::from(dst_rate) / f64::from(src_rate)).round() as usize;
    let mut out = Vec::with_capacity(out_len.max(1));
    let last = input.len() - 1;
    for i in 0..out_len.max(1) {
        let pos = i as f64 * ratio;
        let idx = pos.floor() as usize;
        if idx >= last {
            out.push(input[last]);
        } else {
            let frac = (pos - idx as f64) as f32;
            out.push(input[idx] * (1.0 - frac) + input[idx + 1] * frac);
        }
    }
    out
}

fn read_u16_le(bytes: &[u8]) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.try_into().ok()?))
}

fn read_u32_le(bytes: &[u8]) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.try_into().ok()?))
}

/// Collects non-overlapping turn audio slices (up to [`MAX_CLUSTER_SAMPLES`])
/// for one speaker cluster, ordered chronologically.
pub(crate) fn collect_cluster_slices<'a>(
    samples: &'a [f32],
    turns: &[&SpeakerTurn],
    sample_rate: u32,
) -> Vec<&'a [f32]> {
    let mut remaining = MAX_CLUSTER_SAMPLES;
    let mut last_end = 0usize;
    let mut slices = Vec::new();
    for turn in turns {
        if remaining == 0 {
            break;
        }
        let start = ((turn.start_ms.saturating_mul(u64::from(sample_rate))) / 1_000) as usize;
        let end = ((turn.end_ms.saturating_mul(u64::from(sample_rate))) / 1_000) as usize;
        let start = start.max(last_end).min(samples.len());
        let end = end.min(samples.len());
        if end <= start {
            continue;
        }
        let take = (end - start).min(remaining);
        slices.push(&samples[start..start + take]);
        remaining -= take;
        last_end = start + take;
    }
    slices
}

fn extract_slice_embedding(
    extractor: &SpeakerEmbeddingExtractor,
    slice: &[f32],
) -> Result<Option<Vec<f32>>, AiError> {
    let Some(stream) = extractor.create_stream() else {
        return Ok(None);
    };
    stream.accept_waveform(DIARIZATION_SAMPLE_RATE as i32, slice);
    stream.input_finished();
    if !extractor.is_ready(&stream) {
        return Ok(None);
    }
    let Some(raw) = extractor.compute(&stream) else {
        return Ok(None);
    };
    validate_embedding_dim(&raw)?;
    Ok(l2_normalize(&raw))
}

/// Runs offline speaker diarization and per-cluster voiceprint extraction.
/// Designed to run inside `tokio::task::spawn_blocking`. Constructs and drops
/// `sherpa-onnx` objects sequentially per run to minimize peak RAM.
pub fn diarize_wav(
    seg_model: &Path,
    emb_model: &Path,
    wav_path: &Path,
    num_threads: i32,
) -> Result<DiarizationOutput, AiError> {
    diarize_wav_with_options(
        seg_model,
        emb_model,
        wav_path,
        num_threads,
        DIARIZATION_CLUSTER_THRESHOLD,
        DIARIZATION_MIN_DURATION_ON,
    )
}

/// Runs offline speaker diarization with explicit clustering threshold and
/// minimum turn duration overrides (used by the long-audio bench sweeper).
pub fn diarize_wav_with_options(
    seg_model: &Path,
    emb_model: &Path,
    wav_path: &Path,
    num_threads: i32,
    cluster_threshold: f32,
    min_duration_on: f32,
) -> Result<DiarizationOutput, AiError> {
    if !seg_model.is_file() {
        return Err(AiError::Unavailable(
            "diarization segmentation model not installed".to_owned(),
        ));
    }
    if !emb_model.is_file() {
        return Err(AiError::Unavailable(
            "diarization embedding model not installed".to_owned(),
        ));
    }
    validate_speaker_onnx_file("Speaker segmentation model", seg_model)?;
    validate_speaker_onnx_file("Speaker embedding model", emb_model)?;
    let threads = clamp_threads(num_threads);
    let samples = decode_wav_16k_mono(wav_path)?;
    if samples.is_empty() {
        return Ok(DiarizationOutput {
            turns: Vec::new(),
            clusters: Vec::new(),
        });
    }

    let turns = {
        let config = OfflineSpeakerDiarizationConfig {
            segmentation: OfflineSpeakerSegmentationModelConfig {
                pyannote: OfflineSpeakerSegmentationPyannoteModelConfig {
                    model: Some(seg_model.to_string_lossy().into_owned()),
                    window_shift_ratio: 0.1,
                },
                num_threads: threads,
                debug: false,
                provider: Some("cpu".to_owned()),
            },
            embedding: SpeakerEmbeddingExtractorConfig {
                model: Some(emb_model.to_string_lossy().into_owned()),
                num_threads: threads,
                debug: false,
                provider: Some("cpu".to_owned()),
            },
            clustering: FastClusteringConfig {
                num_clusters: -1,
                threshold: cluster_threshold,
                compute_confidence: false,
            },
            min_duration_on,
            min_duration_off: DIARIZATION_MIN_DURATION_OFF,
        };
        let diarizer = OfflineSpeakerDiarization::create(&config).ok_or_else(|| {
            AiError::Unavailable("failed to initialize sherpa-onnx diarizer".to_owned())
        })?;
        let result = diarizer.process(&samples).ok_or_else(|| {
            AiError::Unavailable("sherpa-onnx diarization returned no result".to_owned())
        })?;
        result
            .sort_by_start_time()
            .into_iter()
            .filter_map(|seg| {
                let speaker = u32::try_from(seg.speaker).ok()?;
                let start_ms = (seg.start.max(0.0) * 1_000.0).round() as u64;
                let end_ms = ((seg.end.max(0.0) * 1_000.0).round() as u64).max(start_ms);
                Some(SpeakerTurn {
                    start_ms,
                    end_ms,
                    cluster_id: speaker,
                })
            })
            .collect::<Vec<_>>()
    };

    if turns.is_empty() {
        return Ok(DiarizationOutput {
            turns,
            clusters: Vec::new(),
        });
    }

    let mut by_cluster: BTreeMap<u32, Vec<&SpeakerTurn>> = BTreeMap::new();
    for turn in &turns {
        by_cluster.entry(turn.cluster_id).or_default().push(turn);
    }

    let emb_config = SpeakerEmbeddingExtractorConfig {
        model: Some(emb_model.to_string_lossy().into_owned()),
        num_threads: threads,
        debug: false,
        provider: Some("cpu".to_owned()),
    };
    let mut clusters = Vec::new();
    if let Some(extractor) = SpeakerEmbeddingExtractor::create(&emb_config) {
        for (cluster_id, cluster_turns) in by_cluster {
            let speech_ms: u64 = cluster_turns
                .iter()
                .map(|t| t.end_ms.saturating_sub(t.start_ms))
                .sum();
            if speech_ms < MIN_PROFILE_SPEECH_MS {
                continue;
            }
            let slices = collect_cluster_slices(&samples, &cluster_turns, DIARIZATION_SAMPLE_RATE);
            let mut centroid: Option<Vec<f32>> = None;
            let mut count: u32 = 0;
            for slice in &slices {
                if slice.len() < MIN_EMBED_SLICE_SAMPLES {
                    continue;
                }
                if let Some(vec) = extract_slice_embedding(&extractor, slice)? {
                    centroid = match centroid {
                        None => {
                            count = 1;
                            Some(vec)
                        }
                        Some(existing) => {
                            let merged = merge_embedding_running_avg(&existing, count, &vec);
                            if merged.is_some() {
                                count += 1;
                            }
                            merged.or(Some(existing))
                        }
                    };
                }
            }
            if centroid.is_none() {
                let mut combined = Vec::new();
                for slice in &slices {
                    combined.extend_from_slice(slice);
                }
                centroid = extract_slice_embedding(&extractor, &combined)?;
            }
            if let Some(embedding) = centroid {
                clusters.push(ClusterEmbedding {
                    cluster_id,
                    embedding,
                    speech_ms,
                });
            }
        }
    } else {
        tracing::warn!("diarization: embedding extractor unavailable — keeping anonymous turns");
    }

    let (turns, clusters) = consolidate_micro_clusters(&turns, &clusters);

    tracing::info!(
        turns = turns.len(),
        clusters = clusters.len(),
        cluster_threshold,
        min_duration_on,
        "diarization: completed"
    );
    Ok(DiarizationOutput { turns, clusters })
}

/// Extracts one L2-normalized 256-dim voiceprint from a WAV file (ready for
/// Slice 3's 10-second `Enroll your voice` flow).
pub fn extract_voice_embedding(
    emb_model: &Path,
    wav_path: &Path,
    num_threads: i32,
) -> Result<Vec<f32>, AiError> {
    if !emb_model.is_file() {
        return Err(AiError::Unavailable(
            "diarization embedding model not installed".to_owned(),
        ));
    }
    validate_speaker_onnx_file("Speaker embedding model", emb_model)?;
    let samples = decode_wav_16k_mono(wav_path)?;
    if samples.is_empty() {
        return Err(AiError::Parse("WAV file carries no audio".to_owned()));
    }
    let config = SpeakerEmbeddingExtractorConfig {
        model: Some(emb_model.to_string_lossy().into_owned()),
        num_threads: clamp_threads(num_threads),
        debug: false,
        provider: Some("cpu".to_owned()),
    };
    let extractor = SpeakerEmbeddingExtractor::create(&config).ok_or_else(|| {
        AiError::Unavailable("failed to initialize speaker embedding extractor".to_owned())
    })?;
    extract_slice_embedding(&extractor, &samples)?.ok_or_else(|| {
        AiError::Unavailable("speaker embedding extraction returned no vector".to_owned())
    })
}

/// Extracts one L2-normalized 256-dim voiceprint for a single speaker cluster
/// (Slice 3 "Remember this voice"): concatenates up to [`MAX_CLUSTER_SAMPLES`]
/// of the cluster's speech slices and runs the WeSpeaker extractor exactly
/// once. Clusters whose slices fall below the minimum slice length fall back
/// to the whole file so short speakers still yield an honest voiceprint.
pub fn extract_cluster_embedding(
    emb_model: &Path,
    wav_path: &Path,
    turns: &[SpeakerTurn],
    num_threads: i32,
) -> Result<Vec<f32>, AiError> {
    if !emb_model.is_file() {
        return Err(AiError::Unavailable(
            "diarization embedding model not installed".to_owned(),
        ));
    }
    validate_speaker_onnx_file("Speaker embedding model", emb_model)?;
    let samples = decode_wav_16k_mono(wav_path)?;
    if samples.is_empty() {
        return Err(AiError::Parse("WAV file carries no audio".to_owned()));
    }
    let config = SpeakerEmbeddingExtractorConfig {
        model: Some(emb_model.to_string_lossy().into_owned()),
        num_threads: clamp_threads(num_threads),
        debug: false,
        provider: Some("cpu".to_owned()),
    };
    let extractor = SpeakerEmbeddingExtractor::create(&config).ok_or_else(|| {
        AiError::Unavailable("failed to initialize speaker embedding extractor".to_owned())
    })?;
    let refs: Vec<&SpeakerTurn> = turns.iter().collect();
    let mut combined: Vec<f32> = Vec::new();
    for slice in collect_cluster_slices(&samples, &refs, DIARIZATION_SAMPLE_RATE) {
        if slice.len() >= MIN_EMBED_SLICE_SAMPLES {
            combined.extend_from_slice(slice);
        }
        if combined.len() >= MAX_CLUSTER_SAMPLES {
            break;
        }
    }
    if combined.len() < MIN_EMBED_SLICE_SAMPLES {
        combined = samples.clone();
    }
    extract_slice_embedding(&extractor, &combined)?.ok_or_else(|| {
        AiError::Unavailable("cluster embedding extraction returned no vector".to_owned())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_stereo_pcm16_wav(rate: u32, frames: usize) -> Vec<u8> {
        let data_len = (frames * 4) as u32;
        let mut out = Vec::with_capacity(44 + data_len as usize);
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&(36 + data_len).to_le_bytes());
        out.extend_from_slice(b"WAVE");
        out.extend_from_slice(b"fmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes()); // PCM
        out.extend_from_slice(&2u16.to_le_bytes()); // stereo
        out.extend_from_slice(&rate.to_le_bytes());
        out.extend_from_slice(&(rate * 4).to_le_bytes());
        out.extend_from_slice(&4u16.to_le_bytes());
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&data_len.to_le_bytes());
        for i in 0..frames {
            let l = ((i as f32 * 0.05).sin() * 16_000.0) as i16;
            let r = l;
            out.extend_from_slice(&l.to_le_bytes());
            out.extend_from_slice(&r.to_le_bytes());
        }
        out
    }

    #[test]
    fn decodes_and_resamples_stereo_48k_to_mono_16k() {
        let wav = make_stereo_pcm16_wav(48_000, 48_000);
        let mono = decode_wav_bytes_16k_mono(&wav).expect("decode");
        assert!((mono.len() as isize - 16_000).abs() <= 1);
        assert!(mono.iter().all(|s| (-1.0..=1.0).contains(s)));
    }

    #[test]
    fn collect_cluster_slices_clamps_overlap_and_caps_at_20s() {
        let samples = vec![0.1f32; 30 * 16_000];
        let t1 = SpeakerTurn {
            start_ms: 0,
            end_ms: 12_000,
            cluster_id: 0,
        };
        let t2 = SpeakerTurn {
            start_ms: 10_000,
            end_ms: 25_000,
            cluster_id: 0,
        };
        let slices = collect_cluster_slices(&samples, &[&t1, &t2], 16_000);
        let total: usize = slices.iter().map(|s| s.len()).sum();
        assert_eq!(total, MAX_CLUSTER_SAMPLES);
    }

    #[test]
    fn missing_models_fail_cleanly() {
        let err = diarize_wav(
            Path::new("/nonexistent/seg.onnx"),
            Path::new("/nonexistent/emb.onnx"),
            Path::new("/nonexistent/audio.wav"),
            4,
        )
        .expect_err("missing models must return Err");
        assert!(matches!(err, AiError::Unavailable(_)));
        let emb_err = extract_voice_embedding(
            Path::new("/nonexistent/emb.onnx"),
            Path::new("/nonexistent/audio.wav"),
            4,
        )
        .expect_err("missing emb model must return Err");
        assert!(matches!(emb_err, AiError::Unavailable(_)));
        let cluster_err = extract_cluster_embedding(
            Path::new("/nonexistent/emb.onnx"),
            Path::new("/nonexistent/audio.wav"),
            &[SpeakerTurn {
                start_ms: 0,
                end_ms: 5_000,
                cluster_id: 0,
            }],
            4,
        )
        .expect_err("missing emb model must return Err");
        assert!(matches!(cluster_err, AiError::Unavailable(_)));
    }

    #[test]
    fn speaker_onnx_validation_requires_extension_and_present_file() {
        let dir = std::env::temp_dir().join(format!(
            "essencia-onnx-validation-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|since| since.subsec_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let good = dir.join("speaker.ONNX");
        let wrong = dir.join("speaker.bin");
        std::fs::write(&good, b"onnx").expect("write onnx");
        std::fs::write(&wrong, b"bin").expect("write wrong extension");

        assert!(validate_speaker_onnx_file("Speaker embedding model", &good).is_ok());
        let err = validate_speaker_onnx_file("Speaker embedding model", &wrong)
            .expect_err("wrong extension must be rejected");
        assert!(matches!(err, AiError::Parse(_)));
        assert!(err.to_string().contains(".onnx"));
        let missing = dir.join("missing.onnx");
        let err = validate_speaker_onnx_file("Speaker segmentation model", &missing)
            .expect_err("missing file must be rejected");
        assert!(matches!(err, AiError::Unavailable(_)));
        std::fs::remove_dir_all(&dir).expect("clean temp dir");
    }

    #[test]
    fn embedding_dimension_guard_requires_core_256_dim_voiceprint() {
        assert!(validate_embedding_dim(&vec![0.1f32; EMBEDDING_DIM]).is_ok());
        let err = validate_embedding_dim(&vec![0.1f32; EMBEDDING_DIM - 1])
            .expect_err("255-dim output must be rejected honestly");
        assert!(matches!(err, AiError::Parse(_)));
        assert!(
            err.to_string()
                .contains("Custom speaker embedding model must output 256-dim vectors (got 255).")
        );
        let err = validate_embedding_dim(&[0.1f32; 512]).expect_err("512-dim must be rejected");
        assert!(err.to_string().contains("(got 512)"));
    }

    #[test]
    #[ignore = "requires ESSENCIA_TEST_SEG_MODEL, ESSENCIA_TEST_EMB_MODEL, and ESSENCIA_TEST_WAV"]
    fn smoke_diarize_real_wav() {
        let seg = std::env::var("ESSENCIA_TEST_SEG_MODEL").expect("seg model path");
        let emb = std::env::var("ESSENCIA_TEST_EMB_MODEL").expect("emb model path");
        let wav = std::env::var("ESSENCIA_TEST_WAV").expect("wav path");
        let out = diarize_wav(Path::new(&seg), Path::new(&emb), Path::new(&wav), 4)
            .expect("diarize real wav");
        assert!(!out.turns.is_empty());
    }
}
