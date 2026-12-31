//! Embedded SVG assets for UI icons, Pica mascots, and the brand mark.
//!
//! Pure asset lookup module: zero database, service, integration, or platform
//! imports. Only references `crate::app::IconPack`.

use crate::app::IconPack;

/// Canonical Pica brand SVG (cross-repo parity with `essencia-mobile`).
pub const PICA_BRAND_SVG: &[u8] = include_bytes!("../../assets/branding/essencia.svg");

/// Transparent Pica dot-matrix mark for dark and extra-dark surfaces.
pub const PICA_MARK_DARK_SVG: &[u8] = include_bytes!("../../assets/branding/pica_mark_dark.svg");

/// Transparent Pica dot-matrix mark for light surfaces.
pub const PICA_MARK_LIGHT_SVG: &[u8] = include_bytes!("../../assets/branding/pica_mark_light.svg");

/// Returns the theme-matched transparent Pica dot-matrix mark bytes.
pub fn pica_brand_bytes(mode: crate::app::ThemeMode) -> &'static [u8] {
    match mode {
        crate::app::ThemeMode::Light => PICA_MARK_LIGHT_SVG,
        crate::app::ThemeMode::Dark | crate::app::ThemeMode::ExtraDark => PICA_MARK_DARK_SVG,
    }
}

/// Logical UI icons bundled in both `Classic` and `DotMatrix` packs.
///
/// The four dock navigation variants (`ForYou`, `Library`, `Search`,
/// `Settings`) carry dedicated `_outline` twins returned when `selected` is
/// `false`, matching Mobile's zero-jump active/inactive dock pairs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiIcon {
    About,
    Api,
    Appearance,
    ArrowBack,
    ArrowForward,
    Engine,
    Calendar,
    Capture,
    Check,
    ChevronDown,
    ChevronRight,
    Close,
    Copy,
    Delete,
    Exposure,
    Floppy,
    ForYou,
    Keyboard,
    Library,
    Microphone,
    Pause,
    Play,
    Search,
    Settings,
    ShareImage,
    ShareMarkdown,
    SharePdf,
    ShareUpload,
    Sync,
    Edit,
    Collections,
}

/// Animated 3-frame Pica dot-matrix mascot poses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PicaPose {
    Search,
    ForYou,
    Ask,
    Library,
    Trash,
    Sync,
}

/// Returns the embedded SVG bytes for `icon` in the requested `pack`.
///
/// When `selected` is `false`, the four dock icons (`ForYou`, `Library`,
/// `Search`, `Settings`) resolve to their matching `_outline` SVG twin.
pub fn icon_bytes(pack: IconPack, icon: UiIcon, selected: bool) -> &'static [u8] {
    match pack {
        IconPack::Classic => classic_icon_bytes(icon, selected),
        IconPack::DotMatrix => dot_icon_bytes(icon, selected),
    }
}

fn classic_icon_bytes(icon: UiIcon, selected: bool) -> &'static [u8] {
    match (icon, selected) {
        (UiIcon::About, _) => include_bytes!("../../assets/icons/classic/about.svg"),
        (UiIcon::Api, _) => include_bytes!("../../assets/icons/classic/api.svg"),
        (UiIcon::Appearance, _) => include_bytes!("../../assets/icons/classic/appearance.svg"),
        (UiIcon::ArrowBack, _) => include_bytes!("../../assets/icons/classic/arrow_back.svg"),
        (UiIcon::ArrowForward, _) => {
            include_bytes!("../../assets/icons/classic/arrow_forward.svg")
        }
        (UiIcon::Engine, _) => include_bytes!("../../assets/icons/classic/engine.svg"),
        (UiIcon::Calendar, _) => include_bytes!("../../assets/icons/classic/calendar.svg"),
        (UiIcon::Capture, _) => include_bytes!("../../assets/icons/classic/capture.svg"),
        (UiIcon::Check, _) => include_bytes!("../../assets/icons/classic/check.svg"),
        (UiIcon::ChevronDown, _) => include_bytes!("../../assets/icons/classic/chevron_down.svg"),
        (UiIcon::ChevronRight, _) => {
            include_bytes!("../../assets/icons/classic/chevron_right.svg")
        }
        (UiIcon::Close, _) => include_bytes!("../../assets/icons/classic/close.svg"),
        (UiIcon::Copy, _) => include_bytes!("../../assets/icons/classic/copy.svg"),
        (UiIcon::Delete, _) => include_bytes!("../../assets/icons/classic/delete.svg"),
        (UiIcon::Exposure, _) => include_bytes!("../../assets/icons/classic/exposure.svg"),
        (UiIcon::Floppy, _) => include_bytes!("../../assets/icons/classic/floppy.svg"),
        (UiIcon::ForYou, true) => include_bytes!("../../assets/icons/classic/foryou.svg"),
        (UiIcon::ForYou, false) => {
            include_bytes!("../../assets/icons/classic/foryou_outline.svg")
        }
        (UiIcon::Keyboard, _) => include_bytes!("../../assets/icons/classic/keyboard.svg"),
        (UiIcon::Library, true) => include_bytes!("../../assets/icons/classic/library.svg"),
        (UiIcon::Library, false) => {
            include_bytes!("../../assets/icons/classic/library_outline.svg")
        }
        (UiIcon::Microphone, _) => include_bytes!("../../assets/icons/classic/microphone.svg"),
        (UiIcon::Pause, _) => include_bytes!("../../assets/icons/classic/pause.svg"),
        (UiIcon::Play, _) => include_bytes!("../../assets/icons/classic/play.svg"),
        (UiIcon::Search, true) => include_bytes!("../../assets/icons/classic/search.svg"),
        (UiIcon::Search, false) => {
            include_bytes!("../../assets/icons/classic/search_outline.svg")
        }
        (UiIcon::Settings, true) => include_bytes!("../../assets/icons/classic/settings.svg"),
        (UiIcon::Settings, false) => {
            include_bytes!("../../assets/icons/classic/settings_outline.svg")
        }
        (UiIcon::ShareImage, _) => include_bytes!("../../assets/icons/classic/share_image.svg"),
        (UiIcon::ShareMarkdown, _) => {
            include_bytes!("../../assets/icons/classic/share_markdown.svg")
        }
        (UiIcon::SharePdf, _) => include_bytes!("../../assets/icons/classic/share_pdf.svg"),
        (UiIcon::ShareUpload, _) => include_bytes!("../../assets/icons/classic/share_upload.svg"),
        (UiIcon::Sync, _) => include_bytes!("../../assets/icons/classic/sync.svg"),
        (UiIcon::Edit, _) => include_bytes!("../../assets/icons/classic/edit.svg"),
        (UiIcon::Collections, _) => include_bytes!("../../assets/icons/classic/collections.svg"),
    }
}

fn dot_icon_bytes(icon: UiIcon, selected: bool) -> &'static [u8] {
    match (icon, selected) {
        (UiIcon::About, _) => include_bytes!("../../assets/icons/dot/about.svg"),
        (UiIcon::Api, _) => include_bytes!("../../assets/icons/dot/api.svg"),
        (UiIcon::Appearance, _) => include_bytes!("../../assets/icons/dot/appearance.svg"),
        (UiIcon::ArrowBack, _) => include_bytes!("../../assets/icons/dot/arrow_back.svg"),
        (UiIcon::ArrowForward, _) => include_bytes!("../../assets/icons/dot/arrow_forward.svg"),
        (UiIcon::Engine, _) => include_bytes!("../../assets/icons/dot/engine.svg"),
        (UiIcon::Calendar, _) => include_bytes!("../../assets/icons/dot/calendar.svg"),
        (UiIcon::Capture, _) => include_bytes!("../../assets/icons/dot/capture.svg"),
        (UiIcon::Check, _) => include_bytes!("../../assets/icons/dot/check.svg"),
        (UiIcon::ChevronDown, _) => include_bytes!("../../assets/icons/dot/chevron_down.svg"),
        (UiIcon::ChevronRight, _) => include_bytes!("../../assets/icons/dot/chevron_right.svg"),
        (UiIcon::Close, _) => include_bytes!("../../assets/icons/dot/close.svg"),
        (UiIcon::Copy, _) => include_bytes!("../../assets/icons/dot/copy.svg"),
        (UiIcon::Delete, _) => include_bytes!("../../assets/icons/dot/delete.svg"),
        (UiIcon::Exposure, _) => include_bytes!("../../assets/icons/dot/exposure.svg"),
        (UiIcon::Floppy, _) => include_bytes!("../../assets/icons/dot/floppy.svg"),
        (UiIcon::ForYou, true) => include_bytes!("../../assets/icons/dot/foryou.svg"),
        (UiIcon::ForYou, false) => include_bytes!("../../assets/icons/dot/foryou_outline.svg"),
        (UiIcon::Keyboard, _) => include_bytes!("../../assets/icons/dot/keyboard.svg"),
        (UiIcon::Library, true) => include_bytes!("../../assets/icons/dot/library.svg"),
        (UiIcon::Library, false) => include_bytes!("../../assets/icons/dot/library_outline.svg"),
        (UiIcon::Microphone, _) => include_bytes!("../../assets/icons/dot/microphone.svg"),
        (UiIcon::Pause, _) => include_bytes!("../../assets/icons/dot/pause.svg"),
        (UiIcon::Play, _) => include_bytes!("../../assets/icons/dot/play.svg"),
        (UiIcon::Search, true) => include_bytes!("../../assets/icons/dot/search.svg"),
        (UiIcon::Search, false) => include_bytes!("../../assets/icons/dot/search_outline.svg"),
        (UiIcon::Settings, true) => include_bytes!("../../assets/icons/dot/settings.svg"),
        (UiIcon::Settings, false) => include_bytes!("../../assets/icons/dot/settings_outline.svg"),
        (UiIcon::ShareImage, _) => include_bytes!("../../assets/icons/dot/share_image.svg"),
        (UiIcon::ShareMarkdown, _) => include_bytes!("../../assets/icons/dot/share_markdown.svg"),
        (UiIcon::SharePdf, _) => include_bytes!("../../assets/icons/dot/share_pdf.svg"),
        (UiIcon::ShareUpload, _) => include_bytes!("../../assets/icons/dot/share_upload.svg"),
        (UiIcon::Sync, _) => include_bytes!("../../assets/icons/dot/sync.svg"),
        (UiIcon::Edit, _) => include_bytes!("../../assets/icons/dot/edit.svg"),
        (UiIcon::Collections, _) => include_bytes!("../../assets/icons/dot/collections.svg"),
    }
}

/// Returns the embedded SVG bytes for `pose` at `frame % 3` in the dark/OLED
/// or light palette variant.
pub fn mascot_bytes(pose: PicaPose, frame: u8, is_light: bool) -> &'static [u8] {
    let idx = frame % 3;
    match (pose, idx, is_light) {
        (PicaPose::Search, 0, false) => {
            include_bytes!("../../assets/mascots/mascot_pica_search_f1.svg")
        }
        (PicaPose::Search, 1, false) => {
            include_bytes!("../../assets/mascots/mascot_pica_search_f2.svg")
        }
        (PicaPose::Search, _, false) => {
            include_bytes!("../../assets/mascots/mascot_pica_search_f3.svg")
        }
        (PicaPose::Search, 0, true) => {
            include_bytes!("../../assets/mascots/mascot_pica_search_f1_light.svg")
        }
        (PicaPose::Search, 1, true) => {
            include_bytes!("../../assets/mascots/mascot_pica_search_f2_light.svg")
        }
        (PicaPose::Search, _, true) => {
            include_bytes!("../../assets/mascots/mascot_pica_search_f3_light.svg")
        }
        (PicaPose::ForYou, 0, false) => {
            include_bytes!("../../assets/mascots/mascot_pica_foryou_f1.svg")
        }
        (PicaPose::ForYou, 1, false) => {
            include_bytes!("../../assets/mascots/mascot_pica_foryou_f2.svg")
        }
        (PicaPose::ForYou, _, false) => {
            include_bytes!("../../assets/mascots/mascot_pica_foryou_f3.svg")
        }
        (PicaPose::ForYou, 0, true) => {
            include_bytes!("../../assets/mascots/mascot_pica_foryou_f1_light.svg")
        }
        (PicaPose::ForYou, 1, true) => {
            include_bytes!("../../assets/mascots/mascot_pica_foryou_f2_light.svg")
        }
        (PicaPose::ForYou, _, true) => {
            include_bytes!("../../assets/mascots/mascot_pica_foryou_f3_light.svg")
        }
        (PicaPose::Ask, 0, false) => {
            include_bytes!("../../assets/mascots/mascot_pica_ask_f1.svg")
        }
        (PicaPose::Ask, 1, false) => {
            include_bytes!("../../assets/mascots/mascot_pica_ask_f2.svg")
        }
        (PicaPose::Ask, _, false) => {
            include_bytes!("../../assets/mascots/mascot_pica_ask_f3.svg")
        }
        (PicaPose::Ask, 0, true) => {
            include_bytes!("../../assets/mascots/mascot_pica_ask_f1_light.svg")
        }
        (PicaPose::Ask, 1, true) => {
            include_bytes!("../../assets/mascots/mascot_pica_ask_f2_light.svg")
        }
        (PicaPose::Ask, _, true) => {
            include_bytes!("../../assets/mascots/mascot_pica_ask_f3_light.svg")
        }
        (PicaPose::Library, 0, false) => {
            include_bytes!("../../assets/mascots/mascot_pica_library_f1.svg")
        }
        (PicaPose::Library, 1, false) => {
            include_bytes!("../../assets/mascots/mascot_pica_library_f2.svg")
        }
        (PicaPose::Library, _, false) => {
            include_bytes!("../../assets/mascots/mascot_pica_library_f3.svg")
        }
        (PicaPose::Library, 0, true) => {
            include_bytes!("../../assets/mascots/mascot_pica_library_f1_light.svg")
        }
        (PicaPose::Library, 1, true) => {
            include_bytes!("../../assets/mascots/mascot_pica_library_f2_light.svg")
        }
        (PicaPose::Library, _, true) => {
            include_bytes!("../../assets/mascots/mascot_pica_library_f3_light.svg")
        }
        (PicaPose::Trash, 0, false) => {
            include_bytes!("../../assets/mascots/mascot_pica_trash_f1.svg")
        }
        (PicaPose::Trash, 1, false) => {
            include_bytes!("../../assets/mascots/mascot_pica_trash_f2.svg")
        }
        (PicaPose::Trash, _, false) => {
            include_bytes!("../../assets/mascots/mascot_pica_trash_f3.svg")
        }
        (PicaPose::Trash, 0, true) => {
            include_bytes!("../../assets/mascots/mascot_pica_trash_f1_light.svg")
        }
        (PicaPose::Trash, 1, true) => {
            include_bytes!("../../assets/mascots/mascot_pica_trash_f2_light.svg")
        }
        (PicaPose::Trash, _, true) => {
            include_bytes!("../../assets/mascots/mascot_pica_trash_f3_light.svg")
        }
        (PicaPose::Sync, 0, false) => {
            include_bytes!("../../assets/mascots/mascot_pica_sync_f1.svg")
        }
        (PicaPose::Sync, 1, false) => {
            include_bytes!("../../assets/mascots/mascot_pica_sync_f2.svg")
        }
        (PicaPose::Sync, _, false) => {
            include_bytes!("../../assets/mascots/mascot_pica_sync_f3.svg")
        }
        (PicaPose::Sync, 0, true) => {
            include_bytes!("../../assets/mascots/mascot_pica_sync_f1_light.svg")
        }
        (PicaPose::Sync, 1, true) => {
            include_bytes!("../../assets/mascots/mascot_pica_sync_f2_light.svg")
        }
        (PicaPose::Sync, _, true) => {
            include_bytes!("../../assets/mascots/mascot_pica_sync_f3_light.svg")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL_ICONS: [UiIcon; 31] = [
        UiIcon::About,
        UiIcon::Api,
        UiIcon::Appearance,
        UiIcon::ArrowBack,
        UiIcon::ArrowForward,
        UiIcon::Engine,
        UiIcon::Calendar,
        UiIcon::Capture,
        UiIcon::Check,
        UiIcon::ChevronDown,
        UiIcon::ChevronRight,
        UiIcon::Close,
        UiIcon::Copy,
        UiIcon::Delete,
        UiIcon::Exposure,
        UiIcon::Floppy,
        UiIcon::ForYou,
        UiIcon::Keyboard,
        UiIcon::Library,
        UiIcon::Microphone,
        UiIcon::Pause,
        UiIcon::Play,
        UiIcon::Search,
        UiIcon::Settings,
        UiIcon::ShareImage,
        UiIcon::ShareMarkdown,
        UiIcon::SharePdf,
        UiIcon::ShareUpload,
        UiIcon::Sync,
        UiIcon::Edit,
        UiIcon::Collections,
    ];

    const ALL_POSES: [PicaPose; 6] = [
        PicaPose::Search,
        PicaPose::ForYou,
        PicaPose::Ask,
        PicaPose::Library,
        PicaPose::Trash,
        PicaPose::Sync,
    ];

    fn assert_svg(bytes: &[u8], label: &str) {
        assert!(!bytes.is_empty(), "{label} is empty");
        let text = std::str::from_utf8(bytes).expect("SVG must be valid UTF-8");
        assert!(text.contains("<svg"), "{label} missing <svg");
    }

    #[test]
    fn all_icons_resolve_to_valid_svg() {
        for pack in [IconPack::Classic, IconPack::DotMatrix] {
            for icon in ALL_ICONS {
                for selected in [true, false] {
                    assert_svg(
                        icon_bytes(pack, icon, selected),
                        &format!("{pack:?}/{icon:?}/{selected}"),
                    );
                }
            }
            for dock in [
                UiIcon::ForYou,
                UiIcon::Library,
                UiIcon::Search,
                UiIcon::Settings,
            ] {
                assert_ne!(
                    icon_bytes(pack, dock, true),
                    icon_bytes(pack, dock, false),
                    "{pack:?}/{dock:?} should have distinct outline twin"
                );
            }
        }
    }

    #[test]
    fn all_mascots_resolve_to_valid_svg_and_wrap_frames() {
        for pose in ALL_POSES {
            for frame in 0..3u8 {
                let dark = mascot_bytes(pose, frame, false);
                let light = mascot_bytes(pose, frame, true);
                assert_svg(dark, &format!("{pose:?}/f{frame}/dark"));
                assert_svg(light, &format!("{pose:?}/f{frame}/light"));
                assert_ne!(dark, light, "{pose:?}/f{frame} dark/light should differ");
                assert_eq!(mascot_bytes(pose, frame + 3, false), dark);
                assert_eq!(mascot_bytes(pose, frame + 3, true), light);
            }
        }
        assert_svg(PICA_BRAND_SVG, "PICA_BRAND_SVG");
    }

    #[test]
    fn transparent_brand_marks_match_theme_modes() {
        use crate::app::ThemeMode;

        assert_svg(PICA_BRAND_SVG, "PICA_BRAND_SVG");
        assert_svg(PICA_MARK_DARK_SVG, "PICA_MARK_DARK_SVG");
        assert_svg(PICA_MARK_LIGHT_SVG, "PICA_MARK_LIGHT_SVG");

        let dark = std::str::from_utf8(PICA_MARK_DARK_SVG).expect("dark mark UTF-8");
        let light = std::str::from_utf8(PICA_MARK_LIGHT_SVG).expect("light mark UTF-8");

        assert!(!dark.contains("<rect"), "dark mark must not contain <rect");
        assert!(
            !light.contains("<rect"),
            "light mark must not contain <rect"
        );
        assert!(dark.contains("#F5F5F7"), "dark mark must contain #F5F5F7");
        assert!(light.contains("#111111"), "light mark must contain #111111");
        assert!(dark.contains("#68686E"), "dark mark keeps plumage color");
        assert!(light.contains("#68686E"), "light mark keeps plumage color");
        assert!(dark.contains("#D71921"), "dark mark keeps capture dot");
        assert!(light.contains("#D71921"), "light mark keeps capture dot");

        assert_eq!(pica_brand_bytes(ThemeMode::Light), PICA_MARK_LIGHT_SVG);
        assert_eq!(pica_brand_bytes(ThemeMode::Dark), PICA_MARK_DARK_SVG);
        assert_eq!(pica_brand_bytes(ThemeMode::ExtraDark), PICA_MARK_DARK_SVG);
    }
}
