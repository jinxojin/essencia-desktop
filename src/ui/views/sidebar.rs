//! Left sidebar: calm brand header with the Pica brand mark and the single
//! Dock/Undock layout control, `[ Quick capture ] [ Search ]` action row,
//! the three core Essential Space destinations (`For you`, `Library`,
//! `Collections`) with `Trash` grouped directly under `Collections` (count
//! badge when non-empty), and a minimal bottom utility footer (`Settings`).
//!
//! Layout controls (Round 4N wiring): the header shows exactly ONE Dock/
//! Undock button in every sidebar mode — filled left pane when Docked,
//! outlined left hairline when Undocked — dispatching
//! [`AppMessage::ToggleSidebar`]. While undocked the shell reveals the
//! sidebar as a scrim-free floating drawer on left-edge cursor hover
//! (see `crate::ui::sidebar_hover_transition`).

use iced::widget::{
    Column, Row, Space, column, container, row, svg, svg::Handle as SvgHandle, text,
};
use iced::{Alignment, Element, Length};

use crate::app::{AppMessage, AppState, CaptureMessage, SidebarMode, ThemeMode, WorkspaceView};
use crate::ui::components::controls::{
    ButtonVariant, icon_label_button, search_icon_button_pack, sidebar_dock_button,
};
use crate::ui::components::surfaces::{
    divider_subtle, sidebar_nav_pill_item, sidebar_nav_pill_item_with_badge,
};
use crate::ui::icons::{UiIcon, pica_brand_bytes};
use crate::ui::theme::fonts::MONO_FONT;
use crate::ui::theme::{parse_hex, spacing, tokens_for, typography};

use super::{SIDEBAR_NAV_VIEWS, view_label, wordmark};

/// Shared height for the `Quick capture` button and companion Search icon.
const ACTION_ROW_HEIGHT: f32 = 36.0;

/// Canonical Pica brand mark size inside the sidebar header.
const BRAND_MARK_SIZE: f32 = 24.0;

/// Maps a workspace destination to its Mobile-parity [`UiIcon`].
fn nav_icon(view: WorkspaceView) -> UiIcon {
    match view {
        WorkspaceView::ForYou => UiIcon::ForYou,
        WorkspaceView::Library => UiIcon::Library,
        WorkspaceView::Collections => UiIcon::Collections,
        WorkspaceView::Trash => UiIcon::Delete,
        WorkspaceView::Search => UiIcon::Search,
        WorkspaceView::Settings => UiIcon::Settings,
    }
}

/// The single layout control shown in the brand header in every sidebar
/// mode: the Dock/Undock toggle button (filled pane icon while Docked,
/// outlined pane icon while Hidden or hover-revealed Overlay).
fn sidebar_header_controls(
    mode: ThemeMode,
    sidebar_mode: SidebarMode,
) -> Vec<Element<'static, AppMessage>> {
    vec![sidebar_dock_button(mode, sidebar_mode)]
}

/// Mono count badge beside the `Trash` nav item — `None` when Trash is empty
/// so the footer stays quiet until something is actually waiting to purge.
pub fn trash_count_badge(mode: ThemeMode, count: usize) -> Option<Element<'static, AppMessage>> {
    if count == 0 {
        return None;
    }
    let tokens = tokens_for(mode);
    Some(
        text(count.to_string())
            .font(MONO_FONT)
            .size(typography::CAPTION)
            .color(parse_hex(tokens.text_muted))
            .into(),
    )
}

/// The main nav group's labels in render order, straight from the canonical
/// [`SIDEBAR_NAV_VIEWS`] list (Settings stays in the bottom utility footer,
/// never in this group).
#[cfg(test)]
fn main_nav_labels() -> Vec<&'static str> {
    SIDEBAR_NAV_VIEWS
        .iter()
        .map(|view| view_label(*view))
        .collect()
}

/// The sidebar column (root applies the animated width and vertical hairline).
pub fn sidebar(state: &AppState) -> Column<'static, AppMessage> {
    let mode = state.theme;
    let pack = state.icon_pack;

    let brand_mark = svg(SvgHandle::from_memory(pica_brand_bytes(mode)))
        .width(BRAND_MARK_SIZE)
        .height(BRAND_MARK_SIZE);
    let brand_title = row![brand_mark, wordmark(mode)]
        .spacing(spacing::SM)
        .align_y(Alignment::Center);

    let mut header_children: Vec<Element<'static, AppMessage>> = vec![
        brand_title.into(),
        container(Space::new()).width(Length::Fill).into(),
    ];
    header_children.extend(sidebar_header_controls(mode, state.sidebar_mode));
    let brand = Row::with_children(header_children)
        .spacing(spacing::SM)
        .align_y(Alignment::Center);

    // The single Execute fill of the shell, built with `icon_label_button`.
    let capture_button = icon_label_button(
        mode,
        pack,
        UiIcon::Capture,
        "Quick capture",
        ButtonVariant::Execute,
        Some(AppMessage::Capture(CaptureMessage::EssentialKeyTapText)),
    )
    .width(Length::Fill)
    .height(ACTION_ROW_HEIGHT);

    let action_row = row![
        capture_button,
        search_icon_button_pack(
            mode,
            pack,
            state.search_overlay.search_open || state.view == WorkspaceView::Search
        ),
    ]
    .spacing(spacing::SM)
    .align_y(Alignment::Center);

    // Main destinations with Mobile-parity filled highlight pill when active
    // and pack-aware active/inactive icon pairs.
    let nav_children: Vec<Element<'static, AppMessage>> = SIDEBAR_NAV_VIEWS
        .iter()
        .map(|view| {
            let item = if *view == WorkspaceView::Trash {
                sidebar_nav_pill_item_with_badge(
                    mode,
                    pack,
                    nav_icon(*view),
                    view_label(*view),
                    state.view == *view,
                    Some(AppMessage::SelectNav(*view)),
                    trash_count_badge(mode, state.trashed_captures.len()),
                )
            } else {
                sidebar_nav_pill_item(
                    mode,
                    pack,
                    nav_icon(*view),
                    view_label(*view),
                    state.view == *view,
                    Some(AppMessage::SelectNav(*view)),
                )
            };
            item.width(Length::Fill).into()
        })
        .collect();
    let nav = Column::with_children(nav_children).spacing(spacing::XS);

    let settings_item = sidebar_nav_pill_item(
        mode,
        pack,
        nav_icon(WorkspaceView::Settings),
        view_label(WorkspaceView::Settings),
        state.view == WorkspaceView::Settings,
        Some(AppMessage::SelectNav(WorkspaceView::Settings)),
    )
    .width(Length::Fill);

    column![
        brand,
        action_row,
        divider_subtle(mode),
        nav,
        container(Space::new()).height(Length::Fill),
        divider_subtle(mode),
        settings_item,
    ]
    .spacing(spacing::MD)
    .height(Length::Fill)
    .align_x(Alignment::Start)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{ThemeMode, WorkspaceView, boot_with_theme, update};

    #[test]
    fn sidebar_constructs_for_both_themes_and_active_states() {
        for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark] {
            let state = boot_with_theme(mode);
            let _element: Element<'static, AppMessage> = sidebar(&state).into();
            let mut switched = boot_with_theme(mode);
            update(&mut switched, AppMessage::SelectNav(WorkspaceView::Search));
            update(
                &mut switched,
                AppMessage::Capture(CaptureMessage::CaptureClipboard),
            );
            let _element: Element<'static, AppMessage> = sidebar(&switched).into();
            update(
                &mut switched,
                AppMessage::SelectNav(WorkspaceView::Settings),
            );
            let _element: Element<'static, AppMessage> = sidebar(&switched).into();
        }
    }

    #[test]
    fn sidebar_header_shows_a_single_dock_undock_button_in_every_mode() {
        for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark] {
            // Docked: one filled-pane Dock/Undock button.
            let docked = boot_with_theme(mode);
            assert_eq!(docked.sidebar_mode, SidebarMode::Docked);
            assert_eq!(sidebar_header_controls(mode, docked.sidebar_mode).len(), 1);
            let _element: Element<'static, AppMessage> = sidebar(&docked).into();

            // Hover-revealed Overlay: still exactly one outlined button.
            let mut overlay = boot_with_theme(mode);
            update(&mut overlay, AppMessage::OpenSidebarOverlay);
            assert_eq!(sidebar_header_controls(mode, overlay.sidebar_mode).len(), 1);
            let _element: Element<'static, AppMessage> = sidebar(&overlay).into();

            // Hidden (undocked): the same single dock button keeps the
            // header shape invariant across every layout mode.
            let mut hidden = boot_with_theme(mode);
            update(&mut hidden, AppMessage::HideSidebar);
            assert_eq!(sidebar_header_controls(mode, hidden.sidebar_mode).len(), 1);
            let _element: Element<'static, AppMessage> = sidebar(&hidden).into();
        }
    }

    #[test]
    fn sidebar_constructs_for_both_icon_packs_and_all_themes() {
        for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::ExtraDark] {
            for pack in [
                crate::app::IconPack::Classic,
                crate::app::IconPack::DotMatrix,
            ] {
                let mut state = boot_with_theme(mode);
                state.icon_pack = pack;
                let _element: Element<'static, AppMessage> = sidebar(&state).into();
                update(&mut state, AppMessage::SelectNav(WorkspaceView::Library));
                let _element: Element<'static, AppMessage> = sidebar(&state).into();
                update(&mut state, AppMessage::SelectNav(WorkspaceView::Settings));
                let _element: Element<'static, AppMessage> = sidebar(&state).into();
            }
        }
    }

    #[test]
    fn trash_nav_item_badges_only_non_empty_trash() {
        let mode = ThemeMode::Dark;
        assert!(
            trash_count_badge(mode, 0).is_none(),
            "empty Trash stays quiet"
        );
        let _badge: Element<'static, AppMessage> =
            trash_count_badge(mode, 3).expect("count badge when Trash is non-empty");

        let mut state = boot_with_theme(mode);
        assert!(state.trashed_captures.is_empty());
        let _element: Element<'static, AppMessage> = sidebar(&state).into();

        let id = state.captures[0].id.clone();
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::TrashCapture(id)),
        );
        assert_eq!(state.trashed_captures.len(), 1);
        let _element: Element<'static, AppMessage> = sidebar(&state).into();

        update(&mut state, AppMessage::SelectNav(WorkspaceView::Trash));
        assert_eq!(state.view, WorkspaceView::Trash);
        let _element: Element<'static, AppMessage> = sidebar(&state).into();
    }

    #[test]
    fn trash_groups_with_the_main_nav_items_under_collections() {
        assert_eq!(
            main_nav_labels(),
            ["For you", "Library", "Collections", "Trash"],
            "Trash renders directly under Collections in the main nav group"
        );
        assert!(
            !main_nav_labels().contains(&view_label(WorkspaceView::Settings)),
            "Settings stays in the bottom footer, never inside the nav group"
        );
    }
}
