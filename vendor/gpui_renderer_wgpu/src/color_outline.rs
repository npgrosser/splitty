//! Draws the color glyphs that Swash cannot: COLR version 1, the gradients and
//! layers of the emoji font that Android ships since version 13.
use skrifa::{
    FontRef, GlyphId, MetadataProvider,
    color::{
        Brush, ColorGlyphFormat, ColorPainter, ColorPalettes, ColorStop, CompositeMode, Extend,
        Transform,
    },
    instance::{LocationRef, Size},
    metrics::BoundingBox,
    outline::{DrawSettings, OutlinePen},
    raw::types::Point as FontPoint,
};
use swash::{
    scale::image::{Content, Image},
    zeno::Placement,
};
use tiny_skia::{
    BlendMode, Color, FillRule, GradientStop, LinearGradient, Mask, Paint, Path, PathBuilder,
    Pixmap, PixmapPaint, Point, PremultipliedColorU8, RadialGradient, Rect, Shader, SpreadMode,
    SweepGradient,
};

/// Larger than any glyph that text shows; guards against odd font data.
const MAX_SIDE: f32 = 2048.;

/// Renders `glyph` of face `index` in `data` at `size` pixels per em, moved by
/// `offset` pixels. `None` if the face has no such glyph in version 1.
pub(crate) fn render(
    data: &[u8],
    index: u32,
    glyph: u16,
    size: f32,
    offset: (f32, f32),
) -> Option<Image> {
    let font = FontRef::from_index(data, index).ok()?;
    let glyph = GlyphId::from(glyph);
    let color = (font.color_glyphs()).get_with_format(glyph, ColorGlyphFormat::ColrV1)?;
    let location = LocationRef::default();
    let bounds = color
        .bounding_box(location, Size::unscaled())
        .or_else(|| em_box(&font, glyph))?;
    let scale = size / f32::from(font.metrics(Size::unscaled(), location).units_per_em);
    // Font units grow upwards, pixels downwards.
    let left = (bounds.x_min * scale + offset.0).floor();
    let top = (-bounds.y_max * scale + offset.1).floor();
    let width = (bounds.x_max * scale + offset.0).ceil() - left;
    let height = (-bounds.y_min * scale + offset.1).ceil() - top;
    if !(1. ..=MAX_SIDE).contains(&width) || !(1. ..=MAX_SIDE).contains(&height) {
        return None;
    }
    let colors = ColorPalettes::new(&font)
        .get(0)
        .map_or_else(Vec::new, |palette| {
            let rgba = |color: &skrifa::color::Color| {
                Color::from_rgba8(color.red, color.green, color.blue, color.alpha)
            };
            palette.colors().iter().map(rgba).collect()
        });
    let mut canvas = Canvas {
        font,
        colors,
        transforms: vec![tiny_skia::Transform::from_row(
            scale,
            0.,
            0.,
            -scale,
            offset.0 - left,
            offset.1 - top,
        )],
        clips: Vec::new(),
        layers: vec![(
            Pixmap::new(width as u32, height as u32)?,
            BlendMode::SourceOver,
        )],
    };
    color.paint(location, &mut canvas).ok()?;
    let (pixmap, _) = canvas.layers.into_iter().next()?;
    let straight = |pixel: &PremultipliedColorU8| {
        let color = pixel.demultiply();
        [color.red(), color.green(), color.blue(), color.alpha()]
    };
    Some(Image {
        content: Content::Color,
        placement: Placement {
            left: left as i32,
            top: -top as i32,
            width: width as u32,
            height: height as u32,
        },
        data: pixmap.pixels().iter().flat_map(straight).collect(),
        ..Image::default()
    })
}

/// The box of a glyph whose font states none.
fn em_box(font: &FontRef<'_>, glyph: GlyphId) -> Option<BoundingBox> {
    let location = LocationRef::default();
    let metrics = font.metrics(Size::unscaled(), location);
    let advance = font
        .glyph_metrics(Size::unscaled(), location)
        .advance_width(glyph)?;
    Some(BoundingBox {
        x_min: 0.,
        y_min: metrics.descent,
        x_max: advance,
        y_max: metrics.ascent,
    })
}

struct Canvas<'a> {
    font: FontRef<'a>,
    colors: Vec<Color>,
    transforms: Vec<tiny_skia::Transform>,
    /// Every clip already holds the ones below it.
    clips: Vec<Mask>,
    /// The image and the layers above it, each with how it is merged down.
    layers: Vec<(Pixmap, BlendMode)>,
}

impl Canvas<'_> {
    fn transform(&self) -> tiny_skia::Transform {
        self.transforms.last().copied().unwrap_or_default()
    }

    fn outline(&self, glyph: GlyphId) -> Option<Path> {
        let mut pen = Pen(PathBuilder::new());
        let settings = DrawSettings::unhinted(Size::unscaled(), LocationRef::default());
        let outline = self.font.outline_glyphs().get(glyph)?;
        outline.draw(settings, &mut pen).ok()?;
        pen.0.finish()
    }

    fn clip(&mut self, path: Option<Path>) {
        let (pixmap, _) = &self.layers[0];
        let (width, height) = (pixmap.width(), pixmap.height());
        let mut mask = match self.clips.last() {
            Some(mask) => mask.clone(),
            None => {
                let mut all = Mask::new(width, height).expect("the size of the image");
                all.data_mut().fill(u8::MAX);
                all
            }
        };
        match path {
            Some(path) => mask.intersect_path(&path, FillRule::Winding, true, self.transform()),
            // An empty outline lets nothing through.
            None => mask.clear(),
        }
        self.clips.push(mask);
    }

    fn color(&self, index: u16, alpha: f32) -> Color {
        // An index outside the palette means the color of the text, which a
        // colored sprite does not know.
        let mut color = (self.colors.get(usize::from(index)).copied())
            .unwrap_or_else(|| Color::from_rgba8(128, 128, 128, 255));
        color.apply_opacity(alpha.clamp(0., 1.));
        color
    }

    fn stops(&self, stops: &[ColorStop]) -> Vec<GradientStop> {
        stops
            .iter()
            .map(|stop| GradientStop::new(stop.offset, self.color(stop.palette_index, stop.alpha)))
            .collect()
    }

    fn shader(&self, brush: Brush<'_>, transform: tiny_skia::Transform) -> Option<Shader<'static>> {
        let at = |point: FontPoint<f32>| Point::from_xy(point.x, point.y);
        match brush {
            Brush::Solid {
                palette_index,
                alpha,
            } => Some(Shader::SolidColor(self.color(palette_index, alpha))),
            Brush::LinearGradient {
                p0,
                p1,
                color_stops,
                extend,
            } => LinearGradient::new(
                at(p0),
                at(p1),
                self.stops(color_stops),
                spread(extend),
                transform,
            ),
            // Normalized stops can lead to a negative radius, which starts at
            // the center instead.
            Brush::RadialGradient {
                c0,
                r0,
                c1,
                r1,
                color_stops,
                extend,
            } => RadialGradient::new(
                at(c0),
                r0.max(0.),
                at(c1),
                r1.max(0.),
                self.stops(color_stops),
                spread(extend),
                transform,
            ),
            // The angles run clockwise on a canvas that grows downwards.
            Brush::SweepGradient {
                c0,
                start_angle,
                end_angle,
                color_stops,
                extend,
            } => SweepGradient::new(
                Point::from_xy(c0.x, -c0.y),
                start_angle,
                end_angle,
                self.stops(color_stops),
                spread(extend),
                transform.pre_scale(1., -1.),
            ),
        }
    }

    /// Fills `path`, or everything inside the clip, with `brush`.
    fn draw(&mut self, path: Option<&Path>, brush: Brush<'_>, brush_transform: Option<Transform>) {
        let transform = self.transform();
        let shaded = match brush_transform {
            Some(inner) => transform.pre_concat(matrix(inner)),
            None => transform,
        };
        // Gradients take their transform within that of the shape.
        let Some(back) = transform.invert() else {
            return;
        };
        let clip = self.clips.last();
        let shape = path.is_some();
        let within = if shape {
            back.pre_concat(shaded)
        } else {
            shaded
        };
        let Some(shader) = self.shader(brush, within) else {
            return;
        };
        let paint = Paint {
            shader,
            anti_alias: true,
            ..Paint::default()
        };
        let (pixmap, _) = self.layers.last_mut().expect("the image itself");
        match path {
            Some(path) => pixmap.fill_path(path, &paint, FillRule::Winding, transform, clip),
            None => {
                let (width, height) = (pixmap.width() as f32, pixmap.height() as f32);
                if let Some(all) = Rect::from_xywh(0., 0., width, height) {
                    pixmap.fill_rect(all, &paint, tiny_skia::Transform::identity(), clip);
                }
            }
        }
    }
}

impl ColorPainter for Canvas<'_> {
    fn push_transform(&mut self, transform: Transform) {
        let next = self.transform().pre_concat(matrix(transform));
        self.transforms.push(next);
    }

    fn pop_transform(&mut self) {
        self.transforms.pop();
    }

    fn push_clip_glyph(&mut self, glyph: GlyphId) {
        let path = self.outline(glyph);
        self.clip(path);
    }

    fn push_clip_box(&mut self, bounds: BoundingBox) {
        let (left, bottom) = (bounds.x_min, bounds.y_min);
        let rect = Rect::from_ltrb(left, bottom, bounds.x_max, bounds.y_max);
        self.clip(rect.map(PathBuilder::from_rect));
    }

    fn pop_clip(&mut self) {
        self.clips.pop();
    }

    fn fill(&mut self, brush: Brush<'_>) {
        self.draw(None, brush, None);
    }

    fn fill_glyph(&mut self, glyph: GlyphId, transform: Option<Transform>, brush: Brush<'_>) {
        if let Some(path) = self.outline(glyph) {
            self.draw(Some(&path), brush, transform);
        }
    }

    fn push_layer(&mut self, mode: CompositeMode) {
        let (pixmap, _) = &self.layers[0];
        let layer = Pixmap::new(pixmap.width(), pixmap.height()).expect("the size of the image");
        self.layers.push((layer, blend(mode)));
    }

    fn pop_layer(&mut self) {
        if self.layers.len() < 2 {
            return;
        }
        let (layer, blend_mode) = self.layers.pop().expect("a layer above the image");
        let paint = PixmapPaint {
            blend_mode,
            ..PixmapPaint::default()
        };
        let clip = self.clips.last();
        let (below, _) = self.layers.last_mut().expect("the image itself");
        below.draw_pixmap(
            0,
            0,
            layer.as_ref(),
            &paint,
            tiny_skia::Transform::identity(),
            clip,
        );
    }
}

struct Pen(PathBuilder);

impl OutlinePen for Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.move_to(x, y);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.0.line_to(x, y);
    }
    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        self.0.quad_to(cx, cy, x, y);
    }
    fn curve_to(&mut self, ax: f32, ay: f32, bx: f32, by: f32, x: f32, y: f32) {
        self.0.cubic_to(ax, ay, bx, by, x, y);
    }
    fn close(&mut self) {
        self.0.close();
    }
}

fn matrix(matrix: Transform) -> tiny_skia::Transform {
    tiny_skia::Transform::from_row(
        matrix.xx, matrix.yx, matrix.xy, matrix.yy, matrix.dx, matrix.dy,
    )
}

fn spread(extend: Extend) -> SpreadMode {
    match extend {
        Extend::Repeat => SpreadMode::Repeat,
        Extend::Reflect => SpreadMode::Reflect,
        _ => SpreadMode::Pad,
    }
}

fn blend(mode: CompositeMode) -> BlendMode {
    use CompositeMode as Font;
    match mode {
        Font::Clear => BlendMode::Clear,
        Font::Src => BlendMode::Source,
        Font::Dest => BlendMode::Destination,
        Font::DestOver => BlendMode::DestinationOver,
        Font::SrcIn => BlendMode::SourceIn,
        Font::DestIn => BlendMode::DestinationIn,
        Font::SrcOut => BlendMode::SourceOut,
        Font::DestOut => BlendMode::DestinationOut,
        Font::SrcAtop => BlendMode::SourceAtop,
        Font::DestAtop => BlendMode::DestinationAtop,
        Font::Xor => BlendMode::Xor,
        Font::Plus => BlendMode::Plus,
        Font::Screen => BlendMode::Screen,
        Font::Overlay => BlendMode::Overlay,
        Font::Darken => BlendMode::Darken,
        Font::Lighten => BlendMode::Lighten,
        Font::ColorDodge => BlendMode::ColorDodge,
        Font::ColorBurn => BlendMode::ColorBurn,
        Font::HardLight => BlendMode::HardLight,
        Font::SoftLight => BlendMode::SoftLight,
        Font::Difference => BlendMode::Difference,
        Font::Exclusion => BlendMode::Exclusion,
        Font::Multiply => BlendMode::Multiply,
        Font::HslHue => BlendMode::Hue,
        Font::HslSaturation => BlendMode::Saturation,
        Font::HslColor => BlendMode::Color,
        Font::HslLuminosity => BlendMode::Luminosity,
        _ => BlendMode::SourceOver,
    }
}
