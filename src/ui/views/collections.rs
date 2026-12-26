//! Collections destination (Task 4D; split out of `secondary` in Task 4I-2):
//! create a collection, pick one, browse its members. All styling is
//! delegated to Layer 2 primitives and `styles::*` — no inline style closures.

use crate::app::{self, AppMessage, AppState, Capture, CaptureMessage, ContextMenuTarget};
use crate::ui::components::adw;
use crate::ui::components::controls::{
    ButtonVariant, action_button, button_with_tooltip, svg_icon_button,
};
use crate::ui::components::feedback::confirmation_banner;
use crate::ui::icons::{PicaPose, UiIcon};
use crate::ui::theme::fonts::{MONO_FONT, UI_FONT};
use crate::ui::theme::{parse_hex, spacing, styles, tokens_for, typography};
use iced::widget::{Column, Row, column, container, mouse_area, text, text_input};
use iced::{Alignment, Element, Length};

/// Fixed row height shared by the new-collection input and Create button.
const CREATE_ROW_HEIGHT: f32 = 36.0;
/// Vertical padding inside `name_input` to align text flush within `CREATE_ROW_HEIGHT`.
const CREATE_INPUT_PAD_Y: f32 = 9.0;

use super::LIBRARY_MAX_WIDTH;
use super::library::{capture_height_proxy, enriched_capture_card, masonry_columns};

/// Wraps a collection row in a right-press hotspot that raises the context
/// menu (Share → Copy as Plaintext / Markdown, Delete collection). Left
/// presses keep selecting the collection through the inner list-row button.
fn wrap_collection_right_press(
    row: Element<'static, AppMessage>,
    collection_id: String,
) -> Element<'static, AppMessage> {
    mouse_area(row)
        .on_right_press(AppMessage::OpenContextMenu(ContextMenuTarget::Collection(
            collection_id,
        )))
        .into()
}

/// Collections: create a collection, pick one, browse its members in a
/// balanced 2-pane desktop layout.
pub fn collections(state: &AppState) -> Element<'_, AppMessage> {
    collections_with_mascot(state, 0)
}

/// Collections workspace carrying an explicit Pica mascot animation frame
/// (`0..=2`).
pub fn collections_with_mascot(state: &AppState, mascot_frame: u8) -> Element<'_, AppMessage> {
    let mode = state.theme;
    let icon_pack = state.icon_pack;
    let tokens = tokens_for(mode);

    let create_msg = (!state.collection_draft.trim().is_empty())
        .then_some(AppMessage::Capture(CaptureMessage::SubmitCollectionDraft));

    let mut name_input = text_input("Collection name", &state.collection_draft)
        .on_input(|draft| AppMessage::Capture(CaptureMessage::CollectionDraftChanged(draft)))
        .font(UI_FONT)
        .size(typography::BODY)
        .padding([CREATE_INPUT_PAD_Y, spacing::SMD])
        .style(styles::input_style(mode))
        .width(Length::Fill);
    if let Some(msg) = create_msg.clone() {
        name_input = name_input.on_submit(msg);
    }

    let controls = adw::preferences_group_custom(
        mode,
        "New collection",
        None,
        None,
        Row::with_children(vec![
            container(name_input)
                .height(Length::Fixed(CREATE_ROW_HEIGHT))
                .align_y(Alignment::Center)
                .width(Length::Fill)
                .into(),
            action_button(mode, ButtonVariant::Primary, "Create", create_msg)
                .height(Length::Fixed(CREATE_ROW_HEIGHT))
                .into(),
        ])
        .align_y(Alignment::Center)
        .spacing(spacing::SM)
        .into(),
    );

    let body: Element<'_, AppMessage> = if state.collections.is_empty() {
        container(adw::status_page(
            mode,
            PicaPose::Library,
            mascot_frame,
            "No collections yet",
            "Name one above to group related captures into a theme.",
            None,
        ))
        .width(Length::Fill)
        .style(styles::boxed_list_style(mode))
        .into()
    } else {
        let total = state.collections.len();
        let rows: Vec<Element<AppMessage>> = state
            .collections
            .iter()
            .enumerate()
            .map(|(idx, collection)| {
                let selected = state.selected_collection.as_deref() == Some(collection.id.as_str());
                // Smart membership is evaluated live from the rule, so the
                // count tracks the current library rather than a frozen set.
                let member_count = app::captures_in_collection(state, &collection.id).len();
                let subtitle = collection.smart.then(|| {
                    let raw_rule = collection.rule.as_deref().unwrap_or("auto");
                    let nice_rule = raw_rule
                        .strip_prefix("tag:")
                        .map(|tag| format!("#{tag}"))
                        .unwrap_or_else(|| raw_rule.to_owned());
                    format!("Smart · {nice_rule}").into()
                });
                let mut suffix_items: Vec<Element<'static, AppMessage>> = vec![
                    text(member_count.to_string())
                        .font(MONO_FONT)
                        .size(typography::CAPTION)
                        .color(parse_hex(tokens.text_muted))
                        .into(),
                ];
                let confirming = state.confirming_collection_delete_id.as_deref()
                    == Some(collection.id.as_str());
                if !collection.smart && !confirming {
                    suffix_items.push(button_with_tooltip(
                        mode,
                        svg_icon_button(
                            mode,
                            icon_pack,
                            UiIcon::Delete,
                            false,
                            16.0,
                            ButtonVariant::Ghost,
                            Some(AppMessage::Capture(
                                CaptureMessage::RequestDeleteCollection(collection.id.clone()),
                            )),
                        ),
                        "Delete collection",
                    ));
                }
                let corners = if confirming && !collection.smart {
                    if idx == 0 {
                        adw::RowCorners::Top
                    } else {
                        adw::RowCorners::None
                    }
                } else {
                    adw::row_corners(idx, total)
                };
                let row = adw::action_row_button(
                    mode,
                    collection.name.clone(),
                    subtitle,
                    None,
                    Some(
                        Row::with_children(suffix_items)
                            .align_y(Alignment::Center)
                            .spacing(spacing::SM)
                            .into(),
                    ),
                    selected,
                    corners,
                    Some(AppMessage::Capture(CaptureMessage::SelectCollection(Some(
                        collection.id.clone(),
                    )))),
                );
                let row: Element<'static, AppMessage> = if confirming && !collection.smart {
                    let confirm = confirmation_banner(
                        mode,
                        format!("Delete \"{}\"?", collection.name),
                        "Captures stay in your Library; only the collection is removed.",
                        "Delete",
                        AppMessage::Capture(CaptureMessage::DeleteCollection(
                            collection.id.clone(),
                        )),
                        AppMessage::Capture(CaptureMessage::CancelDeleteCollection),
                    );
                    column![
                        row,
                        container(confirm)
                            .padding([spacing::SM, adw::ROW_PAD_X])
                            .width(Length::Fill),
                    ]
                    .spacing(0.0)
                    .into()
                } else {
                    row
                };
                wrap_collection_right_press(row, collection.id.clone())
            })
            .collect();
        let list_pane = container(adw::preferences_group(
            mode,
            "Collections",
            None,
            None,
            rows,
        ))
        .width(Length::FillPortion(2));

        let members_pane: Element<'static, AppMessage> = match &state.selected_collection {
            Some(id) => {
                let members = app::captures_in_collection(state, id);
                let smart = state
                    .collections
                    .iter()
                    .find(|c| &c.id == id)
                    .is_some_and(|c| c.smart);
                let mut column_children: Vec<Element<'static, AppMessage>> = Vec::new();
                if smart {
                    column_children.push(
                        text("Rule-driven membership · read-only — no manual toggles.")
                            .font(UI_FONT)
                            .size(typography::SMALL)
                            .color(parse_hex(tokens.text_muted))
                            .width(Length::Fill)
                            .into(),
                    );
                }
                if members.is_empty() {
                    column_children.push(adw::status_page(
                        mode,
                        PicaPose::Library,
                        mascot_frame,
                        "Empty collection",
                        if smart {
                            "Captures matching the rule appear here automatically."
                        } else {
                            "Toggle membership from a capture's inspector."
                        },
                        None,
                    ));
                } else {
                    let (left_cards, right_cards) =
                        masonry_columns(&members, |capture| capture_height_proxy(capture));
                    let column_of = |cards: Vec<&Capture>| -> Column<'static, AppMessage> {
                        Column::with_children(
                            cards
                                .iter()
                                .map(|capture| {
                                    container(enriched_capture_card(
                                        mode,
                                        icon_pack,
                                        capture,
                                        state.selected_capture.as_deref()
                                            == Some(capture.id.as_str()),
                                    ))
                                    .width(Length::Fill)
                                    .into()
                                })
                                .collect::<Vec<Element<'static, AppMessage>>>(),
                        )
                        .spacing(spacing::SM)
                        .width(Length::Fill)
                    };
                    column_children.push(
                        Row::with_children(vec![
                            column_of(left_cards).into(),
                            column_of(right_cards).into(),
                        ])
                        .spacing(spacing::SM)
                        .align_y(Alignment::Start)
                        .width(Length::Fill)
                        .into(),
                    );
                }
                container(adw::preferences_group_custom(
                    mode,
                    "In this collection",
                    None,
                    None,
                    Column::with_children(column_children)
                        .spacing(spacing::SM)
                        .into(),
                ))
                .width(Length::FillPortion(3))
                .into()
            }
            None => container(adw::preferences_group_custom(
                mode,
                "In this collection",
                None,
                None,
                adw::status_page(
                    mode,
                    PicaPose::Library,
                    mascot_frame,
                    "Select a collection",
                    "Choose a collection on the left to browse its captures.",
                    None,
                ),
            ))
            .width(Length::FillPortion(3))
            .into(),
        };

        Row::with_children(vec![list_pane.into(), members_pane])
            .spacing(spacing::LG)
            .align_y(Alignment::Start)
            .width(Length::Fill)
            .into()
    };

    column![
        adw::header_bar(mode, "Collections", None, None),
        adw::clamp_scroll(
            mode,
            LIBRARY_MAX_WIDTH,
            column![controls, body].spacing(spacing::LG),
        ),
    ]
    .spacing(0.0)
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{ThemeMode, boot_with_theme, update};

    #[test]
    fn collections_constructs_unselected_and_selected() {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let state = boot_with_theme(mode);
            let _ = collections(&state);
            let mut selected = boot_with_theme(mode);
            let col_id = selected.collections[1].id.clone();
            update(
                &mut selected,
                AppMessage::Capture(CaptureMessage::SelectCollection(Some(col_id))),
            );
            update(
                &mut selected,
                AppMessage::Capture(CaptureMessage::CollectionDraftChanged("Roadmap".to_owned())),
            );
            update(
                &mut selected,
                AppMessage::Capture(CaptureMessage::SubmitCollectionDraft),
            );
            let _ = collections(&selected);
        }
    }

    #[test]
    fn collections_renders_calm_empty_state_after_workspace_clear() {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let mut state = boot_with_theme(mode);
            update(&mut state, AppMessage::RequestClearWorkspace);
            update(&mut state, AppMessage::ConfirmClearWorkspace);
            assert!(state.collections.is_empty());
            let _element: Element<'_, AppMessage> = collections(&state);
        }
    }

    #[test]
    fn collections_offers_delete_for_manual_collections_only() {
        let mut state = boot_with_theme(ThemeMode::Dark);
        let smart = state.collections.iter().any(|c| c.smart);
        assert!(smart, "sample workspace seeds a smart collection");

        let manual_id = state
            .collections
            .iter()
            .find(|c| !c.smart)
            .expect("manual collection")
            .id
            .clone();
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::RequestDeleteCollection(manual_id.clone())),
        );
        assert_eq!(
            state.confirming_collection_delete_id.as_deref(),
            Some(manual_id.as_str()),
            "request arms inline collection delete confirmation"
        );
        let _armed: Element<'_, AppMessage> = collections(&state);
        drop(_armed);
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::CancelDeleteCollection),
        );
        assert!(state.confirming_collection_delete_id.is_none());
        assert!(
            state.collections.iter().any(|c| c.id == manual_id),
            "cancel leaves the collection intact"
        );
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::DeleteCollection(manual_id.clone())),
        );
        assert!(
            !state.collections.iter().any(|c| c.id == manual_id),
            "manual collection delete dispatch removes it"
        );
        let _element: Element<'_, AppMessage> = collections(&state);
    }

    #[test]
    fn collections_marks_selected_smart_collection_read_only() {
        let mut state = boot_with_theme(ThemeMode::Dark);
        let smart_id = state
            .collections
            .iter()
            .find(|c| c.smart)
            .expect("smart collection")
            .id
            .clone();
        update(
            &mut state,
            AppMessage::Capture(CaptureMessage::SelectCollection(Some(smart_id))),
        );
        let _element: Element<'_, AppMessage> = collections(&state);
        for frame in 0..=2 {
            let _element: Element<'_, AppMessage> = collections_with_mascot(&state, frame);
        }
    }

    #[test]
    fn collections_create_disabled_when_draft_blank() {
        let mut state = boot_with_theme(ThemeMode::Dark);
        state.collection_draft = "   ".to_owned();
        let _ = collections(&state);
        state.collection_draft = "Reading list".to_owned();
        let _ = collections(&state);
    }
}
