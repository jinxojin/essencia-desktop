//! Standalone interactive design-system showcase for Open Essential.
//!
//! Exercises every bundled OFL font, the three-tier theme cycle
//! (Light -> Dark -> Extra Dark), the UI scale
//! presets, the five-state machine, and the full component kit from
//! `open_essential::ui::{theme, components}`. All styling derives from tokens:
//! this file contains no hex literals, no shadows, no gradients, and no
//! glassmorphism.
//!
//! CLI flags (parsed by the pure, unit-tested [`parse_args`]):
//! * `--dark` — boot in Dark mode (for dark-mode verification screenshots).
//! * `--section <all|typography|surfaces|controls|feedback>` — render only
//!   that section (default: all).
//!
//! Run with `cargo run --example design_showcase [--dark] [--section controls]`.

use iced::widget::{Column, Row, Space, column, container, row, scrollable, text};
use iced::{Alignment, Element, Length};

use open_essential::app::ThemeMode;
use open_essential::ui::components::{
    self, ButtonVariant, ComponentState, InputHint, action_button, chip, data_row, divider_strong,
    divider_subtle, empty_state, error_banner, icon_button, inline_status_badge, labeled_input,
    loading_state, metric_display, segment_states, segmented_bar, sidebar_nav_item, state_badge,
    status_indicator, toggle_switch,
};
use open_essential::ui::theme::{self, fonts, spacing, typography};

/// UI scale presets exposed by the interactive selector (`.scale_factor`).
const SCALE_PRESETS: [f32; 4] = [0.9, 1.0, 1.25, 1.5];

/// Which section(s) the showcase renders.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ShowcaseSection {
    All,
    Typography,
    Surfaces,
    Controls,
    Feedback,
}

impl ShowcaseSection {
    fn parse(value: &str) -> Option<Self> {
        match value.to_ascii_lowercase().as_str() {
            "all" => Some(Self::All),
            "typography" => Some(Self::Typography),
            "surfaces" => Some(Self::Surfaces),
            "controls" => Some(Self::Controls),
            "feedback" => Some(Self::Feedback),
            _ => None,
        }
    }

    fn included(self, wanted: Self) -> bool {
        self == Self::All || self == wanted
    }
}

/// Parsed command-line arguments (pure; unit-tested).
#[derive(Debug, Clone, PartialEq, Eq)]
struct CliArgs {
    dark: bool,
    section: ShowcaseSection,
}

fn parse_args<I: Iterator<Item = String>>(args: I) -> CliArgs {
    let mut cli = CliArgs {
        dark: false,
        section: ShowcaseSection::All,
    };
    let mut args = args;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--dark" => cli.dark = true,
            "--section" => match args.next().as_deref().and_then(ShowcaseSection::parse) {
                Some(section) => cli.section = section,
                None => {
                    eprintln!(
                        "showcase: --section expects all|typography|surfaces|controls|feedback"
                    )
                }
            },
            other => eprintln!("showcase: ignoring unknown argument '{other}'"),
        }
    }
    cli
}

/// The full lifecycle cycle used by the state switcher.
const STATES: [ComponentState; 5] = [
    ComponentState::Idle,
    ComponentState::Running,
    ComponentState::NeedsInput,
    ComponentState::Done,
    ComponentState::Error,
];

/// Messages the showcase emits — independent of `AppMessage` (the showcase is
/// standalone; only the theme-toggle button maps in from `components`).
#[derive(Debug, Clone, PartialEq)]
enum ShowcaseMessage {
    ToggleTheme,
    SetScale(f32),
    SelectState(ComponentState),
    CycleState,
    ToggleOverLimit(bool),
    ToggleSwitch(bool),
    InputChanged(String),
    SelectNav(usize),
}

#[derive(Debug, Clone, PartialEq)]
struct Showcase {
    theme: ThemeMode,
    section: ShowcaseSection,
    scale: f32,
    state: ComponentState,
    over_limit: bool,
    switch_on: bool,
    input: String,
    nav: usize,
}

fn boot() -> Showcase {
    let cli = parse_args(std::env::args().skip(1));
    Showcase {
        theme: if cli.dark {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        },
        section: cli.section,
        scale: 1.0,
        state: ComponentState::Idle,
        over_limit: false,
        switch_on: true,
        input: String::new(),
        nav: 0,
    }
}

/// Pure three-tier cycle Light -> Dark -> Extra Dark -> Light
/// (unit-tested below).
fn next_theme(mode: ThemeMode) -> ThemeMode {
    match mode {
        ThemeMode::Light => ThemeMode::Dark,
        ThemeMode::Dark => ThemeMode::ExtraDark,
        ThemeMode::ExtraDark => ThemeMode::Light,
    }
}

/// Pure five-state cycle (unit-tested below).
fn next_state(state: ComponentState) -> ComponentState {
    match state {
        ComponentState::Idle => ComponentState::Running,
        ComponentState::Running => ComponentState::NeedsInput,
        ComponentState::NeedsInput => ComponentState::Done,
        ComponentState::Done => ComponentState::Error,
        ComponentState::Error => ComponentState::Idle,
    }
}

fn update(model: &mut Showcase, message: ShowcaseMessage) {
    match message {
        ShowcaseMessage::ToggleTheme => model.theme = next_theme(model.theme),
        ShowcaseMessage::SetScale(scale) => model.scale = scale,
        ShowcaseMessage::SelectState(state) => model.state = state,
        ShowcaseMessage::CycleState => model.state = next_state(model.state),
        ShowcaseMessage::ToggleOverLimit(on) => model.over_limit = on,
        ShowcaseMessage::ToggleSwitch(on) => model.switch_on = on,
        ShowcaseMessage::InputChanged(value) => model.input = value,
        ShowcaseMessage::SelectNav(index) => model.nav = index,
    }
}

/// Uppercase monospace section label in the muted token.
fn label(mode: ThemeMode, text_str: &'static str) -> Element<'static, ShowcaseMessage> {
    let tokens = theme::tokens_for(mode);
    text(text_str)
        .font(fonts::MONO_FONT)
        .size(typography::CAPTION)
        .color(theme::parse_hex(tokens.text_muted))
        .into()
}

/// Running prose in the interface face.
fn body(mode: ThemeMode, text_str: &'static str) -> Element<'static, ShowcaseMessage> {
    let tokens = theme::tokens_for(mode);
    text(text_str)
        .font(fonts::UI_FONT)
        .size(typography::BODY)
        .color(theme::parse_hex(tokens.text_secondary))
        .into()
}

/// A titled section: heading, monospace note, strong hairline, body stack.
fn section<'a>(
    mode: ThemeMode,
    title: &'static str,
    note: &'static str,
    children: Vec<Element<'a, ShowcaseMessage>>,
) -> Element<'a, ShowcaseMessage> {
    let tokens = theme::tokens_for(mode);
    column![
        text(title)
            .font(fonts::UI_FONT_SEMIBOLD)
            .size(typography::LG)
            .color(theme::parse_hex(tokens.text_display)),
        text(note)
            .font(fonts::MONO_FONT)
            .size(typography::CAPTION)
            .color(theme::parse_hex(tokens.text_muted)),
        divider_strong(mode),
        Column::with_children(children).spacing(spacing::MD),
    ]
    .spacing(spacing::SM)
    .into()
}

fn typography_section(mode: ThemeMode) -> Element<'static, ShowcaseMessage> {
    let tokens = theme::tokens_for(mode);
    let specimen = column![
        label(mode, "GEIST — INTERFACE"),
        text("Pack my box with five dozen liquor jugs.")
            .font(fonts::UI_FONT)
            .size(typography::BODY),
        text("Emphasized run — UI_FONT_SEMIBOLD")
            .font(fonts::UI_FONT_SEMIBOLD)
            .size(typography::BODY)
            .color(theme::parse_hex(tokens.text_display)),
        divider_subtle(mode),
        label(mode, "GEIST MONO — DATA / IDS"),
        text("task_821a7a0a · 2026-12-04 · 45/45 tests")
            .font(fonts::MONO_FONT)
            .size(typography::SMALL)
            .color(theme::parse_hex(tokens.text_primary)),
        divider_subtle(mode),
        label(mode, "DOTO — DISPLAY (>= 28PX ONLY)"),
        metric_display(mode, "0.14", Some("ICED VERSION")),
        divider_subtle(mode),
        label(mode, "NEWSREADER — EDITORIAL"),
        text("A calm reading voice for onboarding and long-form prose.")
            .font(fonts::EDITORIAL_FONT)
            .size(typography::MD)
            .color(theme::parse_hex(tokens.text_secondary)),
    ]
    .spacing(spacing::SM);
    section(
        mode,
        "Typography",
        "4 bundled fonts · sizes 36/28/22/18/14/13/11 only",
        vec![specimen.into()],
    )
}

fn surfaces_section(mode: ThemeMode, nav: usize) -> Element<'static, ShowcaseMessage> {
    let tokens = theme::tokens_for(mode);
    let tiers = column![
        components::panel(
            mode,
            column![
                label(mode, "SURFACE TIER"),
                body(mode, "Panels, cards, data rows.")
            ]
            .spacing(spacing::XS),
        )
        .width(Length::Fill),
        components::raised_panel(
            mode,
            column![
                label(mode, "SURFACE_RAISED TIER"),
                body(mode, "Hover, insets, selection backing."),
            ]
            .spacing(spacing::XS),
        )
        .width(Length::Fill),
    ];

    let hairlines = column![
        label(mode, "HAIRLINES — 1PX RULES ONLY"),
        divider_subtle(mode),
        body(mode, "divider_subtle"),
        divider_strong(mode),
        body(mode, "divider_strong"),
    ]
    .spacing(spacing::XS);

    let data_cells = vec![
        text("Project Alpha")
            .font(fonts::UI_FONT_SEMIBOLD)
            .size(typography::BODY)
            .color(theme::parse_hex(tokens.text_display))
            .into(),
        text("id: 001")
            .font(fonts::MONO_FONT_MEDIUM)
            .size(typography::SMALL)
            .color(theme::parse_hex(tokens.text_secondary))
            .into(),
        inline_status_badge(mode, ComponentState::Done),
    ];

    let nav_items = column![
        label(mode, "SIDEBAR NAV — ACTIVE = MONOCHROME INVERSION"),
        sidebar_nav_item(
            mode,
            "Dashboard",
            nav == 0,
            Some(ShowcaseMessage::SelectNav(0))
        ),
        sidebar_nav_item(mode, "Tasks", nav == 1, Some(ShowcaseMessage::SelectNav(1))),
        sidebar_nav_item(
            mode,
            "Settings",
            nav == 2,
            Some(ShowcaseMessage::SelectNav(2))
        ),
    ]
    .spacing(spacing::XS);

    section(
        mode,
        "Surfaces & hairlines",
        "depth = tiers + 1px rules · zero shadows, zero gradients",
        vec![
            tiers.into(),
            hairlines.into(),
            data_row(mode, data_cells),
            nav_items.into(),
        ],
    )
}

fn controls_section<'a>(
    mode: ThemeMode,
    switch_on: bool,
    input: &'a str,
) -> Element<'a, ShowcaseMessage> {
    let variants = row![
        action_button(
            mode,
            ButtonVariant::Primary,
            "Primary",
            Some(ShowcaseMessage::CycleState)
        ),
        action_button(
            mode,
            ButtonVariant::Secondary,
            "Secondary",
            Some(ShowcaseMessage::CycleState)
        ),
        action_button(
            mode,
            ButtonVariant::Ghost,
            "Ghost",
            Some(ShowcaseMessage::CycleState)
        ),
        action_button(
            mode,
            ButtonVariant::Destructive,
            "Destructive",
            Some(ShowcaseMessage::CycleState)
        ),
        action_button(mode, ButtonVariant::Primary, "Disabled", None),
    ]
    .spacing(spacing::SM)
    .wrap();

    let icons = row![
        icon_button(
            mode,
            ButtonVariant::Ghost,
            "＋",
            "New item",
            Some(ShowcaseMessage::CycleState)
        ),
        icon_button(
            mode,
            ButtonVariant::Ghost,
            "⟳",
            "Retry",
            Some(ShowcaseMessage::CycleState)
        ),
        icon_button(
            mode,
            ButtonVariant::Ghost,
            "✕",
            "Dismiss",
            Some(ShowcaseMessage::CycleState)
        ),
    ]
    .spacing(spacing::XS);

    let chips = row![
        label(mode, "CHIP (SELECTED = MONOCHROME, NEVER RED)"),
        chip(mode, "Selected", switch_on),
        chip(mode, "Unselected", !switch_on),
    ]
    .spacing(spacing::MD)
    .align_y(Alignment::Center);

    let switch_row = toggle_switch(
        mode,
        "Toggle switch",
        switch_on,
        ShowcaseMessage::ToggleSwitch,
    );

    let too_long = input.chars().count() > 24;
    let hint = if too_long {
        InputHint {
            text: "Keep names under 24 characters.",
            error: true,
        }
    } else {
        InputHint {
            text: "Helper text — press Enter to create.",
            error: false,
        }
    };
    let input_row = labeled_input(
        mode,
        "Project name",
        "my-project",
        input,
        ShowcaseMessage::InputChanged,
        Some(hint),
        false,
    );

    section(
        mode,
        "Controls",
        "4 button variants · disabled at 0.5 alpha · focus rings kept",
        vec![
            variants.into(),
            icons.into(),
            chips.into(),
            switch_row.into(),
            input_row,
        ],
    )
}

fn feedback_section(
    mode: ThemeMode,
    state: ComponentState,
    over_limit: bool,
) -> Element<'static, ShowcaseMessage> {
    let indicators = Row::with_children(
        STATES
            .iter()
            .map(|candidate| status_indicator(mode, *candidate)),
    )
    .spacing(spacing::MD)
    .wrap();

    let badges = Row::with_children(
        STATES
            .iter()
            .map(|candidate| inline_status_badge(mode, *candidate)),
    )
    .spacing(spacing::SM)
    .wrap();

    let segments = segment_states(14, 6, over_limit);
    let bar = row![
        column![
            label(mode, "SEGMENTED BAR — 14 SEGMENTS, 6 FILLED"),
            segmented_bar(mode, &segments),
        ]
        .spacing(spacing::XS),
        toggle_switch(
            mode,
            "Over-limit (red flips last filled)",
            over_limit,
            ShowcaseMessage::ToggleOverLimit
        ),
    ]
    .spacing(spacing::MD)
    .align_y(Alignment::Center);

    let metrics = row![
        metric_display(mode, "247", Some("ACTIVE TASKS")),
        metric_display(mode, "98.2%", Some("UPTIME")),
    ]
    .spacing(spacing::XL);

    let placeholders = row![
        components::panel(
            mode,
            empty_state(
                mode,
                "No projects yet",
                "Create your first project to begin."
            )
        ),
        components::panel(mode, loading_state(mode)),
    ]
    .spacing(spacing::MD);

    let preview = row![
        label(mode, "SELECTED STATE PREVIEW"),
        state_badge(mode, state),
        error_banner(mode, "Storage quota exceeded — archive old tasks."),
    ]
    .spacing(spacing::MD)
    .align_y(Alignment::Center)
    .wrap();

    section(
        mode,
        "Feedback",
        "red is reserved: OverLimit segment, Error state, destructive, banner",
        vec![
            indicators.into(),
            badges.into(),
            bar.into(),
            metrics.into(),
            placeholders.into(),
            preview.into(),
        ],
    )
}

fn view(model: &Showcase) -> Element<'_, ShowcaseMessage> {
    let mode = model.theme;
    let tokens = theme::tokens_for(mode);

    let header = row![
        text("Open Essential")
            .font(fonts::DISPLAY_FONT)
            .size(typography::DISPLAY)
            .color(theme::parse_hex(tokens.text_display)),
        text("Design System Showcase · Iced 0.14")
            .font(fonts::MONO_FONT)
            .size(typography::SMALL)
            .color(theme::parse_hex(tokens.text_secondary)),
        container(Space::new()).width(Length::Fill),
        action_button(
            mode,
            ButtonVariant::Secondary,
            match mode {
                ThemeMode::Light => "Switch to Dark",
                ThemeMode::Dark => "Switch to Extra Dark",
                ThemeMode::ExtraDark => "Switch to Light",
            },
            Some(ShowcaseMessage::ToggleTheme),
        ),
    ]
    .spacing(spacing::MD)
    .align_y(Alignment::Center);

    let mut scale_row = row![label(mode, "UI SCALE")]
        .spacing(spacing::SM)
        .align_y(Alignment::Center);
    for preset in SCALE_PRESETS {
        let variant = if model.scale == preset {
            ButtonVariant::Primary
        } else {
            ButtonVariant::Secondary
        };
        scale_row = scale_row.push(action_button(
            mode,
            variant,
            format!("{preset}x"),
            Some(ShowcaseMessage::SetScale(preset)),
        ));
    }

    let mut state_row = row![label(mode, "STATE MACHINE")]
        .spacing(spacing::SM)
        .align_y(Alignment::Center);
    for candidate in STATES {
        let variant = if model.state == candidate {
            ButtonVariant::Primary
        } else {
            ButtonVariant::Secondary
        };
        state_row = state_row.push(action_button(
            mode,
            variant,
            candidate.label(),
            Some(ShowcaseMessage::SelectState(candidate)),
        ));
    }
    state_row = state_row.push(action_button(
        mode,
        ButtonVariant::Ghost,
        "Cycle →",
        Some(ShowcaseMessage::CycleState),
    ));

    let mut parts: Vec<Element<'_, ShowcaseMessage>> = Vec::new();
    macro_rules! push_section {
        ($wanted:expr, $el:expr) => {
            if model.section.included($wanted) {
                if !parts.is_empty() {
                    parts.push(divider_strong(mode).into());
                }
                parts.push($el.into());
            }
        };
    }
    push_section!(ShowcaseSection::Typography, typography_section(mode));
    push_section!(ShowcaseSection::Surfaces, surfaces_section(mode, model.nav));
    push_section!(
        ShowcaseSection::Controls,
        controls_section(mode, model.switch_on, &model.input)
    );
    push_section!(
        ShowcaseSection::Feedback,
        feedback_section(mode, model.state, model.over_limit)
    );
    let body_stack = Column::with_children(parts).spacing(spacing::XL);

    column![
        header,
        scale_row,
        state_row,
        scrollable(body_stack).height(Length::Fill)
    ]
    .spacing(spacing::LG)
    .padding(spacing::LG)
    .into()
}

fn main() -> iced::Result {
    let mut app = iced::application(boot, update, view)
        .theme(|model: &Showcase| theme::theme_for(model.theme))
        .title("Open Essential — Design System Showcase")
        .scale_factor(|model: &Showcase| model.scale);

    for font_bytes in fonts::ALL_FONTS {
        app = app.font(*font_bytes);
    }

    app.default_font(fonts::UI_FONT).run()
}

#[cfg(test)]
mod tests {
    use super::*;
    use open_essential::ui::components::SegmentState;

    #[test]
    fn theme_toggle_flips_both_ways() {
        assert_eq!(next_theme(ThemeMode::Light), ThemeMode::Dark);
        assert_eq!(next_theme(ThemeMode::Dark), ThemeMode::ExtraDark);
        assert_eq!(next_theme(ThemeMode::ExtraDark), ThemeMode::Light);
    }

    #[test]
    fn theme_cycle_walks_all_three_tiers_and_returns_to_light() {
        let mut mode = ThemeMode::Light;
        let mut visited = Vec::new();
        for _ in 0..3 {
            mode = next_theme(mode);
            visited.push(mode);
        }
        assert_eq!(mode, ThemeMode::Light);
        assert_eq!(
            visited,
            vec![ThemeMode::Dark, ThemeMode::ExtraDark, ThemeMode::Light]
        );
    }

    #[test]
    fn state_cycle_walks_all_five_states_and_returns_to_idle() {
        let mut state = ComponentState::Idle;
        let mut visited = Vec::new();
        for _ in 0..5 {
            state = next_state(state);
            visited.push(state.label());
        }
        assert_eq!(state, ComponentState::Idle);
        assert_eq!(
            visited,
            vec!["RUNNING", "NEEDS INPUT", "DONE", "ERROR", "IDLE"]
        );
    }

    #[test]
    fn update_applies_state_transitions() {
        let mut model = boot();
        update(&mut model, ShowcaseMessage::ToggleTheme);
        assert_eq!(model.theme, ThemeMode::Dark);
        update(&mut model, ShowcaseMessage::SetScale(1.25));
        assert_eq!(model.scale, 1.25);
        update(&mut model, ShowcaseMessage::CycleState);
        assert_eq!(model.state, ComponentState::Running);
        update(
            &mut model,
            ShowcaseMessage::SelectState(ComponentState::Error),
        );
        assert_eq!(model.state, ComponentState::Error);
        update(&mut model, ShowcaseMessage::ToggleOverLimit(true));
        assert!(model.over_limit);
        update(&mut model, ShowcaseMessage::InputChanged("name".into()));
        assert_eq!(model.input, "name");
        update(&mut model, ShowcaseMessage::SelectNav(2));
        assert_eq!(model.nav, 2);
    }

    #[test]
    fn over_limit_toggle_flips_exactly_one_segment_to_red() {
        let calm = segment_states(14, 6, false);
        assert_eq!(
            calm.iter()
                .filter(|s| **s == SegmentState::OverLimit)
                .count(),
            0
        );
        let hot = segment_states(14, 6, true);
        assert_eq!(
            hot.iter()
                .filter(|s| **s == SegmentState::OverLimit)
                .count(),
            1
        );
        assert_eq!(
            hot.iter().filter(|s| **s == SegmentState::Filled).count(),
            5
        );
        assert_eq!(hot.len(), 14);
    }

    #[test]
    fn scale_presets_match_acceptance_matrix() {
        assert_eq!(SCALE_PRESETS, [0.9, 1.0, 1.25, 1.5]);
    }

    #[test]
    fn cli_flags_parse_dark_and_section() {
        assert_eq!(
            parse_args(std::iter::empty()),
            CliArgs {
                dark: false,
                section: ShowcaseSection::All
            }
        );
        let dark = parse_args(["--dark".to_string()].into_iter());
        assert!(dark.dark);
        assert_eq!(dark.section, ShowcaseSection::All);
        let both =
            parse_args(["--dark".to_string(), "--section".into(), "controls".into()].into_iter());
        assert!(both.dark);
        assert_eq!(both.section, ShowcaseSection::Controls);
        // Unknown section value keeps the default without panicking.
        let bad = parse_args(["--section".to_string(), "bogus".into()].into_iter());
        assert_eq!(bad.section, ShowcaseSection::All);
        assert!(!bad.dark);
    }

    #[test]
    fn section_names_round_trip_and_filtering_covers_all_sections() {
        for (name, want) in [
            ("all", ShowcaseSection::All),
            ("Typography", ShowcaseSection::Typography),
            ("surfaces", ShowcaseSection::Surfaces),
            ("CONTROLS", ShowcaseSection::Controls),
            ("feedback", ShowcaseSection::Feedback),
        ] {
            assert_eq!(ShowcaseSection::parse(name), Some(want));
        }
        assert_eq!(ShowcaseSection::parse("design"), None);
        let all_sections = [
            ShowcaseSection::All,
            ShowcaseSection::Typography,
            ShowcaseSection::Surfaces,
            ShowcaseSection::Controls,
            ShowcaseSection::Feedback,
        ];
        for section in all_sections {
            for wanted in all_sections {
                assert_eq!(
                    section.included(wanted),
                    section == ShowcaseSection::All || section == wanted
                );
            }
        }
    }
}
