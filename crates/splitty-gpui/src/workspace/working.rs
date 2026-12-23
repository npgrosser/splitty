//! Signs that a program is still working, in tabs, the drawer and the chat.
//! An agent can work for hours. A sign that moves with every frame would lay
//! out and draw the whole window all that time, so these move in steps.
use gpui_kit::{
    component::{Icon, IconName, Sizable as _},
    prelude::*,
    App, Context, Div, Hsla, IntoElement, Pixels, Task, Window,
};
use std::{
    sync::OnceLock,
    time::{Duration, Instant},
};

const STEP: Duration = Duration::from_millis(125);
const TURN: usize = 8;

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

/// A turning loader.
#[derive(IntoElement)]
pub(super) struct Turning {
    pub size: Pixels,
    pub color: Hsla,
}

impl RenderOnce for Turning {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let step = Clock::read(window, cx) % TURN;
        let angle = step as f32 / TURN as f32 * std::f32::consts::TAU;
        Icon::new(IconName::Loader)
            .with_size(self.size)
            .text_color(self.color)
            .rotate(gpui_kit::radians(angle))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pulse_starts_bright_and_returns_after_its_period() {
        let period = STEP * 16;
        assert_eq!(brightness(0, period, 0.4), 1.);
        assert!((brightness(8, period, 0.4) - 0.4).abs() < 1e-6);
        assert_eq!(brightness(16, period, 0.4), 1.);
        // A period below one step stays bright.
        assert_eq!(brightness(3, STEP / 2, 0.4), 1.);
    }
}
