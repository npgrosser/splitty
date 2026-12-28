//! The text system: the Android system fonts, and a fallback for families that
//! are not installed.
//!
//! The font database of cosmic-text scans the desktop font directories, not
//! `/system/fonts`, so the system fonts are added here. GPUI panics when neither
//! the requested family nor any family in its fallback stack is installed, and
//! Android installs none of the desktop families, so an unknown family resolves
//! to the system UI font.

use std::{borrow::Cow, path::Path, sync::Arc};

use anyhow::Result;
use gpui::{
    Bounds, DevicePixels, Font, FontFallbacks, FontId, FontMetrics, FontRun, GlyphId, Hsla,
    LineLayout, MissingGlyphSink, Pixels, PlatformTextSystem, RenderGlyphParams, Size,
    TextRenderingMode,
};
use gpui_renderer_wgpu::CosmicTextSystem;
use memmap2::Mmap;

/// The family that unknown families and `.SystemUIFont` resolve to.
const SYSTEM_UI_FAMILY: &str = "Roboto";

/// The virtual family name that GPUI uses for the platform's UI font.
const SYSTEM_UI_FONT: &str = ".SystemUIFont";

/// The symbols of "Noto Sans Symbols 2" that no Android font has, or only the
/// emoji font. Licensed under `fonts/OFL.txt`.
const SYMBOLS: &[u8] = include_bytes!("../../fonts/NotoSansSymbols2-Subset.ttf");

/// The families asked for a character that the requested one lacks, before any
/// other. The emoji font also has characters that programs use as plain
/// symbols, such as `✔`, and would come first.
const SYMBOL_FAMILIES: [&str; 2] = ["Noto Sans Symbols 2", "Noto Sans Symbols"];

/// System fonts that the text system loads. Files that a device lacks are skipped.
const SYSTEM_FONTS: &[&str] = &[
    // Core UI fonts
    "/system/fonts/Roboto-Regular.ttf",
    "/system/fonts/Roboto-Bold.ttf",
    "/system/fonts/Roboto-Italic.ttf",
    "/system/fonts/Roboto-BoldItalic.ttf",
    "/system/fonts/Roboto-Medium.ttf",
    "/system/fonts/Roboto-Light.ttf",
    "/system/fonts/Roboto-Thin.ttf",
    "/system/fonts/RobotoFlex-Regular.ttf",
    // Monospace
    "/system/fonts/DroidSans.ttf",
    "/system/fonts/DroidSans-Bold.ttf",
    "/system/fonts/DroidSansMono.ttf",
    "/system/fonts/RobotoMono-Regular.ttf",
    // Noto Sans, for wide Unicode coverage
    "/system/fonts/NotoSans-Regular.ttf",
    "/system/fonts/NotoSans-Bold.ttf",
    "/system/fonts/NotoSans-Italic.ttf",
    "/system/fonts/NotoSans-BoldItalic.ttf",
    "/system/fonts/NotoSansCJK-Regular.ttc",
    "/system/fonts/NotoSansDevanagari-Regular.otf",
    "/system/fonts/NotoSansArabic-Regular.ttf",
    "/system/fonts/NotoSansHebrew-Regular.ttf",
    "/system/fonts/NotoSansThai-Regular.ttf",
    // Symbols
    "/system/fonts/NotoSansSymbols-Regular-Subsetted.ttf",
    // Emoji and flags
    "/system/fonts/NotoColorEmoji.ttf",
    "/system/fonts/NotoColorEmojiFlags.ttf",
    // Serif fallback
    "/system/fonts/NotoSerif-Regular.ttf",
    "/system/fonts/NotoSerif-Bold.ttf",
];

/// Returns the text system with the Android system fonts loaded.
pub(super) fn text_system() -> Arc<dyn PlatformTextSystem> {
    let system = Arc::new(CosmicTextSystem::new(SYSTEM_UI_FAMILY));
    let mut fonts: Vec<Cow<'static, [u8]>> = Vec::new();
    for path in SYSTEM_FONTS {
        match map_font(Path::new(path)) {
            Ok(map) => {
                log::debug!("mapped system font {path} ({} bytes)", map.len());
                fonts.push(Cow::Borrowed(keep_mapped(map)));
            }
            Err(error) => log::debug!("skipping system font {path}: {error}"),
        }
    }
    if fonts.is_empty() {
        log::warn!("no system fonts were found in /system/fonts");
    }
    fonts.push(Cow::Borrowed(SYMBOLS));
    if let Err(error) = system.add_fonts(fonts) {
        log::warn!("failed to add the system fonts: {error:#}");
    }
    Arc::new(SystemFontFallback(system))
}

/// Maps a font file read-only.
fn map_font(path: &Path) -> std::io::Result<Mmap> {
    let file = std::fs::File::open(path)?;
    // SAFETY: the mapping is private and read-only. System font files sit on a
    // read-only partition, so nothing truncates them while the mapping exists.
    unsafe { Mmap::map(&file) }
}

/// Keeps a font mapping for the life of the process and returns its bytes.
///
/// The text system reads glyphs out of its fonts on demand, so only the pages
/// that a lookup touches become resident. Reading the files into memory would
/// put tens of megabytes on the heap.
fn keep_mapped(map: Mmap) -> &'static [u8] {
    let map: &'static Mmap = Box::leak(Box::new(map));
    &map[..]
}

/// `font` with the symbol families behind its own fallbacks.
fn with_symbols(font: &Font) -> Font {
    let mut font = font.clone();
    let mut families =
        (font.fallbacks.as_ref()).map_or_else(Vec::new, |own| own.fallback_list().to_vec());
    families.extend(SYMBOL_FAMILIES.map(String::from));
    font.fallbacks = Some(FontFallbacks::from_fonts(families));
    font
}

/// Forwards every call to the Cosmic text system. Symbols come from the symbol
/// fonts, and an unknown family resolves to the system UI font.
struct SystemFontFallback(Arc<CosmicTextSystem>);

impl PlatformTextSystem for SystemFontFallback {
    fn add_fonts(&self, fonts: Vec<Cow<'static, [u8]>>) -> Result<()> {
        self.0.add_fonts(fonts)
    }

    fn set_missing_glyph_sink(&self, sink: Option<Arc<dyn MissingGlyphSink>>) {
        self.0.set_missing_glyph_sink(sink)
    }

    fn all_font_names(&self) -> Vec<String> {
        self.0.all_font_names()
    }

    fn font_id(&self, descriptor: &Font) -> Result<FontId> {
        let descriptor = &with_symbols(descriptor);
        match self.0.font_id(descriptor) {
            Ok(font_id) => Ok(font_id),
            Err(error) if descriptor.family != SYSTEM_UI_FONT => {
                let mut system_font = descriptor.clone();
                system_font.family = SYSTEM_UI_FONT.into();
                match self.0.font_id(&system_font) {
                    Ok(font_id) => {
                        log::warn!(
                            "font family {:?} is not installed ({error:#}); using the system font",
                            descriptor.family
                        );
                        Ok(font_id)
                    }
                    Err(_) => Err(error),
                }
            }
            Err(error) => Err(error),
        }
    }

    fn prewarm_fonts(&self, font_ids: &[FontId]) {
        self.0.prewarm_fonts(font_ids)
    }

    fn font_metrics(&self, font_id: FontId) -> FontMetrics {
        self.0.font_metrics(font_id)
    }

    fn typographic_bounds(&self, font_id: FontId, glyph_id: GlyphId) -> Result<Bounds<f32>> {
        self.0.typographic_bounds(font_id, glyph_id)
    }

    fn advance(&self, font_id: FontId, glyph_id: GlyphId) -> Result<Size<f32>> {
        self.0.advance(font_id, glyph_id)
    }

    fn glyph_for_char(&self, font_id: FontId, ch: char) -> Option<GlyphId> {
        self.0.glyph_for_char(font_id, ch)
    }

    fn glyph_raster_bounds(&self, params: &RenderGlyphParams) -> Result<Bounds<DevicePixels>> {
        self.0.glyph_raster_bounds(params)
    }

    fn rasterize_glyph(
        &self,
        params: &RenderGlyphParams,
        raster_bounds: Bounds<DevicePixels>,
    ) -> Result<(Size<DevicePixels>, Vec<u8>)> {
        self.0.rasterize_glyph(params, raster_bounds)
    }

    fn layout_line(&self, text: &str, font_size: Pixels, runs: &[FontRun]) -> LineLayout {
        self.0.layout_line(text, font_size, runs)
    }

    fn recommended_rendering_mode(&self, font_id: FontId, font_size: Pixels) -> TextRenderingMode {
        self.0.recommended_rendering_mode(font_id, font_size)
    }

    fn glyph_dilation_for_color(&self, color: Hsla) -> u8 {
        self.0.glyph_dilation_for_color(color)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An unknown family resolves to the same font as the system UI font.
    #[test]
    fn unknown_family_resolves_to_the_system_font() {
        let text_system = text_system();
        let system = text_system
            .font_id(&gpui::font(SYSTEM_UI_FONT))
            .expect("the system UI font resolves");
        let unknown = text_system
            .font_id(&gpui::font("Not An Installed Family"))
            .expect("an unknown family falls back to the system font");
        assert_eq!(unknown, system);
    }
    /// Symbols of terminal programs are plain ones, and emoji are colored.
    #[test]
    fn symbols_and_emoji_have_a_font_each() {
        let text_system = text_system();
        let font_id = text_system.font_id(&gpui::font("Roboto")).expect("Roboto");
        let glyph = |text: &str| {
            let run = FontRun {
                font_id,
                len: text.len(),
            };
            let line = text_system.layout_line(text, gpui::px(16.), &[run]);
            line.runs[0].glyphs[0].clone()
        };
        for symbol in ["⏵", "⏸", "⏺", "⎿", "✔", "✳", "✻", "☐", "⚠", "⠋"] {
            let glyph = glyph(symbol);
            assert!(glyph.id.0 != 0 && !glyph.is_emoji, "{symbol}");
        }
        for emoji in ["🚀", "✅", "❌"] {
            let glyph = glyph(emoji);
            assert!(glyph.id.0 != 0 && glyph.is_emoji, "{emoji}");
        }
    }
}
