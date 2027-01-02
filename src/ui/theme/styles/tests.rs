use super::adw::adw_expander_nested_style;
use super::controls::{checkbox_box_style, checkbox_inner_style, pick_list_style};
use super::*;
use crate::app::ToastTone;
use crate::ui::theme::theme_for;
use crate::ui::theme::{DARK_TOKENS, LIGHT_TOKENS};
use crate::ui::theme::{
    highlight_fill, highlight_ink, sidebar_surface, surface_elevated, surface_inset,
};
use iced::Color;
use iced::widget::button::Status as ButtonStatus;
use iced::widget::pick_list::Status as PickListStatus;
use iced::widget::scrollable::Status as ScrollStatus;
use iced::widget::svg::Status as SvgStatus;
use iced::widget::text_input::Status as InputStatus;

fn hex(token: &'static str) -> Color {
    parse_hex(token)
}

#[test]
fn panel_styles_derive_100_percent_from_tokens() {
    let light = theme_for(ThemeMode::Light);
    let panel = surface_panel(ThemeMode::Light)(&light);
    assert_eq!(panel.background, Some(Background::Color(hex("#FFFFFF"))));
    assert_eq!(panel.text_color, Some(hex("#1C1C1C")));
    assert_eq!(panel.border.color, hex("#E2E2E2"));
    assert_eq!(panel.border.width, 1.0);

    let raised = surface_raised_panel(ThemeMode::Dark)(&theme_for(ThemeMode::Dark));
    assert_eq!(raised.background, Some(Background::Color(hex("#242424"))));
    assert_eq!(raised.border.color, hex("#3D3D3D"));
}

#[test]
fn button_styles_are_token_derived_and_shadowless() {
    let light = theme_for(ThemeMode::Light);
    let primary = primary_button(ThemeMode::Light)(&light, ButtonStatus::Active);
    // Monochrome inversion: fill `text_primary`, label `background`,
    // `text_primary` border — never the red `accent` token.
    assert_eq!(primary.background, Some(Background::Color(hex("#1C1C1C"))));
    assert_eq!(primary.text_color, hex("#F2F2F2"));
    assert_eq!(primary.border.color, hex("#1C1C1C"));
    assert_ne!(primary.background, Some(Background::Color(hex("#D71921"))));
    assert_ne!(primary.text_color, hex("#D71921"));

    let dark = theme_for(ThemeMode::Dark);
    let dark_primary = primary_button(ThemeMode::Dark)(&dark, ButtonStatus::Active);
    assert_eq!(
        dark_primary.background,
        Some(Background::Color(hex("#EDEDED")))
    );
    assert_eq!(dark_primary.text_color, hex("#111111"));

    let hovered = primary_button(ThemeMode::Light)(&light, ButtonStatus::Hovered);
    let base = hex("#1C1C1C");
    assert_eq!(
        hovered.background,
        Some(Background::Color(with_alpha(base, motion::HOVER_OPACITY)))
    );
    let Background::Color(hover) = hovered.background.unwrap() else {
        panic!("primary hover style must have a solid background");
    };
    assert!((hover.a - base.a * 0.8).abs() < 1e-6);

    let destructive =
        destructive_button(ThemeMode::Dark)(&theme_for(ThemeMode::Dark), ButtonStatus::Active);
    assert_eq!(
        destructive.background,
        Some(Background::Color(hex("#FF4438")))
    );

    for style in [
        primary,
        secondary_button(ThemeMode::Light)(&light, ButtonStatus::Active),
        ghost_button(ThemeMode::Light)(&light, ButtonStatus::Active),
        destructive,
    ] {
        assert_eq!(style.shadow.color, Color::TRANSPARENT);
        assert_eq!(style.shadow.blur_radius, 0.0);
    }
}

#[test]
fn quiet_button_is_muted_borderless_and_shadowless() {
    for mode in [ThemeMode::Light, ThemeMode::Dark] {
        let theme = theme_for(mode);
        let tokens = tokens_for(mode);
        let idle = quiet_button(mode)(&theme, ButtonStatus::Active);
        assert_eq!(idle.background, None);
        assert_eq!(idle.text_color, hex(tokens.text_muted));
        assert_eq!(idle.border.width, 0.0);
        assert_eq!(idle.border.radius, radius::SMALL.into());
        assert_eq!(idle.shadow, no_shadow());
        assert_ne!(idle.background, Some(Background::Color(hex(tokens.error))));

        let hovered = quiet_button(mode)(&theme, ButtonStatus::Hovered);
        assert_eq!(
            hovered.background,
            Some(Background::Color(hex(tokens.surface_raised)))
        );
        let hover_ink = hovered.text_color;
        assert_eq!(
            Color {
                a: 1.0,
                ..hover_ink
            },
            hex(tokens.text_muted)
        );
        assert!((hover_ink.a - hex(tokens.text_muted).a * motion::HOVER_OPACITY).abs() < 1e-6);

        let disabled = quiet_button(mode)(&theme, ButtonStatus::Disabled);
        assert!((disabled.text_color.a - 0.5).abs() < 1e-6);
        assert_eq!(disabled.background, None);
    }
}

#[test]
fn disabled_fill_buttons_use_neutral_muted_tokens() {
    let light = theme_for(ThemeMode::Light);
    let tokens = tokens_for(ThemeMode::Light);
    for disabled in [
        primary_button(ThemeMode::Light)(&light, ButtonStatus::Disabled),
        destructive_button(ThemeMode::Light)(&light, ButtonStatus::Disabled),
    ] {
        let Background::Color(bg) = disabled.background.unwrap() else {
            panic!("disabled fill style must have a solid background");
        };
        assert_eq!(bg, hex(tokens.surface_raised));
        assert_eq!(disabled.text_color, hex(tokens.text_muted));
        assert_eq!(disabled.border.color, bg);
    }
}

#[test]
fn chip_and_input_styles_follow_tokens() {
    let light = theme_for(ThemeMode::Light);
    let chip = chip_style(ThemeMode::Light)(&light);
    assert_eq!(chip.background, Some(Background::Color(hex("#EAEAEA"))));

    let idle = input_style(ThemeMode::Light)(&light, InputStatus::Active);
    assert_eq!(idle.border.color, hex("#CCCCCC"));
    // The well sits on `surface`, not the page `background`; the
    // placeholder uses `text_secondary` so it stays legible in Dark.
    let tokens = tokens_for(ThemeMode::Light);
    assert_eq!(idle.background, Background::Color(hex(tokens.surface)));
    assert_eq!(idle.placeholder, hex(tokens.text_secondary));

    let focused = input_style(ThemeMode::Light)(&light, InputStatus::Focused { is_hovered: false });
    assert_eq!(focused.border.color, hex("#2563EB"));
}

#[test]
fn dividers_use_the_two_divider_tokens_only() {
    let light = theme_for(ThemeMode::Light);
    assert_eq!(
        divider_subtle_style(ThemeMode::Light)(&light).color,
        hex("#E2E2E2")
    );
    assert_eq!(
        divider_strong_style(ThemeMode::Light)(&light).color,
        hex("#CCCCCC")
    );
    assert_eq!(
        divider_subtle_style(ThemeMode::Dark)(&theme_for(ThemeMode::Dark)).color,
        hex("#2A2A2A")
    );
}

#[test]
fn edge_fade_style_is_token_derived_and_shadowless() {
    for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark] {
        let theme = theme_for(mode);
        for fade_on_left in [true, false] {
            let style = edge_fade_style(mode, fade_on_left)(&theme);
            assert_eq!(style.shadow, no_shadow());
            assert_eq!(style.border.width, 0.0);
            let Some(Background::Gradient(iced::gradient::Gradient::Linear(linear))) =
                style.background
            else {
                panic!("edge fade must be a transparent-to-background gradient mask");
            };
            assert!((linear.angle.0 - std::f32::consts::FRAC_PI_2).abs() < 1e-6);
            assert!(linear.stops.iter().filter(|stop| stop.is_some()).count() == 2);
            let ink = hex(tokens_for(mode).background);
            let first = linear.stops[0]
                .map(|stop| stop.color)
                .unwrap_or(Color::TRANSPARENT);
            let last = linear.stops[1]
                .map(|stop| stop.color)
                .unwrap_or(Color::TRANSPARENT);
            if fade_on_left {
                assert_eq!(first, ink);
                assert_eq!(last.a, 0.0);
            } else {
                assert_eq!(first.a, 0.0);
                assert_eq!(last, ink);
            }
        }
    }
    assert_eq!(EDGE_FADE_WIDTH, 24.0);
}

/// The inspector citation rail fades must paint the pane's own
/// `sidebar_surface` (not `tokens.background`) in every theme and both
/// fade directions, with the same zero-shadow contract.
#[test]
fn sidebar_edge_fade_style_matches_sidebar_surface_and_is_shadowless() {
    for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark] {
        let theme = theme_for(mode);
        let surface = sidebar_surface(mode);
        for fade_on_left in [true, false] {
            let style = sidebar_edge_fade_style(mode, fade_on_left)(&theme);
            assert_eq!(style.shadow, no_shadow());
            assert_eq!(style.border.width, 0.0);
            let Some(Background::Gradient(iced::gradient::Gradient::Linear(linear))) =
                style.background
            else {
                panic!("sidebar edge fade must be a transparent-to-surface gradient mask");
            };
            assert!((linear.angle.0 - std::f32::consts::FRAC_PI_2).abs() < 1e-6);
            let first = linear.stops[0]
                .map(|stop| stop.color)
                .unwrap_or(Color::TRANSPARENT);
            let last = linear.stops[1]
                .map(|stop| stop.color)
                .unwrap_or(Color::TRANSPARENT);
            if fade_on_left {
                assert_eq!(
                    first, surface,
                    "{mode:?}: outer edge paints sidebar_surface"
                );
                assert_eq!(last.a, 0.0);
            } else {
                assert_eq!(first.a, 0.0);
                assert_eq!(last, surface, "{mode:?}: outer edge paints sidebar_surface");
            }
        }
    }
}

#[test]
fn no_style_ever_carries_a_shadow() {
    let light = theme_for(ThemeMode::Light);
    assert_eq!(surface_panel(ThemeMode::Light)(&light).shadow, no_shadow());
    assert_eq!(chip_style(ThemeMode::Light)(&light).shadow, no_shadow());
    assert_eq!(
        primary_button(ThemeMode::Light)(&light, ButtonStatus::Pressed).shadow,
        no_shadow()
    );
    assert_eq!(LIGHT_TOKENS.background, "#F2F2F2");
}

#[test]
fn modal_scrim_and_card_follow_the_two_mode_contract() {
    for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark] {
        let theme = theme_for(mode);
        let scrim = modal_scrim_style(mode)(&theme);
        assert_eq!(scrim.shadow, no_shadow());
        assert_eq!(scrim.border.radius, radius::NONE.into());
        let card = modal_card_style(mode)(&theme);
        assert_eq!(card.border.color, card_border(mode));
        assert_eq!(card.border.width, 1.0);
        assert_eq!(card.border.radius, radius::MEDIUM.into());
        assert_eq!(card.shadow, no_shadow());
    }
    let light = theme_for(ThemeMode::Light);
    assert_eq!(
        modal_scrim_style(ThemeMode::Light)(&light).background,
        Some(Background::Color(with_alpha(Color::BLACK, 0.48)))
    );
    assert_eq!(
        modal_card_style(ThemeMode::Light)(&light).background,
        Some(Background::Color(hex("#FFFFFF")))
    );
    let dark = theme_for(ThemeMode::Dark);
    assert_eq!(
        modal_scrim_style(ThemeMode::Dark)(&dark).background,
        Some(Background::Color(with_alpha(Color::BLACK, 0.68)))
    );
    assert_eq!(
        modal_card_style(ThemeMode::Dark)(&dark).background,
        Some(Background::Color(hex(DARK_TOKENS.surface_raised)))
    );
    let extra = theme_for(ThemeMode::ExtraDark);
    assert_eq!(
        modal_scrim_style(ThemeMode::ExtraDark)(&extra).background,
        Some(Background::Color(with_alpha(Color::BLACK, 0.78)))
    );
    assert_eq!(
        modal_card_style(ThemeMode::ExtraDark)(&extra).border.color,
        hex("#333333")
    );
}

#[test]
fn shell_and_media_frame_styles_are_token_derived_and_shadowless() {
    for mode in [ThemeMode::Light, ThemeMode::Dark] {
        let theme = theme_for(mode);
        let tokens = tokens_for(mode);
        let shell = shell_panel_style(mode)(&theme);
        assert_eq!(
            shell.background,
            Some(Background::Color(hex(tokens.background)))
        );
        assert_eq!(shell.text_color, Some(hex(tokens.text_primary)));
        assert_eq!(shell.border.color, hex(tokens.divider_subtle));
        assert_eq!(shell.border.radius, radius::NONE.into());
        assert_eq!(shell.shadow, no_shadow());

        let frame = media_frame_style(mode)(&theme);
        assert_eq!(
            frame.background,
            Some(Background::Color(hex(tokens.surface)))
        );
        assert_eq!(frame.border.color, hex(tokens.divider_strong));
        assert_eq!(frame.border.width, 1.0);
        assert_eq!(frame.border.radius, radius::MEDIUM.into());
        assert_eq!(frame.shadow, no_shadow());
    }
}

#[test]
fn card_and_list_row_styles_track_selection_and_hover() {
    for mode in [ThemeMode::Light, ThemeMode::Dark] {
        let theme = theme_for(mode);
        let tokens = tokens_for(mode);
        let idle = card_button_style(mode, false)(&theme, ButtonStatus::Active);
        assert_eq!(
            idle.background,
            Some(Background::Color(hex(tokens.surface)))
        );
        assert_eq!(idle.border.color, hex(tokens.divider_subtle));
        assert_eq!(idle.border.radius, radius::MEDIUM.into());
        let selected = card_button_style(mode, true)(&theme, ButtonStatus::Active);
        assert_eq!(
            selected.background,
            Some(Background::Color(hex(tokens.surface_raised)))
        );
        assert_eq!(selected.border.color, hex(tokens.divider_strong));
        assert_eq!(selected.shadow, no_shadow());
        assert_ne!(
            selected.background,
            Some(Background::Color(hex(tokens.error)))
        );

        let row = list_row_button_style(mode, false)(&theme, ButtonStatus::Active);
        assert_eq!(row.background, None);
        assert_eq!(row.border.width, 0.0);
        assert_eq!(row.border.radius, radius::SMALL.into());
        let row_selected = list_row_button_style(mode, true)(&theme, ButtonStatus::Active);
        assert_eq!(row_selected.border.width, 1.0);
        assert_eq!(row_selected.border.color, hex(tokens.text_muted));
        assert_eq!(
            row_selected.background,
            Some(Background::Color(hex(tokens.surface_raised)))
        );
        let row_hovered = list_row_button_style(mode, false)(&theme, ButtonStatus::Hovered);
        assert_eq!(row_hovered.border.width, 0.0);
        let Background::Color(hover_bg) = row_hovered.background.unwrap() else {
            panic!("hovered list row must show a dimmed raised fill");
        };
        assert!((hover_bg.a - motion::HOVER_OPACITY).abs() < 1e-6);
        assert_eq!(row_hovered.shadow, no_shadow());
    }
}

#[test]
fn checkbox_styles_are_monochrome_and_token_derived() {
    for mode in [ThemeMode::Light, ThemeMode::Dark] {
        let theme = theme_for(mode);
        let tokens = tokens_for(mode);
        let unchecked = checkbox_box_style(mode, false)(&theme);
        assert_eq!(unchecked.background, None);
        assert_eq!(unchecked.border.color, hex(tokens.text_muted));
        assert_eq!(unchecked.border.width, 1.5);
        assert_eq!(unchecked.border.radius, radius::SMALL.into());
        let checked = checkbox_box_style(mode, true)(&theme);
        assert_eq!(
            checked.background,
            Some(Background::Color(hex(tokens.surface_raised)))
        );
        let inner = checkbox_inner_style(mode)(&theme);
        assert_eq!(
            inner.background,
            Some(Background::Color(hex(tokens.text_muted)))
        );
        assert_eq!(inner.border.width, 0.0);
        assert_eq!(inner.border.radius, radius::SMALL.into());
        for style in [unchecked, checked, inner] {
            assert_eq!(style.shadow, no_shadow());
            assert_ne!(style.background, Some(Background::Color(hex(tokens.error))));
        }
    }
}

#[test]
fn transparent_chip_and_borderless_input_hide_all_chrome() {
    let light = theme_for(ThemeMode::Light);
    let transparent = transparent_button_style()(&light, ButtonStatus::Active);
    assert_eq!(transparent.background, None);
    assert_eq!(transparent.text_color, Color::TRANSPARENT);
    assert_eq!(transparent.border.width, 0.0);
    assert_eq!(transparent.border.radius, radius::NONE.into());
    assert_eq!(transparent.shadow, no_shadow());

    for mode in [ThemeMode::Light, ThemeMode::Dark] {
        let theme = theme_for(mode);
        let tokens = tokens_for(mode);
        let idle = borderless_input_style(mode)(&theme, InputStatus::Active);
        assert_eq!(idle.background, Background::Color(Color::TRANSPARENT));
        assert_eq!(idle.border.width, 0.0);
        assert_eq!(idle.border.color, Color::TRANSPARENT);
        assert_eq!(idle.border.radius, radius::NONE.into());
        let focused =
            borderless_input_style(mode)(&theme, InputStatus::Focused { is_hovered: false });
        assert_eq!(focused.border.width, 0.0);
        assert_eq!(focused.icon, hex(tokens.text_muted));
        assert_eq!(focused.value, hex(tokens.text_primary));
        assert_eq!(focused.placeholder, hex(tokens.text_secondary));
    }
}

#[test]
fn search_icon_keycap_and_search_button_styles_use_the_radius_scale() {
    for mode in [ThemeMode::Light, ThemeMode::Dark] {
        let theme = theme_for(mode);
        let tokens = tokens_for(mode);

        let idle = search_action_button_style(mode, false)(&theme, ButtonStatus::Active);
        assert_eq!(
            idle.background,
            Some(Background::Color(hex(tokens.surface)))
        );
        assert_eq!(idle.border.color, hex(tokens.divider_strong));
        assert_eq!(idle.border.radius, radius::SMALL.into());
        let idle_hovered = search_action_button_style(mode, false)(&theme, ButtonStatus::Hovered);
        assert_eq!(
            idle_hovered.background,
            Some(Background::Color(hex(tokens.surface_raised)))
        );
        let active = search_action_button_style(mode, true)(&theme, ButtonStatus::Active);
        assert_eq!(active.border.color, hex(tokens.text_muted));
        assert_eq!(
            active.background,
            Some(Background::Color(hex(tokens.surface_raised)))
        );
        assert_eq!(active.text_color, hex(tokens.text_primary));
        let active_hovered = search_action_button_style(mode, true)(&theme, ButtonStatus::Hovered);
        assert!((active_hovered.text_color.a - motion::HOVER_OPACITY).abs() < 1e-6);

        let keycap = keycap_style(mode)(&theme);
        assert_eq!(
            keycap.background,
            Some(Background::Color(hex(tokens.surface)))
        );
        assert_eq!(keycap.border.color, hex(tokens.divider_strong));
        assert_eq!(keycap.border.radius, radius::SMALL.into());
        assert_eq!(keycap.text_color, Some(hex(tokens.text_muted)));
        assert_eq!(keycap.shadow, no_shadow());
        assert_eq!(idle.shadow, no_shadow());
        assert_eq!(active.shadow, no_shadow());
    }
}

#[test]
fn progress_clamps_keep_lengths_and_alpha_in_valid_ranges() {
    assert_eq!(progress_clamped(-0.05), 0.0);
    assert_eq!(progress_clamped(0.5), 0.5);
    assert_eq!(progress_clamped(1.0), 1.0);
    assert_eq!(progress_clamped(1.05), 1.0);
    assert_eq!(progress_non_negative(-0.05), 0.0);
    assert_eq!(progress_non_negative(1.05), 1.05);
    // mix_colors endpoints are exact and it clamps t.
    let a = Color::from_rgb(0.2, 0.4, 0.6);
    let b = Color::from_rgb(0.8, 0.0, 1.0);
    assert_eq!(mix_colors(a, b, 0.0), a);
    assert_eq!(mix_colors(a, b, 1.0), b);
    assert_eq!(mix_colors(a, b, 1.05), b);
    assert_eq!(mix_colors(a, b, -0.05), a);
    let mid = mix_colors(a, b, 0.5);
    assert!((mid.r - 0.5).abs() < 1e-6 && (mid.g - 0.2).abs() < 1e-6);
}

#[test]
fn animated_scrim_scales_alpha_and_clamps_overshoot() {
    for (mode, base_alpha) in [
        (ThemeMode::Light, 0.48),
        (ThemeMode::Dark, 0.68),
        (ThemeMode::ExtraDark, 0.78),
    ] {
        let theme = theme_for(mode);
        let base = Color::BLACK;

        let at_zero = modal_scrim_alpha_style(mode, 0.0)(&theme);
        let Background::Color(zero) = at_zero.background.unwrap() else {
            panic!("animated scrim must always carry a background");
        };
        assert_eq!(zero.a, 0.0);
        assert_eq!(Color { a: 1.0, ..zero }, base);

        let at_half = modal_scrim_alpha_style(mode, 0.5)(&theme);
        let Background::Color(half) = at_half.background.unwrap() else {
            unreachable!()
        };
        assert!((half.a - base_alpha * 0.5).abs() < 1e-6);

        // progress = 1.0 reproduces the static modal_scrim_style exactly.
        assert_eq!(
            modal_scrim_alpha_style(mode, 1.0)(&theme).background,
            modal_scrim_style(mode)(&theme).background
        );
        // Overshoot and undershoot stay clamped inside 0.0..=1.0.
        let over = modal_scrim_alpha_style(mode, 1.05)(&theme);
        let under = modal_scrim_alpha_style(mode, -0.05)(&theme);
        let Background::Color(over_c) = over.background.unwrap() else {
            unreachable!()
        };
        let Background::Color(under_c) = under.background.unwrap() else {
            unreachable!()
        };
        assert_eq!(over_c.a, base_alpha);
        assert_eq!(under_c.a, 0.0);
        assert_eq!(at_zero.shadow, no_shadow());
        assert_eq!(over.border.radius, radius::NONE.into());
    }
}

#[test]
fn overlay_drawer_and_icon_styles_are_token_derived_and_shadowless() {
    for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark] {
        let theme = theme_for(mode);
        let tokens = tokens_for(mode);
        let drawer = overlay_drawer_style(mode)(&theme);
        assert_eq!(
            drawer.background,
            Some(Background::Color(hex(tokens.surface)))
        );
        // Hovered nav items lift to `surface_raised` inside the drawer, so
        // the drawer fill must stay on the lower `surface` tier: identical
        // fills would make the hover semi-highlight invisible when undocked.
        assert_ne!(
            drawer.background,
            Some(Background::Color(hex(tokens.surface_raised)))
        );
        assert_eq!(drawer.border.color, hex(tokens.divider_strong));
        assert_eq!(drawer.border.width, 1.0);
        assert_eq!(drawer.border.radius, radius::MEDIUM.into());
        assert_eq!(drawer.shadow, no_shadow());

        let ink = hex(tokens.text_secondary);
        let frame = sidebar_icon_frame_style(ink)(&theme);
        assert_eq!(frame.background, None);
        assert_eq!(frame.border.color, ink);
        assert_eq!(frame.border.width, 1.5);
        assert_eq!(frame.border.radius, radius::SMALL.into());
        let bar = sidebar_icon_bar_style(ink)(&theme);
        assert_eq!(bar.background, Some(Background::Color(ink)));
        assert_eq!(bar.border.radius, radius::SMALL.into());
        let head = dock_icon_frame_style(ink)(&theme);
        assert_eq!(head.background, None);
        assert_eq!(head.border.width, 1.0);
        assert_eq!(head.border.radius, radius::NONE.into());
        let pane_on = dock_icon_pane_style(ink, true)(&theme);
        assert_eq!(pane_on.background, Some(Background::Color(ink)));
        assert_eq!(pane_on.border.width, 0.0);
        assert_eq!(pane_on.border.radius, radius::NONE.into());
        let pane_off = dock_icon_pane_style(ink, false)(&theme);
        assert_eq!(pane_off.background, None);
        assert_eq!(pane_off.border.width, 1.0);
        assert_eq!(pane_off.border.radius, radius::NONE.into());
        for style in [drawer, frame, bar, head, pane_on, pane_off] {
            assert_eq!(style.shadow, no_shadow());
            assert_ne!(style.background, Some(Background::Color(hex(tokens.error))));
        }
    }
}

#[test]
fn execute_button_is_essential_yellow_across_all_modes() {
    for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark] {
        let theme = theme_for(mode);
        let tokens = tokens_for(mode);
        let active = execute_button(mode)(&theme, ButtonStatus::Active);
        assert_eq!(
            active.background,
            Some(Background::Color(hex(tokens.essential_yellow)))
        );
        assert_eq!(active.text_color, hex(tokens.essential_yellow_ink));
        assert_eq!(active.border.color, hex(tokens.essential_yellow));
        assert_eq!(active.border.width, 1.0);
        assert_eq!(active.border.radius, radius::SMALL.into());
        assert_eq!(active.shadow, no_shadow());

        // Hover fades fill, text, and matched border to the shared 0.8
        // emphasis; disabled renders at 0.5 alpha with zero shadow.
        let hovered = execute_button(mode)(&theme, ButtonStatus::Hovered);
        let Background::Color(hover_fill) = hovered.background.unwrap() else {
            unreachable!()
        };
        assert!((hover_fill.a - motion::HOVER_OPACITY).abs() < 1e-6);
        assert_eq!(hovered.border.color, hover_fill);
        assert!((hovered.text_color.a - motion::HOVER_OPACITY).abs() < 1e-6);

        let disabled = execute_button(mode)(&theme, ButtonStatus::Disabled);
        let Background::Color(disabled_fill) = disabled.background.unwrap() else {
            unreachable!()
        };
        assert_eq!(disabled_fill, hex(tokens.surface_raised));
        assert_eq!(disabled.text_color, hex(tokens.text_muted));
        assert_eq!(disabled.shadow, no_shadow());
    }
}

#[test]
fn audio_seek_rail_uses_elapsed_yellow_and_remaining_surface_raised() {
    for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark] {
        let theme = theme_for(mode);
        let tokens = tokens_for(mode);
        let style = audio_seek_style(mode)(&theme, iced::widget::slider::Status::Active);
        assert_eq!(
            style.rail.backgrounds.0,
            Background::Color(hex(tokens.essential_yellow)),
            "elapsed rail fill must be essential_yellow"
        );
        assert_eq!(
            style.rail.backgrounds.1,
            Background::Color(hex(tokens.surface_raised)),
            "remaining rail fill must be surface_raised"
        );
    }
}

#[test]
fn ai_badge_and_dot_styles_use_the_essential_yellow_tiers() {
    for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark] {
        let theme = theme_for(mode);
        let tokens = tokens_for(mode);
        let badge = ai_badge_style(mode)(&theme);
        assert_eq!(
            badge.background,
            Some(Background::Color(hex(tokens.essential_yellow_surface)))
        );
        assert_eq!(badge.border.color, hex(tokens.essential_yellow_text));
        assert_eq!(badge.border.width, 1.0);
        assert_eq!(badge.border.radius, radius::PILL.into());
        assert_eq!(badge.text_color, Some(hex(tokens.essential_yellow_text)));
        assert_eq!(badge.shadow, no_shadow());

        let dot = ai_dot_style(mode)(&theme);
        assert_eq!(
            dot.background,
            Some(Background::Color(hex(tokens.essential_yellow)))
        );
        assert_eq!(dot.border.width, 0.0);
        assert_eq!(dot.border.radius, radius::PILL.into());
        assert_eq!(dot.shadow, no_shadow());
    }
}

#[test]
fn animated_checkbox_styles_match_the_static_endpoints_and_clamp() {
    for mode in [ThemeMode::Light, ThemeMode::Dark] {
        let theme = theme_for(mode);
        let tokens = tokens_for(mode);
        // Endpoints reproduce the static styles exactly.
        assert_eq!(
            checkbox_box_animated_style(mode, 0.0)(&theme).background,
            checkbox_box_style(mode, false)(&theme).background
        );
        assert_eq!(
            checkbox_box_animated_style(mode, 1.0)(&theme).background,
            checkbox_box_style(mode, true)(&theme).background
        );
        assert_eq!(
            checkbox_inner_animated_style(mode, 1.0)(&theme).background,
            checkbox_inner_style(mode)(&theme).background
        );
        // Overshoot/undershoot clamp: 1.05 behaves like 1.0, -0.05 like 0.0.
        let over = checkbox_box_animated_style(mode, 1.05)(&theme);
        let under = checkbox_box_animated_style(mode, -0.05)(&theme);
        assert_eq!(
            over.background,
            checkbox_box_style(mode, true)(&theme).background
        );
        assert_eq!(under.background, None);

        // Mid progress fades the fill in proportionally, alpha never < 0.
        let mid = checkbox_box_animated_style(mode, 0.5)(&theme);
        let Background::Color(mid_bg) = mid.background.unwrap() else {
            panic!("mid-progress checkbox must show a partial fill");
        };
        assert!((mid_bg.a - hex(tokens.surface_raised).a * 0.5).abs() < 1e-6);
        let inner = checkbox_inner_animated_style(mode, 0.5)(&theme);
        let Background::Color(inner_bg) = inner.background.unwrap() else {
            unreachable!()
        };
        assert!((inner_bg.a - hex(tokens.text_muted).a * 0.5).abs() < 1e-6);

        for style in [
            checkbox_box_animated_style(mode, 0.0)(&theme),
            mid,
            over,
            inner,
        ] {
            assert_eq!(style.shadow, no_shadow());
            assert_eq!(style.border.radius, radius::SMALL.into());
            assert_ne!(style.background, Some(Background::Color(hex(tokens.error))));
        }
    }
}

#[test]
fn animated_toggle_styles_interpolate_the_monochrome_axis() {
    for mode in [ThemeMode::Light, ThemeMode::Dark] {
        let theme = theme_for(mode);
        let tokens = tokens_for(mode);
        let off_fill = hex(tokens.background);
        let on_fill = hex(tokens.text_primary);

        let off = animated_toggle_track_style(mode, 0.0)(&theme);
        assert_eq!(off.background, Some(Background::Color(off_fill)));
        assert_eq!(off.border.color, hex(tokens.divider_strong));
        assert_eq!(off.border.radius, radius::PILL.into());
        let on = animated_toggle_track_style(mode, 1.0)(&theme);
        assert_eq!(on.background, Some(Background::Color(on_fill)));
        assert_eq!(on.border.color, on_fill);

        let off_knob = animated_toggle_knob_style(mode, 0.0)(&theme);
        assert_eq!(off_knob.background, Some(Background::Color(on_fill)));
        let on_knob = animated_toggle_knob_style(mode, 1.0)(&theme);
        assert_eq!(on_knob.background, Some(Background::Color(off_fill)));

        let mid = animated_toggle_track_style(mode, 0.5)(&theme);
        let Background::Color(mid_bg) = mid.background.unwrap() else {
            panic!("mid toggle track must have a fill");
        };
        assert!((mid_bg.r - (off_fill.r + on_fill.r) / 2.0).abs() < 1e-6);

        // Overshoot/undershoot stay inside the palette endpoints.
        assert_eq!(
            animated_toggle_track_style(mode, 1.05)(&theme).background,
            on.background
        );
        assert_eq!(
            animated_toggle_track_style(mode, -0.05)(&theme).background,
            off.background
        );
        assert_eq!(
            animated_toggle_knob_style(mode, 1.05)(&theme).background,
            on_knob.background
        );
        for style in [off, on, mid, off_knob, on_knob] {
            assert_eq!(style.shadow, no_shadow());
            assert_ne!(style.background, Some(Background::Color(hex(tokens.error))));
        }
    }
}

#[test]
fn scrollable_style_stays_monochrome_and_visible_on_raised_surfaces() {
    for mode in [ThemeMode::Light, ThemeMode::Dark] {
        let theme = theme_for(mode);
        let tokens = tokens_for(mode);
        let active = scrollable_style_from_theme(
            &theme,
            ScrollStatus::Active {
                is_horizontal_scrollbar_disabled: false,
                is_vertical_scrollbar_disabled: false,
            },
        );
        let hovered = scrollable_style(mode)(
            &theme,
            ScrollStatus::Hovered {
                is_horizontal_scrollbar_hovered: false,
                is_vertical_scrollbar_hovered: true,
                is_horizontal_scrollbar_disabled: false,
                is_vertical_scrollbar_disabled: false,
            },
        );
        let dragged = scrollable_style(mode)(
            &theme,
            ScrollStatus::Dragged {
                is_horizontal_scrollbar_dragged: false,
                is_vertical_scrollbar_dragged: true,
                is_horizontal_scrollbar_disabled: false,
                is_vertical_scrollbar_disabled: false,
            },
        );

        // Transparent rail — never a dark box fighting surface_raised.
        assert_eq!(active.vertical_rail.background, None);
        assert_eq!(
            active.vertical_rail.scroller.border.radius,
            radius::PILL.into()
        );
        assert_eq!(active.auto_scroll.shadow, no_shadow());

        // Thumb stays distinct from surface_raised and never turns red accent.
        let raised = Background::Color(hex(tokens.surface_raised));
        let accent = Background::Color(hex(tokens.accent));
        for rail in [
            active.vertical_rail,
            hovered.vertical_rail,
            dragged.vertical_rail,
        ] {
            assert_ne!(rail.scroller.background, raised);
            assert_ne!(rail.scroller.background, accent);
        }
        assert_eq!(
            hovered.vertical_rail.scroller.background,
            Background::Color(hex(tokens.text_secondary))
        );
        assert_eq!(
            dragged.vertical_rail.scroller.background,
            Background::Color(hex(tokens.text_primary))
        );
    }
}

#[test]
fn pick_list_field_and_menu_styles_are_token_derived_and_shadowless() {
    for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark] {
        let theme = theme_for(mode);
        let tokens = tokens_for(mode);
        let idle = pick_list_style(mode)(&theme, PickListStatus::Active);
        assert_eq!(idle.background, Background::Color(hex(tokens.surface)));
        assert_eq!(idle.border.color, hex(tokens.divider_strong));
        assert_eq!(idle.border.width, 1.0);
        assert_eq!(idle.text_color, hex(tokens.text_primary));
        assert_eq!(idle.placeholder_color, hex(tokens.text_muted));
        assert_eq!(idle.handle_color, hex(tokens.text_secondary));
        let opened = pick_list_style(mode)(&theme, PickListStatus::Opened { is_hovered: false });
        assert_eq!(opened.border.color, hex(tokens.text_muted));

        let menu = pick_list_menu_style(mode)(&theme);
        assert_eq!(menu.shadow, no_shadow());
        assert_eq!(menu.background, Background::Color(hex(tokens.surface)));
        assert_eq!(menu.border.color, hex(tokens.divider_strong));
        assert_eq!(menu.text_color, hex(tokens.text_secondary));
        assert_eq!(menu.selected_text_color, hex(tokens.text_primary));
        assert_eq!(
            menu.selected_background,
            Background::Color(hex(tokens.surface_raised))
        );
        assert_ne!(
            menu.selected_background,
            Background::Color(hex(tokens.error))
        );
    }
}

#[test]
fn svg_icon_style_tints_every_status_with_the_given_ink() {
    for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark] {
        let theme = theme_for(mode);
        let ink = hex(tokens_for(mode).text_secondary);
        let idle = svg_icon_style(ink)(&theme, SvgStatus::Idle);
        let hovered = svg_icon_style(ink)(&theme, SvgStatus::Hovered);
        assert_eq!(idle.color, Some(ink), "idle must tint with the ink");
        assert_eq!(hovered.color, Some(ink), "hover keeps the same ink");
    }
}

#[test]
fn pressed_status_is_distinct_across_all_button_variants() {
    for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark] {
        let theme = theme_for(mode);
        let checks = [
            (
                "primary",
                primary_button(mode)(&theme, ButtonStatus::Hovered),
                primary_button(mode)(&theme, ButtonStatus::Pressed),
            ),
            (
                "secondary",
                secondary_button(mode)(&theme, ButtonStatus::Hovered),
                secondary_button(mode)(&theme, ButtonStatus::Pressed),
            ),
            (
                "ghost",
                ghost_button(mode)(&theme, ButtonStatus::Hovered),
                ghost_button(mode)(&theme, ButtonStatus::Pressed),
            ),
            (
                "quiet",
                quiet_button(mode)(&theme, ButtonStatus::Hovered),
                quiet_button(mode)(&theme, ButtonStatus::Pressed),
            ),
            (
                "destructive",
                destructive_button(mode)(&theme, ButtonStatus::Hovered),
                destructive_button(mode)(&theme, ButtonStatus::Pressed),
            ),
            (
                "execute",
                execute_button(mode)(&theme, ButtonStatus::Hovered),
                execute_button(mode)(&theme, ButtonStatus::Pressed),
            ),
        ];
        for (name, hovered, pressed) in checks {
            assert_ne!(
                hovered.background, pressed.background,
                "{mode:?} {name} Pressed fill must differ from Hovered"
            );
            assert_eq!(pressed.shadow, no_shadow());
        }
    }
}

#[test]
fn new_wave_styles_are_token_derived_and_shadowless() {
    for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark] {
        let theme = theme_for(mode);
        let tokens = tokens_for(mode);

        let pill_on = pill_button_style(mode, true)(&theme, ButtonStatus::Active);
        assert_eq!(
            pill_on.background,
            Some(Background::Color(highlight_fill(mode)))
        );
        assert_eq!(pill_on.text_color, highlight_ink(mode));
        assert_eq!(pill_on.shadow, no_shadow());
        let pill_off = pill_button_style(mode, false)(&theme, ButtonStatus::Active);
        let pill_off_hover = pill_button_style(mode, false)(&theme, ButtonStatus::Hovered);
        assert_eq!(pill_off.border.color, card_border(mode));
        assert_ne!(pill_off.background, pill_off_hover.background);

        let nav_on = sidebar_nav_pill_style(mode, true)(&theme, ButtonStatus::Active);
        assert_eq!(
            nav_on.background,
            Some(Background::Color(highlight_fill(mode)))
        );
        assert_eq!(nav_on.text_color, highlight_ink(mode));
        assert_eq!(nav_on.border.width, 0.0);
        let nav_off = sidebar_nav_pill_style(mode, false)(&theme, ButtonStatus::Active);
        let nav_off_hover = sidebar_nav_pill_style(mode, false)(&theme, ButtonStatus::Hovered);
        assert_eq!(nav_off.background, None);
        assert!(nav_off_hover.background.is_some());
        assert_eq!(nav_off.border.width, 0.0);

        let selector = model_selector_box_style(mode)(&theme, ButtonStatus::Active);
        assert_eq!(
            selector.background,
            Some(Background::Color(surface_inset(mode)))
        );
        assert_eq!(selector.border.color, card_border(mode));
        assert_eq!(selector.border.radius, 12.0.into());
        assert_eq!(selector.shadow, no_shadow());

        let toast_info = toast_container_style(mode, ToastTone::Info)(&theme);
        assert_eq!(
            toast_info.background,
            Some(Background::Color(surface_elevated(mode)))
        );
        assert_eq!(toast_info.border.color, card_border(mode));
        assert_eq!(
            toast_container_style(mode, ToastTone::Success)(&theme)
                .border
                .color,
            hex(tokens.success)
        );
        assert_eq!(
            toast_container_style(mode, ToastTone::Warning)(&theme)
                .border
                .color,
            hex(tokens.warning)
        );
        assert_eq!(
            toast_container_style(mode, ToastTone::Error)(&theme)
                .border
                .color,
            hex(tokens.error)
        );

        let rec = recording_pill_style(mode)(&theme);
        assert_eq!(rec.background, Some(Background::Color(hex(tokens.accent))));
        assert_eq!(rec.text_color, Some(hex(tokens.accent_ink)));
        assert_eq!(rec.border.radius, radius::PILL.into());
        assert_ne!(rec.background, ai_badge_style(mode)(&theme).background);

        let muted = muted_pill_style(mode)(&theme);
        assert_eq!(
            muted.background,
            Some(Background::Color(surface_elevated(mode)))
        );
        assert_eq!(muted.text_color, Some(hex(tokens.text_secondary)));
        assert_eq!(muted.border.radius, radius::PILL.into());
        assert_ne!(muted.background, rec.background, "red stays recording-only");

        // Read-only Tape marker stamp pill (slice 4): the recessed inset
        // tier — never the raised interactive chip, never the red accent.
        let stamp = marker_stamp_style(mode)(&theme);
        assert_eq!(
            stamp.background,
            Some(Background::Color(surface_inset(mode)))
        );
        assert_eq!(stamp.text_color, Some(hex(tokens.text_secondary)));
        assert_eq!(stamp.border.color, card_border(mode));
        assert_eq!(stamp.border.radius, radius::PILL.into());
        assert_eq!(stamp.shadow, no_shadow());
        if mode == ThemeMode::Light {
            assert_ne!(
                stamp.background,
                chip_style(mode)(&theme).background,
                "read-only strip stays distinct from interactive chips on Light"
            );
        }
        assert_ne!(
            stamp.background,
            Some(Background::Color(hex(tokens.accent)))
        );

        let mascot = mascot_container_style(mode)(&theme);
        assert_eq!(mascot.background, None);
        assert_eq!(mascot.border.width, 0.0);
        assert_eq!(mascot.shadow, no_shadow());

        // Live Tape header status dot: solid `color` fill at PILL radius,
        // no border or shadow — the caller picks Signal Red strictly while
        // recording, the muted token for paused/idle.
        let dot = tape_status_dot_style(hex(tokens.accent))(&theme);
        assert_eq!(dot.background, Some(Background::Color(hex(tokens.accent))));
        assert_eq!(dot.text_color, None);
        assert_eq!(dot.border.width, 0.0);
        assert_eq!(dot.border.radius, radius::PILL.into());
        assert_eq!(dot.shadow, no_shadow());
        let muted_dot = tape_status_dot_style(hex(tokens.text_muted))(&theme);
        assert_ne!(
            muted_dot.background, dot.background,
            "the muted dot never borrows the recording accent"
        );

        let idle_ink = hex(tokens.text_secondary);
        let hover_ink = hex(tokens.text_primary);
        assert_eq!(
            svg_icon_style_interactive(idle_ink, hover_ink)(&theme, SvgStatus::Idle).color,
            Some(idle_ink)
        );
        assert_eq!(
            svg_icon_style_interactive(idle_ink, hover_ink)(&theme, SvgStatus::Hovered).color,
            Some(hover_ink)
        );
    }
}

#[test]
fn adw_styles_are_token_derived_and_shadowless() {
    for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark] {
        let theme = super::super::theme_for(mode);
        let tokens = tokens_for(mode);

        let side = sidebar_pane_style(mode)(&theme);
        assert_eq!(
            side.background,
            Some(Background::Color(sidebar_surface(mode)))
        );
        assert_eq!(side.border.width, 0.0);
        assert_eq!(side.border.radius, radius::NONE.into());
        assert_eq!(side.shadow, no_shadow());

        let hdr = header_bar_style(mode)(&theme);
        assert_eq!(
            hdr.background,
            Some(Background::Color(hex(tokens.background)))
        );
        assert_eq!(hdr.border.width, 0.0);
        assert_eq!(hdr.border.radius, radius::NONE.into());
        assert_eq!(hdr.shadow, no_shadow());

        let boxed = boxed_list_style(mode)(&theme);
        assert_eq!(
            boxed.background,
            Some(Background::Color(hex(tokens.surface)))
        );
        assert_eq!(boxed.border.color, card_border(mode));
        assert_eq!(boxed.border.width, 1.0);
        assert_eq!(boxed.border.radius, ADW_CARD_RADIUS.into());
        assert_eq!(boxed.shadow, no_shadow());

        let card_idle = adw_card_button_style(mode, false)(&theme, ButtonStatus::Active);
        let card_sel = adw_card_button_style(mode, true)(&theme, ButtonStatus::Active);
        assert_eq!(card_idle.border.radius, ADW_CARD_RADIUS.into());
        assert_eq!(card_sel.border.color, hex(tokens.divider_strong));
        assert_eq!(card_idle.shadow, no_shadow());
        assert_eq!(card_sel.shadow, no_shadow());

        let proc_card = adw_processing_card_button_style(mode, false)(&theme, ButtonStatus::Active);
        assert_eq!(proc_card.border.radius, ADW_CARD_RADIUS.into());
        assert_eq!(proc_card.border.width, 1.5);
        assert_eq!(proc_card.shadow, no_shadow());

        let row_idle = adw_row_button_style(mode, false)(&theme, ButtonStatus::Active);
        let row_hover = adw_row_button_style(mode, false)(&theme, ButtonStatus::Hovered);
        let row_sel = adw_row_button_style(mode, true)(&theme, ButtonStatus::Active);
        assert_eq!(row_idle.background, None);
        assert_eq!(
            row_hover.background,
            Some(Background::Color(surface_inset(mode)))
        );
        assert_eq!(
            row_sel.background,
            Some(Background::Color(surface_inset(mode)))
        );
        assert_eq!(row_idle.border.radius, radius::NONE.into());
        assert_eq!(row_idle.shadow, no_shadow());

        let nested = adw_expander_nested_style(mode)(&theme);
        assert_eq!(
            nested.background,
            Some(Background::Color(surface_inset(mode)))
        );
        assert_eq!(nested.border.width, 0.0);
        assert_eq!(nested.border.radius, radius::NONE.into());
        assert_eq!(nested.shadow, no_shadow());

        let track = adw_toggle_group_track_style(mode)(&theme);
        assert_eq!(
            track.background,
            Some(Background::Color(surface_inset(mode)))
        );
        assert_eq!(track.border.color, card_border(mode));
        assert_eq!(track.border.radius, ADW_TOGGLE_RADIUS.into());
        assert_eq!(track.shadow, no_shadow());

        let seg_on = adw_toggle_group_item_style(mode, true)(&theme, ButtonStatus::Active);
        let seg_off = adw_toggle_group_item_style(mode, false)(&theme, ButtonStatus::Active);
        assert_eq!(
            seg_on.background,
            Some(Background::Color(highlight_fill(mode)))
        );
        assert_eq!(seg_on.text_color, highlight_ink(mode));
        assert_eq!(seg_on.border.radius, radius::SMALL.into());
        assert_eq!(seg_off.background, None);
        assert_eq!(seg_off.border.radius, radius::SMALL.into());
        assert_eq!(seg_on.shadow, no_shadow());

        let nav_on = adw_nav_row_style(mode, true)(&theme, ButtonStatus::Active);
        let nav_off = adw_nav_row_style(mode, false)(&theme, ButtonStatus::Active);
        let nav_off_hover = adw_nav_row_style(mode, false)(&theme, ButtonStatus::Hovered);
        assert_eq!(nav_on.border.radius, ADW_NAV_RADIUS.into());
        assert_eq!(nav_on.border.width, 1.0);
        assert_eq!(nav_on.text_color, hex(tokens.text_display));
        assert_eq!(nav_off.background, None);
        assert!(nav_off_hover.background.is_some());
        assert_eq!(nav_off.border.radius, ADW_NAV_RADIUS.into());
        assert_eq!(nav_off.border.width, 0.0);
        assert_eq!(nav_on.shadow, no_shadow());
        assert_eq!(nav_off.shadow, no_shadow());

        assert_eq!(
            row_radius(RowCorners::None),
            iced::border::Radius::default()
        );
        assert_eq!(
            row_radius(RowCorners::Top),
            iced::border::top(ADW_INNER_RADIUS)
        );
        assert_eq!(
            row_radius(RowCorners::Bottom),
            iced::border::bottom(ADW_INNER_RADIUS)
        );
        assert_eq!(
            row_radius(RowCorners::Both),
            iced::border::radius(ADW_INNER_RADIUS)
        );

        let row_top = adw_row_button_style_with_corners(mode, false, RowCorners::Top)(
            &theme,
            ButtonStatus::Pressed,
        );
        assert_eq!(row_top.border.radius, iced::border::top(ADW_INNER_RADIUS));
        assert_eq!(row_top.shadow, no_shadow());

        let nested_idle = adw_nested_row_button_style(mode, false, RowCorners::Bottom)(
            &theme,
            ButtonStatus::Active,
        );
        let nested_sel = adw_nested_row_button_style(mode, true, RowCorners::Bottom)(
            &theme,
            ButtonStatus::Active,
        );
        let nested_hov = adw_nested_row_button_style(mode, false, RowCorners::Bottom)(
            &theme,
            ButtonStatus::Hovered,
        );
        assert_eq!(nested_idle.background, None);
        assert_ne!(
            nested_sel.background,
            Some(Background::Color(surface_inset(mode)))
        );
        assert_ne!(
            nested_hov.background,
            Some(Background::Color(surface_inset(mode)))
        );
        assert_eq!(
            nested_sel.border.radius,
            iced::border::bottom(ADW_INNER_RADIUS)
        );
        assert_eq!(nested_sel.shadow, no_shadow());

        let nested_bottom =
            adw_expander_nested_style_with_corners(mode, RowCorners::Bottom)(&theme);
        assert_eq!(
            nested_bottom.border.radius,
            iced::border::bottom(ADW_INNER_RADIUS)
        );
        assert_eq!(nested_bottom.shadow, no_shadow());

        let pane_hdr = adw_pane_header_bar_style(mode)(&theme);
        assert_eq!(
            pane_hdr.background,
            Some(Background::Color(sidebar_surface(mode)))
        );
        assert_eq!(pane_hdr.shadow, no_shadow());

        let inset_panel = adw_inset_panel_style(mode)(&theme);
        assert_eq!(inset_panel.border.radius, ADW_TOGGLE_RADIUS.into());
        assert_eq!(inset_panel.shadow, no_shadow());

        let float_panel = adw_floating_panel_style(mode)(&theme);
        assert_eq!(float_panel.border.radius, ADW_CARD_RADIUS.into());
        assert_eq!(float_panel.shadow, no_shadow());

        let tip = adw_tooltip_style(mode)(&theme);
        assert_eq!(tip.border.radius, radius::SMALL.into());
        assert_eq!(tip.shadow, no_shadow());

        let drawer = adw_overlay_drawer_style(mode)(&theme);
        assert_eq!(
            drawer.background,
            Some(Background::Color(sidebar_surface(mode)))
        );
        assert_eq!(drawer.border.radius, iced::border::right(ADW_CARD_RADIUS));
        assert_eq!(drawer.shadow, no_shadow());

        let media = adw_media_frame_style(mode)(&theme);
        assert_eq!(media.border.radius, ADW_TOGGLE_RADIUS.into());
        assert_eq!(media.shadow, no_shadow());

        let confirm = adw_confirmation_banner_style(mode)(&theme);
        assert_eq!(confirm.border.radius, ADW_TOGGLE_RADIUS.into());
        assert_eq!(confirm.border.color, hex(tokens.error));
        assert_eq!(confirm.shadow, no_shadow());

        let err_ghost = on_error_ghost_button(mode)(&theme, ButtonStatus::Hovered);
        assert_eq!(err_ghost.text_color, hex(tokens.accent_ink));
        assert_eq!(err_ghost.border.radius, radius::SMALL.into());
        assert!(err_ghost.background.is_some());
        assert_eq!(err_ghost.shadow, no_shadow());
    }
}
