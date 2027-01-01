//! What the assistant shows: what it hears, what it works on, what it has told
//! the user and what waits for them, and its marks where it is at work. None of
//! that lies large on a terminal for good. It is an island that the user can
//! move, a small pill unless there is something to read or to write, or it is
//! in the pinned drawer.
use super::acts::{Ground, MARKED};
use super::mode::{Agrees, Ask, Ear, Mode};
use super::*;
use crate::voice::Voice;
use gpui_kit::base::Selectable as _;
use gpui_kit::component::input::Textarea;
use splitty_client_core::assistant::{
    Action, Goal, Goals, Outcome, Scene, Shot, Stage, Target, Told, View,
};
use splitty_client_core::external_links::WebUrl;
use splitty_voice::settings::{Place, Spot};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Instant;

/// The island while it is open, and the panel with all messages.
const WIDE: f32 = 320.;
const ALL: f32 = 420.;
/// The room that it leaves at the edges of the window.
const MARGIN: f32 = 8.;
/// So much of the height is for it at most, and while the user is asked.
const MOST_HEIGHT: f32 = 0.5;
const ASKED_HEIGHT: f32 = 0.7;
/// The same in a window that is lower than this.
const LOW_HEIGHT: f32 = 0.88;
const LOW: f32 = 560.;
/// An answer makes room for the next one once there was time to read it: so
/// long for any, and for each letter, and never sooner than this after the next
/// one has come.
const READS: Duration = Duration::from_secs(4);
const READS_LETTER: Duration = Duration::from_millis(60);
const READS_AT_MOST: Duration = Duration::from_secs(45);
const MAKES_ROOM: Duration = Duration::from_secs(3);
/// Whoever types elsewhere for so long has read what has opened.
const READ: Duration = Duration::from_secs(2);
/// What is left of the island while the user types in a terminal.
const AWAY: f32 = 0.14;
/// Closer to an edge than this it goes there.
const SNAPS: f32 = 40.;
/// Less than this is a click that has slipped.
const SLIPS: f32 = 4.;
/// The signs before the words and the goals share a column.
const SIGNS: f32 = 26.;
pub(super) const SIGN: IconName = IconName::AudioLines;

/// Where it stands.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Home {
    /// Above the destinations of the pinned drawer.
    Drawer,
    /// Above the panes, where the user has put it. It is small unless there is
    /// something to read or to write.
    Island,
}

/// The user moves the island.
#[derive(Clone, Copy)]
struct Drag {
    from: Point<Pixels>,
    /// Where in the island they hold it.
    hold: Point<Pixels>,
    /// None until it has moved.
    spot: Option<Spot>,
}

const HIDES: &str = "This covers some of what the key answers. Drag it aside to read that.";

/// What of it the user wants to see.
#[derive(Default)]
pub(super) struct Shows {
    /// They have opened the panel below the tabs.
    is_opened: bool,
    /// All messages are open in a panel of their own.
    has_all: bool,
    /// The last message that has gone from the panel below the tabs.
    folded: usize,
    /// The last one that they have seen.
    seen: usize,
    /// The trouble that they have put away.
    trouble: Option<SharedString>,
    /// Since when they type elsewhere with this message in view.
    typed: Option<(usize, Instant)>,
    /// Since when a message is there to be read.
    came: RefCell<HashMap<usize, Instant>>,
    /// Those that were in view just now. None of them goes while the pointer is
    /// on the panel.
    in_view: RefCell<Vec<usize>>,
    is_pointed_at: bool,
    /// The messages that were drawn last, from the top, and of how many rows.
    drawn: RefCell<(Vec<usize>, usize)>,
    /// What they were told before the panel was closed.
    pub(super) before: Goals,
    scroll: ScrollHandle,
    /// Where the questions began in the rows that were drawn last, and how many.
    questions: Cell<(usize, usize)>,
    /// The room for the island, and where it is in that.
    room: Rc<Cell<[Bounds<Pixels>; 2]>>,
    drag: Option<Drag>,
    /// The island has left its place for as long as the user is asked about a
    /// key whose terminal it lay on. None in there where the user has moved it
    /// meanwhile: then it stays.
    pub(super) aside: Option<Option<Spot>>,
    /// The click that follows was the end of a drag.
    was_moved: bool,
    _gives_way: Option<Task<()>>,
    /// A question of Splitty itself is there instead.
    pub(super) is_covered: Cell<bool>,
    /// The message and the number of questions that were brought into view.
    scrolled: Cell<(usize, usize)>,
}

/// The color of what it marks. It is no color of its own, so that nobody takes
/// it for a state of an agent.
pub(super) fn color(cx: &App) -> Hsla {
    cx.theme().foreground.opacity(0.45)
}

/// Something in the panel that takes a press itself. Anywhere else the press is
/// for the field.
fn pressed(child: impl IntoElement) -> Div {
    div()
        .flex()
        .flex_none()
        .cursor_default()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(child)
}

/// A key in a button, beside what it does.
fn key(label: &'static str) -> Div {
    div()
        .flex_none()
        .text_size(chrome_rems(11.))
        .font_weight(FontWeight::NORMAL)
        .opacity(0.65)
        .child(label)
}

/// A mark that comes at once, moves once and fades. One that lasts is still.
fn marked(mark: Div, id: SharedString, lasts: bool, cx: &App) -> AnyElement {
    if lasts || cx.reduce_motion() {
        return mark.into_any_element();
    }
    let mark = mark.with_animation(id, Animation::new(MARKED), |mark, time| {
        let wave = 0.75 + 0.25 * (time * 3. * std::f32::consts::TAU).cos();
        let fades = ((1. - time) / 0.25).min(1.);
        mark.opacity(wave * fades)
    });
    mark.into_any_element()
}

impl Workspace {
    /// The empty field says what it waits for.
    pub(super) fn hint_assistant(&self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mode) = &self.voice.mode else {
            return;
        };
        let hint: SharedString = match crate::keys::label(KeyCommand::Assistant, cx) {
            _ if mode.listens() => "Speak or type".into(),
            Some(key) => format!("Type, or hold {key} to talk").into(),
            None => "What should Splitty do?".into(),
        };
        if *mode.input.read(cx).presentation().placeholder() != hint {
            let input = mode.input.clone();
            input.update(cx, |input, cx| input.set_placeholder(hint, window, cx));
        }
    }

    fn assistant_home(&self, cx: &App) -> Home {
        match self.drawer_visible && Voice::place(cx) == Place::Sidebar {
            true => Home::Drawer,
            false => Home::Island,
        }
    }

    /// Whether its panel is there and not only its sign. What waits for an
    /// answer is always in view.
    fn shows_assistant(&self, window: &Window, cx: &App) -> bool {
        let Some(mode) = &self.voice.mode else {
            return false;
        };
        let shows = &self.voice.shows;
        let is_open = match self.assistant_home(cx) {
            // It covers nothing there, so that it is open or closed.
            Home::Drawer => true,
            // It is on what they look at.
            Home::Island if self.user_types(cx).is_some() => {
                mode.has_keyboard(window, cx) || mode.goals.is_open_question(mode.goals.last_told())
            }
            Home::Island => {
                shows.is_opened
                    || mode.has_keyboard(window, cx)
                    || (mode.goals.last_told() > shows.folded
                        && !self
                            .messages_in_view(mode, cx.background_executor().now())
                            .is_empty())
                    || self.has_trouble(mode)
            }
        };
        is_open || mode.has_question()
    }

    /// Whether something is wrong that the user has not put away.
    fn has_trouble(&self, mode: &Mode) -> bool {
        let trouble = mode.trouble.as_ref().map(|trouble| &trouble.text);
        trouble.is_some() && trouble != self.voice.shows.trouble.as_ref()
    }

    /// The user has seen what was there. Only its sign is left of that.
    pub(super) fn fold_assistant(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.voice.mode.as_ref().is_none_or(Mode::has_question) {
            return;
        }
        self.assistant_returns_keyboard(window, cx);
        self.put_assistant_away(true, cx);
    }

    /// What lies on a terminal goes.
    fn put_assistant_away(&mut self, is_seen: bool, cx: &mut Context<Self>) {
        let Some(mode) = &self.voice.mode else {
            return;
        };
        let (last, trouble) = (mode.goals.last_told(), mode.trouble.as_ref());
        let trouble = trouble.map(|trouble| trouble.text.clone());
        let is_seen = is_seen || !self.has_unread(mode, cx);
        let shows = &mut self.voice.shows;
        (shows.folded, shows.trouble, shows.is_opened) = (last, trouble, false);
        if is_seen {
            shows.seen = last;
        }
        cx.notify();
    }

    /// Show all of it again, until the user puts it away or works on elsewhere.
    pub(super) fn unfold_assistant(&mut self, cx: &mut Context<Self>) {
        (self.voice.shows.is_opened, self.voice.shows.trouble) = (true, None);
        // Whoever brings it back wants to read the last one.
        if let Some(mode) = &self.voice.mode {
            let last = mode.goals.last_told();
            self.voice.shows.came.borrow_mut().remove(&last);
        }
        self.assistant_is_there(cx);
    }

    /// It is there in the drawer, or has the keyboard.
    pub(super) fn assistant_is_there(&mut self, cx: &mut Context<Self>) {
        let Some(mode) = &self.voice.mode else {
            return;
        };
        let last = mode.goals.last_told();
        self.voice.shows.seen = last;
        cx.notify();
    }

    /// The mode opens. What was said before that opens nothing.
    pub(super) fn assistant_begins(&mut self) -> Goals {
        let goals = std::mem::take(&mut self.voice.shows.before);
        let shows = &mut self.voice.shows;
        (shows.is_opened, shows.trouble) = (false, None);
        (shows.folded, shows.seen) = (goals.last_told(), goals.last_told());
        goals
    }

    /// The mode ends. What it has said is there again the next time.
    pub(super) fn assistant_ends(&mut self, goals: Goals) {
        let shows = &mut self.voice.shows;
        (shows.before, shows.has_all) = (goals.ended(), false);
    }

    /// The user types somewhere else. What has opened by itself above their
    /// terminal does not stay there.
    pub(super) fn assistant_is_passed(&mut self, now: Instant, cx: &mut Context<Self>) {
        let Some(mode) = &self.voice.mode else {
            return;
        };
        let (last, has_trouble) = (mode.goals.last_told(), self.has_trouble(mode));
        let asks = mode.goals.is_open_question(last);
        let shows = &mut self.voice.shows;
        // A question stays until it is answered or put away.
        if asks || (last == shows.folded && !has_trouble && !shows.is_opened) {
            shows.typed = None;
            return;
        }
        match shows.typed {
            Some((number, since)) if number == last => {
                if now.duration_since(since) >= READ {
                    shows.typed = None;
                    self.put_assistant_away(false, cx);
                }
            }
            _ => shows.typed = Some((last, now)),
        }
    }

    /// In a low window the question has the place of the destinations.
    pub(in crate::workspace) fn assistant_needs_drawer(&self, window: &Window, cx: &App) -> bool {
        let mode = self.voice.mode.as_ref();
        mode.is_some_and(|mode| !mode.asks.is_empty())
            && is_low(window)
            && self.assistant_home(cx) == Home::Drawer
    }

    /// Its place in the pinned drawer.
    pub(in crate::workspace) fn render_assistant_home(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.assistant_home(cx) != Home::Drawer || !Voice::has_assistant(cx) {
            return None;
        }
        let content = match &self.voice.mode {
            Some(mode) if self.shows_assistant(window, cx) => self
                .render_panel(mode, window, cx)
                .max_h(relative(height(mode, window))),
            _ => div()
                .id("assistant-home")
                .py(chrome_rems(3.))
                .child(self.render_way_back(cx)?),
        };
        Some(
            content
                .flex_none()
                .w_full()
                .px(chrome_rems(4.))
                .edged_subtle(&self.appearance, Relief::Etched, Sides::TOP)
                // Nobody sees it in a picture of the window.
                .when(self.takes_screenshot(), |content| content.opacity(0.))
                .into_any_element(),
        )
    }

    /// The user types in a terminal. What lies on that gives way until they stop.
    pub(super) fn assistant_gives_way(&mut self, cx: &mut Context<Self>) {
        if self.assistant_home(cx) != Home::Island {
            return;
        }
        self.voice.shows._gives_way = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(super::acts::TYPES).await;
            let _ = this.update(cx, |_, cx| cx.notify());
        }));
        cx.notify();
    }

    /// The island: a pill, or what there is to read or to write.
    fn render_island(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.assistant_home(cx) != Home::Island || !Voice::has_assistant(cx) {
            return None;
        }
        let mode = self.voice.mode.as_ref();
        let island = match mode.filter(|_| self.shows_assistant(window, cx)) {
            Some(mode) => menu_style::panel(&self.appearance)
                .w(chrome_rems(WIDE))
                .max_w_full()
                .max_h(window.viewport_size().height * height(mode, window))
                .flex()
                .flex_col()
                .child(self.render_panel(mode, window, cx).min_h_0()),
            None => self.render_pill(cx)?,
        };
        let shows = &self.voice.shows;
        let spot = shows.drag.and_then(|drag| drag.spot);
        let spot = spot.or(shows.aside.flatten());
        let spot = spot.unwrap_or_else(|| Voice::settings(cx).island);
        let space = |part: u16| {
            let mut space = div();
            space.style().flex_grow = Some(f32::from(part.min(1000)));
            space
        };
        let measured = |n: usize| {
            let room = shows.room.clone();
            let measures = move |bounds, _: &mut Window, _: &mut App| {
                let mut all = room.get();
                all[n] = bounds;
                room.set(all);
            };
            canvas(measures, |_, (), _, _| {}).absolute().size_full()
        };
        let this = cx.entity().downgrade();
        let follows = canvas(
            |_, _, _| {},
            move |_, (), window, _| {
                let moves = this.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        let _ = moves.update(cx, |this, cx| match event.pressed_button {
                            Some(MouseButton::Left) => this.move_island(event.position, cx),
                            // It was let go where nobody has told the window.
                            _ => this.drop_island(cx),
                        });
                    }
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                        let _ = this.update(cx, |this, cx| this.drop_island(cx));
                    }
                });
            },
        );
        let row = div()
            .flex()
            .flex_none()
            .w_full()
            .child(space(spot.x))
            .child(
                div()
                    .relative()
                    .max_w_full()
                    .child(measured(1))
                    .child(island),
            )
            .child(space(1000 - spot.x.min(1000)));
        let room = div()
            .absolute()
            .top(chrome_rems(self.appearance.tab_height + 5.))
            .right(chrome_rems(MARGIN))
            .left(chrome_rems(MARGIN))
            .bottom(chrome_rems(MARGIN))
            .flex()
            .flex_col()
            .child(measured(0))
            .child(follows.absolute().size_0())
            .child(space(spot.y))
            .child(row)
            .child(space(1000 - spot.y.min(1000)))
            .when(self.takes_screenshot(), |room| room.opacity(0.));
        Some(room.into_any_element())
    }

    /// All of it that stays: whether it hears, what it works on, and whether
    /// there is something to read. While the user types below it, it is hardly
    /// there and takes no click.
    fn render_pill(&self, cx: &mut Context<Self>) -> Option<Div> {
        let is_away = self.user_types(cx).is_some();
        let back = self.render_way_back(cx);
        let sign = self.voice.mode.as_ref().map(|mode| {
            let (label, color) = self.news(mode, false, cx).unzip();
            let words = Voice::settings(cx).shows_words && !mode.words.is_empty();
            let label = label
                .or_else(|| words.then(|| mode.words.to_string()))
                .or_else(|| doing(mode).filter(|_| mode.goals.is_open()));
            let muted = cx.theme().muted_foreground;
            let sign = match mode.listens() {
                true => level(mode.level, muted).into_any_element(),
                false => Icon::new(SIGN)
                    .size(chrome_rems(13.))
                    .text_color(muted)
                    .into_any_element(),
            };
            let is_news = color.is_some();
            let content = div()
                .flex()
                .items_center()
                .gap(chrome_rems(6.))
                .px(chrome_rems(9.))
                .text_size(chrome_rems(12.))
                .text_color(muted)
                .child(sign)
                .children(color.map(dot))
                .children(
                    label.map(|label| div().max_w(chrome_rems(240.)).truncate().child(label)),
                );
            if is_away {
                return div().child(content);
            }
            div()
                .capture_any_mouse_down(cx.listener(Self::hold_island))
                .child(
                    Button::new("assistant-unfold")
                        .debug_selector(|| "assistant-unfold".into())
                        .child(content)
                        .xsmall()
                        .ghost()
                        .px_0()
                        .rounded(px(24.))
                        .accessibility_label("Open the assistant")
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            if std::mem::take(&mut this.voice.shows.was_moved) {
                                return;
                            }
                            this.unfold_assistant(cx);
                            // Whoever wants to read an answer goes on typing
                            // where they are.
                            if !is_news {
                                this.focus_assistant(window, cx);
                            }
                        })),
                )
        });
        if back.is_none() && sign.is_none() {
            return None;
        }
        // Without the mode it is only the way back.
        let name = if sign.is_some() {
            "assistant-pill"
        } else {
            "assistant-left"
        };
        let pill = div()
            .debug_selector(move || name.into())
            .flex()
            .flex_none()
            .items_center()
            .h(chrome_rems(26.))
            .rounded_full()
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().popover)
            .text_color(cx.theme().foreground)
            .children(back.filter(|_| !is_away))
            .children(sign);
        Some(match is_away {
            true => pill.opacity(AWAY),
            false => pill
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()),
        })
    }

    fn hold_island(&mut self, event: &MouseDownEvent, _: &mut Window, _: &mut Context<Self>) {
        self.voice.shows.was_moved = false;
        if event.button == MouseButton::Left {
            let [_, island] = self.voice.shows.room.get();
            self.voice.shows.drag = Some(Drag {
                from: event.position,
                hold: event.position - island.origin,
                spot: None,
            });
        }
    }

    fn move_island(&mut self, to: Point<Pixels>, cx: &mut Context<Self>) {
        let [room, island] = self.voice.shows.room.get();
        let Some(drag) = &mut self.voice.shows.drag else {
            return;
        };
        let way = to - drag.from;
        if drag.spot.is_none() && way.x.abs().max(way.y.abs()) < px(SLIPS) {
            return;
        }
        let corner = to - drag.hold - room.origin;
        let free = room.size - island.size;
        drag.spot = Some(Spot {
            x: part_of(corner.x, free.width),
            y: part_of(corner.y, free.height),
        });
        cx.notify();
    }

    /// The island stays there, also the next time.
    pub(super) fn drop_island(&mut self, cx: &mut Context<Self>) {
        let drag = self.voice.shows.drag.take();
        let Some(spot) = drag.and_then(|drag| drag.spot) else {
            return;
        };
        self.voice.shows.was_moved = true;
        let is_asked = self.voice.mode.as_ref().is_some_and(|m| !m.asks.is_empty());
        self.voice.shows.aside = is_asked.then_some(None);
        if let Err(error) = Voice::change(|settings| settings.island = spot, cx) {
            self.voice_notice(format!("The place was not saved: {error}"), cx);
        }
        cx.notify();
    }

    /// Whether the island lies on something that this terminal shows.
    pub(super) fn assistant_hides(&self, pane: &PaneKey, cx: &mut App) -> bool {
        let [_, island] = self.voice.shows.room.get();
        let view = self.panes.get(pane);
        self.assistant_home(cx) == Home::Island
            && view.is_some_and(|view| {
                let terminal = view.terminal.clone();
                terminal.update(cx, |terminal, _| terminal.is_written_in(island))
            })
    }

    /// Leave the text that a key answers, where a corner is free. Once for each
    /// question, so that nobody has to run after it.
    pub(super) fn assistant_steps_aside(&mut self, pane: &PaneKey, cx: &mut Context<Self>) {
        let [room, island] = self.voice.shows.room.get();
        let Some(view) = self.panes.get(pane) else {
            return;
        };
        if self.voice.shows.aside.is_some() || self.voice.shows.drag.is_some() {
            return;
        }
        let terminal = view.terminal.clone();
        let corners = [(1000, 1000), (0, 1000), (1000, 0), (0, 0)];
        let free = corners.into_iter().find(|(x, y)| {
            let part = |free: Pixels, part: u16| free * (f32::from(part) / 1000.);
            let left = room.size - island.size;
            let corner = room.origin + point(part(left.width, *x), part(left.height, *y));
            let there = Bounds::new(corner, island.size);
            !terminal.update(cx, |terminal, _| terminal.is_written_in(there))
        });
        // Where none is free yet, it looks again.
        if let Some((x, y)) = free {
            self.voice.shows.aside = Some(Some(Spot { x, y }));
            cx.notify();
        }
    }

    /// Whether the last message is new to the user. One that went by itself had
    /// its time, and one that went because they typed had not.
    fn has_unread(&self, mode: &Mode, cx: &App) -> bool {
        let (shows, last) = (&self.voice.shows, mode.goals.last_told());
        let now = cx.background_executor().now();
        last > shows.seen && (last == shows.folded || !self.messages_in_view(mode, now).is_empty())
    }

    /// What its sign says that the user does not see otherwise, and its color.
    fn news(&self, mode: &Mode, is_open: bool, cx: &App) -> Option<(String, Hsla)> {
        let warning = cx.theme().warning;
        if mode.has_question() {
            Some(("Question".into(), warning))
        } else if mode.trouble.is_some() && !is_open {
            Some(("Problem".into(), warning))
        } else if self.has_unread(mode, cx) && !is_open {
            Some(("Answer".into(), cx.theme().primary))
        } else {
            None
        }
    }

    /// What of it lies above the panes: the island and all messages.
    pub(super) fn render_assistant(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        // A question of Splitty itself comes first.
        if self.pending_close.is_some() {
            return Vec::new();
        }
        let mut parts = Vec::new();
        parts.extend(self.render_island(window, cx));
        parts.extend(self.render_all_messages(window, cx));
        parts
    }

    /// Everything that it has said, beside the drawer.
    fn render_all_messages(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let mode = self.voice.mode.as_ref();
        // Settings and templates open in the same place, and were asked for later.
        let is_free = self.voice.shows.has_all && !self.has_drawer_panel();
        let is_in_drawer = self.assistant_home(cx) == Home::Drawer;
        let mode = mode.filter(|_| is_free && !self.all_messages_cover(window, cx))?;
        let muted = cx.theme().muted_foreground;
        let messages = mode.goals.told().iter();
        let messages: Vec<_> = messages
            .map(|told| render_message(told, true, cx).into_any_element())
            .collect();
        let panel = div()
            .id("assistant-all")
            .debug_selector(|| "assistant-all".into())
            .absolute()
            .top_0()
            .bottom_0()
            .map(|panel| match is_in_drawer {
                true => panel.left(chrome_rems(self.drawer_width as f32)),
                false => panel.right_0(),
            })
            .w(chrome_rems(ALL))
            .max_w_full()
            .flex()
            .flex_col()
            // A terminal lies below it, and that shall not shine through.
            .bg(self.appearance.popover_bg())
            .edged_subtle(
                &self.appearance,
                Relief::Etched,
                if is_in_drawer {
                    Sides::RIGHT
                } else {
                    Sides::LEFT
                },
            )
            .occlude()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(chrome_rems(4.))
                    .h(chrome_rems(40.))
                    .pl(chrome_rems(16.))
                    .pr(chrome_rems(8.))
                    .text_size(chrome_rems(13.))
                    .child(div().flex_1().child("Assistant"))
                    .child(
                        Button::new("assistant-clear")
                            .debug_selector(|| "assistant-clear".into())
                            .label("Clear")
                            .xsmall()
                            .ghost()
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(mode) = &mut this.voice.mode {
                                    mode.goals.clear_told();
                                }
                                this.voice.shows.has_all = false;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("assistant-all-close")
                            .icon(Icon::new(IconName::X).text_color(muted))
                            .xsmall()
                            .ghost()
                            .accessibility_label("Close")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.show_all_messages(window, cx)
                            })),
                    ),
            )
            .child(
                div()
                    .id("assistant-all-list")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .gap(chrome_rems(8.))
                    .px(chrome_rems(10.))
                    .pb(chrome_rems(10.))
                    .overflow_y_scroll()
                    .on_scroll(|_, _, cx| cx.stop_propagation())
                    .children(messages),
            );
        Some(panel.into_any_element())
    }

    /// Whether all messages would lie over a question, or over what the user is
    /// typing into.
    pub(super) fn all_messages_cover(&self, window: &Window, cx: &App) -> bool {
        let mode = self
            .voice
            .mode
            .as_ref()
            .filter(|_| self.voice.shows.has_all);
        self.assistant_home(cx) == Home::Island
            && mode.is_some_and(|mode| mode.has_question() || mode.has_keyboard(window, cx))
    }

    /// Open the panel with all messages, or close it. Beside the tabs it has
    /// the place of the small one.
    pub(super) fn show_all_messages(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let has_all = !self.voice.shows.has_all;
        if has_all && self.assistant_home(cx) == Home::Island {
            self.fold_assistant(window, cx);
        }
        self.voice.shows.has_all = has_all;
        cx.notify();
    }

    /// Whether something lies on it, so that nobody reads what it shows: a
    /// question of Splitty itself, a picture over the window, a menu, or in the
    /// drawer whatever opens above that.
    pub(super) fn assistant_is_covered(&self, cx: &App) -> bool {
        let is_above_all =
            self.pending_close.is_some() || self.picture.is_some() || self.has_menu_above();
        let is_above_drawer = self.destination == Destination::Hosts;
        is_above_all || (self.assistant_home(cx) == Home::Drawer && is_above_drawer)
    }

    /// Whether a menu lies above the panes and above the assistant.
    pub(super) fn has_menu_above(&self) -> bool {
        self.terminal_menu.is_some()
            || self.tab_context_menu.is_some()
            || self.drawer_popover.is_some()
            || self.palette.is_some()
    }

    /// What has covered it is gone. What was said before counts for nothing that
    /// is in view only now.
    pub(super) fn assistant_is_uncovered(&mut self, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        if let Some(mode) = &mut self.voice.mode {
            mode.asked = mode.asked.map(|_| now);
        }
    }

    /// Close that panel. False where it was not open.
    pub(super) fn hides_all_messages(&mut self, cx: &mut Context<Self>) -> bool {
        let was_open = std::mem::take(&mut self.voice.shows.has_all);
        if was_open {
            cx.notify();
        }
        was_open
    }

    /// From the top: what it has said, what it works on, what waits for the
    /// user, and below that what stays where it is: the field and the
    /// microphone.
    fn render_panel(
        &self,
        mode: &Mode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let hears = mode.listens() || mode.pauses();
        let writes = !hears || mode.is_typing(window, cx) || !mode.is_empty(cx);
        let is_island = self.assistant_home(cx) == Home::Island;
        // An answer on a terminal takes no more room than it needs.
        let writes = writes
            && !mode.is_held
            && (!is_island || mode.has_keyboard(window, cx) || !mode.is_empty(cx));
        self.note_questions(mode);
        let (rows, first) = self.render_rows(mode, cx);
        let questions = (first, mode.asks.len());
        let in_view = self.voice.shows.in_view.borrow().clone();
        let drawn = (in_view, rows.len());
        let is_other = self.voice.shows.drawn.replace(drawn.clone()) != drawn;
        if self.voice.shows.questions.replace(questions) != questions || is_other {
            // Only then it is known what of them is in view.
            cx.defer_in(window, |_, _, cx| cx.notify());
        }
        // What is new comes into view with its beginning.
        let now = (mode.goals.last_told(), mode.asks.len());
        if self.voice.shows.scrolled.replace(now) != now {
            self.voice.shows.scroll.scroll_to_top_of_item(first);
        }
        div()
            .id("assistant")
            .debug_selector(|| "assistant".into())
            .track_focus(&mode.focus)
            .flex()
            .flex_col()
            .occlude()
            .text_color(cx.theme().foreground)
            .text_size(chrome_rems(12.5))
            .line_height(chrome_rems(18.))
            // What is pressed by itself, such as a button, does not come here.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    if is_island {
                        this.hold_island(event, window, cx);
                    }
                }),
            )
            .on_click(cx.listener(|this, _, window, cx| {
                cx.stop_propagation();
                if !std::mem::take(&mut this.voice.shows.was_moved) {
                    this.focus_assistant(window, cx);
                }
            }))
            .on_hover(cx.listener(|this, is_pointed_at: &bool, _, cx| {
                this.voice.shows.is_pointed_at = *is_pointed_at;
                cx.notify();
            }))
            .when(!rows.is_empty(), |panel| {
                panel.child(
                    div()
                        .id("assistant-rows")
                        .debug_selector(|| "assistant-rows".into())
                        .flex()
                        .flex_col()
                        .min_h_0()
                        .gap(chrome_rems(4.))
                        .pt(chrome_rems(6.))
                        .pb(chrome_rems(4.))
                        .overflow_y_scroll()
                        .track_scroll(&self.voice.shows.scroll)
                        .on_scroll(|_, _, cx| cx.stop_propagation())
                        .children(rows),
                )
            })
            .when(!mode.asks.is_empty(), |panel| {
                panel.child(self.render_answers(mode, window, cx))
            })
            .children(self.render_trouble(mode, cx))
            .children(self.render_way_back(cx).map(pressed))
            .when(writes, |panel| panel.child(render_field(mode, window, cx)))
            .child(self.render_controls(mode, writes, cx))
    }

    /// Remember how far down each question was in view, without a gap.
    fn note_questions(&self, mode: &Mode) {
        let shows = &self.voice.shows;
        let (first, many) = shows.questions.get();
        if many != mode.asks.len() {
            return;
        }
        let (view, moved) = (shows.scroll.bounds(), shows.scroll.offset().y);
        for (n, ask) in mode.asks.iter().enumerate() {
            let Some(row) = shows.scroll.bounds_for_item(first + n) else {
                continue;
            };
            let top = row.top() + moved;
            let (from, to) = (view.top() - top, view.bottom() - top);
            let (mut seen, _) = ask.was_seen.get();
            if from <= seen + px(1.) {
                seen = seen.max(to.min(row.size.height));
            }
            let is_all = seen > px(0.) && seen + px(1.) >= row.size.height;
            ask.was_seen.set((seen, is_all));
        }
    }

    /// Bring more of the questions into view where the user has not seen all of
    /// them. False where they have.
    pub(super) fn shows_more_of_questions(&self, mode: &Mode) -> bool {
        self.note_questions(mode);
        let mut asks = mode.asks.iter().enumerate();
        let Some((n, ask)) = asks.find(|(_, ask)| !ask.was_seen.get().1) else {
            return false;
        };
        let (shows, (first, _)) = (&self.voice.shows, self.voice.shows.questions.get());
        let (seen, _) = ask.was_seen.get();
        match shows
            .scroll
            .bounds_for_item(first + n)
            .filter(|_| seen > px(0.))
        {
            // On from where they were, with a line of that.
            Some(row) => {
                let begins = row.top() - shows.scroll.bounds().top();
                let mut offset = shows.scroll.offset();
                offset.y = -(begins + (seen - px(24.)).max(px(0.)));
                offset.y = offset.y.max(-shows.scroll.max_offset().y).min(px(0.));
                shows.scroll.set_offset(offset);
            }
            None => shows.scroll.scroll_to_top_of_item(first + n),
        }
        true
    }

    /// What waits for an answer of the user, and what there was no time to read
    /// yet. All others are in the panel with all messages.
    fn messages_in_view<'a>(&self, mode: &'a Mode, now: Instant) -> Vec<&'a Told> {
        let (told, shows) = (mode.goals.told(), &self.voice.shows);
        let mut in_view = shows.in_view.borrow_mut();
        let ends = self.ends_of_messages(mode);
        let stays = |n: &usize| {
            let number = told[*n].number;
            let is_held = shows.is_pointed_at && in_view.contains(&number);
            let is_last = n + 1 == told.len();
            // What they were told before it was opened is no news.
            let is_old = !is_last && number <= mode.told_before;
            let is_read = ends[*n].map_or(is_old, |end| end <= now);
            is_held || !is_read || mode.goals.is_open_question(number)
        };
        let messages: Vec<_> = (0..told.len()).filter(stays).map(|n| &told[n]).collect();
        *in_view = messages.iter().map(|told| told.number).collect();
        messages
    }

    /// When each message goes. The last one has twice the time, since nothing
    /// needs its room. None where it has never been in view.
    fn ends_of_messages(&self, mode: &Mode) -> Vec<Option<Instant>> {
        let (told, came) = (mode.goals.told(), self.voice.shows.came.borrow());
        let came: Vec<_> = told.iter().map(|it| came.get(&it.number)).collect();
        let ends = told.iter().enumerate().map(|(n, message)| {
            let letters = message.text.chars().count() as u32;
            let reads = (READS + READS_LETTER * letters).min(READS_AT_MOST);
            let came_at = *came[n]?;
            match came.get(n + 1) {
                // The next one may be out of view for now.
                Some(None) => Some(came_at + reads * 2),
                Some(Some(next)) => Some((came_at + reads).max(**next + MAKES_ROOM)),
                None => Some(came_at + reads * 2),
            }
        });
        ends.collect()
    }

    /// Remember when messages have come, and look again once one of them makes
    /// room. What the user has not seen yet has all its time before it.
    pub(super) fn note_messages(&self, window: &Window, cx: &mut Context<Self>) {
        let Some(mode) = &self.voice.mode else {
            return;
        };
        let (now, shows) = (cx.background_executor().now(), &self.voice.shows);
        let is_shown = window.is_window_active()
            && self.shows_assistant(window, cx)
            && !self.assistant_is_covered(cx);
        let (view, moved) = (shows.scroll.bounds(), shows.scroll.offset().y);
        let (drawn, _) = &*shows.drawn.borrow();
        let begins_in_view = |number: usize| {
            let row = drawn.iter().position(|drawn| *drawn == number);
            let row = row.and_then(|row| shows.scroll.bounds_for_item(row));
            row.is_some_and(|row| {
                let top = row.top() + moved;
                top + px(1.) >= view.top() && top < view.bottom()
            })
        };
        let mut is_new = false;
        for told in mode.goals.told() {
            let mut came = shows.came.borrow_mut();
            if is_shown && !came.contains_key(&told.number) && begins_in_view(told.number) {
                came.insert(told.number, now);
                is_new = true;
            }
        }
        if !is_new {
            return;
        }
        for end in self.ends_of_messages(mode).into_iter().flatten() {
            let left = end.saturating_duration_since(now);
            if !left.is_zero() {
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(left).await;
                    let _ = this.update(cx, |_, cx| cx.notify());
                })
                .detach();
            }
        }
    }

    /// The rows that scroll, and which one the user is to see first.
    fn render_rows(&self, mode: &Mode, cx: &mut Context<Self>) -> (Vec<AnyElement>, usize) {
        let now = cx.background_executor().now();
        let has_title = self.assistant_home(cx) == Home::Drawer;
        let messages = self.messages_in_view(mode, now).into_iter();
        let messages = messages.map(|told| render_message(told, has_title, cx).into_any_element());
        let mut rows: Vec<_> = messages.collect();
        let mut first = rows.len().saturating_sub(1);
        // Those that have said something with their end are messages.
        let goals = mode.goals.iter().enumerate();
        let goals = goals.filter(|(_, goal)| !(goal.is_over() && goal.said.is_some()));
        rows.extend(goals.map(|(n, goal)| render_goal(n, goal, cx).into_any_element()));
        if !mode.asks.is_empty() {
            first = rows.len();
            let scene = self.voice_scene(cx);
            for ask in &mode.asks {
                rows.push(render_ask(ask, &scene, cx).into_any_element());
            }
        }
        (rows, first)
    }

    /// The microphone, what it hears, and the ways to less of all this.
    fn render_controls(&self, mode: &Mode, writes: bool, cx: &mut Context<Self>) -> Div {
        let muted = cx.theme().muted_foreground;
        let shows_words = Voice::settings(cx).shows_words;
        let (words, color) = match mode.words.is_empty() {
            false if shows_words => (mode.words.clone(), cx.theme().foreground),
            true if shows_words && !mode.said.is_empty() => (mode.said.clone(), muted),
            _ if mode.ear == Ear::Opens => ("Opening…".into(), muted),
            _ if mode.pauses() => ("Paused".into(), muted),
            _ if mode.listens() => ("Listening".into(), muted),
            _ => (SharedString::default(), muted),
        };
        let control = |id: &'static str, icon: IconName, label: &'static str| {
            Button::new(id)
                .debug_selector(move || id.into())
                .icon(Icon::new(icon).text_color(muted))
                .xsmall()
                .ghost()
                .accessibility_label(label)
                .tooltip(label)
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(chrome_rems(3.))
            .min_h(chrome_rems(34.))
            .px(chrome_rems(4.))
            .child(pressed(self.render_ear(mode, cx)))
            .child(
                div()
                    .debug_selector(|| "assistant-words".into())
                    .flex_1()
                    .min_w_0()
                    .text_color(color)
                    .when(!writes || mode.listens(), |words_row| {
                        words_row.child(words)
                    }),
            )
            .when(mode.thinks(), |row| {
                row.child(
                    div()
                        .flex_none()
                        .debug_selector(|| "assistant-thinks".into())
                        .child(working::Turning {
                            size: px(13.),
                            color: muted,
                        }),
                )
            })
            .when(!mode.goals.told().is_empty(), |row| {
                let all = control("assistant-show-all", IconName::Maximize, "All messages");
                row.child(pressed(all.on_click(cx.listener(|this, _, window, cx| {
                    cx.stop_propagation();
                    this.show_all_messages(window, cx);
                }))))
            })
            .when(
                !mode.has_question() && self.assistant_home(cx) == Home::Island,
                |row| {
                    let fold = control("assistant-fold", IconName::ChevronDown, "Minimize");
                    row.child(pressed(fold.on_click(cx.listener(
                        |this, _, window, cx| {
                            cx.stop_propagation();
                            this.fold_assistant(window, cx);
                        },
                    ))))
                },
            )
            .child(pressed({
                let label = match mode.goals.is_open() {
                    true => "Stop and close",
                    false => "Close",
                };
                control("assistant-close", IconName::X, label).on_click(cx.listener(
                    |this, _, window, cx| {
                        cx.stop_propagation();
                        this.close_assistant(window, cx);
                    },
                ))
            }))
    }

    /// The button of the microphone. It moves with the voice while that is
    /// open.
    fn render_ear(&self, mode: &Mode, cx: &mut Context<Self>) -> impl IntoElement {
        let listens = mode.listens();
        let label = if listens { "Stop listening" } else { "Listen" };
        let tip = match crate::keys::label(KeyCommand::Assistant, cx) {
            Some(key) if !listens => format!("{label} (hold {key} to talk)"),
            _ => label.to_owned(),
        };
        let sign = match listens {
            true => level(mode.level, cx.theme().foreground).into_any_element(),
            false => Icon::new(IconName::Mic)
                .size(chrome_rems(15.))
                .text_color(cx.theme().muted_foreground)
                .into_any_element(),
        };
        Button::new("assistant-microphone")
            .debug_selector(|| "assistant-microphone".into())
            .child(sign)
            .small()
            .px_0()
            .w(chrome_rems(SIGNS))
            .rounded(px(24.))
            .ghost()
            .accessibility_label(label)
            .tooltip(tip)
            .on_click(cx.listener(|this, _, window, cx| {
                cx.stop_propagation();
                this.turn_assistant_ear(window, cx);
            }))
    }

    fn render_trouble(&self, mode: &Mode, cx: &mut Context<Self>) -> Option<Div> {
        let trouble = mode.trouble.as_ref()?;
        let row = div()
            .debug_selector(|| "assistant-trouble".into())
            .flex()
            .items_center()
            .gap(chrome_rems(8.))
            .flex_none()
            .flex_wrap()
            .px(chrome_rems(8.))
            .py(chrome_rems(6.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_color(cx.theme().warning)
                    .child(trouble.text.clone()),
            );
        Some(row.when(trouble.is_about_the_key, |row| {
            row.child(pressed(
                Button::new("assistant-settings")
                    .label("Settings")
                    .xsmall()
                    .outline()
                    .on_click(
                        cx.listener(|this, _, window, cx| this.show_assistant_page(window, cx)),
                    ),
            ))
        }))
    }

    /// How the user can answer what they are asked. It stays in view, however
    /// long the question is.
    fn render_answers(&self, mode: &Mode, window: &Window, cx: &mut Context<Self>) -> Div {
        let has_keyboard = mode.has_keyboard(window, cx) && mode.is_empty(cx);
        let note = (!mode.takes_words()).then(|| {
            let note = "Words go to the assistant now. Answer with a key or a click.";
            caption(note.into(), cx)
        });
        div()
            .debug_selector(|| "assistant-asks".into())
            .flex()
            .flex_none()
            .flex_col()
            .gap(chrome_rems(6.))
            .px(chrome_rems(8.))
            .pt(chrome_rems(4.))
            .pb(chrome_rems(8.))
            .border_b_1()
            .border_color(cx.theme().border)
            .cursor_default()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .children(note)
            .child(self.render_choice(mode, has_keyboard, window, cx))
    }

    fn render_choice(
        &self,
        mode: &Mode,
        has_keyboard: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let is = |test: fn(&Action) -> bool| mode.asks.iter().all(|ask| test(&ask.job.action));
        let is_read = is(|action| matches!(action, Action::Read(_) | Action::Look(_)));
        let has_wording = mode.asks.iter().any(|ask| ask.text.is_some());
        let (_, drawn) = self.voice.shows.questions.get();
        let is_cut = drawn == mode.asks.len() && mode.asks.iter().any(|ask| !ask.was_seen.get().1);
        let label = if is_cut {
            "Show more"
        } else if is(|action| matches!(action, Action::Message { .. })) {
            "Send"
        } else if is(|action| matches!(action, Action::Learn { .. })) {
            "Save"
        } else if is_read {
            "Allow once"
        } else {
            "Do it"
        };
        let agree = |id: &'static str, label: &'static str, agrees: Agrees| {
            Button::new(id)
                .debug_selector(move || id.into())
                .label(label)
                .small()
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.confirm_assistant(agrees, false, window, cx);
                }))
        };
        // A key that goes somewhere else would be a lie.
        let tab = has_keyboard.then(|| key("Tab"));
        let escape = has_keyboard.then(|| key("Esc"));
        let down = (has_keyboard && mode.is_typing(window, cx)).then(|| key("↓"));
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(chrome_rems(6.))
            .child(
                agree("assistant-confirm", label, Agrees::Once)
                    .primary()
                    .children(tab),
            )
            .when(is_read, |row| {
                row.child(agree("assistant-always", "Always allow", Agrees::Always).outline())
            })
            .when(has_wording, |row| {
                row.child(
                    Button::new("assistant-edit")
                        .debug_selector(|| "assistant-edit".into())
                        .label("Edit")
                        .children(down)
                        .small()
                        .ghost()
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.edit_wording(window, cx);
                        })),
                )
            })
            .child(
                Button::new("assistant-decline")
                    .debug_selector(|| "assistant-decline".into())
                    .label("No")
                    .children(escape)
                    .small()
                    .ghost()
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.decline_assistant(true, window, cx);
                    })),
            )
            .when(mode.listens() && !has_keyboard, |row| {
                row.child(
                    div()
                        .text_size(chrome_rems(12.))
                        .text_color(cx.theme().muted_foreground)
                        .child("or say “yes”"),
                )
            })
    }

    /// Whoever was led to another Screen finds the way back, until they go
    /// somewhere themselves.
    fn way_back(&self) -> Option<String> {
        let back = &self.voice.back.as_ref()?.from;
        let model = self.model.as_ref()?;
        let opened = model.opened();
        let place = opened.iter().position(|open| open.key() == back)?;
        let name = opened[place].name().filter(|name| !name.is_empty());
        Some(name.map_or_else(|| format!("Screen {}", place + 1), hosts::display))
    }

    fn render_way_back(&self, cx: &mut Context<Self>) -> Option<Div> {
        let name = self.way_back()?;
        let muted = cx.theme().muted_foreground;
        let row = div()
            .debug_selector(|| "assistant-way-back".into())
            .flex()
            .min_w_0()
            .items_center()
            .child(
                Button::new("assistant-back")
                    .debug_selector(|| "assistant-back".into())
                    .child(
                        div()
                            .flex()
                            .min_w_0()
                            .items_center()
                            .gap(chrome_rems(5.))
                            .text_size(chrome_rems(12.))
                            .child(
                                Icon::new(IconName::ArrowLeft)
                                    .size(chrome_rems(13.))
                                    .text_color(muted),
                            )
                            .child(div().min_w_0().truncate().child(format!("Back to {name}"))),
                    )
                    .xsmall()
                    .ghost()
                    .min_w_0()
                    .accessibility_label(format!("Back to {name}"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        cx.stop_propagation();
                        this.assistant_goes_back(window, cx);
                    })),
            )
            .child(
                Button::new("assistant-stay")
                    .icon(Icon::new(IconName::X).text_color(muted))
                    .accessibility_label("Stay here")
                    .tooltip("Stay here")
                    .xsmall()
                    .ghost()
                    .on_click(cx.listener(|this, _, window, cx| {
                        cx.stop_propagation();
                        this.voice.back = None;
                        this.focus_current(window, cx);
                        cx.notify();
                    })),
            );
        Some(row)
    }

    /// The frame around a pane where it is at work.
    pub(in crate::workspace) fn render_assistant_frame(
        &self,
        pane: &str,
        cx: &App,
    ) -> Option<AnyElement> {
        let model = self.selected_model()?;
        let place = Target::Pane(model.pane_key(pane));
        let lasts = self.is_marked(&place)?;
        let frame = div()
            .debug_selector(|| "assistant-frame".into())
            .absolute()
            .inset_0()
            .border_1()
            .border_color(color(cx));
        Some(marked(
            frame,
            format!("assistant-frame-{pane}").into(),
            lasts,
            cx,
        ))
    }

    /// The same for a row in the drawer.
    pub(in crate::workspace) fn render_assistant_row(
        &self,
        place: &Target,
        is_folded: bool,
        cx: &App,
    ) -> Option<AnyElement> {
        let inside = |screen: &ScreenKey| {
            let model = self.model_for_source(screen.source_id())?;
            let state = model.screen(screen.screen_id())?.snapshot()?;
            let panes = state.panes.keys();
            let panes = panes.map(|id| model.pane_key(id.as_str()));
            let mut marks = panes.filter_map(|pane| self.is_marked(&Target::Pane(pane)));
            marks.next()
        };
        let lasts = self.is_marked(place).or_else(|| match place {
            Target::Screen(screen) if is_folded => inside(screen),
            _ => None,
        })?;
        let id = match place {
            Target::Screen(screen) => format!("assistant-row-{screen}"),
            Target::Pane(pane) => format!("assistant-row-{}", pane.pane_id()),
        };
        let selector = id.clone();
        let row = div()
            .debug_selector(move || selector.clone())
            .absolute()
            .inset_0()
            .bg(cx.theme().foreground.opacity(0.07))
            .border_l_2()
            .border_color(color(cx));
        Some(marked(row, id.into(), lasts, cx))
    }

    /// Its row above the other destinations of the drawer. It opens there, so
    /// the row is gone while its panel is in the drawer. While it is small the
    /// row tells what it does.
    pub(in crate::workspace) fn assistant_navigation(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let is_shown = self.shows_assistant(window, cx);
        if !Voice::has_assistant(cx) || (is_shown && self.assistant_home(cx) == Home::Drawer) {
            return None;
        }
        let mode = self.voice.mode.as_ref();
        let muted: Hsla = rgb(self.appearance.muted).into();
        let (news, state) = match mode.filter(|_| !is_shown) {
            Some(mode) => (self.news(mode, false, cx), doing(mode)),
            None => (None, None),
        };
        let sign = match mode {
            Some(mode) if mode.thinks() || mode.goals.is_open() => working::Turning {
                size: px(13.),
                color: cx.theme().foreground,
            }
            .into_any_element(),
            Some(mode) if mode.listens() => {
                level(mode.level, cx.theme().foreground).into_any_element()
            }
            _ => Icon::new(SIGN).size(chrome_rems(15.)).into_any_element(),
        };
        let (news, color) = news.unzip();
        let state = news.or(state);
        let label = match &state {
            Some(state) => format!("Assistant, {state}"),
            None => "Assistant".into(),
        };
        let hint = state.map(SharedString::from);
        let hint = hint.or_else(|| drawer::nav_shortcut(KeyCommand::Assistant, cx));
        let is_active = mode.is_some() && self.assistant_home(cx) == Home::Island;
        let row = self
            .drawer_nav_row(
                "drawer-assistant",
                sign,
                "Assistant",
                hint,
                is_active,
                window,
                cx,
            )
            .accessibility_label(label)
            .selected(is_active)
            .debug_selector(|| "drawer-assistant".into())
            .on_click(cx.listener(|this, _, window, cx| {
                cx.stop_propagation();
                this.toggle_assistant(window, cx);
            }));
        let mark = color.map(|color| {
            dot(color)
                .debug_selector(|| "assistant-news".into())
                .absolute()
                .top(chrome_rems(6.))
                .left(chrome_rems(19.))
                .border_1()
                .border_color(muted.opacity(0.3))
        });
        Some(
            div()
                .relative()
                .w_full()
                .child(row)
                .children(mark)
                .into_any_element(),
        )
    }
}

/// Where this is in the room that is left, in thousandths of that. Close to an
/// edge it is there.
fn part_of(at: Pixels, free: Pixels) -> u16 {
    if at < px(SNAPS) || free <= px(0.) {
        return 0;
    }
    if free - at < px(SNAPS) {
        return 1000;
    }
    (at / free * 1000.) as u16
}

/// What it is doing, in a word or two.
fn doing(mode: &Mode) -> Option<String> {
    let running = mode.goals.iter().filter(|goal| !goal.is_over()).count();
    match running {
        0 if mode.listens() => Some("Listening".into()),
        0 => None,
        running => Some(format!("{running} running")),
    }
}

/// So much of the height of the window it may take.
fn height(mode: &Mode, window: &Window) -> f32 {
    match mode.asks.is_empty() {
        true => MOST_HEIGHT,
        false if is_low(window) => LOW_HEIGHT,
        false => ASKED_HEIGHT,
    }
}

/// Whether a question and its answers have no room beside other things.
fn is_low(window: &Window) -> bool {
    window.viewport_size().height < chrome_rems(LOW).to_pixels(window.rem_size())
}

/// The mark of something that is new to the user.
fn dot(color: Hsla) -> Div {
    div()
        .flex_none()
        .size(chrome_rems(7.))
        .rounded_full()
        .bg(color)
}

/// The keyboard is often in this field while the user speaks or looks at a
/// terminal, so that it shows this with a quiet line and not with the ring of
/// a form.
fn render_field(mode: &Mode, window: &Window, cx: &App) -> Div {
    let has_keys = mode.input.focus_handle(cx).is_focused(window);
    let line = match has_keys {
        true => cx.theme().muted_foreground.opacity(0.6),
        false => cx.theme().border,
    };
    let field = Textarea::new(&mode.input)
        .appearance(false)
        .bordered(false)
        .w_full()
        .aria_label("Assistant");
    let frame = div()
        .w_full()
        .rounded(chrome_rems(8.))
        .border_1()
        .border_color(line)
        .bg(cx.theme().muted.opacity(0.3))
        .child(field);
    pressed(frame)
        .debug_selector(|| "assistant-field".into())
        .cursor_text()
        .px(chrome_rems(4.))
        .pt(chrome_rems(4.))
}

/// Something that it has said, below what that is the answer to where several
/// can be there.
fn render_message(told: &Told, has_title: bool, cx: &App) -> Div {
    let number = told.number;
    let failed = (told.outcome != Outcome::Reached).then(|| {
        Icon::new(IconName::TriangleAlert)
            .size(chrome_rems(12.))
            .text_color(cx.theme().warning)
    });
    let title = div()
        .flex()
        .w_full()
        .min_w_0()
        .items_center()
        .gap(chrome_rems(5.))
        .text_size(chrome_rems(11.5))
        .text_color(cx.theme().muted_foreground)
        .children(failed)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .child(told.title.clone()),
        );
    div()
        .debug_selector(move || format!("assistant-message-{number}"))
        .flex()
        .flex_none()
        .flex_col()
        .gap(chrome_rems(2.))
        .px(chrome_rems(8.))
        .py(chrome_rems(6.))
        .rounded(chrome_rems(7.))
        .bg(cx.theme().foreground.opacity(0.05))
        .when(
            (has_title && !told.title.is_empty()) || told.outcome != Outcome::Reached,
            |message| message.child(title),
        )
        .child(
            div()
                .debug_selector(|| "assistant-says".into())
                .min_w_0()
                .text_size(chrome_rems(13.))
                .line_height(chrome_rems(19.))
                .child(told.text.clone()),
        )
        .children(render_links(&told.links, number, cx))
}

/// The pages that an answer was found on, by the names of their hosts.
fn render_links(links: &[String], number: usize, cx: &App) -> Option<Div> {
    let links = links.iter().filter_map(|link| WebUrl::parse(link));
    let links = links.enumerate().map(|(n, link)| {
        let host = link.as_str().split("://").nth(1).unwrap_or_default();
        let host = host.split(['/', '?', '#']).next().unwrap_or_default();
        let host = host.trim_start_matches("www.").to_owned();
        let address = SharedString::from(link.as_str().to_owned());
        Button::new(SharedString::from(format!("assistant-link-{number}-{n}")))
            .debug_selector(move || format!("assistant-link-{number}-{n}"))
            .child(
                div()
                    .max_w_full()
                    .truncate()
                    .text_size(chrome_rems(11.5))
                    .text_color(cx.theme().link)
                    .child(host),
            )
            .xsmall()
            .ghost()
            .tooltip(address.clone())
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                cx.open_url(&address);
            })
    });
    let links: Vec<_> = links.collect();
    let row = div().flex().flex_wrap().min_w_0().ml(chrome_rems(-4.));
    (!links.is_empty()).then(|| pressed(row.children(links)))
}

fn render_goal(n: usize, goal: &Goal, cx: &App) -> Div {
    let muted = cx.theme().muted_foreground;
    let icon = |name: IconName, color: Hsla| {
        Icon::new(name)
            .size(chrome_rems(13.))
            .text_color(color)
            .into_any_element()
    };
    let sign = match goal.stage {
        Stage::Works => working::Turning {
            size: px(13.),
            color: muted,
        }
        .into_any_element(),
        Stage::Waits => icon(IconName::Clock, muted),
        Stage::Asks => icon(IconName::CircleQuestionMark, cx.theme().warning),
        Stage::Over(Outcome::Reached) => icon(IconName::Check, cx.theme().success),
        Stage::Over(Outcome::Failed) => icon(IconName::TriangleAlert, cx.theme().warning),
        Stage::Over(Outcome::Stopped) => icon(IconName::Square, muted),
    };
    let title = (!goal.title.is_empty()).then(|| {
        div()
            .text_color(match goal.is_over() {
                true => muted,
                false => cx.theme().foreground,
            })
            .child(goal.title.clone())
    });
    // The question that the model has for it.
    let said = goal.said.clone().map(|said| {
        div()
            .debug_selector(|| "assistant-wants-to-know".into())
            .text_size(chrome_rems(13.5))
            .line_height(chrome_rems(20.))
            .text_color(cx.theme().foreground)
            .child(said)
    });
    div()
        .debug_selector(move || format!("assistant-goal-{n}"))
        .flex()
        .items_start()
        .gap(chrome_rems(6.))
        .child(
            div()
                .flex()
                .flex_none()
                .justify_center()
                .w(chrome_rems(SIGNS))
                .pt(chrome_rems(2.5))
                .child(sign),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .children(title)
                .children(said),
        )
}

fn caption(text: String, cx: &App) -> Div {
    div()
        .text_size(chrome_rems(12.))
        .line_height(chrome_rems(18.))
        .text_color(cx.theme().muted_foreground)
        .child(text)
}

fn render_ask(ask: &Ask, scene: &Scene, cx: &App) -> Div {
    let muted = cx.theme().muted_foreground;
    let mono = crate::terminal::terminal_family(cx);
    let caption = |text: String| caption(text, cx);
    let command = |command: &String| {
        let line = div()
            .min_w_0()
            .text_size(chrome_rems(12.5))
            .line_height(chrome_rems(19.));
        match command.is_empty() {
            true => line.text_color(muted).child("A shell"),
            false => line.font_family(mono.clone()).child(command.clone()),
        }
    };
    let frame = || {
        div()
            .flex()
            .flex_col()
            .px(chrome_rems(8.))
            .py(chrome_rems(4.))
            .rounded(chrome_rems(6.))
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().muted.opacity(0.5))
    };
    let wording = |label: &'static str| {
        ask.text.as_ref().map(|text| {
            let frame = frame().px_0().py_0();
            let stays = |_: &MouseDownEvent, _: &mut Window, cx: &mut App| cx.stop_propagation();
            frame.on_mouse_down(MouseButton::Left, stays).child(
                Textarea::new(text)
                    .appearance(false)
                    .bordered(false)
                    .w_full()
                    .aria_label(label),
            )
        })
    };
    let (what, place, body) = match &ask.job.action {
        Action::Learn { skill, replaces } => {
            let what = match replaces {
                true => format!("Change the skill “{}”?", skill.name),
                false => format!("Remember this as “{}”?", skill.name),
            };
            (what, skill.description.clone(), wording("The skill"))
        }
        Action::Message { pane, picture, .. } => {
            let body = wording("The message");
            let who = scene.who(pane);
            let what = match picture {
                Some(_) => format!("Message with a screenshot to {who}?"),
                None => format!("Message to {who}?"),
            };
            let shows = picture.as_ref().map(|of| match of {
                Shot::Window => "The screenshot shows the whole window.".to_owned(),
                Shot::Pane(of) => {
                    let (who, place) = (scene.who(of), scene.place_of(of));
                    format!("The screenshot shows {who}. {place}")
                }
            });
            let shows = shows.map(|shows| caption(shows).pt(chrome_rems(4.)));
            let picture = ask.job.preview.clone().map(|picture| {
                img(picture)
                    .debug_selector(|| "assistant-ask-picture".into())
                    .mt(chrome_rems(6.))
                    .max_w_full()
                    .h(chrome_rems(220.))
                    .object_fit(ObjectFit::Contain)
                    .rounded(chrome_rems(4.))
            });
            let body = body.map(|body| {
                let body = div().flex().flex_col().child(body);
                body.children(picture).children(shows)
            });
            (what, scene.place_of(pane), body)
        }
        Action::NewScreen {
            name,
            host,
            folder,
            commands,
        } => {
            let host = host.as_deref().unwrap_or("this computer");
            let place = match folder.is_empty() {
                true => format!("On {host}"),
                false => format!("In {folder} on {host}"),
            };
            let body = frame().children(commands.iter().map(command));
            (format!("Run in a new Screen “{name}”?"), place, Some(body))
        }
        Action::Template {
            name,
            host,
            commands,
        } => {
            let host = host.as_deref().unwrap_or("this computer");
            let body = frame().children(commands.iter().map(command));
            let what = format!("Open the template “{name}”?");
            (what, format!("On {host}"), Some(body))
        }
        Action::SaveTemplate { screen, name, .. } => {
            let (screen, host) = scene.screen_name(screen);
            let what = format!("Replace the template “{name}”?");
            (what, format!("With the Screen “{screen}” on {host}"), None)
        }
        Action::Search(question) => {
            let body = frame().child(command(question));
            ("Look this up on the web?".into(), String::new(), Some(body))
        }
        Action::Copy(text) => {
            let body = frame().child(command(text));
            ("Copy this?".into(), String::new(), Some(body))
        }
        Action::View { pane, what } => {
            let body = match what {
                View::Page(page) => Some(frame().child(command(&page.as_str().to_owned()))),
                View::Changes | View::File(_) => None,
            };
            ("Open this page?".into(), scene.place_of(pane), body)
        }
        Action::Split {
            pane, command: run, ..
        } => {
            let body = frame().child(command(run));
            (
                "Run in a new terminal?".into(),
                scene.place_of(pane),
                Some(body),
            )
        }
        Action::Type { pane, command: run } => {
            let body = frame().child(command(run));
            ("Run this?".into(), scene.place_of(pane), Some(body))
        }
        Action::Press { pane, strokes } => {
            let keys: Vec<_> = strokes.iter().map(|stroke| stroke.label()).collect();
            let body = frame().child(command(&keys.join("  ")));
            (
                format!("Press in {}?", scene.who(pane)),
                scene.place_of(pane),
                Some(body),
            )
        }
        Action::Read(pane) => {
            let note = "It has to know what is shown there. That text goes to OpenAI.";
            let what = format!("Read {}?", scene.who(pane));
            (what, scene.place_of(pane), Some(caption(note.into())))
        }
        Action::Look(of) => {
            let note = "It has to see how that looks. The picture goes to OpenAI.";
            let (who, place) = match of {
                Shot::Window => ("the window".into(), String::new()),
                Shot::Pane(pane) => (scene.who(pane), scene.place_of(pane)),
            };
            (format!("Look at {who}?"), place, Some(caption(note.into())))
        }
        Action::Close(target) => {
            let (what, place) = match target {
                Target::Screen(screen) => {
                    let (name, host) = scene.screen_name(screen);
                    (format!("Close the Screen “{name}”?"), host)
                }
                Target::Pane(pane) => {
                    let what = format!("Close {}?", scene.who(pane));
                    (what, scene.place_of(pane))
                }
            };
            let ends = match ask.job.ends {
                0 => None,
                1 => Some("One program ends with it.".into()),
                ends => Some(format!("{ends} programs end with it.")),
            };
            (what, place, ends.map(caption))
        }
        other => {
            let place = match &ask.job.ground {
                Some(Ground::Focus(Some(pane))) => {
                    format!("{}. {}", scene.who(pane), scene.place_of(pane))
                }
                _ => String::new(),
            };
            (format!("{}?", other.label()), place, None)
        }
    };
    let why = ask.why();
    div()
        .flex()
        .flex_none()
        .flex_col()
        .px(chrome_rems(8.))
        .pt(chrome_rems(4.))
        .child(
            div()
                .text_size(chrome_rems(13.5))
                .line_height(chrome_rems(20.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(cx.theme().foreground)
                .child(what),
        )
        .child(caption(place).pb(chrome_rems(4.)))
        .children(body)
        .when(!why.is_empty(), |list| {
            let why = caption(why.to_string()).text_color(cx.theme().warning);
            list.child(why.pt(chrome_rems(4.)))
        })
        .when(ask.is_hidden(), |list| {
            let hint = caption(HIDES.into()).text_color(cx.theme().warning);
            list.child(hint.pt(chrome_rems(4.)))
        })
}
