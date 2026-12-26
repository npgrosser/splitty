//! Signs that a program is still working, in tabs, the drawer and the chat,
//! and that a surface waits for its content.
//! An agent can work for hours. A sign that moves with every frame would lay
//! out and draw the whole window all that time, so these move in steps.
use super::chrome_rems;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{
    canvas, div, point, prelude::*, px, Animation, AnimationExt as _, AnyElement, App, Bounds,
    ContentMask, Context, Div, Hsla, IntoElement, Path, PathBuilder, Pixels, Rems, ScrollHandle,
    SharedString, Task, Window,
};
use std::{
    cell::Cell,
    rc::Rc,
    sync::OnceLock,
    time::{Duration, Instant},
};

const STEP: Duration = Duration::from_millis(125);
const SPOKES: usize = 8;
/// Steps for a round of the ring, half as fast as the spokes.
const RING_STEPS: usize = 16;

/// All signs change at the same instants and share the frame for it.
struct Clock {
    _tick: Task<()>,
}

fn since_start(now: Instant) -> Duration {
    static START: OnceLock<Instant> = OnceLock::new();
    now.saturating_duration_since(*START.get_or_init(|| now))
}

impl Clock {
    fn new(cx: &mut Context<Self>) -> Self {
        let _tick = cx.spawn(async move |this, cx| loop {
            let executor = cx.background_executor().clone();
            let passed = since_start(executor.now()).as_nanos() % STEP.as_nanos();
            let rest = STEP.as_nanos() - passed;
            let rest = Duration::from_nanos(u64::try_from(rest).unwrap_or(1));
            executor.timer(rest).await;
            if this.update(cx, |_, cx| cx.notify()).is_err() {
                break;
            }
        });
        Self { _tick }
    }

    /// Steps since the start. The clock runs while its sign is on display.
    fn read(window: &mut Window, cx: &mut App) -> usize {
        if cx.reduce_motion() {
            return 0;
        }
        window.use_keyed_state("working-clock", cx, |_, cx| Self::new(cx));
        let steps = since_start(cx.background_executor().now()).as_nanos() / STEP.as_nanos();
        usize::try_from(steps).unwrap_or_default()
    }
}

/// A glyph that brightens and fades.
#[derive(IntoElement)]
pub(super) struct Pulse {
    pub glyph: Div,
    pub period: Duration,
    pub low: f32,
}

fn brightness(step: usize, period: Duration, low: f32) -> f32 {
    let steps = usize::try_from(period.as_nanos() / STEP.as_nanos()).unwrap_or(1);
    let phase = (step % steps.max(1)) as f32 / steps.max(1) as f32;
    low + (1. - low) * (1. + (phase * std::f32::consts::TAU).cos()) / 2.
}

impl RenderOnce for Pulse {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let step = Clock::read(window, cx);
        self.glyph.opacity(brightness(step, self.period, self.low))
    }
}

/// Spokes around a centre. The brightest one goes round and the others fade
/// behind it: eight equal spokes that turn by an eighth look the same.
#[derive(IntoElement)]
pub(super) struct Turning {
    pub size: Pixels,
    pub color: Hsla,
}

/// How bright a spoke is, clockwise from the top.
fn spoke(at: usize, step: usize) -> f32 {
    let behind = (step + SPOKES - at) % SPOKES;
    1. - 0.82 * behind as f32 / (SPOKES - 1) as f32
}

fn paint_spokes(bounds: Bounds<Pixels>, color: Hsla, step: Option<usize>, window: &mut Window) {
    #[cfg(all(test, feature = "ui-test-support"))]
    painted::note(painted::Sign::Rays, color);
    let (centre, size) = (bounds.center(), bounds.size.width);
    for at in 0..SPOKES {
        let angle = at as f32 / SPOKES as f32 * std::f32::consts::TAU;
        let end = |far: f32| {
            point(
                centre.x + size * (far * angle.sin()),
                centre.y - size * (far * angle.cos()),
            )
        };
        let mut line = PathBuilder::stroke(size * 0.1);
        line.move_to(end(0.24));
        line.line_to(end(0.44));
        if let Ok(path) = line.build() {
            window.paint_path(path, color.opacity(step.map_or(1., |step| spoke(at, step))));
        }
    }
}

/// The ring after so many steps, clockwise. A quarter of it stays open.
fn ring(bounds: Bounds<Pixels>, step: usize) -> Option<Path> {
    use std::f32::consts::TAU;
    let (centre, size) = (bounds.center(), bounds.size.width);
    let radius = size * 0.38;
    let at = |angle: f32| {
        point(
            centre.x + radius * angle.sin(),
            centre.y - radius * angle.cos(),
        )
    };
    let start = (step % RING_STEPS) as f32 / RING_STEPS as f32 * TAU;
    let mut line = PathBuilder::stroke(size * 0.1);
    line.move_to(at(start));
    let end = at(start + 0.75 * TAU);
    line.arc_to(point(radius, radius), px(0.), true, true, end);
    line.build().ok()
}

fn paint_ring(bounds: Bounds<Pixels>, color: Hsla, step: Option<usize>, window: &mut Window) {
    if let Some(path) = ring(bounds, step.unwrap_or_default()) {
        #[cfg(all(test, feature = "ui-test-support"))]
        painted::note(painted::Sign::Ring, color);
        window.paint_path(path, color);
    }
}

/// The signs that were painted. Tests cannot read paths from the window.
#[cfg(all(test, feature = "ui-test-support"))]
pub(super) mod painted {
    use super::Hsla;
    use std::cell::RefCell;

    #[derive(Clone, Copy, Debug, PartialEq)]
    pub enum Sign {
        Rays,
        Ring,
    }

    thread_local! {
        static SIGNS: RefCell<Vec<(Sign, Hsla)>> = const { RefCell::new(Vec::new()) };
    }

    pub(super) fn note(sign: Sign, color: Hsla) {
        SIGNS.with_borrow_mut(|signs| signs.push((sign, color)));
    }

    /// Those since the last call.
    pub fn take() -> Vec<(Sign, Hsla)> {
        SIGNS.take()
    }
}

/// The step to paint, or none where nothing may move.
fn turning(window: &mut Window, cx: &mut App) -> Option<usize> {
    let step = Clock::read(window, cx);
    (!cx.reduce_motion()).then_some(step)
}

impl RenderOnce for Turning {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let step = turning(window, cx);
        canvas(
            |_, _, _| (),
            move |bounds, (), window, _| paint_spokes(bounds, self.color, step, window),
        )
        .size(self.size)
        .flex_none()
    }
}

/// Where a sign belongs that another view paints.
pub(super) type Place = Rc<Cell<Option<Bounds<Pixels>>>>;

/// Room for the sign of [`RingAt`] in a view that is slow to lay out.
pub(super) fn ring_room(size: Rems, place: Place) -> impl IntoElement {
    canvas(
        move |bounds, _, _| place.set(Some(bounds)),
        |_, (), _, _| (),
    )
    .size(size)
    .flex_none()
}

/// A running tool: an open ring that turns slowly. It belongs in the room of
/// a view that is painted before this one, as far as `clip` shows it.
#[derive(IntoElement)]
pub(super) struct RingAt {
    pub place: Place,
    pub clip: ScrollHandle,
    pub color: Hsla,
}

impl RenderOnce for RingAt {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let step = turning(window, cx);
        canvas(
            |_, _, _| (),
            move |_, (), window, _| {
                if let Some(bounds) = self.place.get() {
                    let mask = ContentMask {
                        bounds: self.clip.bounds(),
                    };
                    window.with_content_mask(Some(mask), |window| {
                        paint_ring(bounds, self.color, step, window);
                    });
                }
            },
        )
        .absolute()
        .size_0()
    }
}

/// What is over before this would only flicker.
const SOON: Duration = Duration::from_millis(150);

/// Shows something once it has been due for a moment.
#[derive(IntoElement)]
pub(super) struct Later {
    pub id: &'static str,
    pub what: AnyElement,
}

impl RenderOnce for Later {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let due = window.use_keyed_state(self.id, cx, |_, cx| {
            cx.spawn(async move |due, cx| {
                cx.background_executor().timer(SOON).await;
                let _ = due.update(cx, |due, cx| {
                    *due = true;
                    cx.notify();
                });
            })
            .detach();
            false
        });
        div().when(*due.read(cx), |place| place.child(self.what))
    }
}

/// What a surface waits for, in its middle. The time goes on when only the
/// words change.
#[derive(IntoElement)]
pub(super) struct Wait(pub SharedString);

impl RenderOnce for Wait {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let color = cx.theme().muted_foreground;
        let sign = div()
            .debug_selector(|| "wait".into())
            .flex()
            .items_center()
            .gap_2()
            .text_size(chrome_rems(12.))
            .text_color(color)
            .child(Turning {
                size: px(16.),
                color,
            })
            .child(self.0)
            .with_animation("wait-shown", Animation::new(SOON), |sign, shown| {
                sign.opacity(shown)
            });
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .child(Later {
                id: "wait",
                what: sign.into_any_element(),
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{black, size, PaintedPath};

    #[test]
    fn a_pulse_starts_bright_and_returns_after_its_period() {
        let period = STEP * 16;
        assert_eq!(brightness(0, period, 0.4), 1.);
        assert!((brightness(8, period, 0.4) - 0.4).abs() < 1e-6);
        assert_eq!(brightness(16, period, 0.4), 1.);
        // A period below one step stays bright.
        assert_eq!(brightness(3, STEP / 2, 0.4), 1.);
    }
    #[test]
    fn every_step_of_the_turning_sign_looks_different() {
        let look = |step| (0..SPOKES).map(|at| spoke(at, step)).collect::<Vec<_>>();
        for step in 0..SPOKES {
            assert_eq!(spoke(step, step), 1.);
            assert_ne!(look(step), look((step + 1) % SPOKES));
        }
    }
    #[test]
    fn the_ring_goes_round_its_centre_and_a_quarter_stays_open() {
        use std::f32::consts::TAU;
        let bounds = Bounds::new(point(px(10.), px(20.)), size(px(100.), px(100.)));
        for step in 0..RING_STEPS {
            let start = step as f32 / RING_STEPS as f32;
            let path = ring(bounds, step).unwrap();
            let mask = ContentMask { bounds };
            let (mut paints, mut curves, mut tiles) = (Vec::new(), Vec::new(), Vec::new());
            PaintedPath::new(path, 1., mask, black().into()).append_to(
                &mut paints,
                &mut curves,
                &mut tiles,
            );
            // How far round from its start each part of the ring is.
            let mut parts = Vec::new();
            for end in curves.iter().flat_map(|curve| [curve.p0, curve.p1]) {
                let (x, y) = (end.x - 60., end.y - 70.);
                assert!((32. ..=44.).contains(&x.hypot(y)), "{step}: {x} {y}");
                parts.push((x.atan2(-y) / TAU - start + 0.01).rem_euclid(1.));
            }
            assert!(parts.iter().all(|part| *part < 0.77), "{step}");
            for third in [0., 0.25, 0.5] {
                let covered = third..third + 0.26;
                assert!(parts.iter().any(|part| covered.contains(part)), "{step}");
            }
        }
    }
}
