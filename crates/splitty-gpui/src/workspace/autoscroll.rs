//! Middle-click scrolling belongs to one mounted reading surface. The text
//! selection, wheel events and normal scrollbar all use the same scroll handle.
use super::*;
use gpui_kit::component::scroll::ScrollbarHandle;

pub(super) fn surface(
    id: impl Into<ElementId>,
    handle: &(impl ScrollbarHandle + Clone),
    content: impl IntoElement,
) -> impl IntoElement {
    div().id(id).size_full().child(Surface {
        handle: Rc::new(handle.clone()),
        content: content.into_any_element(),
    })
}

#[derive(IntoElement)]
struct Surface {
    handle: Rc<dyn ScrollbarHandle>,
    content: AnyElement,
}

#[derive(Default)]
struct State {
    active: Option<Gesture>,
}

struct Gesture {
    origin: Point<Pixels>,
    focus: FocusHandle,
    previous: Option<WeakFocusHandle>,
    _motion: Task<()>,
    _blur: Subscription,
    _activation: Subscription,
}

fn velocity(distance: Pixels, rem: Pixels) -> Pixels {
    // Half a rem of hand jitter is still. Ramp up to a bounded speed for
    // large documents, with fine control over the first few lines.
    let d = (f32::from(distance.abs()) / f32::from(rem) - 0.5).max(0.);
    rem * (d * (2. + d)).min(100.) * f32::from(distance).signum()
}

impl State {
    fn stop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(gesture) = self.active.take() {
            if gesture.focus.is_focused(window) {
                if let Some(previous) = gesture.previous.and_then(|focus| focus.upgrade()) {
                    previous.focus(window, cx);
                }
            }
            cx.notify();
        }
    }

    fn start(
        &mut self,
        origin: Point<Pixels>,
        handle: Rc<dyn ScrollbarHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let viewport = handle.viewport_bounds();
        let size = handle.content_size();
        if size.height <= viewport.size.height && size.width <= viewport.size.width {
            return;
        }
        let previous = window.focused(cx).map(|focus| focus.downgrade());
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let mut last = cx.background_executor().now();
        let motion = cx.spawn_in(window, async move |state, cx| loop {
            let executor = cx.background_executor();
            executor.timer(Duration::from_millis(16)).await;
            let now = executor.now();
            let elapsed = now.duration_since(last).as_secs_f32().min(0.05);
            last = now;
            let keep = state.update_in(cx, |state, window, cx| {
                let Some(gesture) = &state.active else {
                    return false;
                };
                if !gesture.focus.is_focused(window) || !window.is_window_active() {
                    state.stop(window, cx);
                    return false;
                }
                let delta = window.mouse_position() - origin;
                let old = handle.offset();
                let viewport = handle.viewport_bounds().size;
                let size = handle.content_size();
                let step = |at: Pixels, d, extent: Pixels| {
                    (at - velocity(d, window.rem_size()) * elapsed)
                        .clamp(-extent.max(px(0.)), px(0.))
                };
                let next = point(
                    step(old.x, delta.x, size.width - viewport.width),
                    step(old.y, delta.y, size.height - viewport.height),
                );
                if old != next {
                    handle.set_offset(next);
                    cx.notify();
                }
                true
            });
            if !matches!(keep, Ok(true)) {
                break;
            }
        });
        self.active = Some(Gesture {
            _blur: cx.on_blur(&focus, window, Self::stop),
            _activation: cx.observe_window_activation(window, |state, window, cx| {
                if !window.is_window_active() {
                    state.stop(window, cx);
                }
            }),
            origin,
            focus,
            previous,
            _motion: motion,
        });
        cx.notify();
    }
}

impl RenderOnce for Surface {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_state(cx, |_, _| State::default());
        let handle = self.handle;
        let area = div()
            .size_full()
            .relative()
            .overflow_hidden()
            .capture_any_mouse_down({
                let state = state.clone();
                let handle = handle.clone();
                move |event, window, cx| {
                    if state.read(cx).active.is_none() && event.button != MouseButton::Middle {
                        return;
                    }
                    window.prevent_default();
                    cx.stop_propagation();
                    state.update(cx, |state, cx| {
                        if state.active.is_some() {
                            state.stop(window, cx);
                        } else {
                            state.start(event.position, handle.clone(), window, cx);
                        }
                    });
                }
            })
            .child(self.content);
        let Some(gesture) = &state.read(cx).active else {
            return area;
        };
        let local = gesture.origin - handle.viewport_bounds().origin;
        let radius = window.rem_size();
        let icon = if handle.content_size().width > handle.viewport_bounds().size.width {
            IconName::Move
        } else {
            IconName::ChevronsUpDown
        };
        area.track_focus(&gesture.focus)
            .on_mouse_down_out({
                let state = state.clone();
                move |_, window, cx| state.update(cx, |state, cx| state.stop(window, cx))
            })
            .on_key_down({
                let state = state.clone();
                move |event, window, cx| {
                    if event.keystroke.key == "escape" {
                        cx.stop_propagation();
                        state.update(cx, |state, cx| state.stop(window, cx));
                    }
                }
            })
            .child(
                div()
                    .absolute()
                    .debug_selector(|| "autoscroll-anchor".into())
                    .left(local.x - radius)
                    .top(local.y - radius)
                    .size_8()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().popover)
                    .text_color(cx.theme().popover_foreground)
                    .child(Icon::new(icon).size_5()),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{px, velocity};

    #[test]
    fn motion_is_symmetric_scaled_and_bounded() {
        let rem = px(16.);
        assert_eq!(velocity(px(-7.), rem), px(0.));
        assert_eq!(velocity(px(8.), rem), px(0.));
        assert!(velocity(px(10.), rem) > px(0.));
        assert!(velocity(px(10.), rem) < velocity(px(12.), rem));
        assert_eq!(velocity(px(-20.), rem), -velocity(px(20.), rem));
        assert_eq!(velocity(px(20.), rem), velocity(px(10.), rem / 2.) * 2.);
        assert_eq!(velocity(px(8000.), rem), rem * 100.);
    }
}

#[cfg(all(test, feature = "ui-test-support"))]
mod view_tests {
    use super::{surface, ScrollbarHandle};
    use gpui_kit::{
        base::text::{TextView, TextViewState},
        div, point,
        prelude::*,
        px, size, uniform_list, AppContext, Context, Entity, FocusHandle, Modifiers, MouseButton,
        TestAppContext, UniformListScrollHandle, Window,
    };
    use std::time::Duration;

    struct Reader {
        other: FocusHandle,
        source: UniformListScrollHandle,
        text: Entity<TextViewState>,
        markdown: bool,
    }

    impl Render for Reader {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let content = if self.markdown {
                surface(
                    "rendered",
                    self.text.read(cx).list_state(),
                    TextView::new(&self.text).scrollable(true).size_full(),
                )
                .into_any_element()
            } else {
                let list = uniform_list("lines", 100, |range, _, _| {
                    range.map(|i| div().h_6().child(i.to_string())).collect()
                })
                .track_scroll(&self.source)
                .size_full();
                surface("source", &self.source, list).into_any_element()
            };
            div().size_full().track_focus(&self.other).child(content)
        }
    }

    #[test]
    fn middle_click_scrolls_source_and_markdown_only_while_active() {
        let mut app = TestAppContext::single();
        app.update(gpui_kit::init);
        let source = UniformListScrollHandle::new();
        let text = app.new(|cx| {
            TextViewState::markdown(&"A paragraph.\n\n".repeat(100), cx).scrollable(true)
        });
        let rendered = app.update(|cx| text.read(cx).list_state().clone());
        let other = app.update(|cx| cx.focus_handle());
        let reader = app.new(|_| Reader {
            other: other.clone(),
            source: source.clone(),
            text,
            markdown: false,
        });
        let (_, window) = app.add_window_view({
            let reader = reader.clone();
            move |window, cx| gpui_kit::base::Root::new(reader, window, cx)
        });
        window.simulate_resize(size(px(400.), px(300.)));
        window.update(|window, cx| {
            window.activate_window();
            window.draw(cx).clear(cx);
        });
        for handle in [&source as &dyn ScrollbarHandle, &rendered] {
            let at = handle.viewport_bounds().center();
            window.simulate_mouse_down(at, MouseButton::Middle, Modifiers::default());
            window.simulate_mouse_up(at, MouseButton::Middle, Modifiers::default());
            assert!(window.debug_bounds("autoscroll-anchor").is_some());
            let initial = handle.offset().y;
            for distance in [3., 90.] {
                window.simulate_mouse_move(
                    at + point(px(0.), px(distance)),
                    None,
                    Modifiers::default(),
                );
                window.executor().advance_clock(Duration::from_millis(100));
                window.run_until_parked();
                assert_eq!(
                    f32::from(initial - handle.offset().y) > 0.,
                    distance > 3.,
                    "{initial:?} -> {:?} at {distance}px from anchor {at:?}",
                    handle.offset()
                );
            }
            if window.update(|_, cx| reader.read(cx).markdown) {
                window.deactivate_window();
            } else {
                window.simulate_click(at, Modifiers::default());
            }
            let stopped = handle.offset();
            window.executor().advance_clock(Duration::from_millis(100));
            window.run_until_parked();
            assert!(window.debug_bounds("autoscroll-anchor").is_none());
            assert_eq!(handle.offset(), stopped);
            if window.update(|_, cx| reader.read(cx).markdown) {
                break;
            }
            window.simulate_mouse_down(at, MouseButton::Middle, Modifiers::default());
            window.simulate_mouse_up(at, MouseButton::Middle, Modifiers::default());
            assert!(window.debug_bounds("autoscroll-anchor").is_some());
            window.update(|window, cx| other.focus(window, cx));
            window.executor().advance_clock(Duration::from_millis(32));
            window.run_until_parked();
            window.update(|window, cx| window.draw(cx).clear(cx));
            assert!(window.debug_bounds("autoscroll-anchor").is_none());
            window.update(|window, cx| {
                assert!(other.is_focused(window));
                reader.update(cx, |reader, cx| {
                    reader.markdown = true;
                    cx.notify();
                });
            });
            window.update(|window, cx| window.draw(cx).clear(cx));
        }
    }
}
