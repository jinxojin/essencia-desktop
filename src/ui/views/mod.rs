//! Phase 4D root view: the Essential Space shell — sidebar, active workspace,
//! and the right Detail Inspector. Views return inner content; the shell owns
//! hairlines, widths, and page background so styling has a single source.

pub mod collections;
pub mod for_you;
pub mod inspector;
pub mod library;
pub mod media;
pub mod modals;
pub mod settings;
pub mod sidebar;

use crate::app::ThemeMode;
use iced::ContentFit;
use iced::widget::scrollable::{Direction as ScrollDirection, Scrollbar};
use iced::widget::{Column, Row, Space, column, container, image, pin, rule, scrollable, text};
use iced::{Alignment, Element, Length, Padding};

use crate::app::{
    AppMessage, AppState, Capture, CaptureKind, SidebarMode, ViewLoadState, WorkspaceView,
};
use crate::ui::components::feedback::{
    ai_processing_badge, empty_state, error_banner, loading_state,
};
pub use crate::ui::components::{
    ModalAnchor, card_button, checkbox_glyph, list_row_button, modal_overlay,
};
use crate::ui::components::{modal_overlay_animated, sidebar_overlay_drawer};
use crate::ui::motion::{AI_PROCESSING_STATUS, MotionState};
use crate::ui::theme::fonts::{DISPLAY_FONT, MONO_FONT, UI_FONT, UI_FONT_SEMIBOLD};
use crate::ui::theme::{parse_hex, spacing, styles, tokens_for, typography};
pub use modals::{
    QUICK_CAPTURE_DETAILS_ID, QUICK_CAPTURE_DUE_ID, QUICK_CAPTURE_TITLE_ID, SEARCH_INPUT_ID,
    SEARCH_RESULTS_SCROLL_ID, quick_capture_details_id, quick_capture_due_id,
    quick_capture_title_id, search_input_id, search_results_scroll_id,
};

/// Sidebar width in logical pixels.
pub const SIDEBAR_WIDTH: f32 = 260.0;
/// Detail Inspector width in logical pixels.
pub const INSPECTOR_WIDTH: f32 = 340.0;
/// Search modal width — constant whether the query is empty or typing, so
/// the Spotlight frame never resizes on the first keystroke.
pub const SEARCH_MODAL_WIDTH: f32 = 580.0;
/// Search modal card padding — constant, paired with [`SEARCH_MODAL_WIDTH`]
/// and `ModalAnchor::SpotlightMiddle` for a zero-jump frame.
pub const SEARCH_MODAL_PADDING: Padding = Padding {
    top: spacing::SMD,
    right: spacing::MD,
    bottom: spacing::SMD,
    left: spacing::MD,
};

/// Maximum readable width for standard workspace columns (For you,
/// Collections, Settings, Search page). On ultrawide/Niri fullscreen windows
/// [`scroll_body_with_max_width`] centers this capped column inside the
/// full-width scrollable, so entries never over-stretch while the scrollbar
/// stays on the window's right edge.
pub const CONTENT_MAX_WIDTH: f32 = 900.0;

/// Maximum width for the Library masonry grid — wider than
/// [`CONTENT_MAX_WIDTH`] because it carries two card columns, still capped so
/// ultrawide fullscreen stays crisp instead of stretching cards edge to edge.
pub const LIBRARY_MAX_WIDTH: f32 = 1160.0;

/// All workspace views (including Search, launched via the sidebar top icon).
pub const VIEWS: [WorkspaceView; 5] = [
    WorkspaceView::ForYou,
    WorkspaceView::Library,
    WorkspaceView::Collections,
    WorkspaceView::Search,
    WorkspaceView::Settings,
];

/// Core Essential Space navigation destinations in the main sidebar list.
/// (`Search` lives beside Quick capture; `Settings` sits in the bottom footer.)
pub const SIDEBAR_VIEWS: [WorkspaceView; 3] = [
    WorkspaceView::ForYou,
    WorkspaceView::Library,
    WorkspaceView::Collections,
];

/// Display label for a workspace view.
pub fn view_label(view: WorkspaceView) -> &'static str {
    match view {
        WorkspaceView::ForYou => "For you",
        WorkspaceView::Library => "Library",
        WorkspaceView::Collections => "Collections",
        WorkspaceView::Search => "Search",
        WorkspaceView::Settings => "Settings",
    }
}

/// Off-screen slide offset for a panel of `full_width` shown through an
/// animated outer slot of `visible_width`: always `<= 0.0`, so the slot
/// exposes exactly `full_width` of layout space to the [`pin`]ned panel
/// (available = slot − offset) and inner text never reflows mid-slide.
fn slide_offset(visible_width: f32, full_width: f32) -> f32 {
    (visible_width - full_width).min(0.0)
}

/// Animated visible width of a sliding panel: `(progress * full_width)`
/// clamped into `0.0..=full_width`, so entrance overshoot never widens the
/// slot past the fixed panel and a retracting spring never goes negative.
fn slide_width(progress: f32, full_width: f32) -> f32 {
    (full_width * styles::progress_non_negative(progress)).clamp(0.0, full_width)
}

/// The application's root widget: sidebar · workspace · inspector.
/// Settled-form delegation of [`root_with_motion`] — every spring rests at
/// its target, so tests and previews render the final static layout.
pub fn root(state: &AppState) -> Element<'_, AppMessage> {
    root_with_motion(state, &MotionState::from_state(state))
}

/// Look up a capture by id — used for the inspector slide-out, which keeps
/// rendering the *departing* capture while its spring retracts (even though
/// `state.selected_capture` is already cleared).
fn capture_by_id<'a>(state: &'a AppState, capture_id: &str) -> Option<&'a Capture> {
    state
        .captures
        .iter()
        .find(|capture| capture.id == capture_id)
}

/// Spring-animated root: docked sidebar width, scrim-free hover-reveal
/// drawer, inspector slide-in/out, and animated modal overlays all read the
/// [`MotionState`] springs. Every spring-driven length passes through
/// `styles::progress_non_negative` (never negative) and every alpha through
/// the internal `[0.0, 1.0]` clamps.
pub fn root_with_motion<'a>(state: &'a AppState, motion: &MotionState) -> Element<'a, AppMessage> {
    let mode = state.theme;

    let mut main: Column<'_, AppMessage> = Column::new();
    if let Some(banner) = view_load_banner(mode, &state.load_state) {
        main = main.push(banner);
    }
    // Persistence failures surface everywhere EXCEPT Settings, which renders
    // its own richer local-storage banner (with dismiss) for the same error.
    if state.view != WorkspaceView::Settings
        && let Some(err) = &state.persistence_error
    {
        main = main.push(error_banner(mode, err));
    }
    main = main.push(match state.view {
        WorkspaceView::ForYou => for_you::for_you_with_motion(state, motion),
        WorkspaceView::Library => library::library(state),
        WorkspaceView::Collections => collections::collections(state),
        WorkspaceView::Search => modals::search(state),
        WorkspaceView::Settings => settings::settings_with_motion(state, motion),
    });

    // Docked sidebar PHYSICALLY slides in from off-screen left: the outer
    // slot animates its clipped width across 0..SIDEBAR_WIDTH while the
    // full-width sidebar rides inside `pin` at a negative x offset, so it
    // always lays out at exactly SIDEBAR_WIDTH — zero text juggling or
    // squishing on every frame — and construction is skipped when collapsed.
    let docked_width = slide_width(motion.sidebar_docked.value(), SIDEBAR_WIDTH);
    let mut shell = Row::new();
    if docked_width > 0.5 {
        let sidebar_inner = container(sidebar::sidebar(state))
            .width(Length::Fixed(SIDEBAR_WIDTH))
            .height(Length::Fill)
            .padding(spacing::MD);
        let sidebar_slot = container(
            pin(sidebar_inner)
                .width(Length::Fixed(docked_width))
                .height(Length::Fill)
                .x(slide_offset(docked_width, SIDEBAR_WIDTH)),
        )
        .width(Length::Fixed(docked_width))
        .height(Length::Fill)
        .clip(true);
        shell = shell.push(sidebar_slot).push(vertical_divider(mode));
    }
    shell = shell.push(
        container(main.spacing(spacing::MD))
            .padding(spacing::LG)
            .width(Length::Fill)
            .height(Length::Fill),
    );

    // Inspector PHYSICALLY slides in from off-screen right:
    // `visible_inspector_capture_id` keeps the departing capture rendered
    // while the spring retracts. While actively sliding (`< INSPECTOR_WIDTH`),
    // wrapping the fixed 340px panel in a horizontal `scrollable` (hidden
    // scrollbar) releases it from the animated slot's width constraints so
    // inner text never re-wraps. Once settled open, mount `inspector_inner`
    // directly with zero outer `scrollable` wrapper so no nested scrollable
    // exists at rest.
    if let Some(capture_id) = motion.visible_inspector_capture_id() {
        let inspector_width = slide_width(motion.inspector.value(), INSPECTOR_WIDTH);
        if inspector_width > 0.5
            && let Some(capture) = capture_by_id(state, capture_id)
        {
            let inspector_inner =
                container(inspector::inspector_with_motion(state, capture, motion))
                    .width(Length::Fixed(INSPECTOR_WIDTH))
                    .height(Length::Fill)
                    .padding(spacing::MD)
                    .style(styles::surface_raised_panel(mode));
            let inspector_slot: Element<'_, AppMessage> =
                if inspector_width >= INSPECTOR_WIDTH - 0.5 {
                    inspector_inner.into()
                } else {
                    scrollable(inspector_inner)
                        .direction(ScrollDirection::Horizontal(Scrollbar::hidden()))
                        .width(Length::Fixed(inspector_width))
                        .height(Length::Fill)
                        .into()
                };
            shell = shell.push(vertical_divider(mode)).push(inspector_slot);
        }
    }

    let base: Element<'_, AppMessage> = container(shell)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(styles::shell_panel_style(mode))
        .into();

    // Undocked (Hidden): a clean full-bleed canvas — the Round 4M floating
    // reveal button is gone; left-edge cursor hover (see
    // `crate::ui::sidebar_hover_transition`) reveals the drawer below.

    // Hover-revealed Overlay: the scrim-free floating drawer animates open/
    // closed over the still-interactive canvas; at progress <= 0 no drawer
    // layer exists at all.
    let base = if state.sidebar_mode == SidebarMode::Overlay || motion.sidebar_overlay.value() > 0.0
    {
        sidebar_overlay_drawer(
            mode,
            base,
            sidebar::sidebar(state).into(),
            motion.sidebar_overlay.clamped(),
        )
    } else {
        base
    };

    if state.quick_capture_open || motion.quick_capture_modal.value() > 0.0 {
        modal_overlay_animated(
            mode,
            base,
            modals::quick_capture_panel(state),
            ModalAnchor::Center,
            560.0,
            spacing::LG.into(),
            motion.quick_capture_modal.clamped(),
        )
    } else if state.search_open || motion.search_modal.value() > 0.0 {
        // Spotlight Search: one constant frame anchored dead-middle, so the
        // card never resizes or re-pads while typing — results only ever
        // expand strictly downward (see `ModalAnchor::SpotlightMiddle`).
        modal_overlay_animated(
            mode,
            base,
            modals::search_dialog_with_motion(state, motion),
            ModalAnchor::SpotlightMiddle,
            SEARCH_MODAL_WIDTH,
            SEARCH_MODAL_PADDING,
            motion.search_modal.clamped(),
        )
    } else {
        base
    }
}

/// Quiet banner for simulated load states (error state is the loud one).
fn view_load_banner<'a>(
    mode: ThemeMode,
    load: &'a ViewLoadState,
) -> Option<Element<'a, AppMessage>> {
    match load {
        ViewLoadState::Ready => None,
        ViewLoadState::Loading => Some(
            meta_row(
                mode,
                "LOADING",
                "Building this view from local sample data…".to_owned(),
            )
            .push(loading_state(mode))
            .into(),
        ),
        ViewLoadState::Empty => Some(empty_state(
            mode,
            "Nothing here yet",
            "Actions would populate this view locally.",
        )),
        ViewLoadState::Error(message) => Some(error_banner(mode, message)),
    }
}

/// Small uppercase label used above every section.
pub fn section_label<'a>(
    mode: ThemeMode,
    label: impl Into<std::borrow::Cow<'a, str>>,
) -> Element<'a, AppMessage> {
    let tokens = tokens_for(mode);
    text(label.into())
        .font(UI_FONT_SEMIBOLD)
        .size(typography::CAPTION)
        .color(parse_hex(tokens.text_muted))
        .into()
}

/// Full-width capture card; clicking selects it for the inspector.
pub fn capture_card(
    mode: ThemeMode,
    capture: &Capture,
    selected: bool,
) -> Element<'static, AppMessage> {
    let tokens = tokens_for(mode);
    let mut card = column![meta_row(
        mode,
        kind_title(capture.kind),
        capture.created_label.clone()
    )]
    .spacing(spacing::XS);
    if let Some(handle) = capture
        .image_asset
        .as_deref()
        .and_then(media::sample_image_handle)
    {
        card = card.push(
            image(handle)
                .width(Length::Fill)
                .height(Length::Fixed(140.0))
                .content_fit(ContentFit::Cover),
        );
    }
    if capture.kind == CaptureKind::Voice {
        let duration = capture
            .audio_duration
            .clone()
            .unwrap_or_else(|| "0:00".to_owned());
        card = card.push(
            container(
                text(format!("{duration} · voice memo"))
                    .font(MONO_FONT)
                    .size(typography::CAPTION)
                    .color(parse_hex(tokens.text_muted)),
            )
            .padding([spacing::XS, spacing::SM])
            .style(styles::surface_raised_panel(mode)),
        );
    }
    card = card.push(
        text(capture.title.clone())
            .font(UI_FONT_SEMIBOLD)
            .size(typography::BODY)
            .color(parse_hex(tokens.text_display))
            .width(Length::Fill),
    );
    card = card.push(
        text(capture.summary.clone())
            .font(UI_FONT)
            .size(typography::SMALL)
            .color(parse_hex(tokens.text_secondary))
            .width(Length::Fill),
    );
    if capture.ai_status == AI_PROCESSING_STATUS {
        card = card.push(ai_processing_badge(mode, "AI PROCESSING"));
    }
    card_button(
        mode,
        selected,
        card,
        Some(AppMessage::SelectCapture(capture.id.clone())),
    )
}

/// Compact one-line capture row (non-interactive).
pub fn capture_line(mode: ThemeMode, capture: &Capture) -> Row<'static, AppMessage> {
    let tokens = tokens_for(mode);
    meta_row(
        mode,
        kind_title(capture.kind),
        capture.created_label.clone(),
    )
    .push(
        text(capture.title.clone())
            .font(UI_FONT)
            .size(typography::SMALL)
            .color(parse_hex(tokens.text_primary))
            .width(Length::Fill),
    )
}

/// Display name for a capture kind — kept short so Library filter chips stay
/// single-line even with the Detail Inspector open.
pub fn kind_title(kind: CaptureKind) -> &'static str {
    match kind {
        CaptureKind::Note => "Note",
        CaptureKind::Voice => "Voice",
        CaptureKind::Screenshot => "Screenshot",
        CaptureKind::Web => "Web",
    }
}

/// Mono meta row: label left, value right.
pub fn meta_row(mode: ThemeMode, left: &'static str, right: String) -> Row<'static, AppMessage> {
    let tokens = tokens_for(mode);
    Row::with_children(vec![
        text(left.to_uppercase())
            .font(MONO_FONT)
            .size(typography::CAPTION)
            .color(parse_hex(tokens.text_muted))
            .into(),
        Space::new().width(Length::Fill).into(),
        text(right)
            .font(MONO_FONT)
            .size(typography::CAPTION)
            .color(parse_hex(tokens.text_muted))
            .into(),
    ])
    .spacing(spacing::SM)
    .align_y(Alignment::Center)
}

/// Pair row: primary title left, mono meta right (used by Search and the
/// pending-changes log in Settings).
pub fn meta_pair(mode: ThemeMode, left: String, right: String) -> Row<'static, AppMessage> {
    let tokens = tokens_for(mode);
    Row::with_children(vec![
        text(left)
            .font(UI_FONT_SEMIBOLD)
            .size(typography::SMALL)
            .color(parse_hex(tokens.text_primary))
            .width(Length::Fill)
            .into(),
        text(right)
            .font(MONO_FONT)
            .size(typography::CAPTION)
            .color(parse_hex(tokens.text_muted))
            .into(),
    ])
    .align_y(Alignment::Center)
    .spacing(spacing::MD)
}

/// Row helper with an owned trailing element (keeps rows `'static`).
pub fn owned_row(children: Vec<Element<'static, AppMessage>>) -> Row<'static, AppMessage> {
    Row::with_children(children).align_y(Alignment::Center)
}

/// Scrollable content region filling the main column, capped and centered at
/// `max_width`: the scrollable itself keeps the FULL window width (so the
/// scrollbar rail stays pinned to the window's right edge on ultrawide
/// fullscreen), while the inner column caps at `max_width` and rides centered
/// with generous gutters instead of stretching entries edge to edge. The
/// wrapper carries the right inset that keeps cards clear of the rail.
pub fn scroll_body_with_max_width<'a>(
    content: impl Into<Element<'a, AppMessage>>,
    max_width: f32,
) -> Element<'a, AppMessage> {
    scrollable(
        container(container(content).width(Length::Fill).max_width(max_width))
            .width(Length::Fill)
            .align_x(Alignment::Center)
            .padding(Padding {
                top: 0.0,
                right: spacing::SMD,
                bottom: 0.0,
                left: 0.0,
            }),
    )
    .direction(ScrollDirection::Vertical(styles::thin_scrollbar()))
    .style(styles::scrollable_style_from_theme)
    .height(Length::Fill)
    .into()
}

/// Scrollable content region filling the main column at the standard
/// [`CONTENT_MAX_WIDTH`] cap (see [`scroll_body_with_max_width`]). The inner
/// container carries a right inset so the scrollbar rail never touches card
/// borders.
pub fn scroll_body<'a>(content: impl Into<Element<'a, AppMessage>>) -> Element<'a, AppMessage> {
    scroll_body_with_max_width(content, CONTENT_MAX_WIDTH)
}

/// Wordmark for the sidebar (Doto display, used only here and the inspector).
pub fn wordmark(mode: ThemeMode) -> Element<'static, AppMessage> {
    let tokens = tokens_for(mode);
    text(crate::app::APP_TITLE)
        .font(DISPLAY_FONT)
        .size(typography::LG)
        .color(parse_hex(tokens.text_display))
        .into()
}

/// Vertical hairline divider filling the available height.
pub fn vertical_divider(mode: ThemeMode) -> Element<'static, AppMessage> {
    rule::vertical(1)
        .style(styles::divider_subtle_style(mode))
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{boot_with_theme, update};
    use crate::ui::motion::MotionState;

    const MODES: [ThemeMode; 2] = [ThemeMode::Light, ThemeMode::Dark];
    const FRAME: f32 = 1.0 / 60.0;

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
                AppMessage::SelectCapture("cap-note-1".to_owned()),
            );
            update(&mut state, AppMessage::ToggleQuickCapture);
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
    fn root_constructs_in_each_load_state() {
        let mut state = boot_with_theme(ThemeMode::Light);
        update(&mut state, AppMessage::SimulateLoading);
        let _ = root(&state);
        update(&mut state, AppMessage::SimulateEmpty);
        let _ = root(&state);
        update(
            &mut state,
            AppMessage::SimulateError("sample failure".to_owned()),
        );
        let _ = root(&state);
        update(&mut state, AppMessage::DismissError);
        let _ = root(&state);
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
        update(&mut state, AppMessage::EssentialKeyTapText);
        update(
            &mut state,
            AppMessage::QuickCaptureTextChanged("processing probe".to_owned()),
        );
        update(&mut state, AppMessage::QuickCaptureSubmit);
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
                AppMessage::SelectCapture("cap-note-1".to_owned()),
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
        let sidebar_labels: Vec<&str> = SIDEBAR_VIEWS.iter().map(|v| view_label(*v)).collect();
        assert_eq!(sidebar_labels, ["For you", "Library", "Collections"]);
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
                AppMessage::SelectCapture("cap-note-1".to_owned()),
            );
            motion.sync_targets(&state);
            motion.tick_dt(FRAME);
            assert!(motion.inspector.is_animating());
            let _ = root_with_motion(&state, &motion);

            // Deselect: the departing capture keeps rendering while the
            // spring retracts, then disappears once settled.
            update(&mut state, AppMessage::DeselectCapture);
            motion.sync_targets(&state);
            motion.tick_dt(FRAME);
            assert_eq!(motion.visible_inspector_capture_id(), Some("cap-note-1"));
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
            update(&mut state, AppMessage::ToggleQuickCapture);
            motion.sync_targets(&state);
            motion.tick_dt(FRAME);
            let _ = root_with_motion(&state, &motion);
        }
    }
}
