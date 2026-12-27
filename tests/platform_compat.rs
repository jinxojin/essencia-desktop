//! Cross-platform compatibility suite for the Linux / macOS / Windows CI
//! matrix (`ubuntu-latest`, `windows-latest`, `macos-14` in
//! `.github/workflows/ci.yml`, which runs plain `cargo test` on all three).
//!
//! Everything here is headless-safe: no display server, no audio device, no
//! clipboard access, no network, and no privileged helper is ever spawned.
//! The contracts are asserted in three shapes:
//! 1. pure cross-OS helpers that take the target OS / executable suffix as an
//!    argument, so all three platform layouts are exercised on every runner;
//! 2. host smoke checks gated with `#[cfg(target_os = ...)]` for the OS that
//!    is actually running;
//! 3. static portability guardrails over `src/` (ungated Unix/Linux-only
//!    usage) and `Cargo.toml` (Linux-only dependencies stay target-gated).

use std::path::{Path, PathBuf};

use essencia::integrations::ai::catalog::{
    ModelPreset, discover_binaries, upstream_runtime_release_urls, with_exe_suffix,
};
use essencia::integrations::lan_firewall::{
    LanFirewallKind, apply_lan_firewall, build_firewall_argv, build_pkexec_argv, detect_kind,
    format_command_preview, format_ipv4, interpret_pkexec_output, is_rfc1918, masked_network_cidr,
    parse_ip_addr_output, parse_ipv4_strict, probe_lan_firewall, shell_quote_arg,
    validate_lan_cidr,
};
use essencia::platform::audio::{
    TARGET_SAMPLE_RATE, downmix_to_mono, duration_ms, fraction_for_frame, read_wav_pcm16,
    resample_linear, write_wav,
};
use essencia::platform::clipboard::{
    CLIPBOARD_PROBE_CHAR_CAP, normalize_clipboard_text, png_signature_ok, wl_paste_image_args,
    wl_paste_text_args,
};
use essencia::platform::global_hotkeys::{
    APP_TRIGGER_BIN, DesktopSession, GlobalHotkeyCapability, compositor_snippet,
    default_global_shortcuts, detect_desktop_session, detect_desktop_session_live, key_code,
    native_hotkey, resolve_compositor_config_path, resolve_trigger_binary, tier_plan,
};
use essencia::platform::ipc::{
    IPC_SOCKET_FILENAME, TriggerCommand, default_ipc_socket_path, resolve_ipc_socket_path,
    send_trigger, windows_pipe_name,
};
use essencia::platform::notifications::notification_command;
use essencia::platform::screenshot::{
    ScreenshotBackend, backend_command, backend_plan, screenshot_uri_to_path,
};
use essencia::platform::{
    APP_DATA_DIR_NAME, DEFAULT_DB_FILENAME, LEGACY_APP_DATA_DIR_NAME, LEGACY_DB_FILENAME,
    MEDIA_DIR_NAME, PlatformTarget, default_bin_dir, default_blobs_dir, default_data_dir,
    default_db_path, default_exports_dir, default_media_dir, default_models_dir,
    migrate_legacy_data_dir_at, rename_legacy_db_files, resolve_data_dir,
};
use essencia::services::ai_supervisor::{
    LLAMA_INSTALL_BINARIES, ReleaseAsset, extract_archive_command, find_extracted_binary,
    install_llama_from_extract_for_suffix, install_whisper_from_build_for_suffix,
    is_shared_library_name, preset_needs_llama_install, select_llama_release_asset,
    select_llama_release_asset_for_target,
};

/// Unique temp directory per test tag (parallel-safe, removed at the end).
fn temp_dir(tag: &str) -> PathBuf {
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.subsec_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "essencia-compat-{tag}-{}-{unique}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn write_file(dir: &Path, name: &str) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, b"compat-fixture").expect("write fixture file");
    path
}

fn make_executable(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
            .expect("make fixture executable");
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
}

// ---------------------------------------------------------------------------
// 1. Managed AI: executable suffix + shared libraries + installer (all OSes)
// ---------------------------------------------------------------------------

#[test]
fn exe_suffix_helper_agrees_with_the_host_platform_constant() {
    // The pure helper must mirror `std::env::consts::EXE_SUFFIX` for the host,
    // while the injected values cover the other two platforms on every runner.
    assert_eq!(with_exe_suffix("llama-server", ""), "llama-server");
    assert_eq!(with_exe_suffix("llama-server", ".exe"), "llama-server.exe");
    assert_eq!(
        with_exe_suffix("whisper-server", std::env::consts::EXE_SUFFIX),
        format!("whisper-server{}", std::env::consts::EXE_SUFFIX)
    );
    // Already-qualified names are never doubled, on any platform.
    assert_eq!(
        with_exe_suffix(&format!("essencia{}", std::env::consts::EXE_SUFFIX), ""),
        format!("essencia{}", std::env::consts::EXE_SUFFIX)
    );
    assert_eq!(
        with_exe_suffix("llama-server.exe", ".exe"),
        "llama-server.exe"
    );
}

#[test]
fn shared_library_names_cover_linux_macos_and_windows() {
    // Linux: plain and versioned `.so`.
    assert!(is_shared_library_name("libggml.so"));
    assert!(is_shared_library_name("libggml-base.so.0.0.0"));
    assert!(is_shared_library_name("libcudart.so.13"));
    // Windows: `.dll` in any casing.
    assert!(is_shared_library_name("ggml.dll"));
    assert!(is_shared_library_name("libggml-base.dll"));
    assert!(is_shared_library_name("GGML.CPU.DLL"));
    assert!(is_shared_library_name("libomp140.x86_64.dll"));
    // macOS: plain and versioned `.dylib`.
    assert!(is_shared_library_name("libggml.dylib"));
    assert!(is_shared_library_name("libggml-base.0.0.0.dylib"));
    assert!(is_shared_library_name("libggml-base.dylib.1"));
    // Not libraries: engine binaries and archive extras.
    assert!(!is_shared_library_name("llama-server"));
    assert!(!is_shared_library_name("llama-server.exe"));
    assert!(!is_shared_library_name("libggml.h"));
    assert!(!is_shared_library_name("README.md"));
    assert!(!is_shared_library_name("libggml.so.exe"));
    assert!(!is_shared_library_name("libggml.so.txt"));
}

/// Builds one fake extracted release tree per platform layout and installs it
/// with the matching injected executable suffix — the same three archives the
/// 1-click installer would download on Linux, macOS, and Windows.
#[test]
fn llama_installer_installs_all_three_platform_extract_layouts() {
    let root = temp_dir("llama-layouts");

    // Linux: `llama_<build>/bin/` with extension-less binary + `.so` siblings.
    let linux_bin = root.join("linux").join("llama_b9999").join("bin");
    std::fs::create_dir_all(&linux_bin).expect("create linux bin dir");
    write_file(&linux_bin, "llama-server");
    write_file(&linux_bin, "libggml.so");
    write_file(&linux_bin, "libggml-base.so.0.0.0");
    write_file(&linux_bin, "README.md");
    let linux_dest = root.join("linux-dest");
    std::fs::create_dir_all(&linux_dest).expect("create linux dest");
    let installed = install_llama_from_extract_for_suffix(&root.join("linux"), &linux_dest, "")
        .expect("install linux extract");
    assert_eq!(installed, linux_dest.join("llama-server"));
    assert!(linux_dest.join("libggml.so").is_file());
    assert!(linux_dest.join("libggml-base.so.0.0.0").is_file());
    assert!(!linux_dest.join("README.md").exists());

    // macOS: extension-less binary + `.dylib` siblings.
    let mac_bin = root.join("macos").join("llama_b9999").join("bin");
    std::fs::create_dir_all(&mac_bin).expect("create macos bin dir");
    write_file(&mac_bin, "llama-server");
    write_file(&mac_bin, "libggml.dylib");
    write_file(&mac_bin, "libggml-base.0.0.0.dylib");
    write_file(&mac_bin, "LICENSE");
    let mac_dest = root.join("macos-dest");
    std::fs::create_dir_all(&mac_dest).expect("create macos dest");
    let installed = install_llama_from_extract_for_suffix(&root.join("macos"), &mac_dest, "")
        .expect("install macos extract");
    assert_eq!(installed, mac_dest.join("llama-server"));
    assert!(mac_dest.join("libggml.dylib").is_file());
    assert!(mac_dest.join("libggml-base.0.0.0.dylib").is_file());
    assert!(!mac_dest.join("LICENSE").exists());

    // Windows: flat `bin/` with `.exe` entry point + `.dll` siblings; other
    // executables and docs must stay behind.
    let win_bin = root.join("windows").join("llama_b9999").join("bin");
    std::fs::create_dir_all(&win_bin).expect("create windows bin dir");
    write_file(&win_bin, "llama-server.exe");
    write_file(&win_bin, "ggml.dll");
    write_file(&win_bin, "libggml-base.dll");
    write_file(&win_bin, "llama-bench.exe");
    write_file(&win_bin, "README.md");
    let win_dest = root.join("windows-dest");
    std::fs::create_dir_all(&win_dest).expect("create windows dest");
    let installed = install_llama_from_extract_for_suffix(&root.join("windows"), &win_dest, ".exe")
        .expect("install windows extract");
    assert_eq!(installed, win_dest.join("llama-server.exe"));
    assert!(win_dest.join("ggml.dll").is_file());
    assert!(win_dest.join("libggml-base.dll").is_file());
    assert!(!win_dest.join("llama-bench.exe").exists());
    assert!(!win_dest.join("README.md").exists());
    assert!(!win_dest.join("llama-server").exists());

    // A Linux-style tree installed with a Windows suffix still resolves
    // through the bare-name fallback (and the library filter still applies).
    let fallback_dest = root.join("fallback-dest");
    std::fs::create_dir_all(&fallback_dest).expect("create fallback dest");
    assert_eq!(
        install_llama_from_extract_for_suffix(&root.join("linux"), &fallback_dest, ".exe"),
        Ok(fallback_dest.join("llama-server"))
    );

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn llama_installer_reports_platform_specific_missing_binary_errors() {
    let root = temp_dir("llama-missing");
    let dest = root.join("dest");
    std::fs::create_dir_all(&dest).expect("create dest");
    assert_eq!(LLAMA_INSTALL_BINARIES, ["llama-server"]);

    let unix_err = install_llama_from_extract_for_suffix(&root, &dest, "")
        .expect_err("empty extract tree must fail");
    assert!(unix_err.contains("did not contain a llama-server"));
    let win_err = install_llama_from_extract_for_suffix(&root, &dest, ".exe")
        .expect_err("empty extract tree must fail");
    assert!(win_err.contains("llama-server.exe"));

    // Nested lookup finds the binary wherever the archive nested it.
    let nested = root.join("llama_b9999").join("bin");
    std::fs::create_dir_all(&nested).expect("create nested bin dir");
    let exe = write_file(&nested, "llama-server.exe");
    assert_eq!(find_extracted_binary(&root, "llama-server.exe"), Some(exe));
    assert!(find_extracted_binary(&root, "llama-bench").is_none());

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn engine_discovery_resolves_platform_suffixed_binaries() {
    let dir = temp_dir("engine-discovery");
    let exe = write_file(
        &dir,
        &format!("llama-server{}", std::env::consts::EXE_SUFFIX),
    );
    make_executable(&exe);

    // Exact custom path wins on every OS; a custom path typed without the
    // platform extension resolves to the suffixed file (Windows) or itself
    // (Unix), so both assertions hold on all three runners.
    assert_eq!(
        discover_binaries(&dir, Some(&exe.display().to_string()), None).llama_server,
        Some(exe.clone())
    );
    assert_eq!(
        discover_binaries(
            &dir,
            Some(&dir.join("llama-server").display().to_string()),
            None,
        )
        .llama_server,
        Some(exe)
    );
    // Missing custom paths are never reported as installed engines.
    let missing = discover_binaries(&dir, None, Some("nonexistent/whisper-server"));
    assert_eq!(missing.whisper_server, None);
    assert_eq!(missing.whisper_cli, None);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn upstream_release_descriptors_cover_linux_macos_and_windows() {
    let linux = upstream_runtime_release_urls("linux", "x86_64");
    assert_eq!(linux.len(), 2);
    assert_eq!(linux[0].repo, "ggml-org/llama.cpp");
    assert_eq!(linux[1].repo, "ggml-org/whisper.cpp");
    assert!(linux[0].asset_pattern.contains("ubuntu"));
    assert!(linux[1].asset_pattern.contains("linux"));

    let mac = upstream_runtime_release_urls("macos", "aarch64");
    assert!(mac[0].asset_pattern.contains("macos"));
    assert!(mac[0].asset_pattern.contains("arm64"));
    assert!(mac[1].asset_pattern.contains("macos"));
    assert!(mac[1].asset_pattern.contains("arm64"));

    let win = upstream_runtime_release_urls("windows", "x86_64");
    assert!(win[0].asset_pattern.contains("win"));
    assert!(win[1].asset_pattern.contains("win"));

    for source in linux.iter().chain(mac.iter()).chain(win.iter()) {
        assert!(source.latest_api_url.starts_with("https://api.github.com/"));
        assert!(source.releases_url.starts_with("https://github.com/"));
    }
}

#[test]
fn release_asset_selection_and_preset_gate_are_platform_agnostic() {
    let assets = vec![
        ReleaseAsset {
            name: "llama-b9999-bin-ubuntu-x64.tar.gz".to_owned(),
            download_url: "https://example.test/lin-cpu-x64".to_owned(),
        },
        ReleaseAsset {
            name: "llama-b9999-bin-ubuntu-vulkan-x64.tar.gz".to_owned(),
            download_url: "https://example.test/lin-vk-x64".to_owned(),
        },
        ReleaseAsset {
            name: "llama-b9999-bin-macos-arm64.tar.gz".to_owned(),
            download_url: "https://example.test/mac-arm64-tgz".to_owned(),
        },
        ReleaseAsset {
            name: "llama-b9999-bin-macos-arm64.zip".to_owned(),
            download_url: "https://example.test/mac-arm64-zip".to_owned(),
        },
        ReleaseAsset {
            name: "llama-b9999-bin-macos-x64.zip".to_owned(),
            download_url: "https://example.test/mac-x64-zip".to_owned(),
        },
        ReleaseAsset {
            name: "llama-b9999-bin-win-vulkan-x64.zip".to_owned(),
            download_url: "https://example.test/win-vk-x64".to_owned(),
        },
        ReleaseAsset {
            name: "llama-b9999-bin-win-cpu-x64.zip".to_owned(),
            download_url: "https://example.test/win-cpu-x64".to_owned(),
        },
        // Runtime-only CUDA redistributable: the `llama-` prefix requirement
        // must keep it out of every selection.
        ReleaseAsset {
            name: "cudart-llama-bin-win-cpu-x64.zip".to_owned(),
            download_url: "https://example.test/cudart-x64".to_owned(),
        },
    ];
    fn url(asset: Option<&ReleaseAsset>) -> Option<&str> {
        asset.map(|asset| asset.download_url.as_str())
    }
    // Linux mapping is unchanged on any host (asserted through the
    // target-aware selector, not the host wrapper).
    assert_eq!(
        url(select_llama_release_asset_for_target(
            &assets, "linux", true, "x86_64"
        )),
        Some("https://example.test/lin-vk-x64")
    );
    assert_eq!(
        url(select_llama_release_asset_for_target(
            &assets, "linux", false, "x86_64"
        )),
        Some("https://example.test/lin-cpu-x64")
    );
    // macOS prefers the `.tar.gz` and falls back to `.zip` for both
    // Apple Silicon and Intel.
    assert_eq!(
        url(select_llama_release_asset_for_target(
            &assets, "macos", false, "aarch64"
        )),
        Some("https://example.test/mac-arm64-tgz")
    );
    let zip_only: Vec<ReleaseAsset> = assets
        .iter()
        .filter(|asset| !asset.name.ends_with(".tar.gz"))
        .cloned()
        .collect();
    assert_eq!(
        url(select_llama_release_asset_for_target(
            &zip_only, "macos", false, "aarch64"
        )),
        Some("https://example.test/mac-arm64-zip")
    );
    assert_eq!(
        url(select_llama_release_asset_for_target(
            &zip_only, "macos", false, "x86_64"
        )),
        Some("https://example.test/mac-x64-zip")
    );
    // Windows picks the `.zip` Vulkan/CPU builds; the runtime-only
    // `cudart-*` archive is never selected.
    assert_eq!(
        url(select_llama_release_asset_for_target(
            &assets, "windows", true, "x86_64"
        )),
        Some("https://example.test/win-vk-x64")
    );
    assert_eq!(
        url(select_llama_release_asset_for_target(
            &assets, "windows", false, "x86_64"
        )),
        Some("https://example.test/win-cpu-x64")
    );
    // The host wrapper defers to the target-aware selector.
    assert_eq!(
        select_llama_release_asset(&assets, true, "x86_64"),
        select_llama_release_asset_for_target(&assets, std::env::consts::OS, true, "x86_64")
    );

    // The managed llama.cpp install only runs for presets that bundle an LLM
    // and only while no engine binary was discovered.
    assert!(preset_needs_llama_install(ModelPreset::Balanced, false));
    assert!(!preset_needs_llama_install(ModelPreset::Balanced, true));
    assert!(!preset_needs_llama_install(ModelPreset::Custom, false));
}

#[test]
fn extract_archive_command_covers_all_three_oses() {
    let tgz = Path::new("/tmp/llama-b9999-bin-ubuntu-x64.tar.gz");
    let zip = Path::new("/tmp/llama-b9999-bin-win-vulkan-x64.zip");
    let dir = Path::new("/tmp/llama-extract");
    // `.tar.gz`: `tar -xzf` on every OS (Windows 10+ bsdtar included).
    for os in ["linux", "macos", "windows"] {
        assert_eq!(
            extract_archive_command(tgz, dir, os).expect("tar.gz extract"),
            (
                "tar".to_owned(),
                vec![
                    "-xzf".to_owned(),
                    tgz.display().to_string(),
                    "-C".to_owned(),
                    dir.display().to_string()
                ]
            )
        );
    }
    // `.zip`: bsdtar `tar -xf` on Windows, `unzip -q -d` on Linux/macOS.
    assert_eq!(
        extract_archive_command(zip, dir, "windows").expect("win zip extract"),
        (
            "tar".to_owned(),
            vec![
                "-xf".to_owned(),
                zip.display().to_string(),
                "-C".to_owned(),
                dir.display().to_string()
            ]
        )
    );
    for os in ["linux", "macos"] {
        assert_eq!(
            extract_archive_command(zip, dir, os).expect("unix zip extract"),
            (
                "unzip".to_owned(),
                vec![
                    "-q".to_owned(),
                    zip.display().to_string(),
                    "-d".to_owned(),
                    dir.display().to_string()
                ]
            )
        );
    }
    // Unsupported extension and unknown-OS `.zip` are actionable errors.
    assert!(extract_archive_command(Path::new("/tmp/x.7z"), dir, "linux").is_err());
    assert!(extract_archive_command(Path::new("/tmp/x"), dir, "linux").is_err());
    assert!(extract_archive_command(zip, dir, "freebsd").is_err());
}

#[test]
fn whisper_build_placement_covers_unix_and_msvc_layouts() {
    let root = temp_dir("whisper-placement");

    // Unix Makefiles/Ninja: flat `build/bin/` with extension-less binaries.
    let unix_build = root.join("unix").join("build").join("bin");
    std::fs::create_dir_all(&unix_build).expect("create unix build bin");
    write_file(&unix_build, "whisper-server");
    write_file(&unix_build, "whisper-cli");
    let unix_dest = root.join("unix-dest");
    std::fs::create_dir_all(&unix_dest).expect("create unix dest");
    assert_eq!(
        install_whisper_from_build_for_suffix(&root.join("unix").join("build"), &unix_dest, "")
            .expect("install unix whisper build"),
        2
    );
    assert!(unix_dest.join("whisper-server").is_file());
    assert!(unix_dest.join("whisper-cli").is_file());

    // MSVC: `build/bin/Release/` with `.exe` outputs — found by the
    // recursive suffixed-first search on every runner.
    let win_build = root.join("win").join("build").join("bin").join("Release");
    std::fs::create_dir_all(&win_build).expect("create msvc release bin");
    write_file(&win_build, "whisper-server.exe");
    write_file(&win_build, "whisper-cli.exe");
    let win_dest = root.join("win-dest");
    std::fs::create_dir_all(&win_dest).expect("create win dest");
    assert_eq!(
        install_whisper_from_build_for_suffix(&root.join("win").join("build"), &win_dest, ".exe")
            .expect("install windows whisper build"),
        2
    );
    assert!(win_dest.join("whisper-server.exe").is_file());
    assert!(win_dest.join("whisper-cli.exe").is_file());
    assert!(!win_dest.join("whisper-server").exists());

    // A build tree without either binary is an actionable error.
    let empty = root.join("empty");
    std::fs::create_dir_all(&empty).expect("create empty build dir");
    assert!(install_whisper_from_build_for_suffix(&empty, &win_dest, ".exe").is_err());

    let _ = std::fs::remove_dir_all(&root);
}

// ---------------------------------------------------------------------------
// 2. Platform layer: data dirs, legacy migration, IPC, hotkeys (all OSes)
// ---------------------------------------------------------------------------

#[test]
fn data_dir_resolution_contract_for_all_three_targets() {
    // Linux: XDG first, then `$HOME/.local/share`.
    assert_eq!(
        resolve_data_dir("linux", Some(PathBuf::from("/xdg")), None, None, None),
        PathBuf::from("/xdg").join(APP_DATA_DIR_NAME)
    );
    assert_eq!(
        resolve_data_dir("linux", None, Some(PathBuf::from("/home/user")), None, None),
        PathBuf::from("/home/user")
            .join(".local")
            .join("share")
            .join(APP_DATA_DIR_NAME)
    );
    // macOS: the Application Support tree.
    assert_eq!(
        resolve_data_dir(
            "macos",
            None,
            Some(PathBuf::from("/Users/user")),
            None,
            None
        ),
        PathBuf::from("/Users/user")
            .join("Library")
            .join("Application Support")
            .join(APP_DATA_DIR_NAME)
    );
    // Windows: LOCALAPPDATA, then USERPROFILE/AppData/Local.
    assert_eq!(
        resolve_data_dir(
            "windows",
            None,
            None,
            Some(PathBuf::from("C:/Users/user/AppData/Local")),
            None,
        ),
        PathBuf::from("C:/Users/user/AppData/Local").join(APP_DATA_DIR_NAME)
    );
    assert_eq!(
        resolve_data_dir(
            "windows",
            None,
            None,
            None,
            Some(PathBuf::from("C:/Users/user"))
        ),
        PathBuf::from("C:/Users/user")
            .join("AppData")
            .join("Local")
            .join(APP_DATA_DIR_NAME)
    );
    // Empty environment values are treated as absent, and a target with no
    // usable env falls back to a relative directory instead of panicking.
    assert_eq!(
        resolve_data_dir(
            "linux",
            Some(PathBuf::new()),
            Some(PathBuf::from("/home/user")),
            None,
            None,
        ),
        PathBuf::from("/home/user")
            .join(".local")
            .join("share")
            .join(APP_DATA_DIR_NAME)
    );
    assert_eq!(
        resolve_data_dir("windows", None, None, None, None),
        PathBuf::from(format!("{APP_DATA_DIR_NAME}-data"))
    );
    assert_eq!(
        resolve_data_dir("macos", None, None, None, None),
        PathBuf::from(format!("{APP_DATA_DIR_NAME}-data"))
    );
}

#[test]
fn host_data_directories_are_nested_under_the_app_data_dir() {
    assert!(!PlatformTarget::detect().os.is_empty());
    assert_eq!(PlatformTarget::detect().os, std::env::consts::OS);
    let data = default_data_dir();
    assert!(
        data.ends_with(APP_DATA_DIR_NAME),
        "unexpected host data dir: {}",
        data.display()
    );
    assert_eq!(default_db_path(), data.join(DEFAULT_DB_FILENAME));
    assert_eq!(default_media_dir(), data.join(MEDIA_DIR_NAME));
    assert_eq!(default_blobs_dir(), data.join("blobs"));
    assert_eq!(default_models_dir(), data.join("models"));
    assert_eq!(default_bin_dir(), data.join("bin"));
    assert_eq!(default_exports_dir(), data.join("exports"));
    // Every derived directory stays inside the data dir on every OS.
    for dir in [
        default_media_dir(),
        default_blobs_dir(),
        default_models_dir(),
        default_bin_dir(),
        default_exports_dir(),
    ] {
        assert!(dir.starts_with(&data), "{} escapes {data:?}", dir.display());
    }
}

#[test]
fn legacy_data_dir_migration_works_on_every_os() {
    let root = temp_dir("legacy-migration");
    let new_dir = root.join(APP_DATA_DIR_NAME);
    let legacy_dir = root.join(LEGACY_APP_DATA_DIR_NAME);
    std::fs::create_dir_all(&legacy_dir).expect("create legacy dir");
    for suffix in ["", "-wal", "-shm"] {
        write_file(&legacy_dir, &format!("{LEGACY_DB_FILENAME}{suffix}"));
    }

    assert!(migrate_legacy_data_dir_at(&new_dir).expect("migrate legacy data"));
    assert!(new_dir.is_dir());
    assert!(!legacy_dir.exists());
    for suffix in ["", "-wal", "-shm"] {
        assert!(
            new_dir
                .join(format!("{DEFAULT_DB_FILENAME}{suffix}"))
                .is_file(),
            "legacy sidecar {suffix} was not renamed"
        );
        assert!(
            !new_dir
                .join(format!("{LEGACY_DB_FILENAME}{suffix}"))
                .exists()
        );
    }
    // Idempotent: never clobbers an existing live data directory.
    assert!(!migrate_legacy_data_dir_at(&new_dir).expect("second migrate"));
    // A missing legacy directory is a no-op, and renaming without files is OK.
    let empty = root.join("empty-target");
    assert!(!migrate_legacy_data_dir_at(&empty).expect("migrate missing legacy"));
    rename_legacy_db_files(&empty).expect("rename missing legacy files");

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn ipc_socket_path_contract_on_every_os() {
    let data = PathBuf::from("data-dir");
    assert_eq!(
        resolve_ipc_socket_path(Some(PathBuf::from("/run/user/1000")), data.clone()),
        PathBuf::from("/run/user/1000").join(IPC_SOCKET_FILENAME)
    );
    // Empty or absent runtime dirs fall back to the OS data directory, which
    // is also the macOS/Windows location (no Unix socket is used there).
    assert_eq!(
        resolve_ipc_socket_path(Some(PathBuf::new()), data.clone()),
        data.join(IPC_SOCKET_FILENAME)
    );
    assert_eq!(
        resolve_ipc_socket_path(None, data.clone()),
        data.join(IPC_SOCKET_FILENAME)
    );
    assert_eq!(
        default_ipc_socket_path().file_name(),
        Some(std::ffi::OsStr::new(IPC_SOCKET_FILENAME))
    );
    // Windows derives a deterministic named pipe per socket path so parallel
    // tests never collide with a live instance.
    let pipe_a = windows_pipe_name(Path::new("/tmp/essencia-a/essencia.sock"));
    let pipe_b = windows_pipe_name(Path::new("/tmp/essencia-b/essencia.sock"));
    assert!(pipe_a.starts_with(r"\\.\pipe\essencia-"), "{pipe_a}");
    assert_eq!(
        pipe_a,
        windows_pipe_name(Path::new("/tmp/essencia-a/essencia.sock"))
    );
    assert_ne!(pipe_a, pipe_b);
}

#[test]
fn notification_commands_cover_all_three_desktop_oses() {
    let (lin_prog, lin_args, lin_env) =
        notification_command("linux", "Title", "Body").expect("linux notification");
    assert_eq!(lin_prog, "notify-send");
    assert_eq!(lin_args, ["--app-name", "Essencia", "--", "Title", "Body"]);
    assert!(lin_env.is_empty());

    let (mac_prog, mac_args, mac_env) =
        notification_command("macos", "Title", "Body").expect("macos notification");
    assert_eq!(mac_prog, "osascript");
    assert!(mac_args.contains(&"--".to_owned()));
    assert!(mac_args.ends_with(&["Title".to_owned(), "Body".to_owned()]));
    assert!(mac_env.is_empty());

    let (win_prog, win_args, win_env) =
        notification_command("windows", "Title", "Body").expect("windows notification");
    assert_eq!(win_prog, "powershell.exe");
    assert!(win_args.contains(&"-WindowStyle".to_owned()));
    assert!(win_args.contains(&"Hidden".to_owned()));
    assert_eq!(
        win_env,
        vec![
            ("ESSENCIA_NOTIFY_TITLE", "Title".to_owned()),
            ("ESSENCIA_NOTIFY_BODY", "Body".to_owned()),
        ]
    );

    assert!(notification_command("freebsd", "Title", "Body").is_none());
}

#[test]
fn ipc_trigger_without_a_listener_reports_error_on_every_os() {
    // Headless-safe by construction: nothing is listening, so the Unix client
    // fails to connect and the non-Unix stub refuses outright. No process is
    // spawned and no socket file is created.
    let nowhere = temp_dir("ipc-none").join(IPC_SOCKET_FILENAME);
    let err = send_trigger(&nowhere, TriggerCommand::Capture)
        .expect_err("no listener can acknowledge a trigger");
    assert!(err.contains("IPC") || err.contains("socket"), "{err}");
    for cmd in [
        TriggerCommand::Capture,
        TriggerCommand::Voice,
        TriggerCommand::Search,
        TriggerCommand::Focus,
    ] {
        assert_eq!(TriggerCommand::parse_str(cmd.as_wire()), Some(cmd));
    }
    assert_eq!(
        TriggerCommand::parse_str("  VOICE "),
        Some(TriggerCommand::Voice)
    );
    assert_eq!(TriggerCommand::parse_str("nope"), None);
}

#[test]
fn desktop_session_detection_covers_all_three_targets() {
    let none = |_: &str| None;
    assert_eq!(
        detect_desktop_session("windows", &none),
        DesktopSession::Windows
    );
    assert_eq!(
        detect_desktop_session("macos", &none),
        DesktopSession::MacOS
    );
    // The host session must be consistent with the host OS on every runner.
    let live = detect_desktop_session_live();
    match std::env::consts::OS {
        "windows" => assert_eq!(live, DesktopSession::Windows),
        "macos" => assert_eq!(live, DesktopSession::MacOS),
        _ => assert!(
            !matches!(live, DesktopSession::Windows | DesktopSession::MacOS),
            "Linux host reported {live:?}"
        ),
    }
    // Linux Wayland compositors win over generic session variables.
    let niri = |key: &str| (key == "_NIRI_SOCKET").then(|| "/run/niri/1".to_owned());
    assert_eq!(detect_desktop_session("linux", &niri), DesktopSession::Niri);
    let hypr = |key: &str| (key == "HYPRLAND_INSTANCE_SIGNATURE").then(|| "abc".to_owned());
    assert_eq!(
        detect_desktop_session("linux", &hypr),
        DesktopSession::Hyprland
    );
    let sway = |key: &str| (key == "SWAYSOCK").then(|| "/run/sway/1".to_owned());
    assert_eq!(detect_desktop_session("linux", &sway), DesktopSession::Sway);
    let kde = |key: &str| (key == "XDG_CURRENT_DESKTOP").then(|| "KDE".to_owned());
    assert_eq!(detect_desktop_session("linux", &kde), DesktopSession::Kde);
    let gnome = |key: &str| (key == "XDG_CURRENT_DESKTOP").then(|| "ubuntu:GNOME".to_owned());
    assert_eq!(
        detect_desktop_session("linux", &gnome),
        DesktopSession::Gnome
    );
    let wayland = |key: &str| (key == "WAYLAND_DISPLAY").then(|| "wayland-0".to_owned());
    assert_eq!(
        detect_desktop_session("linux", &wayland),
        DesktopSession::WaylandOther
    );
    let x11 = |key: &str| (key == "XDG_SESSION_TYPE").then(|| "x11".to_owned());
    assert_eq!(detect_desktop_session("linux", &x11), DesktopSession::X11);
    assert!(!DesktopSession::Windows.is_wayland());
    assert!(!DesktopSession::MacOS.is_wayland());
    assert!(DesktopSession::Niri.is_wayland());
}

#[test]
fn hotkey_tier_plan_matches_each_platform_family() {
    // Windows/macOS have exactly one tier: native OS hotkeys (no portal,
    // no compositor config).
    for session in [DesktopSession::Windows, DesktopSession::MacOS] {
        assert_eq!(tier_plan(session), vec![GlobalHotkeyCapability::Native]);
    }
    assert_eq!(
        tier_plan(DesktopSession::X11),
        vec![
            GlobalHotkeyCapability::Native,
            GlobalHotkeyCapability::CompositorConfig {
                session: DesktopSession::X11
            },
        ]
    );
    assert_eq!(
        tier_plan(DesktopSession::Niri),
        vec![
            GlobalHotkeyCapability::WaylandPortal,
            GlobalHotkeyCapability::CompositorConfig {
                session: DesktopSession::Niri
            },
        ]
    );
    assert_eq!(GlobalHotkeyCapability::Native.label(), "native");
    assert_eq!(
        GlobalHotkeyCapability::WaylandPortal.label(),
        "wayland-portal"
    );
    assert_eq!(
        GlobalHotkeyCapability::CompositorConfig {
            session: DesktopSession::Gnome
        }
        .label(),
        "compositor-config"
    );
}

#[test]
fn shortcut_specs_and_native_mapping_work_on_every_os() {
    let specs = default_global_shortcuts();
    assert_eq!(specs.len(), 3);
    assert_eq!(specs[0].binding_text(), "Super+Alt+E");
    assert_eq!(specs[1].binding_text(), "Super+Alt+R");
    assert_eq!(specs[2].binding_text(), "Super+Alt+K");
    // Native hotkey mapping is available on Windows/macOS/Linux alike
    // (Tier 1), and unmapped keys degrade to `None` instead of panicking.
    for spec in &specs {
        assert!(native_hotkey(spec).is_some(), "{}", spec.binding_text());
    }
    assert!(key_code('7').is_some());
    assert!(key_code('★').is_none());
    assert!(native_hotkey(&default_global_shortcuts()[0]).is_some());
}

#[test]
fn compositor_snippets_and_config_paths_stay_linux_only() {
    let specs = default_global_shortcuts();
    // The desktop OSes have no compositor configuration to write.
    for session in [
        DesktopSession::Windows,
        DesktopSession::MacOS,
        DesktopSession::X11,
        DesktopSession::Cosmic,
        DesktopSession::WaylandOther,
    ] {
        assert_eq!(compositor_snippet(session, &specs), None);
        assert_eq!(resolve_compositor_config_path(session, None, None), None);
    }
    assert!(compositor_snippet(DesktopSession::Niri, &specs).is_some());
    assert!(compositor_snippet(DesktopSession::Hyprland, &specs).is_some());
    assert!(compositor_snippet(DesktopSession::Sway, &specs).is_some());
    assert_eq!(compositor_snippet(DesktopSession::Gnome, &[]), None);
    let gnome_snippet = compositor_snippet(DesktopSession::Gnome, &specs).unwrap();
    assert!(gnome_snippet.contains("<Super>"));
    let kde_snippet = compositor_snippet(DesktopSession::Kde, &specs).unwrap();
    assert!(kde_snippet.contains("Alt+Super+E"));

    let config = PathBuf::from("/xdg-config");
    assert_eq!(
        resolve_compositor_config_path(DesktopSession::Niri, Some(config.clone()), None),
        Some(config.join("niri").join("config.kdl"))
    );
    assert_eq!(
        resolve_compositor_config_path(DesktopSession::Hyprland, Some(config.clone()), None),
        Some(config.join("hypr").join("hyprland.conf"))
    );
    assert_eq!(
        resolve_compositor_config_path(DesktopSession::Sway, Some(config.clone()), None),
        Some(config.join("sway").join("config"))
    );
    // `$HOME/.config` is the fallback when XDG_CONFIG_HOME is unset/empty.
    let home = PathBuf::from("/home/user");
    assert_eq!(
        resolve_compositor_config_path(DesktopSession::Niri, None, Some(home.clone())),
        Some(home.join(".config").join("niri").join("config.kdl"))
    );
    assert_eq!(
        resolve_compositor_config_path(DesktopSession::Niri, Some(PathBuf::new()), Some(home)),
        Some(
            PathBuf::from("/home/user")
                .join(".config")
                .join("niri")
                .join("config.kdl")
        )
    );
}

#[test]
fn trigger_binary_resolution_is_executable_suffix_aware() {
    // A directory on PATH containing `essencia` (`.exe` on Windows) yields the
    // bare command name; otherwise the running binary path is used when its
    // filename matches the expected name.
    let dir = temp_dir("trigger-bin");
    write_file(
        &dir,
        &format!("{APP_TRIGGER_BIN}{}", std::env::consts::EXE_SUFFIX),
    );
    let path_env = std::env::join_paths([dir.clone()]).expect("join PATH entries");
    assert_eq!(
        resolve_trigger_binary(Some(&path_env), None),
        APP_TRIGGER_BIN
    );
    assert_eq!(resolve_trigger_binary(None, None), APP_TRIGGER_BIN);
    assert_eq!(
        resolve_trigger_binary(None, Some(Path::new("/opt/other-name"))),
        APP_TRIGGER_BIN
    );
    let expected = format!("{APP_TRIGGER_BIN}{}", std::env::consts::EXE_SUFFIX);
    assert_eq!(
        resolve_trigger_binary(None, Some(&dir.join(&expected))),
        dir.join(&expected).display().to_string()
    );

    let _ = std::fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------------------
// 3. Capture/media capabilities + LAN firewall rules (all OSes, headless)
// ---------------------------------------------------------------------------

#[test]
fn screenshot_backend_plan_maps_each_os_to_its_backends() {
    // Nothing is spawned here: only the priority plan and argv are asserted.
    let linux = backend_plan("linux", false);
    assert!(linux.contains(&ScreenshotBackend::Grim));
    assert!(linux.contains(&ScreenshotBackend::XdgPortal));
    assert!(linux.contains(&ScreenshotBackend::GnomeScreenshot));
    assert!(!linux.contains(&ScreenshotBackend::Screencapture));
    // With a live Niri socket the compositor backend is tried first.
    assert_eq!(backend_plan("linux", true)[0], ScreenshotBackend::Niri);
    assert_eq!(
        backend_plan("macos", false),
        vec![ScreenshotBackend::Screencapture]
    );
    assert_eq!(
        backend_plan("windows", true),
        vec![ScreenshotBackend::WindowsGdi]
    );
    assert!(backend_plan("freebsd", false).is_empty());
    assert!(
        !backend_plan(std::env::consts::OS, false).is_empty(),
        "host screenshot plan mismatch for {}",
        std::env::consts::OS
    );
}

#[test]
fn screenshot_backend_commands_and_uri_parsing_are_pure() {
    let dest = Path::new("capture.png");
    let (win_prog, win_args) = backend_command(&ScreenshotBackend::WindowsGdi, dest);
    assert_eq!(win_prog, "powershell.exe");
    assert!(win_args.contains(&"-WindowStyle".to_owned()));
    assert!(win_args.contains(&"Hidden".to_owned()));
    assert!(
        win_args
            .iter()
            .any(|arg| arg.contains("$env:ESSENCIA_SCREENSHOT_DEST"))
    );
    assert!(!win_args.iter().any(|arg| arg.contains("capture.png")));
    assert_eq!(
        backend_command(&ScreenshotBackend::Grim, dest),
        ("grim", vec!["capture.png".to_owned()])
    );
    assert_eq!(
        backend_command(&ScreenshotBackend::Screencapture, dest),
        (
            "screencapture",
            vec!["-x".to_owned(), "capture.png".to_owned()]
        )
    );
    // The portal backend talks D-Bus, so it never names a command to spawn.
    assert_eq!(
        backend_command(&ScreenshotBackend::XdgPortal, dest),
        ("xdg-desktop-portal", Vec::new())
    );
    assert_eq!(
        backend_command(&ScreenshotBackend::GnomeScreenshot, dest),
        (
            "gnome-screenshot",
            vec!["-f".to_owned(), "capture.png".to_owned()]
        )
    );
    assert_eq!(
        screenshot_uri_to_path("file:///tmp/shot%20one.png"),
        Some(PathBuf::from("/tmp/shot one.png"))
    );
    // A `file://host/path` URI drops its authority component.
    assert_eq!(
        screenshot_uri_to_path("file://localhost/tmp/shot.png"),
        Some(PathBuf::from("/tmp/shot.png"))
    );
    assert_eq!(
        screenshot_uri_to_path("https://example.test/shot.png"),
        None
    );
    assert_eq!(screenshot_uri_to_path("file:///tmp/%zz.png"), None);
    assert_eq!(
        screenshot_uri_to_path("file:///C:/Users/user/shot.png"),
        Some(PathBuf::from("/C:/Users/user/shot.png"))
    );
}

#[test]
fn clipboard_payload_helpers_need_no_clipboard_access() {
    // Wayland `wl-paste` argument lists are Linux-only call sites, but the
    // pure argument/payload helpers must compile and behave everywhere.
    assert_eq!(wl_paste_text_args(), vec!["--no-newline"]);
    assert_eq!(
        wl_paste_image_args(),
        vec!["--no-newline", "--type", "image/png"]
    );
    assert!(png_signature_ok(&[
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a
    ]));
    assert!(!png_signature_ok(&[0x89, 0x50, 0x4e]));
    assert!(!png_signature_ok(b"not a png"));
    assert_eq!(
        normalize_clipboard_text("  hello  "),
        Some("hello".to_owned())
    );
    assert_eq!(normalize_clipboard_text("   "), None);
    assert_eq!(normalize_clipboard_text(""), None);
    let huge = "ä".repeat(CLIPBOARD_PROBE_CHAR_CAP + 500);
    let capped = normalize_clipboard_text(&huge).expect("capped text");
    assert_eq!(capped.chars().count(), CLIPBOARD_PROBE_CHAR_CAP);
}

#[test]
fn audio_mix_resample_and_wav_helpers_need_no_audio_device() {
    // Pure DSP + file IO only: no `cpal` device is opened, so this is safe in
    // a headless container on all three OSes.
    assert_eq!(
        downmix_to_mono(&[1.0, -1.0, 0.5, 0.25], 2),
        vec![0.0, 0.375]
    );
    assert_eq!(downmix_to_mono(&[1.0, 2.0], 1), vec![1.0, 2.0]);
    let resampled = resample_linear(&[0.0; 48_000], TARGET_SAMPLE_RATE * 3, TARGET_SAMPLE_RATE);
    assert_eq!(resampled.len(), 16_000);
    assert!(resampled.iter().all(|sample| *sample == 0.0));
    assert!(resample_linear(&[], 48_000, TARGET_SAMPLE_RATE).is_empty());
    assert_eq!(
        resample_linear(&[1.0, 2.0], TARGET_SAMPLE_RATE, TARGET_SAMPLE_RATE),
        vec![1.0, 2.0]
    );
    assert_eq!(
        duration_ms(u64::from(TARGET_SAMPLE_RATE), TARGET_SAMPLE_RATE),
        1_000
    );
    assert_eq!(fraction_for_frame(4, 8), 0.5);

    let dir = temp_dir("wav-roundtrip");
    let path = dir.join("clip.wav");
    let samples: Vec<i16> = (0..32).map(|i| i * 64 - 1000).collect();
    write_wav(&path, &samples).expect("write wav");
    let decoded = read_wav_pcm16(&path).expect("read wav");
    assert_eq!(decoded.samples, samples);
    assert_eq!(decoded.channels, 1);
    assert_eq!(decoded.sample_rate, TARGET_SAMPLE_RATE);
    assert!(!path.exists() || path.metadata().expect("wav metadata").len() > 44);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn lan_firewall_rules_are_pure_on_every_os() {
    assert_eq!(parse_ipv4_strict("192.168.1.1"), Some(0xC0A8_0101));
    assert_eq!(parse_ipv4_strict("10.0.0.7"), Some(0x0A00_0007));
    assert_eq!(parse_ipv4_strict("256.1.1.1"), None);
    assert_eq!(parse_ipv4_strict("1.2.3"), None);
    assert_eq!(parse_ipv4_strict("01.2.3.4"), None);
    assert_eq!(parse_ipv4_strict(""), None);
    assert_eq!(format_ipv4(0xC0A8_0101), "192.168.1.1");
    assert!(is_rfc1918(0x0A_00_00_01)); // 10/8
    assert!(is_rfc1918(0xAC_10_00_01)); // 172.16.0.1
    assert!(is_rfc1918(0xAC_11_00_01)); // 172.17.0.1 is inside 172.16/12
    assert!(is_rfc1918(0xC0_A8_01_01)); // 192.168/16
    assert!(!is_rfc1918(0xAC_20_00_01)); // 172.32.0.1 is public
    assert!(!is_rfc1918(0x88_88_88_88)); // 136.136.136.136 is public
    assert_eq!(
        masked_network_cidr(0xC0A8_012A, 24),
        Some("192.168.1.0/24".to_owned())
    );
    assert_eq!(masked_network_cidr(0x88_88_88_88, 24), None);
    assert_eq!(masked_network_cidr(0xC0A8_012A, 31), None);

    assert_eq!(
        validate_lan_cidr("192.168.1.0/24"),
        Ok("192.168.1.0/24".to_owned())
    );
    assert_eq!(validate_lan_cidr("10.0.0.0/8"), Ok("10.0.0.0/8".to_owned()));
    assert!(validate_lan_cidr("192.168.1.1/24").is_err()); // host bits set
    assert!(validate_lan_cidr("8.8.8.8/24").is_err()); // public range
    assert!(validate_lan_cidr("0.0.0.0/0").is_err()); // the whole internet
    assert!(validate_lan_cidr("192.168.1.0").is_err()); // missing prefix

    let sample_ip_output = "\
1: lo    inet 127.0.0.1/8 scope host lo\\       valid_lft forever preferred_lft forever
2: eth0    inet 192.168.1.42/24 brd 192.168.1.255 scope global dynamic eth0\\       valid_lft 300sec
3: wlan0    inet 104.22.3.4/24 scope global wlan0\\       valid_lft forever
4: eth1    inet 172.16.4.9/12 scope global eth1\\       valid_lft forever";
    assert_eq!(
        parse_ip_addr_output(sample_ip_output),
        Some("192.168.1.0/24".to_owned())
    );
    assert_eq!(
        parse_ip_addr_output("1: lo    inet 127.0.0.1/8 scope host lo"),
        None
    );

    assert_eq!(detect_kind(true, true), LanFirewallKind::Ufw);
    assert_eq!(detect_kind(false, true), LanFirewallKind::Firewalld);
    assert_eq!(detect_kind(false, false), LanFirewallKind::Unknown);
    assert!(LanFirewallKind::Ufw.is_supported());
    assert!(!LanFirewallKind::Unknown.is_supported());
    assert_eq!(
        LanFirewallKind::from_id("firewalld"),
        Some(LanFirewallKind::Firewalld)
    );
    assert_eq!(LanFirewallKind::from_id("nftables"), None);

    let cidr = "192.168.1.0/24";
    assert_eq!(
        build_firewall_argv(LanFirewallKind::Ufw, cidr),
        Ok(vec![vec![
            "ufw".to_owned(),
            "allow".to_owned(),
            "proto".to_owned(),
            "udp".to_owned(),
            "from".to_owned(),
            cidr.to_owned(),
            "comment".to_owned(),
            "Essencia LAN sync".to_owned(),
        ]])
    );
    let firewalld = build_firewall_argv(LanFirewallKind::Firewalld, cidr).expect("firewalld argv");
    assert_eq!(firewalld.len(), 2);
    assert_eq!(
        firewalld[1],
        vec!["firewall-cmd".to_owned(), "--reload".to_owned()]
    );
    assert!(firewalld[0][1].starts_with("--permanent"));
    assert!(firewalld[0][2].contains(cidr));
    assert!(firewalld[0][2].contains("value=\"udp\""));
    assert!(build_firewall_argv(LanFirewallKind::Unknown, cidr).is_err());
    assert!(build_firewall_argv(LanFirewallKind::Ufw, "8.8.8.8/24").is_err());

    // The privileged steps are computed (never run) on every OS: direct argv,
    // `pkexec` first, no shell string anywhere.
    let steps = build_pkexec_argv(LanFirewallKind::Ufw, cidr).expect("pkexec argv");
    assert_eq!(steps[0][0], "pkexec");
    assert_eq!(steps[0][1], "ufw");
    assert!(!steps[0].iter().any(|arg| arg.contains("sh -c")));
    assert_eq!(shell_quote_arg("192.168.1.0/24"), "192.168.1.0/24");
    assert_eq!(shell_quote_arg("it's"), "'it'\\''s'");
    assert!(
        format_command_preview(LanFirewallKind::Ufw, cidr)
            .expect("preview")
            .contains("pkexec ufw allow proto udp from 192.168.1.0/24")
    );
    assert!(
        format_command_preview(LanFirewallKind::Firewalld, cidr)
            .expect("preview")
            .contains("firewall-cmd --reload")
    );
    assert!(format_command_preview(LanFirewallKind::Unknown, cidr).is_err());

    assert_eq!(
        interpret_pkexec_output(Some(0), "", ""),
        Ok("Firewall rule applied.".to_owned())
    );
    assert!(
        interpret_pkexec_output(Some(126), "", "")
            .expect_err("a dismissed Polkit prompt is not a success")
            .contains("Polkit authorization was dismissed")
    );
    assert!(
        interpret_pkexec_output(Some(127), "", "not found")
            .expect_err("a missing helper is not a success")
            .contains("exit 127")
    );
    assert!(
        interpret_pkexec_output(None, "", "")
            .expect_err("a killed command is not a success")
            .contains("terminated")
    );
    assert!(
        interpret_pkexec_output(Some(1), "", "denied")
            .expect_err("a failed command is not a success")
            .contains("denied")
    );
}

#[test]
fn lan_firewall_apply_and_probe_are_honest_off_linux() {
    // Nothing privileged is ever spawned by these two calls in this suite:
    // off Linux both refuse up front, and on Linux the CIDR is rejected
    // before any `pkexec` argv is executed.
    let probe = probe_lan_firewall();
    assert_eq!(LanFirewallKind::from_id(probe.kind.id()), Some(probe.kind));
    assert!(!probe.detail.is_empty());
    if std::env::consts::OS == "linux" {
        let err = apply_lan_firewall(LanFirewallKind::Ufw, "0.0.0.0/0")
            .expect_err("a public CIDR must never be opened");
        assert!(err.contains("invalid LAN subnet"), "{err}");
    } else {
        assert!(!probe.kind.is_supported(), "non-Linux probe: {probe:?}");
        assert!(probe.detail.contains("Linux only"), "{}", probe.detail);
        let err = apply_lan_firewall(LanFirewallKind::Ufw, "192.168.1.0/24")
            .expect_err("pkexec/ufw do not exist off Linux");
        assert!(err.contains("can only be applied on Linux"), "{err}");
        assert!(err.contains(std::env::consts::OS), "{err}");
    }
}

// ---------------------------------------------------------------------------
// 4. Static portability guardrails: `src/` + `Cargo.toml`
// ---------------------------------------------------------------------------

fn read_source(rel: &str) -> String {
    std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(rel))
        .unwrap_or_else(|err| panic!("cannot read {rel}: {err}"))
}

fn rust_files_under(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut dirs = vec![dir.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                dirs.push(path);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                found.push(path);
            }
        }
    }
    found.sort();
    found
}

/// Net `(brace, bracket/paren)` delta of one line, ignoring delimiters inside
/// string/char literals so `format!("{name}")` cannot skew the tracking.
fn delimiters(line: &str) -> (i32, i32) {
    let mut braces = 0i32;
    let mut brackets = 0i32;
    let mut in_string = false;
    let mut in_char = false;
    let mut escaped = false;
    for ch in line.chars() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' {
            escaped = true;
            continue;
        }
        if in_string {
            if ch == '"' {
                in_string = false;
            }
            continue;
        }
        if in_char {
            if ch == '\'' {
                in_char = false;
            }
            continue;
        }
        match ch {
            '"' => in_string = true,
            '\'' => in_char = true,
            '{' => braces += 1,
            '}' => braces -= 1,
            '(' | '[' => brackets += 1,
            ')' | ']' => brackets -= 1,
            _ => {}
        }
    }
    (braces, brackets)
}

/// The condition text of a line that is only a `#[cfg(...)]` attribute, or
/// `None` when the line carries code.
fn cfg_condition(line: &str) -> Option<String> {
    let rest = line.trim_start().strip_prefix("#[cfg(")?;
    let end = rest.find(")]")?;
    Some(rest[..end].to_owned())
}

/// `true` when a cfg condition restricts code to Unix/Linux (and is not a
/// `not(...)` fallback that must never contain Unix-only code).
fn is_unix_gate(condition: &str) -> bool {
    let compact = condition.replace(' ', "");
    if compact.contains("not(unix)") || compact.contains("not(target_os=\"linux\")") {
        return false;
    }
    compact.contains("unix") || compact.contains("target_os=\"linux\"")
}

/// Unix/Linux-only constructs that must sit behind a `#[cfg(unix)]` or
/// `#[cfg(target_os = "linux")]` item, block, or match arm.
const UNIX_ONLY_TOKENS: [&str; 2] = ["std::os::unix", "ashpd::"];

/// One active `#[cfg(...)]` scope: the indentation of the attribute line,
/// whether it restricts code to Unix/Linux, and whether the item it applies to
/// has started yet.
struct Gate {
    indent: usize,
    positive: bool,
    item_started: bool,
}

/// `(line, gated?, detail)` for every Unix-only token, with `cfg`-scope
/// tracking: rustfmt keeps a gated item and its body indented deeper than the
/// attribute, so a line at the attribute's own indentation ends that item.
fn unix_token_occurrences(source: &str) -> Vec<(usize, bool, String)> {
    let mut seen: Vec<(usize, bool, String)> = Vec::new();
    let mut gates: Vec<Gate> = Vec::new();
    // Open parens/brackets carry across lines (`fn foo(` / params / `)`), so a
    // line inside such a continuation never ends an attribute scope.
    let mut open_delimiters = 0i32;
    for (index, raw) in source.lines().enumerate() {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with("//") {
            continue;
        }
        let indent = raw.len() - raw.trim_start().len();
        let (braces, brackets) = delimiters(trimmed);
        if open_delimiters <= 0 {
            while gates
                .last()
                .is_some_and(|gate| gate.item_started && indent <= gate.indent)
            {
                gates.pop();
            }
        }
        open_delimiters = (open_delimiters + brackets).max(0);
        if trimmed.starts_with('#') {
            if let Some(condition) = cfg_condition(trimmed) {
                gates.push(Gate {
                    indent,
                    positive: is_unix_gate(&condition),
                    item_started: false,
                });
            }
            continue;
        }
        if let Some(token) = UNIX_ONLY_TOKENS
            .iter()
            .find(|token| trimmed.contains(**token))
        {
            seen.push((
                index + 1,
                gates.iter().any(|gate| gate.positive),
                format!("{token} → {trimmed}"),
            ));
        }
        // Every attribute waiting for its item now sees it on this line.
        let pending = gates.iter().filter(|gate| !gate.item_started).count();
        for gate in gates.iter_mut() {
            gate.item_started = true;
        }
        // A brace-neutral line ending in `;` (`type X = ashpd::…;`,
        // `pub use imp::{…};`) is a complete item: its gate must not leak into
        // the code below it.
        if pending > 0 && braces == 0 && open_delimiters <= 0 && trimmed.ends_with(';') {
            for _ in 0..pending {
                gates.pop();
            }
        }
    }
    seen
}

#[test]
fn unix_and_linux_only_usage_is_always_cfg_gated() {
    let src_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let files = rust_files_under(&src_root);
    assert!(
        files.len() > 20,
        "expected a real src/ tree, found {}",
        files.len()
    );

    let mut ungated: Vec<String> = Vec::new();
    let mut gated_counts = [0usize; UNIX_ONLY_TOKENS.len()];
    for path in &files {
        let source = std::fs::read_to_string(path).unwrap_or_else(|err| {
            panic!("cannot read {}: {err}", path.display());
        });
        for (line, gated, detail) in unix_token_occurrences(&source) {
            if gated {
                for (slot, token) in UNIX_ONLY_TOKENS.iter().enumerate() {
                    if detail.starts_with(token) {
                        gated_counts[slot] += 1;
                    }
                }
            } else {
                let rel = path
                    .strip_prefix(&src_root)
                    .unwrap_or(path)
                    .display()
                    .to_string();
                ungated.push(format!("{rel}:{line}: {detail}"));
            }
        }
    }

    assert!(
        ungated.is_empty(),
        "ungated Unix/Linux-only usage (would break Windows/macOS builds):\n{}",
        ungated.join("\n")
    );
    // The scan must actually see gated Unix-only code, or it proves nothing.
    assert!(
        gated_counts[0] > 0,
        "no gated `std::os::unix` usage found — the guardrail went vacuous"
    );
    assert!(
        gated_counts[1] > 0,
        "no gated `ashpd::` usage found — the guardrail went vacuous"
    );
}

#[test]
fn portability_guardrail_itself_detects_ungated_usage() {
    // The scanner must flag Unix-only code that sits outside a Unix/Linux
    // gate, and must not flag it when the gate is there. Without this
    // self-check the `src/` scan above could silently become vacuous.
    let mixed = "\
use std::os::unix::fs::PermissionsExt;

#[cfg(unix)]
fn gated() {
    use std::os::unix::net::UnixStream;
}
";
    let seen = unix_token_occurrences(mixed);
    assert_eq!(seen.len(), 2, "{seen:?}");
    assert!(!seen[0].1, "a bare import must be reported: {:?}", seen[0]);
    assert!(
        seen[1].1,
        "code inside #[cfg(unix)] must be accepted: {:?}",
        seen[1]
    );

    // `not(unix)` is a fallback, never a gate for Unix-only code.
    let fallback = "\
#[cfg(not(unix))]
mod fallback {
    use std::os::unix::net::UnixStream;
}
";
    assert!(!unix_token_occurrences(fallback)[0].1);

    // Multi-line signatures keep the gate alive through their parameters.
    let signature = "\
#[cfg(target_os = \"linux\")]
async fn start_portal(
    specs: &[String],
) -> Result<String, String> {
    use ashpd::desktop::CreateSessionOptions;
    Ok(String::new())
}
";
    assert!(unix_token_occurrences(signature)[0].1);
    // A sibling match arm after a gated one is not covered by it.
    let arms = "\
    match kind {
        #[cfg(target_os = \"linux\")]
        Kind::Portal(_) => Err(
            \"portal only exists on Linux\".to_owned(),
        ),
        Kind::Other(_) => Err(std::os::unix::fs::PermissionsExt::from_mode(0).to_string()),
    }
";
    assert!(
        !unix_token_occurrences(arms)[0].1,
        "gate leaked into the next arm"
    );
}

#[test]
fn linux_only_crate_dependencies_stay_target_gated() {
    let manifest = read_source("Cargo.toml");
    let mut section = "";
    let mut gated_ashpd = false;
    let mut ungated_linux_crates: Vec<String> = Vec::new();
    for line in manifest.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            section = trimmed;
            continue;
        }
        let linux_scoped = section.contains("cfg(target_os = \"linux\")");
        if !linux_scoped && trimmed.starts_with("ashpd") {
            ungated_linux_crates.push(format!("{section}: {trimmed}"));
        }
        if linux_scoped && trimmed.starts_with("ashpd") {
            gated_ashpd = true;
        }
    }
    assert!(
        ungated_linux_crates.is_empty(),
        "Linux-only crates must not sit in an unscoped dependency section:\n{}",
        ungated_linux_crates.join("\n")
    );
    assert!(
        gated_ashpd,
        "ashpd must be declared under a `[target.'cfg(target_os = \"linux\")'.dependencies]` section"
    );
}

// ---------------------------------------------------------------------------
// 5. Host-OS smoke checks (each compiles only on its own runner)
// ---------------------------------------------------------------------------

#[cfg(target_os = "linux")]
#[test]
fn linux_host_platform_smoke() {
    assert_eq!(std::env::consts::OS, "linux");
    assert_eq!(std::env::consts::EXE_SUFFIX, "");
    assert_eq!(PlatformTarget::detect(), PlatformTarget { os: "linux" });

    // Engine binaries are extension-less here, so `bin_dir` discovery finds
    // the bare name written by the llama.cpp installer.
    let dir = temp_dir("linux-host-bins");
    let exe = write_file(&dir, "llama-server");
    make_executable(&exe);
    assert_eq!(
        discover_binaries(&dir, None, None).llama_server,
        Some(exe.clone())
    );
    let root = temp_dir("linux-host-extract");
    let bin = root.join("llama_b9999").join("bin");
    std::fs::create_dir_all(&bin).expect("create extracted bin dir");
    write_file(&bin, "llama-server");
    write_file(&bin, "libggml-base.so.0.0.0");
    let dest = root.join("dest");
    std::fs::create_dir_all(&dest).expect("create dest dir");
    let installed = essencia::services::ai_supervisor::install_llama_from_extract(&root, &dest)
        .expect("install with the host executable suffix");
    assert_eq!(installed, dest.join("llama-server"));
    assert!(dest.join("libggml-base.so.0.0.0").is_file());

    // Data dir follows XDG_DATA_HOME / HOME, and the IPC socket follows
    // XDG_RUNTIME_DIR when the session provides one.
    let data = default_data_dir();
    assert!(data.ends_with(APP_DATA_DIR_NAME), "{}", data.display());
    if let Some(xdg) = std::env::var_os("XDG_DATA_HOME") {
        assert!(data.starts_with(PathBuf::from(xdg)), "{data:?}");
    } else if let Some(home) = std::env::var_os("HOME") {
        assert!(data.starts_with(PathBuf::from(home)), "{data:?}");
    }
    if let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR")
        && !runtime.is_empty()
    {
        assert_eq!(
            default_ipc_socket_path(),
            PathBuf::from(runtime).join(IPC_SOCKET_FILENAME)
        );
    }

    // Linux is the only OS with command-based screenshot backends, and the
    // unprivileged firewall probe must stay self-consistent.
    assert!(backend_plan(std::env::consts::OS, false).contains(&ScreenshotBackend::XdgPortal));
    let probe = probe_lan_firewall();
    assert!(
        probe.command_preview.is_none() || probe.kind.is_supported(),
        "command preview without a supported firewall: {probe:?}"
    );
    if let Some(cidr) = probe.lan_cidr.as_deref() {
        assert!(validate_lan_cidr(cidr).is_ok(), "probe reported {cidr}");
    }

    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&root);
}

#[cfg(target_os = "macos")]
#[test]
fn macos_host_platform_smoke() {
    assert_eq!(std::env::consts::OS, "macos");
    assert_eq!(std::env::consts::EXE_SUFFIX, "");
    assert_eq!(PlatformTarget::detect(), PlatformTarget { os: "macos" });
    assert_eq!(detect_desktop_session_live(), DesktopSession::MacOS);
    assert_eq!(
        tier_plan(DesktopSession::MacOS),
        vec![GlobalHotkeyCapability::Native]
    );
    assert_eq!(
        backend_plan(std::env::consts::OS, false),
        vec![ScreenshotBackend::Screencapture]
    );

    let data = default_data_dir();
    assert!(data.ends_with(APP_DATA_DIR_NAME), "{}", data.display());
    if let Some(home) = std::env::var_os("HOME")
        && !home.is_empty()
    {
        assert_eq!(
            data,
            PathBuf::from(home)
                .join("Library")
                .join("Application Support")
                .join(APP_DATA_DIR_NAME)
        );
    }

    // Extension-less engine binaries plus `.dylib` siblings.
    let root = temp_dir("macos-host-extract");
    let bin = root.join("llama_b9999").join("bin");
    std::fs::create_dir_all(&bin).expect("create extracted bin dir");
    write_file(&bin, "llama-server");
    write_file(&bin, "libggml-base.0.0.0.dylib");
    write_file(&bin, "README.md");
    let dest = root.join("dest");
    std::fs::create_dir_all(&dest).expect("create dest dir");
    let installed = essencia::services::ai_supervisor::install_llama_from_extract(&root, &dest)
        .expect("install with the host executable suffix");
    assert_eq!(installed, dest.join("llama-server"));
    assert!(dest.join("libggml-base.0.0.0.dylib").is_file());
    assert!(!dest.join("README.md").exists());
    assert!(!dest.join("llama-server.exe").exists());

    let _ = std::fs::remove_dir_all(&root);
}

#[cfg(target_os = "windows")]
#[test]
fn windows_host_platform_smoke() {
    assert_eq!(std::env::consts::OS, "windows");
    assert_eq!(std::env::consts::EXE_SUFFIX, ".exe");
    assert_eq!(PlatformTarget::detect(), PlatformTarget { os: "windows" });
    assert_eq!(detect_desktop_session_live(), DesktopSession::Windows);
    assert_eq!(
        tier_plan(DesktopSession::Windows),
        vec![GlobalHotkeyCapability::Native]
    );
    // Windows ships the built-in GDI screenshot backend and has no compositor config.
    assert_eq!(
        backend_plan(std::env::consts::OS, false),
        vec![ScreenshotBackend::WindowsGdi]
    );
    assert_eq!(
        compositor_snippet(DesktopSession::Windows, &default_global_shortcuts()),
        None
    );
    assert_eq!(
        with_exe_suffix("llama-server", std::env::consts::EXE_SUFFIX),
        "llama-server.exe"
    );

    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        assert_eq!(
            default_data_dir(),
            PathBuf::from(local).join(APP_DATA_DIR_NAME)
        );
    }

    // The installer installs `llama-server.exe` and copies the `.dll` siblings.
    let root = temp_dir("windows-host-extract");
    let bin = root.join("llama_b9999").join("bin");
    std::fs::create_dir_all(&bin).expect("create extracted bin dir");
    write_file(&bin, "llama-server.exe");
    write_file(&bin, "ggml.dll");
    write_file(&bin, "libggml-base.dll");
    write_file(&bin, "README.md");
    let dest = root.join("dest");
    std::fs::create_dir_all(&dest).expect("create dest dir");
    let installed = essencia::services::ai_supervisor::install_llama_from_extract(&root, &dest)
        .expect("install with the host executable suffix");
    assert_eq!(installed, dest.join("llama-server.exe"));
    assert!(dest.join("ggml.dll").is_file());
    assert!(dest.join("libggml-base.dll").is_file());
    assert!(!dest.join("README.md").exists());
    assert!(!dest.join("llama-server").exists());

    let _ = std::fs::remove_dir_all(&root);
}
