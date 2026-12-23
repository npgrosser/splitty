//! One picture over the whole window. The chat holds small previews, so the
//! file itself comes from the agent's host while the preview is on display.
use super::*;
use gpui_kit::{
    MouseMoveEvent, MouseUpEvent, ObjectFit, PinchEvent, RenderImage, ScrollEvent, Size,
};

/// Up to eight screen pixels for one of the picture.
const CLOSEST: f32 = 8.;
/// A small picture does not fill the window by itself.
const FIT: f32 = 4.;
const STEP: f32 = 1.25;

/// Where the full size of a picture comes from.
#[derive(Clone)]
pub(super) enum Source {
    /// Entry and key of a thumbnail in the history.
    History(String, String),
    /// Key of a picture in the draft.
    Draft(String),
    /// A message on its way. Nothing larger than its preview is left.
    Preview,
}

/// Size and place in the window, in window pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
struct View {
    /// The picture at one screen pixel for each of its own.
    natural: Size<f32>,
    room: Size<f32>,
    /// `None` follows the window.
    scale: Option<f32>,
    /// From the middle of the window to the middle of the picture.
    offset: Point<f32>,
}

impl View {
    fn fit(&self) -> f32 {
        let room = (self.room.width - 48.).max(1.) / self.natural.width;
        room.min((self.room.height - 112.).max(1.) / self.natural.height)
            .min(FIT)
    }

    fn scale(&self) -> f32 {
        self.scale.unwrap_or_else(|| self.fit())
    }

    fn size(&self) -> Size<f32> {
        self.natural.map(|side| side * self.scale())
    }

    fn origin(&self) -> Point<f32> {
        let size = self.size();
        Point {
            x: (self.room.width - size.width) / 2. + self.offset.x,
            y: (self.room.height - size.height) / 2. + self.offset.y,
        }
    }

    fn contains(&self, at: Point<f32>) -> bool {
        let (origin, size) = (self.origin(), self.size());
        (origin.x..origin.x + size.width).contains(&at.x)
            && (origin.y..origin.y + size.height).contains(&at.y)
    }

    /// The point of the picture at `at` stays there.
    fn zoom(&mut self, scale: f32, at: Point<f32>) {
        let fit = self.fit();
        let old = self.scale();
        let new = scale.clamp(fit.min(1.), fit.max(CLOSEST));
        let middle = Point {
            x: at.x - self.room.width / 2.,
            y: at.y - self.room.height / 2.,
        };
        self.offset = Point {
            x: middle.x - (middle.x - self.offset.x) * new / old,
            y: middle.y - (middle.y - self.offset.y) * new / old,
        };
        self.scale = (new != fit).then_some(new);
        self.drag(0., 0.);
    }

    /// A picture larger than the window reaches its edges, a smaller one stays
    /// in the middle.
    fn drag(&mut self, x: f32, y: f32) {
        let size = self.size();
        let spare = |size: f32, room: f32| ((size - room) / 2.).max(0.);
        let (h, v) = (
            spare(size.width, self.room.width),
            spare(size.height, self.room.height),
        );
        self.offset = Point {
            x: (self.offset.x + x).clamp(-h, h),
            y: (self.offset.y + y).clamp(-v, v),
        };
    }

    /// The same part of the picture in another resolution.
    fn replace(&mut self, natural: Size<f32>) {
        let ratio = self.natural.width / natural.width;
        self.natural = natural;
        self.scale = self.scale.map(|scale| scale * ratio);
    }
}

pub(super) struct Viewer {
    image: Arc<RenderImage>,
    /// Loaded for this viewer only.
    own: bool,
    view: View,
    /// Where the button went down and whether the pointer has moved since.
    press: Option<(Point<Pixels>, bool)>,
    note: Option<&'static str>,
    _load: Option<Task<()>>,
}

fn natural(image: &RenderImage, window: &Window) -> Size<f32> {
    let scale = window.scale_factor();
    image.size(0).map(|side| (side.0 as f32 / scale).max(0.1))
}

fn plain(at: Point<Pixels>) -> Point<f32> {
    at.map(f32::from)
}

impl Panel {
    pub(super) fn open_picture(
        &mut self,
        image: Arc<RenderImage>,
        full: Option<(u32, u32)>,
        source: Source,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_picture(window, cx);
        let bytes = match source {
            Source::Preview => None,
            Source::Draft(key) => self.draft_file(&key).map(|bytes| Task::ready(Some(bytes))),
            Source::History(entry, key) => {
                let (answer, picture) = tokio::sync::oneshot::channel();
                let request = Request::Picture(entry, key, answer);
                (self.frame.pictures && self.requests.try_send(request).is_ok())
                    .then(|| cx.background_spawn(async move { picture.await.ok()??.bytes() }))
            }
        };
        let loading = bytes.is_some();
        let sized = full.is_some();
        let natural_size = match full {
            Some((width, height)) => {
                let side = |side: u32| (side as f32 / window.scale_factor()).max(0.1);
                Size {
                    width: side(width),
                    height: side(height),
                }
            }
            // An older host does not tell the size. Whatever was made smaller
            // for the history fills the window.
            None => {
                let size = natural(&image, window);
                let reduced = loading && size.width.max(size.height) > 100.;
                size.map(|side| if reduced { side * 8. } else { side })
            }
        };
        let load = bytes.map(|bytes| {
            cx.spawn_in(window, async move |panel, cx| {
                let full = cx
                    .background_spawn(async move { media::full(&bytes.await?) })
                    .await;
                let _ = panel.update_in(cx, |panel, window, cx| {
                    let Some(viewer) = &mut panel.viewer else {
                        return;
                    };
                    viewer.note = full.is_none().then_some("Preview only");
                    if let Some(full) = full {
                        // At its known size the preview already had its place.
                        if !sized {
                            viewer.view.replace(natural(&full, window));
                        }
                        viewer.image = full;
                        viewer.own = true;
                    }
                    cx.notify();
                });
            })
        });
        self.viewer = Some(Viewer {
            view: View {
                natural: natural_size,
                room: window.viewport_size().map(f32::from),
                scale: None,
                offset: Point::default(),
            },
            image,
            own: false,
            press: None,
            note: Some(if loading {
                "Loading…"
            } else {
                "Preview only"
            }),
            _load: load,
        });
        self.focus.focus(window, cx);
        cx.notify();
    }

    pub(super) fn close_picture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(viewer) = self.viewer.take() else {
            return;
        };
        if viewer.own {
            cx.drop_image(viewer.image, Some(window));
        }
        // Words that were being written keep the keyboard, also when the agent
        // has asked something meanwhile.
        if self.has_focus(window, cx) && !self.draft.read(cx).value().is_empty() {
            self.focus_draft(window, cx);
        }
        self.refocus = true;
        cx.notify();
    }

    /// The picture covers the window, so it does not stay when the keyboard
    /// goes to another part of it.
    pub(super) fn leave_picture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if window.is_window_active() && !self.has_focus(window, cx) {
            self.close_picture(window, cx);
        }
    }

    fn zoom_picture(&mut self, factor: Option<f32>, cx: &mut Context<Self>) {
        if let Some(Viewer { view, .. }) = &mut self.viewer {
            let middle = Point {
                x: view.room.width / 2.,
                y: view.room.height / 2.,
            };
            let scale = factor.map_or_else(|| view.fit(), |factor| view.scale() * factor);
            view.zoom(scale, middle);
            cx.notify();
        }
    }

    /// Keys belong to the picture while it is open, except for shortcuts.
    pub(super) fn picture_key(
        &mut self,
        key: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.viewer.is_none() || !key.modifiers.is_subset_of(&Modifiers::shift()) {
            return false;
        }
        match key.key.as_str() {
            "escape" | "enter" | "space" => self.close_picture(window, cx),
            "+" | "=" => self.zoom_picture(Some(STEP), cx),
            "-" => self.zoom_picture(Some(1. / STEP), cx),
            "0" => self.zoom_picture(None, cx),
            _ => {}
        }
        true
    }

    pub(super) fn picture_viewer(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let room = window.viewport_size();
        let viewer = self.viewer.as_mut()?;
        viewer.view.room = room.map(f32::from);
        viewer.view.drag(0., 0.);
        let view = viewer.view;
        let (origin, size) = (view.origin(), view.size());
        let wide = size.width > view.room.width || size.height > view.room.height;
        let percent = format!("{:.0} %", view.scale() * 100.);
        let picture = div()
            .debug_selector(|| "agent-picture".into())
            .absolute()
            .left(px(origin.x))
            .top(px(origin.y))
            .w(px(size.width))
            .h(px(size.height))
            .child(
                gpui_kit::img(viewer.image.clone())
                    .size_full()
                    .object_fit(ObjectFit::Fill),
            );
        let button = |id: &'static str, icon: IconName, label: &'static str| {
            Button::new(id)
                .debug_selector(move || id.into())
                .ghost()
                .small()
                .icon(Icon::new(icon))
                .accessibility_label(label)
                .tooltip(label)
        };
        let bar = div()
            .absolute()
            .bottom(px(16.))
            .w_full()
            .flex()
            .justify_center()
            .child(
                div()
                    .occlude()
                    .flex()
                    .items_center()
                    .gap_1()
                    .px_2()
                    .py_1()
                    .rounded_lg()
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().background)
                    .text_sm()
                    .children(viewer.note.map(|note| {
                        div()
                            .px_1()
                            .text_color(cx.theme().muted_foreground)
                            .child(note)
                    }))
                    .child(button("picture-out", IconName::Minus, "Zoom out").on_click(
                        cx.listener(|this, _, _, cx| this.zoom_picture(Some(1. / STEP), cx)),
                    ))
                    .child(div().min_w(chrome_rems(46.)).text_center().child(percent))
                    .child(
                        button("picture-in", IconName::Plus, "Zoom in").on_click(
                            cx.listener(|this, _, _, cx| this.zoom_picture(Some(STEP), cx)),
                        ),
                    )
                    .child(
                        button("picture-fit", IconName::Maximize, "Fit to window")
                            .on_click(cx.listener(|this, _, _, cx| this.zoom_picture(None, cx))),
                    )
                    .child(button("picture-close", IconName::X, "Close").on_click(
                        cx.listener(|this, _, window, cx| this.close_picture(window, cx)),
                    )),
            );
        let overlay = div()
            .id("agent-picture-viewer")
            .w(room.width)
            .h(room.height)
            .overflow_hidden()
            .occlude()
            .bg(gpui_kit::black().opacity(0.86))
            .when(wide, |d| d.cursor_grab())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    if let Some(viewer) = &mut this.viewer {
                        viewer.press = Some((event.position, false));
                    }
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                let Some(viewer) = &mut this.viewer else {
                    return;
                };
                if event.pressed_button != Some(MouseButton::Left) {
                    viewer.press = None;
                    return;
                }
                let Some((from, moved)) = &mut viewer.press else {
                    return;
                };
                let by = plain(event.position - *from);
                // A click is rarely perfectly still.
                if *moved || by.x.hypot(by.y) > 4. {
                    (*from, *moved) = (event.position, true);
                    viewer.view.drag(by.x, by.y);
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, event: &MouseUpEvent, window, cx| {
                    let Some(viewer) = &mut this.viewer else {
                        return;
                    };
                    let Some((_, false)) = viewer.press.take() else {
                        return;
                    };
                    let at = plain(event.position);
                    let view = &mut viewer.view;
                    if !view.contains(at) {
                        return this.close_picture(window, cx);
                    }
                    // Between the whole picture and its details.
                    let fit = view.fit();
                    let near = if fit < 0.9 { 1. } else { fit * 2. };
                    view.zoom(if view.scale.is_none() { near } else { fit }, at);
                    cx.notify();
                }),
            )
            .on_scroll(cx.listener(|this, event: &ScrollEvent, _, cx| {
                cx.stop_propagation();
                if let Some(viewer) = &mut this.viewer {
                    let by = f32::from(event.delta.pixel_delta(px(40.)).y);
                    let scale = viewer.view.scale() * (by / 480.).clamp(-1., 1.).exp();
                    viewer.view.zoom(scale, plain(event.position));
                    cx.notify();
                }
            }))
            .on_pinch(cx.listener(|this, event: &PinchEvent, _, cx| {
                cx.stop_propagation();
                if let Some(viewer) = &mut this.viewer {
                    let scale = viewer.view.scale() * (1. + event.delta).max(0.1);
                    viewer.view.zoom(scale, plain(event.position));
                    cx.notify();
                }
            }))
            .child(picture)
            .child(bar);
        let layer = anchored().position(point(px(0.), px(0.))).child(overlay);
        Some(
            deferred(layer)
                .with_priority(gpui_kit::base::POPUP_PRIORITY)
                .into_any_element(),
        )
    }

    #[cfg(all(test, feature = "ui-test-support"))]
    pub(in crate::workspace) fn picture_state(&self) -> Option<(f32, Option<&'static str>)> {
        self.viewer.as_ref().map(|v| (v.view.scale(), v.note))
    }
}

#[cfg(test)]
mod tests {
    use super::{Point, Size, View, CLOSEST};

    fn view(width: f32, height: f32) -> View {
        View {
            natural: Size { width, height },
            room: Size {
                width: 1048.,
                height: 912.,
            },
            scale: None,
            offset: Point::default(),
        }
    }

    #[test]
    fn a_picture_fits_the_window_and_zooms_around_the_pointer() {
        let mut v = view(2000., 1000.);
        assert_eq!((v.scale(), v.origin().x), (0.5, 24.));
        assert_eq!(view(10., 10.).scale(), 4., "an icon stays an icon");
        let at = Point { x: 224., y: 306. };
        let shown = |v: &View| {
            let origin = v.origin();
            [(at.x - origin.x) / v.scale(), (at.y - origin.y) / v.scale()]
        };
        let before = shown(&v);
        v.zoom(2., at);
        let after = shown(&v);
        for (a, b) in before.iter().zip(after) {
            assert!((a - b).abs() < 0.01, "{before:?} {after:?}");
        }
        // Not past its edge, and not closer or smaller than useful.
        v.drag(9999., 9999.);
        assert_eq!(v.origin(), Point { x: 0., y: 0. });
        v.zoom(1000., at);
        assert_eq!(v.scale(), CLOSEST);
        v.zoom(0., at);
        assert_eq!((v.scale, v.offset), (None, Point::default()));
    }

    #[test]
    fn the_full_picture_takes_the_place_of_its_preview() {
        let mut v = view(500., 250.);
        v.zoom(4., Point { x: 100., y: 400. });
        let before = (v.origin(), v.size());
        v.replace(Size {
            width: 2000.,
            height: 1000.,
        });
        assert_eq!((v.origin(), v.size()), before);
        assert_eq!(v.scale(), 1.);
    }
}
