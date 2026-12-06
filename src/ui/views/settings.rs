//! Settings destination (Task 4D; split out of `secondary` in Task 4I-2):
//! appearance, MCP connection/sync status (bound to `state.sync_status`),
//! quiet dev load-state previews, and the about note. All load-state preview
//! controls live here — never in the headers of the main views. Styling is
//! delegated to Layer 2 primitives and `styles::*` — no inline style closures.
//! The Dark mode and Reduce motion switches are spring-animated pills driven
//! by `MotionState::theme_toggle` / `reduced_motion_toggle`.

use crate::app::{AppMessage, AppState, ThemeMode, ViewLoadState};
use crate::ui::components::controls::{ButtonVariant, action_button, animated_toggle_switch};
use crate::ui::components::feedback::error_banner;
use crate::ui::components::surfaces::{divider_subtle, surface_panel};
use crate::ui::motion::MotionState;
use crate::ui::theme::fonts::{MONO_FONT, UI_FONT, UI_FONT_SEMIBOLD};
use crate::ui::theme::{parse_hex, spacing, tokens_for, typography};
use iced::widget::{Column, Row, column, text};
use iced::{Alignment, Element, Length};

use super::{meta_pair, scroll_body, section_label};

/// MCP connection & sync section embedded inside Settings.
fn mcp_connection_section(state: &AppState) -> Element<'static, AppMessage> {
    let mode = state.theme;
    let tokens = tokens_for(mode);

    let mut log_children: Vec<Element<'static, AppMessage>> = vec![section_label(
        mode,
        format!("PENDING LOCAL CHANGES · {}", state.pending_changes.len()),
    )];
    if state.pending_changes.is_empty() {
        log_children.push(
            text("No local changes recorded yet.")
                .font(UI_FONT)
                .size(typography::SMALL)
                .color(parse_hex(tokens.text_muted))
                .into(),
        );
    } else {
        log_children.extend(state.pending_changes.iter().map(|change| {
            meta_pair(
                mode,
                format!("#{} · {}", change.seq, change.kind),
                change.summary.clone(),
            )
            .into()
        }));
    }

    let actions = Row::with_children(vec![
        action_button(
            mode,
            ButtonVariant::Secondary,
            "Reset sample data",
            Some(AppMessage::ResetMockData),
        )
        .into(),
        text("Reset restores the pristine sample space.")
            .font(UI_FONT)
            .size(typography::CAPTION)
            .color(parse_hex(tokens.text_muted))
            .width(Length::Fill)
            .into(),
    ])
    .align_y(Alignment::Center)
    .spacing(spacing::MD);

    surface_panel(
        mode,
        column![
            section_label(
                mode,
                format!(
                    "MCP CONNECTION · {}",
                    state.sync_status.mode_label.to_uppercase()
                ),
            ),
            text(state.sync_status.note.to_owned())
                .font(UI_FONT)
                .size(typography::BODY)
                .color(parse_hex(tokens.text_primary))
                .width(Length::Fill),
            text(
                "Nothing is synced or pushed while the server is offline; every action stays local.",
            )
            .font(UI_FONT)
            .size(typography::SMALL)
            .color(parse_hex(tokens.text_secondary))
            .width(Length::Fill),
            divider_subtle(mode),
            Column::with_children(log_children).spacing(spacing::XS),
            divider_subtle(mode),
            actions,
        ]
        .spacing(spacing::SM),
    )
    .width(Length::Fill)
    .into()
}

/// Settings: appearance, MCP connection/sync, quiet dev load-state previews,
/// and about note. Settled-form delegation of [`settings_with_motion`].
pub fn settings(state: &AppState) -> Element<'_, AppMessage> {
    settings_with_motion(state, &MotionState::from_state(state))
}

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

/// Settings with spring-animated appearance switches: the Dark mode pill
/// tracks `motion.theme_toggle` and the Reduce motion pill tracks
/// `motion.reduced_motion_toggle`, both dispatching the exact same app-core
/// messages as before.
pub fn settings_with_motion<'a>(
    state: &'a AppState,
    motion: &MotionState,
) -> Element<'a, AppMessage> {
    let mode = state.theme;
    let tokens = tokens_for(mode);

    let appearance = surface_panel(
        mode,
        column![
            section_label(mode, "APPEARANCE"),
            animated_switch_row(
                mode,
                "Dark mode",
                mode == ThemeMode::Dark,
                motion.theme_toggle.clamped(),
                |_| AppMessage::ToggleTheme,
            ),
            animated_switch_row(
                mode,
                "Reduce motion",
                state.reduced_motion,
                motion.reduced_motion_toggle.clamped(),
                |_| AppMessage::ToggleReducedMotion,
            ),
            text(format!(
                "Current theme: {} · {}",
                if state.theme == ThemeMode::Dark {
                    "Dark"
                } else {
                    "Light"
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

    let previews = surface_panel(
        mode,
        column![
            section_label(mode, "PREVIEW LOAD STATES (DEV)"),
            Row::with_children(vec![
                action_button(
                    mode,
                    ButtonVariant::Ghost,
                    "Loading",
                    Some(AppMessage::SimulateLoading),
                )
                .into(),
                action_button(
                    mode,
                    ButtonVariant::Ghost,
                    "Empty",
                    Some(AppMessage::SimulateEmpty),
                )
                .into(),
                action_button(
                    mode,
                    ButtonVariant::Ghost,
                    "Error",
                    Some(AppMessage::SimulateError(
                        "simulated preview failure".to_owned(),
                    )),
                )
                .into(),
                action_button(
                    mode,
                    ButtonVariant::Ghost,
                    "Dismiss",
                    Some(AppMessage::DismissError),
                )
                .into(),
            ])
            .align_y(Alignment::Center)
            .spacing(spacing::SM),
            text(
                "Preview buttons affect only the view state; use Reset sample data above to restore the sample space.",
            )
            .font(UI_FONT)
            .size(typography::CAPTION)
            .color(parse_hex(tokens.text_muted))
            .width(Length::Fill),
        ]
        .spacing(spacing::SM),
    )
    .width(Length::Fill);

    let note: Element<'_, AppMessage> = match &state.load_state {
        ViewLoadState::Error(message) => error_banner(mode, message),
        _ => text("").into(),
    };
    let about = surface_panel(
        mode,
        column![
            section_label(mode, "ABOUT"),
            text("Essential Space is a local-first companion: captures, derived tasks, and collections stay on this machine until an MCP server is connected.")
                .font(UI_FONT)
                .size(typography::SMALL)
                .color(parse_hex(tokens.text_secondary))
                .width(Length::Fill),
            note,
        ]
        .spacing(spacing::SM),
    )
    .width(Length::Fill);

    scroll_body(
        column![appearance, mcp_connection_section(state), previews, about].spacing(spacing::MD),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{ThemeMode, boot_with_theme, update};

    #[test]
    fn settings_mcp_section_constructs_with_and_without_pending_changes() {
        let mut state = boot_with_theme(ThemeMode::Light);
        let _ = settings(&state);
        let task_id = state.tasks[0].id.clone();
        update(&mut state, AppMessage::ToggleTaskComplete(task_id));
        update(&mut state, AppMessage::CaptureClipboard);
        let _ = settings(&state);
        update(&mut state, AppMessage::ResetMockData);
        let _ = settings(&state);
    }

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
}
