//! Settings → About tab: brand mark with version and source URL, voluntary
//! Support Essencia Bitcoin tip card, and open-source license index.

use crate::app::{AppMessage, AppState, ViewLoadState};
use crate::ui::components::adw;
use crate::ui::components::feedback::{compact_copy_icon_button, copyable_error_banner};
use crate::ui::icons::pica_brand_bytes;
use crate::ui::theme::fonts::{MONO_FONT, UI_FONT, UI_FONT_SEMIBOLD};
use crate::ui::theme::{parse_hex, spacing, styles, tokens_for, typography};
use crate::ui::views::meta_pair;
use iced::widget::{Column, Row, button, column, container, svg, svg::Handle as SvgHandle, text};
use iced::{Alignment, Element, Length};

const SOURCE_CODE_URL: &str = "https://github.com/jinxojin/essencia-desktop";
const NOTICES_URL: &str =
    "https://github.com/jinxojin/essencia-desktop/blob/main/THIRD_PARTY_NOTICES.md";
const KOFI_URL: &str = "https://ko-fi.com/essencia";
const BITCOIN_ADDRESS: &str = "bc1qzl5k6fcvt8ddu87gcuz34vhrfs0yzym0mnxhqf";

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
        "sqlx · serde · serde_json · chrono · base64 · sha2 · qrcode · reqwest · iroh · keyring · arboard",
        "MIT OR Apache-2.0",
    ),
    ("global-hotkey · mdns-sd · uuid", "Apache-2.0 OR MIT"),
    ("cpal", "Apache-2.0"),
    ("Geist · Geist Mono · Doto · Newsreader", "OFL-1.1"),
];

/// What this app itself is under, in one sentence, with the pointer to the
/// full notices file (copyleft first — the user's rights before the credits).
#[cfg(test)]
fn open_source_headline() -> String {
    "GPL-3.0-or-later · full list: THIRD_PARTY_NOTICES.md, pinned to Cargo.lock.".to_owned()
}

/// Mono pointer to the three files a recipient needs for compliance.
fn open_source_reference() -> String {
    "Full list: THIRD_PARTY_NOTICES.md · license text: LICENSE · pinned versions: Cargo.lock"
        .to_owned()
}

fn about_card<'a>(state: &'a AppState) -> Element<'a, AppMessage> {
    let mode = state.theme;
    let tokens = tokens_for(mode);

    let brand_mark = svg(SvgHandle::from_memory(pica_brand_bytes(mode)))
        .width(48.0)
        .height(48.0);

    let header_row = Row::with_children(vec![
        brand_mark.into(),
        column![
            text("Essencia")
                .font(UI_FONT_SEMIBOLD)
                .size(typography::LG)
                .color(parse_hex(tokens.text_display)),
            text(about_version_line(state.app_version, state.core_version))
                .font(MONO_FONT)
                .size(typography::CAPTION)
                .color(parse_hex(tokens.text_secondary))
                .width(Length::Fill),
        ]
        .spacing(spacing::XS)
        .width(Length::Fill)
        .into(),
    ])
    .align_y(Alignment::Center)
    .spacing(spacing::MD);

    let mut body: Vec<Element<'a, AppMessage>> = vec![
        header_row.into(),
        text(
            "Independent, local-first, GPL-3.0-or-later · no cloud required · no affiliation with Nothing Technology Ltd.",
        )
        .font(UI_FONT)
        .size(typography::SMALL)
        .color(parse_hex(tokens.text_secondary))
        .width(Length::Fill)
        .into(),
    ];

    if let ViewLoadState::Error(message) = &state.load_state {
        body.push(copyable_error_banner(
            mode,
            message,
            AppMessage::CopyToClipboard(message.clone()),
        ));
    }

    container(Column::with_children(body).spacing(spacing::SM))
        .padding(spacing::LG)
        .width(Length::Fill)
        .style(styles::boxed_list_style(mode))
        .into()
}

fn support_card<'a>(state: &'a AppState) -> Element<'a, AppMessage> {
    let mode = state.theme;
    let pack = state.icon_pack;

    adw::preferences_group(
        mode,
        "Support Essencia",
        Some(
            "Essencia is free and open source with no ads or paid features. Voluntary tips help fund development."
                .into(),
        ),
        None,
        vec![
            adw::property_row_button(
                mode,
                "Ko-fi",
                KOFI_URL,
                true,
                None,
                adw::RowCorners::Top,
                AppMessage::OpenExternalUrl(KOFI_URL.to_owned()),
            ),
            adw::property_row(
                mode,
                "Bitcoin (on-chain)",
                BITCOIN_ADDRESS,
                true,
                Some(compact_copy_icon_button(
                    mode,
                    pack,
                    Some(AppMessage::CopyToClipboard(BITCOIN_ADDRESS.to_owned())),
                )),
                None,
            ),
        ],
    )
}

fn licenses_card<'a>(state: &'a AppState) -> Element<'a, AppMessage> {
    let mode = state.theme;
    let pack = state.icon_pack;
    let tokens = tokens_for(mode);
    let expanded = state.about_licenses_expanded;

    let mut license_nested: Vec<Element<'_, AppMessage>> = OPEN_SOURCE_LICENSE_ROWS
        .iter()
        .map(|(names, spdx)| {
            container(meta_pair(mode, (*names).to_owned(), (*spdx).to_owned()))
                .padding([spacing::SM, adw::ROW_PAD_X])
                .width(Length::Fill)
                .into()
        })
        .collect();
    license_nested.push(
        container(
            text(open_source_reference())
                .font(MONO_FONT)
                .size(typography::CAPTION)
                .color(parse_hex(tokens.text_muted))
                .width(Length::Fill),
        )
        .padding([spacing::SM, adw::ROW_PAD_X])
        .width(Length::Fill)
        .into(),
    );
    license_nested.push(
        container(
            Row::with_children(vec![
                button(
                    text("THIRD_PARTY_NOTICES.md")
                        .font(MONO_FONT)
                        .size(typography::CAPTION)
                        .color(parse_hex(tokens.text_primary))
                        .align_y(Alignment::Center)
                        .width(Length::Fill),
                )
                .padding([spacing::XS, spacing::SM])
                .style(styles::ghost_button(mode))
                .on_press(AppMessage::OpenExternalUrl(NOTICES_URL.to_owned()))
                .into(),
                compact_copy_icon_button(
                    mode,
                    pack,
                    Some(AppMessage::CopyToClipboard(NOTICES_URL.to_owned())),
                ),
            ])
            .align_y(Alignment::Center)
            .spacing(spacing::SM)
            .width(Length::Fill),
        )
        .padding([spacing::SM, adw::ROW_PAD_X])
        .width(Length::Fill)
        .into(),
    );

    adw::preferences_group(
        mode,
        "Project",
        None,
        None,
        vec![
            adw::property_row_button(
                mode,
                "Source code",
                SOURCE_CODE_URL,
                true,
                None,
                adw::RowCorners::Top,
                AppMessage::OpenExternalUrl(SOURCE_CODE_URL.to_owned()),
            ),
            adw::expander_row(
                mode,
                pack,
                "Open-source licenses",
                Some("GPL-3.0-or-later".into()),
                None,
                expanded,
                adw::RowCorners::Bottom,
                AppMessage::ToggleAboutLicenses,
                license_nested,
            ),
        ],
    )
}

pub(super) fn about_sections<'a>(
    state: &'a AppState,
) -> (
    Element<'a, AppMessage>,
    Element<'a, AppMessage>,
    Element<'a, AppMessage>,
) {
    (about_card(state), support_card(state), licenses_card(state))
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
        let state = boot_with_theme(crate::app::ThemeMode::Light);
        assert_eq!(
            about_version_line(state.app_version, state.core_version),
            format!("Essencia {} · Core 1.0.0", env!("CARGO_PKG_VERSION"))
        );
        let _ = settings(&state);
    }

    #[test]
    fn about_bitcoin_address_matches_canonical_value() {
        assert_eq!(
            BITCOIN_ADDRESS,
            "bc1qzl5k6fcvt8ddu87gcuz34vhrfs0yzym0mnxhqf"
        );
    }

    #[test]
    fn about_license_card_matches_the_third_party_notices_file() {
        let notices = include_str!("../../../../THIRD_PARTY_NOTICES.md");
        assert!(
            notices.contains("GPL-3.0-or-later"),
            "notices must state Essencia's own license"
        );

        let headline = open_source_headline();
        assert!(headline.contains("GPL-3.0-or-later"));
        assert!(headline.contains("THIRD_PARTY_NOTICES.md"));
        assert!(open_source_reference().contains("THIRD_PARTY_NOTICES.md"));

        assert_eq!(
            OPEN_SOURCE_LICENSE_ROWS[0].0,
            "Essencia · essencia-core · essencia-transport"
        );
        assert_eq!(OPEN_SOURCE_LICENSE_ROWS[0].1, "GPL-3.0-or-later");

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

        for mode in [
            crate::app::ThemeMode::Light,
            crate::app::ThemeMode::Dark,
            crate::app::ThemeMode::ExtraDark,
        ] {
            let mut state = boot_with_theme(mode);
            state.settings_tab = Some(SettingsTab::About);
            assert!(!state.about_licenses_expanded);
            let _ = settings(&state);
            crate::app::update(&mut state, AppMessage::ToggleAboutLicenses);
            assert!(state.about_licenses_expanded);
            let _ = settings(&state);
            crate::app::update(&mut state, AppMessage::ToggleAboutLicenses);
            assert!(!state.about_licenses_expanded);
        }
    }
}
