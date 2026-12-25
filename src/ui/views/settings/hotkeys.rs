//! Settings → Capture tab: clipboard auto-detect and task due reminders,
//! click-to-rebind in-app shortcuts, read-only workspace navigation and
//! dismiss reference, and three-tier global shortcuts (Native / Wayland Portal
//! / Compositor config + opt-in Niri apply).

use crate::app::ipc_runtime::global_compositor_snippet;
use crate::app::{
    AppMessage, AppState, CaptureMessage, GlobalHotkeyAction, GlobalHotkeyBackend, HotkeyAction,
    HotkeyMessage, ThemeMode, WorkspaceView,
};
use crate::ui::components::controls::{ButtonVariant, action_button, chip, pill_toggle_switch};
use crate::ui::components::feedback::compact_copy_icon_button;
use crate::ui::components::surfaces::{divider_subtle, keycap, surface_raised_panel};
use crate::ui::theme::fonts::{MONO_FONT, UI_FONT, UI_FONT_SEMIBOLD};
use crate::ui::theme::{parse_hex, spacing, tokens_for, typography};
use crate::ui::views::{SIDEBAR_NAV_VIEWS, meta_pair, section_label, view_label};
use iced::widget::{Column, Row, button, column, container, text};
use iced::{Alignment, Element, Length};

use super::{
    card_description, collapsible_card_header, setting_row, settings_card, settings_card_header,
};

/// Title column for a shortcut row; omits the caption entirely when `detail` is `None`.
fn shortcut_label_col<'a>(
    mode: ThemeMode,
    title: &'static str,
    detail: Option<&'static str>,
) -> Element<'a, AppMessage> {
    let tokens = tokens_for(mode);
    let heading = text(title)
        .font(UI_FONT_SEMIBOLD)
        .size(typography::BODY)
        .color(parse_hex(tokens.text_primary));
    match detail {
        Some(copy) => column![
            heading,
            text(copy)
                .font(UI_FONT)
                .size(typography::CAPTION)
                .color(parse_hex(tokens.text_muted)),
        ]
        .spacing(spacing::XS)
        .width(Length::Fill)
        .into(),
        None => heading.width(Length::Fill).into(),
    }
}

/// Wide right-aligned keycap column so `"CTRL+1 / 2 / 3 / 4 / 5 / ,"` never clips.
const HOTKEY_KEYCAP_WIDTH: f32 = 228.0;

/// Keycap copy for workspace navigation, generated from the canonical
/// sidebar nav list so the hotkey reference can never drift from the
/// dynamic `Ctrl/Cmd+1..=N` mapping in [`crate::ui::keyboard`]. Cached in a
/// `OnceLock` so repeated Settings rebuilds never allocate a new keycap.
fn nav_shortcut_keycap() -> &'static str {
    static KEYCAP: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    KEYCAP
        .get_or_init(|| {
            let digits: Vec<String> = (1..=SIDEBAR_NAV_VIEWS.len())
                .map(|n| n.to_string())
                .collect();
            format!("CTRL+{} / ,", digits.join(" / "))
        })
        .as_str()
}

/// Detail copy listing every sidebar destination label (Settings last,
/// reached via `,`), derived from the same canonical list as the keycap.
fn nav_shortcut_detail() -> &'static str {
    static DETAIL: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    DETAIL
        .get_or_init(|| {
            let names: Vec<&'static str> = SIDEBAR_NAV_VIEWS
                .iter()
                .map(|view| view_label(*view))
                .collect();
            format!(
                "Jump to {}, or press , for {}.",
                names.join(", "),
                view_label(WorkspaceView::Settings)
            )
        })
        .as_str()
}

/// Wide click-to-rebind keycap button aligned cleanly inside the 228px slot.
fn hotkey_keycap_button<'a>(
    mode: ThemeMode,
    label: String,
    on_press: Option<AppMessage>,
    active: bool,
) -> Element<'a, AppMessage> {
    let variant = if active {
        ButtonVariant::Execute
    } else {
        ButtonVariant::Secondary
    };
    let btn = button(
        text(label)
            .font(MONO_FONT)
            .size(typography::CAPTION)
            .align_x(Alignment::Center),
    )
    .padding([spacing::XS, spacing::SM])
    .style(variant.style_fn(mode));
    let btn = match on_press {
        Some(message) => btn.on_press(message),
        None => btn,
    };
    container(btn)
        .width(Length::Fixed(HOTKEY_KEYCAP_WIDTH))
        .align_x(Alignment::End)
        .into()
}

/// Settings → Capture: behavior toggles (clipboard & reminders), click-to-rebind
/// in-app shortcuts, and three-tier global shortcuts.
pub(super) fn hotkeys_section<'a>(state: &'a AppState, mode: ThemeMode) -> Element<'a, AppMessage> {
    let tokens = tokens_for(mode);
    let pack = state.icon_pack;

    // Card 1 — Capture & reminders (moved from Appearance to match Mobile).
    let capture_card = settings_card(
        mode,
        column![
            settings_card_header(mode, "Capture & reminders", None),
            setting_row(
                mode,
                "Clipboard auto-detect",
                Some("Suggest capture for copied text or images."),
                pill_toggle_switch(mode, state.clipboard_suggest_enabled, |on| {
                    AppMessage::Capture(CaptureMessage::SetClipboardSuggestEnabled(on))
                }),
            ),
            divider_subtle(mode),
            setting_row(
                mode,
                "Task due reminders",
                Some("Notify when tasks are due."),
                pill_toggle_switch(
                    mode,
                    state.task_reminders_enabled,
                    AppMessage::SetTaskRemindersEnabled,
                ),
            ),
        ]
        .spacing(spacing::SM),
    );

    let customisable: [(HotkeyAction, Option<&'static str>); 6] = [
        (
            HotkeyAction::EssentialKey,
            Some("Tap for text, hold for voice & screen."),
        ),
        (HotkeyAction::LongVoice, Some("Hands-free recording.")),
        (HotkeyAction::PasteIntoCapture, None),
        (HotkeyAction::Search, None),
        (HotkeyAction::ToggleSidebar, None),
        (HotkeyAction::Settings, None),
    ];

    let mut body: Vec<Element<'a, AppMessage>> = vec![
        settings_card_header(
            mode,
            "Shortcuts",
            Some(
                action_button(
                    mode,
                    ButtonVariant::Ghost,
                    "Reset",
                    Some(AppMessage::Hotkey(HotkeyMessage::ResetHotkeyBindings)),
                )
                .into(),
            ),
        ),
        card_description(mode, "Click a shortcut to rebind. Esc cancels."),
    ];
    for (idx, (action, detail)) in customisable.into_iter().enumerate() {
        if idx > 0 {
            body.push(divider_subtle(mode).into());
        }
        let rebinding = state.hotkey_rebind.rebinding_hotkey == Some(action);
        let keycap_label = if rebinding {
            "PRESS KEYS…".to_owned()
        } else {
            state.hotkey_bindings.combo(action).label()
        };
        body.push(
            Row::with_children(vec![
                shortcut_label_col(mode, action.label(), detail),
                hotkey_keycap_button(
                    mode,
                    keycap_label,
                    Some(AppMessage::Hotkey(HotkeyMessage::BeginHotkeyRebind(action))),
                    rebinding,
                ),
            ])
            .align_y(Alignment::Center)
            .spacing(spacing::MD)
            .into(),
        );
    }
    if let Some(feedback) = &state.hotkey_rebind.hotkey_rebind_feedback {
        body.push(
            text(feedback)
                .font(UI_FONT)
                .size(typography::SMALL)
                .color(parse_hex(tokens.error))
                .width(Length::Fill)
                .into(),
        );
    }
    body.push(divider_subtle(mode).into());
    body.push(section_label(mode, "FIXED"));

    // Fixed, non-rebindable reference rows in the same right-aligned slot.
    let fixed_rows: [(&'static str, &'static str, Option<&'static str>); 2] = [
        (
            nav_shortcut_keycap(),
            "Workspace Navigation",
            Some(nav_shortcut_detail()),
        ),
        ("ESC", "Dismiss Overlay", None),
    ];
    for (idx, (shortcut, title, detail)) in fixed_rows.into_iter().enumerate() {
        if idx > 0 {
            body.push(divider_subtle(mode).into());
        }
        body.push(
            Row::with_children(vec![
                shortcut_label_col(mode, title, detail),
                container(keycap(mode, shortcut))
                    .width(Length::Fixed(HOTKEY_KEYCAP_WIDTH))
                    .align_x(Alignment::End)
                    .into(),
            ])
            .align_y(Alignment::Center)
            .spacing(spacing::MD)
            .into(),
        );
    }

    // Card 3 — Global shortcuts (ADR-0007 slice 3).
    let status = state.global_hotkey_status.clone();
    let global_rows: [GlobalHotkeyAction; 3] = [
        GlobalHotkeyAction::Capture,
        GlobalHotkeyAction::Voice,
        GlobalHotkeyAction::Search,
    ];
    let global_trailing = Row::with_children(vec![
        chip(mode, status.summary(), false),
        action_button(
            mode,
            ButtonVariant::Ghost,
            "Reset",
            Some(AppMessage::Hotkey(HotkeyMessage::ResetGlobalHotkeyBindings)),
        )
        .into(),
    ])
    .align_y(Alignment::Center)
    .spacing(spacing::SM);

    let mut ipc_body: Vec<Element<'a, AppMessage>> = vec![
        settings_card_header(mode, "Global shortcuts", Some(global_trailing.into())),
        card_description(mode, "Click a keycap and press a Super combo. Esc cancels."),
    ];
    for (idx, action) in global_rows.into_iter().enumerate() {
        if idx > 0 {
            ipc_body.push(divider_subtle(mode).into());
        }
        let rebinding = state.hotkey_rebind.rebinding_global_hotkey == Some(action);
        let keycap_label = if rebinding {
            "PRESS KEYS…".to_owned()
        } else {
            state.global_hotkey_bindings.combo(action).label()
        };
        ipc_body.push(
            Row::with_children(vec![
                shortcut_label_col(mode, action.label(), None),
                hotkey_keycap_button(
                    mode,
                    keycap_label,
                    Some(AppMessage::Hotkey(HotkeyMessage::BeginGlobalHotkeyRebind(
                        action,
                    ))),
                    rebinding,
                ),
            ])
            .align_y(Alignment::Center)
            .spacing(spacing::MD)
            .into(),
        );
    }
    if let Some(feedback) = &state.hotkey_rebind.global_hotkey_rebind_feedback {
        ipc_body.push(
            text(feedback)
                .font(UI_FONT)
                .size(typography::SMALL)
                .color(parse_hex(tokens.error))
                .width(Length::Fill)
                .into(),
        );
    }
    ipc_body.push(divider_subtle(mode).into());
    match status.backend {
        GlobalHotkeyBackend::Native => ipc_body.push(card_description(
            mode,
            "Native hotkeys are active and update immediately.",
        )),
        GlobalHotkeyBackend::WaylandPortal => ipc_body.push(
            action_button(
                mode,
                ButtonVariant::Secondary,
                "Configure Global Shortcuts",
                Some(AppMessage::Hotkey(HotkeyMessage::OpenGlobalShortcutPortal)),
            )
            .into(),
        ),
        GlobalHotkeyBackend::CompositorConfig => {
            if status.detail.as_deref() == Some("niri") {
                ipc_body.push(
                    Row::with_children(vec![
                        action_button(
                            mode,
                            ButtonVariant::Secondary,
                            "Apply to ~/.config/niri/config.kdl",
                            Some(AppMessage::Hotkey(HotkeyMessage::ApplyNiriGlobalHotkeys)),
                        )
                        .into(),
                        text("Updates managed block (.bak saved).")
                            .font(UI_FONT)
                            .size(typography::CAPTION)
                            .color(parse_hex(tokens.text_muted))
                            .width(Length::Fill)
                            .into(),
                    ])
                    .align_y(Alignment::Center)
                    .spacing(spacing::MD)
                    .into(),
                );
                ipc_body.push(divider_subtle(mode).into());
            }
            let expanded = state.hotkey_rebind.compositor_setup_expanded;
            ipc_body.push(collapsible_card_header(
                mode,
                pack,
                "Compositor setup",
                Some("CLI triggers & config snippet".to_owned()),
                None,
                expanded,
                AppMessage::Hotkey(HotkeyMessage::ToggleCompositorSetup),
            ));
            if expanded {
                for (label, command) in [
                    ("CAPTURE", "essencia --trigger capture"),
                    ("VOICE", "essencia --trigger voice"),
                    ("SEARCH", "essencia --trigger search"),
                ] {
                    ipc_body.push(meta_pair(mode, label.to_owned(), command.to_owned()).into());
                }
                if let Some(snippet) =
                    global_compositor_snippet(&status, &state.global_hotkey_bindings)
                {
                    let snippet_header = Row::with_children(vec![
                        text(if status.detail.as_deref() == Some("niri") {
                            "~/.config/niri/config.kdl"
                        } else {
                            "Compositor snippet"
                        })
                        .font(MONO_FONT)
                        .size(typography::CAPTION)
                        .color(parse_hex(tokens.text_muted))
                        .width(Length::Fill)
                        .into(),
                        compact_copy_icon_button(
                            mode,
                            pack,
                            Some(AppMessage::CopyToClipboard(snippet.clone())),
                        ),
                    ])
                    .align_y(Alignment::Center)
                    .spacing(spacing::SM);

                    ipc_body.push(
                        surface_raised_panel(
                            mode,
                            column![
                                snippet_header,
                                divider_subtle(mode),
                                text(snippet)
                                    .font(MONO_FONT)
                                    .size(typography::CAPTION)
                                    .color(parse_hex(tokens.text_primary))
                                    .width(Length::Fill),
                            ]
                            .spacing(spacing::SM),
                        )
                        .width(Length::Fill)
                        .into(),
                    );
                }
            }
        }
        GlobalHotkeyBackend::Inactive => ipc_body.push(
            text("Detecting the global hotkey backend…")
                .font(UI_FONT)
                .size(typography::SMALL)
                .color(parse_hex(tokens.text_muted))
                .width(Length::Fill)
                .into(),
        ),
    }

    let in_app_card = settings_card(mode, Column::with_children(body).spacing(spacing::SM));
    let ipc_card = settings_card(mode, Column::with_children(ipc_body).spacing(spacing::SM));

    column![capture_card, in_app_card, ipc_card]
        .spacing(spacing::MD)
        .width(Length::Fill)
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{
        HotkeyEffect, SettingsTab, ThemeMode, boot_with_theme, update, update_with_effects,
    };
    use crate::ui::views::settings::settings;

    #[test]
    fn hotkey_reference_tracks_the_canonical_sidebar_nav_list() {
        assert_eq!(
            nav_shortcut_keycap(),
            format!(
                "CTRL+{} / ,",
                (1..=SIDEBAR_NAV_VIEWS.len())
                    .map(|n| n.to_string())
                    .collect::<Vec<String>>()
                    .join(" / ")
            ),
        );
        assert!(nav_shortcut_keycap().contains("4"), "Ctrl+4 must be listed");
        let detail = nav_shortcut_detail();
        for view in SIDEBAR_NAV_VIEWS.iter() {
            assert!(
                detail.contains(view_label(*view)),
                "hotkey detail must list '{}'",
                view_label(*view)
            );
        }
        assert!(detail.contains(view_label(WorkspaceView::Settings)));
    }

    #[test]
    fn hotkey_section_renders_live_bindings_rebind_mode_and_feedback() {
        let mut state = boot_with_theme(ThemeMode::Light);
        state.settings_tab = Some(SettingsTab::Hotkeys);
        let _ = settings(&state);
        assert_eq!(state.hotkey_bindings.search.label(), "CTRL+K");

        update(
            &mut state,
            AppMessage::Hotkey(HotkeyMessage::BeginHotkeyRebind(HotkeyAction::Search)),
        );
        assert_eq!(
            state.hotkey_rebind.rebinding_hotkey,
            Some(HotkeyAction::Search)
        );
        let _ = settings(&state);

        update(
            &mut state,
            AppMessage::Hotkey(HotkeyMessage::BeginHotkeyRebind(
                HotkeyAction::ToggleSidebar,
            )),
        );
        update(
            &mut state,
            AppMessage::Hotkey(HotkeyMessage::HotkeyCandidate {
                combo: crate::app::HotkeyCombo {
                    command: true,
                    alt: false,
                    super_key: false,
                    shift: false,
                    key: "k".to_owned(),
                },
            }),
        );
        let feedback = state
            .hotkey_rebind
            .hotkey_rebind_feedback
            .clone()
            .expect("conflict feedback");
        assert!(feedback.contains("Spotlight Search"));
        assert_eq!(
            state.hotkey_rebind.rebinding_hotkey,
            Some(HotkeyAction::ToggleSidebar),
            "a rejected combo keeps capture mode open"
        );
        let _ = settings(&state);

        update(
            &mut state,
            AppMessage::Hotkey(HotkeyMessage::BeginHotkeyRebind(HotkeyAction::Search)),
        );
        update(
            &mut state,
            AppMessage::Hotkey(HotkeyMessage::HotkeyCandidate {
                combo: crate::app::HotkeyCombo {
                    command: true,
                    alt: false,
                    super_key: false,
                    shift: false,
                    key: "j".to_owned(),
                },
            }),
        );
        assert_eq!(state.hotkey_bindings.search.label(), "CTRL+J");
        assert_eq!(state.hotkey_rebind.rebinding_hotkey, None);
        let _ = settings(&state);
    }

    #[test]
    fn hotkey_reset_and_escape_cancel_round_trip_through_the_view() {
        let mut state = boot_with_theme(ThemeMode::Light);
        state.settings_tab = Some(SettingsTab::Hotkeys);
        update(
            &mut state,
            AppMessage::Hotkey(HotkeyMessage::BeginHotkeyRebind(
                HotkeyAction::ToggleSidebar,
            )),
        );
        update(
            &mut state,
            AppMessage::Hotkey(HotkeyMessage::HotkeyCandidate {
                combo: crate::app::HotkeyCombo {
                    command: false,
                    alt: true,
                    super_key: false,
                    shift: false,
                    key: "b".to_owned(),
                },
            }),
        );
        assert!(state.hotkey_bindings.sidebar.alt);
        let _ = settings(&state);

        update(&mut state, AppMessage::CloseOverlay);
        assert_eq!(state.hotkey_rebind.rebinding_hotkey, None);

        update(
            &mut state,
            AppMessage::Hotkey(HotkeyMessage::ResetHotkeyBindings),
        );
        assert_eq!(state.hotkey_bindings, crate::app::HotkeyBindings::default());
        let _ = settings(&state);
    }

    #[test]
    fn global_shortcuts_card_renders_across_all_backend_tiers() {
        let statuses = [
            crate::app::GlobalHotkeyStatus::default(),
            crate::app::GlobalHotkeyStatus {
                backend: crate::app::GlobalHotkeyBackend::Native,
                detail: None,
            },
            crate::app::GlobalHotkeyStatus {
                backend: crate::app::GlobalHotkeyBackend::WaylandPortal,
                detail: None,
            },
            crate::app::GlobalHotkeyStatus {
                backend: crate::app::GlobalHotkeyBackend::CompositorConfig,
                detail: Some("niri".to_owned()),
            },
            crate::app::GlobalHotkeyStatus {
                backend: crate::app::GlobalHotkeyBackend::CompositorConfig,
                detail: Some("hyprland".to_owned()),
            },
            crate::app::GlobalHotkeyStatus {
                backend: crate::app::GlobalHotkeyBackend::CompositorConfig,
                detail: Some("cosmic".to_owned()),
            },
        ];
        for status in statuses {
            for rebinding in [None, Some(GlobalHotkeyAction::Capture)] {
                let mut state = boot_with_theme(ThemeMode::Dark);
                state.settings_tab = Some(SettingsTab::Hotkeys);
                state.global_hotkey_status = status.clone();
                state.hotkey_rebind.rebinding_global_hotkey = rebinding;
                state.hotkey_rebind.global_hotkey_rebind_feedback = Some(
                    "SUPER+ALT+R is already bound to Global Voice Recording - pick another combo."
                        .to_owned(),
                );
                let _ = settings(&state);
            }
        }
    }

    #[test]
    fn global_rebind_flow_conflicts_rejects_ctrl_saves_and_resets() {
        let mut state = boot_with_theme(ThemeMode::Light);
        state.settings_tab = Some(SettingsTab::Hotkeys);
        update(
            &mut state,
            AppMessage::Hotkey(HotkeyMessage::BeginGlobalHotkeyRebind(
                GlobalHotkeyAction::Capture,
            )),
        );
        assert_eq!(
            state.hotkey_rebind.rebinding_global_hotkey,
            Some(GlobalHotkeyAction::Capture)
        );
        let _ = settings(&state);

        let _ = update_with_effects(
            &mut state,
            AppMessage::Hotkey(HotkeyMessage::CommitGlobalHotkeyRebind {
                combo: crate::app::HotkeyCombo {
                    command: false,
                    super_key: true,
                    alt: true,
                    shift: false,
                    key: "k".to_owned(),
                },
            }),
        );
        let feedback = state
            .hotkey_rebind
            .global_hotkey_rebind_feedback
            .clone()
            .expect("conflict copy");
        assert!(feedback.contains("SUPER+ALT+K"));
        assert!(feedback.contains("Global Search"));
        assert_eq!(
            state.hotkey_rebind.rebinding_global_hotkey,
            Some(GlobalHotkeyAction::Capture)
        );

        let _ = update_with_effects(
            &mut state,
            AppMessage::Hotkey(HotkeyMessage::CommitGlobalHotkeyRebind {
                combo: crate::app::HotkeyCombo {
                    command: true,
                    super_key: true,
                    alt: false,
                    shift: false,
                    key: "e".to_owned(),
                },
            }),
        );
        assert_eq!(
            state.hotkey_rebind.rebinding_global_hotkey,
            Some(GlobalHotkeyAction::Capture)
        );

        let effects = update_with_effects(
            &mut state,
            AppMessage::Hotkey(HotkeyMessage::CommitGlobalHotkeyRebind {
                combo: crate::app::HotkeyCombo {
                    command: false,
                    super_key: true,
                    alt: true,
                    shift: false,
                    key: "t".to_owned(),
                },
            }),
        );
        assert_eq!(state.global_hotkey_bindings.capture.key, "t");
        assert_eq!(state.hotkey_rebind.rebinding_global_hotkey, None);
        assert!(state.hotkey_rebind.global_hotkey_rebind_feedback.is_none());
        assert!(matches!(
            effects.as_slice(),
            [crate::app::AppEffect::Hotkey(
                HotkeyEffect::StoreSaveGlobalHotkeys { .. }
            )]
        ));

        update(
            &mut state,
            AppMessage::Hotkey(HotkeyMessage::ResetGlobalHotkeyBindings),
        );
        assert_eq!(
            state.global_hotkey_bindings,
            crate::app::GlobalHotkeyBindings::default()
        );
        let _ = settings(&state);
    }

    #[test]
    fn portal_and_niri_messages_emit_hotkey_family_effects() {
        let mut state = boot_with_theme(ThemeMode::Light);
        assert_eq!(
            update_with_effects(
                &mut state,
                AppMessage::Hotkey(HotkeyMessage::OpenGlobalShortcutPortal)
            ),
            vec![crate::app::AppEffect::Hotkey(
                HotkeyEffect::OpenGlobalShortcutPortal
            )]
        );
        let effects = update_with_effects(
            &mut state,
            AppMessage::Hotkey(HotkeyMessage::ApplyNiriGlobalHotkeys),
        );
        assert_eq!(effects.len(), 1);
        assert!(effects[0].is_hotkey());
        match &effects[0] {
            crate::app::AppEffect::Hotkey(HotkeyEffect::ApplyNiriGlobalHotkeys { bindings }) => {
                assert_eq!(
                    *bindings,
                    crate::app::GlobalHotkeyBindings::default().encode()
                );
            }
            other => panic!("expected the Niri apply effect, got {other:?}"),
        }
    }

    #[test]
    fn clipboard_auto_detect_switch_toggles_state_and_rebuilds_capture() {
        let mut state = boot_with_theme(ThemeMode::Light);
        update(
            &mut state,
            AppMessage::SelectSettingsTab(Some(SettingsTab::Hotkeys)),
        );
        assert!(
            state.clipboard_suggest_enabled,
            "switch renders on by default"
        );
        let _ = settings(&state);
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::SetClipboardSuggestEnabled(false)),
        );
        assert!(!state.clipboard_suggest_enabled);
        assert!(
            state.clipboard_preview.is_none(),
            "off clears the suggestion banner"
        );
        let _ = settings(&state);
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::SetClipboardSuggestEnabled(true)),
        );
        assert!(state.clipboard_suggest_enabled);
        let _ = settings(&state);
    }

    #[test]
    fn task_due_reminders_switch_defaults_off_toggles_and_rebuilds_capture() {
        let mut state = boot_with_theme(ThemeMode::Light);
        update(
            &mut state,
            AppMessage::SelectSettingsTab(Some(SettingsTab::Hotkeys)),
        );
        assert!(
            !state.task_reminders_enabled,
            "reminders are opt-in, so the switch renders off"
        );
        let _ = settings(&state);
        update(&mut state, AppMessage::SetTaskRemindersEnabled(true));
        assert!(state.task_reminders_enabled);
        let _ = settings(&state);
        update(&mut state, AppMessage::SetTaskRemindersEnabled(false));
        assert!(!state.task_reminders_enabled);
        let _ = settings(&state);
    }

    #[test]
    fn compositor_setup_disclosure_toggles_collapsed_and_expanded_in_all_themes() {
        for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark] {
            let mut state = boot_with_theme(mode);
            state.settings_tab = Some(SettingsTab::Hotkeys);
            state.global_hotkey_status = crate::app::GlobalHotkeyStatus {
                backend: GlobalHotkeyBackend::CompositorConfig,
                detail: Some("niri".to_owned()),
            };
            assert!(!state.hotkey_rebind.compositor_setup_expanded);
            let _ = settings(&state);

            update(
                &mut state,
                AppMessage::Hotkey(HotkeyMessage::ToggleCompositorSetup),
            );
            assert!(state.hotkey_rebind.compositor_setup_expanded);
            let _ = settings(&state);

            update(
                &mut state,
                AppMessage::Hotkey(HotkeyMessage::ToggleCompositorSetup),
            );
            assert!(!state.hotkey_rebind.compositor_setup_expanded);
        }
    }
}
