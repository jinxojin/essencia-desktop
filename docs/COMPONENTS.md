# COMPONENTS.md — Essencia component library

Specs for the implemented library in `src/ui/components` (Iced 0.14, native
widgets) and the shared view helpers in `src/ui/views/mod.rs`. All tokens
come from `design/TOKENS.toml` / `src/ui/theme/mod.rs`; all components
implement the shared state machine (idle / running / needs_input / done /
error — see DESIGN_SYSTEM.md §7).

Build-from-helpers rule (DESIGN_SYSTEM.md §0.5): controls are constructed
with `components::controls::{action_button, icon_button, chip,
clickable_chip, ...}` and `styles::*` / `surface_panel` /
`surface_raised_panel`. **Never** hand-roll `iced::widget::button` with a
custom style closure or `container(...).style(|theme, ...| ...)` in a view —
add the style to `src/ui/theme/styles.rs` and reuse it.

Common rules: control height >=32px, radius `small`=6 on controls, `pill`
on chips/switches, hover = opacity 0.8 or surface_raised, focus via 2px
`focus_ring`, gaps/padding from `spacing::*` tokens only (4px grid, no raw
2px literals), transitions `motion::MICRO_MS`. No shadows, gradients, or
glassmorphism anywhere.

## Button

Five variants, one geometry (radius 6, padding y=sm/x=mlg, label body 14
`UI_FONT_SEMIBOLD`). Always construct via `action_button(mode, variant,
label, on_press)`; `None` press renders disabled.

| Variant | Look | Use | Don't use for |
|---|---|---|---|
| **Primary** | monochrome inversion: fill `text_primary`, label `background` | routine affirmative actions: save, create, edit, export, close-a-form | anything that would put two strong fills in one region |
| **Execute** | Essential Yellow fill `essential_yellow`, label `essential_yellow_ink` | **max 1 per screen/modal/region** — the single primary capture / AI-proceed / forward action ("Capture", "Process with AI", "Download model") | routine saves, creates, downloads of non-AI artifacts, settings apply, modal cancel paths |
| **Secondary** | outlined: transparent surface, 1px `divider_strong`, `text_primary` label; hover → surface_raised | alternates paired with Primary/Execute, low-commitment actions | competing with the region's Execute fill |
| **Ghost** | no border/fill, `text_secondary` label; hover → opacity 0.8 | close/dismiss (×), cancel, row affordances, copy | affirmative primary actions |
| **Destructive** | the only red button: `error` label on outlined form | irreversible actions, confirmation required | routine delete of recoverable items (use Ghost + confirm row), decoration |

DO: `action_button(mode, ButtonVariant::Primary, "Save", …)` for a settings
save; exactly one `ButtonVariant::Execute` per screen ("Process with AI").
DON'T: `ButtonVariant::Execute` on every primary button; two yellow fills
side by side; red for anything but destruction/error. States: running =
spinner + label swap, disabled = opacity 0.5 + no hover, done/error follow
the state machine.

## IconButton

Square 32px via `icon_button(mode, variant, glyph, tooltip, on_press)`,
ghost by default, radius 6 (pill for circular close/record). Icon 16–18px
stroke 1.5; always ships with tooltip text + accessible name. Hover =
opacity 0.8 or surface_raised square.

## TextInput

Height 32 (multiline: min 3 lines, grow), background `surface` (insets:
`surface_raised`), 1px `divider_strong` border, radius 6, body 14; label
above in caption 11 `text_secondary`; helper/error line below (error uses
`error`). Focus: 2px `focus_ring` outset. Monospace (Geist Mono) for IDs,
paths, amounts. Paste-safe; Enter submits only when the form declares it.

## Chip / TagChip / FilterTag

Height 24, radius pill, padding x=md, label small 13 `UI_FONT_SEMIBOLD`.
Built with `chip()` (non-interactive) / `clickable_chip()` (pressable).
Default: hairline `divider_subtle` outline, `text_secondary`. Selected:
monochrome inversion (fill `text_primary`, label `background`). Removable
chips show an icon-button ×. Filter chips toggle immediately (micro
motion); **never red**. Tag chips in the Inspector render `#tag` and click
through to Spotlight Search prefilled with the tag; empty tag lists render
nothing, not an empty panel. The Library kind-filter is a **horizontal
scrollable pill strip**: the chip `Row` rides inside
`scrollable(...).direction(Horizontal)` so pills stay single-line and never
wrap or clip when the Inspector narrows the viewport. The strip holds filter
pills only (`Note`, `Voice`, `Image`, `Web`, `Tape`); the `New tape` action
lives in the trailing slot of the Library header bar.

## ToggleSwitch

Track 36×20 radius pill, 1px `divider_strong` hairline; off = surface,
on = inverted fill `text_primary` with knob `background`. 150ms knob slide.
State also encoded by position + adjacent label ("On/Off" text where the
row allows); never color-only.

## Divider

1px hairline. `divider_subtle` for routine separation inside panels;
`divider_strong` for section boundaries and against hover tiers. Full-width
in lists, inset 16px in sidebar rows. No 2px rules, no colored rules.

## SurfacePanel / Card

Background `surface` (`surface_panel`), 1px `divider_subtle` hairline,
radius `medium`=20, padding md=16; header row caption/small +
body. Insets use `surface_raised` (`surface_raised_panel`), not shadows.
Interactive cards: hover → surface_raised + cursor pointer; selected →
inversion of the header row only.

## StatusIndicator

Dot 8px + label (small 13). Shape+label first: spinner glyph (running),
check (done), alert triangle (error), question/caret (needs_input); color
second (success/warning/error/secondary). Used in headers, list rows,
provider chips.

## SegmentedBar

Horizontal meter on `surface_raised` track, hairline outline, segments in
`text_primary` (fill) with `text_secondary` remainder; optional caption %
in Geist Mono. No gradients; segment boundaries via 1px gaps. For tokens,
latency budgets, progress. The model-download bar is the one
Essential-Yellow exception: token-styled track + fill via `FillPortion`,
zero inline styles (`styles::download_progress_*_style`).

## MetricDisplay

Geist Mono, digits at xl=28 or lg=22, label caption 11 `text_muted`
(uppercase optional). Leading zeros/units muted; change flash uses
`success`/`warning` text once, not a fill. Doto only when the metric is a
hero number at >=28px on a screen with display usage — never at 18–22px
(DESIGN_SYSTEM §0.2).

## SidebarNavItem

Row 32–36px, indent md=16, icon 16 + label body 14. Idle `text_secondary`;
hover opacity 0.8 / surface_raised; **selected = monochrome inversion or
2px left rule `text_primary`** (chosen per layout, never red); keyboard
focus ring; section headers caption `text_muted`.

## DataRow / Task & Schedule Rows

Unified typography and padding for For You, Library, and Inspector rows —
one shared composition, no per-view drift:

- Height 32–40px, two-line max, slot gaps `sm=8`, click target = whole row,
  hover → surface_raised, hairline `divider_subtle` between rows.
- **Title: `UI_FONT` body 14 `text_primary`** (`UI_FONT_SEMIBOLD` allowed
  for the emphasized title variant only).
- **Metadata (time, due, source, IDs): `MONO_FONT` caption 11
  `text_muted`**, right-aligned in a fixed slot that is a multiple of 4px
  (or `FillPortion`); overdue due text may use `warning`/`error` text.
- Trailing slots reserved for StatusIndicator / InlineStatusBadge /
  IconButton (Ghost ×). Virtualize long lists.

Do not mix `UI_FONT small semibold` times in one view with `MONO caption`
times in another; pick the spec above and share the row helper.

## EmptyState

Full-width (`Length::Fill`) container with `align_x(Center)` and balanced
token padding — vertical `spacing::LG` (24), horizontal `spacing::MD` (16).
Inside: centered column (`spacing::SM`) with dot-matrix glyph (allowed
here), title `UI_FONT_SEMIBOLD` md 18 `text_secondary`, and one editorial
hint line (Newsreader, body 14, `text_muted`). Max one matrix per screen;
copy explains what fills the state, not what failed. Views never left-align
or re-wrap EmptyState in a narrow column — the shared primitive's centered
geometry applies everywhere it renders (For You, Library, Collections,
Trash, Search).

## LoadingState

Inline: spinner (Geist Mono bracket glyph or arc) + "Working…" small
`text_secondary`. Initial paint: skeleton rows on surface_raised, no
shimmer gradients. Blocks repeat-trigger (state machine `running`).
Dev load-state preview panels are showcase-only (examples/design_showcase.rs),
never in production views.

## ErrorBanner / CopyableErrorBanner

Panel (`error_banner_style`): surface_raised background, 1px `error`
hairline left border only, alert icon + message body 14 + optional retry
ghost button. Shown inline in the failing region; auto-dismiss never hides
an unresolved error (dismiss acknowledges; banner reappears on next
failure). **CopyableErrorBanner** (`copyable_error_banner`) is the standard
production banner: same panel, message `UI_FONT_SEMIBOLD` body, plus a
compact Ghost "Copy" button (caption, padding xs/sm) sending
`AppMessage::CopyToClipboard`. View error states use the copyable variant;
plain `error_banner` stays for callers/tests without the copy affordance.

## InlineStatusBadge

Small 11 caption chip, radius pill, hairline outline, semantic text color +
shape glyph (✓ / ● / !). Attached to rows and headers to show state without
toast spam. Persistent, region-scoped state stays inline; one-off confirmations
and failures use the single global toast below.

## GlobalToast (floating toast)

`views::toast_overlay(state, toast)` renders `AppState::toast` — the one
global transient slot (`ToastState`) — pinned bottom-right above every tab,
modal, and lightbox (`stack![page, toast_overlay]` in `views::mod`). Anatomy:
`TOAST_WIDTH` (multiple of 4) panel at radius `medium`=20 on `surface` with a
1px hairline, message `UI_FONT` body 14 with `width(Length::Fill)`, and a
Ghost × dismiss. Error tone adds a `Copy` action (`AppMessage::CopyToClipboard`)
and pins the toast until dismissed (`is_pinned`); info tone expires after
`TOAST_INFO_MS` through the shell's deferred `toast_expire_task`, whose reply
is matched by `ToastState::id` so a stale expiry can never clear a newer
toast. One message, one slot — a new toast replaces the previous one, and
`Esc`/CloseOverlay never clears a pinned error. Task due reminders
(ADR-0010) reuse this same slot for their info toast, so a fired reminder
never adds a second floating surface.

## DrillDownSettings

Mobile-style drill-down settings: one tab per screen from `SettingsTab::ALL`
(Appearance, Local AI, Hotkeys, Tape, Storage, Peer Sync, About) —
never a long scroll of stacked sections. Anatomy: back header
(Ghost back button + tab
name `UI_FONT_SEMIBOLD` md=18), tab rows body 14 semibold with one-line
description small `text_secondary`, selected row surface_raised.
Sub-structure inside a tab uses `section_label` (1–3 plain words, no
hardcoded model names) + `meta_pair` rows — no deeper nesting levels.
Section labels describe the function ("LOCAL AI"), not the current model
identity, which comes from runtime config.

## SvgIcon (bundled stroke glyphs)

`search_icon`, `edit_icon`, and `trash_icon` render the bundled 24x24
monochrome stroke SVGs in `assets/icons/` (search, pencil, trash), embedded
at compile time via `include_bytes!` — zero runtime file I/O, shipped inside
the binary. `styles::svg_icon_style(ink)` re-tints the `currentColor`
strokes to any token ink, so one asset serves Light, Dark, and Extra Dark;
explicit fixed `width`/`height` keep the glyphs from stretching to `Fill`.
They replace the old 2x2 container-dot stacks — vector-sharp at every DPI.

## ClipboardBanner (shared clipboard suggestion)

One shared primitive (`views::clipboard_banner`) rendered once at the shell
level as a floating bottom-center overlay (`clipboard_overlay`) whenever
`state.clipboard_preview` is live (focus-time auto-detect, gated by the
persisted Appearance toggle), never inline inside For You or Library. Anatomy:
`CLIPBOARD DETECTED` section label with the source label right-aligned on
the header row, preview text in MONO capped for display, and
Capture/Dismiss actions — `Capture to library` is `Secondary` because the
sidebar "+ Quick capture" is the shell's single `Execute` fill, so the
banner never adds a second yellow on screen.

## KeycapBadge / KeycapButton (hotkey rows)

`keycap(mode, label)` is the read-only badge: mono caption on `surface`
with a `divider_strong` hairline, radius `SMALL`, no shadow, fixed 164px
slot. `keycap_button` is the interactive twin for click-to-rebind rows:
same slot and typography driven by `ButtonVariant::Secondary`, switching to
`Execute` only while that row is capturing a new combo — and only one row
can capture at a time, so the Execute budget (≤1 per screen) holds.

## HotkeyRow (Settings → Hotkeys)

Six customisable shortcuts (Essential Key tap & hold, Long Voice, Paste
into Quick Capture, Spotlight Search, Sidebar cycle, Open Settings) render
`KeycapButton` + title/detail: the keycap shows the live binding
(`CTRL+SHIFT+R` keycap copy) or `PRESS KEYS...` while rebinding. Clicking a
keycap opens rebind capture; the next Command/Alt combo press saves it
through app-core validation (Ctrl/Cmd-or-Alt required; `Esc` and plain
`Ctrl+1–9` reserved; duplicates rejected with conflict copy in the `error`
token colour), `Esc` cancels, and a Ghost `Reset to defaults` button
restores the bundled table. Bindings persist in the SQLite settings row
`hotkey_bindings`. The dynamic `CTRL+1–N` navigation row and `ESC` row stay
fixed and read-only.

## GlobalShortcutsCard (Settings → Hotkeys, ADR-0007)

The right-hand `GLOBAL SHORTCUTS` card is the interactive three-tier surface
for the OS-level actions (Global Capture / Voice / Search, defaults
`SUPER+ALT+E/R/K` persisting in the `global_hotkey_bindings` settings row):
a `BACKEND` badge (`MONO_FONT` caption) shows the detected runtime
(`NATIVE OS HOTKEYS`, `WAYLAND PORTAL`, `COMPOSITOR CONFIG · NIRI` …); the
three rows use the same `keycap_button` click-to-rebind anatomy as the
in-app rows (`PRESS KEYS...` while capturing — still ≤1 Execute per screen,
so the in-app Reset region keeps its single Ghost affordance and the card
adds at most one Secondary action), with conflict/validation copy in the
`error` token colour and a Ghost `Reset to defaults`. Tier-conditional
affordances: on Wayland portal a Secondary `Configure Global Shortcuts`
button opens the desktop portal dialog; on Compositor IPC the card shows the
live-generated snippet (`global_compositor_snippet`, MONO caption) +
`compact_copy_button`, and on Niri additionally an **opt-in** Secondary
`Apply to ~/.config/niri/config.kdl` button whose result feedback (including
honest "runtime not running" copy) lands in app-core's
`global_hotkey_rebind_feedback`. The card renders zero inline style closures
and no hex literals — everything goes through `styles::*` tokens.

## AudioPlayerBar

Inline voice-memo player (`voice_memo_player`), rendered pinned below the
inspector's action bar for captures with a locally saved, playable WAV —
never fabricated playback. Two-row geometry: Row 1 the full-width seekable
scrub slider (style exclusively `styles::audio_seek_style`, no inline
closures); Row 2 the centered transport (`-10s` / `+10s` ghost buttons
flanking a pack-aware `Play`/`Pause` `UiIcon` glyph button,
`ButtonVariant::Secondary`, tooltip) balanced between a left fill space and
the right-aligned `MONO_FONT` `MM:SS / MM:SS` elapsed/total readout
`text_muted`. State mirrors `AppState::audio_playback` reconciled against
live cpal telemetry; slider drags send `AppMessage::AudioSeek`.

## Tape speaker chips & Your voice (ADR-0011 Slice 3)

Tape captures with diarized segments render a wrapped `Speakers` chip strip
(one `clickable_chip` per unique cluster, `spacing::XS`, sorted by cluster id)
above the collapsible transcript. Tapping a chip opens the inline actions
panel: `styles::input_style` rename draft (`Name for this speaker`), `Save name`
(Primary) and `Save voice` (Secondary, needs local tape audio), a
`Merge with another speaker` row of other-cluster chips, plus honest
`Working…` / `tokens.error` error lines — no modal, zero inline `.style(` closures. The
segment list loads lazily on selection (`StoreLoadTapeSegments`) and every
write re-materializes transcript + FTS5 in one transaction before the strip
refreshes. `Settings > Tape` gains a `Your voice` group above `Saved voices`:
`Enroll from voice notes` (medoid consensus over up to 8 recent non-tape
voice notes, honest enrolled/skipped status line) and `Capture 10 seconds`
(inline recorder panel sharing the quick-capture RMS meter, ≥6 s honest
length check, single-use WAV deleted after extraction). Pass 1.7
(2026-12-30) cleaned `Settings > Tape`: speaker-model download lives in
`Settings > Local AI > Models > Speaker models`; Tape keeps `Identify
speakers` with a compact `Speaker models required` + `Local Models` jump
when nothing resolves, `Default tape type` pills directly in the group, and
stacked full-width `Your voice` actions (`Enroll from voice notes` /
`Record 10s voice sample`; re-enroll / `Record 10s sample again`). Pass 2
(2026-12-31) de-duplicated the page: the single `Local Models` jump stays in
`Speaker separation` and `Your voice` keeps quiet secondary copy
(`Requires speaker models.` / `Install speaker models to re-enroll.`);
`Saved voices` lists non-self profiles only (empty copy `No saved voices
yet.`, or `No other saved voices yet.` when just the self profile exists —
no redundant "You" chip); the `Your voice` self profile gains Rename +
Forget parity headed by `{display name} · {sample count}`, driven by the
shared `speaker_profile_inline_row` inline controls (global
`renaming_speaker_id` / `confirming_delete_speaker_id`).

## Speaker models (Settings → Local AI, Pass 1.7)

`local_models::speaker_models_card` is an expandable row in the `Models` group
(third after Text/Vision and Speech in Built-in mode; standalone `Models`
group in External mode). Built-in option downloads the pinned Pyannote 3.0
segmentation + WeSpeaker ResNet34-LM embedding ONNX pair with progress and
Ghost Cancel; pickers never delete — the Built-in detail line reports
`Ready` / `Not installed`, and Delete lives in `Manage model files`
(`RequestDeleteDiarizationModels` / `ConfirmDeleteDiarizationModels`)
behind an inline confirmation banner.
Custom ONNX option exposes `Segmentation model (.onnx)` and `Embedding
model (.onnx) · 256-dim float32 ONNX (WeSpeaker / ERes2Net)` path fields
with native Browse (`CustomPathFilter::OnnxModel`), honest slot status
(`name · size`, `missing`, `not an .onnx file`, `Built-in (Pyannote 3.0)` /
`Built-in (WeSpeaker)`, `Not set — install built-in or choose .onnx`),
and `Apply custom paths`. Mode and paths persist in SQLite
(`ai_custom_diarization_mode`, `ai_custom_diarization_seg_model`,
`ai_custom_diarization_emb_model`); `resolve_diarization_model_paths`
enforces `.onnx`/non-empty files and falls back per slot to built-in files,
and `integrations/ai/diarization.rs` validates `EMBEDDING_DIM = 256`
(`Custom speaker embedding model must output 256-dim vectors (got N).`).
`Manage model files` (Built-in mode: last row of `Diagnostics & storage`;
External mode: its own `Model files` group) lists the built-in speaker pack
as a `Pyannote 3.0 + WeSpeaker` row (`SPEAKER · <size> · ONNX ·
MIT / Apache-2.0`, delete banner `Delete Pyannote 3.0 + WeSpeaker?`) and
configured custom speaker files with Remove; its total-size label adds
the speaker pack bytes on top of installed presets when the built-in pack is
installed.

## ImageLightboxModal

Top-tier modal stacked above every other overlay
(`image_lightbox_modal`). Scrim + centered card from
`styles::modal_scrim_style` / `styles::modal_card_style` (modal spring
preset); zero inline styles. Header: title `UI_FONT_SEMIBOLD` body 14 (not
Doto) + Ghost × close. Image fills the frame with `ContentFit::Contain`
inside `styles::media_frame_style`; an unresolvable path degrades to the
honest EmptyState, never fabricated pixels. Footer: caption small
`text_secondary` (when present) above filename `MONO_FONT` caption
`text_muted`. Close via scrim click outside the card, ×, or `Esc`
(`AppMessage::CloseImageLightbox` / app-layer `CloseOverlay`).

## TapeRecorderOverlay (Tape Mode)

`views::tape_recorder::meeting_overlay` (the `meeting_overlay` entry point
and the `Meeting*` symbols keep their Phase 1 names until the v0.8.1
identity cleanup; user-facing copy reads **Tape**) floats above the modal
layer while `AppState::meeting.open` (`stack![modal_layer, meeting_overlay]`);
the scrim never closes on backdrop click — an active take ends only via
Save, the confirmed Discard, or the guarded `Esc`/× paths (app layer: past
the 5 s threshold `Esc` ignores the close and the guarded × close arms the
two-step discard confirm instead of dropping the take). Single-line header:
`UI_FONT_SEMIBOLD`
md "Tape" left, the live status right — an 8px `styles::tape_status_dot_style`
dot + mono label, Signal Red (`accent`) strictly while recording, muted for
paused/idle — and the compact Ghost × close. The EssenciaTapeDeck telemetry
card (`components::tape_deck`, mobile `EssenciaTapeDeck` v5 visual-lock
parity, zero new crates) is one per-frame `svg::Handle::from_memory` —
pack-aware 48px twin reels (a strictly 3-primitive Minimal Ring for Classic:
outer circle + one radial stripe + center dot; a 14+3+1 Dot Matrix ring for
Dot Matrix) spinning on state-driven reel inertia
(`MeetingState::step_tape_reels`: 26 RPM supply / 1.12x take-up, 180ms
spin-up / 250ms coast-to-stop), the Essential Yellow cue bridge spanning the
reel inner edges (1.0px resting hairline + 1.35px end pins, decoupled
`MarkerGlowEnvelope` — 50ms cubic attack, 750ms exit with a slower width
decay — on wall-clock `MeetingState::marker_pulse_started` stamped on every
marker drop) with yellow glow overlays on both reels while the envelope is
hot, and the top-anchored `[Play/Pause]` Ghost icon button + `MONO_FONT`
`MM:SS` transport column above the bridge (96px deck, 5.0px meter squares on
a 3.0px grid; reduced motion keeps the reel angles at rest and pulses
opacity only at 0.65 * envelope alpha).
The always-visible MARKERS card (raised panel, never jumps): label left,
mono count right, slot-0 `[+]` Secondary add pill (inert while no take is
live) then one recessed `styles::marker_stamp_style` read-only `[MM:SS]`
pill per marker in a **wrapping** row (every stamp stays visible — the old
horizontal scrollable is retired) — display-only, the saved body keeps
every line verbatim. Bottom: `Save` as the single full-width Execute, and
`Save`/`Discard` stay inert while no take is live (the handler gates too);
a failed Save surfaces an error toast with the reason. The middle Pause /
Add-marker row is retired (pause lives in the deck transport, markers in
the card). Discard stays Ghost with the inline
two-step confirm for takes older than 5 s (Cancel Ghost + Confirm discard
Destructive) — `MeetingState::confirm_discard`, cleared by Save, Resume,
Cancel, and every reset. All styling from `theme::styles`; zero inline
closures or literals.

## QuickCaptureStrip (Essential tap bar)

`modals::quick_capture_panel`: the header carries only `ESSENTIAL CAPTURE`
(`UI_FONT_SEMIBOLD` md + Ghost × close) — no hotkey banners; hotkey copy
lives in Settings → Hotkeys. The context row keeps the screen thumbnail with
1-click `Discard image` and a plain `Paste` Secondary button that is hidden
while recording. The recording strip stacks two full-width rows: Row 1 —
Essential Yellow badge, live `MM:SS` (MONO body 14), segmented RMS meter
with `Space::Fill` breathing room; Row 2 — `Discard` (Ghost) left and
`Stop & Process` (Execute) right behind `Space::Fill`, both at full natural
width. No hint essays in the strip; exactly one Execute fill per modal.

## Inspector narrow panel (340px)

The Detail Inspector is fixed at `INSPECTOR_WIDTH = 340` (~260–280px inner
width inside surface panels), so no single-row multi-column cramping:
- Every wrapping text block carries `width(Length::Fill)` — title, body,
  caption, transcript, links, key points, footer.
- Tag chips wrap with `spacing::XS` gaps in both directions (wrap rows).
- Linked tasks stack the MONO due label below the checkbox+title line,
  indented one `md`; empty LINKED TASKS renders a quiet "No tasks linked
  to this capture." line, never a hollow header-only card.
- Smart-collection rule metadata (`rule '…' · N live · read-only`) stacks
  below the collection name instead of sharing one row.
- The voice player is two rows: full-width seek slider on Row 1, centered
  `-10s` / `Play` / `+10s` transport with the right-aligned `MM:SS / MM:SS`
  readout on Row 2.
- Tape captures render their body `[MM:SS]` markers as a `Markers`
  pill row (`body_marker_pills`) above the plain body, with raw marker
  lines stripped from the plain display (`body_without_marker_lines`) —
  the saved data keeps them verbatim; captures without playable audio keep
  every line plain, never a dead seek pill. Each pill is seek-only
  (`AudioSeekToMs { auto_play: false }` — tapping never auto-plays); every
  marker arms the inline relabel editor (`StartEditMarker` → draft input +
  Save/Cancel → `SaveMarkerLabel`, rewritten through the core
  `update_marker_label_in_body` contract, ADR-0111 Invariant 1) — labeled
  markers via the tappable label, bare stamps via a muted edit icon — and
  saving an empty draft clears the label back to a bare stamp. Legacy
  twin `[MM:SS]` lines in the same formatted second collapse to the first
  (`dedup_body_markers`, display-only dedup), and the pill row wraps with
  `vertical_spacing(spacing::XS)`.
- Tape captures with spoken content get a stadium-capsule Overview | Ask
  segment switcher (`SelectInspectorTab`; both segments ride one rounded
  `surface_inset` track styled by `styles::segmented_capsule_track_style` /
  `segmented_capsule_item_style`): Ask swaps the scroll body for the
  dedicated grounded Q&A tab (`tape_ask_tab`) in minimal chat grammar —
  right-aligned monochrome user bubbles (`240.0` max width,
  `styles::boxed_list_style` fill/hairline) above frameless left-aligned
  assistant replies, a left-aligned `Thinking…` line under the pending
  question bubble while a request is in flight, the calm idle prompt
  ("Ask anything about this recording. Answers stay completely offline.")
  while no history exists yet, a single-row horizontal scrollable citation
  rail (`ScrollDirection::Horizontal`, `auto_play: false` seeks, seekable
  only when the memo audio is playable, muted text otherwise) wrapped in
  sidebar-surface-matched edge fades (`horizontal_edge_faded_sidebar_rail`
  driven by `SetTapeAskCitationScrollEdges` viewport edges, reset on
  submit/clear/finish), an honest
  error line, and the question input bar pinned below a divider — no
  "Open in Ask Vault" on Desktop. The tab resets to Overview whenever the
  selected capture changes.
  The Summary group renders structured blocks (`parse_summary_blocks` →
  `render_summary_blocks`): Tape Mode `Key decisions:`-style headings are
  semibold primary ink, bullets hang under a muted `•` slot, plain prose
  stays paragraphs. The transcript is a collapsed-by-default disclosure
  row (`Show`/`Hide transcript` + chevron, `ToggleInspectorTranscript`);
  per-line seek chips (`marker_button_lines` → `AudioSeekToMs`) render
  only while expanded and only when the capture has playable audio.
- Footer states the persistence truth (`local SQLite · …` or session-only
  local space) without echoing
  `sync_status.mode_label` (DESIGN_SYSTEM rule 8). Edit + Move to Trash
  stay neutral icon buttons — never red.
- The top action bar leads with the Local AI **`split_action_button`**
  (`components/controls.rs`, backed by `split_button_*` styles in
  `theme/styles/controls.rs`): **`[ Process | ▾ ]`** (`Execute`
  Essential Yellow) for incomplete/fallback captures or calm monochrome
  `Secondary` **`[ Reprocess | ▾ ]`** for completed captures, followed
  by Edit · Copy · Share as Markdown · Trash. Tapping `▾` toggles the
  inline one-time override panel (`adw_floating_panel_style`) below the
  action bar: Engine (`Built-in` vs `External endpoint`), conditional
  **Re-transcribe audio** switch (voice/Tape captures with an existing
  transcript), and conditional **Tape type** chips (`Auto` / `Meeting` /
  `Lecture` / `Interview` / `General`), without mutating saved
  `ManagedAiConfig` or `tape_kind_default`. While the capture processes,
  the job button omits itself: the pinned telemetry strip below the
  action bar is the one Stop affordance (2027-01-01 mobile parity). Stop
  restores the prior `ai_status` (keeping completed captures marked
  completed), and completed-to-completed reprocess atomically replaces
  obsolete open AI tasks while preserving completed tasks inside
  `save_ai_result`.
- **Processing telemetry strip** (`processing_telemetry_card`,
  `components/feedback.rs`; mobile `EssenciaProcessingCard`): a flat
  `surface` card with a 1px `essential_yellow` @ 0.25 hairline at
  `radius::MEDIUM`, pinned between the action bar and the body while a
  capture processes. Top row: stage verb (`UI_FONT_SEMIBOLD`, SMALL) +
  optional tabular `MONO_FONT` counter (`3 / 12`, CAPTION) + a compact
  monochrome **Stop** (Secondary — never a second Execute yellow);
  below, a 2px honest hairline — Essential Yellow at the real fraction,
  or a calm centered 28% segment on the continuous `surface_raised`
  track while the fraction is unknown. Stage copy and counter come from
  `inspector_processing_display`, the shared stage table with mobile:
  stage names match case-insensitively; determinate only when
  `total > 1`; the generic `processing` tick (after Whisper, before
  Stage 2) and single-step stages (`diarize`/`classify`/`reduce`) plus
  not-yet-polled jobs stay indeterminate. Stop resets `ai_status` to idle immediately
  (persisted with a fresh HLC + sealed sync event), cooperatively
  cancels the worker, and the guarded AI commit discards late output
  for cancelled/trashed captures. The former all-caps `AI <stage> n/m`
  header badge is retired.

## SettingsFormPanel (Settings -> Local AI)
Surface panel wrapping the Managed/External mode chips, hardware & engine
readout, compute-target chips, preset dropdown, download flow, engine
controls, and custom path fields (src/ui/views/settings.rs).

- Geometry: full-width Fill text everywhere; mode and compute-target chips
  live in `.wrap()`ed rows at `spacing::SM`; engine action row (Start /
  Stop / Test) wraps too. `meta_pair` key-value rows give label and value
  each `width(Length::Fill)` — long hardware/health/status values wrap in
  their own half, never colliding horizontally.
- Dropdown: PickList with `pick_list_style` + `pick_list_menu_style`,
  `padding([spacing::SM, spacing::MD])`, `width(Length::Fill)`. Four
  options (Lite / Standard / Quality / Custom; internal enum for Standard is
  `Balanced`); the hardware-probed tier
  gets a lowercase ` (recommended)` suffix, stripped back on selection.
- Copy: chip labels are plain ("CPU / RAM", "GPU VRAM") — no CLI jargon;
  `-ngl` values appear only in MONO engine/hardware readouts. Preset status
  reads `2 / 3 files · 4074 MB` style. Descriptions are UI_FONT SMALL
  (`CAPTION` stays for MONO lines / section labels).
- Lite ships **Qwen 3.5 0.8B Q6_K** + Whisper base (shared with mobile);
  Standard (`Balanced`) ships **Qwen 3.5 2B Q4_K_M** + Whisper small Q5_1;
  Quality ships **Qwen 3.5 4B Q4_K_M** + Whisper large-v3-turbo Q8.
- Custom GGUF fields show a kind badge probed from the file header
  (`TEXT` / `VISION` / `UNKNOWN`, `services::probe_gguf_path`) so a
  pasted language model and a pasted vision projector are never confused.
- Actions: exactly one Execute fill per screen — the preset Download
  button; Delete is Destructive-outlined, Start engine Primary, Stop /
  Test / Cancel / Refresh Secondary or Ghost. Download progress =
  DOWNLOADING badge, `· N%` MONO line, 7px yellow pill bar, Ghost Cancel,
  stacked vertically.

## PeerSyncPanel (Settings → Peer Sync)

The device-to-device surface (`views::settings::peer_sync_panel`), rendered
as one `surface_panel` column of section labels, `meta_pair` rows, and
toggles. It reports **only** direct sync state — never cloud status
and never `sync_status.mode_label`.

- Header: `PEER SYNC` label + one SMALL explainer ("pairing codes carry this
  workspace's vault key"). Failures surface as global error toasts — one
  honest toast per failed action (pairing, vault resolution, unpair, sync,
  recovery, firewall); the panel carries no inline error banner (2026-12-28);
  loading uses the `LOADING` `ai_processing_badge`.
- Identity rows: `DEVICE ID` / `FINGERPRINT` / `SEALED EVENTS` as MONO
  `meta_pair`s (`not loaded yet` until the info load settles).
- `PAIRING CODE`: MONO caption `ESSA2:…` code plus a 200px
  `svg(SvgHandle::from_memory(...))` QR (services-rendered dark-on-light
  modules, >=2.5px/module for phone cameras — never re-tinted) and a
  Secondary `Copy pairing code`; copied feedback reminds the user to compare
  fingerprints. `ESSA1:` codes stay decodable for pasted v1 payloads.
- `PAIR DEVICE`: MONO paste input (`ESSA2:…` placeholder, Enter submits) +
  the screen's single `Execute` `Pair device` fill.
- `VAULT CONFLICT` (ADR-0090, only when pairing hits differing vault keys
  with local data): peer fingerprint, plain-language merge/erase explainer,
  `Execute` `Merge & pair` (re-seals this desktop's log under the peer
  vault, keeps local records), `Destructive` `Erase desktop & pair`
  (two-step: first click arms an explicit warning line, second confirms),
  Ghost `Cancel`. At most one Execute fill: `Pair device` demotes to
  Secondary while the conflict block is open.
- `VAULT KEY` (mobile ADR-0110 parity): three calm action rows — **Export
  key** / `Save an encrypted key file offline.` (Secondary `Export` /
  `Sealing…`; native save dialog first, then a masked passphrase + confirm
  inset sheet with the single note `Not included in regular backups. Store
  the file offline.` and a live estimated-bits meter under the shared ≥60-bit
  floor), **Restore key** / `Load a saved key file.` (Secondary `Restore` /
  `Opening…`; native open dialog → masked passphrase → inline sheet, and when
  local data exists an inset choice panel offers `Execute` `Merge & adopt`,
  two-step `Destructive` `Erase & adopt`, and Ghost `Cancel`), and **Rotate
  key** / `Create a new key and unpair other devices.` (Secondary `Rotate` /
  `Rotating…`; arming swaps the row for an inline `confirmation_banner` with
  the honest caveat `Creates a fresh vault key, re-seals this device's sync
  log, and unpairs other devices. Earlier sync events remain readable under
  the old key.` plus `Destructive` `Rotate key` and Ghost `Cancel`). Success
  summaries land as a dismissible notice row; passphrases are never echoed.
- `SYNC OPTIONS`: `Listen on LAN` subtitle `Sync automatically on your local
  network while open.` + listener status line, `Sync images`, `Sync audio`
  subtitle `Voice notes and Tapes.`, and `Allow relay (VPN & 5G)` subtitle
  `Encrypted relay for VPN or mobile data.` (off = LAN-only; flipping
  restarts the listener). Toggles are bound to the vault-synced `SyncPrefs`
  singleton (changes converge to paired devices and schedule a debounced
  silent auto-sync).
- `LAST SYNC`: the Paired devices group keeps one status row — calm copy
  from the session counts (`Up to date` when every count is zero, otherwise
  `Synced · N updates` / `Synced · N updates, M files`) in SMALL body
  (`text_secondary`) with the `YYYY-MM-DD HH:MM` wall clock in muted MONO
  SMALL on the same line; it swaps with the busy line while loading/syncing.
  Cards run Paired devices → Sync options → Vault key → Pairing & network.
- `LAN FIREWALL (LINUX)`: detected backend (UFW / firewalld) + LAN subnet
  `meta_pair`s, the exact `pkexec` command preview in MONO, a Secondary
  `Allow LAN sync in firewall` action (direct-argv `pkexec` on
  `spawn_blocking`, disabled unless a backend + CIDR were detected), and a
  Ghost `Copy command` fallback for sessions without a Polkit agent; honest
  feedback line on success, cancel (exit 126), or "no supported firewall".
- `PAIRED DEVICES`: rows carrying the device label (body 14 semibold),
  MONO caption device id, optional `node_id` / `server_url` MONO lines, and a
  Secondary `Unpair` (the confirmation banner keeps the Destructive
  confirm); the empty state is a quiet `No paired devices` row with
  `Pair a device to sync encrypted notes.` and a Primary `Pair device`,
  never a hollow header. When paired, the actions are Primary `Sync now`
  then Secondary `Pair device`. The panel closes with the honest
  peer-sync status line.

## BackupPanel (Settings → Storage)

Two stacked sections in one panel: `ON THIS DEVICE` (no header chip on the
normal SQLite path; an `In-memory session` chip appears only in memory mode)
and `BACKUP` (group description `Export or import a vault backup. Imports
merge with existing data.`, `Include images and audio` toggle defaulting on
with subtitle `Save photos, voice notes, and Tapes in the backup.` — copies
verified blobs to the `media/<hash>` sidecar — Primary `Export backup` then
Secondary `Import backup`, the resulting folder path in MONO +
`compact_copy_button`, and a `media: N of M exported (K skipped)` line).
Failures render `copyable_error_banner`; in-flight states use `EXPORTING` /
`IMPORTING` badges. Import never replaces the workspace — see
docs/ARCHITECTURE.md §Backup.

## Composition notes
- Every interactive component exposes accessible names and focus order.
- Signal budget per region: ≤1 red element, ≤1 Execute (yellow) fill.
- Controls come from helpers (`action_button`, `chip`, …) — no hand-rolled
  `button()` with custom styles, no inline `container::Style` closures.
- Row typography is the DataRow spec everywhere (UI body title, MONO
  caption metadata), shared across views.
- Sync status (`sync_status.mode_label`, `LOCAL · OFFLINE`) is stated in
  exactly one place — the Sidebar brand header.
  View heroes and sublines (For You included) never duplicate it, and
  Settings → Peer Sync never borrows it (its status line describes direct
  device-to-device sync only).
- New components must add specs here + tokens usage before implementation;
  no one-off colors or off-scale sizes.
