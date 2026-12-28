//! Color glyphs that need gradients and layers, which Swash does not draw.
use gpui::{FontFallbacks, FontRun, PlatformTextSystem, RenderGlyphParams, font, point, px};
use gpui_renderer_wgpu::CosmicTextSystem;
use std::borrow::Cow;

#[test]
fn a_colr_v1_glyph_keeps_its_place_gradient_and_layers() {
    let system = CosmicTextSystem::new_without_system_fonts("Splitty Color Test");
    let data = Cow::Borrowed(&include_bytes!("fonts/color.ttf")[..]);
    system.add_fonts(vec![data]).unwrap();
    let font_id = system.font_id(&font("Splitty Color Test")).unwrap();
    let params = RenderGlyphParams {
        font_id,
        glyph_id: system.glyph_for_char(font_id, 'm').unwrap(),
        font_size: px(50.),
        subpixel_variant: point(0, 0),
        scale_factor: 2.,
        is_emoji: true,
        subpixel_rendering: false,
        dilation: 0,
    };
    let bounds = system.glyph_raster_bounds(&params).unwrap();
    // 400 by 700 of 1000 units on the baseline, at 100 pixels per em.
    assert_eq!((bounds.origin.x.0, bounds.origin.y.0), (0, -70));
    assert_eq!((bounds.size.width.0, bounds.size.height.0), (40, 70));
    let (size, pixels) = system.rasterize_glyph(&params, bounds).unwrap();
    assert_eq!(size, bounds.size);
    let bgra = |x: usize, y: usize| {
        let at = (y * 40 + x) * 4;
        <[u8; 4]>::try_from(&pixels[at..at + 4]).unwrap()
    };
    // The lower half is blue; the layer covers only the left half.
    assert_eq!(bgra(30, 60), [255, 0, 0, 255]);
    assert_eq!(bgra(30, 10), [0, 0, 0, 0]);
    // The layer is red and fades towards the top.
    let [blue, green, red, alpha] = bgra(10, 68);
    assert!(red > 230 && green == 0 && blue < 25 && alpha == 255);
    let [_, _, red, high] = bgra(10, 5);
    assert!(red > 230 && (5..40).contains(&high), "{high}");
    let [_, _, red, low] = bgra(10, 30);
    assert!(red > 230 && (100..130).contains(&low), "{low}");
}

/// A character that several fonts have comes from the family named as fallback,
/// also when that family has symbols only.
#[test]
fn a_family_of_symbols_serves_as_a_fallback() {
    let system = CosmicTextSystem::new_without_system_fonts("Splitty Static Test");
    let fonts = [
        &include_bytes!("fonts/color.ttf")[..],
        include_bytes!("fonts/static.ttf"),
        include_bytes!("fonts/symbols.ttf"),
    ];
    system.add_fonts(fonts.map(Cow::Borrowed).to_vec()).unwrap();
    let mut face = font("Splitty Static Test");
    face.fallbacks = Some(FontFallbacks::from_fonts(vec![
        "Splitty Symbols Test".into(),
    ]));
    let primary = system.font_id(&face).unwrap();
    let run = FontRun {
        font_id: primary,
        len: "m✔".len(),
    };
    let layout = system.layout_line("m✔", px(20.), &[run]);
    let fonts: Vec<_> = layout.runs.iter().map(|run| run.font_id).collect();
    assert_eq!(fonts.len(), 2);
    assert_eq!(fonts[0], primary);
    assert!(!layout.runs[1].glyphs[0].is_emoji, "not the color font's");
    // Such a family is still no font of its own.
    assert!(system.font_id(&font("Splitty Symbols Test")).is_err());
}
