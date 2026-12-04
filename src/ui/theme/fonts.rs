//! Layer 2 — bundled font bytes and role-based [`iced::Font`] constants.
//!
//! All fonts are SIL OFL-1.1 and bundled from their upstream repos
//! (see `THIRD_PARTY_NOTICES.md`). The family names used below are the
//! *exact* names embedded in each font's name table (name ID 16 when
//! present, otherwise name ID 1), which is how Iced 0.14's fontdb layer
//! resolves `FontFamily::Name` queries.

use iced::font::{Family, Font, Stretch, Style as FontStyle, Weight};

/// Geist Regular — UI body, labels, controls (family name `Geist`).
pub const GEIST_REGULAR: &[u8] = include_bytes!("../../../assets/fonts/geist/Geist-Regular.ttf");
/// Geist SemiBold — UI emphasis (embedded family `Geist`, weight 600).
pub const GEIST_SEMIBOLD: &[u8] = include_bytes!("../../../assets/fonts/geist/Geist-SemiBold.ttf");
/// Geist Mono Regular — data, IDs, metrics (family name `Geist Mono`).
pub const GEIST_MONO_REGULAR: &[u8] =
    include_bytes!("../../../assets/fonts/geist-mono/GeistMono-Regular.ttf");
/// Geist Mono Medium — mono emphasis (embedded family `Geist Mono`, weight 500).
pub const GEIST_MONO_MEDIUM: &[u8] =
    include_bytes!("../../../assets/fonts/geist-mono/GeistMono-Medium.ttf");
/// Doto Medium — static display face, >=28px. The original variable
/// `Doto[ROND,wght]` was rejected by fontdb (its default instance is Black/900
/// with family name `Doto Black`), so this static instance pins wght=500 and
/// declares family `Doto` / subfamily `Medium` (name IDs 1/2/16/17) — the exact
/// match for [`DISPLAY_FONT`]. Derived offline (fontTools instancer) from the
/// OFL-1.1 oliverlalan/Doto original; OFL permits modified versions.
pub const DOTO_MEDIUM: &[u8] = include_bytes!("../../../assets/fonts/doto/Doto-Medium.ttf");
/// Newsreader Italic (16pt optical) — editorial long-form prose
/// (embedded family name `Newsreader 16pt`).
pub const NEWSREADER_ITALIC: &[u8] =
    include_bytes!("../../../assets/fonts/newsreader/Newsreader-Italic.ttf");

/// Every bundled font, in registration order for
/// [`iced::application::Application::font`].
pub const ALL_FONTS: &[&[u8]] = &[
    GEIST_REGULAR,
    GEIST_SEMIBOLD,
    GEIST_MONO_REGULAR,
    GEIST_MONO_MEDIUM,
    DOTO_MEDIUM,
    NEWSREADER_ITALIC,
];

/// Builds a font reference against an exact embedded family name.
const fn font(name: &'static str, weight: Weight, style: FontStyle) -> Font {
    Font {
        family: Family::Name(name),
        weight,
        stretch: Stretch::Normal,
        style,
    }
}

/// UI family — Geist Regular (body, labels, controls).
pub const UI_FONT: Font = font("Geist", Weight::Normal, FontStyle::Normal);
/// UI emphasis — Geist weight 600 (same embedded family).
pub const UI_FONT_SEMIBOLD: Font = font("Geist", Weight::Semibold, FontStyle::Normal);
/// Mono family — Geist Mono Regular (data, IDs, metrics).
pub const MONO_FONT: Font = font("Geist Mono", Weight::Normal, FontStyle::Normal);
/// Mono emphasis — Geist Mono weight 500 (same embedded family).
pub const MONO_FONT_MEDIUM: Font = font("Geist Mono", Weight::Medium, FontStyle::Normal);
/// Display family — Doto weight 500 (design budget: 400-500, only >=28px).
pub const DISPLAY_FONT: Font = font("Doto", Weight::Medium, FontStyle::Normal);
/// Editorial family — Newsreader Italic; embedded name is `Newsreader 16pt`.
pub const EDITORIAL_FONT: Font = font("Newsreader 16pt", Weight::Normal, FontStyle::Italic);

#[cfg(test)]
mod tests {
    use super::*;

    /// TrueType/OTF header check: `\x00\x01\x00\x00`, `OTTO`, `true`, or `ttcf`.
    fn assert_sfnt_header(bytes: &[u8], label: &str) {
        let magic = &bytes[..4];
        assert!(
            magic == b"\x00\x01\x00\x00"
                || magic == b"OTTO"
                || magic == b"true"
                || magic == b"ttcf",
            "{label}: invalid TTF/OTF header {magic:02x?}"
        );
    }

    /// True if the bytes contain `text` encoded as UTF-16BE (name-table form).
    fn contains_utf16be(haystack: &[u8], text: &str) -> bool {
        let needle: Vec<u8> = text
            .encode_utf16()
            .flat_map(|unit| unit.to_be_bytes())
            .collect();
        haystack.windows(needle.len()).any(|w| w == needle)
    }

    #[test]
    fn all_bundled_fonts_have_valid_sfnt_headers() {
        assert_eq!(ALL_FONTS.len(), 6);
        for bytes in ALL_FONTS {
            assert!(bytes.len() > 50_000, "bundled font unexpectedly small");
            assert_sfnt_header(bytes, "bundled font");
        }
    }

    #[test]
    fn embedded_family_names_match_font_constants() {
        // FontFamily::Name queries resolve against name ID 16, falling back
        // to name ID 1 — exactly the strings the constants above use.
        assert!(contains_utf16be(GEIST_REGULAR, "Geist"));
        assert!(contains_utf16be(GEIST_SEMIBOLD, "Geist"));
        assert!(contains_utf16be(GEIST_MONO_REGULAR, "Geist Mono"));
        assert!(contains_utf16be(GEIST_MONO_MEDIUM, "Geist Mono"));
        assert!(contains_utf16be(DOTO_MEDIUM, "Doto"));
        assert!(contains_utf16be(DOTO_MEDIUM, "Medium"));
        assert!(contains_utf16be(NEWSREADER_ITALIC, "Newsreader 16pt"));
    }

    #[test]
    fn font_constants_use_expected_families_and_weights() {
        let family = |f: Font| match f.family {
            Family::Name(name) => name.to_string(),
            _ => "<system>".to_string(),
        };
        assert_eq!(family(UI_FONT), "Geist");
        assert_eq!(UI_FONT.weight, Weight::Normal);
        assert_eq!(family(UI_FONT_SEMIBOLD), "Geist");
        assert_eq!(UI_FONT_SEMIBOLD.weight, Weight::Semibold);
        assert_eq!(family(MONO_FONT), "Geist Mono");
        assert_eq!(family(MONO_FONT_MEDIUM), "Geist Mono");
        assert_eq!(MONO_FONT_MEDIUM.weight, Weight::Medium);
        assert_eq!(family(DISPLAY_FONT), "Doto");
        assert_eq!(DISPLAY_FONT.weight, Weight::Medium);
        assert_eq!(family(EDITORIAL_FONT), "Newsreader 16pt");
        assert_eq!(EDITORIAL_FONT.style, FontStyle::Italic);
    }
}
