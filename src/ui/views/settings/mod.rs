//! Settings destination: calm desktop-native two-pane layout — a persistent
//! left category rail (`PREFERENCES` / `DEVICE & DATA`) beside a capped
//! scrollable detail pane (`660px`). Shared helpers lock every card to a
//! single 14px SemiBold heading tier (`settings_card_header` /
//! `collapsible_card_header`), compact right-aligned segmented pills
//! (`segmented_pills`), aligned label/control rows (`setting_row`), and
//! dividers strictly between sibling rows. Styling is delegated to Layer 2
//! primitives and `styles::*` — no inline style closures.

mod about;
mod appearance;
mod hotkeys;
mod local_ai;
mod peer_sync;
mod storage;

use crate::app::{AppMessage, AppState, IconPack, SettingsTab, ThemeMode};
use crate::ui::components::controls::svg_icon;
use crate::ui::components::surfaces::{nav_item_appearance, surface_panel};
use crate::ui::icons::UiIcon;
use crate::ui::motion::MotionState;
use crate::ui::theme::fonts::{MONO_FONT, UI_FONT, UI_FONT_SEMIBOLD};
use crate::ui::theme::{
    highlight_fill, highlight_ink, parse_hex, spacing, styles, tokens_for, typography,
};
use iced::widget::scrollable::Direction as ScrollDirection;
use iced::widget::{Column, Row, Space, button, column, container, rule, scrollable, text};
use iced::{Alignment, Element, Length, Padding};

use super::section_label;

/// Width of the persistent left Settings category rail.
const SETTINGS_RAIL_WIDTH: f32 = 216.0;
/// Readable maximum width of the Settings detail column beside the rail.
const SETTINGS_CONTENT_MAX_WIDTH: f32 = 660.0;

/// Compact Settings card matching Mobile's `surface_panel` rhythm.
pub(super) fn settings_card<'a>(
    mode: ThemeMode,
    content: impl Into<Element<'a, AppMessage>>,
) -> iced::widget::Container<'a, AppMessage> {
    surface_panel(mode, content)
        .padding(spacing::MD)
        .width(Length::Fill)
}

/// Unified detail-card heading: sentence-case, 14px (`typography::BODY`)
/// SemiBold on `text_primary`, optional trailing control on the right.
pub(super) fn settings_card_header<'a>(
    mode: ThemeMode,
    title: &'static str,
    trailing: Option<Element<'a, AppMessage>>,
) -> Element<'a, AppMessage> {
    let tokens = tokens_for(mode);
    let mut row = Row::new()
        .push(
            text(title)
                .font(UI_FONT_SEMIBOLD)
                .size(typography::BODY)
                .color(parse_hex(tokens.text_primary))
                .width(Length::Fill),
        )
        .spacing(spacing::SM)
        .align_y(Alignment::Center);
    if let Some(trailing_el) = trailing {
        row = row.push(trailing_el);
    }
    row.width(Length::Fill).into()
}

/// Detail-card section title: unified 14px SemiBold on `text_primary`.
fn card_title<'a>(mode: ThemeMode, title: &'static str) -> Element<'a, AppMessage> {
    text(title)
        .font(UI_FONT_SEMIBOLD)
        .size(typography::BODY)
        .color(parse_hex(tokens_for(mode).text_primary))
        .width(Length::Fill)
        .into()
}

/// Detail-card supporting copy: full width under the card title.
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

/// Compact right-aligned segmented pill selector matching `Auto | GPU | CPU`.
pub(super) fn segmented_pills<'a>(
    mode: ThemeMode,
    options: Vec<(&'static str, bool, Option<AppMessage>)>,
) -> Element<'a, AppMessage> {
    let items: Vec<Element<'a, AppMessage>> = options
        .into_iter()
        .map(|(label, selected, on_press)| {
            if selected {
                container(
                    text(label)
                        .font(UI_FONT_SEMIBOLD)
                        .size(typography::SMALL)
                        .color(highlight_ink(mode))
                        .align_x(Alignment::Center),
                )
                .padding([spacing::XS, spacing::SMD])
                .align_x(Alignment::Center)
                .style(styles::state_badge_style(
                    highlight_ink(mode),
                    highlight_fill(mode),
                ))
                .into()
            } else {
                button(
                    text(label)
                        .font(UI_FONT_SEMIBOLD)
                        .size(typography::SMALL)
                        .align_x(Alignment::Center),
                )
                .padding([spacing::XS, spacing::SMD])
                .style(styles::pill_button_style(mode, false))
                .on_press_maybe(on_press)
                .into()
            }
        })
        .collect();
    Row::with_children(items)
        .align_y(Alignment::Center)
        .spacing(spacing::XS)
        .width(Length::Shrink)
        .into()
}

/// Aligned Settings row: title + optional description left, control right.
pub(super) fn setting_row<'a>(
    mode: ThemeMode,
    title: &'static str,
    description: Option<&'static str>,
    control: Element<'a, AppMessage>,
) -> Element<'a, AppMessage> {
    let tokens = tokens_for(mode);
    let mut left_items: Vec<Element<'a, AppMessage>> = vec![
        text(title)
            .font(UI_FONT_SEMIBOLD)
            .size(typography::BODY)
            .color(parse_hex(tokens.text_primary))
            .width(Length::Fill)
            .into(),
    ];
    if let Some(desc) = description {
        left_items.push(
            text(desc)
                .font(UI_FONT)
                .size(typography::SMALL)
                .color(parse_hex(tokens.text_secondary))
                .width(Length::Fill)
                .into(),
        );
    }
    Row::with_children(vec![
        Column::with_children(left_items)
            .spacing(2.0)
            .width(Length::Fill)
            .into(),
        control,
    ])
    .align_y(Alignment::Center)
    .spacing(spacing::MD)
    .width(Length::Fill)
    .into()
}

/// Full-row clickable disclosure header at the unified 14px SemiBold tier.
pub(super) fn collapsible_card_header<'a>(
    mode: ThemeMode,
    pack: IconPack,
    title: &'static str,
    subtitle: Option<String>,
    trailing: Option<String>,
    expanded: bool,
    on_press: AppMessage,
) -> Element<'a, AppMessage> {
    let tokens = tokens_for(mode);
    let mut left_items: Vec<Element<'a, AppMessage>> = vec![
        text(title)
            .font(UI_FONT_SEMIBOLD)
            .size(typography::BODY)
            .color(parse_hex(tokens.text_primary))
            .width(Length::Fill)
            .into(),
    ];
    if let Some(sub) = subtitle {
        left_items.push(
            text(sub)
                .font(UI_FONT)
                .size(typography::SMALL)
                .color(parse_hex(tokens.text_secondary))
                .width(Length::Fill)
                .into(),
        );
    }
    let mut row_items: Vec<Element<'a, AppMessage>> = vec![
        Column::with_children(left_items)
            .spacing(2.0)
            .width(Length::Fill)
            .into(),
    ];
    if let Some(trail) = trailing {
        row_items.push(
            text(trail)
                .font(MONO_FONT)
                .size(typography::CAPTION)
                .color(parse_hex(tokens.text_muted))
                .into(),
        );
    }
    row_items.push(svg_icon(
        pack,
        if expanded {
            UiIcon::ChevronDown
        } else {
            UiIcon::ChevronRight
        },
        false,
        16.0,
        parse_hex(tokens.text_muted),
    ));
    button(
        Row::with_children(row_items)
            .align_y(Alignment::Center)
            .spacing(spacing::MD)
            .width(Length::Fill),
    )
    .width(Length::Fill)
    .padding(0.0)
    .style(styles::ghost_button(mode))
    .on_press(on_press)
    .into()
}

fn tab_icon(tab: SettingsTab) -> UiIcon {
    match tab {
        SettingsTab::Appearance => UiIcon::Appearance,
        SettingsTab::LocalAi => UiIcon::Brain,
        SettingsTab::Hotkeys => UiIcon::Capture,
        SettingsTab::Storage => UiIcon::Floppy,
        SettingsTab::PeerSync => UiIcon::Sync,
        SettingsTab::About => UiIcon::About,
    }
}

#[allow(dead_code)]
fn tab_subtitle(tab: SettingsTab) -> &'static str {
    match tab {
        SettingsTab::Appearance => "Theme & icons",
        SettingsTab::LocalAi => "Models & engine",
        SettingsTab::Hotkeys => "Shortcuts, clipboard & reminders",
        SettingsTab::Storage => "Usage & backup",
        SettingsTab::PeerSync => "Pairing & devices",
        SettingsTab::About => "Version & support",
    }
}

fn rail_group<'a>(
    mode: ThemeMode,
    pack: IconPack,
    active_tab: SettingsTab,
    heading: &'static str,
    tabs: &[SettingsTab],
) -> Element<'a, AppMessage> {
    let tokens = tokens_for(mode);
    let mut items: Vec<Element<'a, AppMessage>> = vec![
        container(section_label(mode, heading))
            .padding([0.0, spacing::SM])
            .into(),
    ];
    for &tab in tabs {
        let active = active_tab == tab;
        let icon_color = if active {
            parse_hex(tokens.text_primary)
        } else {
            parse_hex(tokens.text_secondary)
        };
        let label_color = if active {
            parse_hex(tokens.text_primary)
        } else {
            parse_hex(tokens.text_secondary)
        };
        let label_font = if active { UI_FONT_SEMIBOLD } else { UI_FONT };
        let row_body = Row::with_children(vec![
            svg_icon(pack, tab_icon(tab), active, 17.0, icon_color),
            text(tab.label())
                .font(label_font)
                .size(typography::BODY)
                .color(label_color)
                .width(Length::Fill)
                .into(),
        ])
        .align_y(Alignment::Center)
        .spacing(spacing::SM);
        items.push(
            button(row_body)
                .width(Length::Fill)
                .padding([spacing::SM, spacing::SMD])
                .style(nav_item_appearance(mode, active))
                .on_press(AppMessage::SelectSettingsTab(Some(tab)))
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
    let tokens = tokens_for(mode);
    let active_tab = state.settings_tab.unwrap_or(SettingsTab::Appearance);

    let rail = container(
        column![
            container(
                text("Settings")
                    .font(UI_FONT_SEMIBOLD)
                    .size(typography::LG)
                    .color(parse_hex(tokens.text_display))
            )
            .padding([0.0, spacing::SM]),
            rail_group(
                mode,
                pack,
                active_tab,
                "PREFERENCES",
                &[
                    SettingsTab::Appearance,
                    SettingsTab::LocalAi,
                    SettingsTab::Hotkeys,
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
    .width(Length::Fixed(SETTINGS_RAIL_WIDTH))
    .height(Length::Fill)
    .padding(Padding {
        top: spacing::MD,
        right: spacing::SM,
        bottom: spacing::MD,
        left: spacing::SM,
    });

    let divider = rule::vertical(1).style(styles::divider_subtle_style(mode));

    let page_title = text(active_tab.label())
        .font(UI_FONT_SEMIBOLD)
        .size(typography::LG)
        .color(parse_hex(tokens.text_display));

    let active_content: Element<'a, AppMessage> = match active_tab {
        SettingsTab::Appearance => {
            let appearance = appearance::appearance_section(state, motion);
            column![page_title, appearance].spacing(spacing::MD).into()
        }
        SettingsTab::LocalAi => column![page_title, local_ai::local_ai_section(state)]
            .spacing(spacing::MD)
            .into(),
        SettingsTab::Hotkeys => column![page_title, hotkeys::hotkeys_section(state, mode)]
            .spacing(spacing::MD)
            .into(),
        SettingsTab::Storage => column![page_title, storage::local_storage_section(state)]
            .spacing(spacing::MD)
            .into(),
        SettingsTab::PeerSync => column![
            page_title,
            peer_sync::peer_sync_section_with_mascot(state, mascot_frame),
        ]
        .spacing(spacing::MD)
        .into(),
        SettingsTab::About => {
            let (about, support, licenses) = about::about_sections(state);
            column![page_title, about, support, licenses]
                .spacing(spacing::MD)
                .into()
        }
    };

    let detail_pane = scrollable(
        container(
            container(active_content)
                .width(Length::Fill)
                .max_width(SETTINGS_CONTENT_MAX_WIDTH),
        )
        .width(Length::Fill)
        .align_x(Alignment::Start)
        .padding(Padding {
            top: spacing::MD,
            right: spacing::LG,
            bottom: spacing::LG,
            left: spacing::LG,
        }),
    )
    .direction(ScrollDirection::Vertical(styles::thin_scrollbar()))
    .style(styles::scrollable_style_from_theme)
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
