//! Settings → Appearance tab: visual preferences only — Theme (Light / Dark +
//! Extra dark OLED) and Interface (Icon style + Reduce motion). Capture and
//! reminder toggles live in Settings → Capture.

use crate::app::{AppMessage, AppState, IconPack};
use crate::ui::components::adw;
use crate::ui::motion::MotionState;
use crate::ui::theme::spacing;
use iced::widget::{Column, column};

pub(super) fn appearance_section<'a>(
    state: &'a AppState,
    motion: &MotionState,
) -> Column<'a, AppMessage> {
    let mode = state.theme;
    let dark_selected = state.theme.is_dark();

    let theme_group = adw::preferences_group(
        mode,
        "Theme",
        None,
        None,
        vec![
            adw::segmented_row(
                mode,
                "Color mode",
                None,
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
            ),
            adw::switch_row(
                mode,
                "Extra dark",
                Some("Pure black on OLED.".into()),
                state.extra_dark_preferred,
                Some(motion.extra_dark_toggle.clamped()),
                dark_selected,
                |_| AppMessage::ToggleExtraDark,
            ),
        ],
    );

    let interface_group = adw::preferences_group(
        mode,
        "Interface",
        None,
        None,
        vec![
            adw::segmented_row(
                mode,
                "Icon style",
                None,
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
            ),
            adw::switch_row(
                mode,
                "Reduce motion",
                Some("Skip slide and spring animations.".into()),
                state.reduced_motion,
                Some(motion.reduced_motion_toggle.clamped()),
                true,
                |_| AppMessage::ToggleReducedMotion,
            ),
        ],
    );

    column![theme_group, interface_group]
        .spacing(spacing::LG)
        .width(iced::Length::Fill)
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
