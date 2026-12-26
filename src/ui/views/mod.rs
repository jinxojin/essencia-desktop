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
pub mod trash;

use crate::app::ThemeMode;
use iced::ContentFit;
use iced::widget::scrollable::{Direction as ScrollDirection, Scrollbar};
use iced::widget::{
    Column, Row, Space, column, container, image, mouse_area, opaque, pin, rule, scrollable, stack,
    text,
};
use iced::{Alignment, Element, Length, Padding};

use crate::app::{
    AppMessage, AppState, Capture, CaptureKind, CaptureMessage, ClipboardPreview,
    ClipboardPreviewKind, ContextMenuState, ContextMenuTarget, IconPack, PeerSyncMessage,
    PendingPairRequest, SidebarMode, ToastState, ViewLoadState, WorkspaceView,
};
use crate::ui::components::controls::{ButtonVariant, action_button, action_button_fill, svg_icon};
pub use crate::ui::components::feedback::TOAST_WIDTH;
use crate::ui::components::feedback::{
    copyable_error_banner, empty_state, loading_state, toast_card,
};
use crate::ui::components::surfaces::card_button_with_processing;
pub use crate::ui::components::{
    ModalAnchor, card_button, checkbox_glyph, divider_subtle, list_row_button, modal_overlay,
};
use crate::ui::components::{modal_overlay_animated, sidebar_overlay_drawer};
use crate::ui::icons::UiIcon;
use crate::ui::motion::{AI_PROCESSING_STATUS, MotionState};
use crate::ui::theme::fonts::{DISPLAY_FONT, MONO_FONT, UI_FONT, UI_FONT_SEMIBOLD};
use crate::ui::theme::{parse_hex, spacing, styles, tokens_for, typography};
pub use modals::{
    QUICK_CAPTURE_DETAILS_ID, QUICK_CAPTURE_DUE_ID, QUICK_CAPTURE_TITLE_ID, SEARCH_INPUT_ID,
    SEARCH_RESULTS_SCROLL_ID, overlay_window_view, overlay_window_view_with_mascot,
    quick_capture_details_id, quick_capture_due_id, quick_capture_title_id, search_input_id,
    search_results_scroll_id,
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

/// Canonical sidebar main-nav destinations in render order — the single
/// source of truth shared by the sidebar list, the dynamic `Ctrl/Cmd+1..=N`
/// shortcuts in [`crate::ui::keyboard`], and the Settings hotkey reference.
/// `Trash` is the last main entry; (`Search` lives beside Quick capture;
/// `Settings` sits in the bottom footer.)
pub const SIDEBAR_NAV_VIEWS: [WorkspaceView; 4] = [
    WorkspaceView::ForYou,
    WorkspaceView::Library,
    WorkspaceView::Collections,
    WorkspaceView::Trash,
];

/// Display label for a workspace view.
pub fn view_label(view: WorkspaceView) -> &'static str {
    match view {
        WorkspaceView::ForYou => "For you",
        WorkspaceView::Library => "Library",
        WorkspaceView::Collections => "Collections",
        WorkspaceView::Search => "Search",
        WorkspaceView::Settings => "Settings",
        WorkspaceView::Trash => "Trash",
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
    root_main_window(state, motion, false)
}

/// Root for the MAIN application window of the multi-window daemon.
/// `suppress_modal_overlay` hides the in-app Quick Capture / Spotlight modal
/// overlay while the standalone floating popup window renders the same modal
/// card, so the card never appears twice on screen.
pub fn root_main_window<'a>(
    state: &'a AppState,
    motion: &MotionState,
    suppress_modal_overlay: bool,
) -> Element<'a, AppMessage> {
    root_main_window_with_mascot(state, motion, suppress_modal_overlay, 0)
}

/// Root for the MAIN application window carrying the active Pica mascot
/// animation frame (0..=2; forced to 0 when `reduced_motion` is enabled).
pub fn root_main_window_with_mascot<'a>(
    state: &'a AppState,
    motion: &MotionState,
    suppress_modal_overlay: bool,
    mascot_frame: u8,
) -> Element<'a, AppMessage> {
    let mode = state.theme;

    let mut banners: Vec<Element<'_, AppMessage>> = Vec::new();
    if let Some(banner) = view_load_banner(mode, &state.load_state) {
        banners.push(banner);
    }
    // Persistence failures surface everywhere EXCEPT Settings, which renders
    // its own richer local-storage banner (with dismiss) for the same error.
    if state.view != WorkspaceView::Settings
        && let Some(err) = &state.persistence_error
    {
        banners.push(copyable_error_banner(
            mode,
            err,
            AppMessage::CopyToClipboard(err.clone()),
        ));
    }
    // Inbound pair requests surface on EVERY tab while pending: the
    // phone's 60s decision window must never hide behind navigation.
    if let Some(pending) = &state.peer_sync.pending_pair_request {
        banners.push(pair_request_banner(mode, pending));
    }
    let mut main: Column<'_, AppMessage> = Column::new();
    if !banners.is_empty() {
        main = main.push(
            container(Column::with_children(banners).spacing(spacing::SM))
                .padding(Padding {
                    top: spacing::SM,
                    right: spacing::LG,
                    bottom: spacing::SM,
                    left: spacing::LG,
                })
                .width(Length::Fill),
        );
    }
    main = main.push(match state.view {
        WorkspaceView::ForYou => for_you::for_you_with_mascot(state, motion, mascot_frame),
        WorkspaceView::Library => library::library_with_mascot(state, mascot_frame),
        WorkspaceView::Collections => collections::collections_with_mascot(state, mascot_frame),
        WorkspaceView::Search => modals::search_with_mascot(state, mascot_frame),
        WorkspaceView::Settings => {
            settings::settings_with_motion_and_mascot(state, motion, mascot_frame)
        }
        WorkspaceView::Trash => trash::trash_with_mascot(state, mascot_frame),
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
            .padding(0.0)
            .style(styles::sidebar_pane_style(mode));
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
    let workspace_pane = container(main.spacing(0.0))
        .width(Length::Fill)
        .height(Length::Fill);
    let workspace_slot: Element<'_, AppMessage> = if let Some(preview) = &state.clipboard_preview {
        container(stack![
            workspace_pane,
            clipboard_overlay_with_pack(mode, state.icon_pack, preview)
        ])
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
    } else {
        workspace_pane.into()
    };
    shell = shell.push(workspace_slot);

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
                    .padding(0.0)
                    .style(styles::sidebar_pane_style(mode));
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

    let modal_layer: Element<'_, AppMessage> = if !suppress_modal_overlay
        && (state.quick_capture_open || motion.quick_capture_modal.value() > 0.0)
    {
        modal_overlay_animated(
            mode,
            base,
            modals::quick_capture_panel(state),
            ModalAnchor::Center,
            560.0,
            spacing::LG.into(),
            motion.quick_capture_modal.clamped(),
        )
    } else if !suppress_modal_overlay
        && (state.search_overlay.search_open || motion.search_modal.value() > 0.0)
    {
        // Spotlight Search: one constant frame anchored dead-middle, so the
        // card never resizes or re-pads while typing — results only ever
        // expand strictly downward (see `ModalAnchor::SpotlightMiddle`).
        modal_overlay_animated(
            mode,
            base,
            modals::search_dialog_with_motion_and_mascot(state, motion, mascot_frame),
            ModalAnchor::SpotlightMiddle,
            SEARCH_MODAL_WIDTH,
            SEARCH_MODAL_PADDING,
            motion.search_modal.clamped(),
        )
    } else {
        base
    };

    // Slice 2B: the image lightbox floats above EVERYTHING else — modal
    // overlays included — while open. Its scrim closes on backdrop click,
    // and Esc reaches it via the app-layer `CloseOverlay` top tier.
    let top: Element<'_, AppMessage> = if let Some(lightbox) = &state.image_lightbox {
        stack![
            modal_layer,
            modals::image_lightbox_modal_with_mascot(state, lightbox, mascot_frame)
        ]
        .into()
    } else {
        modal_layer
    };

    // Global floating toast (§0): one pill pinned bottom-right above every
    // tab — above modals and the lightbox, below the context menu. Info
    // toasts expire via the shell's deferred reply; error toasts stay
    // pinned until Dismiss. Only the card's buttons consume touches.
    let top: Element<'_, AppMessage> = if let Some(toast) = &state.toast {
        stack![top, toast_overlay(state, toast)].into()
    } else {
        top
    };

    // Slice 3: the right-click context menu is the topmost layer — it rides
    // above modal overlays and the lightbox while its target still exists
    // (a delete that vanished the row suppresses the stale menu).
    if let Some(menu) = &state.context_menu
        && context_menu_target_visible(state, &menu.target)
    {
        return stack![top, context_menu_overlay(state, menu)].into();
    }
    top
}

/// Quiet banner for view load states (error state is the loud one).
fn view_load_banner<'a>(
    mode: ThemeMode,
    load: &'a ViewLoadState,
) -> Option<Element<'a, AppMessage>> {
    match load {
        ViewLoadState::Ready => None,
        ViewLoadState::Loading => Some(loading_state(mode)),
        ViewLoadState::Empty => Some(empty_state(
            mode,
            "Nothing here yet",
            "Items you capture will appear here.",
        )),
        ViewLoadState::Error(message) => Some(copyable_error_banner(
            mode,
            message,
            AppMessage::CopyToClipboard(message.clone()),
        )),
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
/// One-line preview under the title (mirroring mobile `DesktopCaptureCard.kt`
/// `capturePreview`): AI summary when present and distinct from the title,
/// else the body/transcript — suppressed when it merely repeats or prefixes
/// the title.
pub fn capture_preview(capture: &Capture) -> Option<&str> {
    let title = capture.title.trim();
    let summary = capture.summary.trim();
    if !summary.is_empty() && summary != title {
        return Some(summary);
    }
    let fallback = if !capture.body.trim().is_empty() {
        capture.body.trim()
    } else {
        capture.transcript.as_deref().unwrap_or("").trim()
    };
    if fallback.is_empty()
        || fallback == title
        || (!title.is_empty() && fallback.starts_with(title))
    {
        return None;
    }
    Some(fallback)
}

/// Interactive capture card (1:1 mirror of mobile `DesktopCaptureCard.kt`):
/// optional 140px image frame first, then the title row with the mono meta
/// stamp at its right (no kind label and no voice-memo box — form is evident
/// from the card itself, playback lives in the inspector), and conditional
/// secondary preview. While Local AI is enriching the capture, the card border
/// tints Essential Yellow (ADR-0066) instead of adding a heavy text badge.
pub fn capture_card(
    mode: ThemeMode,
    capture: &Capture,
    selected: bool,
) -> Element<'static, AppMessage> {
    let tokens = tokens_for(mode);
    let processing = capture.ai_status == AI_PROCESSING_STATUS;
    let mut card = column![].spacing(spacing::SM);

    if let Some(handle) = capture
        .image_asset
        .as_deref()
        .and_then(media::sample_image_handle)
    {
        card = card.push(
            container(
                image(handle)
                    .width(Length::Fill)
                    .height(Length::Fixed(140.0))
                    .content_fit(ContentFit::Cover),
            )
            .width(Length::Fill)
            .clip(true),
        );
    }

    let title_text = if capture.title.trim().is_empty() {
        "(untitled)".to_owned()
    } else {
        capture.title.clone()
    };
    let title_row = Row::with_children(vec![
        text(title_text)
            .font(UI_FONT_SEMIBOLD)
            .size(typography::BODY)
            .color(parse_hex(tokens.text_primary))
            .width(Length::Fill)
            .into(),
        text(capture.created_label.clone())
            .font(MONO_FONT)
            .size(typography::CAPTION)
            .color(parse_hex(tokens.text_secondary))
            .into(),
    ])
    .align_y(Alignment::Center)
    .spacing(spacing::SM)
    .width(Length::Fill);
    card = card.push(title_row);

    if let Some(preview) = capture_preview(capture) {
        card = card.push(
            text(preview.to_owned())
                .font(UI_FONT)
                .size(typography::SMALL)
                .color(parse_hex(tokens.text_secondary))
                .width(Length::Fill),
        );
    }

    wrap_capture_right_press(
        card_button_with_processing(
            mode,
            selected,
            processing,
            card,
            Some(AppMessage::Capture(CaptureMessage::SelectCapture(
                capture.id.clone(),
            ))),
        ),
        capture.id.clone(),
    )
}

/// Wraps a card in a right-press hotspot that raises the context menu for
/// that capture. Left presses keep flowing to the inner card button, so
/// selection is untouched.
pub fn wrap_capture_right_press(
    card: Element<'static, AppMessage>,
    capture_id: String,
) -> Element<'static, AppMessage> {
    mouse_area(card)
        .on_right_press(AppMessage::OpenContextMenu(ContextMenuTarget::Capture(
            capture_id,
        )))
        .into()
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
        CaptureKind::Screenshot => "Image",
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

/// Pair row: primary title left, mono meta right (used by Search and
/// Settings metadata rows).
pub fn meta_pair(mode: ThemeMode, left: String, right: String) -> Row<'static, AppMessage> {
    let tokens = tokens_for(mode);
    Row::with_children(vec![
        text(left)
            .font(UI_FONT_SEMIBOLD)
            .size(typography::SMALL)
            .color(parse_hex(tokens.text_primary))
            .width(Length::Fill)
            .into(),
        // Both halves get Fill: long MONO values (hardware lines, health
        // details, status readouts) wrap inside their own half instead of
        // colliding with or clipping the label (DESIGN_SYSTEM rule 10).
        text(right)
            .font(MONO_FONT)
            .size(typography::CAPTION)
            .color(parse_hex(tokens.text_muted))
            .width(Length::Fill)
            .into(),
    ])
    .align_y(Alignment::Center)
    .spacing(spacing::MD)
}

/// Row helper with an owned trailing element (keeps rows `'static`).
pub fn owned_row(children: Vec<Element<'static, AppMessage>>) -> Row<'static, AppMessage> {
    Row::with_children(children).align_y(Alignment::Center)
}

/// Display cap for the clipboard suggestion banner preview (chars, not
/// bytes); the full text stays intact in `AppState::clipboard_preview` for
/// `CaptureClipboard`.
pub const CLIPBOARD_PREVIEW_DISPLAY_CHARS: usize = 240;

/// Maximum width of the floating bottom-center clipboard overlay card.
pub const CLIPBOARD_OVERLAY_MAX_WIDTH: f32 = 520.0;

/// Collapse CR/LF and consecutive whitespace runs into single spaces and
/// truncate clipboard preview text for banner display, appending an ASCII
/// ellipsis marker once the char budget is exceeded. Char-based so multibyte
/// text is never split mid-codepoint; pure so tests can pin the behavior.
pub fn clipboard_preview_display(text: &str) -> String {
    let mut collapsed = String::new();
    let mut count = 0usize;
    let mut truncated = false;
    let mut pending_space = false;

    for ch in text.chars() {
        if ch.is_whitespace() {
            if !collapsed.is_empty() {
                pending_space = true;
            }
            continue;
        }
        if pending_space {
            if count == CLIPBOARD_PREVIEW_DISPLAY_CHARS {
                truncated = true;
                break;
            }
            collapsed.push(' ');
            count += 1;
            pending_space = false;
        }
        if count == CLIPBOARD_PREVIEW_DISPLAY_CHARS {
            truncated = true;
            break;
        }
        collapsed.push(ch);
        count += 1;
    }
    if truncated {
        collapsed.push_str("...");
    }
    collapsed
}

/// Shared CLIPBOARD DETECTED suggestion banner (floated above the active
/// workspace via [`clipboard_overlay`]): defaults to [`IconPack::Classic`]
/// for callers without an active pack.
pub fn clipboard_banner(
    mode: ThemeMode,
    preview: &ClipboardPreview,
) -> Element<'static, AppMessage> {
    clipboard_banner_with_pack(mode, IconPack::Classic, preview)
}

/// Pack-aware CLIPBOARD DETECTED suggestion banner matching Mobile's
/// `ScaffoldBanners.kt`: single quiet header label, wrapped/clipped text or
/// image preview row, and a full-width 3:2 `Capture & Process` (Execute) /
/// `Close` (Ghost) action pair.
pub fn clipboard_banner_with_pack(
    mode: ThemeMode,
    pack: IconPack,
    preview: &ClipboardPreview,
) -> Element<'static, AppMessage> {
    let tokens = tokens_for(mode);
    let preview_body: Element<'static, AppMessage> = match preview.kind {
        ClipboardPreviewKind::Image => container(
            Row::with_children(vec![
                svg_icon(
                    pack,
                    UiIcon::ShareImage,
                    false,
                    16.0,
                    parse_hex(tokens.text_secondary),
                ),
                text(preview.text.clone())
                    .font(UI_FONT)
                    .size(typography::SMALL)
                    .color(parse_hex(tokens.text_primary))
                    .wrapping(iced::widget::text::Wrapping::WordOrGlyph)
                    .width(Length::Fill)
                    .into(),
            ])
            .align_y(Alignment::Center)
            .spacing(spacing::SM),
        )
        .width(Length::Fill)
        .clip(true)
        .into(),
        ClipboardPreviewKind::Text => container(
            text(clipboard_preview_display(&preview.text))
                .font(MONO_FONT)
                .size(typography::SMALL)
                .color(parse_hex(tokens.text_primary))
                .wrapping(iced::widget::text::Wrapping::WordOrGlyph)
                .width(Length::Fill),
        )
        .width(Length::Fill)
        .clip(true)
        .into(),
    };
    let actions = Row::with_children(vec![
        action_button_fill(
            mode,
            ButtonVariant::Execute,
            "Capture & Process",
            Some(AppMessage::Capture(CaptureMessage::CaptureClipboard)),
        )
        .width(Length::FillPortion(3))
        .into(),
        action_button_fill(
            mode,
            ButtonVariant::Ghost,
            "Close",
            Some(AppMessage::Capture(CaptureMessage::DismissClipboardBanner)),
        )
        .width(Length::FillPortion(2))
        .into(),
    ])
    .width(Length::Fill)
    .align_y(Alignment::Center)
    .spacing(spacing::MD);
    container(
        column![
            section_label(mode, "CLIPBOARD DETECTED"),
            preview_body,
            actions,
        ]
        .spacing(spacing::SM),
    )
    .padding(spacing::MD)
    .width(Length::Fill)
    .clip(true)
    .style(styles::adw_floating_panel_style(mode))
    .into()
}

/// Floating bottom-center overlay wrapping [`clipboard_banner`] inside a
/// pass-through container matching [`toast_overlay`], defaulting to
/// [`IconPack::Classic`].
pub fn clipboard_overlay(
    mode: ThemeMode,
    preview: &ClipboardPreview,
) -> Element<'static, AppMessage> {
    clipboard_overlay_with_pack(mode, IconPack::Classic, preview)
}

/// Pack-aware floating bottom-center overlay wrapping
/// [`clipboard_banner_with_pack`] inside a pass-through container matching
/// [`toast_overlay`], keeping the banner clickable above the scroll area
/// without shifting page content or colliding with the bottom-right toast.
pub fn clipboard_overlay_with_pack(
    mode: ThemeMode,
    pack: IconPack,
    preview: &ClipboardPreview,
) -> Element<'static, AppMessage> {
    container(
        container(opaque(clipboard_banner_with_pack(mode, pack, preview)))
            .max_width(CLIPBOARD_OVERLAY_MAX_WIDTH),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .align_x(Alignment::Center)
    .align_y(Alignment::End)
    .padding(Padding {
        top: 0.0,
        right: spacing::LG,
        bottom: spacing::LG,
        left: spacing::LG,
    })
    .into()
}

/// Global pair-request banner for a vault-authenticated inbound
/// `essencia-pair/v1` request: the requesting device's label, device
/// id, and node id, with Accept & sync / Decline. Accept rides
/// `Primary` and Decline `Secondary` — the shell's single `Execute`
/// fill stays in the sidebar (DESIGN_SYSTEM §0.1), so this banner
/// never adds a second yellow on screen.
pub fn pair_request_banner(
    mode: ThemeMode,
    pending: &PendingPairRequest,
) -> Element<'static, AppMessage> {
    let tokens = tokens_for(mode);
    container(
        column![
            section_label(mode, "PAIR REQUEST"),
            text(pending.label.clone())
                .font(UI_FONT_SEMIBOLD)
                .size(typography::BODY)
                .color(parse_hex(tokens.text_primary))
                .width(Length::Fill),
            text(format!("Device {}", pending.device_id))
                .font(MONO_FONT)
                .size(typography::SMALL)
                .color(parse_hex(tokens.text_secondary))
                .width(Length::Fill),
            text(format!("Node {}", pending.node_id))
                .font(MONO_FONT)
                .size(typography::CAPTION)
                .color(parse_hex(tokens.text_muted))
                .width(Length::Fill),
            Row::with_children(vec![
                action_button(
                    mode,
                    ButtonVariant::Primary,
                    "Accept & sync",
                    Some(AppMessage::PeerSync(
                        PeerSyncMessage::PeerSyncPairRequestRespond { accepted: true }
                    )),
                )
                .into(),
                action_button(
                    mode,
                    ButtonVariant::Secondary,
                    "Decline",
                    Some(AppMessage::PeerSync(
                        PeerSyncMessage::PeerSyncPairRequestRespond { accepted: false }
                    )),
                )
                .into(),
            ])
            .align_y(Alignment::Center)
            .spacing(spacing::MD),
        ]
        .spacing(spacing::SM),
    )
    .padding(spacing::MD)
    .width(Length::Fill)
    .style(styles::adw_floating_panel_style(mode))
    .into()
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

/// Wordmark for the sidebar: Doto dot-matrix display face at `XL` (28px,
/// satisfying the `DISPLAY_FONT >= 28px` boundary rule).
pub fn wordmark(mode: ThemeMode) -> Element<'static, AppMessage> {
    let tokens = tokens_for(mode);
    text(crate::app::APP_TITLE)
        .font(DISPLAY_FONT)
        .size(typography::XL)
        .color(parse_hex(tokens.text_display))
        .align_y(Alignment::Center)
        .into()
}

/// Vertical hairline divider filling the available height.
pub fn vertical_divider(mode: ThemeMode) -> Element<'static, AppMessage> {
    rule::vertical(1)
        .style(styles::divider_subtle_style(mode))
        .into()
}

/// Fixed width of the floating right-click context menu (multiple of 4, so
/// it rides the 4px grid; narrow enough to stay legible at `BODY` size).
pub const CONTEXT_MENU_WIDTH: f32 = 220.0;

/// True while an open context menu's target still exists in state. Deletes
/// that the core does not pair with a menu close (e.g. `DeleteCollection`)
/// would otherwise leave a menu pointing at a vanished row; the overlay is
/// suppressed when this returns `false`.
pub fn context_menu_target_visible(state: &AppState, target: &ContextMenuTarget) -> bool {
    match target {
        ContextMenuTarget::Capture(id) => state
            .captures
            .iter()
            .chain(state.trashed_captures.iter())
            .any(|capture| capture.id == *id),
        ContextMenuTarget::Collection(id) => state.collections.iter().any(|c| c.id == *id),
    }
}

/// One flat menu row with a leading pack-aware [`UiIcon`] on the shared
/// [`list_row_button`] chrome; `None` renders it inert.
fn context_menu_item(
    mode: ThemeMode,
    pack: IconPack,
    icon: UiIcon,
    label: &'static str,
    on_press: Option<AppMessage>,
) -> Element<'static, AppMessage> {
    let tokens = tokens_for(mode);
    let content = owned_row(vec![
        svg_icon(pack, icon, false, 16.0, parse_hex(tokens.text_secondary)),
        text(label)
            .font(UI_FONT_SEMIBOLD)
            .size(typography::BODY)
            .color(parse_hex(tokens.text_primary))
            .width(Length::Fill)
            .align_y(Alignment::Center)
            .into(),
    ])
    .spacing(spacing::SM)
    .width(Length::Fill);
    list_row_button(mode, false, content, on_press)
}

/// One Share-submenu row: indented by one grid step with a leading [`UiIcon`].
fn context_menu_subitem(
    mode: ThemeMode,
    pack: IconPack,
    icon: UiIcon,
    label: &'static str,
    on_press: Option<AppMessage>,
) -> Element<'static, AppMessage> {
    let tokens = tokens_for(mode);
    list_row_button(
        mode,
        false,
        owned_row(vec![
            container(Space::new()).width(spacing::MD).into(),
            svg_icon(pack, icon, false, 14.0, parse_hex(tokens.text_secondary)),
            text(label)
                .font(UI_FONT)
                .size(typography::BODY)
                .color(parse_hex(tokens.text_primary))
                .width(Length::Fill)
                .align_y(Alignment::Center)
                .into(),
        ])
        .spacing(spacing::SM)
        .width(Length::Fill),
        on_press,
    )
}

/// The floating right-click context menu layer: a full-window transparent
/// dismiss scrim (left-click anywhere closes it; Esc reaches it as the top
/// `CloseOverlay` tier in the core) plus the menu card pinned at the anchor
/// — the last tracked cursor position. Captures offer Edit, an expandable
/// Share submenu (Copy as Plaintext / Copy as Markdown), and Move to Trash;
/// collections offer Share plus Delete collection (manual collections only).
/// Every item rides shared button chrome —
/// zero inline style closures.
pub fn context_menu_overlay<'a>(
    state: &'a AppState,
    menu: &ContextMenuState,
) -> Element<'a, AppMessage> {
    let mode = state.theme;
    let pack = state.icon_pack;
    let mut items: Vec<Element<'static, AppMessage>> = Vec::new();
    match &menu.target {
        ContextMenuTarget::Capture(id) => {
            items.push(context_menu_item(
                mode,
                pack,
                UiIcon::Edit,
                "Edit",
                Some(AppMessage::Capture(CaptureMessage::StartEditCapture(
                    id.clone(),
                ))),
            ));
            items.push(divider_subtle(mode).into());
            items.push(context_menu_item(
                mode,
                pack,
                UiIcon::ShareUpload,
                "Share",
                Some(AppMessage::ToggleContextShareSubmenu),
            ));
            if menu.share_expanded {
                items.push(context_menu_subitem(
                    mode,
                    pack,
                    UiIcon::Copy,
                    "Copy as Plaintext",
                    Some(AppMessage::Capture(CaptureMessage::CopyCaptureAs {
                        capture_id: id.clone(),
                        format: crate::app::ShareFormat::Plaintext,
                    })),
                ));
                items.push(context_menu_subitem(
                    mode,
                    pack,
                    UiIcon::ShareMarkdown,
                    "Copy as Markdown",
                    Some(AppMessage::Capture(CaptureMessage::CopyCaptureAs {
                        capture_id: id.clone(),
                        format: crate::app::ShareFormat::Markdown,
                    })),
                ));
            }
            items.push(divider_subtle(mode).into());
            items.push(context_menu_item(
                mode,
                pack,
                UiIcon::Delete,
                "Move to Trash",
                Some(AppMessage::Capture(CaptureMessage::TrashCapture(
                    id.clone(),
                ))),
            ));
        }
        ContextMenuTarget::Collection(id) => {
            items.push(context_menu_item(
                mode,
                pack,
                UiIcon::ShareUpload,
                "Share",
                Some(AppMessage::ToggleContextShareSubmenu),
            ));
            if menu.share_expanded {
                items.push(context_menu_subitem(
                    mode,
                    pack,
                    UiIcon::Copy,
                    "Copy as Plaintext",
                    Some(AppMessage::Capture(CaptureMessage::CopyCollectionAs {
                        collection_id: id.clone(),
                        format: crate::app::ShareFormat::Plaintext,
                    })),
                ));
                items.push(context_menu_subitem(
                    mode,
                    pack,
                    UiIcon::ShareMarkdown,
                    "Copy as Markdown",
                    Some(AppMessage::Capture(CaptureMessage::CopyCollectionAs {
                        collection_id: id.clone(),
                        format: crate::app::ShareFormat::Markdown,
                    })),
                ));
            }
            let smart = state
                .collections
                .iter()
                .find(|collection| collection.id == *id)
                .is_some_and(|collection| collection.smart);
            if !smart {
                items.push(divider_subtle(mode).into());
                items.push(context_menu_item(
                    mode,
                    pack,
                    UiIcon::Delete,
                    "Delete collection",
                    Some(AppMessage::Capture(CaptureMessage::DeleteCollection(
                        id.clone(),
                    ))),
                ));
            }
        }
    }
    let card = container(column(items).spacing(spacing::XS))
        .width(Length::Fixed(CONTEXT_MENU_WIDTH))
        .padding(spacing::SM)
        .style(styles::adw_floating_panel_style(mode));
    let scrim = mouse_area(
        container(Space::new())
            .width(Length::Fill)
            .height(Length::Fill),
    )
    .on_press(AppMessage::CloseContextMenu)
    .on_right_press(AppMessage::CloseContextMenu);
    stack![
        scrim,
        pin(opaque(card))
            .x((menu.anchor.0 + spacing::XS).max(0.0))
            .y((menu.anchor.1 + spacing::XS).max(0.0))
            .width(Length::Fill)
            .height(Length::Fill),
    ]
    .into()
}

/// The global floating toast layer (§0): delegates to Layer-2
/// [`toast_card`] pinned bottom-right above every tab.
pub fn toast_overlay<'a>(state: &'a AppState, toast: &ToastState) -> Element<'a, AppMessage> {
    let card = toast_card(
        state.theme,
        state.icon_pack,
        toast.tone,
        toast.text.clone(),
        Some(("Copy", AppMessage::CopyToClipboard(toast.text.clone()))),
        AppMessage::DismissToast,
    );
    container(opaque(card))
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Alignment::End)
        .align_y(Alignment::End)
        .padding(spacing::LG)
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
            let _overlay_default: Element<'static, AppMessage> =
                clipboard_overlay(mode, &text_preview);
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
                AppMessage::PeerSync(PeerSyncMessage::PeerSyncPairRequestRespond {
                    accepted: true,
                }),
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
                let _element: Element<'_, AppMessage> =
                    context_menu_overlay(&state, &collection_menu);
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
}
