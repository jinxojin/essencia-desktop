//! Settings destination: full-height GNOME HIG / Libadwaita two-pane
//! `NavigationSplitView` — a persistent left category rail (`PREFERENCES` /
//! `DEVICE & DATA`) with its own `52px` header bar beside a right detail pane
//! with a pinned `52px` header bar and centered `AdwClamp` (`660px`) scroll
//! body. Every card uses `adw::preferences_group` / `adw::boxed_list` so
//! headings sit outside above uniform `12px`-radius hairline cards. Styling is
//! delegated to Layer 2 primitives and `styles::*` — no inline style closures.

mod about;
mod appearance;
mod hotkeys;
mod local_models;
mod peer_sync;
mod storage;
mod tape;

use crate::app::{AppMessage, AppState, IconPack, SettingsTab, ThemeMode};
use crate::ui::components::adw;
use crate::ui::icons::UiIcon;
use crate::ui::motion::MotionState;
use crate::ui::theme::fonts::UI_FONT;
use crate::ui::theme::{parse_hex, spacing, styles, tokens_for, typography};
use iced::widget::{Column, Row, Space, column, container, rule, text};
use iced::{Element, Length, Padding};

use super::section_label;

/// Width of the persistent left Settings category rail.
const SETTINGS_RAIL_WIDTH: f32 = 220.0;
/// Readable maximum width of the Settings detail column beside the rail.
const SETTINGS_CONTENT_MAX_WIDTH: f32 = 660.0;
const DOWNLOAD_BAR_HEIGHT: f32 = 7.0;
const DOWNLOAD_BAR_PORTIONS: u16 = 200;

/// Clean Essential Yellow streaming-model download bar shared by Local AI and Tape tabs.
pub(super) fn download_progress_bar(
    mode: ThemeMode,
    fraction: f32,
) -> Element<'static, AppMessage> {
    let filled = ((fraction.clamp(0.0, 1.0) * DOWNLOAD_BAR_PORTIONS as f32).round() as u16)
        .min(DOWNLOAD_BAR_PORTIONS);
    let remaining = DOWNLOAD_BAR_PORTIONS - filled;
    let mut children: Vec<Element<'static, AppMessage>> = Vec::new();
    let inner_height = (DOWNLOAD_BAR_HEIGHT - 1.0).max(4.0);
    if filled > 0 {
        children.push(
            container(
                Space::new()
                    .width(Length::Fill)
                    .height(Length::Fixed(inner_height)),
            )
            .width(Length::FillPortion(filled))
            .height(Length::Fixed(inner_height))
            .style(styles::download_progress_fill_style(mode))
            .into(),
        );
    }
    if remaining > 0 {
        children.push(
            container(
                Space::new()
                    .width(Length::Fill)
                    .height(Length::Fixed(inner_height)),
            )
            .width(Length::FillPortion(remaining))
            .height(Length::Fixed(inner_height))
            .into(),
        );
    }
    container(Row::with_children(children))
        .width(Length::Fill)
        .height(Length::Fixed(DOWNLOAD_BAR_HEIGHT + 1.0))
        .padding(1.0)
        .style(styles::download_progress_track_style(mode))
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
        SettingsTab::LocalModels => UiIcon::Engine,
        SettingsTab::Hotkeys => UiIcon::Capture,
        SettingsTab::Tape => UiIcon::Microphone,
        SettingsTab::Storage => UiIcon::Floppy,
        SettingsTab::PeerSync => UiIcon::Sync,
        SettingsTab::About => UiIcon::About,
    }
}

fn rail_group<'a>(
    mode: ThemeMode,
    pack: IconPack,
    active_tab: SettingsTab,
    heading: &'static str,
    tabs: &[SettingsTab],
) -> Element<'a, AppMessage> {
    let mut items: Vec<Element<'a, AppMessage>> = vec![
        container(section_label(mode, heading))
            .padding([0.0, spacing::SMD])
            .into(),
    ];
    for &tab in tabs {
        items.push(
            adw::nav_row(
                mode,
                pack,
                tab_icon(tab),
                tab.label(),
                active_tab == tab,
                None,
                Some(AppMessage::SelectSettingsTab(Some(tab))),
            )
            .into(),
        );
    }
    Column::with_children(items)
        .spacing(spacing::XS)
        .width(Length::Fill)
        .into()
}

/// Settings: persistent two-pane layout with left category rail and capped
/// right detail pane. Settled-form delegation of [`settings_with_motion`].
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
    let active_tab = state.settings_tab.unwrap_or(SettingsTab::Appearance);

    let rail = container(
        column![
            adw::pane_header_bar(mode, "Settings", None, None),
            container(
                column![
                    rail_group(
                        mode,
                        pack,
                        active_tab,
                        "PREFERENCES",
                        &[
                            SettingsTab::Appearance,
                            SettingsTab::LocalModels,
                            SettingsTab::Hotkeys,
                            SettingsTab::Tape,
                        ],
                    ),
                    Space::new().height(spacing::SM),
                    rail_group(
                        mode,
                        pack,
                        active_tab,
                        "DEVICE & DATA",
                        &[
                            SettingsTab::Storage,
                            SettingsTab::PeerSync,
                            SettingsTab::About,
                        ],
                    ),
                ]
                .spacing(spacing::MD)
                .width(Length::Fill),
            )
            .padding(Padding {
                top: spacing::MD,
                right: spacing::SM,
                bottom: spacing::MD,
                left: spacing::SM,
            })
            .width(Length::Fill),
        ]
        .spacing(0.0)
        .width(Length::Fill)
        .height(Length::Fill),
    )
    .width(Length::Fixed(SETTINGS_RAIL_WIDTH))
    .height(Length::Fill)
    .style(styles::sidebar_pane_style(mode));

    let divider = rule::vertical(1).style(styles::divider_subtle_style(mode));

    let active_content: Element<'a, AppMessage> = match active_tab {
        SettingsTab::Appearance => appearance::appearance_section(state, motion).into(),
        SettingsTab::LocalModels => local_models::local_models_section(state),
        SettingsTab::Hotkeys => hotkeys::hotkeys_section(state, mode),
        SettingsTab::Tape => tape::tape_section(state),
        SettingsTab::Storage => storage::local_storage_section(state),
        SettingsTab::PeerSync => peer_sync::peer_sync_section_with_mascot(state, mascot_frame),
        SettingsTab::About => {
            let (about, support, licenses) = about::about_sections(state);
            column![about, support, licenses]
                .spacing(spacing::LG)
                .width(Length::Fill)
                .into()
        }
    };

    let detail_pane = column![
        adw::header_bar(mode, active_tab.label(), None, None),
        adw::clamp_scroll(mode, SETTINGS_CONTENT_MAX_WIDTH, active_content),
    ]
    .spacing(0.0)
    .width(Length::Fill)
    .height(Length::Fill);

    Row::with_children(vec![rail.into(), divider.into(), detail_pane.into()])
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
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
