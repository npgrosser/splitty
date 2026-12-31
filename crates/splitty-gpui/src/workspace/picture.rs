//! One picture over the whole window: to scale, to zoom and to move. The chat
//! and the viewer panes open it.
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    ActiveTheme as _, Icon, Sizable as _,
};
use gpui_kit::{
    anchored, deferred, div, point, prelude::*, px, Animation, AnimationExt as _, AnyElement,
    Context, Keystroke, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    ObjectFit, PinchEvent, Pixels, Point, RenderImage, ScrollEvent, Size, Window,
};
mod taking;
use std::time::Duration;
use std::{cell::Cell, rc::Rc, sync::Arc};
pub(super) use taking::{take, take_in, take_menu, File, Take, Taken, Turn};

/// Up to eight screen pixels for one of the picture.
const CLOSEST: f32 = 8.;
/// A small picture does not fill the window by itself.
const FIT: f32 = 4.;
const STEP: f32 = 1.25;
const BUSY: &str = "One moment…";
pub(super) const FADE: Duration = Duration::from_millis(180);
const LOADING_AFTER: Duration = Duration::from_millis(150);

/// Size and place in the window, in window pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct View {
    /// The picture at one screen pixel for each of its own.
    pub natural: Size<f32>,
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

    pub fn scale(&self) -> f32 {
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
    pub fn replace(&mut self, natural: Size<f32>) {
        let ratio = self.natural.width / natural.width;
        self.natural = natural;
        self.scale = self.scale.map(|scale| scale * ratio);
    }
}

pub(super) struct Viewer {
    pub image: Arc<RenderImage>,
    /// What the picture replaces while it fades in.
    before: Option<Arc<RenderImage>>,
    /// The picture itself is on its way.
    pub loading: bool,
    /// Loaded for this viewer only.
    pub own: bool,
    pub view: View,
    /// Where the button went down and whether the pointer has moved since.
    press: Option<(Point<Pixels>, bool)>,
    pub note: Option<&'static str>,
    /// How saving or copying goes. It is apart from the picture, which can
    /// close meanwhile.
    taking: Rc<Cell<Option<&'static str>>>,
}

pub(super) fn natural(image: &RenderImage, window: &Window) -> Size<f32> {
    let scale = window.scale_factor();
    image.size(0).map(|side| (side.0 as f32 / scale).max(0.1))
}

fn plain(at: Point<Pixels>) -> Point<f32> {
    at.map(f32::from)
}

impl Viewer {
    pub fn new(image: Arc<RenderImage>, natural: Size<f32>, window: &Window) -> Self {
        Self {
            view: View {
                natural,
                room: window.viewport_size().map(f32::from),
                scale: None,
                offset: Point::default(),
            },
            image,
            before: None,
            loading: false,
            own: false,
            press: None,
            note: None,
            taking: Rc::default(),
        }
    }

    /// The picture itself instead of its preview.
    pub fn sharpen(&mut self, full: Arc<RenderImage>) {
        self.before = Some(std::mem::replace(&mut self.image, full));
        (self.own, self.loading) = (true, false);
    }

    pub fn settle(&mut self) {
        self.before = None;
    }
}

/// Over the preview, as clear as a picture that is still coming needs it. One
/// that comes at once shows no sign.
fn loading_sign(view: &View, cx: &gpui_kit::App) -> impl IntoElement {
    let (origin, size) = (view.origin(), view.size());
    let visible = |start: f32, length: f32, room: f32| {
        let (from, to) = (start.max(0.), (start + length).min(room));
        (from, (to - from).max(0.))
    };
    let (left, width) = visible(origin.x, size.width, view.room.width);
    let (top, height) = visible(origin.y, size.height, view.room.height);
    div()
        .debug_selector(|| "agent-picture-loading".into())
        .absolute()
        .left(px(left))
        .top(px(top))
        .w(px(width))
        .h(px(height))
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap_2()
                .px_4()
                .py_2()
                .rounded_full()
                .border_1()
                .border_color(cx.theme().border)
                .bg(cx.theme().background.opacity(0.92))
                .text_color(cx.theme().foreground)
                .child(
                    gpui_kit::component::spinner::Spinner::new()
                        .icon(Icon::new(IconName::Loader))
                        .with_size(px(18.)),
                )
                .child("Loading picture…"),
        )
        .with_animation(
            "picture-loading",
            Animation::new(LOADING_AFTER * 2),
            |sign, shown| sign.opacity((shown * 2. - 1.).max(0.)),
        )
}

/// A view that can show a picture over the window.
pub(super) trait Shows: Sized + 'static {
    fn viewer(&mut self) -> Option<&mut Viewer>;
    fn close_picture(&mut self, window: &mut Window, cx: &mut Context<Self>);

    /// Which of how many pictures this is, where others are beside it.
    fn picture_place(&self, _: &gpui_kit::App) -> Option<(usize, usize)> {
        None
    }

    /// The file of the open picture and a name for it. Absent where only a
    /// preview is left.
    fn picture_source(&mut self, cx: &mut Context<Self>) -> Option<(String, File)>;

    fn has_picture_source(&self) -> bool;

    fn picture_taken(&mut self, taken: Taken, cx: &mut Context<Self>);

    /// Saves or copies the open picture. It goes on when the picture closes.
    fn take_picture(&mut self, what: Take, cx: &mut Context<Self>) {
        if !what.works() {
            return;
        }
        let Some(taking) = self.viewer().map(|viewer| viewer.taking.clone()) else {
            return;
        };
        // One dialog at a time, also while the key is held.
        if taking.get() == Some(BUSY) {
            return;
        }
        if !self.has_picture_source() {
            return;
        }
        let Some((name, file)) = self.picture_source(cx) else {
            let taken = Taken::unreachable();
            taking.set(Some(taken.note()));
            return self.picture_taken(taken, cx);
        };
        taking.set(Some(BUSY));
        let work = take(name, file, what, cx);
        cx.spawn(async move |this, cx| {
            let taken = work.await;
            taking.set(taken.as_ref().map(Taken::note));
            let _ = this.update(cx, |this, cx| {
                if let Some(taken) = taken {
                    this.picture_taken(taken, cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Goes on to the picture beside it. The last one leads to the first.
    fn turn_picture(&mut self, _forward: bool, _: &mut Window, _: &mut Context<Self>) {}

    fn zoom_picture(&mut self, factor: Option<f32>, cx: &mut Context<Self>) {
        if let Some(Viewer { view, .. }) = self.viewer() {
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
    fn picture_key(
        &mut self,
        key: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.viewer().is_some() && key.modifiers == Modifiers::secondary_key(cx) {
            let what = match key.key.as_str() {
                "s" => Take::Save,
                "c" => Take::Copy,
                _ => return false,
            };
            self.take_picture(what, cx);
            return true;
        }
        if self.viewer().is_none() || !key.modifiers.is_subset_of(&Modifiers::shift()) {
            return false;
        }
        match key.key.as_str() {
            "escape" | "enter" | "space" => self.close_picture(window, cx),
            "+" | "=" => self.zoom_picture(Some(STEP), cx),
            "-" => self.zoom_picture(Some(1. / STEP), cx),
            "0" => self.zoom_picture(None, cx),
            "left" => self.turn_picture(false, window, cx),
            "right" => self.turn_picture(true, window, cx),
            _ => {}
        }
        true
    }

    fn picture_viewer(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let room = window.viewport_size();
        let place = self.picture_place(cx).filter(|(_, count)| *count > 1);
        let has_source = self.has_picture_source();
        let viewer = self.viewer()?;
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
            .children(viewer.before.clone().map(|before| {
                gpui_kit::img(before)
                    .absolute()
                    .size_full()
                    .object_fit(ObjectFit::Fill)
            }))
            .child({
                let image = gpui_kit::img(viewer.image.clone())
                    .absolute()
                    .size_full()
                    .object_fit(ObjectFit::Fill);
                match viewer.before {
                    Some(_) => image
                        .with_animation("picture-sharp", Animation::new(FADE), |image, shown| {
                            image.opacity(shown)
                        })
                        .into_any_element(),
                    None => image.into_any_element(),
                }
            });
        let loading = viewer.loading.then(|| loading_sign(&view, cx));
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
                    .when_some(place, |bar, (at, count)| {
                        bar.child(
                            button(
                                "picture-previous",
                                IconName::ChevronLeft,
                                "Previous picture",
                            )
                            .on_click(cx.listener(
                                |this, _, window, cx| this.turn_picture(false, window, cx),
                            )),
                        )
                        .child(
                            div()
                                .debug_selector(move || format!("picture-{}-of-{count}", at + 1))
                                .min_w(super::chrome_rems(46.))
                                .text_center()
                                .child(format!("{} / {count}", at + 1)),
                        )
                        .child(
                            button("picture-next", IconName::ChevronRight, "Next picture")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.turn_picture(true, window, cx)
                                })),
                        )
                    })
                    .children(viewer.taking.get().or(viewer.note).map(|note| {
                        div()
                            .px_1()
                            .text_color(cx.theme().muted_foreground)
                            .child(note)
                    }))
                    .child(button("picture-out", IconName::Minus, "Zoom out").on_click(
                        cx.listener(|this, _, _, cx| this.zoom_picture(Some(1. / STEP), cx)),
                    ))
                    .child(
                        div()
                            .min_w(super::chrome_rems(46.))
                            .text_center()
                            .child(percent),
                    )
                    .child(
                        button("picture-in", IconName::Plus, "Zoom in").on_click(
                            cx.listener(|this, _, _, cx| this.zoom_picture(Some(STEP), cx)),
                        ),
                    )
                    .child(
                        button("picture-fit", IconName::Maximize, "Fit to window")
                            .on_click(cx.listener(|this, _, _, cx| this.zoom_picture(None, cx))),
                    )
                    .when(has_source, |bar| {
                        bar.child(
                            button("picture-save", IconName::Download, "Save picture").on_click(
                                cx.listener(|this, _, _, cx| this.take_picture(Take::Save, cx)),
                            ),
                        )
                        .when(Take::Copy.works(), |bar| {
                            bar.child(
                                button("picture-copy", IconName::Copy, "Copy picture").on_click(
                                    cx.listener(|this, _, _, cx| this.take_picture(Take::Copy, cx)),
                                ),
                            )
                        })
                    })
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
                    if let Some(viewer) = this.viewer() {
                        viewer.press = Some((event.position, false));
                    }
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                let Some(viewer) = this.viewer() else {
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
                    let Some(viewer) = this.viewer() else {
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
                if let Some(viewer) = this.viewer() {
                    let by = f32::from(event.delta.pixel_delta(px(40.)).y);
                    let scale = viewer.view.scale() * (by / 480.).clamp(-1., 1.).exp();
                    viewer.view.zoom(scale, plain(event.position));
                    cx.notify();
                }
            }))
            .on_pinch(cx.listener(|this, event: &PinchEvent, _, cx| {
                cx.stop_propagation();
                if let Some(viewer) = this.viewer() {
                    let scale = viewer.view.scale() * (1. + event.delta).max(0.1);
                    viewer.view.zoom(scale, plain(event.position));
                    cx.notify();
                }
            }))
            .child(picture)
            .children(loading)
            .child(bar);
        let layer = anchored().position(point(px(0.), px(0.))).child(overlay);
        Some(
            deferred(layer)
                .with_priority(gpui_kit::base::POPUP_PRIORITY)
                .into_any_element(),
        )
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
