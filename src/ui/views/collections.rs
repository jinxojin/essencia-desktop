//! Collections destination (Task 4D; split out of `secondary` in Task 4I-2):
//! create a collection, pick one, browse its members. All styling is
//! delegated to Layer 2 primitives and `styles::*` — no inline style closures.

use crate::app::{self, AppMessage, AppState, CaptureMessage, ContextMenuTarget};
use crate::ui::components::controls::{ButtonVariant, action_button, icon_button, labeled_input};
use crate::ui::components::feedback::empty_state;
use crate::ui::components::surfaces::{divider_subtle, surface_panel};
use crate::ui::theme::fonts::{MONO_FONT, UI_FONT, UI_FONT_SEMIBOLD};
use crate::ui::theme::{parse_hex, spacing, tokens_for, typography};
use iced::widget::{Column, Row, column, container, mouse_area, text};
use iced::{Alignment, Element, Length};

use super::{capture_card, list_row_button, owned_row, scroll_body, section_label};

/// Collection deletion is a local-store operation: hidden while Essential MCP
/// is connected, where the app layer rejects `AppMessage::DeleteCollection`.
fn allows_collection_delete(state: &AppState) -> bool {
    !state.sync_status.connected
}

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

/// Collections: create a collection, pick one, browse its members.
pub fn collections(state: &AppState) -> Element<'_, AppMessage> {
    let mode = state.theme;
    let tokens = tokens_for(mode);
    let can_delete_collections = allows_collection_delete(state);

    let controls = Row::with_children(vec![
        container(labeled_input(
            mode,
            "NEW COLLECTION",
            "Collection name",
            &state.collection_draft,
            |draft| AppMessage::Capture(CaptureMessage::CollectionDraftChanged(draft)),
            None,
            false,
        ))
        .width(Length::Fill)
        .into(),
        action_button(
            mode,
            ButtonVariant::Primary,
            "Create",
            Some(AppMessage::Capture(CaptureMessage::SubmitCollectionDraft)),
        )
        .padding([spacing::SMD, spacing::MLG])
        .into(),
    ])
    .align_y(Alignment::End)
    .spacing(spacing::MD);

    let mut list_children: Vec<Element<AppMessage>> = vec![section_label(mode, "COLLECTIONS")];
    if state.collections.is_empty() {
        list_children.push(empty_state(
            mode,
            "No collections yet",
            "Name one above to group related captures into a theme.",
        ));
    } else {
        list_children.extend(
            state
                .collections
                .iter()
                .enumerate()
                .map(|(index, collection)| {
                    let selected =
                        state.selected_collection.as_deref() == Some(collection.id.as_str());
                    // Smart membership is evaluated live from the rule, so the
                    // count tracks the current library rather than a frozen set.
                    let member_count = app::captures_in_collection(state, &collection.id).len();
                    let row = list_row_button(
                        mode,
                        selected,
                        Row::with_children(vec![
                            text(collection.name.clone())
                                .font(UI_FONT_SEMIBOLD)
                                .size(typography::BODY)
                                .color(parse_hex(tokens.text_display))
                                .width(Length::Fill)
                                .into(),
                            text(format!(
                                "{} capture{}",
                                member_count,
                                if member_count == 1 { "" } else { "s" }
                            ))
                            .font(MONO_FONT)
                            .size(typography::CAPTION)
                            .color(parse_hex(tokens.text_muted))
                            .into(),
                        ])
                        .align_y(Alignment::Center)
                        .spacing(spacing::MD),
                        Some(AppMessage::Capture(CaptureMessage::SelectCollection(Some(
                            collection.id.clone(),
                        )))),
                    );
                    let row = if collection.smart {
                        owned_row(vec![
                            row,
                            text(format!(
                                "rule '{}' · read-only",
                                collection.rule.as_deref().unwrap_or("auto")
                            ))
                            .font(UI_FONT)
                            .size(typography::CAPTION)
                            .color(parse_hex(tokens.text_muted))
                            .into(),
                        ])
                        .align_y(Alignment::Center)
                        .spacing(spacing::SM)
                    } else if can_delete_collections {
                        owned_row(vec![
                            row,
                            icon_button(
                                mode,
                                ButtonVariant::Ghost,
                                "×",
                                "Delete collection",
                                Some(AppMessage::Capture(CaptureMessage::DeleteCollection(
                                    collection.id.clone(),
                                ))),
                            ),
                        ])
                        .align_y(Alignment::Center)
                        .spacing(spacing::SM)
                    } else {
                        owned_row(vec![row])
                    };
                    let row = wrap_collection_right_press(row.into(), collection.id.clone());
                    if index > 0 {
                        column![divider_subtle(mode), row]
                            .spacing(spacing::XS)
                            .into()
                    } else {
                        row
                    }
                }),
        );
    }
    let list = Column::with_children(list_children).spacing(spacing::XS);

    let members: Element<'static, AppMessage> = match &state.selected_collection {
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
                column_children.push(empty_state(
                    mode,
                    "Empty collection",
                    if smart {
                        "Captures matching the rule appear here automatically."
                    } else {
                        "Toggle membership from a capture's inspector."
                    },
                ));
            } else {
                column_children.extend(members.iter().map(|capture| {
                    capture_card(
                        mode,
                        capture,
                        state.selected_capture.as_deref() == Some(capture.id.as_str()),
                    )
                }));
            }
            surface_panel(
                mode,
                Column::with_children(column_children).spacing(spacing::SM),
            )
            .width(Length::Fill)
            .into()
        }
        None => surface_panel(
            mode,
            column![
                section_label(mode, "IN THIS COLLECTION"),
                text("Select a collection to see its captures.")
                    .font(UI_FONT)
                    .size(typography::SMALL)
                    .color(parse_hex(tokens.text_muted)),
            ]
            .spacing(spacing::SM),
        )
        .width(Length::Fill)
        .into(),
    };

    scroll_body(
        column![
            controls,
            surface_panel(mode, list),
            divider_subtle(mode),
            members
        ]
        .spacing(spacing::MD),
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
        assert!(allows_collection_delete(&state));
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
            AppMessage::Capture(CaptureMessage::DeleteCollection(manual_id.clone())),
        );
        assert!(
            !state.collections.iter().any(|c| c.id == manual_id),
            "manual collection delete dispatch removes it"
        );
        let _element: Element<'_, AppMessage> = collections(&state);

        // Connected MCP: the delete affordance is hidden, view still renders.
        let mut connected = boot_with_theme(ThemeMode::Dark);
        connected.sync_status.connected = true;
        assert!(!allows_collection_delete(&connected));
        let _element: Element<'_, AppMessage> = collections(&connected);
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
    }
}
