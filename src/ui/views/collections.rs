//! Collections destination (Task 4D; split out of `secondary` in Task 4I-2):
//! create a collection, pick one, browse its members. All styling is
//! delegated to Layer 2 primitives and `styles::*` — no inline style closures.

use crate::app::{self, AppMessage, AppState, Capture, CaptureMessage, ContextMenuTarget};
use crate::ui::components::controls::{
    ButtonVariant, action_button, button_with_tooltip, svg_icon_button,
};
use crate::ui::components::feedback::{confirmation_banner, empty_state_with_mascot};
use crate::ui::components::surfaces::{divider_subtle, page_header, surface_panel};
use crate::ui::icons::{PicaPose, UiIcon};
use crate::ui::theme::fonts::{MONO_FONT, UI_FONT, UI_FONT_SEMIBOLD};
use crate::ui::theme::{parse_hex, spacing, styles, tokens_for, typography};
use iced::widget::{Column, Row, column, container, mouse_area, text, text_input};
use iced::{Alignment, Element, Length};

/// Fixed row height shared by the new-collection input and Create button.
const CREATE_ROW_HEIGHT: f32 = 40.0;
/// Vertical padding matching `CREATE_ROW_HEIGHT` for `typography::BODY`
/// (`14.0 * 1.3 + 2 * 10.9 = 40.0`) so text input and button align flush.
const CREATE_CONTROL_PAD_Y: f32 = 10.9;

use super::library::{capture_height_proxy, enriched_capture_card, masonry_columns};
use super::{
    LIBRARY_MAX_WIDTH, list_row_button, owned_row, scroll_body_with_max_width, section_label,
};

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
        .padding([CREATE_CONTROL_PAD_Y, spacing::SMD])
        .style(styles::input_style(mode))
        .width(Length::Fill);
    if let Some(msg) = create_msg.clone() {
        name_input = name_input.on_submit(msg);
    }

    let controls = column![
        section_label(mode, "NEW COLLECTION"),
        Row::with_children(vec![
            container(name_input)
                .height(Length::Fixed(CREATE_ROW_HEIGHT))
                .align_y(Alignment::Center)
                .width(Length::Fill)
                .into(),
            action_button(mode, ButtonVariant::Primary, "Create", create_msg)
                .padding([CREATE_CONTROL_PAD_Y, spacing::MLG])
                .height(Length::Fixed(CREATE_ROW_HEIGHT))
                .into(),
        ])
        .align_y(Alignment::Center)
        .spacing(spacing::SM),
    ]
    .spacing(spacing::XS);

    let body: Element<'_, AppMessage> =
        if state.collections.is_empty() {
            surface_panel(
                mode,
                empty_state_with_mascot(
                    mode,
                    PicaPose::Library,
                    mascot_frame,
                    "No collections yet",
                    "Name one above to group related captures into a theme.",
                    None,
                ),
            )
            .width(Length::Fill)
            .into()
        } else {
            let mut list_children: Vec<Element<AppMessage>> =
                vec![section_label(mode, "COLLECTIONS")];
            list_children.extend(state.collections.iter().enumerate().map(
                |(index, collection)| {
                    let selected =
                        state.selected_collection.as_deref() == Some(collection.id.as_str());
                    // Smart membership is evaluated live from the rule, so the
                    // count tracks the current library rather than a frozen set.
                    let member_count = app::captures_in_collection(state, &collection.id).len();
                    let mut label_col = column![
                        text(collection.name.clone())
                            .font(UI_FONT_SEMIBOLD)
                            .size(typography::BODY)
                            .color(parse_hex(tokens.text_display))
                            .width(Length::Fill)
                    ]
                    .spacing(2.0)
                    .width(Length::Fill);
                    if collection.smart {
                        let raw_rule = collection.rule.as_deref().unwrap_or("auto");
                        let nice_rule = raw_rule
                            .strip_prefix("tag:")
                            .map(|tag| format!("#{tag}"))
                            .unwrap_or_else(|| raw_rule.to_owned());
                        label_col = label_col.push(
                            text(format!("Smart · {nice_rule}"))
                                .font(MONO_FONT)
                                .size(typography::CAPTION)
                                .color(parse_hex(tokens.text_muted)),
                        );
                    }
                    let row = list_row_button(
                        mode,
                        selected,
                        Row::with_children(vec![
                            label_col.into(),
                            text(member_count.to_string())
                                .font(MONO_FONT)
                                .size(typography::CAPTION)
                                .color(parse_hex(tokens.text_muted))
                                .into(),
                        ])
                        .align_y(Alignment::Center)
                        .spacing(spacing::SM),
                        Some(AppMessage::Capture(CaptureMessage::SelectCollection(Some(
                            collection.id.clone(),
                        )))),
                    );
                    let row: Element<'static, AppMessage> = if collection.smart {
                        row
                    } else if state.confirming_collection_delete_id.as_deref()
                        == Some(collection.id.as_str())
                    {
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
                        column![row, confirm].spacing(spacing::XS).into()
                    } else {
                        let delete_btn = button_with_tooltip(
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
                        );
                        owned_row(vec![row, delete_btn])
                            .align_y(Alignment::Center)
                            .spacing(spacing::XS)
                            .into()
                    };
                    let row = wrap_collection_right_press(row, collection.id.clone());
                    if index > 0 {
                        column![divider_subtle(mode), row]
                            .spacing(spacing::XS)
                            .into()
                    } else {
                        row
                    }
                },
            ));
            let list_pane = surface_panel(
                mode,
                Column::with_children(list_children).spacing(spacing::XS),
            )
            .width(Length::FillPortion(2));

            let members_pane: Element<'static, AppMessage> = match &state.selected_collection {
                Some(id) => {
                    let members = app::captures_in_collection(state, id);
                    let smart = state
                        .collections
                        .iter()
                        .find(|c| &c.id == id)
                        .is_some_and(|c| c.smart);
                    let mut column_children: Vec<Element<'static, AppMessage>> =
                        vec![section_label(mode, "IN THIS COLLECTION")];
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
                        column_children.push(empty_state_with_mascot(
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
                    surface_panel(
                        mode,
                        Column::with_children(column_children).spacing(spacing::SM),
                    )
                    .width(Length::FillPortion(3))
                    .into()
                }
                None => surface_panel(
                    mode,
                    column![
                        section_label(mode, "IN THIS COLLECTION"),
                        empty_state_with_mascot(
                            mode,
                            PicaPose::Library,
                            mascot_frame,
                            "Select a collection",
                            "Choose a collection on the left to browse its captures.",
                            None,
                        ),
                    ]
                    .spacing(spacing::SM),
                )
                .width(Length::FillPortion(3))
                .into(),
            };

            Row::with_children(vec![list_pane.into(), members_pane])
                .spacing(spacing::MD)
                .align_y(Alignment::Start)
                .width(Length::Fill)
                .into()
        };

    scroll_body_with_max_width(
        column![page_header(mode, "Collections", None), controls, body].spacing(spacing::MD),
        LIBRARY_MAX_WIDTH,
    )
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
