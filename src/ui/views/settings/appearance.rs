//! Settings → Appearance tab: Theme pills (Light / Dark) with Extra dark
//! (OLED), Icon style pills (Classic / Dot Matrix), and Behavior controls
//! (Reduce motion, Clipboard auto-detect, Task due reminders).

use crate::app::{AppMessage, AppState, CaptureMessage, IconPack, ThemeMode};
use crate::ui::components::controls::{
    animated_toggle_switch, animated_toggle_switch_inert, toggle_switch,
};
use crate::ui::components::surfaces::{card_header, divider_subtle, surface_panel};
use crate::ui::motion::MotionState;
use crate::ui::theme::fonts::{UI_FONT, UI_FONT_SEMIBOLD};
use crate::ui::theme::{
    highlight_fill, highlight_ink, parse_hex, spacing, styles, tokens_for, typography,
};
use iced::widget::{Column, Row, button, column, container, text};
use iced::{Alignment, Element, Length};

use super::card_description;

/// Labelled spring-animated pill row (used by Reduce motion).
fn animated_switch_row<'a>(
    mode: ThemeMode,
    label: &'static str,
    is_on: bool,
    progress: f32,
    on_toggle: impl Fn(bool) -> AppMessage + 'a,
) -> Row<'a, AppMessage> {
    let tokens = tokens_for(mode);
    Row::with_children(vec![
        text(label)
            .font(UI_FONT_SEMIBOLD)
            .size(typography::BODY)
            .color(parse_hex(tokens.text_primary))
            .width(Length::Fill)
            .into(),
        animated_toggle_switch(mode, is_on, progress, on_toggle),
    ])
    .align_y(Alignment::Center)
    .spacing(spacing::MD)
}

/// Equal-weight selector pill with full-opacity active highlight (no dimmed
/// disabled look and no no-op re-dispatch when already selected).
fn selector_pill<'a>(
    mode: ThemeMode,
    label: &'static str,
    selected: bool,
    on_press: Option<AppMessage>,
) -> Element<'a, AppMessage> {
    if selected {
        container(
            text(label)
                .font(UI_FONT_SEMIBOLD)
                .size(typography::SMALL)
                .color(highlight_ink(mode))
                .align_x(Alignment::Center),
        )
        .width(Length::Fill)
        .padding([spacing::SM, spacing::MD])
        .align_x(Alignment::Center)
        .style(styles::state_badge_style(
            highlight_ink(mode),
            highlight_fill(mode),
        ))
        .into()
    } else {
        let btn = button(
            text(label)
                .font(UI_FONT_SEMIBOLD)
                .size(typography::SMALL)
                .align_x(Alignment::Center),
        )
        .width(Length::Fill)
        .padding([spacing::SM, spacing::MD])
        .style(styles::pill_button_style(mode, false));
        match on_press {
            Some(msg) => btn.on_press(msg).into(),
            None => btn.into(),
        }
    }
}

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
            text("Pure black for OLED displays.")
                .font(UI_FONT)
                .size(typography::SMALL)
                .color(extra_desc_color)
                .width(Length::Fill),
        ]
        .width(Length::Fill)
        .into(),
        extra_switch,
    ])
    .align_y(Alignment::Center)
    .spacing(spacing::MD)
    .into();

    // Theme selector pills: only the inactive pill dispatches ToggleTheme;
    // the active pill renders cleanly at full opacity with no no-op message.
    let dark_selected = state.theme.is_dark();
    let theme_pills: Vec<Element<'a, AppMessage>> = [("Light", false), ("Dark", true)]
        .into_iter()
        .map(|(label, wants_dark)| {
            let selected = dark_selected == wants_dark;
            selector_pill(
                mode,
                label,
                selected,
                (!selected).then_some(AppMessage::ToggleTheme),
            )
        })
        .collect();

    // Icon style selector pills (Mobile SettingsAppearancePage.kt:95-112).
    let icon_pills: Vec<Element<'a, AppMessage>> = [
        ("Classic", IconPack::Classic),
        ("Dot Matrix", IconPack::DotMatrix),
    ]
    .into_iter()
    .map(|(label, pack)| {
        let selected = state.icon_pack == pack;
        selector_pill(
            mode,
            label,
            selected,
            (!selected).then_some(AppMessage::SetIconPack(pack)),
        )
    })
    .collect();

    let clipboard_switch: Element<'_, AppMessage> = Row::with_children(vec![
        column![
            text("Clipboard auto-detect")
                .font(UI_FONT_SEMIBOLD)
                .size(typography::BODY)
                .color(parse_hex(tokens.text_primary))
                .width(Length::Fill),
            text("Suggests Quick Capture for copied notes.")
                .font(UI_FONT)
                .size(typography::SMALL)
                .color(parse_hex(tokens.text_secondary))
                .width(Length::Fill),
        ]
        .width(Length::Fill)
        .into(),
        toggle_switch(mode, "", state.clipboard_suggest_enabled, |on| {
            AppMessage::Capture(CaptureMessage::SetClipboardSuggestEnabled(on))
        })
        .into(),
    ])
    .align_y(Alignment::Center)
    .spacing(spacing::MD)
    .width(Length::Fill)
    .into();

    let reminders_switch: Element<'_, AppMessage> = Row::with_children(vec![
        column![
            text("Task due reminders")
                .font(UI_FONT_SEMIBOLD)
                .size(typography::BODY)
                .color(parse_hex(tokens.text_primary))
                .width(Length::Fill),
            text("Notifies you when tasks are due.")
                .font(UI_FONT)
                .size(typography::SMALL)
                .color(parse_hex(tokens.text_secondary))
                .width(Length::Fill),
        ]
        .width(Length::Fill)
        .into(),
        toggle_switch(
            mode,
            "",
            state.task_reminders_enabled,
            AppMessage::SetTaskRemindersEnabled,
        )
        .into(),
    ])
    .align_y(Alignment::Center)
    .spacing(spacing::MD)
    .width(Length::Fill)
    .into();

    // Card 1 — Theme (Mobile SettingsAppearancePage.kt).
    let theme_card = surface_panel(
        mode,
        column![
            card_header(mode, "Theme", None),
            card_description(mode, "Light or Dark theme."),
            Row::with_children(theme_pills)
                .align_y(Alignment::Center)
                .spacing(spacing::SM)
                .width(Length::Fill),
            divider_subtle(mode),
            extra_dark_row,
        ]
        .spacing(spacing::SM),
    )
    .padding(spacing::MD)
    .width(Length::Fill);

    // Card 2 — Icon style (Mobile SettingsAppearancePage.kt:95-112).
    let icon_style_card = surface_panel(
        mode,
        column![
            card_header(mode, "Icon style", None),
            card_description(mode, "Classic or Dot Matrix glyphs across the app."),
            Row::with_children(icon_pills)
                .align_y(Alignment::Center)
                .spacing(spacing::SM)
                .width(Length::Fill),
        ]
        .spacing(spacing::SM),
    )
    .padding(spacing::MD)
    .width(Length::Fill);

    // Card 3 — Behavior (Desktop-only controls grouped concisely).
    let behavior_card = surface_panel(
        mode,
        column![
            card_header(mode, "Behavior", None),
            card_description(mode, "Motion, clipboard, and reminders."),
            divider_subtle(mode),
            animated_switch_row(
                mode,
                "Reduce motion",
                state.reduced_motion,
                motion.reduced_motion_toggle.clamped(),
                |_| AppMessage::ToggleReducedMotion,
            ),
            card_description(mode, "Turns off slide, spring, and press animations."),
            divider_subtle(mode),
            clipboard_switch,
            divider_subtle(mode),
            reminders_switch,
        ]
        .spacing(spacing::SM),
    )
    .padding(spacing::MD)
    .width(Length::Fill);

    column![theme_card, icon_style_card, behavior_card].spacing(spacing::MD)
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
    fn clipboard_auto_detect_switch_toggles_state_and_rebuilds_appearance() {
        let mut state = boot_with_theme(ThemeMode::Light);
        update(
            &mut state,
            AppMessage::SelectSettingsTab(Some(SettingsTab::Appearance)),
        );
        assert!(
            state.clipboard_suggest_enabled,
            "switch renders on by default"
        );
        let _ = settings_with_motion(&state, &MotionState::from_state(&state));
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::SetClipboardSuggestEnabled(false)),
        );
        assert!(!state.clipboard_suggest_enabled);
        assert!(
            state.clipboard_preview.is_none(),
            "off clears the suggestion banner"
        );
        let _ = settings_with_motion(&state, &MotionState::from_state(&state));
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::SetClipboardSuggestEnabled(true)),
        );
        assert!(state.clipboard_suggest_enabled);
        let _ = settings_with_motion(&state, &MotionState::from_state(&state));
    }

    #[test]
    fn task_due_reminders_switch_defaults_off_toggles_and_rebuilds_appearance() {
        let mut state = boot_with_theme(ThemeMode::Light);
        update(
            &mut state,
            AppMessage::SelectSettingsTab(Some(SettingsTab::Appearance)),
        );
        assert!(
            !state.task_reminders_enabled,
            "reminders are opt-in, so the switch renders off"
        );
        let _ = settings_with_motion(&state, &MotionState::from_state(&state));
        update(&mut state, AppMessage::SetTaskRemindersEnabled(true));
        assert!(state.task_reminders_enabled);
        let _ = settings_with_motion(&state, &MotionState::from_state(&state));
        update(&mut state, AppMessage::SetTaskRemindersEnabled(false));
        assert!(!state.task_reminders_enabled);
        let _ = settings_with_motion(&state, &MotionState::from_state(&state));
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
