//! Settings → Appearance tab: visual preferences only — Theme (Light / Dark +
//! Extra dark OLED) and Interface (Icon style + Reduce motion). Capture and
//! reminder toggles live in Settings → Capture.

use crate::app::{AppMessage, AppState, IconPack};
use crate::ui::components::controls::{animated_toggle_switch, animated_toggle_switch_inert};
use crate::ui::components::surfaces::divider_subtle;
use crate::ui::motion::MotionState;
use crate::ui::theme::fonts::{UI_FONT, UI_FONT_SEMIBOLD};
use crate::ui::theme::{parse_hex, spacing, styles, tokens_for, typography};
use iced::widget::{Column, Row, column, text};
use iced::{Alignment, Element, Length};

use super::{segmented_pills, setting_row, settings_card, settings_card_header};

pub(super) fn appearance_section<'a>(
    state: &'a AppState,
    motion: &MotionState,
) -> Column<'a, AppMessage> {
    let mode = state.theme;
    let tokens = tokens_for(mode);

    // Extra dark (OLED) switch: interactive while a dark tier is active;
    // while Light mode is on the row is inert — the switch renders disabled
    // (0.5 alpha, no press handler) and ToggleExtraDark is never dispatched.
    let extra_switch: Element<'a, AppMessage> = if state.theme.is_dark() {
        animated_toggle_switch(
            mode,
            state.extra_dark_preferred,
            motion.extra_dark_toggle.clamped(),
            |_| AppMessage::ToggleExtraDark,
        )
    } else {
        animated_toggle_switch_inert(
            mode,
            state.extra_dark_preferred,
            motion.extra_dark_toggle.clamped(),
        )
    };
    let extra_label_color = if state.theme.is_dark() {
        parse_hex(tokens.text_primary)
    } else {
        styles::with_alpha(parse_hex(tokens.text_primary), 0.5)
    };
    let extra_desc_color = if state.theme.is_dark() {
        parse_hex(tokens.text_secondary)
    } else {
        styles::with_alpha(parse_hex(tokens.text_secondary), 0.5)
    };
    let extra_dark_row: Element<'a, AppMessage> = Row::with_children(vec![
        column![
            text("Extra dark")
                .font(UI_FONT_SEMIBOLD)
                .size(typography::BODY)
                .color(extra_label_color)
                .width(Length::Fill),
            text("Pure black on OLED.")
                .font(UI_FONT)
                .size(typography::SMALL)
                .color(extra_desc_color)
                .width(Length::Fill),
        ]
        .spacing(2.0)
        .width(Length::Fill)
        .into(),
        extra_switch,
    ])
    .align_y(Alignment::Center)
    .spacing(spacing::MD)
    .width(Length::Fill)
    .into();

    // Theme selector pills: only the inactive pill dispatches ToggleTheme;
    // the active pill renders cleanly at full opacity with no no-op message.
    let dark_selected = state.theme.is_dark();
    let theme_pills = segmented_pills(
        mode,
        vec![
            (
                "Light",
                !dark_selected,
                dark_selected.then_some(AppMessage::ToggleTheme),
            ),
            (
                "Dark",
                dark_selected,
                (!dark_selected).then_some(AppMessage::ToggleTheme),
            ),
        ],
    );

    // Icon style selector pills.
    let icon_pills = segmented_pills(
        mode,
        vec![
            (
                "Classic",
                state.icon_pack == IconPack::Classic,
                (state.icon_pack != IconPack::Classic)
                    .then_some(AppMessage::SetIconPack(IconPack::Classic)),
            ),
            (
                "Dot Matrix",
                state.icon_pack == IconPack::DotMatrix,
                (state.icon_pack != IconPack::DotMatrix)
                    .then_some(AppMessage::SetIconPack(IconPack::DotMatrix)),
            ),
        ],
    );

    // Card 1 — Theme.
    let theme_card = settings_card(
        mode,
        column![
            settings_card_header(mode, "Theme", None),
            setting_row(mode, "Color mode", None, theme_pills),
            divider_subtle(mode),
            extra_dark_row,
        ]
        .spacing(spacing::SM),
    );

    // Card 2 — Interface.
    let interface_card = settings_card(
        mode,
        column![
            settings_card_header(mode, "Interface", None),
            setting_row(mode, "Icon style", None, icon_pills),
            divider_subtle(mode),
            setting_row(
                mode,
                "Reduce motion",
                Some("Turns off spring and slide animations."),
                animated_toggle_switch(
                    mode,
                    state.reduced_motion,
                    motion.reduced_motion_toggle.clamped(),
                    |_| AppMessage::ToggleReducedMotion,
                ),
            ),
        ]
        .spacing(spacing::SM),
    );

    column![theme_card, interface_card].spacing(spacing::MD)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{SettingsTab, ThemeMode, boot_with_theme, update};
    use crate::ui::views::settings::settings_with_motion;

    #[test]
    fn settings_switches_are_spring_animated_for_theme_and_reduced_motion() {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let mut state = boot_with_theme(mode);
            let mut motion = MotionState::from_state(&state);
            let _ = settings_with_motion(&state, &motion);

            update(&mut state, AppMessage::ToggleTheme);
            motion.sync_targets(&state);
            motion.tick_dt(1.0 / 60.0);
            assert!(motion.theme_toggle.is_animating());
            let _ = settings_with_motion(&state, &motion);

            update(&mut state, AppMessage::ToggleReducedMotion);
            motion.sync_targets(&state);
            assert!(state.reduced_motion);
            assert!(!motion.is_animating(), "reduced motion snaps all pills");
            assert_eq!(motion.reduced_motion_toggle.value(), 1.0);
            let _ = settings_with_motion(&state, &motion);

            update(&mut state, AppMessage::ToggleReducedMotion);
            motion.sync_targets(&state);
            for _ in 0..600 {
                motion.tick_dt(1.0 / 60.0);
            }
            assert!(!motion.is_animating());
            let _ = settings_with_motion(&state, &motion);
        }
    }

    #[test]
    fn nested_extra_dark_switch_is_spring_animated_and_inert_in_light() {
        let mut state = boot_with_theme(ThemeMode::Dark);
        let mut motion = MotionState::from_state(&state);
        let _ = settings_with_motion(&state, &motion);
        update(&mut state, AppMessage::ToggleExtraDark);
        motion.sync_targets(&state);
        assert_eq!(state.theme, ThemeMode::ExtraDark);
        assert_eq!(motion.theme_toggle.target(), 1.0);
        assert_eq!(motion.extra_dark_toggle.target(), 1.0);
        motion.tick_dt(1.0 / 60.0);
        assert!(motion.extra_dark_toggle.is_animating());
        let _ = settings_with_motion(&state, &motion);
        for _ in 0..600 {
            motion.tick_dt(1.0 / 60.0);
        }
        assert_eq!(motion.extra_dark_toggle.value(), 1.0);

        let mut light = boot_with_theme(ThemeMode::Light);
        let mut light_motion = MotionState::from_state(&light);
        update(&mut light, AppMessage::ToggleExtraDark);
        light_motion.sync_targets(&light);
        assert_eq!(light.theme, ThemeMode::Light);
        assert!(light.extra_dark_preferred);
        let _ = settings_with_motion(&light, &light_motion);
    }

    #[test]
    fn icon_style_pills_switch_pack_and_rebuild_appearance() {
        for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark] {
            let mut state = boot_with_theme(mode);
            update(
                &mut state,
                AppMessage::SelectSettingsTab(Some(SettingsTab::Appearance)),
            );
            assert_eq!(state.icon_pack, IconPack::Classic);
            let _ = settings_with_motion(&state, &MotionState::from_state(&state));

            update(&mut state, AppMessage::SetIconPack(IconPack::DotMatrix));
            assert_eq!(state.icon_pack, IconPack::DotMatrix);
            let _ = settings_with_motion(&state, &MotionState::from_state(&state));

            update(&mut state, AppMessage::SetIconPack(IconPack::Classic));
            assert_eq!(state.icon_pack, IconPack::Classic);
            let _ = settings_with_motion(&state, &MotionState::from_state(&state));
        }
    }
}
