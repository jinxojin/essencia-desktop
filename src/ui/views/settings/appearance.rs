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

use crate::app::{AppMessage, AppState, CaptureMessage, SettingsTab, ThemeMode};
use crate::ui::components::controls::{
    animated_toggle_switch, animated_toggle_switch_inert, clickable_chip, toggle_switch,
};
use crate::ui::components::surfaces::{divider_subtle, surface_panel};
use crate::ui::motion::MotionState;
use crate::ui::theme::fonts::{MONO_FONT, UI_FONT, UI_FONT_SEMIBOLD};
use crate::ui::theme::{parse_hex, spacing, styles, tokens_for, typography};
use iced::widget::{Column, Row, column, text};
use iced::{Alignment, Element, Length};

use super::{card_description, card_title};

/// Labelled spring-animated pill row (used by Dark mode and Reduce motion).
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
    // Mobile's `SettingsSwitchSection` anatomy: title and description stacked
    // in one column, the switch centred against the combined block.
    let extra_dark_row: Element<'a, AppMessage> = Row::with_children(vec![
        column![
            text("Extra dark")
                .font(UI_FONT_SEMIBOLD)
                .size(typography::BODY)
                .color(extra_label_color)
                .width(Length::Fill),
            text("Pure-black OLED variant of Dark. Available while Dark is selected.")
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

    // Theme selector pills (Mobile `EssenciaPillRow`). Desktop has no System
    // tier, so the two fixed themes are the pills: tapping the other pill
    // dispatches `ToggleTheme`, and tapping the already-selected pill
    // re-selects the Appearance tab — an idempotent no-op in app-core rather
    // than an accidental flip.
    let dark_selected = state.theme.is_dark();
    let theme_pills: Vec<Element<'a, AppMessage>> = [("Light", false), ("Dark", true)]
        .into_iter()
        .map(|(label, wants_dark)| {
            let selected = dark_selected == wants_dark;
            clickable_chip(
                mode,
                label,
                selected,
                if selected {
                    AppMessage::SelectSettingsTab(Some(SettingsTab::Appearance))
                } else {
                    AppMessage::ToggleTheme
                },
            )
        })
        .collect();

    // Bound with an explicit element type: `.into()` inside the column
    // macro cannot infer the target element (E0283).
    let clipboard_switch: Element<'_, AppMessage> = toggle_switch(
        mode,
        "Clipboard auto-detect",
        state.clipboard_suggest_enabled,
        |on| AppMessage::Capture(CaptureMessage::SetClipboardSuggestEnabled(on)),
    )
    .width(Length::Fill)
    .into();

    // Opt-in task due reminders (mobile ADR-0099 parity, ADR-0010): off by
    // default; enabling arms the shell's 30-second reminder timer.
    let reminders_switch: Element<'_, AppMessage> = toggle_switch(
        mode,
        "Task due reminders",
        state.task_reminders_enabled,
        AppMessage::SetTaskRemindersEnabled,
    )
    .width(Length::Fill)
    .into();

    // Card 1 — Theme (Mobile `SettingsAppearancePage.kt`): title, description,
    // the selector pills, a divider, and the Extra dark switch, with the live
    // theme/status readout underneath.
    let theme_card = surface_panel(
        mode,
        column![
            card_title(mode, "Theme"),
            card_description(
                mode,
                "Choose how Essencia looks. Light and Dark are fixed tiers; Extra dark adds the pure-black OLED variant.",
            ),
            Row::with_children(theme_pills)
                .align_y(Alignment::Center)
                .spacing(spacing::SM)
                .wrap(),
            divider_subtle(mode),
            extra_dark_row,
            text(format!(
                "Current theme: {} · {}",
                match state.theme {
                    ThemeMode::Light => "Light",
                    ThemeMode::Dark => "Dark",
                    ThemeMode::ExtraDark => "Extra Dark (OLED)",
                },
                state.status
            ))
            .font(MONO_FONT)
            .size(typography::CAPTION)
            .color(parse_hex(tokens.text_secondary))
            .width(Length::Fill),
        ]
        .spacing(spacing::SM),
    )
    .width(Length::Fill);

    // Card 2 — Behavior: Desktop-only controls Mobile has no page for, kept
    // functional (Reduce motion stays spring-animated) and grouped into the
    // same card rhythm.
    let behavior_card = surface_panel(
        mode,
        column![
            card_title(mode, "Behavior"),
            card_description(
                mode,
                "Motion and workspace habits on this machine.",
            ),
            divider_subtle(mode),
            animated_switch_row(
                mode,
                "Reduce motion",
                state.reduced_motion,
                motion.reduced_motion_toggle.clamped(),
                |_| AppMessage::ToggleReducedMotion,
            ),
            card_description(
                mode,
                "Cuts slide, spring, and press animations across the workspace.",
            ),
            divider_subtle(mode),
            clipboard_switch,
            card_description(
                mode,
                "Suggests a Quick Capture when new clipboard content looks like a note or screenshot.",
            ),
            divider_subtle(mode),
            reminders_switch,
            card_description(
                mode,
                "Opt-in nudges for tasks with a due date; the shell checks every 30 seconds while open.",
            ),
        ]
        .spacing(spacing::SM),
    )
    .width(Length::Fill);

    column![theme_card, behavior_card].spacing(spacing::MD)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{ThemeMode, boot_with_theme, update};
    use crate::ui::views::settings::settings_with_motion;
    #[test]
    fn settings_switches_are_spring_animated_for_theme_and_reduced_motion() {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let mut state = boot_with_theme(mode);
            let mut motion = MotionState::from_state(&state);
            let _ = settings_with_motion(&state, &motion);

            // Dark mode pill slides along the theme spring mid-flight.
            update(&mut state, AppMessage::ToggleTheme);
            motion.sync_targets(&state);
            motion.tick_dt(1.0 / 60.0);
            assert!(motion.theme_toggle.is_animating());
            let _ = settings_with_motion(&state, &motion);

            // Reduce motion pill animates, and enabling it snaps everything.
            update(&mut state, AppMessage::ToggleReducedMotion);
            motion.sync_targets(&state);
            assert!(state.reduced_motion);
            assert!(!motion.is_animating(), "reduced motion snaps all pills");
            assert_eq!(motion.reduced_motion_toggle.value(), 1.0);
            let _ = settings_with_motion(&state, &motion);

            // Settled endpoints rebuild the static layout exactly.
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
        // Under Dark mode the nested switch drives its own spring.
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

        // Under Light mode the row is inert: the preference moves, the
        // theme never flips dark, and the view still constructs dimmed.
        let mut light = boot_with_theme(ThemeMode::Light);
        let mut light_motion = MotionState::from_state(&light);
        update(&mut light, AppMessage::ToggleExtraDark);
        light_motion.sync_targets(&light);
        assert_eq!(light.theme, ThemeMode::Light);
        assert!(light.extra_dark_preferred);
        let _ = settings_with_motion(&light, &light_motion);
    }
}
