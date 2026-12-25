//! Layer-4 three-tier OS-agnostic global hotkeys (ADR-0007).
//!
//! Tier 1 — native global hotkeys via the `global-hotkey` crate (Windows,
//! macOS, Linux X11). Hotkey presses map to [`TriggerCommand`] values.
//! Tier 2 — Linux Wayland via the XDG Desktop Portal
//! `org.freedesktop.portal.GlobalShortcuts` interface (`ashpd`, pure-Rust
//! zbus + tokio, no GTK). Works on KDE Plasma, GNOME 48+, Hyprland, COSMIC.
//! When the portal interface is absent (Niri, bare Sway) the runtime falls
//! back silently to Tier 3.
//! Tier 3 — compositor configuration fallback: a per-compositor global-binding
//! snippet generator (Niri KDL, Hyprland, Sway, KDE, GNOME) that instructs the
//! compositor to run `essencia --trigger <cmd>`, feeding the existing
//! Layer-4 IPC channel. On Niri the generated block can also be applied
//! idempotently to `config.kdl` via [`apply_niri_config_block`] with a `.bak`
//! backup. IPC triggers reach the same async channel through
//! [`GlobalHotkeyHandle::inject_trigger`].
//!
//! This module is fully self-contained inside Layer 4: it imports only
//! `std`, `tokio`, `tracing`, the two ADR-0007 crates, and
//! [`TriggerCommand`] from the sibling `ipc` module — never `crate::app`, `crate::ui`, `crate::database`,
//! or `crate::integrations`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyManager, HotKeyState};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

use super::ipc::TriggerCommand;

/// Binary name used inside generated compositor binding snippets.
pub const APP_TRIGGER_BIN: &str = "essencia";

/// Marker comment opening the managed block in a Niri KDL config.
pub const NIRI_BLOCK_BEGIN: &str = "// BEGIN essencia global shortcuts";
/// Marker comment closing the managed block in a Niri KDL config.
pub const NIRI_BLOCK_END: &str = "// END essencia global shortcuts";
/// Marker comment opening the managed TOP-LEVEL floating `window-rule` block
/// in a Niri KDL config (window rules must never nest inside `binds { ... }`).
pub const NIRI_WINDOW_RULES_BLOCK_BEGIN: &str = "// BEGIN essencia window rules";
/// Marker comment closing the managed TOP-LEVEL floating `window-rule` block.
pub const NIRI_WINDOW_RULES_BLOCK_END: &str = "// END essencia window rules";

/// Pre-rename `open-essential` marker comments (written by builds before the
/// Essencia rename). Kept only so [`apply_niri_config_block`] can strip stale
/// legacy marker blocks from user configs during the seamless upgrade.
pub const LEGACY_NIRI_BLOCK_BEGIN: &str = "// BEGIN open-essential global shortcuts";
pub const LEGACY_NIRI_BLOCK_END: &str = "// END open-essential global shortcuts";
pub const LEGACY_NIRI_WINDOW_RULES_BLOCK_BEGIN: &str = "// BEGIN open-essential window rules";
pub const LEGACY_NIRI_WINDOW_RULES_BLOCK_END: &str = "// END open-essential window rules";

/// The detected desktop session/compositor behind the app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DesktopSession {
    /// Windows win32 desktop.
    Windows,
    /// macOS window server.
    MacOS,
    /// Niri Wayland compositor (no portal GlobalShortcuts today).
    Niri,
    /// Hyprland Wayland compositor.
    Hyprland,
    /// Sway Wayland compositor.
    Sway,
    /// KDE Plasma desktop.
    Kde,
    /// GNOME desktop.
    Gnome,
    /// COSMIC desktop.
    Cosmic,
    /// Any other Wayland session without a recognized compositor identity.
    WaylandOther,
    /// X11 session.
    X11,
}

impl DesktopSession {
    /// True when the session is Wayland-based (Tier 1 native hotkeys must be
    /// skipped because `global-hotkey` only supports X11 on Linux).
    pub fn is_wayland(&self) -> bool {
        match self {
            DesktopSession::Niri
            | DesktopSession::Hyprland
            | DesktopSession::Sway
            | DesktopSession::Kde
            | DesktopSession::Gnome
            | DesktopSession::Cosmic
            | DesktopSession::WaylandOther => true,
            DesktopSession::Windows | DesktopSession::MacOS | DesktopSession::X11 => false,
        }
    }
}

fn non_empty(value: Option<String>) -> bool {
    value.is_some_and(|v| !v.trim().is_empty())
}

/// Pure, unit-testable desktop-session detection driven by an environment
/// lookup closure (`os` normally comes from `std::env::consts::OS`).
///
/// Compositor instance sockets win first (`_NIRI_SOCKET`,
/// `HYPRLAND_INSTANCE_SIGNATURE`, `SWAYSOCK`), then `XDG_CURRENT_DESKTOP`
/// keywords, then `XDG_SESSION_TYPE`/`WAYLAND_DISPLAY`.
pub fn detect_desktop_session(os: &str, lookup: &dyn Fn(&str) -> Option<String>) -> DesktopSession {
    match os {
        "windows" => return DesktopSession::Windows,
        "macos" => return DesktopSession::MacOS,
        _ => {}
    }
    if non_empty(lookup("_NIRI_SOCKET")) || non_empty(lookup("NIRI_SOCKET")) {
        return DesktopSession::Niri;
    }
    if non_empty(lookup("HYPRLAND_INSTANCE_SIGNATURE")) {
        return DesktopSession::Hyprland;
    }
    if non_empty(lookup("SWAYSOCK")) {
        return DesktopSession::Sway;
    }
    let desktop = lookup("XDG_CURRENT_DESKTOP")
        .unwrap_or_default()
        .to_ascii_uppercase();
    if desktop.contains("KDE") {
        return DesktopSession::Kde;
    }
    if desktop.contains("COSMIC") {
        return DesktopSession::Cosmic;
    }
    if desktop.contains("GNOME") || desktop.contains("UBUNTU") {
        return DesktopSession::Gnome;
    }
    if lookup("XDG_SESSION_TYPE").is_some_and(|v| v.eq_ignore_ascii_case("x11")) {
        return DesktopSession::X11;
    }
    if lookup("XDG_SESSION_TYPE").is_some_and(|v| v.eq_ignore_ascii_case("wayland"))
        || non_empty(lookup("WAYLAND_DISPLAY"))
    {
        return DesktopSession::WaylandOther;
    }
    DesktopSession::X11
}

/// Detect the live desktop session from the process environment.
pub fn detect_desktop_session_live() -> DesktopSession {
    detect_desktop_session(std::env::consts::OS, &|key| std::env::var(key).ok())
}

/// A lightweight Layer-4 shortcut descriptor: independent of Layer 1 so the
/// app/ui layers can map their own key definitions onto it without circular
/// imports (ADR-0007).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GlobalShortcutSpec {
    /// Semantic command fired when the shortcut triggers.
    pub command: TriggerCommand,
    /// Whether the Super/Cmd modifier is required.
    pub super_key: bool,
    /// Whether the Alt modifier is required.
    pub alt: bool,
    /// Whether the Shift modifier is required.
    pub shift: bool,
    /// The main key (letter or digit).
    pub key: char,
}

impl GlobalShortcutSpec {
    /// Canonical binding text such as `Super+Alt+E` (portal preferred-trigger
    /// format; modifiers in Super/Alt/Shift order, key uppercase).
    pub fn binding_text(&self) -> String {
        let mut parts: Vec<&str> = Vec::new();
        if self.super_key {
            parts.push("Super");
        }
        if self.alt {
            parts.push("Alt");
        }
        if self.shift {
            parts.push("Shift");
        }
        let key = self.key.to_ascii_uppercase().to_string();
        parts.push(&key);
        parts.join("+")
    }

    /// GNOME-style binding token such as `<Super><Alt>e`.
    fn gnome_binding(&self) -> String {
        let mut out = String::new();
        if self.super_key {
            out.push_str("<Super>");
        }
        if self.alt {
            out.push_str("<Alt>");
        }
        if self.shift {
            out.push_str("<Shift>");
        }
        out.push(self.key.to_ascii_lowercase());
        out
    }

    /// KDE `kglobalshortcutsrc`-style primary binding token such as `Alt+Super+E`.
    fn kde_binding(&self) -> String {
        let mut parts: Vec<&str> = Vec::new();
        if self.alt {
            parts.push("Alt");
        }
        if self.super_key {
            parts.push("Super");
        }
        if self.shift {
            parts.push("Shift");
        }
        let key = self.key.to_ascii_uppercase().to_string();
        parts.push(&key);
        parts.join("+")
    }
}

/// The default global shortcuts: Capture Super+Alt+E, Voice Super+Alt+R,
/// Search Super+Alt+K (ADR-0007).
pub fn default_global_shortcuts() -> Vec<GlobalShortcutSpec> {
    vec![
        GlobalShortcutSpec {
            command: TriggerCommand::Capture,
            super_key: true,
            alt: true,
            shift: false,
            key: 'e',
        },
        GlobalShortcutSpec {
            command: TriggerCommand::Voice,
            super_key: true,
            alt: true,
            shift: false,
            key: 'r',
        },
        GlobalShortcutSpec {
            command: TriggerCommand::Search,
            super_key: true,
            alt: true,
            shift: false,
            key: 'k',
        },
    ]
}

/// Map a spec key char to a native hotkey `Code` (letters and digits only).
pub fn key_code(key: char) -> Option<Code> {
    let key = key.to_ascii_uppercase();
    let code = match key {
        'A' => Code::KeyA,
        'B' => Code::KeyB,
        'C' => Code::KeyC,
        'D' => Code::KeyD,
        'E' => Code::KeyE,
        'F' => Code::KeyF,
        'G' => Code::KeyG,
        'H' => Code::KeyH,
        'I' => Code::KeyI,
        'J' => Code::KeyJ,
        'K' => Code::KeyK,
        'L' => Code::KeyL,
        'M' => Code::KeyM,
        'N' => Code::KeyN,
        'O' => Code::KeyO,
        'P' => Code::KeyP,
        'Q' => Code::KeyQ,
        'R' => Code::KeyR,
        'S' => Code::KeyS,
        'T' => Code::KeyT,
        'U' => Code::KeyU,
        'V' => Code::KeyV,
        'W' => Code::KeyW,
        'X' => Code::KeyX,
        'Y' => Code::KeyY,
        'Z' => Code::KeyZ,
        '0' => Code::Digit0,
        '1' => Code::Digit1,
        '2' => Code::Digit2,
        '3' => Code::Digit3,
        '4' => Code::Digit4,
        '5' => Code::Digit5,
        '6' => Code::Digit6,
        '7' => Code::Digit7,
        '8' => Code::Digit8,
        '9' => Code::Digit9,
        _ => return None,
    };
    Some(code)
}

/// Map a spec to the native `global-hotkey` crate representation
/// (Super maps to `META`, the crate's non-deprecated Super modifier).
pub fn native_hotkey(spec: &GlobalShortcutSpec) -> Option<HotKey> {
    let code = key_code(spec.key)?;
    let mut mods = Modifiers::empty();
    if spec.super_key {
        mods |= Modifiers::META;
    }
    if spec.alt {
        mods |= Modifiers::ALT;
    }
    if spec.shift {
        mods |= Modifiers::SHIFT;
    }
    Some(HotKey::new(Some(mods), code))
}

/// Resolve the executable path to embed inside compositor snippets:
/// returns `"essencia"` when the binary is already discoverable on
/// `PATH`, otherwise falls back to `current_exe` when its filename matches
/// `essencia` (so unpackaged `target/release/essencia` builds
/// work out of the box without installing into `$PATH` first, while unit
/// test harnesses still stay portable).
pub fn resolve_trigger_binary(
    path_env: Option<&std::ffi::OsStr>,
    current_exe: Option<&Path>,
) -> String {
    let expected_name = if cfg!(windows) {
        format!("{APP_TRIGGER_BIN}.exe")
    } else {
        APP_TRIGGER_BIN.to_owned()
    };
    if let Some(paths) = path_env {
        for dir in std::env::split_paths(paths) {
            let candidate = dir.join(&expected_name);
            if candidate.is_file() {
                return APP_TRIGGER_BIN.to_owned();
            }
        }
    }
    if let Some(exe) = current_exe
        && exe
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name == expected_name)
    {
        return exe.display().to_string();
    }
    APP_TRIGGER_BIN.to_owned()
}

/// Live executable token for generated compositor snippets (`essencia`
/// when on `$PATH`, else the full path of the running `essencia` binary).
pub fn active_trigger_binary() -> String {
    resolve_trigger_binary(
        std::env::var_os("PATH").as_deref(),
        std::env::current_exe().ok().as_deref(),
    )
}

fn escape_kdl_string(value: &str) -> String {
    value.replace('\\', "\\\\").replace('"', "\\\"")
}

/// Niri KDL snippet: one binding per spec inside `binds { ... }`, spawning
/// the IPC trigger with separate string arguments as required by KDL.
pub fn niri_snippet(specs: &[GlobalShortcutSpec]) -> String {
    let bin = escape_kdl_string(&active_trigger_binary());
    specs
        .iter()
        .map(|spec| {
            format!(
                "{} {{ spawn \"{bin}\" \"--trigger\" \"{}\"; }}",
                spec.binding_text(),
                spec.command.as_wire()
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Niri KDL snippet floating the compact overlay popup windows: a TOP-LEVEL
/// `window-rule` node matching exactly the popup titles the multi-window
/// daemon sets (`Essencia Quick Capture` / `Essencia Search`),
/// so Niri floats the popup over the user's current workspace instead of
/// tiling it. Validated with `niri validate`.
pub fn niri_window_rule_snippet() -> String {
    let body = "window-rule {\n    match title=r#\"^Essencia (Quick Capture|Search)$\"#\n    open-floating true\n}";
    format!("{NIRI_WINDOW_RULES_BLOCK_BEGIN}\n{body}\n{NIRI_WINDOW_RULES_BLOCK_END}")
}

/// Idempotently upsert the managed floating `window-rule` block at the TOP
/// level of a Niri config: replaces the existing marker block in place when
/// present, appends it after everything else when absent. Re-applying an
/// already-managed config changes nothing.
fn upsert_niri_window_rules(content: &str) -> String {
    let block = niri_window_rule_snippet();
    let has_begin = content.contains(NIRI_WINDOW_RULES_BLOCK_BEGIN);
    let has_end = content.contains(NIRI_WINDOW_RULES_BLOCK_END);
    if !has_begin && !has_end {
        let mut out = content.to_owned();
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(&block);
        out.push('\n');
        return out;
    }
    let (Some(begin), Some(end_rel)) = (
        content.find(NIRI_WINDOW_RULES_BLOCK_BEGIN),
        content.find(NIRI_WINDOW_RULES_BLOCK_END),
    ) else {
        return content.to_owned();
    };
    let end = end_rel + NIRI_WINDOW_RULES_BLOCK_END.len();
    if end < begin {
        return content.to_owned();
    }
    // Extend backwards to the start of the BEGIN marker's line so a
    // user-indented copy is replaced cleanly without accumulating spaces.
    let line_start = content[..begin].rfind('\n').map_or(0, |pos| pos + 1);
    format!("{}{}{}", &content[..line_start], block, &content[end..])
}

/// Hyprland floating+centered rules for the compact overlay popup windows,
/// matching exactly the popup titles the multi-window daemon sets
/// (`Essencia Quick Capture` / `Essencia Search`) so the popup floats over
/// the user's current workspace, centered, instead of being tiled.
const HYPRLAND_POPUP_WINDOW_RULES: &str = concat!(
    "windowrulev2 = float, title:^(Essencia (Quick Capture|Search))$\n",
    "windowrulev2 = center, title:^(Essencia (Quick Capture|Search))$",
);

/// Sway floating+centered rule for the compact overlay popup windows, same
/// title match and purpose as `HYPRLAND_POPUP_WINDOW_RULES`.
const SWAY_POPUP_WINDOW_RULE: &str =
    "for_window [title=\"^Essencia (Quick Capture|Search)$\"] floating enable, center";

/// Hyprland snippet: `bind = SUPER ALT, E, exec, ...` per spec, followed by
/// the floating+centered popup `windowrulev2` rules.
pub fn hyprland_snippet(specs: &[GlobalShortcutSpec]) -> String {
    let bin = active_trigger_binary();
    let mut lines: Vec<String> = specs
        .iter()
        .map(|spec| {
            let mut mods: Vec<&str> = Vec::new();
            if spec.super_key {
                mods.push("SUPER");
            }
            if spec.alt {
                mods.push("ALT");
            }
            if spec.shift {
                mods.push("SHIFT");
            }
            format!(
                "bind = {}, {}, exec, {bin} --trigger {}",
                mods.join(" "),
                spec.key.to_ascii_uppercase(),
                spec.command.as_wire()
            )
        })
        .collect();
    lines.push(HYPRLAND_POPUP_WINDOW_RULES.to_owned());
    lines.join("\n")
}

/// Sway snippet: `bindsym $mod+Alt+E exec ...` per spec, followed by the
/// floating+centered popup `for_window` rule.
pub fn sway_snippet(specs: &[GlobalShortcutSpec]) -> String {
    let bin = active_trigger_binary();
    let mut lines: Vec<String> = specs
        .iter()
        .map(|spec| {
            let mut parts: Vec<&str> = Vec::new();
            if spec.alt {
                parts.push("Alt");
            }
            if spec.shift {
                parts.push("Shift");
            }
            let key = spec.key.to_ascii_uppercase().to_string();
            parts.push(&key);
            format!(
                "bindsym $mod+{} exec {bin} --trigger {}",
                parts.join("+"),
                spec.command.as_wire()
            )
        })
        .collect();
    lines.push(SWAY_POPUP_WINDOW_RULE.to_owned());
    lines.join("\n")
}

/// KDE snippet: `kglobalshortcutsrc` entries under an "Essencia"
/// category. Informational format — paste into
/// `~/.config/kglobalshortcutsrc` or re-create via System Settings →
/// Shortcuts (shortcuts on KDE run through the portal when available).
pub fn kde_snippet(specs: &[GlobalShortcutSpec]) -> String {
    let bin = active_trigger_binary();
    let mut lines = vec!["[Essencia]".to_owned()];
    for spec in specs {
        lines.push(format!(
            "{}={bin} --trigger {}\t\t\t,none,{}",
            spec.command.as_wire(),
            spec.command.as_wire(),
            spec.kde_binding()
        ));
    }
    lines.join("\n")
}

/// GNOME snippet: `gsettings` commands installing custom keybindings.
pub fn gnome_snippet(specs: &[GlobalShortcutSpec]) -> String {
    let bin = active_trigger_binary();
    let paths: Vec<String> = specs
        .iter()
        .map(|spec| {
            format!(
                "/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings/essencia-{}/",
                spec.command.as_wire()
            )
        })
        .collect();
    let mut lines = vec![format!(
        "gsettings set org.gnome.settings-daemon.plugins.media-keys custom-keybindings \"[{}]\"",
        paths
            .iter()
            .map(|p| format!("'{p}'"))
            .collect::<Vec<_>>()
            .join(", ")
    )];
    for (spec, path) in specs.iter().zip(paths.iter()) {
        let base = "org.gnome.settings-daemon.plugins.media-keys.custom-keybinding";
        lines.push(format!(
            "gsettings set {base}:{path} name 'Essencia {}'",
            title_case(spec.command.as_wire())
        ));
        lines.push(format!(
            "gsettings set {base}:{path} command '{bin} --trigger {}'",
            spec.command.as_wire()
        ));
        lines.push(format!(
            "gsettings set {base}:{path} binding '{}'",
            spec.gnome_binding()
        ));
    }
    lines.join("\n")
}

fn title_case(word: &str) -> String {
    let mut chars = word.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

/// Generate the compositor binding snippet for a session kind. Returns
/// `None` for sessions with no supported configuration format (Windows,
/// macOS, bare X11, COSMIC, unknown Wayland).
pub fn compositor_snippet(session: DesktopSession, specs: &[GlobalShortcutSpec]) -> Option<String> {
    if specs.is_empty() {
        return None;
    }
    match session {
        DesktopSession::Niri => Some(niri_snippet(specs)),
        DesktopSession::Hyprland => Some(hyprland_snippet(specs)),
        DesktopSession::Sway => Some(sway_snippet(specs)),
        DesktopSession::Kde => Some(kde_snippet(specs)),
        DesktopSession::Gnome => Some(gnome_snippet(specs)),
        DesktopSession::Cosmic | DesktopSession::WaylandOther | DesktopSession::X11 => None,
        DesktopSession::Windows | DesktopSession::MacOS => None,
    }
}

/// Resolve the compositor config file a Tier 3 snippet would be applied to
/// (only Niri supports safe automatic block application today). Pure and
/// unit-testable.
pub fn resolve_compositor_config_path(
    session: DesktopSession,
    xdg_config_home: Option<PathBuf>,
    home: Option<PathBuf>,
) -> Option<PathBuf> {
    let root = xdg_config_home
        .filter(|path| !path.as_os_str().is_empty())
        .or_else(|| home.map(|h| h.join(".config")))?;
    match session {
        DesktopSession::Niri => Some(root.join("niri").join("config.kdl")),
        DesktopSession::Hyprland => Some(root.join("hypr").join("hyprland.conf")),
        DesktopSession::Sway => Some(root.join("sway").join("config")),
        _ => None,
    }
}

/// Result of [`apply_niri_config_block`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApplyOutcome {
    /// The config file did not exist and was created with the managed block.
    Created,
    /// The managed block was appended to an existing config file.
    Appended,
    /// The existing managed block was replaced with the new bindings.
    Replaced,
    /// The managed block already held exactly these bindings; nothing changed.
    Unchanged,
}

/// Find the byte span `(open_brace, close_brace)` of the top-level
/// `binds { ... }` node in a Niri KDL config, skipping line/block comments
/// and quoted strings.
fn find_niri_binds_span(content: &str) -> Option<(usize, usize)> {
    let bytes = content.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    let mut depth: usize = 0;
    let mut in_string = false;
    let mut in_line_comment = false;
    let mut block_comment_depth: usize = 0;
    let mut awaiting_binds_open = false;
    let mut binds_open: Option<usize> = None;

    while i < len {
        let b = bytes[i];
        if in_line_comment {
            if b == b'\n' {
                in_line_comment = false;
            }
            i += 1;
            continue;
        }
        if block_comment_depth > 0 {
            if b == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
                block_comment_depth += 1;
                i += 2;
                continue;
            }
            if b == b'*' && i + 1 < len && bytes[i + 1] == b'/' {
                block_comment_depth -= 1;
                i += 2;
                continue;
            }
            i += 1;
            continue;
        }
        if in_string {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == b'"' {
                in_string = false;
            }
            i += 1;
            continue;
        }

        if b == b'/' && i + 1 < len && bytes[i + 1] == b'/' {
            in_line_comment = true;
            i += 2;
            continue;
        }
        if b == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
            block_comment_depth = 1;
            i += 2;
            continue;
        }
        if b == b'"' {
            in_string = true;
            i += 1;
            continue;
        }

        if b == b'{' {
            if depth == 0 && awaiting_binds_open {
                binds_open = Some(i);
                awaiting_binds_open = false;
            }
            depth += 1;
            i += 1;
            continue;
        }
        if b == b'}' {
            if depth > 0 {
                depth -= 1;
                if depth == 0
                    && let Some(open) = binds_open
                {
                    return Some((open, i));
                }
            }
            i += 1;
            continue;
        }

        if depth == 0 && binds_open.is_none() {
            if awaiting_binds_open {
                if !b.is_ascii_whitespace() {
                    awaiting_binds_open = false;
                }
            } else if content[i..].starts_with("binds") {
                let before_ok = i == 0
                    || bytes[i - 1].is_ascii_whitespace()
                    || bytes[i - 1] == b';'
                    || bytes[i - 1] == b'}';
                let after = i + "binds".len();
                let after_ok =
                    after < len && (bytes[after].is_ascii_whitespace() || bytes[after] == b'{');
                if before_ok && after_ok {
                    awaiting_binds_open = true;
                    i = after;
                    continue;
                }
            }
        }
        i += 1;
    }
    None
}

/// Format the managed Niri marker block with 4-space indentation for
/// placement inside `binds { ... }`.
fn format_indented_niri_block(trimmed: &str) -> String {
    let mut lines = Vec::new();
    lines.push(format!("    {NIRI_BLOCK_BEGIN}"));
    for line in trimmed.lines() {
        let l = line.trim();
        if !l.is_empty() {
            lines.push(format!("    {l}"));
        }
    }
    lines.push(format!("    {NIRI_BLOCK_END}"));
    lines.join("\n")
}

/// Strip stale pre-rename `open-essential` marker blocks (global shortcuts
/// and window rules) out of Niri config content: every whole line from a
/// legacy BEGIN marker's line through its END marker's line is removed.
/// Unbalanced legacy markers leave the content untouched so cleanup can
/// never corrupt a user config.
pub fn strip_legacy_niri_blocks(content: &str) -> String {
    let mut out = content.to_owned();
    for (begin, end) in [
        (LEGACY_NIRI_BLOCK_BEGIN, LEGACY_NIRI_BLOCK_END),
        (
            LEGACY_NIRI_WINDOW_RULES_BLOCK_BEGIN,
            LEGACY_NIRI_WINDOW_RULES_BLOCK_END,
        ),
    ] {
        out = strip_marker_block_lines(out, begin, end);
    }
    out
}

/// Remove every complete `begin … end` marker block from `content`, each as
/// whole lines; stops when a BEGIN has no matching END (unbalanced → leave
/// the remainder alone).
fn strip_marker_block_lines(mut content: String, begin: &str, end: &str) -> String {
    while let Some(begin_pos) = content.find(begin) {
        let Some(end_rel) = content[begin_pos..].find(end) else {
            return content;
        };
        let end_pos = begin_pos + end_rel + end.len();
        let line_start = content[..begin_pos].rfind('\n').map_or(0, |pos| pos + 1);
        let line_end = content[end_pos..]
            .find('\n')
            .map_or(content.len(), |pos| end_pos + pos + 1);
        content = format!("{}{}", &content[..line_start], &content[line_end..]);
    }
    content
}

/// Idempotently apply a binding snippet to a Niri KDL config inside the
/// managed `// BEGIN essencia global shortcuts` …
/// `// END essencia global shortcuts` marker block.
///
/// Niri requires a single `binds { ... }` node per file: when `config.kdl`
/// already contains a `binds { ... }` block, the managed marker block is
/// inserted (or updated in place) inside it; when no `binds` block exists,
/// a new `binds { ... }` node is appended. Any previously misplaced
/// top-level marker block outside `binds { ... }` is automatically migrated
/// into `binds { ... }`.
///
/// Before any modification the current file content is copied to a sibling
/// `<file>.bak`. Re-applying the same snippet is a no-op (`Unchanged`), so
/// repeated launches never duplicate bindings. Alongside the bindings block,
/// the managed TOP-LEVEL floating `window-rule` block
/// (`niri_window_rule_snippet`) is idempotently upserted so overlay popup
/// windows open floating. Unbalanced markers are reported as an error
/// instead of corrupting the user config.
pub fn apply_niri_config_block(path: &Path, snippet: &str) -> Result<ApplyOutcome, String> {
    let trimmed = snippet.trim();
    if trimmed.is_empty() {
        return Err("refusing to apply an empty binding snippet".to_owned());
    }
    let indented_block = format_indented_niri_block(trimmed);

    let existing = match std::fs::read_to_string(path) {
        Ok(content) => content,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(err) => return Err(format!("cannot read {}: {err}", path.display())),
    };
    // Seamless upgrade: drop stale pre-rename `open-essential` marker blocks
    // before the managed `essencia` blocks are upserted, so migrated users
    // never keep duplicate legacy bindings.
    let existing = strip_legacy_niri_blocks(&existing);

    let has_begin = existing.contains(NIRI_BLOCK_BEGIN);
    let has_end = existing.contains(NIRI_BLOCK_END);
    if has_begin != has_end {
        return Err(format!(
            "unbalanced essencia marker comments in {}",
            path.display()
        ));
    }
    if existing.contains(NIRI_WINDOW_RULES_BLOCK_BEGIN)
        != existing.contains(NIRI_WINDOW_RULES_BLOCK_END)
    {
        return Err(format!(
            "unbalanced essencia window-rule markers in {}",
            path.display()
        ));
    }

    let existing_binds = find_niri_binds_span(&existing);
    let mut replaced_existing = false;

    let new_content = if has_begin {
        let begin_marker = existing
            .find(NIRI_BLOCK_BEGIN)
            .ok_or_else(|| "missing BEGIN marker".to_owned())?;
        let end_marker = existing
            .find(NIRI_BLOCK_END)
            .ok_or_else(|| "missing END marker".to_owned())?
            + NIRI_BLOCK_END.len();
        if end_marker < begin_marker {
            return Err(format!(
                "inverted essencia marker comments in {}",
                path.display()
            ));
        }
        // Extend backwards to start of the BEGIN marker's line so we replace
        // indentation cleanly without accumulating leading spaces.
        let line_start = existing[..begin_marker]
            .rfind('\n')
            .map_or(0, |pos| pos + 1);
        let inside_binds =
            existing_binds.is_some_and(|(open, close)| begin_marker > open && end_marker <= close);
        replaced_existing = true;

        if inside_binds {
            format!(
                "{}{indented_block}{}",
                &existing[..line_start],
                &existing[end_marker..]
            )
        } else {
            // Migrate a previously misplaced top-level marker block into
            // `binds { ... }` (or wrap in a new `binds { ... }` node).
            let after_end = if existing[end_marker..].starts_with('\n') {
                end_marker + 1
            } else {
                end_marker
            };
            let cleaned = format!("{}{}", &existing[..line_start], &existing[after_end..]);
            insert_niri_block_into_config(&cleaned, &indented_block)
        }
    } else {
        insert_niri_block_into_config(&existing, &indented_block)
    };

    // Top-level floating window-rule for the overlay popup windows is
    // upserted alongside the binds block — idempotent, so a config that
    // already carries the managed block stays `Unchanged`.
    let new_content = upsert_niri_window_rules(&new_content);

    if new_content == existing {
        return Ok(ApplyOutcome::Unchanged);
    }

    if !existing.is_empty() {
        let backup_ext = format!(
            "{}.bak",
            path.extension()
                .map(|e| e.to_string_lossy().into_owned())
                .unwrap_or_default()
        );
        let backup = path.with_extension(&backup_ext);
        std::fs::write(&backup, &existing)
            .map_err(|err| format!("cannot write backup {}: {err}", backup.display()))?;
    }

    std::fs::write(path, &new_content)
        .map_err(|err| format!("cannot write {}: {err}", path.display()))?;

    Ok(if existing.is_empty() {
        ApplyOutcome::Created
    } else if replaced_existing {
        ApplyOutcome::Replaced
    } else {
        ApplyOutcome::Appended
    })
}

/// Insert an indented managed block inside an existing `binds { ... }` node,
/// or append a new `binds { ... }` node when the file has none.
fn insert_niri_block_into_config(content: &str, indented_block: &str) -> String {
    if let Some((_, close_brace)) = find_niri_binds_span(content) {
        let prefix = &content[..close_brace];
        let suffix = &content[close_brace..];
        let mut out = String::with_capacity(content.len() + indented_block.len() + 8);
        out.push_str(prefix);
        if !prefix.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(indented_block);
        out.push('\n');
        out.push_str(suffix);
        out
    } else {
        let mut out = content.to_owned();
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        out.push_str("binds {\n");
        out.push_str(indented_block);
        out.push_str("\n}\n");
        out
    }
}

/// Which backend the running runtime selected (ADR-0007 tiers).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GlobalHotkeyCapability {
    /// Tier 1: native OS global hotkeys (`global-hotkey`).
    Native,
    /// Tier 2: XDG Desktop Portal GlobalShortcuts (`ashpd`).
    WaylandPortal,
    /// Tier 3: compositor configuration + `--trigger` IPC fallback.
    CompositorConfig {
        /// The compositor the snippet targets.
        session: DesktopSession,
    },
}

impl GlobalHotkeyCapability {
    /// Stable lowercase label for logs/settings display.
    pub fn label(&self) -> &'static str {
        match self {
            GlobalHotkeyCapability::Native => "native",
            GlobalHotkeyCapability::WaylandPortal => "wayland-portal",
            GlobalHotkeyCapability::CompositorConfig { .. } => "compositor-config",
        }
    }
}

/// Ordered tier attempt plan for a session kind (pure and unit-testable).
/// Linux Wayland skips Tier 1 and tries the portal first; X11 and the
/// desktop OSes try native first; Tier 3 is always the last-resort fallback.
pub fn tier_plan(session: DesktopSession) -> Vec<GlobalHotkeyCapability> {
    match session {
        DesktopSession::Windows | DesktopSession::MacOS => vec![GlobalHotkeyCapability::Native],
        DesktopSession::X11 => vec![
            GlobalHotkeyCapability::Native,
            GlobalHotkeyCapability::CompositorConfig { session },
        ],
        other => vec![
            GlobalHotkeyCapability::WaylandPortal,
            GlobalHotkeyCapability::CompositorConfig { session: other },
        ],
    }
}

/// What a rebind produced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RebindOutcome {
    /// Tier 1: the native manager re-registered these binding texts.
    Registered {
        /// Canonical binding texts now registered.
        bindings: Vec<String>,
    },
    /// Tier 3: regenerated compositor snippet, optionally applied.
    Snippets {
        /// Generated snippet (`None` when the session has no snippet format).
        snippet: Option<String>,
        /// Result of applying a Niri config block, when a config path exists.
        applied: Option<ApplyOutcome>,
    },
}

/// What [`GlobalHotkeyHandle::open_portal_config`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PortalConfigOutcome {
    /// Tier 2: the portal configuration dialog was requested from the user's
    /// desktop environment.
    ConfigurationDialogRequested,
    /// No portal is active on this tier/session; carries the reason.
    Unsupported(&'static str),
}

/// The native manager is shared through `Arc<GlobalHotkeyHandle>` handles
/// behind the runtime lock in `ipc_runtime`, and the upstream managers hold
/// raw platform handles (`HWND` on Windows, `CFMachPortRef` on macOS) that
/// are neither `Send` nor `Sync`. Wrap them on those platforms so
/// `Mutex<NativeState>` is `Send + Sync` and the static runtime slot compiles;
/// every access to the manager is serialized by `NativeHandle::state`'s `Mutex`
/// (never shared concurrently across threads).
///
/// Known follow-up (Windows/macOS): `global-hotkey` requires creating the
/// manager on the event-loop thread (Windows) or main thread (macOS), whereas
/// the current runtime still constructs it in `start_global_hotkey_runtime`.
/// Rewriting runtime thread ownership is tracked separately.
#[cfg(not(target_os = "linux"))]
struct SyncManager(GlobalHotKeyManager);

// SAFETY: Every access to the wrapped `GlobalHotKeyManager` is serialized by
// `NativeHandle::state`'s `Mutex`, so it is never used concurrently. (See the
// known follow-up above regarding Windows/macOS creator-thread requirements.)
#[cfg(not(target_os = "linux"))]
unsafe impl Send for SyncManager {}

#[cfg(not(target_os = "linux"))]
impl std::ops::Deref for SyncManager {
    type Target = GlobalHotKeyManager;

    fn deref(&self) -> &GlobalHotKeyManager {
        &self.0
    }
}

#[cfg(target_os = "linux")]
type ManagerSlot = GlobalHotKeyManager;
#[cfg(not(target_os = "linux"))]
type ManagerSlot = SyncManager;

struct NativeState {
    manager: ManagerSlot,
    hotkeys: Vec<HotKey>,
}

struct NativeHandle {
    /// Serializes `manager` (`unregister_all` / `register_all`) together with
    /// the registered `hotkeys` list. Lock order: always acquire `state`
    /// before `ids`.
    state: Mutex<NativeState>,
    ids: Arc<Mutex<HashMap<u32, TriggerCommand>>>,
}

/// Box the freshly created manager for the platform slot type.
fn into_manager_slot(manager: GlobalHotKeyManager) -> ManagerSlot {
    #[cfg(target_os = "linux")]
    {
        manager
    }
    #[cfg(not(target_os = "linux"))]
    {
        SyncManager(manager)
    }
}

#[cfg(target_os = "linux")]
type PortalSession = ashpd::desktop::Session<ashpd::desktop::global_shortcuts::GlobalShortcuts>;

#[cfg(target_os = "linux")]
struct PortalHandle {
    shortcuts: Arc<ashpd::desktop::global_shortcuts::GlobalShortcuts>,
    session: Arc<PortalSession>,
}

enum HandleInner {
    Native(Box<NativeHandle>),
    #[cfg(target_os = "linux")]
    Portal(Box<PortalHandle>),
    Compositor {
        session: DesktopSession,
        specs: Mutex<Vec<GlobalShortcutSpec>>,
    },
}

/// Handle for controlling the running hotkey runtime.
pub struct GlobalHotkeyHandle {
    capability: GlobalHotkeyCapability,
    inner: HandleInner,
    tx: UnboundedSender<TriggerCommand>,
}

impl GlobalHotkeyHandle {
    /// The tier the runtime selected at start.
    pub fn capability(&self) -> GlobalHotkeyCapability {
        self.capability
    }

    /// The Tier 3 binding snippet for the current specs (None for other tiers
    /// or session kinds without a config format).
    pub fn snippets(&self) -> Option<String> {
        match &self.inner {
            HandleInner::Compositor { session, specs } => {
                let guard = specs.lock().ok()?;
                compositor_snippet(*session, &guard)
            }
            _ => None,
        }
    }

    /// Bridge an existing `--trigger` IPC command onto the runtime channel
    /// (the Layer-3 glue forwards `IpcServer::accept_next_trigger` results
    /// here while Tier 3 is active).
    pub fn inject_trigger(&self, command: TriggerCommand) -> bool {
        self.tx.send(command).is_ok()
    }

    /// Re-register the shortcut set on the live runtime.
    ///
    /// * Tier 1: unregister/registers the native hotkeys in place.
    /// * Tier 2: portal bindings are user-owned once bound; rebind returns an
    ///   error pointing at [`GlobalHotkeyHandle::open_portal_config`].
    /// * Tier 3: regenerates the snippet and, for Niri, applies the managed
    ///   config block idempotently.
    pub fn rebind(&self, specs: Vec<GlobalShortcutSpec>) -> Result<RebindOutcome, String> {
        match &self.inner {
            HandleInner::Native(native) => {
                let hotkeys = native_hotkeys(&specs)?;
                let mut state = native
                    .state
                    .lock()
                    .map_err(|_| "native hotkey registry poisoned".to_owned())?;
                let _ = state.manager.unregister_all(&state.hotkeys);
                state
                    .manager
                    .register_all(&hotkeys)
                    .map_err(|err| format!("native rebind failed: {err:?}"))?;
                let bindings = specs.iter().map(GlobalShortcutSpec::binding_text).collect();
                let mut ids = native
                    .ids
                    .lock()
                    .map_err(|_| "native hotkey id map poisoned".to_owned())?;
                ids.clear();
                for (hotkey, spec) in hotkeys.iter().zip(specs.iter()) {
                    ids.insert(hotkey.id(), spec.command);
                }
                state.hotkeys = hotkeys;
                Ok(RebindOutcome::Registered { bindings })
            }
            #[cfg(target_os = "linux")]
            HandleInner::Portal(_) => Err(
                "portal shortcuts are user-owned once bound; open the portal configuration dialog instead"
                    .to_owned(),
            ),
            HandleInner::Compositor { session, specs: stored } => {
                let snippet = compositor_snippet(*session, &specs);
                let applied = match (&snippet, niri_config_path(*session)) {
                    (Some(snippet), Some(path)) if path.exists() => {
                        Some(apply_niri_config_block(&path, snippet)?)
                    }
                    _ => None,
                };
                *stored
                    .lock()
                    .map_err(|_| "compositor specs poisoned".to_owned())? = specs;
                Ok(RebindOutcome::Snippets { snippet, applied })
            }
        }
    }

    /// Ask the desktop environment to show its shortcut configuration UI.
    /// Tier 2 requests the portal's ConfigureShortcuts dialog; other tiers
    /// report `Unsupported` (Tier 3 users edit the snippet/config themselves).
    pub async fn open_portal_config(&self) -> Result<PortalConfigOutcome, String> {
        match &self.inner {
            #[cfg(target_os = "linux")]
            HandleInner::Portal(portal) => {
                use ashpd::desktop::global_shortcuts::ConfigureShortcutsOptions;
                portal
                    .shortcuts
                    .configure_shortcuts(
                        &portal.session,
                        None,
                        ConfigureShortcutsOptions::default(),
                    )
                    .await
                    .map(|_| PortalConfigOutcome::ConfigurationDialogRequested)
                    .map_err(|err| format!("portal configuration dialog failed: {err}"))
            }
            _ => Ok(PortalConfigOutcome::Unsupported(
                "no XDG portal GlobalShortcuts session is active on this tier",
            )),
        }
    }
}

fn niri_config_path(session: DesktopSession) -> Option<PathBuf> {
    if session != DesktopSession::Niri {
        return None;
    }
    resolve_compositor_config_path(
        session,
        std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from),
        std::env::var_os("HOME").map(PathBuf::from),
    )
}

fn native_ids_map(
    hotkeys: &[HotKey],
    specs: &[GlobalShortcutSpec],
) -> HashMap<u32, TriggerCommand> {
    hotkeys
        .iter()
        .zip(specs.iter())
        .map(|(hotkey, spec)| (hotkey.id(), spec.command))
        .collect()
}

fn native_hotkeys(specs: &[GlobalShortcutSpec]) -> Result<Vec<HotKey>, String> {
    let mut out = Vec::with_capacity(specs.len());
    for spec in specs {
        out.push(native_hotkey(spec).ok_or_else(|| {
            format!(
                "key '{}' is not representable as a native hotkey (letters/digits only)",
                spec.key
            )
        })?);
    }
    Ok(out)
}

/// The Layer-4 global hotkey runtime entry point (ADR-0007).
pub struct GlobalHotkeyRuntime;

impl GlobalHotkeyRuntime {
    /// Start the three-tier runtime for the given specs.
    ///
    /// Returns the selected [`GlobalHotkeyCapability`], the async trigger
    /// channel, and a [`GlobalHotkeyHandle`]. Tier selection follows
    /// [`tier_plan`]: native first on Windows/macOS/X11, portal first on
    /// Wayland, and Tier 3 compositor configuration as the always-available
    /// last resort (so a start never fails outright).
    ///
    /// Note: `global-hotkey` keeps one process-global event bridge; a process
    /// should run exactly one native-tier runtime.
    pub async fn start(
        specs: Vec<GlobalShortcutSpec>,
    ) -> (
        GlobalHotkeyCapability,
        UnboundedReceiver<TriggerCommand>,
        GlobalHotkeyHandle,
    ) {
        let session = detect_desktop_session_live();
        let (tx, rx) = unbounded_channel();
        for capability in tier_plan(session) {
            match capability {
                GlobalHotkeyCapability::Native => {
                    if let Some(handle) = start_native(&specs, tx.clone()) {
                        return (capability, rx, handle);
                    }
                }
                GlobalHotkeyCapability::WaylandPortal => {
                    #[cfg(target_os = "linux")]
                    {
                        let attempt = tokio::time::timeout(
                            std::time::Duration::from_secs(8),
                            start_portal(&specs, tx.clone()),
                        )
                        .await;
                        match attempt {
                            Ok(Ok(handle)) => return (capability, rx, handle),
                            Ok(Err(reason)) => {
                                tracing::debug!("portal global shortcuts unavailable: {reason}");
                            }
                            Err(_elapsed) => {
                                tracing::debug!("portal global shortcuts startup timed out");
                            }
                        }
                    }
                }
                GlobalHotkeyCapability::CompositorConfig { session } => {
                    let handle = GlobalHotkeyHandle {
                        capability,
                        inner: HandleInner::Compositor {
                            session,
                            specs: Mutex::new(specs),
                        },
                        tx,
                    };
                    return (capability, rx, handle);
                }
            }
        }
        // tier_plan always ends with CompositorConfig, so this is unreachable.
        let handle = GlobalHotkeyHandle {
            capability: GlobalHotkeyCapability::CompositorConfig { session },
            inner: HandleInner::Compositor {
                session,
                specs: Mutex::new(specs),
            },
            tx,
        };
        (handle.capability(), rx, handle)
    }

    /// Attempt to start the Tier-1 native global hotkey manager synchronously
    /// on the calling thread. Returns `None` on Wayland sessions or when
    /// native manager initialization/registration fails.
    pub fn start_native_sync(
        specs: Vec<GlobalShortcutSpec>,
    ) -> Option<(
        GlobalHotkeyCapability,
        UnboundedReceiver<TriggerCommand>,
        GlobalHotkeyHandle,
    )> {
        let session = detect_desktop_session_live();
        if session.is_wayland() {
            return None;
        }
        let (tx, rx) = unbounded_channel();
        let handle = start_native(&specs, tx)?;
        Some((handle.capability(), rx, handle))
    }
}

fn start_native(
    specs: &[GlobalShortcutSpec],
    tx: UnboundedSender<TriggerCommand>,
) -> Option<GlobalHotkeyHandle> {
    let manager = GlobalHotKeyManager::new().ok()?;
    let hotkeys = native_hotkeys(specs).ok()?;
    manager.register_all(&hotkeys).ok()?;
    let ids = Arc::new(Mutex::new(native_ids_map(&hotkeys, specs)));

    // One process-global forwarder thread: presses on registered native
    // hotkeys become TriggerCommand values on the runtime channel.
    static BRIDGE: std::sync::Once = std::sync::Once::new();
    BRIDGE.call_once(|| {
        let forward_ids = Arc::clone(&ids);
        let forward_tx = tx.clone();
        std::thread::spawn(move || {
            let receiver = global_hotkey::GlobalHotKeyEvent::receiver();
            while let Ok(event) = receiver.recv() {
                if event.state != HotKeyState::Pressed {
                    continue;
                }
                let command = forward_ids
                    .lock()
                    .ok()
                    .and_then(|map| map.get(&event.id).copied());
                if let Some(command) = command
                    && forward_tx.send(command).is_err()
                {
                    break;
                }
            }
        });
    });

    Some(GlobalHotkeyHandle {
        capability: GlobalHotkeyCapability::Native,
        inner: HandleInner::Native(Box::new(NativeHandle {
            state: Mutex::new(NativeState {
                manager: into_manager_slot(manager),
                hotkeys,
            }),
            ids,
        })),
        tx,
    })
}

#[cfg(target_os = "linux")]
async fn start_portal(
    specs: &[GlobalShortcutSpec],
    tx: UnboundedSender<TriggerCommand>,
) -> Result<GlobalHotkeyHandle, String> {
    use ashpd::desktop::CreateSessionOptions;
    use ashpd::desktop::global_shortcuts::{BindShortcutsOptions, GlobalShortcuts, NewShortcut};

    let connection = ashpd::zbus::Connection::session()
        .await
        .map_err(|err| format!("no session bus: {err}"))?;
    let shortcuts = Arc::new(
        GlobalShortcuts::with_connection(connection.clone())
            .await
            .map_err(|err| format!("GlobalShortcuts portal absent: {err}"))?,
    );
    let session = Arc::new(
        shortcuts
            .create_session(CreateSessionOptions::default())
            .await
            .map_err(|err| format!("portal session creation failed: {err}"))?,
    );

    let new_shortcuts: Vec<NewShortcut> = specs
        .iter()
        .map(|spec| {
            let binding = spec.binding_text();
            NewShortcut::new(
                spec.command.as_wire(),
                format!("Essencia {}", title_case(spec.command.as_wire())),
            )
            .preferred_trigger(Some(binding.as_str()))
        })
        .collect();
    let request = shortcuts
        .bind_shortcuts(
            session.as_ref(),
            &new_shortcuts,
            None,
            BindShortcutsOptions::default(),
        )
        .await
        .map_err(|err| format!("portal bind request failed: {err}"))?;
    request
        .response()
        .map_err(|err| format!("portal bind response failed: {err}"))?;

    let map: HashMap<String, TriggerCommand> = specs
        .iter()
        .map(|spec| (spec.command.as_wire().to_owned(), spec.command))
        .collect();
    let event_shortcuts = Arc::clone(&shortcuts);
    let event_tx = tx.clone();
    tokio::spawn(async move {
        use ashpd::zbus::export::futures_core::Stream as _;
        let Ok(stream) = event_shortcuts.receive_activated().await else {
            return;
        };
        let mut stream = std::pin::pin!(stream);
        let sender = event_tx;
        while let Some(activated) = std::future::poll_fn(|cx| stream.as_mut().poll_next(cx)).await {
            let Some(command) = map.get(activated.shortcut_id()).copied() else {
                continue;
            };
            if sender.send(command).is_err() {
                break;
            }
        }
    });

    Ok(GlobalHotkeyHandle {
        capability: GlobalHotkeyCapability::WaylandPortal,
        inner: HandleInner::Portal(Box::new(PortalHandle { shortcuts, session })),
        tx,
    })
}

#[cfg(not(target_os = "linux"))]
#[allow(dead_code)]
async fn start_portal(
    _specs: &[GlobalShortcutSpec],
    _tx: UnboundedSender<TriggerCommand>,
) -> Result<GlobalHotkeyHandle, String> {
    Err("the GlobalShortcuts portal requires Linux".to_owned())
}

#[cfg(test)]
mod tests {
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
        assert!(
            hyprland.contains("windowrulev2 = float, title:^(Essencia (Quick Capture|Search))$")
        );
        assert!(
            hyprland.contains("windowrulev2 = center, title:^(Essencia (Quick Capture|Search))$")
        );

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
        let via_home = resolve_compositor_config_path(
            DesktopSession::Sway,
            None,
            Some(PathBuf::from("/home/u")),
        );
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
        let dir =
            std::env::temp_dir().join(format!("oe-hotkeys-{tag}-{}-{nanos}", std::process::id()));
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
}
