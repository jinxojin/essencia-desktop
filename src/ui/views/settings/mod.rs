//! Settings destination: card-based tabs mirroring Mobile's `Settings*Page.kt`
//! rhythm — sentence-case card titles (`card_title`/`card_description`),
//! `divider_subtle` groupings, and one subject per `surface_panel` card — while
//! preserving every Desktop-specific control: theme and icon-style pills, Extra
//! dark (OLED), Reduce motion, Clipboard auto-detect, Task due reminders,
//! hotkey/Global shortcut rebinds, SQLite storage with backup/export/import and
//! workspace clear, Peer Sync pairing/LAN/UFW helpers, and About licenses +
//! support card. Styling is delegated to Layer 2 primitives and `styles::*` —
//! no inline style closures.

mod about;
mod appearance;
mod hotkeys;
mod local_ai;
mod peer_sync;
mod storage;

use crate::app::{AppMessage, AppState, SettingsTab, ThemeMode};
use crate::ui::components::controls::svg_icon;
use crate::ui::components::surfaces::{
    divider_subtle, list_row_button, page_header, surface_panel,
};
use crate::ui::icons::UiIcon;
use crate::ui::motion::MotionState;
use crate::ui::theme::fonts::{UI_FONT, UI_FONT_SEMIBOLD};
use crate::ui::theme::{parse_hex, spacing, styles, tokens_for, typography};
use iced::widget::{Column, Row, button, column, text};
use iced::{Alignment, Element, Length};

use super::scroll_body;

/// Detail-card section title (Mobile's `SettingsCardTitle`,
/// `SettingsParts.kt`): sentence-case, body SemiBold on `text_primary`. Every
/// Settings card leads with this instead of an ALL-CAPS `section_label`.
fn card_title<'a>(mode: ThemeMode, title: &'static str) -> Element<'a, AppMessage> {
    text(title)
        .font(UI_FONT_SEMIBOLD)
        .size(typography::BODY)
        .color(parse_hex(tokens_for(mode).text_primary))
        .width(Length::Fill)
        .into()
}

/// Detail-card supporting copy (Mobile's `SettingsCardDescription`): full
/// width under the card title in `text_secondary`.
fn card_description<'a>(mode: ThemeMode, body: &'static str) -> Element<'a, AppMessage> {
    text(body)
        .font(UI_FONT)
        .size(typography::SMALL)
        .color(parse_hex(tokens_for(mode).text_secondary))
        .width(Length::Fill)
        .into()
}

/// Plain busy readout while a backup or sync request is in flight.
fn busy_line<'a>(mode: ThemeMode, label: &'static str) -> Element<'a, AppMessage> {
    text(label)
        .font(UI_FONT)
        .size(typography::SMALL)
        .color(parse_hex(tokens_for(mode).text_secondary))
        .width(Length::Fill)
        .into()
}

fn tab_icon(tab: SettingsTab) -> UiIcon {
    match tab {
        SettingsTab::Appearance => UiIcon::Appearance,
        SettingsTab::LocalAi => UiIcon::Brain,
        SettingsTab::Hotkeys => UiIcon::Keyboard,
        SettingsTab::Storage => UiIcon::Floppy,
        SettingsTab::PeerSync => UiIcon::Sync,
        SettingsTab::About => UiIcon::About,
    }
}

/// Settings: appearance, local AI, storage, peer sync, and about note.
/// Settled-form delegation of [`settings_with_motion`].
pub fn settings(state: &AppState) -> Element<'_, AppMessage> {
    settings_with_motion(state, &MotionState::from_state(state))
}

/// Settings with spring-animated appearance switches (mascot frame defaults
/// to `0`; see [`settings_with_motion_and_mascot`] for animated mascot views).
pub fn settings_with_motion<'a>(
    state: &'a AppState,
    motion: &MotionState,
) -> Element<'a, AppMessage> {
    settings_with_motion_and_mascot(state, motion, 0)
}

/// Settings with spring-animated appearance switches and animated Pica mascot
/// frame (used by Peer Sync empty state).
pub fn settings_with_motion_and_mascot<'a>(
    state: &'a AppState,
    motion: &MotionState,
    mascot_frame: u8,
) -> Element<'a, AppMessage> {
    let mode = state.theme;
    let pack = state.icon_pack;
    let tokens = tokens_for(mode);

    match state.settings_tab {
        None => {
            let mut rows: Vec<Element<'a, AppMessage>> = Vec::new();
            for (idx, tab) in SettingsTab::ALL.into_iter().enumerate() {
                if idx > 0 {
                    rows.push(divider_subtle(mode).into());
                }
                let subtitle = match tab {
                    SettingsTab::Appearance => {
                        "Theme, icon style, Extra dark (OLED), motion, and reminders"
                    }
                    SettingsTab::LocalAi => "Models, speech recognition, engine, and files",
                    SettingsTab::Hotkeys => "Quick Capture tap/hold and workspace shortcuts",
                    SettingsTab::Storage => "Database, media, and backups",
                    SettingsTab::PeerSync => {
                        "Pair this device with ESSA pairing codes and manage paired devices"
                    }
                    SettingsTab::About => {
                        "Essencia version info, support, and open-source licenses"
                    }
                };
                let row_body = Row::with_children(vec![
                    svg_icon(
                        pack,
                        tab_icon(tab),
                        false,
                        20.0,
                        parse_hex(tokens.text_secondary),
                    ),
                    column![
                        text(tab.label())
                            .font(UI_FONT_SEMIBOLD)
                            .size(typography::BODY)
                            .color(parse_hex(tokens.text_display)),
                        text(subtitle)
                            .font(UI_FONT)
                            .size(typography::CAPTION)
                            .color(parse_hex(tokens.text_muted)),
                    ]
                    .spacing(spacing::XS)
                    .width(Length::Fill)
                    .into(),
                    svg_icon(
                        pack,
                        UiIcon::ChevronRight,
                        false,
                        16.0,
                        parse_hex(tokens.text_muted),
                    ),
                ])
                .align_y(Alignment::Center)
                .spacing(spacing::MD);
                rows.push(list_row_button(
                    mode,
                    false,
                    row_body,
                    Some(AppMessage::SelectSettingsTab(Some(tab))),
                ));
            }
            let content = column![
                page_header(mode, "Settings", None),
                surface_panel(mode, Column::with_children(rows).spacing(spacing::SM))
                    .width(Length::Fill),
            ]
            .spacing(spacing::MD)
            .width(Length::Fill);
            scroll_body(content)
        }
        Some(tab) => {
            let back_btn = button(
                Row::with_children(vec![
                    svg_icon(
                        pack,
                        UiIcon::ArrowBack,
                        false,
                        16.0,
                        parse_hex(tokens.text_secondary),
                    ),
                    text("Settings")
                        .font(UI_FONT_SEMIBOLD)
                        .size(typography::SMALL)
                        .color(parse_hex(tokens.text_secondary))
                        .into(),
                ])
                .align_y(Alignment::Center)
                .spacing(spacing::XS),
            )
            .padding([spacing::XS, spacing::SM])
            .style(styles::ghost_button(mode))
            .on_press(AppMessage::SelectSettingsTab(None));

            let back_header = Row::with_children(vec![
                back_btn.into(),
                text(tab.label())
                    .font(UI_FONT_SEMIBOLD)
                    .size(typography::LG)
                    .color(parse_hex(tokens.text_display))
                    .into(),
            ])
            .align_y(Alignment::Center)
            .spacing(spacing::MD);

            let active_content: Element<'a, AppMessage> = match tab {
                SettingsTab::Appearance => {
                    let appearance = appearance::appearance_section(state, motion);
                    column![back_header, appearance].spacing(spacing::MD).into()
                }
                SettingsTab::LocalAi => column![back_header, local_ai::local_ai_section(state)]
                    .spacing(spacing::MD)
                    .into(),
                SettingsTab::Hotkeys => column![back_header, hotkeys::hotkeys_section(state, mode)]
                    .spacing(spacing::MD)
                    .into(),
                SettingsTab::Storage => column![back_header, storage::local_storage_section(state)]
                    .spacing(spacing::MD)
                    .into(),
                SettingsTab::PeerSync => column![
                    back_header,
                    peer_sync::peer_sync_section_with_mascot(state, mascot_frame),
                ]
                .spacing(spacing::MD)
                .into(),
                SettingsTab::About => {
                    let (about, support, licenses) = about::about_sections(state);
                    column![back_header, about, support, licenses]
                        .spacing(spacing::MD)
                        .into()
                }
            };
            scroll_body(active_content)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{ThemeMode, ViewLoadState, boot_with_theme, update};

    #[test]
    fn settings_constructs_in_every_load_state() {
        let mut state = boot_with_theme(ThemeMode::Dark);
        let _ = settings(&state);
        state.load_state = ViewLoadState::Loading;
        let _ = settings(&state);
        state.load_state = ViewLoadState::Error("preview".to_owned());
        let _ = settings(&state);
        state.load_state = ViewLoadState::Empty;
        let _ = settings(&state);
        state.load_state = ViewLoadState::Ready;
        let _ = settings(&state);
    }

    #[test]
    fn settings_submenu_constructs_every_tab_in_all_themes() {
        for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark] {
            let mut state = boot_with_theme(mode);
            assert_eq!(state.settings_tab, None);
            let _ = settings(&state);
            for tab in SettingsTab::ALL {
                update(&mut state, AppMessage::SelectSettingsTab(Some(tab)));
                assert_eq!(state.settings_tab, Some(tab));
                let _ = settings(&state);
            }
            update(&mut state, AppMessage::SelectSettingsTab(None));
            assert_eq!(state.settings_tab, None);
        }
    }
}
