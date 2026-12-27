use super::*;
use crate::app::{AiMessage, AppMessage};
use crate::ui::theme::styles::no_shadow;
use crate::ui::theme::theme_for;

const VARIANTS: [ButtonVariant; 5] = [
    ButtonVariant::Primary,
    ButtonVariant::Secondary,
    ButtonVariant::Ghost,
    ButtonVariant::Destructive,
    ButtonVariant::Execute,
];
const MODES: [ThemeMode; 3] = [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark];

#[test]
fn execute_variant_dispatches_to_the_essential_yellow_style() {
    for mode in MODES {
        let theme = theme_for(mode);
        let tokens = tokens_for(mode);
        let active = ButtonVariant::Execute.style_fn(mode)(&theme, ButtonStatus::Active);
        assert_eq!(
            active.background,
            Some(Background::Color(parse_hex(tokens.essential_yellow)))
        );
        assert_eq!(active.text_color, parse_hex(tokens.essential_yellow_ink));
        assert_eq!(active.shadow, no_shadow());
        // Execution is never the red signal fill.
        assert_ne!(
            active.background,
            Some(Background::Color(parse_hex(tokens.error)))
        );
    }
}

#[test]
fn bundled_svg_icons_embed_at_compile_time_with_stable_distinct_handles() {
    // Icon boxes keep the 16px grid footprint.
    assert_eq!(SEARCH_ICON_BOX_SIZE, 16.0);
    assert_eq!(NEUTRAL_GLYPH_BOX_SIZE, 16.0);
    for pack in [IconPack::Classic, IconPack::DotMatrix] {
        let search = SvgHandle::from_memory(icon_bytes(pack, UiIcon::Search, false));
        let edit = SvgHandle::from_memory(icon_bytes(pack, UiIcon::Edit, false));
        let trash = SvgHandle::from_memory(icon_bytes(pack, UiIcon::Delete, false));
        assert_eq!(
            search,
            SvgHandle::from_memory(icon_bytes(pack, UiIcon::Search, false)),
            "handle ids are content-stable"
        );
        assert_ne!(search.id(), edit.id());
        assert_ne!(edit.id(), trash.id());
        assert_ne!(search.id(), trash.id());
        for mode in MODES {
            let ink = parse_hex(tokens_for(mode).text_secondary);
            let _icon: Element<'static, AppMessage> = search_icon_pack(pack, false, ink);
            let _button: Element<'static, AppMessage> = search_icon_button_pack(mode, pack, false);
            let _close: Element<'static, AppMessage> = compact_close_icon_button(mode, pack);
            let _selector: Element<'static, AppMessage> = model_selector_box(
                mode,
                pack,
                "Qwen 3",
                "4.2 GB · Q4_K_M",
                Some("Recommended"),
                Some(AppMessage::ToggleTheme),
            );
        }
    }
}

#[test]
fn action_button_constructs_enabled_and_disabled_in_both_modes() {
    for mode in MODES {
        for variant in VARIANTS {
            let _on: iced::widget::Button<'static, AppMessage> =
                action_button(mode, variant, "Save", Some(AppMessage::ToggleTheme));
            let _off: iced::widget::Button<'static, AppMessage> =
                action_button(mode, variant, "Save", None);
        }
    }
}

#[test]
fn primary_and_destructive_styles_are_token_derived() {
    for mode in MODES {
        let theme = theme_for(mode);
        let tokens = tokens_for(mode);
        let primary = ButtonVariant::Primary.style_fn(mode)(&theme, ButtonStatus::Active);
        assert_eq!(
            primary.background,
            Some(Background::Color(parse_hex(tokens.text_primary)))
        );
        assert_eq!(primary.text_color, parse_hex(tokens.background));

        let destructive = ButtonVariant::Destructive.style_fn(mode)(&theme, ButtonStatus::Active);
        assert_eq!(
            destructive.background,
            Some(Background::Color(parse_hex(tokens.error)))
        );
        assert_eq!(destructive.text_color, parse_hex(tokens.accent_ink));

        // Non-destructive variants never render the red fill.
        for variant in [
            ButtonVariant::Primary,
            ButtonVariant::Secondary,
            ButtonVariant::Ghost,
        ] {
            let style = variant.style_fn(mode)(&theme, ButtonStatus::Active);
            assert_ne!(
                style.background,
                Some(Background::Color(parse_hex(tokens.error)))
            );
        }
    }
}

#[test]
fn chip_selected_inverts_to_monochrome_never_red() {
    for mode in MODES {
        let theme = theme_for(mode);
        let tokens = tokens_for(mode);
        let selected = chip_appearance(mode, true)(&theme);
        assert_eq!(
            selected.background,
            Some(Background::Color(parse_hex(tokens.text_primary)))
        );
        assert_eq!(selected.text_color, Some(parse_hex(tokens.background)));
        assert_ne!(
            selected.background,
            Some(Background::Color(parse_hex(tokens.error)))
        );

        let unselected = chip_appearance(mode, false)(&theme);
        assert_eq!(
            unselected.background,
            Some(Background::Color(parse_hex(tokens.surface_raised)))
        );

        let _chip: Element<'static, AppMessage> = chip(mode, "focus", true);
    }
}

#[test]
fn pill_with_count_reuses_the_chip_appearance_and_stays_clickable() {
    for mode in MODES {
        let theme = theme_for(mode);
        let tokens = tokens_for(mode);
        // The count pill borrows the chip's fill exactly: unselected is
        // the raised surface, selected inverts to monochrome — never red.
        let selected = chip_appearance(mode, true)(&theme);
        assert_eq!(
            selected.background,
            Some(Background::Color(parse_hex(tokens.text_primary)))
        );
        assert_ne!(
            selected.background,
            Some(Background::Color(parse_hex(tokens.error)))
        );
        let _pill: Element<'static, AppMessage> =
            clickable_pill_with_count(mode, "Overdue", 2, true, AppMessage::ToggleTheme);
        let _idle: Element<'static, AppMessage> =
            clickable_pill_with_count(mode, "Past", 0, false, AppMessage::ToggleTheme);
        // Exponent-style count: strictly smaller than the label, never
        // equal to a token size on its own.
        const {
            assert!(PILL_COUNT_SCALE > 0.0 && PILL_COUNT_SCALE < 1.0);
            assert!(typography::SMALL * PILL_COUNT_SCALE < typography::SMALL);
        }
    }
}

#[test]
fn toggle_switch_uses_monochrome_inverted_toggler() {
    for mode in MODES {
        let theme = theme_for(mode);
        let tokens = tokens_for(mode);
        let on = toggle_appearance(mode)(&theme, TogglerStatus::Active { is_toggled: true });
        assert_eq!(
            on.background,
            Background::Color(parse_hex(tokens.text_primary))
        );
        assert_eq!(
            on.foreground,
            Background::Color(parse_hex(tokens.background))
        );
        let off = toggle_appearance(mode)(&theme, TogglerStatus::Active { is_toggled: false });
        assert_eq!(
            off.background_border_color,
            parse_hex(tokens.divider_strong)
        );
        let hovered = toggle_appearance(mode)(&theme, TogglerStatus::Hovered { is_toggled: true });
        assert_eq!(
            hovered.background,
            Background::Color(with_alpha_local(
                parse_hex(tokens.text_primary),
                motion::HOVER_OPACITY
            ))
        );

        let _toggle: iced::widget::Toggler<'static, AppMessage> =
            toggle_switch(mode, "Focus mode", true, |_on: bool| {
                AppMessage::ToggleTheme
            });
    }
}

#[test]
fn labeled_input_constructs_with_helper_and_error_in_both_modes() {
    for mode in MODES {
        let tokens = tokens_for(mode);
        let plain: Element<'static, AppMessage> = labeled_input(
            mode,
            "Provider",
            "Provider name",
            "abc",
            |_v: String| AppMessage::ToggleTheme,
            Some(InputHint {
                text: "Shown as-is",
                error: false,
            }),
            false,
        );
        let error: Element<'static, AppMessage> = labeled_input(
            mode,
            "API key",
            "api key",
            "",
            |_v: String| AppMessage::ToggleTheme,
            Some(InputHint {
                text: "Required",
                error: true,
            }),
            true,
        );
        let _plain: Element<'static, AppMessage> = plain;
        let _error: Element<'static, AppMessage> = error;
        // Error hint color is the red token; helper color never is.
        let error_color = parse_hex(tokens.error);
        let helper_color = parse_hex(tokens.text_secondary);
        assert_ne!(error_color, helper_color);
        let _label: Element<'static, AppMessage> = label_for_input(mode, "Name");
        let _bare: Element<'static, AppMessage> = labeled_input(
            mode,
            "Name",
            "",
            "",
            |_v: String| AppMessage::ToggleTheme,
            None,
            false,
        );
    }
}

#[test]
fn icon_button_constructs_with_tooltip() {
    const { assert!(ICON_BUTTON_SIZE == 32.0) };
    for mode in MODES {
        let _icon: Element<'static, AppMessage> = icon_button(
            mode,
            ButtonVariant::Ghost,
            "⋯",
            "More actions",
            Some(AppMessage::ToggleTheme),
        );
    }
}

#[test]
fn glyph_free_primitives_construct_in_both_modes() {
    for mode in MODES {
        let _checked: Element<'static, AppMessage> = checkbox_glyph(mode, true);
        let _unchecked: Element<'static, AppMessage> = checkbox_glyph(mode, false);
        let _icon: Element<'static, AppMessage> =
            search_icon(parse_hex(tokens_for(mode).text_secondary));
        let _chip: Element<'static, AppMessage> =
            clickable_chip(mode, "All (7)", true, AppMessage::ToggleTheme);
        let _chip_off: Element<'static, AppMessage> =
            clickable_chip(mode, "Notes (3)", false, AppMessage::ToggleTheme);
        let _search_idle: Element<'static, AppMessage> = search_icon_button(mode, false);
        let _search_active: Element<'static, AppMessage> = search_icon_button(mode, true);
        let _close: Row<'static, AppMessage> = modal_close_control(mode);
    }
    assert_eq!(SEARCH_ACTION_SIZE, 36.0);
    assert_eq!(COMPACT_CLOSE_SIZE, 28.0);
}

#[test]
fn sidebar_dock_and_panel_icon_primitives_construct_in_both_modes() {
    for mode in MODES {
        let _panel: Element<'static, AppMessage> = sidebar_panel_icon(mode);
        let _dock_on: Element<'static, AppMessage> = sidebar_dock_icon(mode, true);
        let _dock_off: Element<'static, AppMessage> = sidebar_dock_icon(mode, false);
        let _dock_btn: Element<'static, AppMessage> =
            sidebar_dock_button(mode, SidebarMode::Docked);
        let _undock_btn: Element<'static, AppMessage> =
            sidebar_dock_button(mode, SidebarMode::Hidden);
        let _overlay_btn: Element<'static, AppMessage> =
            sidebar_dock_button(mode, SidebarMode::Overlay);
        let _toggle_btn: Element<'static, AppMessage> =
            sidebar_icon_button(mode, Some(AppMessage::ToggleSidebar));
        let _inert: Element<'static, AppMessage> = sidebar_icon_button(mode, None);
    }
    assert_eq!(SIDEBAR_ICON_BUTTON_SIZE, 36.0);
    assert_eq!(SIDEBAR_ICON_SIZE, 16.0);
}

#[test]
fn animated_checkbox_constructs_for_every_progress_and_delegates() {
    for mode in MODES {
        for progress in [-0.05, 0.0, 0.5, 1.0, 1.05] {
            let _glyph: Element<'static, AppMessage> = checkbox_glyph_animated(mode, progress);
        }
        // Delegation keeps the static settled forms rendering correctly.
        let _on: Element<'static, AppMessage> = checkbox_glyph(mode, true);
        let _off: Element<'static, AppMessage> = checkbox_glyph(mode, false);
    }
}

#[test]
fn animated_toggle_switch_constructs_with_clamped_progress() {
    for mode in MODES {
        for progress in [-0.05, 0.0, 0.5, 1.0, 1.05] {
            let _switch: Element<'static, AppMessage> =
                animated_toggle_switch(mode, true, progress, |_on: bool| AppMessage::ToggleTheme);
            let _off_switch: Element<'static, AppMessage> =
                animated_toggle_switch(mode, false, progress, |_on: bool| AppMessage::ToggleTheme);
        }
    }
    assert_eq!(ANIMATED_TOGGLE_TRACK_WIDTH, 40.0);
    assert_eq!(ANIMATED_TOGGLE_TRACK_HEIGHT, 22.0);
    assert_eq!(ANIMATED_TOGGLE_KNOB_SIZE, 16.0);
}

#[test]
fn neutral_edit_and_trash_icons_never_take_the_error_red() {
    for mode in MODES {
        let theme = crate::ui::theme::theme_for(mode);
        let tokens = tokens_for(mode);
        let ink = parse_hex(tokens.text_secondary);
        let _pencil: Element<'static, AppMessage> = edit_icon(ink);
        let _bin: Element<'static, AppMessage> = trash_icon(ink);
        assert_ne!(ink, parse_hex(tokens.error), "icon ink is neutral");
        // Both buttons ride the neutral Ghost chrome (no fill, transparent
        // border) — the soft delete must never take the red fill.
        let ghost = styles::ghost_button(mode)(&theme, ButtonStatus::Active);
        assert_ne!(
            ghost.text_color,
            parse_hex(tokens.error),
            "ghost ink is never the red error token"
        );
        let _edit: Element<'static, AppMessage> =
            edit_icon_button(mode, Some(AppMessage::ToggleTheme));
        let _edit_off: Element<'static, AppMessage> = edit_icon_button(mode, None);
        let _trash: Element<'static, AppMessage> =
            trash_icon_button(mode, Some(AppMessage::ToggleTheme));
        let _trash_off: Element<'static, AppMessage> = trash_icon_button(mode, None);
    }
}

#[test]
fn expand_collapse_button_constructs_in_both_states_and_every_theme() {
    for mode in MODES {
        for expanded in [false, true] {
            let _glyph: Element<'static, AppMessage> = expand_collapse_glyph(mode, expanded);
            let _button: Element<'static, AppMessage> = expand_collapse_button(
                mode,
                expanded,
                "Show engine configuration",
                AppMessage::Ai(AiMessage::ToggleAiAdvancedExpanded),
            );
        }
    }
    assert_eq!(EXPAND_COLLAPSE_SIZE, 32.0);
}
