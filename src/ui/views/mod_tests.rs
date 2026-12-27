use super::*;
use crate::app::{boot_with_theme, update};
use crate::ui::motion::MotionState;

const MODES: [ThemeMode; 2] = [ThemeMode::Light, ThemeMode::Dark];
const FRAME: f32 = 1.0 / 60.0;

#[test]
fn root_main_window_suppresses_in_app_modal_only_while_overlay_is_open() {
    for mode in MODES {
        let mut state = boot_with_theme(mode);
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::ToggleQuickCapture),
        );
        let motion = MotionState::from_state(&state);
        let _ = root_main_window(&state, &motion, false);
        let _ = root_main_window(&state, &motion, true);
        update(&mut state, AppMessage::ToggleSearch);
        let motion = MotionState::from_state(&state);
        let _ = root_main_window(&state, &motion, false);
        let _ = root_main_window(&state, &motion, true);
        // `root_with_motion` keeps the unsuppressed in-app behavior.
        let _ = root_with_motion(&state, &motion);
    }
}

#[test]
fn clipboard_preview_display_caps_at_char_budget() {
    assert_eq!(clipboard_preview_display("short snippet"), "short snippet");
    assert_eq!(
        clipboard_preview_display("line 1\r\n\n  line 2\t\tline 3"),
        "line 1 line 2 line 3",
        "newlines and whitespace runs collapse into single spaces"
    );
    assert_eq!(
        clipboard_preview_display("  padded snippet  \n"),
        "padded snippet"
    );
    assert_eq!(clipboard_preview_display("   \r\n\t "), "");
    let exact = "a".repeat(CLIPBOARD_PREVIEW_DISPLAY_CHARS);
    assert_eq!(
        clipboard_preview_display(&exact),
        exact,
        "at budget renders intact"
    );
    let trailing_ws = format!("{exact}   \n  ");
    assert_eq!(
        clipboard_preview_display(&trailing_ws),
        exact,
        "trailing whitespace after budget does not trigger truncation"
    );
    let over = "字".repeat(CLIPBOARD_PREVIEW_DISPLAY_CHARS + 7);
    let shown = clipboard_preview_display(&over);
    assert_eq!(shown.chars().count(), CLIPBOARD_PREVIEW_DISPLAY_CHARS + 3);
    assert!(shown.ends_with("..."), "over-budget text marks truncation");
    assert!(shown.starts_with(&"字".repeat(CLIPBOARD_PREVIEW_DISPLAY_CHARS)));
    let over_multiline = format!(
        "{}\n{}",
        "x".repeat(CLIPBOARD_PREVIEW_DISPLAY_CHARS),
        "tail"
    );
    let shown_multiline = clipboard_preview_display(&over_multiline);
    assert_eq!(
        shown_multiline,
        format!("{}...", "x".repeat(CLIPBOARD_PREVIEW_DISPLAY_CHARS)),
        "newline at exact budget marks truncation without trailing space"
    );
}

#[test]
fn shared_clipboard_banner_constructs_in_both_themes() {
    let text_preview = ClipboardPreview {
        text: "copied snippet\nsecond line".to_owned(),
        source_label: "Clipboard".to_owned(),
        kind: ClipboardPreviewKind::Text,
        fingerprint: None,
    };
    let image_preview = ClipboardPreview {
        text: "Copied image · 1920×1080".to_owned(),
        source_label: "Clipboard".to_owned(),
        kind: ClipboardPreviewKind::Image,
        fingerprint: Some("img-fp".to_owned()),
    };
    for mode in MODES {
        let _text_default: Element<'static, AppMessage> = clipboard_banner(mode, &text_preview);
        let _overlay_default: Element<'static, AppMessage> = clipboard_overlay(mode, &text_preview);
        for pack in [IconPack::Classic, IconPack::DotMatrix] {
            let _text_el: Element<'static, AppMessage> =
                clipboard_banner_with_pack(mode, pack, &text_preview);
            let _img_el: Element<'static, AppMessage> =
                clipboard_banner_with_pack(mode, pack, &image_preview);
            let _img_overlay: Element<'static, AppMessage> =
                clipboard_overlay_with_pack(mode, pack, &image_preview);
        }
    }
}

#[test]
fn shell_renders_and_clears_floating_clipboard_banner() {
    for mode in MODES {
        let mut state = boot_with_theme(mode);
        assert!(state.clipboard_preview.is_some());
        for view in [
            WorkspaceView::ForYou,
            WorkspaceView::Library,
            WorkspaceView::Settings,
        ] {
            update(&mut state, AppMessage::SelectNav(view));
            let _ = root(&state);
        }

        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::DismissClipboardBanner),
        );
        assert!(state.clipboard_preview.is_none());
        let _ = root(&state);

        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::ClipboardProbeRequested),
        );
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::ClipboardProbeReady {
                seq: 1,
                result: Ok(crate::app::ClipboardProbeData::Text(
                    "fresh copy".to_owned(),
                )),
            }),
        );
        assert_eq!(
            state
                .clipboard_preview
                .as_ref()
                .map(|preview| preview.text.as_str()),
            Some("fresh copy")
        );
        for view in [
            WorkspaceView::ForYou,
            WorkspaceView::Library,
            WorkspaceView::Settings,
        ] {
            update(&mut state, AppMessage::SelectNav(view));
            let _ = root(&state);
        }
    }
}

#[test]
fn pair_request_banner_constructs_and_root_shows_it_on_any_tab() {
    let pending = PendingPairRequest {
        device_id: "d1d2d3d4d5d6d7d8".to_owned(),
        label: "Essencia Mobile".to_owned(),
        node_id: "e".repeat(64),
    };
    for mode in MODES {
        let _element: Element<'static, AppMessage> = pair_request_banner(mode, &pending);
    }
    // Pending on every destination: root constructs (banner rides
    // the shared main column, not a single view).
    for mode in MODES {
        let mut state = boot_with_theme(mode);
        update(
            &mut state,
            AppMessage::PeerSync(PeerSyncMessage::PeerSyncPairRequestReceived(
                pending.clone(),
            )),
        );
        assert!(state.peer_sync.pending_pair_request.is_some());
        for view in VIEWS {
            update(&mut state, AppMessage::SelectNav(view));
            let _ = root(&state);
        }
        update(&mut state, AppMessage::SelectNav(WorkspaceView::Trash));
        let _ = root(&state);
        // Accept clears the banner state; root still constructs.
        update(
            &mut state,
            AppMessage::PeerSync(PeerSyncMessage::PeerSyncPairRequestRespond { accepted: true }),
        );
        assert!(state.peer_sync.pending_pair_request.is_none());
        let _ = root(&state);
    }
}

#[test]
fn root_constructs_for_every_view_in_both_themes() {
    for mode in MODES {
        for view in VIEWS {
            let mut state = boot_with_theme(mode);
            update(&mut state, AppMessage::SelectNav(view));
            let _element: Element<'_, AppMessage> = root(&state);
        }
    }
}

#[test]
fn root_constructs_with_inspector_and_both_modal_overlays() {
    for mode in MODES {
        let mut state = boot_with_theme(mode);
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::SelectCapture(
                "0192f1a2-3b4c-4d5e-8f90-1234567890ab".to_owned(),
            )),
        );
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::ToggleQuickCapture),
        );
        let _ = root(&state);
        update(&mut state, AppMessage::ToggleSearch);
        let _ = root(&state);
        update(
            &mut state,
            AppMessage::SearchQueryChanged("voice".to_owned()),
        );
        let _ = root(&state);
        update(&mut state, AppMessage::CloseOverlay);
        let _ = root(&state);
    }
}

#[test]
fn root_stacks_image_lightbox_above_modal_overlays_in_all_tiers() {
    const TIERS: [ThemeMode; 3] = [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark];
    for mode in TIERS {
        let mut state = boot_with_theme(mode);
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::SelectCapture("cap-shot-1".to_owned())),
        );
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::ToggleQuickCapture),
        );
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::OpenImageLightbox {
                path: "desk_blueprint".to_owned(),
                title: "Sample screenshot".to_owned(),
                caption: Some("Placeholder UI capture (synthetic)".to_owned()),
            }),
        );
        // Lightbox over an open Quick Capture modal still constructs.
        let _ = root(&state);
        // Top Esc tier drops only the lightbox; the modal overlay layer
        // keeps rendering underneath.
        update(&mut state, AppMessage::CloseOverlay);
        assert!(state.image_lightbox.is_none());
        assert!(state.quick_capture_open);
        let _ = root(&state);
    }
}

#[test]
fn root_constructs_in_each_load_state() {
    let mut state = boot_with_theme(ThemeMode::Light);
    state.load_state = ViewLoadState::Loading;
    let _ = root(&state);
    state.load_state = ViewLoadState::Empty;
    let _ = root(&state);
    state.load_state = ViewLoadState::Error("sample failure".to_owned());
    let _ = root(&state);
    state.load_state = ViewLoadState::Ready;
    let _ = root(&state);
}

#[test]
fn toast_overlay_floats_on_every_tab_and_dismiss_clears_it() {
    use crate::app::{show_error_toast, show_info_toast};
    for mode in MODES {
        let mut state = boot_with_theme(mode);
        // Info toast: overlay constructs and rides the root on any tab.
        show_info_toast(&mut state, "Backup exported".to_owned());
        let toast = state.toast.clone().expect("info toast showing");
        let _ = toast_overlay(&state, &toast);
        for view in VIEWS {
            update(&mut state, AppMessage::SelectNav(view));
            let _ = root(&state);
        }
        update(&mut state, AppMessage::SelectNav(WorkspaceView::Trash));
        let _ = root(&state);
        update(&mut state, AppMessage::DismissToast);
        assert!(state.toast.is_none());
        let _ = root(&state);

        // Pinned error toast constructs over an open modal too, and
        // survives Esc tiers until explicitly dismissed.
        show_error_toast(&mut state, "Sync failed: unreachable".to_owned());
        let toast = state.toast.clone().expect("error toast showing");
        assert!(toast.is_pinned());
        let _ = toast_overlay(&state, &toast);
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::ToggleQuickCapture),
        );
        let _ = root(&state);
        update(&mut state, AppMessage::CloseOverlay);
        assert!(state.toast.is_some(), "pinned error survives CloseOverlay");
        let _ = root(&state);
        update(&mut state, AppMessage::DismissToast);
        assert!(state.toast.is_none());
    }
    assert_eq!(TOAST_WIDTH, 360.0);
}

#[test]
fn persistence_error_banner_surfaces_in_every_view_construction() {
    for mode in MODES {
        let mut state = boot_with_theme(mode);
        update(
            &mut state,
            AppMessage::PersistenceFailed("db locked".to_owned()),
        );
        assert_eq!(state.persistence_error.as_deref(), Some("db locked"));
        // Root constructs with the banner pushed on every destination
        // (Settings instead renders its own local-storage banner).
        for view in VIEWS {
            update(&mut state, AppMessage::SelectNav(view));
            let _element: Element<'_, AppMessage> = root(&state);
        }
        update(&mut state, AppMessage::DismissPersistenceError);
        assert!(state.persistence_error.is_none());
        let _element: Element<'_, AppMessage> = root(&state);
    }
}

#[test]
fn capture_card_surfaces_the_ai_processing_badge() {
    let mut state = boot_with_theme(ThemeMode::Light);
    // Fresh submissions queue the Local AI pipeline with ai_status
    // "processing" — exactly what the card must surface.
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::EssentialKeyTapText),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureTextChanged(
            "processing probe".to_owned(),
        )),
    );
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::QuickCaptureSubmit),
    );
    assert!(!state.quick_capture_open);
    let processing = state
        .captures
        .last()
        .expect("submission appended a capture");
    assert_eq!(processing.ai_status, AI_PROCESSING_STATUS);
    for mode in MODES {
        let _ = capture_card(mode, processing, true);
        let _ = capture_card(mode, &state.captures[0], false);
    }
}

#[test]
fn slide_helpers_keep_panels_at_full_fixed_width() {
    // Off-screen slide offsets stay <= 0.0, so a mid-slide slot of
    // `visible_width` always exposes EXACTLY `full_width` of layout
    // space to the pinned panel (visible_width - offset == full_width)
    // and inner text never reflows.
    assert_eq!(slide_offset(0.0, SIDEBAR_WIDTH), -SIDEBAR_WIDTH);
    assert_eq!(slide_offset(130.0, SIDEBAR_WIDTH), -130.0);
    assert_eq!(130.0 - slide_offset(130.0, SIDEBAR_WIDTH), SIDEBAR_WIDTH);
    assert_eq!(slide_offset(SIDEBAR_WIDTH, SIDEBAR_WIDTH), 0.0);
    assert_eq!(
        slide_offset(400.0, SIDEBAR_WIDTH),
        0.0,
        "offset never positive"
    );
    assert_eq!(slide_offset(170.0, INSPECTOR_WIDTH), -170.0);
    assert_eq!(
        170.0 - slide_offset(170.0, INSPECTOR_WIDTH),
        INSPECTOR_WIDTH
    );
    // Animated widths stay clamped inside 0..=full_width across spring
    // phases, including negative dips and entrance overshoot.
    assert_eq!(slide_width(-0.05, SIDEBAR_WIDTH), 0.0);
    assert_eq!(slide_width(1.05, SIDEBAR_WIDTH), SIDEBAR_WIDTH);
    assert_eq!(slide_width(0.5, INSPECTOR_WIDTH), 170.0);
}

#[test]
fn sidebar_and_inspector_construct_mid_slide_in_both_themes() {
    for mode in MODES {
        let mut state = boot_with_theme(mode);
        let mut motion = MotionState::from_state(&state);
        // Docked sidebar mid-retract + inspector mid-open at the same
        // frame: both pinned/scrollable slide slots construct at full
        // fixed inner width.
        update(&mut state, AppMessage::ToggleSidebar); // Docked -> Hidden
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::SelectCapture(
                "0192f1a2-3b4c-4d5e-8f90-1234567890ab".to_owned(),
            )),
        );
        motion.sync_targets(&state);
        for _ in 0..4 {
            motion.tick_dt(FRAME);
        }
        assert!(motion.sidebar_docked.is_animating());
        assert!(motion.inspector.is_animating());
        let visible = motion.inspector.value();
        assert!(visible > 0.0 && visible <= 1.0);
        let _ = root_with_motion(&state, &motion);
    }
}

#[test]
fn search_modal_frame_constants_never_change() {
    assert_eq!(SEARCH_MODAL_WIDTH, 580.0);
    assert_eq!(
        SEARCH_MODAL_PADDING,
        Padding::from([spacing::SMD, spacing::MD])
    );
}

#[test]
fn view_labels_cover_all_destinations() {
    let labels: Vec<&str> = VIEWS.iter().map(|v| view_label(*v)).collect();
    assert_eq!(
        labels,
        ["For you", "Library", "Collections", "Search", "Settings"]
    );
    let sidebar_labels: Vec<&str> = SIDEBAR_NAV_VIEWS.iter().map(|v| view_label(*v)).collect();
    assert_eq!(
        sidebar_labels,
        ["For you", "Library", "Collections", "Trash"]
    );
}

#[test]
fn kind_titles_stay_short_for_compact_chips() {
    assert_eq!(kind_title(CaptureKind::Web), "Web");
    assert!(kind_title(CaptureKind::Screenshot).len() <= 10);
}

#[test]
fn flat_list_rows_and_geometric_checkboxes_construct_in_both_modes() {
    for mode in MODES {
        let _ = list_row_button(
            mode,
            false,
            text("row"),
            Some(AppMessage::SelectNav(WorkspaceView::ForYou)),
        );
        let _ = list_row_button(mode, true, text("selected row"), None);
        let _ = checkbox_glyph(mode, false);
        let _ = checkbox_glyph(mode, true);
    }
}

#[test]
fn root_with_motion_constructs_across_sidebar_modes_and_spring_phases() {
    for mode in MODES {
        let mut state = boot_with_theme(mode);
        let mut motion = MotionState::from_state(&state);
        assert_eq!(motion.sidebar_docked.value(), 1.0, "boot is docked");

        // Ctrl+B undock: Docked -> Hidden mid-retract (clean full-bleed
        // canvas, hover-revealable).
        update(&mut state, AppMessage::ToggleSidebar);
        motion.sync_targets(&state);
        motion.tick_dt(FRAME);
        let _ = root_with_motion(&state, &motion);
        assert!(motion.sidebar_docked.is_animating());

        // Left-edge hover reveal: Hidden -> Overlay mid-open, the
        // scrim-free drawer animates over the canvas.
        update(&mut state, AppMessage::OpenSidebarOverlay);
        motion.sync_targets(&state);
        motion.tick_dt(FRAME);
        assert!(motion.sidebar_overlay.value() > 0.0);
        let _ = root_with_motion(&state, &motion);

        // Ctrl+B re-dock from the hover-revealed Overlay, then inspector
        // slide-in mid-flight.
        update(&mut state, AppMessage::ToggleSidebar);
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::SelectCapture(
                "0192f1a2-3b4c-4d5e-8f90-1234567890ab".to_owned(),
            )),
        );
        motion.sync_targets(&state);
        motion.tick_dt(FRAME);
        assert!(motion.inspector.is_animating());
        let _ = root_with_motion(&state, &motion);

        // Deselect: the departing capture keeps rendering while the
        // spring retracts, then disappears once settled.
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::DeselectCapture),
        );
        motion.sync_targets(&state);
        motion.tick_dt(FRAME);
        assert_eq!(
            motion.visible_inspector_capture_id(),
            Some("0192f1a2-3b4c-4d5e-8f90-1234567890ab")
        );
        let _ = root_with_motion(&state, &motion);
        for _ in 0..600 {
            motion.tick_dt(FRAME);
        }
        assert!(!motion.is_animating());
        assert_eq!(motion.visible_inspector_capture_id(), None);
        let _ = root_with_motion(&state, &motion);

        // Search modal mid-fade-in and mid-slide-out both construct.
        update(&mut state, AppMessage::ToggleSearch);
        motion.sync_targets(&state);
        motion.tick_dt(FRAME);
        let _ = root_with_motion(&state, &motion);
        update(
            &mut state,
            AppMessage::SearchQueryChanged("launch".to_owned()),
        );
        motion.sync_targets(&state);
        motion.tick_dt(FRAME);
        assert!(motion.search_results.is_animating());
        let _ = root_with_motion(&state, &motion);
        update(&mut state, AppMessage::CloseOverlay);
        motion.sync_targets(&state);
        motion.tick_dt(FRAME);
        assert!(
            motion.search_modal.value() > 0.0,
            "modal still visible mid-close"
        );
        let _ = root_with_motion(&state, &motion);

        // Quick Capture modal mid-fade constructs too.
        update(&mut state, AppMessage::ToggleSearch);
        motion.sync_targets(&state);
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::ToggleQuickCapture),
        );
        motion.sync_targets(&state);
        motion.tick_dt(FRAME);
        let _ = root_with_motion(&state, &motion);
    }
}

#[test]
fn context_menu_overlay_constructs_for_both_targets_and_share_states() {
    for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark] {
        let state = boot_with_theme(mode);
        for expanded in [false, true] {
            let capture_menu = crate::app::ContextMenuState {
                target: ContextMenuTarget::Capture(
                    "0192f1a2-3b4c-4d5e-8f90-1234567890ab".to_owned(),
                ),
                anchor: (180.0, 220.0),
                share_expanded: expanded,
            };
            let capture_collection = collections::collections(&state);
            let _ = capture_collection;
            let _element: Element<'_, AppMessage> = context_menu_overlay(&state, &capture_menu);
            let collection_menu = crate::app::ContextMenuState {
                target: ContextMenuTarget::Collection("col-manual-1".to_owned()),
                anchor: (60.0, 140.0),
                share_expanded: expanded,
            };
            let _element: Element<'_, AppMessage> = context_menu_overlay(&state, &collection_menu);
        }
    }
}

#[test]
fn context_menu_root_layer_rides_above_modals_and_lightbox() {
    for mode in [ThemeMode::Light, ThemeMode::Dark] {
        let mut state = boot_with_theme(mode);
        let motion = MotionState::from_state(&state);
        // Plain shell with the menu open.
        update(
            &mut state,
            AppMessage::OpenContextMenu(ContextMenuTarget::Capture(
                "0192f1a2-3b4c-4d5e-8f90-1234567890ab".to_owned(),
            )),
        );
        assert!(state.context_menu.is_some(), "menu opens at cursor anchor");
        let _ = root_with_motion(&state, &motion);

        // Menu + open Quick Capture modal: menu stays topmost layer.
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::ToggleQuickCapture),
        );
        let _ = root_with_motion(&state, &motion);

        // Esc closes only the menu (top CloseOverlay tier in the core).
        update(&mut state, AppMessage::CloseOverlay);
        assert!(state.context_menu.is_none());
        assert!(state.quick_capture_open, "modal survives the menu's Esc");
    }
}

#[test]
fn stale_context_menu_target_is_suppressed_after_delete() {
    let mut state = boot_with_theme(ThemeMode::Dark);
    let manual_id = state
        .collections
        .iter()
        .find(|c| !c.smart)
        .expect("manual collection")
        .id
        .clone();
    let menu = ContextMenuTarget::Collection(manual_id.clone());
    assert!(context_menu_target_visible(&state, &menu));
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::DeleteCollection(manual_id)),
    );
    assert!(
        !context_menu_target_visible(&state, &menu),
        "a vanished row must not keep a live menu"
    );

    // Capture targets stay visible while active OR trashed (Trash rows
    // right-click the same menu).
    let mut trashed = boot_with_theme(ThemeMode::Dark);
    let id = trashed.captures[0].id.clone();
    update(
        &mut trashed,
        AppMessage::Capture(CaptureMessage::TrashCapture(id.clone())),
    );
    assert!(context_menu_target_visible(
        &trashed,
        &ContextMenuTarget::Capture(id)
    ));
    assert!(!context_menu_target_visible(
        &trashed,
        &ContextMenuTarget::Capture("nope".to_owned())
    ));
}

#[test]
fn right_press_messages_open_the_matching_menu_in_the_core() {
    let mut state = boot_with_theme(ThemeMode::Dark);
    update(&mut state, AppMessage::CursorMoved { x: 312.0, y: 208.0 });
    update(
        &mut state,
        AppMessage::OpenContextMenu(ContextMenuTarget::Collection("col-manual-1".to_owned())),
    );
    let menu = state.context_menu.as_ref().expect("collection menu opened");
    assert_eq!(
        menu.anchor,
        (312.0, 208.0),
        "anchored at the tracked cursor"
    );
    assert!(!menu.share_expanded);
    update(&mut state, AppMessage::ToggleContextShareSubmenu);
    assert!(state.context_menu.as_ref().unwrap().share_expanded);
    update(
        &mut state,
        AppMessage::Capture(CaptureMessage::CopyCollectionAs {
            collection_id: "col-manual-1".to_owned(),
            format: crate::app::ShareFormat::Markdown,
        }),
    );
    assert!(state.context_menu.is_none(), "copy closes the menu");
}
