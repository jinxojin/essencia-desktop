//! Collections destination (Task 4D; split out of `secondary` in Task 4I-2):
//! create a collection, pick one, browse its members. All styling is
//! delegated to Layer 2 primitives and `styles::*` — no inline style closures.

use crate::app::{self, AppMessage, AppState};
use crate::ui::components::controls::{ButtonVariant, action_button, labeled_input};
use crate::ui::components::feedback::empty_state;
use crate::ui::components::surfaces::{divider_subtle, surface_panel};
use crate::ui::theme::fonts::{MONO_FONT, UI_FONT, UI_FONT_SEMIBOLD};
use crate::ui::theme::{parse_hex, spacing, tokens_for, typography};
use iced::widget::{Column, Row, column, container, text};
use iced::{Alignment, Element, Length};

use super::{capture_card, list_row_button, scroll_body, section_label};

/// Collections: create a collection, pick one, browse its members.
pub fn collections(state: &AppState) -> Element<'_, AppMessage> {
    let mode = state.theme;
    let tokens = tokens_for(mode);

    let controls = Row::with_children(vec![
        container(labeled_input(
            mode,
            "NEW COLLECTION",
            "Collection name",
            &state.collection_draft,
            AppMessage::CollectionDraftChanged,
            None,
            false,
        ))
        .width(Length::Fill)
        .into(),
        action_button(
            mode,
            ButtonVariant::Primary,
            "Create",
            Some(AppMessage::SubmitCollectionDraft),
        )
        .into(),
    ])
    .align_y(Alignment::End)
    .spacing(spacing::MD);

    let list = Column::with_children(
        std::iter::once(section_label(mode, "COLLECTIONS"))
            .chain(
                state
                    .collections
                    .iter()
                    .enumerate()
                    .map(|(index, collection)| {
                        let selected =
                            state.selected_collection.as_deref() == Some(collection.id.as_str());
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
                                    "{} capture{}{}",
                                    collection.capture_ids.len(),
                                    if collection.capture_ids.len() == 1 {
                                        ""
                                    } else {
                                        "s"
                                    },
                                    if collection.smart {
                                        " · smart rule"
                                    } else {
                                        ""
                                    }
                                ))
                                .font(MONO_FONT)
                                .size(typography::CAPTION)
                                .color(parse_hex(tokens.text_muted))
                                .into(),
                            ])
                            .align_y(Alignment::Center)
                            .spacing(spacing::MD),
                            Some(AppMessage::SelectCollection(Some(collection.id.clone()))),
                        );
                        if index > 0 {
                            column![divider_subtle(mode), row]
                                .spacing(spacing::XS)
                                .into()
                        } else {
                            row
                        }
                    }),
            )
            .collect::<Vec<Element<AppMessage>>>(),
    )
    .spacing(spacing::XS);

    let members: Element<'static, AppMessage> = match &state.selected_collection {
        Some(id) => {
            let members = app::captures_in_collection(state, id);
            let mut column_children: Vec<Element<'static, AppMessage>> =
                vec![section_label(mode, "IN THIS COLLECTION")];
            if members.is_empty() {
                column_children.push(empty_state(
                    mode,
                    "Empty collection",
                    "Toggle membership from a capture's inspector.",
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
            update(&mut selected, AppMessage::SelectCollection(Some(col_id)));
            update(
                &mut selected,
                AppMessage::CollectionDraftChanged("Roadmap".to_owned()),
            );
            update(&mut selected, AppMessage::SubmitCollectionDraft);
            let _ = collections(&selected);
        }
    }
}
