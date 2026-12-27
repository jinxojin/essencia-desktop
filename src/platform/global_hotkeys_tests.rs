//! Unit tests for `global_hotkeys.rs` — extracted verbatim
//! (Tier 3 split; `use super::*` resolves against the parent module).

use super::*;

fn env(entries: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
    let map: HashMap<String, String> = entries
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect();
    move |key: &str| map.get(key).cloned()
}

#[test]
fn desktop_session_detection_covers_every_variant() {
    assert_eq!(
        detect_desktop_session("windows", &env(&[])),
        DesktopSession::Windows
    );
    assert_eq!(
        detect_desktop_session("macos", &env(&[])),
        DesktopSession::MacOS
    );
    assert_eq!(
        detect_desktop_session("linux", &env(&[("_NIRI_SOCKET", "/run/niri.sock")])),
        DesktopSession::Niri
    );
    assert_eq!(
        detect_desktop_session("linux", &env(&[("HYPRLAND_INSTANCE_SIGNATURE", "abc")])),
        DesktopSession::Hyprland
    );
    assert_eq!(
        detect_desktop_session("linux", &env(&[("SWAYSOCK", "/run/sway.sock")])),
        DesktopSession::Sway
    );
    assert_eq!(
        detect_desktop_session("linux", &env(&[("XDG_CURRENT_DESKTOP", "KDE")])),
        DesktopSession::Kde
    );
    assert_eq!(
        detect_desktop_session(
            "linux",
            &env(&[
                ("XDG_CURRENT_DESKTOP", "ubuntu:GNOME"),
                ("XDG_SESSION_TYPE", "wayland")
            ])
        ),
        DesktopSession::Gnome
    );
    assert_eq!(
        detect_desktop_session("linux", &env(&[("XDG_CURRENT_DESKTOP", "COSMIC")])),
        DesktopSession::Cosmic
    );
    assert_eq!(
        detect_desktop_session(
            "linux",
            &env(&[
                ("XDG_SESSION_TYPE", "wayland"),
                ("WAYLAND_DISPLAY", "wayland-1")
            ])
        ),
        DesktopSession::WaylandOther
    );
    assert_eq!(
        detect_desktop_session("linux", &env(&[("XDG_SESSION_TYPE", "x11")])),
        DesktopSession::X11
    );
    assert_eq!(
        detect_desktop_session("linux", &env(&[])),
        DesktopSession::X11
    );
    assert_eq!(
        detect_desktop_session("linux", &env(&[("_NIRI_SOCKET", "   ")])),
        DesktopSession::X11,
        "empty socket values must not fake a Niri session"
    );
    assert!(DesktopSession::Niri.is_wayland());
    assert!(!DesktopSession::X11.is_wayland());
    assert!(!DesktopSession::Windows.is_wayland());
}

#[test]
fn tier_plan_matches_the_architecture() {
    assert_eq!(
        tier_plan(DesktopSession::Windows),
        vec![GlobalHotkeyCapability::Native]
    );
    assert_eq!(
        tier_plan(DesktopSession::MacOS),
        vec![GlobalHotkeyCapability::Native]
    );
    assert_eq!(
        tier_plan(DesktopSession::X11),
        vec![
            GlobalHotkeyCapability::Native,
            GlobalHotkeyCapability::CompositorConfig {
                session: DesktopSession::X11
            },
        ]
    );
    // Linux Wayland skips Tier 1 and tries the portal first.
    assert_eq!(
        tier_plan(DesktopSession::Niri),
        vec![
            GlobalHotkeyCapability::WaylandPortal,
            GlobalHotkeyCapability::CompositorConfig {
                session: DesktopSession::Niri
            },
        ]
    );
    assert_eq!(
        tier_plan(DesktopSession::Gnome),
        vec![
            GlobalHotkeyCapability::WaylandPortal,
            GlobalHotkeyCapability::CompositorConfig {
                session: DesktopSession::Gnome
            },
        ]
    );
}

#[test]
fn default_shortcuts_are_the_approved_bindings() {
    let specs = default_global_shortcuts();
    assert_eq!(specs.len(), 3);
    let bindings: Vec<String> = specs.iter().map(GlobalShortcutSpec::binding_text).collect();
    assert_eq!(bindings, ["Super+Alt+E", "Super+Alt+R", "Super+Alt+K"]);
    assert_eq!(specs[0].command, TriggerCommand::Capture);
    assert_eq!(specs[1].command, TriggerCommand::Voice);
    assert_eq!(specs[2].command, TriggerCommand::Search);
}

#[test]
fn native_hotkey_mapping_uses_meta_for_super() {
    let spec = default_global_shortcuts()[0];
    let hotkey = native_hotkey(&spec).expect("KeyE maps to a native code");
    assert_eq!(hotkey.key, Code::KeyE);
    assert!(hotkey.mods.contains(Modifiers::META));
    assert!(hotkey.mods.contains(Modifiers::ALT));
    assert!(!hotkey.mods.contains(Modifiers::SHIFT));
    assert_eq!(hotkey.id(), native_hotkey(&spec).unwrap().id());
    assert!(
        native_hotkey(&GlobalShortcutSpec {
            command: TriggerCommand::Focus,
            super_key: true,
            alt: false,
            shift: false,
            key: '?',
        })
        .is_none()
    );
    assert_eq!(key_code('k'), Some(Code::KeyK));
    assert_eq!(key_code('3'), Some(Code::Digit3));
    assert_eq!(key_code('?'), None);
}

#[test]
fn compositor_snippets_target_the_trigger_ipc() {
    let specs = default_global_shortcuts();
    let niri = niri_snippet(&specs);
    assert!(niri.contains("Super+Alt+E { spawn \"essencia\" \"--trigger\" \"capture\"; }"));
    assert!(niri.contains("Super+Alt+K { spawn \"essencia\" \"--trigger\" \"search\"; }"));

    let hyprland = hyprland_snippet(&specs);
    assert!(hyprland.contains("bind = SUPER ALT, E, exec, essencia --trigger capture"));

    let sway = sway_snippet(&specs);
    assert!(sway.contains("bindsym $mod+Alt+E exec essencia --trigger capture"));

    let kde = kde_snippet(&specs);
    assert!(kde.contains("[Essencia]"));
    assert!(kde.contains("capture=essencia --trigger capture\t\t\t,none,Alt+Super+E"));

    let gnome = gnome_snippet(&specs);
    assert!(gnome.contains("custom-keybindings \"['/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings/essencia-capture/'"));
    assert!(gnome.contains("binding '<Super><Alt>e'"));

    assert_eq!(compositor_snippet(DesktopSession::Cosmic, &specs), None);
    assert_eq!(compositor_snippet(DesktopSession::Niri, &[]), None);
}

#[test]
fn hyprland_and_sway_snippets_float_and_center_popup_windows() {
    let specs = default_global_shortcuts();

    let hyprland = hyprland_snippet(&specs);
    assert!(hyprland.contains("bind = SUPER ALT, E, exec, essencia --trigger capture"));
    assert!(hyprland.contains("windowrulev2 = float, title:^(Essencia (Quick Capture|Search))$"));
    assert!(hyprland.contains("windowrulev2 = center, title:^(Essencia (Quick Capture|Search))$"));

    let sway = sway_snippet(&specs);
    assert!(sway.contains("bindsym $mod+Alt+E exec essencia --trigger capture"));
    assert!(sway.contains(
        "for_window [title=\"^Essencia (Quick Capture|Search)$\"] floating enable, center"
    ));

    // The popup rules ride along in the live compositor snippets too.
    let hyprland_live = compositor_snippet(DesktopSession::Hyprland, &specs).unwrap();
    assert!(hyprland_live.contains("windowrulev2 = float,"));
    let sway_live = compositor_snippet(DesktopSession::Sway, &specs).unwrap();
    assert!(sway_live.contains("floating enable, center"));
}

#[test]
fn config_path_resolution_follows_xdg_then_home() {
    let niri = resolve_compositor_config_path(
        DesktopSession::Niri,
        Some(PathBuf::from("/xdg/config")),
        Some(PathBuf::from("/home/u")),
    );
    assert_eq!(niri, Some(PathBuf::from("/xdg/config/niri/config.kdl")));
    let via_home =
        resolve_compositor_config_path(DesktopSession::Sway, None, Some(PathBuf::from("/home/u")));
    assert_eq!(via_home, Some(PathBuf::from("/home/u/.config/sway/config")));
    assert_eq!(
        resolve_compositor_config_path(DesktopSession::Gnome, None, Some(PathBuf::from("/h"))),
        None
    );
    assert_eq!(
        resolve_compositor_config_path(DesktopSession::Niri, None, None),
        None
    );
}

fn temp_config_dir(tag: &str) -> PathBuf {
    use std::time::{SystemTime, UNIX_EPOCH};
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .subsec_nanos();
    let dir = std::env::temp_dir().join(format!("oe-hotkeys-{tag}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn apply_appends_block_and_backs_up_original() {
    // Strictly inside a temp dir — never the user's real niri config.
    let dir = temp_config_dir("append");
    let path = dir.join("config.kdl");
    std::fs::write(&path, "input {\n    keyboard {\n    }\n}\n").unwrap();

    let outcome = apply_niri_config_block(&path, &niri_snippet(&default_global_shortcuts()))
        .expect("append must succeed");
    assert_eq!(outcome, ApplyOutcome::Appended);

    let content = std::fs::read_to_string(&path).unwrap();
    assert!(content.starts_with("input {\n    keyboard {\n    }\n}\n"));
    assert_eq!(content.matches("binds {").count(), 1);
    assert_eq!(content.matches(NIRI_BLOCK_BEGIN).count(), 1);
    assert_eq!(content.matches(NIRI_BLOCK_END).count(), 1);
    assert!(content.contains("Super+Alt+E { spawn \"essencia\" \"--trigger\" \"capture\"; }"));

    let backup = dir.join("config.kdl.bak");
    assert_eq!(
        std::fs::read_to_string(&backup).unwrap(),
        "input {\n    keyboard {\n    }\n}\n"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn apply_is_idempotent_and_replaces_only_the_managed_block() {
    let dir = temp_config_dir("idempotent");
    let path = dir.join("config.kdl");
    std::fs::write(&path, "binds {\n    Mod+T { spawn \"alacritty\"; }\n}\n").unwrap();

    let specs = default_global_shortcuts();
    apply_niri_config_block(&path, &niri_snippet(&specs)).unwrap();
    assert_eq!(
        apply_niri_config_block(&path, &niri_snippet(&specs)).unwrap(),
        ApplyOutcome::Unchanged,
        "re-applying the same bindings must not duplicate the block"
    );

    let changed = vec![GlobalShortcutSpec {
        command: TriggerCommand::Capture,
        super_key: true,
        alt: true,
        shift: true,
        key: 'e',
    }];
    assert_eq!(
        apply_niri_config_block(&path, &niri_snippet(&changed)).unwrap(),
        ApplyOutcome::Replaced
    );
    let content = std::fs::read_to_string(&path).unwrap();
    assert_eq!(
        content.matches("binds {").count(),
        1,
        "must never create a duplicate binds node"
    );
    assert_eq!(content.matches(NIRI_BLOCK_BEGIN).count(), 1);
    assert!(
        content.contains("Mod+T { spawn \"alacritty\"; }"),
        "user bindings survive"
    );
    assert!(content.contains("Super+Alt+Shift+E { spawn \"essencia\""));
    assert!(!content.contains("Super+Alt+E {"));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn apply_manages_niri_window_rule_block_idempotently() {
    let dir = temp_config_dir("window-rules");
    let path = dir.join("config.kdl");
    std::fs::write(&path, "binds {\n    Mod+T { spawn \"alacritty\"; }\n}\n").unwrap();

    let specs = default_global_shortcuts();
    apply_niri_config_block(&path, &niri_snippet(&specs)).unwrap();
    let content = std::fs::read_to_string(&path).unwrap();
    assert_eq!(content.matches(NIRI_WINDOW_RULES_BLOCK_BEGIN).count(), 1);
    assert_eq!(content.matches(NIRI_WINDOW_RULES_BLOCK_END).count(), 1);
    assert!(content.contains(r##"match title=r#"^Essencia (Quick Capture|Search)$"#"##));
    assert!(content.contains("open-floating true"));
    let (_open, close) = find_niri_binds_span(&content).expect("binds span");
    let begin = content.find(NIRI_WINDOW_RULES_BLOCK_BEGIN).unwrap();
    assert!(
        begin > close,
        "window-rule block must live OUTSIDE binds {{ ... }}",
    );
    assert!(content.contains("Mod+T { spawn \"alacritty\"; }"));

    assert_eq!(
        apply_niri_config_block(&path, &niri_snippet(&specs)).unwrap(),
        ApplyOutcome::Unchanged,
        "window-rule upsert must stay idempotent",
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn window_rule_upsert_replaces_stale_block_in_place() {
    let dir = temp_config_dir("window-rules-stale");
    let path = dir.join("config.kdl");
    std::fs::write(
            &path,
            "// BEGIN essencia window rules\nwindow-rule {\n    match title=r#\"^stale$\"#\n    open-floating false\n}\n// END essencia window rules\nbinds {\n    Mod+T { spawn \"alacritty\"; }\n}\n",
        )
        .unwrap();
    apply_niri_config_block(
        &path,
        "Super+Alt+E { spawn \"essencia\" \"--trigger\" \"capture\"; }",
    )
    .unwrap();
    let content = std::fs::read_to_string(&path).unwrap();
    assert_eq!(content.matches(NIRI_WINDOW_RULES_BLOCK_BEGIN).count(), 1);
    assert!(!content.contains("^stale$"), "stale rule replaced");
    assert!(content.contains("open-floating true"));
    let (open, _close) = find_niri_binds_span(&content).expect("binds span");
    let begin = content.find(NIRI_WINDOW_RULES_BLOCK_BEGIN).unwrap();
    assert!(begin < open, "replaced block keeps its position");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn strip_legacy_niri_blocks_removes_legacy_marker_blocks() {
    let seeded = "// BEGIN open-essential global shortcuts\n    hotkey Super+Alt+E spawn \"open-essential --trigger capture\"\n// END open-essential global shortcuts\nbinds {\n    Mod+T { spawn \"alacritty\"; }\n}\n// BEGIN open-essential window rules\nwindow-rule {\n    match title=r#\"^stale$\"#\n    open-floating false\n}\n// END open-essential window rules\n";
    let stripped = strip_legacy_niri_blocks(seeded);
    assert!(
        !stripped.contains("open-essential"),
        "legacy blocks stripped"
    );
    assert!(
        stripped.contains("Mod+T { spawn \"alacritty\"; }"),
        "user binds kept"
    );
    assert_eq!(stripped.matches("binds {").count(), 1);

    // Unbalanced legacy markers must not corrupt the file.
    let broken = "// BEGIN open-essential global shortcuts\nhotkey x\n";
    assert_eq!(strip_legacy_niri_blocks(broken), broken);
}

#[test]
fn apply_niri_config_block_strips_legacy_open_essential_blocks() {
    let dir = temp_config_dir("legacy-strip");
    let path = dir.join("config.kdl");
    std::fs::write(
            &path,
            "// BEGIN open-essential global shortcuts\n    hotkey Super+Alt+E spawn \"open-essential --trigger capture\"\n// END open-essential global shortcuts\nbinds {\n    Mod+T { spawn \"alacritty\"; }\n}\n// BEGIN open-essential window rules\nwindow-rule {\n    match title=r#\"^stale$\"#\n    open-floating false\n}\n// END open-essential window rules\n",
        )
        .unwrap();
    apply_niri_config_block(
        &path,
        "Super+Alt+E { spawn \"essencia\" \"--trigger\" \"capture\"; }",
    )
    .unwrap();
    let content = std::fs::read_to_string(&path).unwrap();
    assert!(
        !content.contains("open-essential"),
        "legacy marker blocks stripped cleanly",
    );
    assert!(
        content.contains("Mod+T { spawn \"alacritty\"; }"),
        "user binds kept"
    );
    assert_eq!(content.matches(NIRI_BLOCK_BEGIN).count(), 1);
    assert_eq!(content.matches(NIRI_WINDOW_RULES_BLOCK_BEGIN).count(), 1);
    assert!(content.contains("Super+Alt+E { spawn \"essencia\" \"--trigger\" \"capture\"; }"));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn apply_refuses_unbalanced_window_rule_markers() {
    let dir = temp_config_dir("window-rules-unbalanced");
    let path = dir.join("config.kdl");
    std::fs::write(
        &path,
        format!("{NIRI_WINDOW_RULES_BLOCK_BEGIN}\nwindow-rule {{ open-floating true }}\n"),
    )
    .unwrap();
    let err = apply_niri_config_block(&path, "x { spawn \"essencia\"; }").unwrap_err();
    assert!(err.contains("window-rule markers"), "got: {err}");
    assert!(
        std::fs::read_to_string(&path)
            .unwrap()
            .contains(NIRI_WINDOW_RULES_BLOCK_BEGIN),
        "refusal must not corrupt the user config"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn apply_migrates_misplaced_top_level_block_into_binds() {
    let dir = temp_config_dir("migrate");
    let path = dir.join("config.kdl");
    std::fs::write(
            &path,
            format!(
                "binds {{\n    Mod+T {{ spawn \"alacritty\"; }}\n}}\n{NIRI_BLOCK_BEGIN}\nhotkey Super+Alt+E spawn \"essencia --trigger capture\"\n{NIRI_BLOCK_END}\n"
            ),
        )
        .unwrap();

    let outcome = apply_niri_config_block(&path, &niri_snippet(&default_global_shortcuts()))
        .expect("migration must succeed");
    assert_eq!(outcome, ApplyOutcome::Replaced);
    let content = std::fs::read_to_string(&path).unwrap();
    assert_eq!(content.matches("binds {").count(), 1);
    assert_eq!(content.matches(NIRI_BLOCK_BEGIN).count(), 1);
    let (open, close) = find_niri_binds_span(&content).expect("binds span");
    let begin = content.find(NIRI_BLOCK_BEGIN).unwrap();
    let end = content.find(NIRI_BLOCK_END).unwrap();
    assert!(begin > open && end < close, "block must live inside binds");
    assert!(!content.contains("hotkey Super+Alt+E"));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn apply_creates_missing_file_and_refuses_unbalanced_markers() {
    let dir = temp_config_dir("create");
    let path = dir.join("config.kdl");
    assert_eq!(
        apply_niri_config_block(
            &path,
            "Super+Alt+E { spawn \"essencia\" \"--trigger\" \"capture\"; }"
        )
        .unwrap(),
        ApplyOutcome::Created
    );
    assert!(
        !dir.join("config.kdl.bak").exists(),
        "nothing to back up for a new file"
    );

    std::fs::write(&path, format!("{NIRI_BLOCK_BEGIN}\nhotkey x\n")).unwrap();
    assert!(
        apply_niri_config_block(
            &path,
            "Super+Alt+E { spawn \"essencia\" \"--trigger\" \"capture\"; }"
        )
        .is_err(),
        "unbalanced markers must error, not corrupt the config"
    );
    assert!(apply_niri_config_block(&path, "   ").is_err());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn resolve_trigger_binary_prefers_path_then_current_exe() {
    let dir = temp_config_dir("bin-path");
    let bin_name = if cfg!(windows) {
        "essencia.exe"
    } else {
        "essencia"
    };
    let path_bin = dir.join(bin_name);
    std::fs::write(&path_bin, b"").unwrap();

    let path_env = std::env::join_paths([&dir]).unwrap();
    let unpackaged = PathBuf::from("/opt/dev/target/release").join(bin_name);
    assert_eq!(
        resolve_trigger_binary(Some(path_env.as_os_str()), Some(&unpackaged)),
        APP_TRIGGER_BIN,
        "when essencia is on PATH, keep the portable bare name"
    );
    assert_eq!(
        resolve_trigger_binary(None, Some(&unpackaged)),
        unpackaged.display().to_string(),
        "when not on PATH, fall back to the running essencia executable"
    );
    assert_eq!(
        resolve_trigger_binary(None, Some(Path::new("/tmp/essencia-12345"))),
        APP_TRIGGER_BIN,
        "test harness binaries fall back to the bare name"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn capability_labels_are_stable() {
    assert_eq!(GlobalHotkeyCapability::Native.label(), "native");
    assert_eq!(
        GlobalHotkeyCapability::WaylandPortal.label(),
        "wayland-portal"
    );
    assert_eq!(
        GlobalHotkeyCapability::CompositorConfig {
            session: DesktopSession::Niri
        }
        .label(),
        "compositor-config"
    );
}
