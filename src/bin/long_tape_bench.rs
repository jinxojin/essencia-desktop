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

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use essencia::integrations::ai::AiConfig;
use essencia::integrations::ai::catalog::{diarization_model_paths, discover_binaries};
use essencia::integrations::ai::diarization::{
    DIARIZATION_CLUSTER_THRESHOLD, DIARIZATION_MIN_DURATION_ON, DIARIZATION_SAMPLE_RATE,
    decode_wav_16k_mono, diarize_wav_with_options,
};
use essencia::integrations::ai::whisper::{check_whisper_health, transcribe_wav_chunked_timed};
use essencia::platform::{default_bin_dir, default_models_dir};
use essencia::services::ai::{
    CapturePipelineInput, CapturePipelineOutput, TapeBenchExtraction, run_meeting_map_reduce_bench,
};
use essencia::services::ai_supervisor::whisper_server_args;
use essencia::services::datetime::now_local;
use essencia_core::diarization::{
    DEFAULT_VOICE_MATCH_THRESHOLD, EMBEDDING_DIM, UNASSIGNED_CLUSTER_ID,
    align_transcript_with_turns, format_attributed_transcript, match_clusters_to_profiles,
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

Exit codes: 0 all fixtures passed, 1 at least one fixture failed,
2 setup/CLI failure (suite did not run).";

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
    let out_dir = args.out.clone();
    let exit_code = match run(args).await {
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
    };
    std::process::exit(exit_code);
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
}
