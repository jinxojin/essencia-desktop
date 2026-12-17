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

mod about;
mod appearance;
mod hotkeys;
mod integrations;
mod local_ai;
mod peer_sync;
mod storage;

use crate::app::{AppMessage, AppState, SettingsTab, ThemeMode};
use crate::ui::components::controls::{ButtonVariant, action_button};
use crate::ui::components::surfaces::{divider_subtle, list_row_button, surface_panel};
use crate::ui::motion::MotionState;
use crate::ui::theme::fonts::{MONO_FONT, UI_FONT, UI_FONT_SEMIBOLD};
use crate::ui::theme::{parse_hex, spacing, tokens_for, typography};
use iced::widget::{Column, Row, column, text};
use iced::{Alignment, Element, Length};

use super::{scroll_body, section_label};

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

/// Plain busy readout while a backup request is in flight. Mobile dropped the
/// yellow pill here (2026-12-15 audit): the disabled controls carry the state,
/// the line only narrates it, and labels never swap.
fn busy_line<'a>(mode: ThemeMode, label: &'static str) -> Element<'a, AppMessage> {
    text(label)
        .font(UI_FONT)
        .size(typography::SMALL)
        .color(parse_hex(tokens_for(mode).text_secondary))
        .width(Length::Fill)
        .into()
}

/// Settings: appearance, MCP connection/sync, and about note. Settled-form
/// delegation of [`settings_with_motion`].
pub fn settings(state: &AppState) -> Element<'_, AppMessage> {
    settings_with_motion(state, &MotionState::from_state(state))
}

/// Settings with spring-animated appearance switches: the Extra dark (OLED)
/// pill tracks `motion.extra_dark_toggle` (interactive under a dark tier,
/// dimmed under Light mode) and the Reduce motion pill tracks
/// `motion.reduced_motion_toggle`, all dispatching the exact same app-core
/// messages as before. Theme itself is a Light/Dark pill selector that
/// dispatches `ToggleTheme` (its spring still drives the Extra dark switch's
/// dark-tier enablement).
pub fn settings_with_motion<'a>(
    state: &'a AppState,
    motion: &MotionState,
) -> Element<'a, AppMessage> {
    let mode = state.theme;
    let tokens = tokens_for(mode);
    let appearance = appearance::appearance_section(state, motion);
    let (about, licenses) = about::about_sections(state);

    match state.settings_tab {
        None => {
            let mut rows: Vec<Element<'a, AppMessage>> = vec![section_label(mode, "SETTINGS")];
            for (idx, tab) in SettingsTab::ALL.into_iter().enumerate() {
                if idx > 0 {
                    rows.push(divider_subtle(mode).into());
                }
                let subtitle = match tab {
                    SettingsTab::Appearance => {
                        "Theme, Extra dark (OLED), reduced motion, clipboard auto-detect, and task due reminders"
                    }
                    SettingsTab::LocalAi => "Engine mode, compute target, and model packs",
                    SettingsTab::Hotkeys => "Quick Capture tap/hold and workspace shortcuts",
                    SettingsTab::Storage => {
                        "Local SQLite database, reset sample data, and clear workspace"
                    }
                    SettingsTab::PeerSync => {
                        "Pair this device with ESSA pairing codes and manage paired devices"
                    }
                    SettingsTab::Integrations => "Optional Nothing Essential Space MCP connection",
                    SettingsTab::About => "Essencia version info and open-source licenses",
                };
                let row_body = Row::with_children(vec![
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
                    text("›")
                        .font(UI_FONT_SEMIBOLD)
                        .size(typography::MD)
                        .color(parse_hex(tokens.text_muted))
                        .into(),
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
            scroll_body(
                surface_panel(mode, Column::with_children(rows).spacing(spacing::SM))
                    .width(Length::Fill),
            )
        }
        Some(tab) => {
            let back_header = Row::with_children(vec![
                action_button(
                    mode,
                    ButtonVariant::Ghost,
                    "← Settings",
                    Some(AppMessage::SelectSettingsTab(None)),
                )
                .into(),
                text(tab.label())
                    .font(MONO_FONT)
                    .size(typography::CAPTION)
                    .color(parse_hex(tokens.text_muted))
                    .into(),
            ])
            .align_y(Alignment::Center)
            .spacing(spacing::MD);

            let active_content: Element<'a, AppMessage> = match tab {
                SettingsTab::Appearance => {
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
                SettingsTab::PeerSync => column![back_header, peer_sync::peer_sync_section(state)]
                    .spacing(spacing::MD)
                    .into(),
                SettingsTab::Integrations => {
                    column![back_header, integrations::mcp_connection_section(state)]
                        .spacing(spacing::MD)
                        .into()
                }
                SettingsTab::About => column![back_header, about, licenses]
                    .spacing(spacing::MD)
                    .into(),
            };
            scroll_body(active_content)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{ThemeMode, boot_with_theme, update};

    #[test]
    fn settings_constructs_in_every_load_state() {
        let mut state = boot_with_theme(ThemeMode::Dark);
        let _ = settings(&state);
        update(&mut state, AppMessage::SimulateLoading);
        let _ = settings(&state);
        update(&mut state, AppMessage::SimulateError("preview".to_owned()));
        let _ = settings(&state);
        update(&mut state, AppMessage::SimulateEmpty);
        let _ = settings(&state);
        update(&mut state, AppMessage::DismissError);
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
