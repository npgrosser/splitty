use gpui::{
    Bounds, ContentMask, Corners, DevicePixels, PaintedPath, Quad, ScaledPixels, Scene, Shadow,
    point, px, rgb, size,
};
use gpui_renderer_wgpu::WgpuHeadlessRenderer;

fn rect(x: f32, y: f32, width: f32, height: f32) -> Bounds<ScaledPixels> {
    Bounds::new(
        point(ScaledPixels(x), ScaledPixels(y)),
        size(ScaledPixels(width), ScaledPixels(height)),
    )
}

fn opaque(bounds: Bounds<ScaledPixels>, color: u32) -> Quad {
    Quad {
        bounds,
        content_mask: ContentMask { bounds },
        background: rgb(color).into(),
        ..Default::default()
    }
}

// Upstream draws opaque rectangles in a pass of their own that does not blend.
// One that the frame cuts must not take that way, and leaving it out must not
// change which rectangle is in front.
#[test]
fn rectangles_inside_and_across_the_frame_keep_their_order() {
    let mut renderer = WgpuHeadlessRenderer::new().unwrap();
    let dimensions = size(DevicePixels(64), DevicePixels(64));
    let frame = rect(8., 8., 48., 48.);
    renderer.set_client_frame(frame, Corners::all(ScaledPixels(12.)));
    let mut scene = Scene::default();
    // The window's background, cut in all four corners.
    scene.insert_primitive(opaque(frame, 0xff0000));
    // Wholly inside, above the background.
    scene.insert_primitive(opaque(rect(24., 24., 16., 16.), 0x00ff00));
    // Cut in one corner, above both.
    scene.insert_primitive(opaque(rect(8., 8., 24., 24.), 0x0000ff));
    // Flush with a straight edge, clear of every corner.
    scene.insert_primitive(opaque(rect(48., 28., 8., 8.), 0xffffff));
    scene.finish();
    let image = renderer
        .render_scene_to_transparent_image(&scene, dimensions)
        .unwrap();
    let at = |x, y| image.get_pixel(x, y).0;
    for (x, y) in [(8, 8), (55, 8), (8, 55), (55, 55)] {
        assert_eq!(at(x, y)[3], 0, "corner {x},{y}");
    }
    assert_eq!(at(20, 48), [255, 0, 0, 255], "background");
    assert_eq!(at(36, 36), [0, 255, 0, 255], "inside, above the background");
    assert_eq!(at(28, 28), [0, 0, 255, 255], "cut, above the one inside");
    assert_eq!(at(55, 32), [255, 255, 255, 255], "flush with the edge");
    assert_eq!(at(60, 32)[3], 0, "outside the frame");

    // A clip can start inside a pixel, as where GPUI splits a rounded
    // rectangle into its middle and its corners. The pixel it covers last
    // counts, not one half a pixel further in.
    let mut corner = |content_mask: Bounds<ScaledPixels>| {
        let mut scene = Scene::default();
        scene.insert_primitive(Quad {
            content_mask: ContentMask {
                bounds: content_mask,
            },
            ..opaque(frame, 0xff0000)
        });
        scene.finish();
        renderer
            .render_scene_to_transparent_image(&scene, dimensions)
            .unwrap()
            .get_pixel(11, 11)
            .0[3]
    };
    let cut = corner(frame);
    assert!((1..255).contains(&cut), "on the rounded edge: {cut}");
    assert_eq!(corner(rect(11.464466, 11.464466, 41.07, 41.07)), cut);
    assert_eq!(corner(rect(11.45, 11.45, 0.95, 0.95)), cut);
}

// Real GPU readback: rounding only the window's background would leave
// the second opaque child quad visible in the corners.
#[test]
fn client_frame_clips_children_preserves_shadows_and_tracks_tiling() {
    let mut renderer = WgpuHeadlessRenderer::new().unwrap();
    let dimensions = size(DevicePixels(64), DevicePixels(64));
    let frame = Bounds::new(
        point(ScaledPixels(8.), ScaledPixels(8.)),
        size(ScaledPixels(48.), ScaledPixels(48.)),
    );
    let viewport = Bounds::new(
        point(ScaledPixels(0.), ScaledPixels(0.)),
        size(ScaledPixels(64.), ScaledPixels(64.)),
    );
    let mut scene = Scene::default();
    for color in [0xff0000, 0x0000ff] {
        scene.insert_primitive(Quad {
            bounds: viewport,
            content_mask: ContentMask { bounds: viewport },
            background: rgb(color).into(),
            ..Default::default()
        });
    }
    scene.finish();
    let draw = |renderer: &mut WgpuHeadlessRenderer, scene: &Scene| {
        renderer
            .render_scene_to_transparent_image(scene, dimensions)
            .unwrap()
    };
    renderer.set_client_frame(frame, Corners::all(ScaledPixels(12.)));
    let rounded = draw(&mut renderer, &scene);
    assert_eq!(rounded.get_pixel(8, 8).0[3], 0);
    assert_eq!(rounded.get_pixel(55, 55).0[3], 0);
    assert_eq!(rounded.get_pixel(32, 32).0, [0, 0, 255, 255]);
    assert_eq!(rounded.get_pixel(32, 8).0[3], 255);
    assert!(
        rounded.pixels().any(|p| p.0[3] > 0 && p.0[3] < 255),
        "antialiased silhouette"
    );

    // Paths go through a pipeline of their own.
    let mut builder = gpui::PathBuilder::fill();
    builder.move_to(point(gpui::px(0.), gpui::px(0.)));
    builder.line_to(point(gpui::px(64.), gpui::px(0.)));
    builder.line_to(point(gpui::px(64.), gpui::px(64.)));
    builder.line_to(point(gpui::px(0.), gpui::px(64.)));
    builder.close();
    let mask = ContentMask {
        bounds: Bounds::new(point(px(0.), px(0.)), size(px(64.), px(64.))),
    };
    let mut path_scene = Scene::default();
    path_scene.insert_primitive(PaintedPath::new(
        builder.build().unwrap(),
        1.,
        mask,
        rgb(0xffffff).into(),
    ));
    path_scene.finish();
    let path_image = draw(&mut renderer, &path_scene);
    assert_eq!(path_image.get_pixel(8, 8).0, [0, 0, 0, 0]);
    assert_eq!(path_image.get_pixel(32, 32).0, [255; 4]);

    renderer.set_client_frame(
        frame,
        Corners {
            top_left: ScaledPixels(0.),
            top_right: ScaledPixels(0.),
            bottom_left: ScaledPixels(12.),
            bottom_right: ScaledPixels(12.),
        },
    );
    let tiled = draw(&mut renderer, &scene);
    assert_eq!(tiled.get_pixel(8, 8).0[3], 255);
    assert_eq!(tiled.get_pixel(8, 55).0[3], 0);
    renderer.set_client_frame(frame, Corners::default());
    assert_eq!(draw(&mut renderer, &scene).get_pixel(8, 8).0[3], 255);

    renderer.set_client_frame(frame, Corners::all(ScaledPixels(12.)));
    let shadow = |shape: Bounds<ScaledPixels>, blur: f32, radius: f32, clips: &[_]| {
        let mut scene = Scene::default();
        for &bounds in clips {
            scene.insert_primitive(Shadow {
                order: Default::default(),
                blur_radius: ScaledPixels(blur),
                bounds: shape.dilate(ScaledPixels(blur * 3.)),
                corner_radii: Corners::default(),
                content_mask: ContentMask { bounds },
                color: rgb(0xffffff).into(),
                shape_bounds: shape,
                shape_corner_radii: Corners::all(ScaledPixels(radius)),
                inset: false.into(),
                pad: 0,
            });
        }
        scene.finish();
        scene
    };
    // The two shadows the window frame casts: one moved and drawn in, one
    // moved. Both are painted in the space around the frame and in its corners,
    // which meet in the middle of a window as small as its rounding.
    for (at, radius) in [(8., 12.), (20., 12.)] {
        let (side, end) = (64. - 2. * at, 64. - at);
        let frame = rect(at, at, side, side);
        renderer.set_client_frame(frame, Corners::all(ScaledPixels(radius)));
        let around = [
            rect(0., 0., 64., at),
            rect(0., end, 64., at),
            rect(0., at, at, side),
            rect(end, at, at, side),
            rect(at, at, radius, radius),
            rect(end - radius, at, radius, radius),
            rect(at, end - radius, radius, radius),
            rect(end - radius, end - radius, radius, radius),
        ];
        for (shape, blur) in [
            (rect(at + 1., at + 3., side - 2., side - 2.), 10.),
            (rect(at, at + 1., side, side), 3.),
        ] {
            let image = draw(&mut renderer, &shadow(shape, blur, radius, &around));
            let alpha = |x: f32, y: f32| image.get_pixel(x as u32, y as u32).0[3];
            let of = format!("{side} wide, blur {blur}");
            assert!(alpha(32., end + 2.) > 0, "{of}: below");
            assert!(alpha(at, at) > 0, "{of}: at the corner");
            // Nothing of it lies under the window, up to the rounded corner.
            for (x, y) in [
                (32., 32.),
                (32., end - 2.),
                (at + 5., at + 5.),
                (end - 6., end - 6.),
            ] {
                assert_eq!(alpha(x, y), 0, "{of}: at {x},{y}");
            }
        }
    }
    renderer.set_client_frame(frame, Corners::all(ScaledPixels(12.)));
    // A control in the corner casts its shadow inside the window only.
    let control = shadow(rect(10., 10., 16., 16.), 4., 4., &[viewport]);
    let control = draw(&mut renderer, &control);
    assert!(control.get_pixel(20, 28).0[3] > 0, "below the control");
    assert_eq!(control.get_pixel(8, 8).0[3], 0, "in the window's corner");
    assert_eq!(control.get_pixel(6, 20).0[3], 0, "beside the window");
    // So does a panel that nearly fills the window.
    for (margin, blur, moved) in [(8., 24., 8.), (1., 24., 8.), (0., 10., 2.)] {
        let side = 48. - 2. * margin;
        let shape = rect(8. + margin, 8. + margin + moved, side, side);
        let panel = draw(&mut renderer, &shadow(shape, blur, 4., &[viewport]));
        assert!(
            panel.get_pixel(32, 55).0[3] > 0,
            "under a panel {margin} in"
        );
        assert_eq!(panel.get_pixel(32, 57).0[3], 0, "below the window");
        assert_eq!(panel.get_pixel(8, 8).0[3], 0, "in the window's corner");
    }
}

#[test]
fn window_clipping_shaders_validate_for_all_transports() {
    let common = include_str!("../src/shaders.wgsl");
    let storage = include_str!("../src/shaders_storage.wgsl");
    for (source, caps) in [
        (
            format!("{common}\n{storage}"),
            naga::valid::Capabilities::empty(),
        ),
        (
            format!("{common}\n{}", include_str!("../src/shaders_webgl.wgsl")),
            naga::valid::Capabilities::empty(),
        ),
        (
            format!(
                "enable dual_source_blending;\n{common}\n{storage}\n{}",
                include_str!("../src/shaders_subpixel.wgsl")
            ),
            naga::valid::Capabilities::DUAL_SOURCE_BLENDING,
        ),
    ] {
        let module = naga::front::wgsl::parse_str(&source).unwrap();
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), caps)
            .validate(&module)
            .unwrap();
    }
}
