//! Unit tests for `mod.rs` — extracted verbatim
//! (Tier 3 split; `use super::*` resolves against the parent module).

use super::*;
use crate::test_support::unique_temp_dir;

#[test]
fn step_progress_tracks_labels_counters_and_cancel() {
    const STEPS: &[&str] = &["fetch", "install"];
    let step = StepProgress::new("Test engine", STEPS, "Test cancelled");
    let progress = step.progress();
    assert_eq!(step.len(), 2);
    assert_eq!(progress.fraction(), 0.0);
    assert_eq!(step.label(0), "Test engine (fetch)");
    assert_eq!(step.label(1), "Test engine (install)");
    progress.total_bytes.store(99, Ordering::Relaxed);
    step.reset_total(&progress);
    assert_eq!(progress.total_bytes.load(Ordering::Relaxed), 2);
    assert!(step.cancelled(&progress).is_ok());
    progress.cancel();
    assert_eq!(step.cancelled(&progress), Err("Test cancelled".to_owned()));
}

#[test]
fn report_step_updates_live_download_label() {
    const STEPS: &[&str] = &["fetch", "install"];
    let step = StepProgress::new("Test engine", STEPS, "Test cancelled");
    let supervisor = AiSupervisor::new();
    let progress = step.progress();
    {
        let mut st = supervisor.inner.lock().unwrap();
        st.download = Some(("initial".to_owned(), progress.clone()));
    }
    supervisor.report_step(&step, &progress, 1);
    assert_eq!(progress.downloaded_bytes.load(Ordering::Relaxed), 1);
    assert_eq!(
        supervisor.live_download_progress(),
        Some(("Test engine (install)".to_owned(), 0.5))
    );
}

fn hw(total_ram_mb: u64, available_ram_mb: u64, free_vram_mb: u64) -> SystemHardware {
    SystemHardware {
        total_ram_mb,
        available_ram_mb,
        gpus: if free_vram_mb > 0 {
            vec![crate::platform::hardware::GpuInfo {
                name: "Test GPU".to_owned(),
                vendor: "NVIDIA".to_owned(),
                total_vram_mb: free_vram_mb + 4_000,
                free_vram_mb,
                integrated: false,
            }]
        } else {
            Vec::new()
        },
    }
}

#[test]
fn effective_reasoning_forces_off_for_lite_and_follows_setting_otherwise() {
    assert!(!effective_reasoning(ModelPreset::Lite, true));
    assert!(!effective_reasoning(ModelPreset::Lite, false));
    assert!(effective_reasoning(ModelPreset::Balanced, true));
    assert!(!effective_reasoning(ModelPreset::Balanced, false));
    assert!(effective_reasoning(ModelPreset::Quality, true));
    assert!(effective_reasoning(ModelPreset::Custom, true));

    let on = llama_server_args_with_reasoning(
        Path::new("/models/qwen2b.gguf"),
        None,
        18080,
        99,
        4096,
        true,
    );
    assert!(on.windows(2).any(|w| w == ["--reasoning", "auto"]));
    assert!(on.windows(2).any(|w| w == ["--reasoning-effort", "low"]));
    assert!(on.windows(2).any(|w| w == ["--reasoning-budget", "192"]));

    let off = llama_server_args_with_reasoning(
        Path::new("/models/lite.gguf"),
        None,
        18080,
        0,
        4096,
        false,
    );
    assert!(off.windows(2).any(|w| w == ["--reasoning", "off"]));
    assert!(!off.iter().any(|a| a == "--reasoning-budget"));
}

#[test]
fn resolve_ngl_pins_explicit_targets() {
    let roomy = hw(32_000, 20_000, 12_000);
    assert_eq!(resolve_ngl(ComputeTarget::CpuRam, &roomy), 0);
    let busy = hw(32_000, 20_000, 200);
    assert_eq!(resolve_ngl(ComputeTarget::GpuVram, &busy), 99);
}

#[test]
fn resolve_ngl_auto_follows_live_vram() {
    // Plenty of live free VRAM: full offload.
    assert_eq!(
        resolve_ngl(ComputeTarget::Auto, &hw(16_000, 10_000, 12_000)),
        99
    );
    // Discrete GPU present but VRAM busy: CPU fallback (0), not 99.
    assert_eq!(
        resolve_ngl(ComputeTarget::Auto, &hw(16_000, 10_000, 200)),
        0
    );
    // No GPU at all: CPU inference.
    assert_eq!(resolve_ngl(ComputeTarget::Auto, &hw(16_000, 10_000, 0)), 0);
}

#[test]
fn llama_server_args_are_exact() {
    let args = llama_server_args(
        Path::new("/models/gemma.gguf"),
        Some(Path::new("/models/mmproj.gguf")),
        18_080,
        99,
        8192,
    );
    assert_eq!(
        args,
        [
            "-m",
            "/models/gemma.gguf",
            "--mmproj",
            "/models/mmproj.gguf",
            "--host",
            "127.0.0.1",
            "--port",
            "18080",
            "-ngl",
            "99",
            "--ctx-size",
            "8192",
        ]
    );
    let no_mmproj = llama_server_args(Path::new("/models/lite.gguf"), None, 8081, 0, 4096);
    assert!(!no_mmproj.iter().any(|arg| arg == "--mmproj"));
    assert_eq!(no_mmproj.len(), 10);
}

#[test]
fn whisper_server_args_toggle_gpu_flag() {
    let cpu = whisper_server_args(Path::new("/models/whisper.bin"), 18_178, false);
    assert_eq!(
        cpu,
        [
            "-m",
            "/models/whisper.bin",
            "--host",
            "127.0.0.1",
            "--port",
            "18178",
            "--no-gpu",
        ]
    );
    let gpu = whisper_server_args(Path::new("/models/whisper.bin"), 18_178, true);
    assert!(!gpu.iter().any(|arg| arg == "--no-gpu"));
}

#[test]
fn resolve_whisper_cli_model_resolves_the_preset_bin_path() {
    // Managed mode hands whisper-cli the full .bin file, not a bare name.
    let models_dir = Path::new("/home/tester/.local/share/essencia/models");
    for preset in [
        ModelPreset::Lite,
        ModelPreset::Balanced,
        ModelPreset::Quality,
    ] {
        let expected = artifacts_for_preset(preset)
            .into_iter()
            .find(|artifact| artifact.kind == ArtifactKind::Whisper)
            .expect("curated presets bundle a Whisper artifact")
            .filename;
        let resolved =
            resolve_whisper_cli_model(preset, models_dir).expect("preset model path resolves");
        assert_eq!(resolved, models_dir.join(expected).display().to_string());
        assert!(
            resolved.ends_with(".bin"),
            "{preset:?} artifact must be a .bin file"
        );
    }
    assert_eq!(
        resolve_whisper_cli_model(ModelPreset::Custom, models_dir),
        None
    );
}

#[test]
fn port_from_base_url_parses_or_defaults() {
    assert_eq!(
        port_from_base_url("http://127.0.0.1:18080/v1", 18_080),
        18_080
    );
    assert_eq!(port_from_base_url("http://127.0.0.1:9090/v1", 18_080), 9090);
    assert_eq!(port_from_base_url("http://localhost/v1", 18_080), 18_080);
    assert_eq!(port_from_base_url("http://127.0.0.1/v1", 18_178), 18_178);
}

#[test]
fn runtime_mode_ids_round_trip() {
    assert_eq!(AiRuntimeMode::Managed.id(), "managed");
    assert_eq!(AiRuntimeMode::External.id(), "external");
    assert_eq!(AiRuntimeMode::from_id("external"), AiRuntimeMode::External);
    assert_eq!(AiRuntimeMode::from_id("??"), AiRuntimeMode::Managed);
    assert_eq!(AiRuntimeMode::Managed.label(), "Managed");
    assert_eq!(AiRuntimeMode::External.label(), "External");
}

#[test]
fn managed_config_defaults_to_managed_balanced_auto() {
    let cfg = ManagedAiConfig::default();
    assert_eq!(cfg.mode, AiRuntimeMode::Managed);
    assert_eq!(cfg.preset, ModelPreset::Balanced);
    assert_eq!(cfg.compute_target, ComputeTarget::Auto);
    assert!(!cfg.keep_warm);
    assert!(
        !cfg.reasoning,
        "reasoning is opt-in (default off) on desktop"
    );
    assert_eq!(cfg.custom_llama_bin, None);
    assert_eq!(cfg.custom_whisper_bin, None);
}

#[test]
fn idle_unload_timeout_is_two_minutes() {
    assert_eq!(IDLE_UNLOAD_TIMEOUT, Duration::from_secs(120));
}

#[test]
fn gpu_summary_is_honest_when_empty() {
    assert_eq!(gpu_summary(&hw(8_000, 4_000, 0)), "no GPU detected");
    let one = gpu_summary(&hw(8_000, 4_000, 1_500));
    assert!(one.contains("Test GPU"));
    assert!(one.contains("1500 MB free"));
}

#[test]
fn supervisor_starts_idle_and_cancels_without_download() {
    let supervisor = AiSupervisor::new();
    let (llm, whisper) = supervisor.engine_states();
    assert_eq!(llm, EngineRunState::Idle);
    assert_eq!(whisper, EngineRunState::Idle);
    assert!(supervisor.live_download_progress().is_none());
    supervisor.cancel_download(); // must be a silent no-op
    assert!(supervisor.live_download_progress().is_none());
}

#[test]
fn supervisor_is_clone_send_sync() {
    fn assert_send_sync<T: Send + Sync + Clone>() {}
    assert_send_sync::<AiSupervisor>();
}

#[tokio::test]
async fn stop_all_without_children_is_safe() {
    let supervisor = AiSupervisor::new();
    supervisor.stop_all().await;
    let (llm, whisper) = supervisor.engine_states();
    assert_eq!(llm, EngineRunState::Idle);
    assert_eq!(whisper, EngineRunState::Idle);
}

/// C5 fail-fast: a managed engine child that dies immediately (e.g. a
/// missing `libcudart.so.13`) must surface its exit status and stderr
/// tail instead of waiting out the health timeout. The health probes
/// point at a closed port so the test never reaches the network.
#[tokio::test]
#[cfg(unix)] // spawns /bin/sh as the fake engine; no POSIX shell on Windows
async fn wait_engine_ready_reports_early_exit_with_stderr() {
    let config = AiConfig {
        llm_base_url: "http://127.0.0.1:1".to_owned(),
        whisper_base_url: "http://127.0.0.1:1".to_owned(),
        ..AiConfig::default()
    };
    let (mut child, tail) = spawn_engine(
        Path::new("/bin/sh"),
        &[
            "-c".to_owned(),
            "echo 'libcudart.so.13: cannot open shared object file' >&2; exit 127".to_owned(),
        ],
    )
    .expect("spawn fake engine");
    let result = wait_engine_ready(&config, true, &mut child, &tail, "llama-server").await;
    match result {
        EngineWait::Exited(message) => {
            assert!(message.contains("llama-server exited"), "{message}");
            assert!(message.contains("libcudart.so.13"), "{message}");
        }
        other => panic!("expected Exited, got {other:?}"),
    }
}

#[test]
fn custom_text_only_resolves_model_and_omits_mmproj() {
    let dir = unique_temp_dir("custom-text");
    let model = dir.join("my-model.gguf");
    std::fs::write(&model, b"gguf").expect("write fake gguf");
    let cfg = ManagedAiConfig {
        preset: ModelPreset::Custom,
        custom_llm_model: Some(model.display().to_string()),
        ..ManagedAiConfig::default()
    };
    let (llm, mmproj) = resolve_custom_llm_paths(&cfg).expect("text-only custom resolves");
    assert_eq!(llm, model);
    assert_eq!(mmproj, None);
    assert!(custom_llm_ready(&cfg));
    let args = llama_server_args(
        &llm,
        mmproj.as_deref(),
        DEFAULT_LLM_PORT,
        0,
        DEFAULT_CTX_SIZE,
    );
    assert_eq!(args[0], "-m");
    assert_eq!(args[1], model.display().to_string());
    assert!(
        !args.iter().any(|arg| arg == "--mmproj"),
        "text-only models must launch without --mmproj"
    );
    std::fs::remove_dir_all(&dir).expect("clean temp dir");
}

#[test]
fn custom_vision_passes_mmproj() {
    let dir = unique_temp_dir("custom-vision");
    let model = dir.join("vision.gguf");
    let mmproj = dir.join("mmproj.gguf");
    std::fs::write(&model, b"gguf").expect("write model");
    std::fs::write(&mmproj, b"mmproj").expect("write mmproj");
    let cfg = ManagedAiConfig {
        preset: ModelPreset::Custom,
        custom_llm_model: Some(model.display().to_string()),
        custom_mmproj_model: Some(mmproj.display().to_string()),
        ..ManagedAiConfig::default()
    };
    let (llm, resolved) = resolve_custom_llm_paths(&cfg).expect("vision custom resolves");
    assert_eq!(llm, model);
    assert_eq!(resolved, Some(mmproj.clone()));
    assert!(custom_llm_ready(&cfg));
    let args = llama_server_args(
        &llm,
        resolved.as_deref(),
        DEFAULT_LLM_PORT,
        0,
        DEFAULT_CTX_SIZE,
    );
    let index = args
        .iter()
        .position(|arg| arg == "--mmproj")
        .expect("vision models must pass --mmproj");
    assert_eq!(args[index + 1], mmproj.display().to_string());
    assert!(args.iter().any(|arg| arg == "--no-mmproj-offload"));
    std::fs::remove_dir_all(&dir).expect("clean temp dir");
}

#[test]
fn custom_missing_or_blank_paths_report_actionable_errors() {
    let dir = unique_temp_dir("custom-missing");
    let model = dir.join("present.gguf");
    std::fs::write(&model, b"gguf").expect("write model");
    let missing = dir.join("gone.gguf");

    let blank = ManagedAiConfig {
        preset: ModelPreset::Custom,
        ..ManagedAiConfig::default()
    };
    let err = resolve_custom_llm_paths(&blank).expect_err("blank path must not resolve");
    assert!(err.contains("needs an LLM model path"), "{err}");
    assert!(!custom_llm_ready(&blank));

    let absent = ManagedAiConfig {
        preset: ModelPreset::Custom,
        custom_llm_model: Some(missing.display().to_string()),
        ..ManagedAiConfig::default()
    };
    let err = resolve_custom_llm_paths(&absent).expect_err("absent model must not resolve");
    assert!(err.contains("not found on disk"), "{err}");
    assert!(err.contains(&missing.display().to_string()), "{err}");

    let bad_mmproj = ManagedAiConfig {
        preset: ModelPreset::Custom,
        custom_llm_model: Some(model.display().to_string()),
        custom_mmproj_model: Some(missing.display().to_string()),
        ..ManagedAiConfig::default()
    };
    let err = resolve_custom_llm_paths(&bad_mmproj).expect_err("absent mmproj must not resolve");
    assert!(err.contains("vision projector"), "{err}");
    assert!(!custom_llm_ready(&bad_mmproj));

    // A blank-but-set projector alongside a valid model stays text-only.
    let text_only = ManagedAiConfig {
        custom_mmproj_model: Some("   ".to_owned()),
        ..bad_mmproj
    };
    let (_, mmproj) = resolve_custom_llm_paths(&text_only).expect("blank mmproj is text-only");
    assert_eq!(mmproj, None);
    assert!(custom_llm_ready(&text_only));
    std::fs::remove_dir_all(&dir).expect("clean temp dir");
}

#[test]
fn custom_whisper_blank_skips_absent_errors_present_resolves() {
    let dir = unique_temp_dir("custom-whisper");
    let model = dir.join("ggml-model.bin");
    std::fs::write(&model, b"ggml").expect("write fake ggml bin");
    let missing = dir.join("gone.bin");

    // Unset and blank-but-set paths both resolve to `None`: Custom
    // runs without STT and engine startup is skipped, not errored.
    let unset = ManagedAiConfig {
        preset: ModelPreset::Custom,
        ..ManagedAiConfig::default()
    };
    assert_eq!(resolve_custom_whisper_path(&unset), Ok(None));
    let blank = ManagedAiConfig {
        custom_whisper_model: Some("   ".to_owned()),
        ..unset.clone()
    };
    assert_eq!(resolve_custom_whisper_path(&blank), Ok(None));

    let absent = ManagedAiConfig {
        custom_whisper_model: Some(missing.display().to_string()),
        ..unset.clone()
    };
    let err = resolve_custom_whisper_path(&absent).expect_err("absent .bin must not resolve");
    assert!(err.contains("Custom STT model not found on disk"), "{err}");
    assert!(err.contains(&missing.display().to_string()), "{err}");
    assert!(err.contains("Settings -> Local Models"), "{err}");

    let present = ManagedAiConfig {
        custom_whisper_model: Some(model.display().to_string()),
        ..unset
    };
    assert_eq!(resolve_custom_whisper_path(&present), Ok(Some(model)));
    std::fs::remove_dir_all(&dir).expect("clean temp dir");
}

#[test]
fn custom_whisper_server_args_pass_user_bin() {
    let dir = unique_temp_dir("custom-whisper-args");
    let model = dir.join("distil-whisper.bin");
    std::fs::write(&model, b"ggml").expect("write fake ggml bin");
    let cfg = ManagedAiConfig {
        preset: ModelPreset::Custom,
        custom_whisper_model: Some(model.display().to_string()),
        ..ManagedAiConfig::default()
    };
    let resolved = resolve_custom_whisper_path(&cfg)
        .expect("present custom STT resolves")
        .expect("configured path yields a path");
    let args = whisper_server_args(&resolved, DEFAULT_WHISPER_PORT, false);
    assert_eq!(args[0], "-m");
    assert_eq!(args[1], model.display().to_string());
    assert!(args.iter().any(|arg| arg == "--host"));
    assert!(args.iter().any(|arg| arg == "--port"));
    assert!(args.iter().any(|arg| arg == "--no-gpu"));
    std::fs::remove_dir_all(&dir).expect("clean temp dir");
}

#[test]
fn whisper_cli_model_resolution_covers_custom_and_curated() {
    let dir = unique_temp_dir("whisper-cli-resolve");
    let models_dir = dir.join("models");
    std::fs::create_dir_all(&models_dir).expect("create models dir");
    let model = models_dir.join("my-whisper.bin");
    std::fs::write(&model, b"ggml").expect("write fake ggml bin");

    // Custom with a configured `.bin` hands whisper-cli the full path.
    let custom = ManagedAiConfig {
        preset: ModelPreset::Custom,
        custom_whisper_model: Some(model.display().to_string()),
        ..ManagedAiConfig::default()
    };
    assert_eq!(
        resolve_whisper_cli_model_for(&custom, &models_dir),
        Ok(Some(model.display().to_string()))
    );

    // Custom with a missing `.bin` surfaces the actionable error.
    let broken = ManagedAiConfig {
        custom_whisper_model: Some(dir.join("gone.bin").display().to_string()),
        ..custom.clone()
    };
    let err = resolve_whisper_cli_model_for(&broken, &models_dir).expect_err("missing file errors");
    assert!(err.contains("Custom STT model not found on disk"), "{err}");

    // Custom without STT resolves to `None` (no `-m` forwarded).
    let no_stt = ManagedAiConfig {
        custom_whisper_model: None,
        ..custom.clone()
    };
    assert_eq!(
        resolve_whisper_cli_model_for(&no_stt, &models_dir),
        Ok(None)
    );

    // Curated presets keep resolving their bundled artifact under the
    // managed models dir.
    let curated = ManagedAiConfig {
        preset: ModelPreset::Balanced,
        ..ManagedAiConfig::default()
    };
    let expected = artifacts_for_preset(ModelPreset::Balanced)
        .into_iter()
        .find(|artifact| artifact.kind == ArtifactKind::Whisper)
        .expect("Balanced bundles a Whisper artifact");
    assert_eq!(
        resolve_whisper_cli_model_for(&curated, &models_dir),
        Ok(Some(
            models_dir.join(expected.filename).display().to_string()
        ))
    );
    std::fs::remove_dir_all(&dir).expect("clean temp dir");
}

#[test]
fn is_gpu_oom_error_detects_vulkan_and_kv_cache_oom_stderr() {
    let vulkan_stderr = "\
0.00.424.223 W common_fit_params: failed to fit params to free device memory: n_gpu_layers already set by user to 99, abort
ggml_vulkan: vk::Device::allocateMemory: ErrorOutOfDeviceMemory
0.00.731.216 E llama_init_from_model: failed to initialize the context: failed to allocate buffer for kv cache";
    assert!(is_gpu_oom_error(vulkan_stderr));
    assert!(is_gpu_oom_error(
        "failed to allocate CUDA0 buffer of size 100"
    ));
    assert!(!is_gpu_oom_error(
        "error loading model: file not found '/tmp/missing.gguf'"
    ));
}

#[test]
fn idle_watcher_action_exits_on_stop_and_keep_warm_and_holds_for_in_flight() {
    // Engines stopped (`last_used` cleared) or warmth enabled: exit.
    assert_eq!(
        watcher_action(None, false, 0, IDLE_UNLOAD_TIMEOUT),
        WatcherAction::Exit
    );
    assert_eq!(
        watcher_action(Some(Duration::from_secs(300)), true, 0, IDLE_UNLOAD_TIMEOUT),
        WatcherAction::Exit
    );
    // Mid-inference must never be killed, even past the idle timeout.
    assert_eq!(
        watcher_action(
            Some(Duration::from_secs(300)),
            false,
            1,
            IDLE_UNLOAD_TIMEOUT
        ),
        WatcherAction::Continue
    );
    // Expire only once the idle window elapsed with nothing in flight.
    assert_eq!(
        watcher_action(Some(IDLE_UNLOAD_TIMEOUT), false, 0, IDLE_UNLOAD_TIMEOUT),
        WatcherAction::Expire
    );
    assert_eq!(
        watcher_action(Some(Duration::from_secs(60)), false, 0, IDLE_UNLOAD_TIMEOUT),
        WatcherAction::Continue
    );
}

#[test]
fn in_flight_guard_counts_requests_and_rearms_the_idle_timer() {
    let supervisor = AiSupervisor::new();
    assert_eq!(supervisor.in_flight_requests(), 0);
    let first = supervisor.begin_inference();
    let second = supervisor.begin_inference();
    assert_eq!(supervisor.in_flight_requests(), 2);
    {
        let st = supervisor.inner.lock().unwrap();
        assert!(
            st.last_used.is_some(),
            "in-flight request touches last_used"
        );
    }
    drop(first);
    assert_eq!(supervisor.in_flight_requests(), 1);
    drop(second);
    assert_eq!(supervisor.in_flight_requests(), 0);
}

#[test]
fn idle_watcher_slot_is_claimed_only_once() {
    let supervisor = AiSupervisor::new();
    assert!(
        supervisor.claim_watcher_slot().is_some(),
        "first spawn claims the slot"
    );
    assert!(
        supervisor.claim_watcher_slot().is_none(),
        "a second capture must not spawn a duplicate watcher"
    );
    {
        let mut st = supervisor.inner.lock().unwrap();
        st.idle_watcher_running = false; // the watcher releases the slot on exit
    }
    assert!(
        supervisor.claim_watcher_slot().is_some(),
        "the slot is reusable once the watcher exits"
    );
}

#[tokio::test]
async fn download_slot_rejects_concurrent_calls_and_releases_on_exit() {
    let supervisor = AiSupervisor::new();
    let slot = supervisor
        .try_claim_download_slot()
        .expect("first download claims the slot");
    assert!(
        supervisor.try_claim_download_slot().is_none(),
        "a concurrent download_preset must be rejected"
    );
    drop(slot);
    assert!(
        supervisor.try_claim_download_slot().is_some(),
        "the slot is released when the download returns"
    );
}

fn sample_engine_config() -> RunningEngineConfig {
    RunningEngineConfig {
        preset: ModelPreset::Balanced,
        llm_model: PathBuf::from("/models/Qwen3.5-2B-Q4_K_M.gguf"),
        mmproj: Some(PathBuf::from("/models/mmproj-Qwen3.5-2B-F16.gguf")),
        compute_target: ComputeTarget::Auto,
        reasoning: true,
        llama_bin: PathBuf::from("/bin/llama-server"),
    }
}

#[test]
fn running_engine_config_fingerprint_detects_config_changes() {
    let base = sample_engine_config();
    assert_eq!(base, base.clone());
    assert_ne!(
        base,
        RunningEngineConfig {
            preset: ModelPreset::Quality,
            ..base.clone()
        }
    );
    assert_ne!(
        base,
        RunningEngineConfig {
            llm_model: PathBuf::from("/models/Qwen3.5-4B-Q4_K_M.gguf"),
            ..base.clone()
        }
    );
    assert_ne!(
        base,
        RunningEngineConfig {
            mmproj: None,
            ..base.clone()
        }
    );
    assert_ne!(
        base,
        RunningEngineConfig {
            compute_target: ComputeTarget::CpuRam,
            ..base.clone()
        }
    );
    assert_ne!(
        base,
        RunningEngineConfig {
            reasoning: false,
            ..base.clone()
        }
    );
    assert_ne!(
        base.clone(),
        RunningEngineConfig {
            llama_bin: PathBuf::from("/opt/custom/llama-server"),
            ..base
        }
    );
}

#[tokio::test]
#[cfg(unix)] // spawns /bin/sh as the fake engine; no POSIX shell on Windows
async fn warm_llm_survives_while_child_lives_and_fingerprint_matches() {
    let supervisor = AiSupervisor::new();
    let desired = sample_engine_config();
    assert!(
        !supervisor.llm_needs_restart(&desired),
        "an idle supervisor never restarts"
    );

    let child = tokio::process::Command::new("/bin/sh")
        .args(["-c", "sleep 5"])
        .spawn()
        .expect("spawn live fake engine");
    {
        let mut st = supervisor.inner.lock().unwrap();
        st.llm_state = EngineRunState::Running {
            label: "fake".to_owned(),
            ngl: 0,
        };
        st.llm_config = Some(desired.clone());
        st.llm_child = Some(child);
    }
    assert!(
        !supervisor.llm_needs_restart(&desired),
        "a live child with the matching fingerprint stays warm"
    );
    let changed = RunningEngineConfig {
        compute_target: ComputeTarget::CpuRam,
        ..desired.clone()
    };
    assert!(
        supervisor.llm_needs_restart(&changed),
        "a config change must restart the warm engine"
    );
    supervisor.stop_llm().await;
}

#[tokio::test]
#[cfg(unix)] // spawns /bin/sh as the fake engine; no POSIX shell on Windows
async fn warm_llm_restarts_once_its_child_has_exited() {
    let supervisor = AiSupervisor::new();
    let desired = sample_engine_config();
    let child = tokio::process::Command::new("/bin/sh")
        .args(["-c", "exit 0"])
        .spawn()
        .expect("spawn exiting fake engine");
    {
        let mut st = supervisor.inner.lock().unwrap();
        st.llm_state = EngineRunState::Running {
            label: "fake".to_owned(),
            ngl: 0,
        };
        st.llm_config = Some(desired.clone());
        st.llm_child = Some(child);
    }
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert!(
        supervisor.llm_needs_restart(&desired),
        "a dead child must restart even with the same fingerprint"
    );
    supervisor.stop_llm().await;
}

#[test]
fn delete_plan_sweeps_retired_quality_file_and_curated_artifacts() {
    let dir = unique_temp_dir("delete-plan");
    std::fs::write(dir.join("Qwen3.5-2B-Q4_K_M.gguf"), b"fake").expect("write q4");
    std::fs::write(dir.join("mmproj-Qwen3.5-2B-F16.gguf"), b"fake").expect("write mmproj");
    std::fs::write(dir.join("ggml-small-q5_1.bin"), b"fake").expect("write whisper small");
    std::fs::write(dir.join("Qwen3.5-4B-Q4_K_M.gguf"), b"fake").expect("write 4b");
    std::fs::write(dir.join("mmproj-Qwen3.5-4B-F16.gguf"), b"fake").expect("write 4b mmproj");
    std::fs::write(dir.join("ggml-large-v3-turbo-q8_0.bin"), b"fake").expect("write whisper turbo");
    std::fs::write(dir.join(LEGACY_QUALITY_LLM_FILENAME), b"legacy").expect("write legacy q8");

    // Standard (2B) and Quality (4B) no longer share an mmproj: every
    // Balanced artifact is swept even with Quality installed.
    let plan = delete_plan(ModelPreset::Balanced, &dir);
    assert!(plan.contains(&dir.join("Qwen3.5-2B-Q4_K_M.gguf")));
    assert!(plan.contains(&dir.join("mmproj-Qwen3.5-2B-F16.gguf")));
    assert!(plan.contains(&dir.join("ggml-small-q5_1.bin")));

    // Quality deletion takes its own 4B artifacts plus the retired 2B-Q8_0.
    let plan = delete_plan(ModelPreset::Quality, &dir);
    assert!(plan.contains(&dir.join("Qwen3.5-4B-Q4_K_M.gguf")));
    assert!(plan.contains(&dir.join("mmproj-Qwen3.5-4B-F16.gguf")));
    assert!(plan.contains(&dir.join("ggml-large-v3-turbo-q8_0.bin")));
    assert!(plan.contains(&dir.join(LEGACY_QUALITY_LLM_FILENAME)));

    // Lite deletion also sweeps the retired legacy Q4_K_M file.
    std::fs::write(dir.join("Qwen3.5-0.8B-Q6_K.gguf"), b"fake").expect("write q6");
    std::fs::write(dir.join("mmproj-Qwen3.5-0.8B-F16.gguf"), b"fake").expect("write 0.8b mmproj");
    std::fs::write(dir.join("ggml-base-q5_1.bin"), b"fake").expect("write whisper base");
    std::fs::write(dir.join(LEGACY_LITE_LLM_FILENAME), b"legacy").expect("write legacy");
    let plan = delete_plan(ModelPreset::Lite, &dir);
    assert!(plan.contains(&dir.join(LEGACY_LITE_LLM_FILENAME)));
    assert!(plan.contains(&dir.join("Qwen3.5-0.8B-Q6_K.gguf")));
    assert!(plan.contains(&dir.join("mmproj-Qwen3.5-0.8B-F16.gguf")));

    std::fs::remove_dir_all(&dir).expect("clean temp dir");
}

fn sample_whisper_config() -> RunningWhisperConfig {
    RunningWhisperConfig {
        whisper_bin: PathBuf::from("/usr/local/bin/whisper-server"),
        model: PathBuf::from("/models/ggml-small-q5_1.bin"),
        port: DEFAULT_WHISPER_PORT,
        use_gpu: false,
    }
}

#[test]
fn running_whisper_config_fingerprint_detects_config_changes() {
    let base = sample_whisper_config();
    assert_eq!(base, base.clone());
    assert_ne!(
        base,
        RunningWhisperConfig {
            whisper_bin: PathBuf::from("/opt/custom/whisper-server"),
            ..base.clone()
        },
        "a custom whisper binary must restart the engine"
    );
    assert_ne!(
        base,
        RunningWhisperConfig {
            model: PathBuf::from("/models/ggml-large-v3-turbo-q8_0.bin"),
            ..base.clone()
        },
        "a different STT model must restart the engine"
    );
    assert_ne!(
        base,
        RunningWhisperConfig {
            port: DEFAULT_WHISPER_PORT + 1,
            ..base.clone()
        },
        "a different port must restart the engine"
    );
    assert_ne!(
        base.clone(),
        RunningWhisperConfig {
            use_gpu: true,
            ..base
        },
        "a GPU/CPU flip must restart the engine"
    );
}

#[tokio::test]
#[cfg(unix)] // spawns /bin/sh as the fake engine; no POSIX shell on Windows
async fn warm_whisper_survives_while_child_lives_and_fingerprint_matches() {
    let supervisor = AiSupervisor::new();
    let desired = sample_whisper_config();
    assert!(
        !supervisor.whisper_needs_restart(&desired),
        "an idle supervisor never restarts whisper"
    );

    let child = tokio::process::Command::new("/bin/sh")
        .args(["-c", "sleep 5"])
        .spawn()
        .expect("spawn live fake whisper-server");
    {
        let mut st = supervisor.inner.lock().unwrap();
        st.whisper_state = EngineRunState::Running {
            label: "fake".to_owned(),
            ngl: 0,
        };
        st.whisper_config = Some(desired.clone());
        st.whisper_child = Some(child);
    }
    assert!(
        !supervisor.whisper_needs_restart(&desired),
        "a live child with the matching fingerprint stays warm"
    );
    assert!(
        supervisor.whisper_needs_restart(&RunningWhisperConfig {
            use_gpu: true,
            ..desired.clone()
        }),
        "a whisper config change must restart the warm engine"
    );
    supervisor.stop_whisper().await;
    assert!(
        supervisor.inner.lock().unwrap().whisper_config.is_none(),
        "tearing whisper down clears its stored fingerprint, like stop_llm"
    );
}

#[tokio::test]
#[cfg(unix)] // spawns /bin/sh as the fake engine; no POSIX shell on Windows
async fn warm_whisper_restarts_once_its_child_has_exited() {
    let supervisor = AiSupervisor::new();
    let desired = sample_whisper_config();
    let child = tokio::process::Command::new("/bin/sh")
        .args(["-c", "exit 0"])
        .spawn()
        .expect("spawn exiting fake whisper-server");
    {
        let mut st = supervisor.inner.lock().unwrap();
        st.whisper_state = EngineRunState::Running {
            label: "fake".to_owned(),
            ngl: 0,
        };
        st.whisper_config = Some(desired.clone());
        st.whisper_child = Some(child);
    }
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert!(
        supervisor.whisper_needs_restart(&desired),
        "a dead whisper child must restart even with the same fingerprint"
    );
    supervisor.stop_whisper().await;
}

#[tokio::test]
async fn keep_warm_enabled_never_unloads_warm_engines_on_a_tick() {
    let supervisor = AiSupervisor::new();
    {
        let mut st = supervisor.inner.lock().unwrap();
        st.llm_state = EngineRunState::Running {
            label: "fake".to_owned(),
            ngl: 0,
        };
        st.last_used = Some(Instant::now());
        st.idle_unload_timeout = Duration::from_millis(0);
    }
    supervisor.spawn_idle_watcher();
    let wake = Arc::clone(&supervisor.inner.lock().unwrap().watcher_wake);

    supervisor.set_keep_warm(true);
    wake.notify_one();

    tokio::time::sleep(Duration::from_millis(200)).await;
    let st = supervisor.inner.lock().unwrap();
    assert!(!st.idle_watcher_running, "warmth releases the watcher slot");
    assert!(
        matches!(st.llm_state, EngineRunState::Running { .. }),
        "an enabled keep_warm toggle must never unload the engines"
    );
}

#[tokio::test]
async fn enabling_keep_warm_stops_a_ticking_watcher_without_waiting_for_a_capture() {
    let supervisor = AiSupervisor::new();
    {
        let mut st = supervisor.inner.lock().unwrap();
        st.llm_state = EngineRunState::Running {
            label: "fake".to_owned(),
            ngl: 0,
        };
        st.keep_warm = false;
        st.last_used = Some(Instant::now());
    }
    supervisor.spawn_idle_watcher();
    assert!(
        supervisor.inner.lock().unwrap().idle_watcher_running,
        "the idle watcher is ticking before the toggle"
    );

    supervisor.set_keep_warm(true);

    let started = Instant::now();
    while supervisor.inner.lock().unwrap().idle_watcher_running {
        assert!(
            started.elapsed() < IDLE_WATCHER_TICK / 2,
            "toggling keep_warm on must stop the running watcher at once, \
                 not only when the next capture mirrors the flag"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let st = supervisor.inner.lock().unwrap();
    assert!(st.keep_warm, "the live flag mirrors the settings toggle");
    assert!(
        matches!(st.llm_state, EngineRunState::Running { .. }),
        "the stopped watcher must leave the warm engine loaded"
    );
}

#[tokio::test]
async fn stop_all_wakes_the_idle_watcher_instead_of_parking_it_for_a_tick() {
    let supervisor = AiSupervisor::new();
    {
        let mut st = supervisor.inner.lock().unwrap();
        st.llm_state = EngineRunState::Running {
            label: "fake".to_owned(),
            ngl: 0,
        };
        st.keep_warm = false;
        st.last_used = Some(Instant::now());
        // Far-off idle window: only an explicit wake can end this tick.
        st.idle_unload_timeout = Duration::from_secs(3_600);
    }
    supervisor.spawn_idle_watcher();
    assert!(
        supervisor.inner.lock().unwrap().idle_watcher_running,
        "the idle watcher is ticking before stop_all"
    );

    supervisor.stop_all().await;

    let started = Instant::now();
    while supervisor.inner.lock().unwrap().idle_watcher_running {
        assert!(
            started.elapsed() < IDLE_WATCHER_TICK / 2,
            "stop_all must wake the sleeping watcher at once instead of \
                 leaving it parked until the next {IDLE_WATCHER_TICK:?} tick"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let st = supervisor.inner.lock().unwrap();
    assert!(
        st.last_used.is_none(),
        "stop_all clears the idle timestamp the watcher reads"
    );
    assert!(
        matches!(st.llm_state, EngineRunState::Idle),
        "stop_all leaves every engine Idle"
    );
}

#[tokio::test]
async fn disabling_keep_warm_rearms_the_idle_watcher_for_warm_engines() {
    let supervisor = AiSupervisor::new();
    {
        let mut st = supervisor.inner.lock().unwrap();
        st.llm_state = EngineRunState::Running {
            label: "fake".to_owned(),
            ngl: 0,
        };
        st.keep_warm = true;
        st.last_used = Some(Instant::now());
    }
    supervisor.set_keep_warm(false);
    assert!(
        supervisor.inner.lock().unwrap().idle_watcher_running,
        "un-warming a live engine needs a watcher again, without a capture"
    );
}

#[tokio::test]
async fn disabling_keep_warm_without_warm_engines_starts_no_watcher() {
    let supervisor = AiSupervisor::new();
    supervisor.set_keep_warm(false);
    let st = supervisor.inner.lock().unwrap();
    assert!(!st.keep_warm);
    assert!(
        !st.idle_watcher_running,
        "nothing is loaded, so there is nothing to unload: no watcher"
    );
}

/// Holding the state lock across `watcher_action` and child extraction
/// guarantees `begin_inference()` and watcher expiry never interleave into
/// a torn state (`Running` with `None` children): an active `InFlightGuard`
/// postpones expiry and keeps the live child running, while once dropped,
/// expiry transitions states to `Idle` in the exact lock step that takes
/// the child out for reaping.
#[tokio::test]
#[cfg(unix)] // spawns /bin/sh as the fake engine; no POSIX shell on Windows
async fn idle_watcher_holds_lock_across_expiry_decision_and_child_extraction() {
    let supervisor = AiSupervisor::new();
    let child = tokio::process::Command::new("/bin/sh")
        .args(["-c", "trap '' TERM; sleep 0.5"])
        .spawn()
        .expect("spawn fake engine");
    {
        let mut st = supervisor.inner.lock().unwrap();
        st.llm_state = EngineRunState::Running {
            label: "fake".to_owned(),
            ngl: 0,
        };
        st.whisper_state = EngineRunState::Running {
            label: "fake".to_owned(),
            ngl: 0,
        };
        st.llm_config = Some(sample_engine_config());
        st.llm_child = Some(child);
        st.last_used = Some(Instant::now());
        st.idle_unload_timeout = Duration::ZERO;
    }

    let guard = supervisor.begin_inference();
    supervisor.spawn_idle_watcher();
    let wake = Arc::clone(&supervisor.inner.lock().unwrap().watcher_wake);
    wake.notify_one();
    tokio::time::sleep(Duration::from_millis(40)).await;

    {
        let st = supervisor.inner.lock().unwrap();
        assert_eq!(st.in_flight_requests, 1);
        assert!(st.idle_watcher_running);
        assert!(matches!(st.llm_state, EngineRunState::Running { .. }));
        assert!(st.llm_child.is_some());
    }

    drop(guard);
    wake.notify_one();
    let started = Instant::now();
    while supervisor.inner.lock().unwrap().idle_watcher_running {
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "watcher must expire and release slot once idle and no longer in flight"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    let st = supervisor.inner.lock().unwrap();
    assert_eq!(st.llm_state, EngineRunState::Idle);
    assert_eq!(st.whisper_state, EngineRunState::Idle);
    assert!(st.last_used.is_none());
    assert!(st.llm_child.is_none());
    assert!(st.llm_config.is_none());
    assert!(st.whisper_config.is_none());
}

#[test]
fn resolve_diarization_paths_prefers_custom_and_falls_back_per_slot() {
    let dir = unique_temp_dir("diarization-resolve");
    let models_dir = dir.join("models");
    std::fs::create_dir_all(&models_dir).expect("create models dir");
    let (builtin_seg, builtin_emb) = diarization_model_paths(&models_dir);

    let built_in_cfg = ManagedAiConfig::default();
    assert_eq!(
        resolve_diarization_model_paths(&built_in_cfg, &models_dir),
        Ok(None),
        "BuiltIn without downloaded models resolves to None"
    );
    std::fs::write(&builtin_seg, b"seg").expect("write builtin seg");
    assert_eq!(
        resolve_diarization_model_paths(&built_in_cfg, &models_dir),
        Ok(None),
        "BuiltIn requires the full pair"
    );
    std::fs::write(&builtin_emb, b"emb").expect("write builtin emb");
    assert_eq!(
        resolve_diarization_model_paths(&built_in_cfg, &models_dir),
        Ok(Some((builtin_seg.clone(), builtin_emb.clone())))
    );

    let custom_seg = dir.join("my-seg.onnx");
    let custom_emb = dir.join("my-emb.onnx");
    std::fs::write(&custom_seg, b"custom-seg").expect("write custom seg");
    std::fs::write(&custom_emb, b"custom-emb").expect("write custom emb");
    let mut custom_cfg = ManagedAiConfig {
        custom_diarization_mode: DiarizationModelMode::Custom,
        custom_diarization_seg_model: Some(custom_seg.display().to_string()),
        custom_diarization_emb_model: None,
        ..ManagedAiConfig::default()
    };
    // Custom seg + built-in emb fallback.
    assert_eq!(
        resolve_diarization_model_paths(&custom_cfg, &models_dir),
        Ok(Some((custom_seg.clone(), builtin_emb.clone())))
    );
    custom_cfg.custom_diarization_emb_model = Some(custom_emb.display().to_string());
    assert_eq!(
        resolve_diarization_model_paths(&custom_cfg, &models_dir),
        Ok(Some((custom_seg.clone(), custom_emb.clone())))
    );
    // Configured wrong extension is an honest error, never a silent fallback.
    let bad = dir.join("bad.bin");
    std::fs::write(&bad, b"bad").expect("write bad");
    let bad_cfg = ManagedAiConfig {
        custom_diarization_seg_model: Some(bad.display().to_string()),
        ..custom_cfg.clone()
    };
    let err = resolve_diarization_model_paths(&bad_cfg, &models_dir)
        .expect_err("non-onnx custom configuration must fail");
    assert!(err.contains(".onnx"), "{err}");
    // Missing custom path is an error too.
    let missing_cfg = ManagedAiConfig {
        custom_diarization_emb_model: Some(dir.join("gone.onnx").display().to_string()),
        ..custom_cfg
    };
    let err = resolve_diarization_model_paths(&missing_cfg, &models_dir)
        .expect_err("missing custom model must fail");
    assert!(err.contains("not found on disk"), "{err}");
    std::fs::remove_dir_all(&dir).expect("clean temp dir");
}
