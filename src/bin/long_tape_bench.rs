//! Headless long-audio Tape bench CLI — dev tooling, never imported by the
//! UI layer.
//!
//! Runs the production audio pipeline over every fixture in a bench
//! `manifest.json`: 16 kHz mono decode ([`decode_wav_16k_mono`]), chunked
//! timed Whisper transcription (a Drop-guarded ephemeral `whisper-server`,
//! or the `whisper-cli` fallback), offline speaker diarization + production
//! attribution, and the Tape classify + Map-Reduce extraction hook
//! ([`run_meeting_map_reduce_bench`]). Each fixture is isolated: a stage
//! failure marks that fixture `pass: false` with an honest error and the
//! suite continues. Structured JSON metrics land under `--out`, together
//! with `transcripts/<id>.txt` and `summaries/<id>.md`.
//!
//! `--resurfacing` switches the binary into the saved-speaker resurfacing
//! bench: diarize an enrollment WAV into saved speaker profiles, probe
//! positive WAVs for resurfacing (`matched_speech_share >= 0.75`) and
//! negative control WAVs for false matches (`false_match_count == 0`), all
//! with the production [`diarize_wav_with_options`] +
//! [`match_clusters_to_profiles`] pair and zero Whisper/LLM work. Results
//! land under `<out>/resurfacing/` as `resurfacing_results.json` +
//! `resurfacing_report.md`; exit 0 on PASS, 1 on FAIL, 2 on setup failure.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use essencia::integrations::ai::AiConfig;
use essencia::integrations::ai::catalog::{diarization_model_paths, discover_binaries};
use essencia::integrations::ai::diarization::{
    DIARIZATION_CLUSTER_THRESHOLD, DIARIZATION_MIN_DURATION_ON, DIARIZATION_SAMPLE_RATE,
    DiarizationOutput, decode_wav_16k_mono, diarize_wav_with_options,
};
use essencia::integrations::ai::whisper::{check_whisper_health, transcribe_wav_chunked_timed};
use essencia::platform::{default_bin_dir, default_models_dir};
use essencia::services::ai::{
    CapturePipelineInput, CapturePipelineOutput, TapeBenchExtraction, run_meeting_map_reduce_bench,
};
use essencia::services::ai_supervisor::whisper_server_args;
use essencia::services::datetime::now_local;
use essencia_core::diarization::{
    ClusterEmbedding, DEFAULT_VOICE_MATCH_THRESHOLD, EMBEDDING_DIM, MIN_PROFILE_SPEECH_MS,
    MatchedSpeaker, SpeakerProfileRef, UNASSIGNED_CLUSTER_ID, align_transcript_with_turns,
    cosine_similarity, format_attributed_transcript, match_clusters_to_profiles,
};

/// Key-section headings [`essencia::services::ai_meeting::assemble_meeting_summary`]
/// emits per tape kind — a summary missing all of them never reached the
/// section assembly stage.
const KEY_SECTION_HEADINGS: [&str; 4] = [
    "Key decisions:",
    "Key concepts:",
    "Key answers:",
    "Key points:",
];

const USAGE: &str = "\
long_tape_bench — headless long-audio Tape bench (dev tooling)

Usage: long_tape_bench [options]

Options:
  --manifest <path>        bench manifest.json
                           (default: bench_fixtures/long_audio/manifest.json)
  --out <dir>              results directory (default: bench_out)
  --whisper-model <path>   whisper ggml .bin (default: auto-discover under the models dir)
  --whisper-cache <dir>    directory to cache/reuse timed Whisper JSON transcripts per fixture
  --diarization-seg <path> speaker segmentation ONNX (default: auto-discover)
  --diarization-emb <path> speaker embedding ONNX (default: auto-discover)
  --llm-base-url <url>     OpenAI-compatible LLM base URL (default: http://127.0.0.1:18080/v1)
  --llm-model <name>       LLM model name (default: qwen3.5-2b)
  --only <id,id,...>       run only these fixture ids (default: all)
  --skip-llm               skip Stage 4 (Tape extraction)
  --whisper-gpu            run whisper-server with Vulkan GPU offload (default: CPU)
  --threads <n>            diarization threads (default: 4)
  --cluster-threshold <f>  clustering cosine distance threshold (default: DIARIZATION_CLUSTER_THRESHOLD)
  --min-duration-on <f>    minimum turn duration in seconds (default: DIARIZATION_MIN_DURATION_ON)
  -h, --help               print this help

Saved-speaker resurfacing bench (--resurfacing; no Whisper, no LLM):
  --resurfacing            run the resurfacing bench instead of the Tape suite
  --enroll-wav <path>      enrollment WAV; its diarization clusters become the
                           saved speaker profiles (required, exactly once)
  --positive-wav <path>    probe WAV expected to contain the enrolled speakers;
                           repeatable (at least one required)
  --negative-wav <path>    control WAV expected NOT to contain the enrolled
                           speakers; repeatable (at least one required)
  --voice-match-threshold <f>
                           profile-match cosine similarity threshold
                           (default: DEFAULT_VOICE_MATCH_THRESHOLD)
  Writes <out>/resurfacing/resurfacing_results.json + resurfacing_report.md.
  Verdict PASS iff every negative control false-matched 0 profiles AND every
  positive probe matched >= 0.75 of its speech to enrolled profiles.

Exit codes: 0 all fixtures passed, 1 at least one fixture failed,
2 setup/CLI failure (suite did not run).
Resurfacing mode: 0 PASS verdict, 1 FAIL verdict, 2 setup/CLI failure.";

// ---------------------------------------------------------------------------
// CLI
// ---------------------------------------------------------------------------

struct Args {
    manifest: PathBuf,
    out: PathBuf,
    whisper_model: Option<PathBuf>,
    whisper_cache: Option<PathBuf>,
    diarization_seg: Option<PathBuf>,
    diarization_emb: Option<PathBuf>,
    llm_base_url: String,
    llm_model: String,
    only: Vec<String>,
    skip_llm: bool,
    whisper_gpu: bool,
    threads: i32,
    cluster_threshold: f32,
    min_duration_on: f32,
    // Saved-speaker resurfacing bench (--resurfacing).
    resurfacing: bool,
    enroll_wav: Option<PathBuf>,
    positive_wavs: Vec<PathBuf>,
    negative_wavs: Vec<PathBuf>,
    voice_match_threshold: f32,
    voice_match_threshold_given: bool,
}

fn parse_args(argv: &[String]) -> Result<Args, String> {
    let mut args = Args {
        manifest: PathBuf::from("bench_fixtures/long_audio/manifest.json"),
        out: PathBuf::from("bench_out"),
        whisper_model: None,
        whisper_cache: None,
        diarization_seg: None,
        diarization_emb: None,
        llm_base_url: "http://127.0.0.1:18080/v1".to_owned(),
        llm_model: "qwen3.5-2b".to_owned(),
        only: Vec::new(),
        skip_llm: false,
        whisper_gpu: false,
        threads: 4,
        cluster_threshold: DIARIZATION_CLUSTER_THRESHOLD,
        min_duration_on: DIARIZATION_MIN_DURATION_ON,
        resurfacing: false,
        enroll_wav: None,
        positive_wavs: Vec::new(),
        negative_wavs: Vec::new(),
        voice_match_threshold: DEFAULT_VOICE_MATCH_THRESHOLD,
        voice_match_threshold_given: false,
    };
    let mut index = 0_usize;
    while index < argv.len() {
        let flag = argv[index].as_str();
        index += 1;
        // One value slot per flag occurrence; errors name the offending flag.
        let mut value = |slot: &str| -> Result<String, String> {
            let taken = argv
                .get(index)
                .ok_or_else(|| format!("{slot} requires a value\n\n{USAGE}"))?;
            index += 1;
            Ok(taken.clone())
        };
        match flag {
            "--manifest" => args.manifest = PathBuf::from(value(flag)?),
            "--out" => args.out = PathBuf::from(value(flag)?),
            "--whisper-model" => args.whisper_model = Some(PathBuf::from(value(flag)?)),
            "--whisper-cache" => args.whisper_cache = Some(PathBuf::from(value(flag)?)),
            "--diarization-seg" => args.diarization_seg = Some(PathBuf::from(value(flag)?)),
            "--diarization-emb" => args.diarization_emb = Some(PathBuf::from(value(flag)?)),
            "--llm-base-url" => args.llm_base_url = value(flag)?,
            "--llm-model" => args.llm_model = value(flag)?,
            "--only" => {
                args.only = value(flag)?
                    .split(',')
                    .map(str::trim)
                    .filter(|part| !part.is_empty())
                    .map(str::to_owned)
                    .collect();
            }
            "--skip-llm" => args.skip_llm = true,
            "--whisper-gpu" => args.whisper_gpu = true,
            "--threads" => {
                args.threads = value(flag)?
                    .parse::<i32>()
                    .map_err(|err| format!("--threads needs a positive integer: {err}"))?;
            }
            "--cluster-threshold" => {
                args.cluster_threshold = value(flag)?
                    .parse::<f32>()
                    .map_err(|err| format!("--cluster-threshold needs a float: {err}"))?;
            }
            "--min-duration-on" => {
                args.min_duration_on = value(flag)?
                    .parse::<f32>()
                    .map_err(|err| format!("--min-duration-on needs a float: {err}"))?;
            }
            "--resurfacing" => args.resurfacing = true,
            "--enroll-wav" => {
                let path = PathBuf::from(value(flag)?);
                if args.enroll_wav.is_some() {
                    return Err(format!("--enroll-wav may only be given once\n\n{USAGE}"));
                }
                args.enroll_wav = Some(path);
            }
            "--positive-wav" => args.positive_wavs.push(PathBuf::from(value(flag)?)),
            "--negative-wav" => args.negative_wavs.push(PathBuf::from(value(flag)?)),
            "--voice-match-threshold" => {
                args.voice_match_threshold = value(flag)?
                    .parse::<f32>()
                    .map_err(|err| format!("--voice-match-threshold needs a float: {err}"))?;
                args.voice_match_threshold_given = true;
            }
            "-h" | "--help" => {
                println!("{USAGE}");
                std::process::exit(0);
            }
            other => return Err(format!("unknown flag '{other}'\n\n{USAGE}")),
        }
    }
    if args.threads < 1 {
        return Err(format!("--threads must be >= 1 (got {})", args.threads));
    }
    if !args.cluster_threshold.is_finite() || args.cluster_threshold <= 0.0 {
        return Err(format!(
            "--cluster-threshold must be finite and > 0 (got {})",
            args.cluster_threshold
        ));
    }
    if !args.min_duration_on.is_finite() || args.min_duration_on < 0.0 {
        return Err(format!(
            "--min-duration-on must be finite and >= 0 (got {})",
            args.min_duration_on
        ));
    }
    // Resurfacing flags only exist for --resurfacing; inside the mode the
    // enroll/probe/control set must be complete.
    if !args.resurfacing {
        let stray: Vec<&str> = [
            args.enroll_wav.is_some().then_some("--enroll-wav"),
            (!args.positive_wavs.is_empty()).then_some("--positive-wav"),
            (!args.negative_wavs.is_empty()).then_some("--negative-wav"),
            args.voice_match_threshold_given
                .then_some("--voice-match-threshold"),
        ]
        .into_iter()
        .flatten()
        .collect();
        if !stray.is_empty() {
            return Err(format!(
                "{} cannot be used without --resurfacing\n\n{USAGE}",
                stray.join(", ")
            ));
        }
    } else {
        if args.enroll_wav.is_none() {
            return Err(format!(
                "--resurfacing requires --enroll-wav <path>\n\n{USAGE}"
            ));
        }
        if args.positive_wavs.is_empty() {
            return Err(format!(
                "--resurfacing requires at least one --positive-wav <path>\n\n{USAGE}"
            ));
        }
        if args.negative_wavs.is_empty() {
            return Err(format!(
                "--resurfacing requires at least one --negative-wav <path>\n\n{USAGE}"
            ));
        }
    }
    if !args.voice_match_threshold.is_finite()
        || args.voice_match_threshold <= 0.0
        || args.voice_match_threshold > 1.0
    {
        return Err(format!(
            "--voice-match-threshold must be finite and in (0, 1] (got {})",
            args.voice_match_threshold
        ));
    }
    Ok(args)
}

// ---------------------------------------------------------------------------
// Manifest
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct Manifest {
    #[serde(default)]
    fixtures: Vec<ManifestFixture>,
}

#[derive(Debug, Clone, Deserialize)]
struct ManifestFixture {
    id: String,
    expected_kind: String,
    wav_path: String,
    #[serde(default)]
    duration_s: f64,
    #[serde(default)]
    expected_speakers_min: u32,
    #[serde(default)]
    expected_speakers_max: u32,
    #[serde(default)]
    source_name: String,
    #[serde(default)]
    license: String,
}

/// Accepts both `{"fixtures": [...]}` (what `scripts/fetch-long-audio.py`
/// writes) and a bare top-level JSON array.
fn load_manifest(path: &Path) -> Result<Vec<ManifestFixture>, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|err| format!("cannot read manifest {}: {err}", path.display()))?;
    let parsed: serde_json::Value = serde_json::from_str(&text)
        .map_err(|err| format!("manifest {} is not valid JSON: {err}", path.display()))?;
    let manifest: Manifest = if parsed.is_array() {
        Manifest {
            fixtures: serde_json::from_value(parsed).map_err(|err| {
                format!("manifest {} has an unexpected shape: {err}", path.display())
            })?,
        }
    } else {
        serde_json::from_value(parsed)
            .map_err(|err| format!("manifest {} has an unexpected shape: {err}", path.display()))?
    };
    if manifest.fixtures.is_empty() {
        return Err(format!(
            "manifest {} holds no fixtures — run scripts/fetch-long-audio.py first",
            path.display()
        ));
    }
    Ok(manifest.fixtures)
}

fn select_fixtures(
    fixtures: Vec<ManifestFixture>,
    only: &[String],
) -> Result<Vec<ManifestFixture>, String> {
    if only.is_empty() {
        return Ok(fixtures);
    }
    let mut selected = Vec::new();
    for id in only {
        let fixture = fixtures
            .iter()
            .find(|fixture| &fixture.id == id)
            .cloned()
            .ok_or_else(|| {
                let known: Vec<&str> = fixtures.iter().map(|fixture| fixture.id.as_str()).collect();
                format!(
                    "--only '{id}' not in the manifest (known fixtures: {})",
                    known.join(", ")
                )
            })?;
        selected.push(fixture);
    }
    Ok(selected)
}

// ---------------------------------------------------------------------------
// Engine discovery
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct EnginePlan {
    whisper_model: PathBuf,
    diar_seg: PathBuf,
    diar_emb: PathBuf,
    /// `whisper-server` when discovered (preferred engine).
    whisper_server: Option<PathBuf>,
    /// `whisper-cli` when discovered (subprocess transcription fallback).
    whisper_cli: Option<PathBuf>,
}

/// Quality preference for auto-discovered whisper models: large > medium >
/// small > base > anything else.
fn whisper_quality_rank(path: &Path) -> u8 {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    if name.contains("large") {
        0
    } else if name.contains("medium") {
        1
    } else if name.contains("small") {
        2
    } else if name.contains("base") {
        3
    } else {
        4
    }
}

fn discover_whisper_model(models_dir: &Path) -> Result<PathBuf, String> {
    let candidates: Vec<PathBuf> = std::fs::read_dir(models_dir)
        .map_err(|err| format!("cannot read the models dir {}: {err}", models_dir.display()))?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.is_file()
                && path
                    .file_name()
                    .is_some_and(|name| name.to_string_lossy().starts_with("ggml-"))
                && path
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("bin"))
        })
        .collect();
    let Some(best) = candidates
        .into_iter()
        .min_by_key(|path| whisper_quality_rank(path))
    else {
        return Err(format!(
            "no whisper ggml model (ggml-*.bin) under {} — install a model pack or pass --whisper-model",
            models_dir.display()
        ));
    };
    Ok(best)
}

/// Resolve every engine artifact with a clear, actionable path error when a
/// piece is missing (the ONNX diarization models are opt-in downloads and
/// the most common miss).
fn resolve_engines(args: &Args) -> Result<EnginePlan, String> {
    let bin_dir = default_bin_dir();
    let models_dir = default_models_dir();
    let bins = discover_binaries(&bin_dir, None, None);

    let whisper_model = match args.whisper_model.as_ref() {
        Some(path) => {
            if !path.is_file() {
                return Err(format!("--whisper-model not found: {}", path.display()));
            }
            path.clone()
        }
        None => discover_whisper_model(&models_dir)?,
    };

    let (default_seg, default_emb) = diarization_model_paths(&models_dir);
    let diar_seg = args.diarization_seg.clone().unwrap_or(default_seg);
    let diar_emb = args.diarization_emb.clone().unwrap_or(default_emb);
    for (label, path) in [
        ("speaker segmentation model", &diar_seg),
        ("speaker embedding model", &diar_emb),
    ] {
        if !path.is_file() {
            return Err(format!(
                "{label} not found at {} — download the speaker diarization models (Settings > Local AI) or pass --diarization-seg / --diarization-emb",
                path.display()
            ));
        }
    }

    if bins.whisper_server.is_none() && bins.whisper_cli.is_none() {
        return Err(format!(
            "no whisper-server or whisper-cli found under {} — install the runtime engines first (Settings > Local AI)",
            bin_dir.display()
        ));
    }

    Ok(EnginePlan {
        whisper_model,
        diar_seg,
        diar_emb,
        whisper_server: bins.whisper_server,
        whisper_cli: bins.whisper_cli,
    })
}

// ---------------------------------------------------------------------------
// whisper-server lifecycle
// ---------------------------------------------------------------------------

/// Drop guard that cleanly kills and reaps the spawned `whisper-server`
/// child — including on the panic/unwind path — so no orphan engine outlives
/// the bench run.
struct WhisperServerGuard {
    child: Option<std::process::Child>,
    log_path: Option<PathBuf>,
}

impl WhisperServerGuard {
    fn exited_with_log(&mut self) -> Option<String> {
        let child = self.child.as_mut()?;
        match child.try_wait() {
            Ok(Some(status)) => {
                let tail = self
                    .log_path
                    .as_ref()
                    .and_then(|path| std::fs::read_to_string(path).ok())
                    .map(|text| {
                        let lines: Vec<&str> = text.lines().rev().take(15).collect();
                        lines.into_iter().rev().collect::<Vec<_>>().join("\n")
                    })
                    .unwrap_or_default();
                Some(format!("whisper-server exited early ({status})\n{tail}"))
            }
            _ => None,
        }
    }
}

impl Drop for WhisperServerGuard {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn spawn_whisper_server(
    bin: &Path,
    model: &Path,
    whisper_gpu: bool,
    out_dir: &Path,
) -> Result<(WhisperServerGuard, String), String> {
    let listener = std::net::TcpListener::bind("127.0.0.1:0")
        .map_err(|err| format!("cannot pick an ephemeral port: {err}"))?;
    let port = listener
        .local_addr()
        .map_err(|err| format!("cannot read the ephemeral port: {err}"))?
        .port();
    drop(listener);
    let _ = std::fs::create_dir_all(out_dir);
    let log_path = out_dir.join("whisper_server.log");
    let stderr_stdio = std::fs::File::create(&log_path)
        .map(Stdio::from)
        .unwrap_or_else(|_| Stdio::null());
    let mut server_args = whisper_server_args(model, port, whisper_gpu);
    server_args.push("--inference-path".to_owned());
    server_args.push("/v1/audio/transcriptions".to_owned());
    let child = std::process::Command::new(bin)
        .args(server_args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(stderr_stdio)
        .spawn()
        .map_err(|err| format!("failed to spawn {}: {err}", bin.display()))?;
    Ok((
        WhisperServerGuard {
            child: Some(child),
            log_path: Some(log_path),
        },
        format!("http://127.0.0.1:{port}/v1"),
    ))
}

/// Wait until the spawned server answers a health probe, and report whether
/// it is OpenAI-compatible (the `/v1/health` or `/v1/models` probes answer).
/// Older whisper.cpp server builds only expose the legacy root `/health`
/// plus the `/inference` API, which the production multipart client cannot
/// use — those builds report `false` so the caller falls back to whisper-cli.
/// Dead-port base URL for whisper-cli mode: every HTTP window fails fast
/// with a connection refusal, which is the trigger the production client
/// uses to fall through to the `whisper_cli_path` subprocess.
const DEAD_WHISPER_BASE_URL: &str = "http://127.0.0.1:9/v1";

/// Switch the client config to whisper-cli subprocess transcription.
fn select_cli_fallback(config: &mut AiConfig, backend: &mut String, cli: &Path, reason: &str) {
    config.whisper_base_url = DEAD_WHISPER_BASE_URL.to_owned();
    config.whisper_cli_path = Some(cli.to_string_lossy().into_owned());
    *backend = "cli".to_owned();
    println!("whisper backend: whisper-cli ({reason})");
}

async fn wait_whisper_ready(
    guard: &mut WhisperServerGuard,
    v1_base: &str,
    timeout: Duration,
) -> Result<bool, String> {
    let v1_config = AiConfig {
        whisper_base_url: v1_base.to_owned(),
        ..AiConfig::default()
    };
    let root_config = AiConfig {
        whisper_base_url: v1_base.trim_end_matches("/v1").to_owned(),
        ..AiConfig::default()
    };
    let deadline = Instant::now() + timeout;
    let mut last_detail = String::from("never polled");
    while Instant::now() < deadline {
        if let Some(err) = guard.exited_with_log() {
            return Err(err);
        }
        let (openai_ok, openai_detail) = check_whisper_health(&v1_config).await;
        if openai_ok {
            return Ok(true);
        }
        let (root_ok, root_detail) = check_whisper_health(&root_config).await;
        if root_ok {
            return Ok(true);
        }
        last_detail = format!("{openai_detail}; {root_detail}");
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    Err(format!(
        "whisper-server not ready within {}s — {last_detail}",
        timeout.as_secs()
    ))
}

// ---------------------------------------------------------------------------
// Result schema
// ---------------------------------------------------------------------------

#[derive(Serialize)]
struct BenchReport {
    schema_version: u32,
    generated_at: String,
    host: HostInfo,
    engines: EngineInfo,
    fixtures: Vec<FixtureResult>,
    peak_vm_hwm_kb: Option<u64>,
}

#[derive(Serialize)]
struct HostInfo {
    os: &'static str,
    arch: &'static str,
    threads: i32,
}

#[derive(Serialize)]
struct EngineInfo {
    whisper_model: String,
    whisper_backend: String,
    whisper_gpu: bool,
    diarization_seg: String,
    diarization_emb: String,
    cluster_threshold: f32,
    min_duration_on: f32,
    llm_base_url: String,
    llm_model: String,
    skip_llm: bool,
}

#[derive(Debug, Default, Serialize)]
struct FixtureResult {
    id: String,
    wav_path: String,
    expected_kind: String,
    expected_speakers_min: u32,
    expected_speakers_max: u32,
    source_name: String,
    license: String,
    manifest_duration_s: f64,
    pass: bool,
    error: Option<String>,
    audio_duration_s: Option<f64>,
    vm_hwm_kb: Option<u64>,
    decode: Option<DecodeMetrics>,
    whisper: Option<WhisperMetrics>,
    diarization: Option<DiarizationMetrics>,
    llm: Option<LlmMetrics>,
}

#[derive(Debug, Serialize)]
struct DecodeMetrics {
    decode_wall_s: f64,
    sample_count: usize,
}

#[derive(Debug, Serialize)]
struct WhisperMetrics {
    whisper_wall_s: f64,
    whisper_rtf: f64,
    whisper_segment_count: usize,
    transcript_word_count: usize,
    transcript_char_count: usize,
    max_timestamp_ms: u64,
}

#[derive(Debug, Serialize)]
struct DiarizationMetrics {
    diarization_wall_s: f64,
    diarization_rtf: f64,
    raw_turn_count: usize,
    detected_speaker_count: usize,
    speaker_count_in_expected_range: bool,
    attributed_segment_count: usize,
    unassigned_segment_count: usize,
    unassigned_ratio: f64,
    speaker_talk_time_s: BTreeMap<String, f64>,
    embedding_dim_ok: bool,
}

#[derive(Debug, Serialize)]
struct TaskMetric {
    title: String,
    due_text: Option<String>,
}

#[derive(Debug, Serialize)]
struct LlmMetrics {
    llm_wall_s: f64,
    got_kind: Option<String>,
    kind_match: bool,
    map_chunk_count: usize,
    parse_ok: bool,
    error: Option<String>,
    title: Option<String>,
    summary_char_count: Option<usize>,
    key_section_heading_present: Option<bool>,
    dup_bullet_count: Option<usize>,
    tags: Vec<String>,
    task_count: usize,
    tasks: Vec<TaskMetric>,
    highlight_count: usize,
}

// ---------------------------------------------------------------------------
// Saved-speaker resurfacing bench (--resurfacing)
// ---------------------------------------------------------------------------

/// Positive probes must attribute at least this share of their diarized
/// cluster speech to enrolled speaker profiles for the verdict to PASS.
const MIN_POSITIVE_MATCHED_SPEECH_SHARE: f64 = 0.75;

/// Diarization-only engine plan: `--resurfacing` never discovers or spawns a
/// Whisper model/runtime — the bench is pure diarization + profile matching.
#[derive(Clone)]
struct DiarizationEnginePlan {
    diar_seg: PathBuf,
    diar_emb: PathBuf,
}

/// One diarization cluster row in the resurfacing report.
#[derive(Debug, Serialize)]
struct ResurfacingClusterRow {
    cluster_id: u32,
    speech_ms: u64,
    /// Share of this pass's total cluster speech (0.0 when there is none).
    speech_share: f64,
    /// Best cosine similarity to any enrolled profile (diagnostic for
    /// near-misses below the voice-match threshold; None with no profiles).
    best_similarity: Option<f32>,
    matched_profile_id: Option<String>,
    matched_label: Option<String>,
    matched_similarity: Option<f32>,
}

/// One enrolled speaker profile derived from the enrollment WAV.
#[derive(Debug, Serialize)]
struct EnrolledProfileRow {
    profile_id: String,
    display_name: String,
    source_cluster_id: u32,
    speech_ms: u64,
}

/// Enrollment pass: diarize the enrollment WAV and derive the saved profiles.
#[derive(Debug, Serialize)]
struct EnrollPassResult {
    wav_path: String,
    wall_s: f64,
    turn_count: usize,
    cluster_count: usize,
    /// Clusters below MIN_PROFILE_SPEECH_MS — never enrolled, never matched.
    short_cluster_count: usize,
    profiles: Vec<EnrolledProfileRow>,
    clusters: Vec<ResurfacingClusterRow>,
}

/// One positive-probe or negative-control diarization pass.
#[derive(Debug, Serialize)]
struct ProbePassResult {
    wav_path: String,
    wall_s: f64,
    turn_count: usize,
    cluster_count: usize,
    matched_cluster_count: usize,
    /// Clusters matched to an enrolled profile. On negative controls every
    /// match is a false match (the verdict requires 0); on positive probes
    /// the matches are the expected true matches, so this stays 0 there.
    false_match_count: usize,
    /// Share of total cluster speech attributed to matched clusters.
    matched_speech_share: f64,
    error: Option<String>,
    clusters: Vec<ResurfacingClusterRow>,
}

#[derive(Debug, Serialize)]
struct ResurfacingVerdict {
    pass: bool,
    /// Sum of false matches across all negative controls.
    false_match_count_total: usize,
    min_positive_matched_speech_share: f64,
    min_required_matched_speech_share: f64,
    positive_probe_count: usize,
    negative_control_count: usize,
    reasons: Vec<String>,
}

#[derive(Debug, Serialize)]
struct ResurfacingEngineInfo {
    diarization_seg: String,
    diarization_emb: String,
    cluster_threshold: f32,
    min_duration_on: f32,
    threads: i32,
}

#[derive(Serialize)]
struct ResurfacingReport {
    schema_version: u32,
    generated_at: String,
    host: HostInfo,
    diarization: ResurfacingEngineInfo,
    voice_match_threshold: f32,
    enroll: EnrollPassResult,
    positive_probes: Vec<ProbePassResult>,
    negative_controls: Vec<ProbePassResult>,
    verdict: ResurfacingVerdict,
}

/// Cluster-level metrics for one resurfacing pass (probe or enrollment).
struct ProbeMetrics {
    matched_cluster_count: usize,
    matched_speech_share: f64,
    rows: Vec<ResurfacingClusterRow>,
}

/// Enrollment derivation: clusters with at least [`MIN_PROFILE_SPEECH_MS`] of
/// speech become saved speaker profiles. Mirrors the production matching
/// invariant (short clusters are never enrolled and never matched) so the
/// bench exercises the exact profile shape `match_clusters_to_profiles`
/// consumes. `is_self` stays false — the bench has no "self" voice concept.
fn build_speaker_profiles(clusters: &[ClusterEmbedding]) -> Vec<SpeakerProfileRef> {
    clusters
        .iter()
        .filter(|cluster| cluster.speech_ms >= MIN_PROFILE_SPEECH_MS)
        .enumerate()
        .map(|(index, cluster)| SpeakerProfileRef {
            id: format!("enroll-cluster-{}", cluster.cluster_id),
            display_name: format!("Enrolled {}", index + 1),
            is_self: false,
            embedding: cluster.embedding.clone(),
            sample_count: 1,
        })
        .collect()
}

/// Report rows for the enrollment pass — same filter + enumeration order as
/// [`build_speaker_profiles`], so row `i` always describes profile `i`.
fn enrolled_profile_rows(clusters: &[ClusterEmbedding]) -> Vec<EnrolledProfileRow> {
    clusters
        .iter()
        .filter(|cluster| cluster.speech_ms >= MIN_PROFILE_SPEECH_MS)
        .enumerate()
        .map(|(index, cluster)| EnrolledProfileRow {
            profile_id: format!("enroll-cluster-{}", cluster.cluster_id),
            display_name: format!("Enrolled {}", index + 1),
            source_cluster_id: cluster.cluster_id,
            speech_ms: cluster.speech_ms,
        })
        .collect()
}

/// Computes per-cluster rows + matched-speech metrics for one pass.
/// `matches` comes from [`match_clusters_to_profiles`]; `profiles` only feed
/// the best-similarity diagnostic (cosine against every enrolled profile).
fn compute_probe_metrics(
    clusters: &[ClusterEmbedding],
    profiles: &[SpeakerProfileRef],
    matches: &HashMap<u32, MatchedSpeaker>,
) -> ProbeMetrics {
    let total_speech_ms: u64 = clusters.iter().map(|cluster| cluster.speech_ms).sum();
    let matched_clusters: Vec<&ClusterEmbedding> = clusters
        .iter()
        .filter(|cluster| matches.contains_key(&cluster.cluster_id))
        .collect();
    let matched_speech_ms: u64 = matched_clusters
        .iter()
        .map(|cluster| cluster.speech_ms)
        .sum();
    let rows = clusters
        .iter()
        .map(|cluster| {
            let best_similarity = profiles
                .iter()
                .map(|profile| cosine_similarity(&cluster.embedding, &profile.embedding))
                .reduce(f32::max);
            let matched = matches.get(&cluster.cluster_id);
            ResurfacingClusterRow {
                cluster_id: cluster.cluster_id,
                speech_ms: cluster.speech_ms,
                speech_share: ratio(cluster.speech_ms as f64, total_speech_ms as f64),
                best_similarity,
                matched_profile_id: matched.and_then(|match_| match_.profile_id.clone()),
                matched_label: matched.map(|match_| match_.label.clone()),
                matched_similarity: matched.and_then(|match_| match_.similarity),
            }
        })
        .collect();
    ProbeMetrics {
        matched_cluster_count: matched_clusters.len(),
        matched_speech_share: ratio(matched_speech_ms as f64, total_speech_ms as f64),
        rows,
    }
}

/// Verdict logic: PASS iff every negative control false-matched 0 enrolled
/// profiles AND every positive probe attributed at least `min_required_share`
/// of its diarized cluster speech to enrolled profiles. Unverifiable passes
/// (diarization errors) fail the verdict — the bench never claims a PASS it
/// could not measure.
fn resurfacing_verdict(
    positives: &[ProbePassResult],
    negatives: &[ProbePassResult],
    min_required_share: f64,
) -> ResurfacingVerdict {
    let mut reasons = Vec::new();
    let mut pass = true;
    let mut min_positive_share = f64::MAX;
    for probe in positives {
        match &probe.error {
            Some(error) => {
                pass = false;
                reasons.push(format!(
                    "positive probe {} could not be verified: {error}",
                    probe.wav_path
                ));
            }
            None => {
                min_positive_share = min_positive_share.min(probe.matched_speech_share);
                if probe.matched_speech_share < min_required_share {
                    pass = false;
                    reasons.push(format!(
                        "positive probe {} matched {:.3} of speech, below the {:.2} threshold",
                        probe.wav_path, probe.matched_speech_share, min_required_share
                    ));
                }
            }
        }
    }
    let false_match_count_total: usize = negatives
        .iter()
        .map(|negative| negative.false_match_count)
        .sum();
    for negative in negatives {
        match &negative.error {
            Some(error) => {
                pass = false;
                reasons.push(format!(
                    "negative control {} could not be verified: {error}",
                    negative.wav_path
                ));
            }
            None if negative.false_match_count > 0 => {
                pass = false;
                reasons.push(format!(
                    "negative control {} false-matched {} enrolled profile cluster(s)",
                    negative.wav_path, negative.false_match_count
                ));
            }
            None => {}
        }
    }
    if pass {
        reasons.push(format!(
            "all {} negative control(s) false-matched 0 enrolled profiles",
            negatives.len()
        ));
        reasons.push(format!(
            "every positive probe matched at least {:.3} of speech (threshold {:.2})",
            min_positive_share, min_required_share
        ));
    }
    let min_positive_matched_speech_share = if min_positive_share == f64::MAX {
        // No verifiable positive probe: report the honest 0.0 floor.
        0.0
    } else {
        min_positive_share
    };
    ResurfacingVerdict {
        pass,
        false_match_count_total,
        min_positive_matched_speech_share,
        min_required_matched_speech_share: min_required_share,
        positive_probe_count: positives.len(),
        negative_control_count: negatives.len(),
        reasons,
    }
}

/// Markdown report: verdict + reasons, enrolled profiles table, positive
/// probe table, negative control table, and per-pass cluster detail tables.
fn render_resurfacing_markdown(report: &ResurfacingReport) -> String {
    let mut body = String::new();
    body.push_str("# Saved-Speaker Resurfacing Bench\n\n");
    body.push_str(&format!(
        "- Generated: {}\n- Voice-match threshold: {:.3}\n- Diarization: cluster_threshold={:.3}, min_duration_on={:.3}, threads={}\n- Segmentation model: `{}`\n- Embedding model: `{}`\n",
        report.generated_at,
        report.voice_match_threshold,
        report.diarization.cluster_threshold,
        report.diarization.min_duration_on,
        report.diarization.threads,
        report.diarization.diarization_seg,
        report.diarization.diarization_emb,
    ));
    body.push_str(&format!(
        "\n## Verdict: {}\n\n",
        if report.verdict.pass { "PASS" } else { "FAIL" }
    ));
    for reason in &report.verdict.reasons {
        body.push_str(&format!("- {reason}\n"));
    }

    body.push_str(&format!(
        "\n## Enrolled profiles ({} from {})\n\n",
        report.enroll.profiles.len(),
        report.enroll.wav_path
    ));
    body.push_str("| Profile ID | Display name | Source cluster | Speech (ms) |\n");
    body.push_str("| --- | --- | --- | --- |\n");
    if report.enroll.profiles.is_empty() {
        body.push_str("| _none_ | — | — | — |\n");
    }
    for profile in &report.enroll.profiles {
        body.push_str(&format!(
            "| {} | {} | {} | {} |\n",
            profile.profile_id, profile.display_name, profile.source_cluster_id, profile.speech_ms
        ));
    }
    let enrolled_ids: BTreeSet<u32> = report
        .enroll
        .profiles
        .iter()
        .map(|profile| profile.source_cluster_id)
        .collect();
    let skipped: Vec<String> = report
        .enroll
        .clusters
        .iter()
        .filter(|row| !enrolled_ids.contains(&row.cluster_id))
        .map(|row| row.cluster_id.to_string())
        .collect();
    if !skipped.is_empty() {
        body.push_str(&format!(
            "\nClusters below {MIN_PROFILE_SPEECH_MS} ms (never enrolled, never matched): {}\n",
            skipped.join(", ")
        ));
    }

    body.push_str("\n## Positive probes\n\n");
    body.push_str("| WAV | Clusters | Matched | Matched speech share | Status |\n");
    body.push_str("| --- | --- | --- | --- | --- |\n");
    for probe in &report.positive_probes {
        let status = if probe.error.is_some() {
            "error".to_owned()
        } else if probe.matched_speech_share < report.verdict.min_required_matched_speech_share {
            format!(
                "below {:.2} share",
                report.verdict.min_required_matched_speech_share
            )
        } else {
            "ok".to_owned()
        };
        body.push_str(&format!(
            "| {} | {} | {} | {:.3} | {} |\n",
            probe.wav_path,
            probe.cluster_count,
            probe.matched_cluster_count,
            probe.matched_speech_share,
            status
        ));
    }
    for probe in &report.positive_probes {
        body.push_str(&render_resurfacing_cluster_detail("Positive probe", probe));
    }

    body.push_str("\n## Negative controls\n\n");
    body.push_str("| WAV | Clusters | False matches | Status |\n");
    body.push_str("| --- | --- | --- | --- |\n");
    for negative in &report.negative_controls {
        let status = if negative.error.is_some() {
            "error".to_owned()
        } else if negative.false_match_count > 0 {
            format!("{} false match(es)", negative.false_match_count)
        } else {
            "ok".to_owned()
        };
        body.push_str(&format!(
            "| {} | {} | {} | {} |\n",
            negative.wav_path, negative.cluster_count, negative.false_match_count, status
        ));
    }
    for negative in &report.negative_controls {
        body.push_str(&render_resurfacing_cluster_detail(
            "Negative control",
            negative,
        ));
    }
    body
}

fn render_resurfacing_cluster_detail(label: &str, probe: &ProbePassResult) -> String {
    let mut body = format!("\n### {label} detail — {}\n\n", probe.wav_path);
    if let Some(error) = &probe.error {
        body.push_str(&format!("_pass failed: {error}_\n"));
        return body;
    }
    if probe.clusters.is_empty() {
        body.push_str("_no speaker clusters_\n");
        return body;
    }
    body.push_str("| Cluster | Speech (ms) | Share | Best similarity | Matched profile | Matched similarity |\n");
    body.push_str("| --- | --- | --- | --- | --- | --- |\n");
    for row in &probe.clusters {
        let best = row
            .best_similarity
            .map(|value| format!("{value:.3}"))
            .unwrap_or_else(|| "—".to_owned());
        let matched_profile = row.matched_label.as_deref().unwrap_or("—");
        let matched_similarity = row
            .matched_similarity
            .map(|value| format!("{value:.3}"))
            .unwrap_or_else(|| "—".to_owned());
        body.push_str(&format!(
            "| {} | {} | {:.3} | {} | {} | {} |\n",
            row.cluster_id,
            row.speech_ms,
            row.speech_share,
            best,
            matched_profile,
            matched_similarity
        ));
    }
    body
}

/// Resolve the diarization ONNX models only — no Whisper discovery in
/// resurfacing mode (the same actionable errors as [`resolve_engines`]).
fn resolve_diarization_engines(args: &Args) -> Result<DiarizationEnginePlan, String> {
    let models_dir = default_models_dir();
    let (default_seg, default_emb) = diarization_model_paths(&models_dir);
    let diar_seg = args.diarization_seg.clone().unwrap_or(default_seg);
    let diar_emb = args.diarization_emb.clone().unwrap_or(default_emb);
    for (label, path) in [
        ("speaker segmentation model", &diar_seg),
        ("speaker embedding model", &diar_emb),
    ] {
        if !path.is_file() {
            return Err(format!(
                "{label} not found at {} — download the speaker diarization models (Settings > Local AI) or pass --diarization-seg / --diarization-emb",
                path.display()
            ));
        }
    }
    Ok(DiarizationEnginePlan { diar_seg, diar_emb })
}

/// One blocking diarization run on the blocking pool; returns the wall time
/// alongside the result so errored passes still report honest timing.
async fn diarize_pass(
    engines: &DiarizationEnginePlan,
    threads: i32,
    cluster_threshold: f32,
    min_duration_on: f32,
    wav: &Path,
) -> (f64, Result<DiarizationOutput, String>) {
    let (seg_path, emb_path) = (engines.diar_seg.clone(), engines.diar_emb.clone());
    let wav = wav.to_path_buf();
    let started = Instant::now();
    let outcome = tokio::task::spawn_blocking(move || {
        diarize_wav_with_options(
            &seg_path,
            &emb_path,
            &wav,
            threads,
            cluster_threshold,
            min_duration_on,
        )
    })
    .await;
    let wall_s = started.elapsed().as_secs_f64();
    let result = match outcome {
        Ok(Ok(output)) => Ok(output),
        Ok(Err(err)) => Err(format!("diarization failed: {err}")),
        Err(err) => Err(format!("diarization task failed: {err}")),
    };
    (wall_s, result)
}

/// One positive-probe / negative-control pass: diarize, match the clusters
/// against the enrolled profiles with the production greedy matcher, and
/// record per-cluster metrics. A diarization failure degrades this pass to
/// an honest error (verdict FAIL) instead of aborting the bench.
async fn resurfacing_probe_pass(
    engines: &DiarizationEnginePlan,
    args: &Args,
    wav: &Path,
    profiles: &[SpeakerProfileRef],
    is_negative: bool,
) -> ProbePassResult {
    let wav_path = wav.display().to_string();
    let (wall_s, output) = diarize_pass(
        engines,
        args.threads,
        args.cluster_threshold,
        args.min_duration_on,
        wav,
    )
    .await;
    let output = match output {
        Ok(output) => output,
        Err(err) => {
            return ProbePassResult {
                wav_path,
                wall_s,
                turn_count: 0,
                cluster_count: 0,
                matched_cluster_count: 0,
                false_match_count: 0,
                matched_speech_share: 0.0,
                error: Some(err),
                clusters: Vec::new(),
            };
        }
    };
    let matches =
        match_clusters_to_profiles(&output.clusters, profiles, args.voice_match_threshold);
    let metrics = compute_probe_metrics(&output.clusters, profiles, &matches);
    let matched_cluster_count = metrics.matched_cluster_count;
    ProbePassResult {
        wav_path,
        wall_s,
        turn_count: output.turns.len(),
        cluster_count: output.clusters.len(),
        matched_cluster_count,
        // On negative controls every match is a false match; on positive
        // probes the matches are the expected true matches (field stays 0).
        false_match_count: if is_negative {
            matched_cluster_count
        } else {
            0
        },
        matched_speech_share: metrics.matched_speech_share,
        error: None,
        clusters: metrics.rows,
    }
}

/// Enrollment -> positive probes -> negative controls, then the verdict.
/// Setup failures (missing WAVs, unusable enrollment) return `Err` (exit 2);
/// per-pass failures live inside the report as honest errors (exit 1).
async fn run_resurfacing(args: &Args) -> Result<ResurfacingReport, String> {
    let engines = resolve_diarization_engines(args)?;
    let enroll_wav = args
        .enroll_wav
        .as_ref()
        .ok_or_else(|| "--resurfacing requires --enroll-wav <path>".to_owned())?;
    // Setup: every WAV must exist before any engine work starts.
    let all_wavs = std::iter::once(enroll_wav.as_path())
        .chain(args.positive_wavs.iter().map(PathBuf::as_path))
        .chain(args.negative_wavs.iter().map(PathBuf::as_path));
    for wav in all_wavs {
        if !wav.is_file() {
            return Err(format!("wav not found: {}", wav.display()));
        }
    }

    println!("=== resurfacing: enroll {} ===", enroll_wav.display());
    let (wall_s, output) = diarize_pass(
        &engines,
        args.threads,
        args.cluster_threshold,
        args.min_duration_on,
        enroll_wav,
    )
    .await;
    let output = output.map_err(|err| format!("enrollment pass failed: {err}"))?;
    if output.turns.is_empty() {
        return Err(format!(
            "enrollment pass produced 0 speaker turns — {}",
            enroll_wav.display()
        ));
    }
    let profiles = build_speaker_profiles(&output.clusters);
    if profiles.is_empty() {
        return Err(format!(
            "enrollment pass produced no enrollable profiles — no cluster in {} reached {} ms of speech",
            enroll_wav.display(),
            MIN_PROFILE_SPEECH_MS
        ));
    }
    let enroll_metrics = compute_probe_metrics(&output.clusters, &profiles, &HashMap::new());
    let enroll = EnrollPassResult {
        wav_path: enroll_wav.display().to_string(),
        wall_s,
        turn_count: output.turns.len(),
        cluster_count: output.clusters.len(),
        short_cluster_count: output.clusters.len().saturating_sub(profiles.len()),
        profiles: enrolled_profile_rows(&output.clusters),
        clusters: enroll_metrics.rows,
    };
    println!(
        "enrolled {} profile(s) from {} cluster(s) in {:.1}s",
        profiles.len(),
        output.clusters.len(),
        wall_s
    );

    let mut positive_probes = Vec::new();
    for wav in &args.positive_wavs {
        println!("=== resurfacing: positive probe {} ===", wav.display());
        positive_probes.push(resurfacing_probe_pass(&engines, args, wav, &profiles, false).await);
    }
    let mut negative_controls = Vec::new();
    for wav in &args.negative_wavs {
        println!("=== resurfacing: negative control {} ===", wav.display());
        negative_controls.push(resurfacing_probe_pass(&engines, args, wav, &profiles, true).await);
    }

    let verdict = resurfacing_verdict(
        &positive_probes,
        &negative_controls,
        MIN_POSITIVE_MATCHED_SPEECH_SHARE,
    );
    Ok(ResurfacingReport {
        schema_version: 1,
        generated_at: now_local().format("%Y-%m-%dT%H:%M:%S").to_string(),
        host: HostInfo {
            os: std::env::consts::OS,
            arch: std::env::consts::ARCH,
            threads: args.threads,
        },
        diarization: ResurfacingEngineInfo {
            diarization_seg: engines.diar_seg.display().to_string(),
            diarization_emb: engines.diar_emb.display().to_string(),
            cluster_threshold: args.cluster_threshold,
            min_duration_on: args.min_duration_on,
            threads: args.threads,
        },
        voice_match_threshold: args.voice_match_threshold,
        enroll,
        positive_probes,
        negative_controls,
        verdict,
    })
}

// ---------------------------------------------------------------------------
// Bench run
// ---------------------------------------------------------------------------

fn ratio(numerator: f64, denominator: f64) -> f64 {
    if denominator > 0.0 {
        numerator / denominator
    } else {
        0.0
    }
}

fn l2_norm(vector: &[f32]) -> f64 {
    vector
        .iter()
        .map(|value| f64::from(*value) * f64::from(*value))
        .sum::<f64>()
        .sqrt()
}

/// Linux peak RSS (`VmHWM`, kB) from `/proc/self/status`; `None` elsewhere.
fn peak_vm_hwm_kb() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("VmHWM:") {
            let kilobytes = rest.trim().trim_end_matches(" kB").trim();
            return kilobytes.parse().ok();
        }
    }
    None
}

fn write_artifact(dir: &Path, id: &str, extension: &str, body: &str, result: &mut FixtureResult) {
    if let Err(err) = std::fs::create_dir_all(dir) {
        result.error = Some(format!("cannot create {}: {err}", dir.display()));
        return;
    }
    let path = dir.join(format!("{id}.{extension}"));
    if let Err(err) = std::fs::write(&path, body) {
        result.error = Some(format!("cannot write {}: {err}", path.display()));
    }
}

fn count_highlights(summary: &str) -> usize {
    let mut in_highlights = false;
    let mut count = 0;
    for line in summary.lines() {
        let trimmed = line.trim_end();
        if trimmed == "Highlights:" {
            in_highlights = true;
            continue;
        }
        if !in_highlights {
            continue;
        }
        match trimmed.strip_prefix("- ") {
            Some(item) if !item.trim().is_empty() => count += 1,
            Some(_) => {}
            None if trimmed.is_empty() => {}
            None => break,
        }
    }
    count
}

fn render_summary_markdown(
    fixture: &ManifestFixture,
    measured: &TapeBenchExtraction,
    output: &CapturePipelineOutput,
) -> String {
    let mut body = format!("# {}\n\n", output.title);
    body.push_str(&format!(
        "- Fixture: `{}`\n- Kind: {} (expected {})\n- Map chunks: {}\n",
        fixture.id,
        measured
            .got_kind
            .map(|kind| kind.as_str())
            .unwrap_or("unknown"),
        fixture.expected_kind,
        measured.map_chunk_count,
    ));
    body.push_str("\n## Summary\n\n");
    body.push_str(&output.summary);
    body.push('\n');
    if !output.tags.is_empty() {
        body.push_str("\n## Tags\n\n");
        for tag in &output.tags {
            body.push_str(&format!("- {tag}\n"));
        }
    }
    if !output.extracted_tasks.is_empty() {
        body.push_str("\n## Tasks\n\n");
        for task in &output.extracted_tasks {
            body.push_str(&format!("- [ ] {} ({})\n", task.title, task.due_label));
        }
    }
    body
}

#[derive(Clone)]
struct FixtureOptions {
    threads: i32,
    cluster_threshold: f32,
    min_duration_on: f32,
    whisper_cache: Option<PathBuf>,
    skip_llm: bool,
    out_dir: PathBuf,
}

async fn run_fixture(
    fixture: ManifestFixture,
    engines: EnginePlan,
    config: AiConfig,
    opts: FixtureOptions,
) -> FixtureResult {
    let FixtureOptions {
        threads,
        cluster_threshold,
        min_duration_on,
        whisper_cache,
        skip_llm,
        out_dir,
    } = opts;
    let mut result = FixtureResult {
        id: fixture.id.clone(),
        wav_path: fixture.wav_path.clone(),
        expected_kind: fixture.expected_kind.clone(),
        expected_speakers_min: fixture.expected_speakers_min,
        expected_speakers_max: fixture.expected_speakers_max,
        source_name: fixture.source_name.clone(),
        license: fixture.license.clone(),
        manifest_duration_s: fixture.duration_s,
        pass: false,
        error: None,
        audio_duration_s: None,
        vm_hwm_kb: peak_vm_hwm_kb(),
        decode: None,
        whisper: None,
        diarization: None,
        llm: None,
    };
    let wav = PathBuf::from(&fixture.wav_path);
    if !wav.is_file() {
        result.error = Some(format!("wav not found: {}", wav.display()));
        return result;
    }

    // Stage 1 — 16 kHz mono decode (the exact production decoder).
    let started = Instant::now();
    let samples = match decode_wav_16k_mono(&wav) {
        Ok(samples) => samples,
        Err(err) => {
            result.error = Some(format!("stage 1 (decode) failed: {err}"));
            return result;
        }
    };
    let decode_wall_s = started.elapsed().as_secs_f64();
    let sample_count = samples.len();
    let audio_duration_s = sample_count as f64 / f64::from(DIARIZATION_SAMPLE_RATE);
    result.audio_duration_s = Some(audio_duration_s);
    result.decode = Some(DecodeMetrics {
        decode_wall_s,
        sample_count,
    });
    drop(samples);

    // Stage 2 — chunked timed Whisper transcription (or cached JSON reuse).
    let cache_path = whisper_cache
        .as_ref()
        .map(|dir| dir.join(format!("{}.json", fixture.id)));
    let cancel = AtomicBool::new(false);
    let started = Instant::now();
    let timed: Vec<essencia_core::diarization::TimedTranscriptSegment> = if let Some(path) =
        cache_path.as_ref().filter(|p| p.is_file())
    {
        let raw = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(err) => {
                result.error = Some(format!(
                    "stage 2 (whisper cache read) failed for {}: {err}",
                    path.display()
                ));
                return result;
            }
        };
        match serde_json::from_str(&raw) {
            Ok(segments) => segments,
            Err(err) => {
                result.error = Some(format!(
                    "stage 2 (whisper cache parse) failed for {}: {err}",
                    path.display()
                ));
                return result;
            }
        }
    } else {
        let segments = match transcribe_wav_chunked_timed(&config, &wav, None, &cancel, None).await
        {
            Ok(segments) if !segments.is_empty() => segments,
            Ok(_) => {
                result.error = Some("stage 2 (whisper) produced no transcript segments".to_owned());
                return result;
            }
            Err(err) => {
                result.error = Some(format!("stage 2 (whisper) failed: {err}"));
                return result;
            }
        };
        if let Some(path) = cache_path.as_ref() {
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            if let Ok(json) = serde_json::to_string(&segments) {
                let _ = std::fs::write(path, json);
            }
        }
        segments
    };
    let whisper_wall_s = started.elapsed().as_secs_f64();
    result.whisper = Some(WhisperMetrics {
        whisper_wall_s,
        whisper_rtf: ratio(whisper_wall_s, audio_duration_s),
        whisper_segment_count: timed.len(),
        transcript_word_count: timed
            .iter()
            .map(|segment| segment.text.split_whitespace().count())
            .sum(),
        transcript_char_count: timed
            .iter()
            .map(|segment| segment.text.chars().count())
            .sum(),
        max_timestamp_ms: timed
            .iter()
            .map(|segment| segment.end_ms)
            .max()
            .unwrap_or(0),
    });

    // Stage 3 — offline speaker diarization + production attribution.
    let (seg_path, emb_path) = (engines.diar_seg.clone(), engines.diar_emb.clone());
    let diar_wav = wav.clone();
    let started = Instant::now();
    let diarized = match tokio::task::spawn_blocking(move || {
        diarize_wav_with_options(
            &seg_path,
            &emb_path,
            &diar_wav,
            threads,
            cluster_threshold,
            min_duration_on,
        )
    })
    .await
    {
        Ok(Ok(output)) => output,
        Ok(Err(err)) => {
            result.error = Some(format!("stage 3 (diarization) failed: {err}"));
            return result;
        }
        Err(err) => {
            result.error = Some(format!("stage 3 (diarization) task failed: {err}"));
            return result;
        }
    };
    let diarization_wall_s = started.elapsed().as_secs_f64();
    if diarized.turns.is_empty() {
        result.error = Some("stage 3 (diarization) produced 0 turns".to_owned());
        return result;
    }
    let matches =
        match_clusters_to_profiles(&diarized.clusters, &[], DEFAULT_VOICE_MATCH_THRESHOLD);
    let attributed = align_transcript_with_turns(&timed, &diarized.turns, &matches);
    let formatted = format_attributed_transcript(&attributed);
    write_artifact(
        &out_dir.join("transcripts"),
        &fixture.id,
        "txt",
        &formatted,
        &mut result,
    );

    let detected_speaker_count = diarized
        .turns
        .iter()
        .map(|turn| turn.cluster_id)
        .collect::<BTreeSet<u32>>()
        .len();
    let unassigned_segment_count = attributed
        .iter()
        .filter(|segment| segment.cluster_id == UNASSIGNED_CLUSTER_ID)
        .count();
    let mut speaker_talk_time_s: BTreeMap<String, f64> = BTreeMap::new();
    for segment in &attributed {
        let seconds = segment.end_ms.saturating_sub(segment.start_ms) as f64 / 1000.0;
        let label = if segment.cluster_id == UNASSIGNED_CLUSTER_ID {
            "Unassigned".to_owned()
        } else {
            segment.speaker_label.clone()
        };
        *speaker_talk_time_s.entry(label).or_default() += seconds;
    }
    let embedding_dim_ok = !diarized.clusters.is_empty()
        && diarized.clusters.iter().all(|cluster| {
            cluster.embedding.len() == EMBEDDING_DIM
                && cluster.embedding.iter().all(|value| value.is_finite())
                && (l2_norm(&cluster.embedding) - 1.0).abs() < 0.05
        });
    result.diarization = Some(DiarizationMetrics {
        diarization_wall_s,
        diarization_rtf: ratio(diarization_wall_s, audio_duration_s),
        raw_turn_count: diarized.turns.len(),
        detected_speaker_count,
        speaker_count_in_expected_range: u32::try_from(detected_speaker_count).is_ok_and(|count| {
            count >= fixture.expected_speakers_min && count <= fixture.expected_speakers_max
        }),
        attributed_segment_count: attributed.len(),
        unassigned_segment_count,
        unassigned_ratio: if attributed.is_empty() {
            0.0
        } else {
            unassigned_segment_count as f64 / attributed.len() as f64
        },
        speaker_talk_time_s,
        embedding_dim_ok,
    });

    // Stage 4 — production Tape extraction (classify + Map-Reduce) unless
    // --skip-llm: the identical prompts and LLM calls production uses.
    if !skip_llm {
        let input = CapturePipelineInput {
            capture_id: format!("long-tape-bench-{}", fixture.id),
            text: String::new(),
            image_path: None,
            audio_path: None,
            cancellation: None,
            is_meeting: true,
            existing_transcript: None,
            progress: None,
            tape_kind_override: None,
            tape_diarization_enabled: false,
            diarization_model_paths: None,
            speaker_profiles: Vec::new(),
        };
        let started = Instant::now();
        let measured =
            run_meeting_map_reduce_bench(&input, &config, Some(formatted.clone()), now_local())
                .await;
        let llm_wall_s = started.elapsed().as_secs_f64();
        let expected_kind = fixture.expected_kind.to_lowercase();
        let kind_match = measured
            .got_kind
            .is_some_and(|kind| kind.as_str() == expected_kind);
        let got_kind = measured.got_kind.map(|kind| kind.as_str().to_owned());
        match &measured.output {
            Some(output) => {
                let mut seen_bullets: HashSet<String> = HashSet::new();
                let dup_bullet_count = output
                    .summary
                    .lines()
                    .filter(|line| line.starts_with("- "))
                    .filter(|line| !seen_bullets.insert(line.trim().to_lowercase()))
                    .count();
                let key_section_heading_present = KEY_SECTION_HEADINGS
                    .iter()
                    .any(|heading| output.summary.contains(heading));
                let tasks: Vec<TaskMetric> = output
                    .extracted_tasks
                    .iter()
                    .map(|task| {
                        let due_text = if !task.due_label.trim().is_empty()
                            && task.due_label != "No due date"
                        {
                            Some(task.due_label.clone())
                        } else {
                            task.due_at.clone()
                        };
                        TaskMetric {
                            title: task.title.clone(),
                            due_text,
                        }
                    })
                    .collect();
                let summary_markdown = render_summary_markdown(&fixture, &measured, output);
                write_artifact(
                    &out_dir.join("summaries"),
                    &fixture.id,
                    "md",
                    &summary_markdown,
                    &mut result,
                );
                result.llm = Some(LlmMetrics {
                    llm_wall_s,
                    got_kind,
                    kind_match,
                    map_chunk_count: measured.map_chunk_count,
                    parse_ok: measured.parse_ok,
                    error: measured.error.clone(),
                    title: Some(output.title.clone()),
                    summary_char_count: Some(output.summary.chars().count()),
                    key_section_heading_present: Some(key_section_heading_present),
                    dup_bullet_count: Some(dup_bullet_count),
                    tags: output.tags.clone(),
                    task_count: tasks.len(),
                    tasks,
                    highlight_count: count_highlights(&output.summary),
                });
            }
            None => {
                result.error = Some(format!(
                    "stage 4 (tape extraction) failed: {}",
                    measured.error.as_deref().unwrap_or("no output produced")
                ));
                result.llm = Some(LlmMetrics {
                    llm_wall_s,
                    got_kind,
                    kind_match,
                    map_chunk_count: measured.map_chunk_count,
                    parse_ok: measured.parse_ok,
                    error: measured.error,
                    title: None,
                    summary_char_count: None,
                    key_section_heading_present: None,
                    dup_bullet_count: None,
                    tags: Vec::new(),
                    task_count: 0,
                    tasks: Vec::new(),
                    highlight_count: 0,
                });
            }
        }
    }
    result.vm_hwm_kb = peak_vm_hwm_kb();
    result.pass = result.error.is_none();
    result
}

async fn run(args: Args) -> Result<BenchReport, String> {
    let engines = resolve_engines(&args)?;
    let fixtures = load_manifest(&args.manifest)?;
    let selected = select_fixtures(fixtures, &args.only)?;

    let mut config = AiConfig {
        llm_base_url: args.llm_base_url.clone(),
        llm_model: args.llm_model.clone(),
        llm_api_key: String::new(),
        whisper_base_url: String::new(),
        whisper_model: engines.whisper_model.to_string_lossy().into_owned(),
        whisper_cli_path: None,
        enable_thinking: false,
    };

    let all_cached = args.whisper_cache.as_ref().is_some_and(|dir| {
        !selected.is_empty()
            && selected
                .iter()
                .all(|f| dir.join(format!("{}.json", f.id)).is_file())
    });

    // Whisper engine: skip spawning when every selected fixture is cached.
    // Otherwise prefer a Drop-guarded `whisper-server` on an ephemeral port.
    let mut whisper_backend = "cli".to_owned();
    let _server_guard: Option<WhisperServerGuard> = if all_cached {
        whisper_backend = "cache".to_owned();
        println!("whisper backend: cache (all selected fixtures cached)");
        None
    } else if let Some(server) = engines.whisper_server.as_ref() {
        let (mut guard, base_url) =
            spawn_whisper_server(server, &engines.whisper_model, args.whisper_gpu, &args.out)?;
        println!("whisper-server spawned on {base_url} — waiting for health");
        match wait_whisper_ready(&mut guard, &base_url, Duration::from_secs(180)).await {
                Ok(true) => {
                    config.whisper_base_url = base_url;
                    whisper_backend = "server".to_owned();
                    println!("whisper-server ready (OpenAI-compatible)");
                    Some(guard)
                }
                Ok(false) => match engines.whisper_cli.as_ref() {
                    Some(cli) => {
                        select_cli_fallback(
                            &mut config,
                            &mut whisper_backend,
                            cli,
                            "server exposes no OpenAI-compatible routes",
                        );
                        None
                    }
                    None => {
                        return Err(
                            "whisper-server exposes no OpenAI-compatible routes and no whisper-cli fallback is installed"
                                .to_owned(),
                        )
                    }
                },
                Err(err) => match engines.whisper_cli.as_ref() {
                    Some(cli) => {
                        select_cli_fallback(
                            &mut config,
                            &mut whisper_backend,
                            cli,
                            &format!("server failed to start: {err}"),
                        );
                        None
                    }
                    None => return Err(err),
                },
            }
    } else if let Some(cli) = engines.whisper_cli.as_ref() {
        select_cli_fallback(
            &mut config,
            &mut whisper_backend,
            cli,
            "whisper-server not installed",
        );
        None
    } else {
        return Err("no whisper engine available".to_owned());
    };

    let mut results = Vec::new();
    for fixture in selected {
        println!("=== {} ===", fixture.id);
        let id = fixture.id.clone();
        // Panic isolation: each fixture runs in its own task, so a panic in
        // one fixture degrades that fixture instead of aborting the suite.
        let handle = tokio::spawn(run_fixture(
            fixture,
            engines.clone(),
            config.clone(),
            FixtureOptions {
                threads: args.threads,
                cluster_threshold: args.cluster_threshold,
                min_duration_on: args.min_duration_on,
                whisper_cache: args.whisper_cache.clone(),
                skip_llm: args.skip_llm,
                out_dir: args.out.clone(),
            },
        ));
        let result = match handle.await {
            Ok(result) => result,
            Err(err) => FixtureResult {
                id,
                pass: false,
                error: Some(format!("fixture task panicked or aborted: {err}")),
                ..Default::default()
            },
        };
        println!(
            "{}: {} — {}",
            result.id,
            if result.pass { "PASS" } else { "FAIL" },
            result.error.as_deref().unwrap_or("ok")
        );
        results.push(result);
    }

    let peak_vm_hwm_kb = results.iter().filter_map(|result| result.vm_hwm_kb).max();
    Ok(BenchReport {
        schema_version: 1,
        generated_at: now_local().format("%Y-%m-%dT%H:%M:%S").to_string(),
        host: HostInfo {
            os: std::env::consts::OS,
            arch: std::env::consts::ARCH,
            threads: args.threads,
        },
        engines: EngineInfo {
            whisper_model: engines.whisper_model.display().to_string(),
            whisper_backend,
            whisper_gpu: args.whisper_gpu,
            diarization_seg: engines.diar_seg.display().to_string(),
            diarization_emb: engines.diar_emb.display().to_string(),
            cluster_threshold: args.cluster_threshold,
            min_duration_on: args.min_duration_on,
            llm_base_url: args.llm_base_url.clone(),
            llm_model: args.llm_model.clone(),
            skip_llm: args.skip_llm,
        },
        fixtures: results,
        peak_vm_hwm_kb,
    })
}

#[tokio::main]
async fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let args = match parse_args(&argv) {
        Ok(args) => args,
        Err(message) => {
            eprintln!("long_tape_bench: {message}");
            std::process::exit(2);
        }
    };
    let exit_code = if args.resurfacing {
        run_resurfacing_bench(&args).await
    } else {
        run_long_tape_bench(args).await
    };
    std::process::exit(exit_code);
}

/// Long-audio Tape bench entry: runs the suite and writes
/// `long_tape_results.json`; returns the process exit code.
async fn run_long_tape_bench(args: Args) -> i32 {
    let out_dir = args.out.clone();
    match run(args).await {
        Ok(report) => {
            if let Err(err) = std::fs::create_dir_all(&out_dir) {
                eprintln!(
                    "long_tape_bench: cannot create {}: {err}",
                    out_dir.display()
                );
                2
            } else {
                let json_path = out_dir.join("long_tape_results.json");
                match serde_json::to_string_pretty(&report) {
                    Ok(json) => {
                        if let Err(err) = std::fs::write(&json_path, format!("{json}\n")) {
                            eprintln!(
                                "long_tape_bench: cannot write {}: {err}",
                                json_path.display()
                            );
                            2
                        } else {
                            let failures = report.fixtures.iter().filter(|f| !f.pass).count();
                            println!(
                                "wrote {} — {} fixture(s), {} failure(s)",
                                json_path.display(),
                                report.fixtures.len(),
                                failures
                            );
                            i32::from(failures > 0)
                        }
                    }
                    Err(err) => {
                        eprintln!("long_tape_bench: cannot serialize the report: {err}");
                        2
                    }
                }
            }
        }
        Err(message) => {
            eprintln!("long_tape_bench: {message}");
            2
        }
    }
}

/// Saved-speaker resurfacing bench entry: runs the enroll -> positive probe
/// -> negative control passes and writes `resurfacing_results.json` +
/// `resurfacing_report.md` under `<out>/resurfacing/`; exit 0 on PASS, 1 on
/// FAIL, 2 on setup/serialization failure (bench did not run).
async fn run_resurfacing_bench(args: &Args) -> i32 {
    let out_dir = args.out.join("resurfacing");
    let report = match run_resurfacing(args).await {
        Ok(report) => report,
        Err(message) => {
            eprintln!("long_tape_bench: {message}");
            return 2;
        }
    };
    if let Err(err) = std::fs::create_dir_all(&out_dir) {
        eprintln!(
            "long_tape_bench: cannot create {}: {err}",
            out_dir.display()
        );
        return 2;
    }
    let json_path = out_dir.join("resurfacing_results.json");
    let json = match serde_json::to_string_pretty(&report) {
        Ok(json) => json,
        Err(err) => {
            eprintln!("long_tape_bench: cannot serialize the resurfacing report: {err}");
            return 2;
        }
    };
    if let Err(err) = std::fs::write(&json_path, format!("{json}\n")) {
        eprintln!(
            "long_tape_bench: cannot write {}: {err}",
            json_path.display()
        );
        return 2;
    }
    let md_path = out_dir.join("resurfacing_report.md");
    let markdown = render_resurfacing_markdown(&report);
    if let Err(err) = std::fs::write(&md_path, &markdown) {
        eprintln!("long_tape_bench: cannot write {}: {err}", md_path.display());
        return 2;
    }
    println!("wrote {} and {}", json_path.display(), md_path.display());
    println!(
        "resurfacing verdict: {} — {}",
        if report.verdict.pass { "PASS" } else { "FAIL" },
        report.verdict.reasons.join("; ")
    );
    i32::from(!report.verdict.pass)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ratio_handles_zero_denominator() {
        assert!((ratio(2.0, 4.0) - 0.5).abs() < f64::EPSILON);
        assert_eq!(ratio(1.0, 0.0), 0.0);
    }

    #[test]
    fn whisper_quality_rank_prefers_larger_models() {
        let large = Path::new("/models/ggml-large-v3-turbo-q8_0.bin");
        let small = Path::new("/models/ggml-small-q5_1.bin");
        let base = Path::new("/models/ggml-base-q5_1.bin");
        assert!(whisper_quality_rank(large) < whisper_quality_rank(small));
        assert!(whisper_quality_rank(small) < whisper_quality_rank(base));
    }

    #[test]
    fn count_highlights_reads_only_the_highlights_section() {
        let summary =
            "overview\n\nKey points:\n- alpha\n\nHighlights:\n- one\n- two\n\nOpen items:\n- open";
        assert_eq!(count_highlights(summary), 2);
        assert_eq!(count_highlights("no sections here"), 0);
    }

    #[test]
    fn load_manifest_accepts_object_and_array_shapes() {
        let dir = std::env::temp_dir().join(format!("long-tape-bench-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let object_path = dir.join("object.json");
        std::fs::write(
            &object_path,
            r#"{"fixtures":[{"id":"a","expected_kind":"meeting","wav_path":"/tmp/a.wav","duration_s":1.0,"expected_speakers_min":1,"expected_speakers_max":2,"source_name":"s","license":"l"}]}"#,
        )
        .unwrap();
        let array_path = dir.join("array.json");
        std::fs::write(
            &array_path,
            r#"[{"id":"b","expected_kind":"lecture","wav_path":"/tmp/b.wav"}]"#,
        )
        .unwrap();
        let object = load_manifest(&object_path).unwrap();
        assert_eq!(object.len(), 1);
        assert_eq!(object[0].id, "a");
        let array = load_manifest(&array_path).unwrap();
        assert_eq!(array[0].id, "b");
        assert_eq!(array[0].expected_speakers_min, 0);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn render_summary_markdown_includes_metadata_and_summary() {
        let fixture = ManifestFixture {
            id: "fx".to_owned(),
            expected_kind: "meeting".to_owned(),
            wav_path: "/tmp/w.wav".to_owned(),
            duration_s: 1.0,
            expected_speakers_min: 1,
            expected_speakers_max: 2,
            source_name: String::new(),
            license: String::new(),
        };
        let measured = TapeBenchExtraction {
            got_kind: Some(essencia::services::TapeKind::Meeting),
            map_chunk_count: 3,
            parse_ok: true,
            error: None,
            output: None,
        };
        let output = CapturePipelineOutput {
            capture_id: "c".to_owned(),
            title: "Bench title".to_owned(),
            summary: "Bench summary body.".to_owned(),
            body: String::new(),
            transcript: None,
            image_asset: None,
            ai_status: "completed".to_owned(),
            ai_discarded_image: false,
            tags: Vec::new(),
            extracted_tasks: Vec::new(),
            tape_segments: Vec::new(),
        };
        let markdown = render_summary_markdown(&fixture, &measured, &output);
        assert!(markdown.contains("# Bench title"));
        assert!(markdown.contains("`fx`"));
        assert!(markdown.contains("meeting (expected meeting)"));
        assert!(markdown.contains("Map chunks: 3"));
        assert!(markdown.contains("Bench summary body."));
    }

    // -- Saved-speaker resurfacing bench ------------------------------------

    fn resurfacing_argv(flags: &[&str]) -> Vec<String> {
        flags.iter().map(|flag| (*flag).to_owned()).collect()
    }

    fn bench_cluster(cluster_id: u32, speech_ms: u64, embedding: Vec<f32>) -> ClusterEmbedding {
        ClusterEmbedding {
            cluster_id,
            embedding,
            speech_ms,
        }
    }

    /// One-hot 256-dim unit vector (cosine 1.0 with itself, 0.0 with other
    /// one-hot vectors).
    fn unit_embedding(seed: usize) -> Vec<f32> {
        let mut embedding = vec![0.0_f32; EMBEDDING_DIM];
        embedding[seed % EMBEDDING_DIM] = 1.0;
        embedding
    }

    /// 0.9 * e_0 + 0.42 * e_1 — cosine ≈ 0.906 with e_0, above the default
    /// 0.55 threshold but second to an identical e_0 vector in greedy 1-to-1
    /// matching.
    fn mixed_embedding() -> Vec<f32> {
        let mut embedding = vec![0.0_f32; EMBEDDING_DIM];
        embedding[0] = 0.9;
        embedding[1] = 0.42;
        embedding
    }

    fn probe_result(
        wav: &str,
        matched_speech_share: f64,
        false_match_count: usize,
        error: Option<&str>,
    ) -> ProbePassResult {
        ProbePassResult {
            wav_path: wav.to_owned(),
            wall_s: 1.0,
            turn_count: 10,
            cluster_count: 2,
            matched_cluster_count: false_match_count,
            false_match_count,
            matched_speech_share,
            error: error.map(str::to_owned),
            clusters: Vec::new(),
        }
    }

    fn resurfacing_report_fixture(
        positives: Vec<ProbePassResult>,
        negatives: Vec<ProbePassResult>,
    ) -> ResurfacingReport {
        let verdict =
            resurfacing_verdict(&positives, &negatives, MIN_POSITIVE_MATCHED_SPEECH_SHARE);
        ResurfacingReport {
            schema_version: 1,
            generated_at: "2026-12-31T00:00:00".to_owned(),
            host: HostInfo {
                os: "linux",
                arch: "x86_64",
                threads: 4,
            },
            diarization: ResurfacingEngineInfo {
                diarization_seg: "/models/seg.onnx".to_owned(),
                diarization_emb: "/models/emb.onnx".to_owned(),
                cluster_threshold: 0.9,
                min_duration_on: 0.5,
                threads: 4,
            },
            voice_match_threshold: DEFAULT_VOICE_MATCH_THRESHOLD,
            enroll: EnrollPassResult {
                wav_path: "enroll.wav".to_owned(),
                wall_s: 2.0,
                turn_count: 100,
                cluster_count: 2,
                short_cluster_count: 1,
                profiles: vec![EnrolledProfileRow {
                    profile_id: "enroll-cluster-0".to_owned(),
                    display_name: "Enrolled 1".to_owned(),
                    source_cluster_id: 0,
                    speech_ms: 30_000,
                }],
                clusters: vec![
                    ResurfacingClusterRow {
                        cluster_id: 0,
                        speech_ms: 30_000,
                        speech_share: 0.968,
                        best_similarity: None,
                        matched_profile_id: None,
                        matched_label: None,
                        matched_similarity: None,
                    },
                    ResurfacingClusterRow {
                        cluster_id: 1,
                        speech_ms: 1_000,
                        speech_share: 0.032,
                        best_similarity: None,
                        matched_profile_id: None,
                        matched_label: None,
                        matched_similarity: None,
                    },
                ],
            },
            positive_probes: positives,
            negative_controls: negatives,
            verdict,
        }
    }

    #[test]
    fn resurfacing_parse_args_accepts_the_full_flag_set() {
        let argv = resurfacing_argv(&[
            "--resurfacing",
            "--enroll-wav",
            "enroll.wav",
            "--positive-wav",
            "probe-1.wav",
            "--positive-wav",
            "probe-2.wav",
            "--negative-wav",
            "control-1.wav",
            "--voice-match-threshold",
            "0.7",
        ]);
        let args = parse_args(&argv).unwrap();
        assert!(args.resurfacing);
        assert_eq!(args.enroll_wav, Some(PathBuf::from("enroll.wav")));
        assert_eq!(
            args.positive_wavs,
            vec![PathBuf::from("probe-1.wav"), PathBuf::from("probe-2.wav")]
        );
        assert_eq!(args.negative_wavs, vec![PathBuf::from("control-1.wav")]);
        assert!((args.voice_match_threshold - 0.7).abs() < f32::EPSILON);
        assert!(args.voice_match_threshold_given);
    }

    #[test]
    fn resurfacing_parse_args_defaults_voice_match_threshold() {
        let argv = resurfacing_argv(&[
            "--resurfacing",
            "--enroll-wav",
            "e.wav",
            "--positive-wav",
            "p.wav",
            "--negative-wav",
            "n.wav",
        ]);
        let args = parse_args(&argv).unwrap();
        assert_eq!(args.voice_match_threshold, DEFAULT_VOICE_MATCH_THRESHOLD);
        assert!(!args.voice_match_threshold_given);
    }

    #[test]
    fn resurfacing_parse_args_rejects_incomplete_and_stray_flags() {
        // --resurfacing without the enrollment WAV.
        assert!(parse_args(&resurfacing_argv(&["--resurfacing"])).is_err());
        // Missing positive probes / negative controls.
        assert!(
            parse_args(&resurfacing_argv(&[
                "--resurfacing",
                "--enroll-wav",
                "e.wav"
            ]))
            .is_err()
        );
        assert!(
            parse_args(&resurfacing_argv(&[
                "--resurfacing",
                "--enroll-wav",
                "e.wav",
                "--positive-wav",
                "p.wav"
            ]))
            .is_err()
        );
        // Resurfacing wav flags without --resurfacing.
        assert!(parse_args(&resurfacing_argv(&["--enroll-wav", "e.wav"])).is_err());
        assert!(parse_args(&resurfacing_argv(&["--positive-wav", "p.wav"])).is_err());
        assert!(parse_args(&resurfacing_argv(&["--negative-wav", "n.wav"])).is_err());
        assert!(parse_args(&resurfacing_argv(&["--voice-match-threshold", "0.6"])).is_err());
        // Repeated --enroll-wav.
        assert!(
            parse_args(&resurfacing_argv(&[
                "--resurfacing",
                "--enroll-wav",
                "a.wav",
                "--enroll-wav",
                "b.wav",
                "--positive-wav",
                "p.wav",
                "--negative-wav",
                "n.wav"
            ]))
            .is_err()
        );
        // Out-of-range / non-finite thresholds.
        for threshold in ["0", "-0.5", "1.5", "nan", "inf"] {
            assert!(
                parse_args(&resurfacing_argv(&[
                    "--resurfacing",
                    "--enroll-wav",
                    "e.wav",
                    "--positive-wav",
                    "p.wav",
                    "--negative-wav",
                    "n.wav",
                    "--voice-match-threshold",
                    threshold
                ]))
                .is_err(),
                "--voice-match-threshold {threshold} must be rejected"
            );
        }
        // The boundary value 1.0 stays valid.
        let ok = parse_args(&resurfacing_argv(&[
            "--resurfacing",
            "--enroll-wav",
            "e.wav",
            "--positive-wav",
            "p.wav",
            "--negative-wav",
            "n.wav",
            "--voice-match-threshold",
            "1",
        ]))
        .unwrap();
        assert!((ok.voice_match_threshold - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn build_speaker_profiles_skips_clusters_below_min_speech() {
        let clusters = vec![
            bench_cluster(0, MIN_PROFILE_SPEECH_MS, unit_embedding(0)),
            bench_cluster(1, MIN_PROFILE_SPEECH_MS - 1, unit_embedding(1)),
            bench_cluster(2, 60_000, unit_embedding(2)),
        ];
        let profiles = build_speaker_profiles(&clusters);
        assert_eq!(profiles.len(), 2);
        assert_eq!(profiles[0].id, "enroll-cluster-0");
        assert_eq!(profiles[0].display_name, "Enrolled 1");
        assert_eq!(profiles[1].id, "enroll-cluster-2");
        assert_eq!(profiles[1].display_name, "Enrolled 2");
        assert!(!profiles[0].is_self);
        assert_eq!(profiles[0].sample_count, 1);
        assert_eq!(profiles[0].embedding, unit_embedding(0));
        // Report rows stay consistent with the profiles (same filter + order).
        let rows = enrolled_profile_rows(&clusters);
        assert_eq!(rows.len(), profiles.len());
        for (row, profile) in rows.iter().zip(&profiles) {
            assert_eq!(row.profile_id, profile.id);
            assert_eq!(row.display_name, profile.display_name);
        }
        assert_eq!(rows[0].source_cluster_id, 0);
        assert_eq!(rows[1].source_cluster_id, 2);
        assert_eq!(rows[1].speech_ms, 60_000);
    }

    #[test]
    fn compute_probe_metrics_reports_share_rows_and_best_similarity() {
        let profiles = vec![SpeakerProfileRef {
            id: "p0".to_owned(),
            display_name: "Enrolled 1".to_owned(),
            is_self: false,
            embedding: unit_embedding(0),
            sample_count: 1,
        }];
        let clusters = vec![
            bench_cluster(0, 3_000, unit_embedding(0)), // identical to the profile
            bench_cluster(1, 1_000, unit_embedding(1)), // orthogonal
            bench_cluster(2, 1_000, mixed_embedding()), // cos ≈ 0.906, loses 1-to-1
        ];
        // Hand-built matches: only cluster 0 won the single profile.
        let mut matches = HashMap::new();
        matches.insert(
            0,
            MatchedSpeaker {
                profile_id: Some("p0".to_owned()),
                label: "Enrolled 1".to_owned(),
                similarity: Some(1.0),
            },
        );
        let metrics = compute_probe_metrics(&clusters, &profiles, &matches);
        assert_eq!(metrics.matched_cluster_count, 1);
        assert!((metrics.matched_speech_share - 0.6).abs() < 1e-9);
        assert_eq!(metrics.rows.len(), 3);
        assert_eq!(metrics.rows[0].matched_label.as_deref(), Some("Enrolled 1"));
        assert_eq!(metrics.rows[0].matched_profile_id.as_deref(), Some("p0"));
        assert_eq!(metrics.rows[0].best_similarity, Some(1.0));
        assert!((metrics.rows[0].speech_share - 0.6).abs() < 1e-9);
        assert_eq!(metrics.rows[1].matched_profile_id, None);
        // Cluster 2 never matched but its best similarity is still reported.
        assert_eq!(metrics.rows[2].matched_profile_id, None);
        assert!(
            metrics.rows[2]
                .best_similarity
                .is_some_and(|value| value > 0.9)
        );

        // The production greedy matcher feeds these metrics directly: the
        // 0.906-similarity cluster loses the single profile to the identical one.
        let real_matches =
            match_clusters_to_profiles(&clusters, &profiles, DEFAULT_VOICE_MATCH_THRESHOLD);
        assert_eq!(real_matches.len(), 1);
        assert!(real_matches.contains_key(&0));

        // No clusters: zero speech, zero share, no rows.
        let empty = compute_probe_metrics(&[], &profiles, &HashMap::new());
        assert_eq!(empty.matched_cluster_count, 0);
        assert_eq!(empty.matched_speech_share, 0.0);
        assert!(empty.rows.is_empty());
    }

    #[test]
    fn resurfacing_verdict_passes_only_on_clean_negatives_and_strong_positives() {
        let good_positives = vec![probe_result("pos.wav", 0.8, 2, None)];
        let good_negatives = vec![probe_result("neg.wav", 0.0, 0, None)];

        // PASS: zero false matches + share at/above the threshold.
        let verdict = resurfacing_verdict(
            &good_positives,
            &good_negatives,
            MIN_POSITIVE_MATCHED_SPEECH_SHARE,
        );
        assert!(verdict.pass);
        assert_eq!(verdict.false_match_count_total, 0);
        assert!((verdict.min_positive_matched_speech_share - 0.8).abs() < 1e-9);
        assert!(!verdict.reasons.is_empty());

        // FAIL: a negative control false-matched an enrolled profile.
        let negatives = vec![probe_result("neg.wav", 0.0, 1, None)];
        let verdict = resurfacing_verdict(
            &good_positives,
            &negatives,
            MIN_POSITIVE_MATCHED_SPEECH_SHARE,
        );
        assert!(!verdict.pass);
        assert_eq!(verdict.false_match_count_total, 1);
        assert!(
            verdict
                .reasons
                .iter()
                .any(|reason| reason.contains("false-matched"))
        );

        // FAIL: the positive probe matched too little speech.
        let positives = vec![probe_result("pos.wav", 0.6, 1, None)];
        let verdict = resurfacing_verdict(
            &positives,
            &good_negatives,
            MIN_POSITIVE_MATCHED_SPEECH_SHARE,
        );
        assert!(!verdict.pass);
        assert!(
            verdict
                .reasons
                .iter()
                .any(|reason| reason.contains("below"))
        );

        // FAIL: an unverifiable pass (diarization error) fails the verdict.
        let positives = vec![probe_result("pos.wav", 0.0, 0, Some("diarization failed"))];
        let verdict = resurfacing_verdict(
            &positives,
            &good_negatives,
            MIN_POSITIVE_MATCHED_SPEECH_SHARE,
        );
        assert!(!verdict.pass);
        assert!(
            verdict
                .reasons
                .iter()
                .any(|reason| reason.contains("could not be verified"))
        );
        assert!((verdict.min_positive_matched_speech_share - 0.0).abs() < 1e-9);
    }

    #[test]
    fn render_resurfacing_markdown_covers_all_tables_and_the_verdict() {
        let positives = vec![probe_result("pos.wav", 0.8, 1, None)];
        let negatives = vec![probe_result("neg.wav", 0.0, 0, None)];
        let markdown =
            render_resurfacing_markdown(&resurfacing_report_fixture(positives, negatives));
        assert!(markdown.contains("## Verdict: PASS"));
        assert!(markdown.contains("## Enrolled profiles"));
        assert!(markdown.contains("enroll-cluster-0"));
        assert!(markdown.contains("Enrolled 1"));
        assert!(markdown.contains("## Positive probes"));
        assert!(markdown.contains("pos.wav"));
        assert!(markdown.contains("## Negative controls"));
        assert!(markdown.contains("neg.wav"));
        // The short enroll cluster renders as never-enrolled, never-matched.
        assert!(markdown.contains("never enrolled, never matched): 1"));

        // A failing verdict renders FAIL honestly, with the violation visible.
        let bad_negatives = vec![probe_result("neg.wav", 0.0, 1, None)];
        let markdown = render_resurfacing_markdown(&resurfacing_report_fixture(
            vec![probe_result("pos.wav", 0.8, 1, None)],
            bad_negatives,
        ));
        assert!(markdown.contains("## Verdict: FAIL"));
        assert!(markdown.contains("false-matched"));
        assert!(markdown.contains("1 false match(es)"));
    }
}
