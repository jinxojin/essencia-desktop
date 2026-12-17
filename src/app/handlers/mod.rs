//! Layer 1 — pure app message dispatch split by domain handler.

use super::*;

mod ai;
mod backup;
mod captures;
mod hotkeys;
mod mcp;
mod peer_sync;

/// Pure state transition returning any async [`AppEffect`]s to execute in
/// the shell. Domain payloads are delegated to their focused handler modules.
pub fn update_with_effects(state: &mut AppState, message: AppMessage) -> Vec<AppEffect> {
    let mut effects = Vec::new();
    match message {
        AppMessage::Capture(message) => return captures::update(state, message),
        AppMessage::Ai(message) => return ai::update(state, message),
        AppMessage::PeerSync(message) => return peer_sync::update(state, message),
        AppMessage::Mcp(message) => return mcp::update(state, message),
        AppMessage::Hotkey(message) => return hotkeys::update(state, message),
        AppMessage::Backup(message) => return backup::update(state, message),
        AppMessage::ToggleTheme => {
            state.theme = if state.theme.is_dark() {
                ThemeMode::Light
            } else {
                ThemeMode::dark_tier(state.extra_dark_preferred)
            };
            debug!(theme = ?state.theme, "theme toggled");
            effects.push(AppEffect::StoreSaveTheme { theme: state.theme });
        }
        AppMessage::ToggleExtraDark => {
            state.extra_dark_preferred = !state.extra_dark_preferred;
            if state.theme.is_dark() {
                state.theme = ThemeMode::dark_tier(state.extra_dark_preferred);
                effects.push(AppEffect::StoreSaveTheme { theme: state.theme });
            }
            debug!(
                extra_dark = state.extra_dark_preferred,
                "extra-dark preference toggled"
            );
            effects.push(AppEffect::StoreSaveExtraDark {
                on: state.extra_dark_preferred,
            });
        }
        AppMessage::SelectNav(view) => {
            state.view = view;
            if view == WorkspaceView::Settings {
                state.settings_tab = None;
            }
            debug!(view = ?view, "navigation view selected");
        }
        AppMessage::SelectSettingsTab(tab) => {
            state.settings_tab = tab;
            if tab == Some(SettingsTab::LocalAi) && state.managed_ai.managed_ai_status.is_none() {
                effects.push(AppEffect::Ai(AiEffect::AiRefreshManagedStatus {
                    config: Box::new(state.managed_ai.config.clone()),
                }));
            }
            if tab == Some(SettingsTab::PeerSync)
                && !state.peer_sync.loaded
                && !state.peer_sync.loading
            {
                state.peer_sync.loading = true;
                effects.push(AppEffect::PeerSync(PeerSyncEffect::StoreLoadPeerSyncInfo));
            }
            // Opening Peer Sync wants a listener even before the first pair
            // so a phone can scan the QR code with zero paired devices.
            if tab == Some(SettingsTab::PeerSync) {
                auto_start_lan_listen(state, &mut effects);
            }
            debug!(tab = ?tab, "settings tab selected");
        }
        AppMessage::SearchQueryChanged(query) => {
            // Non-mutating: typing a query never records a pending sync change.
            debug!(query_len = query.chars().count(), "search query changed");
            apply_search_query(state, query, &mut effects);
        }
        AppMessage::SearchByTag(tag) => {
            // Tag-chip click: open the overlay when closed, then prefill the
            // query. Opening mirrors the `ToggleSearch` open branch.
            debug!(tag_len = tag.chars().count(), "search opened by tag chip");
            if !state.search_overlay.search_open {
                state.search_overlay.search_open = true;
                state.quick_capture_open = false;
                // Same auto-hide rule as ToggleSearch: the peeking floating
                // sidebar never overlaps a freshly opened modal.
                if state.sidebar_mode == SidebarMode::Overlay {
                    state.sidebar_mode = SidebarMode::Hidden;
                }
            }
            apply_search_query(state, tag, &mut effects);
        }
        AppMessage::ToggleForYouBucket(bucket) => {
            // Mobile pill semantics: tapping the selected pill again clears
            // the filter back to the full partitioned home.
            state.for_you_bucket = if state.for_you_bucket == Some(bucket) {
                None
            } else {
                Some(bucket)
            };
            debug!(bucket = ?bucket, filtered = ?state.for_you_bucket, "for-you filter pill toggled");
        }
        AppMessage::ToggleSearch => {
            if state.search_overlay.search_open {
                // Closing Search always resets it to the clean idle state.
                close_search(state);
            } else {
                state.search_overlay.search_open = true;
                state.quick_capture_open = false;
                // Same auto-hide rule as Quick Capture: the peeking floating
                // sidebar never overlaps a freshly opened modal.
                if state.sidebar_mode == SidebarMode::Overlay {
                    state.sidebar_mode = SidebarMode::Hidden;
                }
                state.search_overlay.search_selected_index = 0;
            }
        }
        AppMessage::CloseOverlay => {
            if state.hotkey_rebind.rebinding_global_hotkey.take().is_some() {
                // Global rebind capture shares the top Esc tier with in-app
                // rebind: Esc cancels it before touching any overlay.
                state.hotkey_rebind.global_hotkey_rebind_feedback = None;
                return effects;
            }
            if state.hotkey_rebind.rebinding_hotkey.take().is_some() {
                // Esc cancels rebind capture before it touches any overlay
                // tier, so a stray Esc never closes Settings behind the row.
                state.hotkey_rebind.hotkey_rebind_feedback = None;
                return effects;
            }
            state.search_overlay.search_selected_index = 0;
            state.quick_capture_field = QuickCaptureField::Title;
            if state.context_menu.is_some() {
                // Top Esc tier: a right-click context menu floats above every
                // other overlay, so the first Esc closes only the menu.
                state.context_menu = None;
            } else if state.image_lightbox.is_some() {
                // Second Esc tier: the image lightbox floats above every
                // remaining overlay, so Esc closes only the lightbox.
                state.image_lightbox = None;
            } else if state.inline_edit.editing_capture_id.is_some() {
                // Third Esc tier: inline capture editing is an in-place
                // overlay above the modal/sidebar tiers — Esc discards the
                // drafts without touching anything else.
                cancel_inline_edit(state);
            } else if state.quick_capture_open || state.search_overlay.search_open {
                // Fourth Esc tier: dismiss whichever modal is open, leaving
                // the sidebar layout and inspector selection untouched.
                state.quick_capture_open = false;
                if state.search_overlay.search_open {
                    close_search(state);
                }
            } else if state.sidebar_mode == SidebarMode::Overlay {
                // Fifth Esc tier: no modal or inline edit is open, so
                // collapse the floating sidebar overlay back to the hidden
                // edge strip.
                state.sidebar_mode = SidebarMode::Hidden;
            } else {
                // Sixth Esc tier: neither modal, inline edit, nor sidebar
                // overlay is open, so dismiss the detail inspector instead.
                if state.audio_playback.is_active() {
                    state.audio_playback.clear();
                    effects.push(AppEffect::Capture(CaptureEffect::MediaAudioStop));
                }
                state.selected_capture = None;
            }
        }
        AppMessage::HideSidebar => {
            state.sidebar_mode = SidebarMode::Hidden;
            debug!("sidebar collapsed to hidden");
            effects.push(AppEffect::StoreSaveSidebarMode {
                mode: SidebarMode::Hidden,
            });
        }
        AppMessage::OpenSidebarOverlay => {
            // Hover-revealed peek: presentation-only, never persisted.
            state.sidebar_mode = SidebarMode::Overlay;
            debug!("sidebar raised as overlay");
        }
        AppMessage::PinSidebar => {
            state.sidebar_mode = SidebarMode::Docked;
            debug!("sidebar pinned back to docked");
            effects.push(AppEffect::StoreSaveSidebarMode {
                mode: SidebarMode::Docked,
            });
        }
        AppMessage::ToggleSidebar => {
            state.sidebar_mode = match state.sidebar_mode {
                SidebarMode::Docked => SidebarMode::Hidden,
                SidebarMode::Hidden | SidebarMode::Overlay => SidebarMode::Docked,
            };
            debug!(sidebar_mode = ?state.sidebar_mode, "sidebar dock/undock toggled");
            effects.push(AppEffect::StoreSaveSidebarMode {
                mode: state.sidebar_mode,
            });
        }
        AppMessage::ToggleReducedMotion => {
            state.reduced_motion = !state.reduced_motion;
            debug!(
                reduced_motion = state.reduced_motion,
                "reduced-motion toggled"
            );
            effects.push(AppEffect::StoreSaveReducedMotion {
                on: state.reduced_motion,
            });
        }
        AppMessage::SearchMoveSelection(delta) => {
            // Keyboard navigation is pure presentation state: it never
            // records a pending sync change.
            if !state.search_overlay.search_open {
                return effects;
            }
            let query = state.search_overlay.search_query.trim().to_owned();
            if query.is_empty() {
                return effects;
            }
            let total = search_captures(state, &query).len() + search_tasks(state, &query).len();
            if total == 0 {
                state.search_overlay.search_selected_index = 0;
                return effects;
            }
            let current = state.search_overlay.search_selected_index.min(total - 1);
            let moved = (current as i32 + delta).clamp(0, total as i32 - 1);
            state.search_overlay.search_selected_index = moved as usize;
            debug!(
                index = state.search_overlay.search_selected_index,
                total, "search selection moved"
            );
        }
        AppMessage::SearchActivateSelected => {
            // Enter inside the Search overlay: resolve the highlighted row
            // against the live result lists, then delegate to the existing
            // transitions (capture open / task toggle).
            if !state.search_overlay.search_open {
                return effects;
            }
            let query = state.search_overlay.search_query.trim().to_owned();
            if query.is_empty() {
                return effects;
            }
            let activation = {
                let captures = search_captures(state, &query);
                let capture_count = captures.len();
                let total = capture_count + search_tasks(state, &query).len();
                if state.search_overlay.search_selected_index >= total {
                    None
                } else if state.search_overlay.search_selected_index < capture_count {
                    Some(AppMessage::OpenSearchResult(
                        captures[state.search_overlay.search_selected_index]
                            .id
                            .clone(),
                    ))
                } else {
                    let tasks = search_tasks(state, &query);
                    Some(AppMessage::Capture(CaptureMessage::ToggleTaskComplete(
                        tasks[state.search_overlay.search_selected_index - capture_count]
                            .id
                            .clone(),
                    )))
                }
            };
            match activation {
                Some(message) => {
                    // Activating a row always closes Search and resets it.
                    close_search(state);
                    effects.extend(update_with_effects(state, message));
                }
                None => {
                    state.search_overlay.search_selected_index = 0;
                }
            }
        }
        AppMessage::OpenSearchResult(id) => {
            // Materialise a remote hit into the library BEFORE the reset
            // below clears Search's cached hits.
            let remote_hit = if state.captures.iter().any(|c| c.id == id) {
                None
            } else {
                state
                    .search_overlay
                    .mcp_search_captures
                    .as_ref()
                    .and_then(|list| list.iter().find(|c| c.id == id))
                    .cloned()
            };
            close_search(state);
            if let Some(hit) = remote_hit {
                state.captures.insert(0, hit);
            }
            if state.captures.iter().any(|c| c.id == id) {
                if matches!(state.view, WorkspaceView::Settings | WorkspaceView::Search) {
                    state.view = WorkspaceView::Library;
                }
                effects.extend(update_with_effects(
                    state,
                    AppMessage::Capture(CaptureMessage::SelectCapture(id)),
                ));
            }
        }
        AppMessage::SetTaskRemindersEnabled(on) => {
            state.task_reminders_enabled = on;
            debug!(task_reminders_enabled = on, "task due reminders toggled");
            effects.push(AppEffect::StoreSaveTaskReminders { on });
        }
        AppMessage::TaskReminderTick => {
            // Inert while the toggle is off (the shell only subscribes to
            // the timer while enabled; a racing tick still must never fire).
            let fired = fire_task_reminders(state, now_local());
            if fired.is_empty() {
                return effects;
            }
            show_info_toast(state, task_reminders_toast_text(&fired));
            for reminder in &fired {
                effects.push(AppEffect::NotifyTaskDue {
                    title: reminder.title.clone(),
                    due_label: reminder.due_label.clone(),
                });
            }
            debug!(fired = fired.len(), "task due reminders announced");
        }
        AppMessage::CursorMoved { x, y } => {
            state.cursor_position = (x, y);
        }
        AppMessage::OpenContextMenu(target) => {
            if !context_menu_target_present(state, &target) {
                return effects;
            }
            state.context_menu = Some(ContextMenuState {
                target,
                anchor: state.cursor_position,
                share_expanded: false,
            });
            debug!("context menu opened");
        }
        AppMessage::ToggleContextShareSubmenu => {
            if let Some(menu) = state.context_menu.as_mut() {
                menu.share_expanded = !menu.share_expanded;
            }
        }
        AppMessage::CloseContextMenu => {
            state.context_menu = None;
        }
        AppMessage::SimulateLoading => {
            state.load_state = ViewLoadState::Loading;
            debug!("view load state simulated: loading");
        }
        AppMessage::SimulateError(message) => {
            state.load_state = ViewLoadState::Error(message);
            debug!("view load state simulated: error");
        }
        AppMessage::SimulateEmpty => {
            state.load_state = ViewLoadState::Empty;
            debug!("view load state simulated: empty");
        }
        AppMessage::DismissError => {
            state.load_state = ViewLoadState::Ready;
            debug!("view error dismissed");
        }
        AppMessage::ResetMockData => {
            let store_backed = state.store_backed;
            state.service.reset();
            state.captures = state
                .service
                .captures()
                .into_iter()
                .map(Capture::from)
                .collect();
            state.selected_capture = None;
            state.tasks = state
                .service
                .tasks()
                .into_iter()
                .map(SpaceTask::from)
                .collect();
            state.events = state
                .service
                .events()
                .into_iter()
                .map(SpaceEvent::from)
                .collect();
            state.collections = state
                .service
                .collections()
                .into_iter()
                .map(Collection::from)
                .collect();
            state.clipboard_preview = if store_backed {
                // The store reload triggered by StoreResetSampleData supplies
                // the real clipboard state; never show the mock banner in
                // store-backed mode.
                None
            } else {
                Some(ClipboardPreview::from(state.service.clipboard_preview()))
            };
            state.clipboard_handled_text = None;
            state.clipboard_probe_seq = 0;
            state.quick_capture = QuickCaptureDraft::default();
            state.quick_capture_field = QuickCaptureField::Title;
            close_search(state);
            state.library_filter = None;
            state.quick_capture_open = false;
            if !store_backed {
                // Sample mode resets to pristine defaults. Store-backed mode
                // only restores workspace rows: the user's persisted prefs
                // (sidebar mode, motion, db location) survive the reset.
                state.sidebar_mode = SidebarMode::Docked;
                state.reduced_motion = false;
                state.clipboard_suggest_enabled = true;
                state.task_reminders_enabled = false;
                state.task_reminders_fired.clear();
                state.db_location = String::new();
            }
            state.selected_collection = None;
            state.collection_draft = String::new();
            state.sync_status = SyncStatus::from(state.service.sync_status());
            state.pending_changes.clear();
            state.load_state = ViewLoadState::Ready;
            state.mcp_auth = McpAuthState::Disconnected;
            state.mcp_callback_draft.clear();
            state.mcp_error = None;
            state.capture_details.clear();
            state.search_overlay.search_seq = 0;
            state.search_overlay.mcp_search_captures = None;
            state.search_overlay.mcp_search_tasks = None;
            state.persistence_error = None;
            state.search_overlay.local_search_capture_ids = None;
            state.search_overlay.local_search_task_ids = None;
            state.trashed_captures.clear();
            state.confirming_empty_trash = false;
            cancel_inline_edit(state);
            state.context_menu = None;
            state.toast = None;
            effects.push(AppEffect::StoreResetSampleData);
            debug!("synthetic sample data reset");
        }
        AppMessage::WorkspaceLoaded(result) => match result {
            Ok(data) => {
                if state.sync_status.connected {
                    // MCP priority: live connected captures/tasks are never
                    // overwritten by local store rows.
                    state.load_state = ViewLoadState::Ready;
                    state.persistence_error = None;
                    return effects;
                }
                let data = *data;
                state.captures = data.captures;
                state.tasks = data.tasks;
                state.events = data.events;
                state.collections = data.collections;
                state.trashed_captures = data.trashed_captures;
                state.clipboard_preview = data.clipboard_preview;
                state.theme = data.theme;
                state.extra_dark_preferred = data.extra_dark_preferred;
                state.sidebar_mode = data.sidebar_mode;
                state.reduced_motion = data.reduced_motion;
                state.clipboard_suggest_enabled = data.clipboard_suggest_enabled;
                state.task_reminders_enabled = data.task_reminders_enabled;
                state.hotkey_bindings = data.hotkeys;
                state.global_hotkey_bindings = data.global_hotkeys;
                state.managed_ai.ai_config = data.ai_config;
                state.managed_ai.config = data.managed_ai;
                refresh_custom_gguf_kinds(state);
                state.db_location = data.db_location;
                state.store_backed = true;
                // Honest status: the SQLite workspace is live, MCP is not.
                state.status = store_status(&state.db_location);
                if let Some(selected) = state.selected_capture.as_deref()
                    && !state.captures.iter().any(|c| c.id == selected)
                {
                    state.selected_capture = None;
                }
                state.selected_collection = state
                    .selected_collection
                    .take()
                    .filter(|cid| state.collections.iter().any(|c| &c.id == cid));
                if state.trashed_captures.is_empty() {
                    state.confirming_empty_trash = false;
                }
                if let Some(editing) = state.inline_edit.editing_capture_id.clone()
                    && !state.captures.iter().any(|c| c.id == editing)
                {
                    cancel_inline_edit(state);
                }
                if let Some(menu) = state.context_menu.clone()
                    && !context_menu_target_present(state, &menu.target)
                {
                    state.context_menu = None;
                }
                state.load_state = ViewLoadState::Ready;
                // Boot-time peer-sync probe (once): with >= 1 paired
                // device the LAN listener auto-starts on the info reply.
                if !state.peer_sync.loaded && !state.peer_sync.loading {
                    state.peer_sync.loading = true;
                    effects.push(AppEffect::PeerSync(PeerSyncEffect::StoreLoadPeerSyncInfo));
                }
                // persistence_error deliberately survives a successful reload:
                // the banner stays visible until DismissPersistenceError.
                debug!("local workspace loaded from store");
            }
            Err(err) => {
                state.persistence_error = Some(err);
            }
        },
        AppMessage::SearchResultsReady { seq, query, result } => {
            // Drop stale replies: only the current query's hits may reorder.
            if seq != state.search_overlay.search_seq
                || query != state.search_overlay.search_query.trim()
            {
                return effects;
            }
            match result {
                Ok(hits) => {
                    state.search_overlay.local_search_capture_ids = Some(hits.capture_ids);
                    state.search_overlay.local_search_task_ids = Some(hits.task_ids);
                }
                Err(err) => {
                    state.persistence_error = Some(err);
                }
            }
        }
        AppMessage::PersistenceFailed(err) => {
            state.persistence_error = Some(err);
            debug!("local persistence error recorded");
            // Re-sync in-memory state from the store so the UI never keeps
            // optimistic rows that failed to persist; the banner remains
            // visible until explicitly dismissed.
            effects.push(AppEffect::StoreReloadWorkspace);
        }
        AppMessage::DismissPersistenceError => {
            state.persistence_error = None;
        }
        AppMessage::ClearWorkspace => {
            if state.sync_status.connected {
                state.mcp_error = Some(
                    "Cannot clear the local workspace while Essential MCP is connected.".to_owned(),
                );
                return effects;
            }
            state.captures.clear();
            state.tasks.clear();
            state.events.clear();
            state.collections.clear();
            state.selected_capture = None;
            state.selected_collection = None;
            state.search_overlay.local_search_capture_ids = None;
            state.search_overlay.local_search_task_ids = None;
            record_change(
                state,
                "workspace-clear",
                "Cleared the local workspace".to_owned(),
            );
            effects.push(AppEffect::StoreClearWorkspace);
            debug!("local workspace cleared");
        }
        AppMessage::CopyToClipboard(_) => {}
        AppMessage::DismissToast => {
            state.toast = None;
        }
        AppMessage::ToastExpire(id) => {
            // Only the live info toast expires: a stale id (the toast was
            // replaced or dismissed meanwhile) is dropped, and a pinned
            // error toast ignores expiry until explicitly dismissed.
            if state
                .toast
                .as_ref()
                .is_some_and(|toast| toast.id == id && !toast.is_pinned())
            {
                state.toast = None;
            }
        }
    }
    effects
}
