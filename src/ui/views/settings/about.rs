//! Settings destination (Task 4D; split out of `secondary` in Task 4I-2):
//! card-based tabs mirroring Mobile's `Settings*Page.kt` rhythm — sentence-case
//! card titles (`card_title`/`card_description`), `divider_subtle` groupings,
//! and one subject per `surface_panel` card — while preserving every
//! Desktop-specific control: theme pills, Extra dark (OLED), Reduce motion,
//! Clipboard auto-detect, Task due reminders, hotkey/Global shortcut rebinds,
//! SQLite storage with backup/export/import and workspace reset, Peer Sync
//! pairing/LAN/UFW helpers, Essential MCP integration, and About licenses.
//! Load-state preview controls are showcase-only (examples/design_showcase.rs),
//! never rendered here. Styling is delegated to Layer 2 primitives and
//! `styles::*` — no inline style closures. The Extra dark (OLED) and Reduce
//! motion switches are spring-animated pills driven by
//! `MotionState::extra_dark_toggle` / `reduced_motion_toggle`; theme is a
//! Light/Dark pill selector that dispatches `ToggleTheme`.

use crate::app::{AppMessage, AppState, ViewLoadState};
use crate::ui::components::feedback::copyable_error_banner;
use crate::ui::components::surfaces::{divider_subtle, surface_panel};
use crate::ui::theme::fonts::{MONO_FONT, UI_FONT};
use crate::ui::theme::{parse_hex, spacing, tokens_for, typography};
use crate::ui::views::meta_pair;
use iced::widget::{column, text};
use iced::{Element, Length};

use super::{card_description, card_title};

/// One-line version readout for Settings → About: the desktop app version
/// beside the shared `essencia-core` version (carried in state from
/// Layer 5's `CORE_VERSION` re-export, never hardcoded here).
fn about_version_line(app_version: &str, core_version: &str) -> String {
    format!("Essencia {app_version} · Core {core_version}")
}

/// Settings → About license index: the direct `Cargo.toml` crates grouped by
/// their SPDX string. `THIRD_PARTY_NOTICES.md` at the repo root stays the
/// version-pinned source of truth (generated from `Cargo.lock`); this card is
/// only the short summary shown in the UI, and the test
/// `about_license_card_matches_the_third_party_notices_file` proves the two
/// never drift.
const OPEN_SOURCE_LICENSE_ROWS: [(&str, &str); 6] = [
    (
        "Essencia · essencia-core · essencia-transport",
        "GPL-3.0-or-later",
    ),
    ("iced · tokio · tracing · tracing-subscriber · ashpd", "MIT"),
    (
        "sqlx · serde · serde_json · chrono · url · base64 · sha2 · qrcode · reqwest · iroh · keyring · arboard",
        "MIT OR Apache-2.0",
    ),
    ("global-hotkey · mdns-sd · uuid", "Apache-2.0 OR MIT"),
    ("cpal", "Apache-2.0"),
    ("Geist · Geist Mono · Doto · Newsreader", "OFL-1.1"),
];

/// What this app itself is under, in one sentence, with the pointer to the
/// full notices file (copyleft first — the user's rights before the credits).
fn open_source_headline() -> String {
    "Essencia is distributed under GPL-3.0-or-later. The full, version-pinned third-party list (including the transitive graph) lives in THIRD_PARTY_NOTICES.md at the repository root, kept in sync with Cargo.lock.".to_owned()
}

/// Mono pointer to the three files a recipient needs for compliance.
fn open_source_reference() -> String {
    "Full list: THIRD_PARTY_NOTICES.md · license text: LICENSE · pinned versions: Cargo.lock"
        .to_owned()
}

fn about_card<'a>(state: &'a AppState) -> Element<'a, AppMessage> {
    let mode = state.theme;
    let tokens = tokens_for(mode);
    let note: Element<'_, AppMessage> = match &state.load_state {
        ViewLoadState::Error(message) => {
            copyable_error_banner(mode, message, AppMessage::CopyToClipboard(message.clone()))
        }
        _ => text("").into(),
    };
    surface_panel(
        mode,
        column![
            card_title(mode, "Essencia"),
            text(about_version_line(state.app_version, state.core_version))
                .font(MONO_FONT)
                .size(typography::CAPTION)
                .color(parse_hex(tokens.text_secondary))
                .width(Length::Fill),
            card_description(
                mode,
                "Essencia is an independent, local-first, GPL-3.0-or-later desktop client: captures, derived tasks, collections, and local AI run on this machine with no cloud requirement or affiliation with Nothing Technology Ltd.",
            ),
            note,
        ]
        .spacing(spacing::SM),
    )
    .width(Length::Fill)
    .into()
}

fn licenses_card<'a>(state: &'a AppState) -> Element<'a, AppMessage> {
    let mode = state.theme;
    let tokens = tokens_for(mode);
    let license_rows: Vec<Element<'_, AppMessage>> = OPEN_SOURCE_LICENSE_ROWS
        .iter()
        .map(|(names, spdx)| meta_pair(mode, (*names).to_owned(), (*spdx).to_owned()).into())
        .collect();
    surface_panel(
        mode,
        column![
            card_title(mode, "Open-source licenses"),
            text(open_source_headline())
                .font(UI_FONT)
                .size(typography::SMALL)
                .color(parse_hex(tokens.text_secondary))
                .width(Length::Fill),
            divider_subtle(mode),
        ]
        .extend(license_rows)
        .push(divider_subtle(mode))
        .push(
            text(open_source_reference())
                .font(MONO_FONT)
                .size(typography::CAPTION)
                .color(parse_hex(tokens.text_muted))
                .width(Length::Fill),
        )
        .spacing(spacing::SM),
    )
    .width(Length::Fill)
    .into()
}

pub(super) fn about_sections<'a>(
    state: &'a AppState,
) -> (Element<'a, AppMessage>, Element<'a, AppMessage>) {
    (about_card(state), licenses_card(state))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{SettingsTab, boot_with_theme};
    use crate::ui::views::settings::settings;

    #[test]
    fn about_version_line_pairs_app_and_core_versions() {
        assert_eq!(
            about_version_line("0.1.0", "1.0.0"),
            "Essencia 0.1.0 · Core 1.0.0"
        );
        // The boot state's carried versions feed the same line (parity
        // with Layer 5's CORE_VERSION is asserted in the app core tests).
        let state = boot_with_theme(crate::app::ThemeMode::Light);
        assert_eq!(
            about_version_line(state.app_version, state.core_version),
            format!("Essencia {} · Core 1.0.0", env!("CARGO_PKG_VERSION"))
        );
        // Settings (About tab included) still constructs cleanly.
        let _ = settings(&state);
    }

    #[test]
    fn about_license_card_matches_the_third_party_notices_file() {
        // The Settings → About card is only an index; THIRD_PARTY_NOTICES.md is
        // the version-pinned source of truth. Embedded at compile time so a
        // missing or renamed notices file fails the test, not just the card.
        let notices = include_str!("../../../../THIRD_PARTY_NOTICES.md");
        assert!(
            notices.contains("GPL-3.0-or-later"),
            "notices must state Essencia's own license"
        );

        let headline = open_source_headline();
        assert!(headline.contains("GPL-3.0-or-later"));
        assert!(headline.contains("THIRD_PARTY_NOTICES.md"));
        assert!(open_source_reference().contains("THIRD_PARTY_NOTICES.md"));

        // Copyleft first, then the permissive groups.
        assert_eq!(
            OPEN_SOURCE_LICENSE_ROWS[0].0,
            "Essencia · essencia-core · essencia-transport"
        );
        assert_eq!(OPEN_SOURCE_LICENSE_ROWS[0].1, "GPL-3.0-or-later");

        // Every crate and SPDX string the card shows is documented upstream,
        // so the card can never advertise a license the notices file lacks.
        for (names, spdx) in OPEN_SOURCE_LICENSE_ROWS.iter() {
            assert!(
                notices.contains(spdx),
                "notices must document the SPDX string '{spdx}'"
            );
            for crate_name in names.split(" · ") {
                assert!(
                    notices.contains(crate_name),
                    "notices must document '{crate_name}'"
                );
            }
        }

        // The About tab with the licenses card renders cleanly in every mode.
        for mode in [
            crate::app::ThemeMode::Light,
            crate::app::ThemeMode::Dark,
            crate::app::ThemeMode::ExtraDark,
        ] {
            let mut state = boot_with_theme(mode);
            state.settings_tab = Some(SettingsTab::About);
            let _ = settings(&state);
        }
    }
}
