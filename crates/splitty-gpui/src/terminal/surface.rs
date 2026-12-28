//! What a pane shows of a terminal, as a view of its own. A frame lays out and
//! paints the whole window, so output costs one only where somebody sees it:
//!
//! - Other parts of the window ask a terminal for things that output does not
//!   change, also while it is out of sight. A window redraws with every entity
//!   that its last frame has read, so output tells only this view, which
//!   nobody reads but the frame that shows it.
//! - A terminal without news keeps its pixels.
//! - Agents at work write at different instants, several times a second each.
//!   Terminals that nobody uses show their output at the same instants.
use super::*;

/// The time between two frames for a flood of output of the terminal in use.
/// Two frames may follow each other at once, so that the echo of a key does not
/// wait because of something that the program has put out just before.
const IN_USE: Duration = Duration::from_millis(16);
/// The others show their output at multiples of this. The signs of working
/// programs move at every second one.
pub(crate) const TOGETHER: Duration = Duration::from_micros(62_500);
/// How long a program that answers some input counts as used: the pointer can
/// scroll one that does not have the keyboard.
const ANSWERS: Duration = Duration::from_secs(1);

/// The time that everything which moves in steps counts from.
pub(crate) fn since_start(now: Instant) -> Duration {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    now.saturating_duration_since(*START.get_or_init(|| now))
}

/// How long it is to the next multiple of `step`.
pub(crate) fn until_next(step: Duration, now: Instant) -> Duration {
    let rest = step.as_nanos() - since_start(now).as_nanos() % step.as_nanos();
    Duration::from_nanos(u64::try_from(rest).unwrap_or(1))
}

pub(crate) struct Surface {
    terminal: WeakEntity<Terminal>,
    /// The terminal had the keyboard in the last frame.
    focused: bool,
    answers_until: Option<Instant>,
    /// When output was shown the last time and the time before.
    shown: [Option<Instant>; 2],
    /// Output waits for its frame.
    waits: bool,
    _in_use: Option<Task<()>>,
    _changes: Subscription,
}

/// The views whose output is shown in the next common frame.
#[derive(Default)]
struct Together(Vec<WeakEntity<Surface>>);
impl Global for Together {}

impl Surface {
    pub(super) fn new(terminal: &Entity<Terminal>, cx: &mut Context<Self>) -> Self {
        Self {
            terminal: terminal.downgrade(),
            focused: false,
            answers_until: None,
            shown: [None; 2],
            waits: false,
            _in_use: None,
            _changes: cx.observe(terminal, |_, _, cx| cx.notify()),
        }
    }

    /// The program has put something out, which `answers` an input.
    pub(super) fn output(&mut self, answers: bool, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        if answers {
            self.answers_until = Some(now + ANSWERS);
            return self.show(cx);
        }
        if self.waits {
            return;
        }
        if !self.focused && self.answers_until.is_none_or(|until| until <= now) {
            return self.join(now, cx);
        }
        let next = self.shown[1].map(|shown| shown + 2 * IN_USE);
        let Some(next) = next.filter(|next| *next > now) else {
            return self.show(cx);
        };
        self.waits = true;
        self._in_use = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(next - now).await;
            let _ = this.update(cx, Self::show_waiting);
        }));
    }

    fn join(&mut self, now: Instant, cx: &mut Context<Self>) {
        self.waits = true;
        let this = cx.weak_entity();
        let waiting = &mut cx.default_global::<Together>().0;
        waiting.push(this);
        if waiting.len() > 1 {
            return;
        }
        cx.spawn(async move |_, cx| {
            cx.background_executor()
                .timer(until_next(TOGETHER, now))
                .await;
            cx.update(|cx| {
                for surface in std::mem::take(&mut cx.default_global::<Together>().0) {
                    let _ = surface.update(cx, Self::show_waiting);
                }
            });
        })
        .detach();
    }

    fn show_waiting(&mut self, cx: &mut Context<Self>) {
        // A frame can have shown it meanwhile.
        if self.waits {
            self.show(cx);
        }
    }

    fn show(&mut self, cx: &mut Context<Self>) {
        self.waits = false;
        self.shown = [Some(cx.background_executor().now()), self.shown[0]];
        cx.notify();
    }
}

impl Render for Surface {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.waits = false;
        let Some(terminal) = self.terminal.upgrade() else {
            return Empty.into_any_element();
        };
        terminal.update(cx, |terminal, cx| {
            self.focused = terminal.focus.is_focused(window) && window.is_window_active();
            terminal.render(window, cx).into_any_element()
        })
    }
}

impl Terminal {
    /// The view for a place that has the size of the terminal.
    pub(crate) fn surface(&self) -> impl IntoElement {
        let fill = StyleRefinement::default().size_full();
        self.surface.clone().cached(fill)
    }

    /// The view as a part of another one that changes the terminal while it
    /// is drawn itself.
    pub(crate) fn part(&self) -> impl IntoElement {
        self.surface.clone()
    }
}
