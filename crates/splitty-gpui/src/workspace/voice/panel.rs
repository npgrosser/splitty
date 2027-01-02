//! What the assistant shows: what it hears, what it works on, what it has told
//! the user and what waits for them, and its marks where it is at work. None of
//! that lies large on a terminal for good. It is an island that the user can
//! move, or it is in the pinned drawer. The island is a small pill that stays
//! where it is. What was said or is asked opens beside it and goes by itself,
//! and the field and the controls come only when the user wants them.
use super::acts::{Ground, MARKED};
use super::mode::{wants, Agrees, Ask, Ear, Mode, Trouble, Wants};
use super::*;
use crate::voice::Voice;
use gpui_kit::base::Selectable as _;
use gpui_kit::component::input::Textarea;
use splitty_client_core::assistant::{
    exact, is_among, Action, Files, Goal, Goals, Outcome, Scene, Shot, Stage, Target, Told, View,
};
use splitty_client_core::external_links::{UserHome, WebUrl};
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
/// An answer begins to fade once there was time to read it: so long for any,
/// and for each letter.
const READS: Duration = Duration::from_secs(4);
const READS_LETTER: Duration = Duration::from_millis(50);
const READS_AT_MOST: Duration = Duration::from_secs(40);
/// It fades for so long, and the pointer can still bring it back. One that was
/// read begins anew once the next one comes, so it is there for this long then.
const DIMS: Duration = Duration::from_secs(3);
/// What the pointer was on is all there for at least so long after that.
const LINGERS: Duration = Duration::from_secs(3);
/// What nobody has looked at for so long is no news any more.
const FRESH: Duration = Duration::from_secs(120);
/// Whoever types elsewhere for so long has read what has opened.
const READ: Duration = Duration::from_secs(2);
/// What is left of the island while the user types in a terminal.
const AWAY: f32 = 0.14;
/// Closer to an edge than this it goes there.
const SNAPS: f32 = 40.;
/// The height of the pill, and what opens beside it: how far from it, how far
/// that moves while it comes and goes, and how long that takes.
const PILL: f32 = 26.;
const GAP: f32 = 5.;
const SLIDES: f32 = 6.;
const COMES: Duration = Duration::from_millis(160);
const GOES: Duration = Duration::from_millis(280);
/// Less than this is a click that has slipped.
const SLIPS: f32 = 4.;
/// The signs before the words and the goals share a column.
const SIGNS: f32 = 26.;
/// Between two rows.
const GAPS: f32 = 4.;
/// So many files are named in a question.
const MOST_NAMED: usize = 20;
/// The microphone in the pill, and the ways that are there while the pointer is
/// on that.
const EAR: f32 = 24.;
const WAYS: f32 = 48.;
pub(super) const SIGN: IconName = IconName::AudioLines;

/// Where it stands.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Home {
    /// Above the destinations of the pinned drawer.
    Drawer,
    /// Above the panes, where the user has put it.
    Island,
}

/// How much of it is there.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Shape {
    /// All of it, in the drawer.
    Drawer,
    /// Beside the pill, and only what was said or is asked.
    #[default]
    Bubble,
    /// The same while the user is in there, with the field and the controls.
    Panel,
}

/// What was drawn last.
#[derive(Default)]
struct Drawn {
    /// The messages from the top, and how many rows there were.
    messages: Vec<usize>,
    rows: usize,
    /// Those of them that were not about to go.
    stood: Vec<usize>,
    /// The goals below them, each with its place among all, and whether it was
    /// not about to go.
    goals: Vec<(usize, Goal, bool)>,
    shape: Shape,
    trouble: Option<Trouble>,
    /// The user was asked something. That is not there any more once they have
    /// answered, so it cannot fade.
    asked: bool,
}

/// A message or a goal that makes room for the others.
struct Leaving<T> {
    what: T,
    since: Instant,
    height: Pixels,
}

/// What fades by itself: a message with its number, or the trouble.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Fading {
    Message(usize),
    Trouble,
}

/// The pointer was on it: since when, how much of it was there then, and how
/// long it stays after that at least.
#[derive(Clone, Copy)]
struct Touched {
    since: Instant,
    from: f32,
    until: Option<Instant>,
}

/// How much of the time has passed in which a row goes, and how high it was.
type Gone = Option<(f32, Pixels)>;

impl<T> Leaving<T> {
    fn gone(&self, now: Instant) -> Gone {
        let time = now.duration_since(self.since).as_secs_f32() / GOES.as_secs_f32();
        Some((time.min(1.), self.height))
    }
}

/// The user moves the island.
#[derive(Clone, Copy)]
struct Drag {
    from: Point<Pixels>,
    /// How far from the pill they hold it.
    hold: Point<Pixels>,
    /// None until it has moved.
    spot: Option<Spot>,
}

const HIDES: &str = "This covers some of what the key answers. Drag it aside to read that.";

/// What of it the user wants to see.
#[derive(Default)]
pub(super) struct Shows {
    /// All messages are open in a panel of their own.
    has_all: bool,
    /// The last message that the user has put away, or has typed past.
    folded: usize,
    /// The last one that they have seen.
    seen: usize,
    /// The trouble that they have put away.
    trouble: Option<SharedString>,
    /// The questions of the model that they have put away.
    put_off: Vec<Wants>,
    /// Since when they type elsewhere with this message in view.
    typed: Option<(usize, Instant)>,
    /// Since when a message is there to be read.
    came: RefCell<HashMap<usize, Instant>>,
    /// Those that have had their time, or were put away. Another answer does
    /// not bring them back.
    over: RefCell<HashSet<usize>>,
    /// Those that were in view just now. None of them goes while the pointer is
    /// on the panel.
    pub(super) in_view: RefCell<Vec<usize>>,
    is_pointed_at: Cell<bool>,
    /// What of it the pointer was on.
    touched: RefCell<HashMap<Fading, Touched>>,
    /// How much of all that is open beside the pill has not faded yet, as it
    /// was drawn last.
    pub(super) left: Cell<f32>,
    /// The same for each message. One on its way out stays as faded as it was.
    pub(super) levels: RefCell<HashMap<usize, f32>>,
    trouble_goes: RefCell<Option<Task<()>>>,
    /// The same for the pill.
    is_pill_pointed_at: Cell<bool>,
    /// Where the ways are that come out of the pill then.
    ways: Rc<Cell<Bounds<Pixels>>>,
    /// The pointer was in the window.
    had_pointer: Cell<bool>,
    drawn: RefCell<Drawn>,
    leaving: RefCell<Vec<Leaving<usize>>>,
    goals_leaving: RefCell<Vec<Leaving<(usize, Goal)>>>,
    /// The goals that the user has had in view, and those that they have put
    /// away in the island. The list is back with the next one.
    listed: RefCell<Vec<String>>,
    unlisted: RefCell<Vec<String>>,
    /// What they were told before the panel was closed.
    pub(super) before: Goals,
    scroll: ScrollHandle,
    /// Where the questions began in the rows that were drawn last, and how many.
    questions: Cell<(usize, usize)>,
    /// The room for the island, the pill in that, and what is open beside it.
    room: Rc<Cell<[Bounds<Pixels>; 3]>>,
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

/// What is on its way out. It is drawn, and every click goes through it.
struct Untouched(AnyElement);

impl Element for Untouched {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.0.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        // What takes the pointer is found here, and there is no room for that.
        let bounds = Bounds::default();
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            self.0.prepaint(window, cx);
        });
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (): &mut (),
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.0.paint(window, cx);
    }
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

#[cfg(all(test, feature = "ui-test-support"))]
impl Shows {
    /// As if no row of the list had been in view.
    pub(super) fn forget_listed(&self) {
        self.listed.take();
    }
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

    /// Whether the user is asked something that they have not put away. Only a
    /// question of the model can be: nothing happens without an answer to the
    /// others.
    pub(super) fn asks_user(&self, mode: &Mode) -> bool {
        let mut questions = mode.questions();
        !mode.asks.is_empty() || questions.any(|it| !self.voice.shows.put_off.contains(&it))
    }

    /// What it works on, as the island lists it. An answer stands for its goal
    /// by itself, and a question comes alone.
    fn tasks<'a>(&self, mode: &'a Mode, cx: &App) -> Vec<(usize, &'a Goal)> {
        let is_task = |goal: &Goal| {
            let is_told = goal.is_over() && goal.said.is_some();
            !goal.title.is_empty() && goal.stage != Stage::Asks && !is_told
        };
        let goals = mode.goals.iter().enumerate();
        let tasks: Vec<_> = goals.filter(|(_, goal)| is_task(goal)).collect();
        let unlisted = self.voice.shows.unlisted.borrow();
        let is_new = |goal: &Goal| !is_among(&unlisted, &goal.title);
        let lists = Voice::lists_tasks(cx) && !self.asks_user(mode);
        match lists && tasks.iter().any(|(_, goal)| is_new(goal)) {
            true => tasks,
            false => Vec::new(),
        }
    }

    /// A goal that has come brings the list back, with all that is in there.
    fn note_tasks(&self, mode: &Mode, cx: &App) {
        let shows = &self.voice.shows;
        if !self.tasks(mode, cx).is_empty() {
            shows.unlisted.take();
        }
        let goals = mode.goals.iter();
        let goals = goals.filter(|goal| !(goal.is_over() && goal.said.is_some()));
        let titles: Vec<_> = goals.map(|goal| goal.title.clone()).collect();
        for list in [&shows.listed, &shows.unlisted] {
            let mut list = list.borrow_mut();
            list.retain(|title| is_among(&titles, title));
        }
    }

    /// Whether more of it is there than its sign. What waits for an answer is
    /// always in view.
    fn shows_assistant(&self, window: &Window, cx: &App) -> bool {
        let Some(mode) = &self.voice.mode else {
            return false;
        };
        let has_news = || {
            let now = cx.background_executor().now();
            let is_new = mode.goals.last_told() > self.voice.shows.folded;
            (is_new && !self.messages_in_view(mode, now).is_empty())
                || self.has_trouble(mode)
                || !self.tasks(mode, cx).is_empty()
        };
        match self.assistant_home(cx) {
            // It covers nothing there, so that it is open or closed.
            Home::Drawer => true,
            // It is on what they look at.
            Home::Island => {
                mode.has_keyboard(window, cx)
                    || self.asks_user(mode)
                    || (self.user_types(cx).is_none() && has_news())
            }
        }
    }

    /// Whether something is wrong that the user has not put away.
    fn has_trouble(&self, mode: &Mode) -> bool {
        let trouble = mode.trouble.as_ref().map(|trouble| &trouble.text);
        trouble.is_some() && trouble != self.voice.shows.trouble.as_ref()
    }

    /// The user has seen what was there. Only its sign is left of that.
    pub(super) fn fold_assistant(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mode) = self.voice.mode.as_ref().filter(|it| it.asks.is_empty()) else {
            return;
        };
        self.voice.shows.put_off = mode.questions().collect();
        self.assistant_returns_keyboard(window, cx);
        self.put_assistant_away(true, cx);
    }

    /// What lies on a terminal goes.
    fn put_assistant_away(&mut self, is_folded: bool, cx: &mut Context<Self>) {
        let Some(mode) = &self.voice.mode else {
            return;
        };
        let (last, trouble) = (mode.goals.last_told(), mode.trouble.as_ref());
        let trouble = trouble.map(|trouble| trouble.text.clone());
        let is_seen = is_folded || !self.has_unread(mode, cx);
        let told: Vec<_> = mode.goals.told().iter().map(|told| told.number).collect();
        let shows = &mut self.voice.shows;
        // Whoever only types on has not put away what was never there, such as
        // behind a question. What they have put away before stays away.
        let listed = shows.listed.borrow();
        let goals = mode.goals.iter().map(|goal| goal.title.clone());
        let goals = goals.filter(|title| is_folded || is_among(&listed, title));
        shows.unlisted.borrow_mut().extend(goals);
        drop(listed);
        (shows.folded, shows.trouble) = (last, trouble);
        if is_seen {
            shows.seen = last;
            shows.over.borrow_mut().extend(told);
        }
        cx.notify();
    }

    /// Show what its sign tells of: a question, a problem or an answer that the
    /// user has not read. Whatever they have read stays away.
    pub(super) fn unfold_assistant(&mut self, cx: &mut Context<Self>) {
        let Some(mode) = &self.voice.mode else {
            return;
        };
        let is_unread = self.has_unread(mode, cx);
        let last = mode.goals.last_told();
        if let Some(trouble) = &mode.trouble {
            trouble.came.set(None);
        }
        let shows = &mut self.voice.shows;
        (shows.trouble, shows.put_off) = (None, Vec::new());
        if is_unread {
            shows.folded = last.saturating_sub(1);
            shows.came.borrow_mut().remove(&last);
            shows.over.borrow_mut().remove(&last);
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
        (shows.trouble, shows.put_off) = (None, Vec::new());
        (shows.folded, shows.seen) = (goals.last_told(), goals.last_told());
        goals
    }

    /// The mode ends. What it has said is there again the next time.
    pub(super) fn assistant_ends(&mut self, goals: Goals) {
        let shows = &mut self.voice.shows;
        (shows.before, shows.has_all) = (goals.ended(), false);
    }

    /// The user types somewhere else. What has opened by itself above their
    /// terminal does not stay there. `goes_on` is whether they have not paused
    /// since the key before.
    pub(super) fn assistant_is_passed(
        &mut self,
        now: Instant,
        goes_on: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(mode) = &self.voice.mode else {
            return;
        };
        let (last, shows) = (mode.goals.last_told(), &self.voice.shows);
        // What came while they typed was never there. It is once they pause,
        // and a problem with it.
        let is_new = last > shows.folded;
        let was_there = is_new && shows.came.borrow().contains_key(&last);
        let trouble = mode.trouble.as_ref().filter(|_| self.has_trouble(mode));
        let had_trouble = trouble.is_some_and(|trouble| trouble.came.get().is_some());
        let (listed, tasks) = (shows.listed.borrow(), self.tasks(mode, cx));
        let mut tasks = tasks.iter().map(|(_, goal)| &goal.title);
        let has_tasks = tasks.len() > 0;
        let is_unseen = (is_new && !was_there)
            || (trouble.is_some() && !had_trouble)
            || tasks.any(|it| !is_among(&listed, it));
        drop(listed);
        let shows = &mut self.voice.shows;
        if is_unseen || !(was_there || had_trouble || has_tasks) {
            shows.typed = None;
            return;
        }
        match shows.typed {
            Some((number, since)) if number == last && goes_on => {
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
            Some(mode) if self.shows_assistant(window, cx) => {
                mode.questions_are_drawn(cx.background_executor().now());
                self.render_panel(mode, Shape::Drawer, false, window, cx)
                    .max_h(relative(height(mode, window)))
            }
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

    /// The island: the pill, and beside it what there is to read or to write.
    /// The pill stays where it is, whatever opens.
    fn render_island(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.assistant_home(cx) != Home::Island || !Voice::has_assistant(cx) {
            return None;
        }
        if let Some(mode) = &self.voice.mode {
            self.note_tasks(mode, cx);
        }
        let bubble = self.render_bubble(window, cx);
        let pill = self.render_pill(window, cx);
        let shows = &self.voice.shows;
        if bubble.is_none() {
            let [room, pill, _] = shows.room.get();
            shows.room.set([room, pill, Bounds::default()]);
        }
        if bubble.is_none() && pill.is_none() {
            return None;
        }
        let spot = shows.drag.and_then(|drag| drag.spot);
        let spot = spot.or(shows.aside.flatten());
        let spot = spot.unwrap_or_else(|| Voice::settings(cx).island);
        let (x, y) = (spot.x.min(1000), spot.y.min(1000));
        let space = |part: u16| {
            let mut space = div();
            space.style().flex_grow = Some(f32::from(part));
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
        let row = |n: usize, child: AnyElement| {
            let child = div()
                .relative()
                .flex()
                .flex_col()
                .min_h_0()
                .max_w_full()
                .child(measured(n))
                .child(child);
            let row = div().flex().w_full().min_h_0().child(space(x));
            row.child(child).child(space(1000 - x))
        };
        // Its share of the room that the pill leaves is above the pill.
        let part = f32::from(y) / 1000.;
        let bubble = bubble.map(|(bubble, shown, left)| {
            let away = GAP - SLIDES * (1. - shown);
            let place = div().absolute().left_0().right_0().flex().flex_col();
            let place = match y <= 500 {
                true => place
                    .top(relative(part))
                    .mt(chrome_rems(PILL * (1. - part) + away))
                    .bottom_0(),
                false => place
                    .bottom(relative(1. - part))
                    .mb(chrome_rems(PILL * part + away))
                    .top_0()
                    .justify_end(),
            };
            place.opacity(shown * left).child(row(2, bubble))
        });
        let pill = pill.map(|pill| {
            let place = div().absolute().size_full().flex().flex_col();
            let place = place.child(space(y)).child(row(1, pill).flex_none());
            place.child(space(1000 - y))
        });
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
        let room = div()
            .absolute()
            .top(chrome_rems(self.appearance.tab_height + 5.))
            .right(chrome_rems(MARGIN))
            .left(chrome_rems(MARGIN))
            .bottom(chrome_rems(MARGIN))
            .child(measured(0))
            .child(follows.absolute().size_0())
            .children(pill)
            .children(bubble)
            .when(self.takes_screenshot(), |room| room.opacity(0.));
        Some(room.into_any_element())
    }

    /// What is open beside the pill, how much of it is there while it comes or
    /// goes, and how much of it has not faded by itself.
    fn render_bubble(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<(AnyElement, f32, f32)> {
        let shows = &self.voice.shows;
        let mode = self.voice.mode.as_ref();
        let is_open = self.shows_assistant(window, cx);
        let (to, takes) = match is_open {
            true => (1., COMES),
            false => (0., GOES),
        };
        let motion = Transition::new(takes).easing(Easing::EaseOut);
        let shown = transition("assistant-bubble", to, motion, window, cx);
        let (shape, can_fade) = {
            let drawn = shows.drawn.borrow();
            let has_goals = drawn.goals.iter().any(|(.., stood)| *stood);
            let has_some = has_goals || !drawn.stood.is_empty() || drawn.trouble.is_some();
            let is_there = has_some || drawn.shape == Shape::Panel;
            (drawn.shape, is_there && !drawn.asked)
        };
        let mode = mode.filter(|_| is_open || (shown > 0. && can_fade));
        let Some(mode) = mode else {
            shows.drawn.take();
            shows.leaving.take();
            shows.goals_leaving.take();
            shows.is_pointed_at.set(false);
            // Nothing of the next question was in view.
            shows.questions.set((0, 0));
            return None;
        };
        if is_open && shown >= 1. {
            mode.questions_are_drawn(cx.background_executor().now());
        }
        let shape = match is_open {
            true if mode.has_keyboard(window, cx) => Shape::Panel,
            true => Shape::Bubble,
            false => shape,
        };
        if is_open {
            shows.left.set(self.left_of_bubble(mode, shape, cx));
        }
        let left = shows.left.get();
        let is_wide = shape == Shape::Panel || !mode.asks.is_empty();
        let bubble = menu_style::panel(&self.appearance)
            .map(|bubble| match is_wide {
                true => bubble.w(chrome_rems(WIDE)),
                // It gets no narrower while it is open.
                false => {
                    let [.., before] = shows.room.get();
                    bubble.max_w(chrome_rems(WIDE)).min_w(before.size.width)
                }
            })
            .max_h(window.viewport_size().height * height(mode, window))
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                self.render_panel(mode, shape, !is_open, window, cx)
                    .min_h_0(),
            );
        let bubble = match is_open {
            true => bubble.into_any_element(),
            false => Untouched(bubble.into_any_element()).into_any_element(),
        };
        Some((bubble, shown, left))
    }

    /// All of it that stays: whether it hears, what it works on, and whether
    /// there is something to read. A click on the microphone in it pauses that.
    /// While the user types below it, it is hardly there and takes no click.
    fn render_pill(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let is_open = self.shows_assistant(window, cx);
        let is_away = self.user_types(cx).is_some() && !is_open;
        let back = self.render_way_back(cx);
        let is_there = back.is_some() || self.voice.mode.is_some();
        let (to, takes) = match is_there {
            true if is_away => (AWAY, COMES),
            true => (1., COMES),
            false => (0., GOES),
        };
        let motion = Transition::new(takes).easing(Easing::EaseOut);
        let shown = transition("assistant-pill", to, motion, window, cx);
        // The microphone is at the edge that the pill grows away from, so that
        // it stays below the pointer whatever comes and goes beside it.
        let spot = self.voice.shows.aside.flatten();
        let is_right = spot.unwrap_or_else(|| Voice::settings(cx).island).x > 500;
        if !is_there {
            self.voice.shows.is_pill_pointed_at.set(false);
        }
        let pill = div()
            .id("assistant-pill")
            .flex()
            .when(is_right, |pill| pill.flex_row_reverse())
            .flex_none()
            .items_center()
            .h(chrome_rems(PILL))
            .rounded_full()
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().popover)
            .text_color(cx.theme().foreground)
            .opacity(shown);
        if !is_there {
            let sign = Icon::new(SIGN)
                .size(chrome_rems(13.))
                .text_color(cx.theme().muted_foreground);
            let pill = pill.px(chrome_rems(9.)).child(sign);
            return (shown > 0.).then(|| pill.into_any_element());
        }
        let sign = self.voice.mode.as_ref().map(|mode| {
            let has_keyboard = mode.has_keyboard(window, cx);
            // What was put away or has had its time is not in what is open.
            let put_off = &self.voice.shows.put_off;
            let hides_question = mode.questions().any(|it| put_off.contains(&it));
            let hides_trouble = mode.trouble.is_some() && !self.has_trouble(mode);
            let has_all = has_keyboard || !(hides_question || hides_trouble);
            let (label, color) = self.news(mode, is_open && has_all, cx).unzip();
            // What is listed beside it needs no number.
            let lists = has_keyboard || !self.tasks(mode, cx).is_empty();
            let counts = mode.goals.is_open() && !(is_open && lists);
            let words = Voice::settings(cx).shows_words && !mode.words.is_empty();
            let label = label
                .or_else(|| words.then(|| mode.words.to_string()))
                .or_else(|| doing(mode).filter(|_| counts));
            let muted = cx.theme().muted_foreground;
            let sign = match mode.listens() {
                true => level(mode.level, muted).into_any_element(),
                false => Icon::new(IconName::MicOff)
                    .size(chrome_rems(13.))
                    .text_color(muted)
                    .into_any_element(),
            };
            let sign = div()
                .flex()
                .items_center()
                .justify_center()
                .w(chrome_rems(EAR))
                .child(sign);
            let is_news = color.is_some();
            let content = label.map(|label| {
                div()
                    .flex()
                    .items_center()
                    .gap(chrome_rems(6.))
                    .px(chrome_rems(5.))
                    .text_size(chrome_rems(12.))
                    .text_color(muted)
                    .children(color.map(dot))
                    .child(div().max_w(chrome_rems(240.)).truncate().child(label))
            });
            let parts = div()
                .flex()
                .items_center()
                .px(chrome_rems(3.))
                .when(is_right, |parts| parts.flex_row_reverse());
            if is_away {
                return parts.child(sign).children(content);
            }
            let (name, tip) = ear_tip(mode, cx);
            let ear = Button::new("assistant-pill-microphone")
                .debug_selector(|| "assistant-pill-microphone".into())
                .child(sign)
                .xsmall()
                .ghost()
                .px_0()
                .rounded(px(24.))
                .accessibility_label(name)
                .tooltip(tip)
                .on_click(cx.listener(|this, _, window, cx| {
                    cx.stop_propagation();
                    if !std::mem::take(&mut this.voice.shows.was_moved) {
                        this.turn_assistant_ear(window, cx);
                    }
                }));
            let unfold = content.map(|content| {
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
                        // Whoever wants to read an answer goes on typing where
                        // they are.
                        match is_news {
                            true => this.unfold_assistant(cx),
                            false => this.turn_assistant_field(window, cx),
                        }
                    }))
            });
            parts
                .capture_any_mouse_down(cx.listener(Self::hold_island))
                .child(ear)
                .children(unfold)
        });
        // Without the mode it is only the way back.
        let name = if sign.is_some() {
            "assistant-pill"
        } else {
            "assistant-left"
        };
        let has_ways = self.voice.shows.is_pill_pointed_at.get() && !is_away;
        let mode = self.voice.mode.as_ref().filter(|_| has_ways);
        let ways = mode.map(|mode| self.render_pill_ways(mode, window, cx));
        let has_ways = ways.is_some();
        if !has_ways {
            self.voice.shows.ways.take();
        }
        let pill = pill
            .debug_selector(move || name.into())
            .children(sign)
            .children(back.filter(|_| !is_away))
            .children(ways)
            // They take no room, so that nothing moves below the pointer.
            .when(has_ways, |pill| match is_right {
                true => pill.ml(chrome_rems(-WAYS)),
                false => pill.mr(chrome_rems(-WAYS)),
            });
        let pill = match is_away {
            true => pill,
            false => pill
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()),
        };
        // A key that was pressed does not move the pointer away.
        let pill = pill
            .hover_listener_mode(HoverListenerMode::InputModalityIndependent)
            .on_hover(cx.listener(|this, is_pointed_at: &bool, _, cx| {
                let shows = &this.voice.shows;
                shows.is_pill_pointed_at.set(*is_pointed_at);
                cx.notify();
            }));
        Some(pill.into_any_element())
    }

    /// The ways to write and to the end, for as long as the pointer is on the
    /// pill.
    fn render_pill_ways(&self, mode: &Mode, window: &Window, cx: &mut Context<Self>) -> Div {
        let muted = cx.theme().muted_foreground;
        let way = |id: &'static str, icon: IconName, label: &'static str| {
            Button::new(id)
                .debug_selector(move || id.into())
                .icon(Icon::new(icon).text_color(muted))
                .xsmall()
                .ghost()
                .rounded(px(24.))
                .accessibility_label(label)
                .tooltip(label)
        };
        let write = match mode.has_keyboard(window, cx) {
            true => "Put the field away",
            false => "Write",
        };
        let write = way("assistant-pill-write", IconName::Pencil, write);
        let close = way("assistant-pill-close", IconName::X, close_label(mode));
        let place = self.voice.shows.ways.clone();
        let measured = canvas(move |bounds, _, _| place.set(bounds), |_, (), _, _| {});
        div()
            .relative()
            .child(measured.absolute().size_full())
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .w(chrome_rems(WAYS))
            .capture_any_mouse_down(cx.listener(Self::hold_island))
            .child(write.on_click(cx.listener(|this, _, window, cx| {
                cx.stop_propagation();
                if !std::mem::take(&mut this.voice.shows.was_moved) {
                    this.turn_assistant_field(window, cx);
                }
            })))
            .child(close.on_click(cx.listener(|this, _, window, cx| {
                cx.stop_propagation();
                if !std::mem::take(&mut this.voice.shows.was_moved) {
                    this.close_assistant(window, cx);
                }
            })))
    }

    /// The pill opens the field, and puts it away again. What waits for an
    /// answer stays without it.
    fn turn_assistant_field(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mode) = &self.voice.mode else {
            return;
        };
        match (mode.has_keyboard(window, cx), mode.asks.is_empty()) {
            (false, _) => self.focus_assistant(window, cx),
            (true, true) => self.fold_assistant(window, cx),
            (true, false) => {
                self.assistant_returns_keyboard(window, cx);
                cx.notify();
            }
        }
    }

    /// Where the island is, with all that is open beside the pill.
    fn island(&self) -> Bounds<Pixels> {
        let [_, pill, bubble] = self.voice.shows.room.get();
        match bubble.is_empty() {
            true => pill,
            false => pill.union(&bubble),
        }
    }

    fn hold_island(&mut self, event: &MouseDownEvent, _: &mut Window, _: &mut Context<Self>) {
        self.voice.shows.was_moved = false;
        if event.button == MouseButton::Left {
            let [_, pill, _] = self.voice.shows.room.get();
            self.voice.shows.drag = Some(Drag {
                from: event.position,
                hold: event.position - pill.origin,
                spot: None,
            });
        }
    }

    fn move_island(&mut self, to: Point<Pixels>, cx: &mut Context<Self>) {
        let [room, pill, _] = self.voice.shows.room.get();
        let Some(drag) = &mut self.voice.shows.drag else {
            return;
        };
        let way = to - drag.from;
        if drag.spot.is_none() && way.x.abs().max(way.y.abs()) < px(SLIPS) {
            return;
        }
        let corner = to - drag.hold - room.origin;
        let free = room.size - pill.size;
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
        let [_, pill, bubble] = self.voice.shows.room.get();
        let ways = self.voice.shows.ways.get();
        let view = self.panes.get(pane);
        self.assistant_home(cx) == Home::Island
            && view.is_some_and(|view| {
                let terminal = view.terminal.clone();
                terminal.update(cx, |terminal, _| {
                    terminal.is_written_in(pill)
                        || (!bubble.is_empty() && terminal.is_written_in(bubble))
                        || (!ways.is_empty() && terminal.is_written_in(ways))
                })
            })
    }

    /// Leave the text that a key answers, where a corner is free. Once for each
    /// question, so that nobody has to run after it.
    pub(super) fn assistant_steps_aside(&mut self, pane: &PaneKey, cx: &mut Context<Self>) {
        let ([room, ..], island) = (self.voice.shows.room.get(), self.island());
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
    /// its time, and one that went because they typed had not. After a while
    /// it is no news either.
    fn has_unread(&self, mode: &Mode, cx: &App) -> bool {
        let (shows, last) = (&self.voice.shows, mode.goals.last_told());
        let now = cx.background_executor().now();
        let came = shows.came.borrow().get(&last).copied();
        let is_fresh = came.is_none_or(|came| now.duration_since(came) < FRESH);
        let is_passed = last == shows.folded && is_fresh;
        last > shows.seen && (is_passed || !self.messages_in_view(mode, now).is_empty())
    }

    /// What its sign says that the user does not see otherwise, and its color.
    pub(super) fn news(&self, mode: &Mode, is_open: bool, cx: &App) -> Option<(String, Hsla)> {
        let warning = cx.theme().warning;
        if is_open {
            None
        } else if mode.has_question() {
            Some(("Question".into(), warning))
        } else if mode.trouble.is_some() {
            Some(("Problem".into(), warning))
        } else if self.has_unread(mode, cx) {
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
            .map(|told| render_message(told, Shape::Drawer, cx).into_any_element())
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
            && mode.is_some_and(|mode| self.asks_user(mode) || mode.has_keyboard(window, cx))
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
            if !mode.asks.is_empty() {
                mode.is_asked_from(now);
            }
            cx.notify();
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
    /// user, and below that what stays where it is: the field and the controls.
    /// While it `fades` it is as it was drawn last.
    fn render_panel(
        &self,
        mode: &Mode,
        shape: Shape,
        fades: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let hears = mode.listens() || mode.pauses();
        let writes = match shape {
            Shape::Drawer => !hears || mode.is_typing(window, cx) || !mode.is_empty(cx),
            Shape::Bubble => false,
            Shape::Panel => true,
        };
        let writes = writes && !mode.is_held;
        let is_island = shape != Shape::Drawer;
        let trouble = match shape {
            _ if fades => self.voice.shows.drawn.borrow().trouble.clone(),
            Shape::Drawer => mode.trouble.clone(),
            _ => mode.trouble.clone().filter(|_| self.has_trouble(mode)),
        };
        if !fades {
            self.note_questions(mode);
        }
        let messages = self.messages_drawn(mode, fades, window, cx);
        let goals = self.goals_drawn(mode, shape, fades, window, cx);
        let drawn = messages.iter().map(|(told, _)| told.number).collect();
        let goals_drawn = goals
            .iter()
            .map(|(n, goal, gone)| (*n, goal.clone(), gone.is_none()));
        let goals_drawn: Vec<_> = goals_drawn.collect();
        let (rows, first) = self.render_rows(mode, shape, messages, goals, window, cx);
        if !fades {
            let shows = &self.voice.shows;
            let drawn = Drawn {
                messages: drawn,
                rows: rows.len(),
                stood: shows.in_view.borrow().clone(),
                goals: goals_drawn,
                shape,
                trouble: trouble.clone(),
                asked: mode.has_question(),
            };
            let before = shows.drawn.replace(drawn);
            let drawn = shows.drawn.borrow();
            let is_other = (&before.messages, &before.goals, before.rows)
                != (&drawn.messages, &drawn.goals, drawn.rows);
            let questions = (first, mode.asks.len());
            if shows.questions.replace(questions) != questions || is_other {
                // Only then it is known what of them is in view.
                cx.defer_in(window, |_, _, cx| cx.notify());
            }
            // What is new comes into view with its beginning.
            let now = (mode.goals.last_told(), mode.asks.len());
            if shows.scrolled.replace(now) != now {
                shows.scroll.scroll_to_top_of_item(first);
            }
        }
        let is_bare = shape == Shape::Bubble;
        let left = self.left_around_rows(shape);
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
                this.point_at_assistant(*is_pointed_at, cx);
                cx.notify();
            }))
            .when(is_bare, |panel| panel.relative().group("assistant-bubble"))
            .when(!rows.is_empty(), |panel| {
                panel.child(
                    div()
                        .id("assistant-rows")
                        .debug_selector(|| "assistant-rows".into())
                        .flex()
                        .flex_col()
                        .min_h_0()
                        .gap(chrome_rems(GAPS))
                        .map(|list| match is_island {
                            true => list.py(chrome_rems(5.)),
                            false => list.pt(chrome_rems(6.)).pb(chrome_rems(4.)),
                        })
                        .overflow_y_scroll()
                        .track_scroll(&self.voice.shows.scroll)
                        .on_scroll(|_, _, cx| cx.stop_propagation())
                        .children(rows),
                )
            })
            .when(!mode.asks.is_empty(), |panel| {
                let answers = self.render_answers(mode, window, cx);
                panel.child(match is_island {
                    true => answers.px(chrome_rems(12.)).border_b_0(),
                    false => answers,
                })
            })
            .children(trouble.map(|trouble| {
                // In the drawer it lasts for as long as it is wrong.
                let lasts = !is_island && trouble.is_about_the_key;
                let level = match lasts {
                    true => 1.,
                    false => self.level_of_trouble(&trouble, window, cx) / left,
                };
                self.render_trouble(&trouble, cx).opacity(level.min(1.))
            }))
            .map(|panel| match shape {
                Shape::Drawer => panel
                    .children(self.render_way_back(cx).map(pressed))
                    .when(writes, |panel| panel.child(render_field(mode, window, cx)))
                    .child(self.render_controls(mode, writes, cx)),
                Shape::Panel => panel.child(self.render_line(mode, writes, window, cx)),
                Shape::Bubble => panel.children(
                    mode.asks
                        .is_empty()
                        .then(|| self.render_put_away(cx).into_any_element()),
                ),
            })
    }

    /// The way to put a message away. It is there only for who points at that.
    fn render_put_away(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        div()
            .absolute()
            .top(chrome_rems(3.))
            .right(chrome_rems(3.))
            .rounded(chrome_rems(5.))
            .bg(cx.theme().popover)
            .opacity(0.)
            .group_hover("assistant-bubble", |button| button.opacity(1.))
            .child(pressed(
                Button::new("assistant-fold")
                    .debug_selector(|| "assistant-fold".into())
                    .icon(Icon::new(IconName::X).text_color(muted))
                    .xsmall()
                    .ghost()
                    .accessibility_label("Put away")
                    .on_click(cx.listener(|this, _, window, cx| {
                        cx.stop_propagation();
                        this.fold_assistant(window, cx);
                    })),
            ))
    }

    /// The field of the island, with the controls in the same line.
    fn render_line(
        &self,
        mode: &Mode,
        writes: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        div()
            .flex()
            .flex_none()
            .items_end()
            .gap(chrome_rems(2.))
            .p(chrome_rems(4.))
            .child(pressed(self.render_ear(mode, cx)).pb(chrome_rems(3.)))
            .child(div().flex_1().min_w_0().when(writes, |place| {
                place.child(render_field(mode, window, cx).p_0())
            }))
            .children(
                self.render_thinks(mode, cx)
                    .map(|it| it.pb(chrome_rems(9.))),
            )
            .children(
                self.render_ways(mode, cx)
                    .into_iter()
                    .map(|it| it.pb(chrome_rems(5.))),
            )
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

    /// What there was no time to read yet. All others are in the panel with all
    /// messages.
    fn messages_in_view<'a>(&self, mode: &'a Mode, now: Instant) -> Vec<&'a Told> {
        let (told, shows) = (mode.goals.told(), &self.voice.shows);
        let mut in_view = shows.in_view.borrow_mut();
        let fades = self.messages_fade_from(mode);
        let stays = |n: &usize| {
            let number = told[*n].number;
            let is_held = shows.is_pointed_at.get() && in_view.contains(&number);
            // What they were told before it was opened is no news.
            let is_old = number <= mode.told_before;
            let is_read = fades[*n].map_or(is_old, |from| from + DIMS <= now);
            let mut over = shows.over.borrow_mut();
            if is_read && !is_held {
                over.insert(number);
            }
            !over.contains(&number)
        };
        let messages: Vec<_> = (0..told.len()).filter(stays).map(|n| &told[n]).collect();
        *in_view = messages.iter().map(|told| told.number).collect();
        messages
    }

    /// When each message begins to fade. None where it has never been in view.
    fn messages_fade_from(&self, mode: &Mode) -> Vec<Option<Instant>> {
        let (told, came) = (mode.goals.told(), self.voice.shows.came.borrow());
        let fades = told.iter().enumerate().map(|(n, message)| {
            let read = *came.get(&message.number)? + time_for(&message.text);
            // The next one may be out of view for now.
            let next = told.get(n + 1).and_then(|next| came.get(&next.number));
            let from = next.map_or(read, |next| read.max(*next));
            Some(self.lingers(Fading::Message(message.number), from))
        });
        fades.collect()
    }

    /// The same for the trouble.
    fn trouble_fades_from(&self, trouble: &Trouble) -> Option<Instant> {
        let read = trouble.came.get()? + time_for(&trouble.text);
        Some(self.lingers(Fading::Trouble, read))
    }

    /// What the pointer was on fades no sooner than a while after that.
    fn lingers(&self, what: Fading, from: Instant) -> Instant {
        let touched = self.voice.shows.touched.borrow();
        let until = touched.get(&what).and_then(|it| it.until);
        until.map_or(from, |until| from.max(until))
    }

    /// How much is there of what fades `from` then. It goes slowly at first, so
    /// that it can still be read, and is back soon below the pointer.
    fn level(&self, what: Fading, from: Option<Instant>, now: Instant, cx: &App) -> f32 {
        let shows = &self.voice.shows;
        if cx.reduce_motion() {
            return 1.;
        }
        let is_held = shows.is_pointed_at.get()
            && match what {
                Fading::Message(number) => shows.in_view.borrow().contains(&number),
                Fading::Trouble => true,
            };
        let passed = from
            .filter(|_| !is_held)
            .map_or(Duration::ZERO, |from| now.saturating_duration_since(from));
        if !passed.is_zero() {
            let time = (passed.as_secs_f32() / DIMS.as_secs_f32()).min(1.);
            return 1. - time * time;
        }
        let touched = shows.touched.borrow();
        touched.get(&what).map_or(1., |it| {
            let time = now.saturating_duration_since(it.since).as_secs_f32();
            it.from + (1. - it.from) * (time / COMES.as_secs_f32()).min(1.)
        })
    }

    /// How much is there of each message, by its number.
    fn levels(&self, mode: &Mode, window: &Window, cx: &App) -> HashMap<usize, f32> {
        let now = cx.background_executor().now();
        let told = mode.goals.told().iter().zip(self.messages_fade_from(mode));
        let in_view = self.voice.shows.in_view.borrow().clone();
        let before = self.voice.shows.levels.take();
        let levels = told.map(|(told, from)| {
            let number = told.number;
            if !in_view.contains(&number) {
                return (number, before.get(&number).copied().unwrap_or(1.));
            }
            let level = self.level(Fading::Message(number), from, now, cx);
            self.goes_on_fading(level, from, now, window, cx);
            (number, level)
        });
        let levels: HashMap<_, _> = levels.collect();
        self.voice.shows.levels.replace(levels.clone());
        levels
    }

    fn level_of_trouble(&self, trouble: &Trouble, window: &Window, cx: &App) -> f32 {
        let (now, from) = (
            cx.background_executor().now(),
            self.trouble_fades_from(trouble),
        );
        let level = self.level(Fading::Trouble, from, now, cx);
        self.goes_on_fading(level, from, now, window, cx);
        level
    }

    /// The next frame shows a little less of it, or a little more.
    fn goes_on_fading(
        &self,
        level: f32,
        from: Option<Instant>,
        now: Instant,
        window: &Window,
        cx: &App,
    ) {
        let is_held = self.voice.shows.is_pointed_at.get();
        let fades = !is_held && from.is_some_and(|from| from <= now && now < from + DIMS);
        if !cx.reduce_motion() && (fades || (level > 0. && level < 1.)) {
            window.request_animation_frame();
        }
    }

    /// How much is there of what is open beside the pill. It fades with the last
    /// of what it says, and not while there is something else in it.
    fn left_of_bubble(&self, mode: &Mode, shape: Shape, cx: &App) -> f32 {
        let has_more = shape != Shape::Bubble
            || self.asks_user(mode)
            || !mode.asks.is_empty()
            || !self.tasks(mode, cx).is_empty();
        if has_more {
            return 1.;
        }
        let now = cx.background_executor().now();
        let in_view = self.messages_in_view(mode, now);
        let in_view: Vec<_> = in_view.iter().map(|told| told.number).collect();
        let told = mode.goals.told().iter().zip(self.messages_fade_from(mode));
        let messages = told
            .filter(|(told, _)| in_view.contains(&told.number))
            .map(|(told, from)| self.level(Fading::Message(told.number), from, now, cx));
        let trouble = mode.trouble.as_ref().filter(|_| self.has_trouble(mode));
        let trouble =
            trouble.map(|it| self.level(Fading::Trouble, self.trouble_fades_from(it), now, cx));
        messages.chain(trouble).reduce(f32::max).unwrap_or(1.)
    }

    /// What has faded as a whole does not fade once more in its rows.
    fn left_around_rows(&self, shape: Shape) -> f32 {
        match shape {
            Shape::Drawer => 1.,
            _ => self.voice.shows.left.get().max(f32::EPSILON),
        }
    }

    /// The pointer comes to what it says, or leaves it. What was about to go is
    /// all there again, and stays for a while after that.
    fn point_at_assistant(&self, is_pointed_at: bool, cx: &mut Context<Self>) {
        let shows = &self.voice.shows;
        let Some(mode) = &self.voice.mode else {
            shows.is_pointed_at.set(is_pointed_at);
            return;
        };
        if shows.is_pointed_at.get() == is_pointed_at {
            return;
        }
        let now = cx.background_executor().now();
        // What has gone by now does not come back.
        let in_view = self.messages_in_view(mode, now);
        let in_view: Vec<_> = in_view.iter().map(|told| told.number).collect();
        let told = mode.goals.told().iter().zip(self.messages_fade_from(mode));
        let messages = told
            .filter(|(told, _)| in_view.contains(&told.number))
            .map(|(told, from)| (Fading::Message(told.number), from));
        let trouble = mode.trouble.as_ref();
        let trouble = trouble.map(|it| (Fading::Trouble, self.trouble_fades_from(it)));
        let all: Vec<_> = messages
            .chain(trouble)
            .map(|(what, from)| (what, self.level(what, from, now, cx)))
            .collect();
        shows.is_pointed_at.set(is_pointed_at);
        let mut touched = shows.touched.borrow_mut();
        for (what, from) in all {
            let until = (!is_pointed_at).then(|| now + LINGERS);
            touched.insert(
                what,
                Touched {
                    since: now,
                    from,
                    until,
                },
            );
        }
        drop(touched);
        if !is_pointed_at {
            Self::looks_again_after(LINGERS, cx);
            Self::looks_again_after(LINGERS + DIMS, cx);
            if mode.trouble.is_some() {
                self.trouble_goes_after(LINGERS + DIMS, cx);
            }
        }
    }

    fn looks_again_after(time: Duration, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(time).await;
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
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
        // It can leave the window without a word.
        let has_pointer = window.is_window_hovered();
        if shows.had_pointer.replace(has_pointer) && !has_pointer {
            self.point_at_assistant(false, cx);
        }
        let (view, moved) = (shows.scroll.bounds(), shows.scroll.offset().y);
        let drawn = shows.drawn.borrow();
        let begins_in_view = |number: usize| {
            let row = drawn.messages.iter().position(|drawn| *drawn == number);
            let row = row.and_then(|row| shows.scroll.bounds_for_item(row));
            row.is_some_and(|row| {
                let top = row.top() + moved;
                top + px(1.) >= view.top() && top < view.bottom()
            })
        };
        let is_all_in_view = |row: usize| {
            shows.scroll.bounds_for_item(row).is_some_and(|row| {
                let (top, bottom) = (row.top() + moved, row.bottom() + moved);
                top + px(1.) >= view.top() && bottom <= view.bottom() + px(1.)
            })
        };
        let mut listed = shows.listed.borrow_mut();
        for (row, (_, goal, _)) in drawn.goals.iter().enumerate().filter(|_| is_shown) {
            let row = drawn.messages.len() + row;
            if !is_among(&listed, &goal.title) && is_all_in_view(row) {
                listed.push(goal.title.clone());
            }
        }
        drop(listed);
        let mut is_new = false;
        for told in mode.goals.told() {
            let mut came = shows.came.borrow_mut();
            if is_shown && !came.contains_key(&told.number) && begins_in_view(told.number) {
                came.insert(told.number, now);
                is_new = true;
            }
        }
        if let Some(trouble) = mode.trouble.as_ref().filter(|_| is_shown) {
            if self.has_trouble(mode) && trouble.came.get().is_none() {
                trouble.came.set(Some(now));
                let reads = time_for(&trouble.text);
                Self::looks_again_after(reads, cx);
                self.trouble_goes_after(reads + DIMS, cx);
            }
        }
        if !is_new {
            return;
        }
        let fades = self.messages_fade_from(mode).into_iter().flatten();
        let looks = fades.flat_map(|from| [from, from + DIMS]);
        for at in looks.chain([now + FRESH]) {
            let left = at.saturating_duration_since(now);
            if !left.is_zero() {
                Self::looks_again_after(left, cx);
            }
        }
    }

    /// What went wrong is read by then. Only what the user has to set right is
    /// still told by the sign.
    fn trouble_goes_after(&self, time: Duration, cx: &mut Context<Self>) {
        let goes = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(time).await;
            let _ = this.update(cx, |this, cx| {
                let now = cx.background_executor().now();
                let trouble = this.voice.mode.as_ref();
                let trouble = trouble.and_then(|mode| mode.trouble.as_ref());
                let from = trouble.and_then(|it| this.trouble_fades_from(it));
                let Some(from) = from else { return };
                // Where the pointer was on it, it goes later.
                let left = (from + DIMS).saturating_duration_since(now);
                if !left.is_zero() {
                    return this.trouble_goes_after(left, cx);
                }
                let shows = &mut this.voice.shows;
                if shows.is_pointed_at.get() {
                    return this.trouble_goes_after(DIMS, cx);
                }
                let trouble = this.voice.mode.as_mut().map(|mode| &mut mode.trouble);
                let Some(trouble) = trouble else { return };
                let Some(read) = trouble.as_ref() else { return };
                match read.is_about_the_key {
                    true => shows.trouble = Some(read.text.clone()),
                    false => *trouble = None,
                }
                cx.notify();
            });
        });
        // There is one at a time.
        self.voice.shows.trouble_goes.replace(Some(goes));
    }

    /// The messages to draw, and how much of those is gone that make room for
    /// the others.
    fn messages_drawn<'a>(
        &self,
        mode: &'a Mode,
        fades: bool,
        window: &Window,
        cx: &App,
    ) -> Vec<(&'a Told, Gone)> {
        let (now, shows) = (cx.background_executor().now(), &self.voice.shows);
        let (drawn, mut leaving) = (shows.drawn.borrow(), shows.leaving.borrow_mut());
        let stays: Vec<_> = match fades {
            true => drawn.stood.clone(),
            false => {
                let messages = self.messages_in_view(mode, now);
                messages.iter().map(|told| told.number).collect()
            }
        };
        for (n, number) in drawn.messages.iter().enumerate() {
            let row = shows.scroll.bounds_for_item(n);
            let row = row.filter(|_| drawn.stood.contains(number) && !stays.contains(number));
            leaving.extend(row.filter(|_| !cx.reduce_motion()).map(|row| Leaving {
                what: *number,
                since: now,
                height: row.size.height,
            }));
        }
        leaving.retain(|it| now.duration_since(it.since) < GOES && !stays.contains(&it.what));
        if !leaving.is_empty() {
            window.request_animation_frame();
        }
        let messages = mode.goals.told().iter().filter_map(|told| {
            let left = leaving.iter().find(|it| it.what == told.number);
            let gone = left.and_then(|it| it.gone(now));
            (gone.is_some() || stays.contains(&told.number)).then_some((told, gone))
        });
        messages.collect()
    }

    /// The goals below the messages, in their order, with those that are over
    /// and on their way out.
    fn goals_drawn(
        &self,
        mode: &Mode,
        shape: Shape,
        fades: bool,
        window: &Window,
        cx: &App,
    ) -> Vec<(usize, Goal, Gone)> {
        let (now, shows) = (cx.background_executor().now(), &self.voice.shows);
        let (drawn, mut leaving) = (shows.drawn.borrow(), shows.goals_leaving.borrow_mut());
        let goals = mode.goals.iter().enumerate();
        let mut goals: Vec<_> = match shape {
            _ if fades => {
                let stood = drawn.goals.iter().filter(|(.., stood)| *stood);
                stood.map(|(n, goal, _)| (*n, goal.clone(), None)).collect()
            }
            // The question of the model, and what it works on.
            Shape::Bubble => {
                let tasks = self.tasks(mode, cx);
                let asks = |goal: &Goal| wants(goal).is_some_and(|it| !shows.put_off.contains(&it));
                let is_there = |n| tasks.iter().any(|(task, _)| *task == n);
                goals
                    .filter(|(n, goal)| asks(goal) || is_there(*n))
                    .map(|(n, goal)| (n, goal.clone(), None))
                    .collect()
            }
            // Those that have said something with their end are messages.
            _ => goals
                .filter(|(_, goal)| !(goal.is_over() && goal.said.is_some()))
                .map(|(n, goal)| (n, goal.clone(), None))
                .collect(),
        };
        // One that is a message now, or a question, has that in its place.
        let titles: Vec<_> = mode.goals.iter().map(|goal| goal.title.clone()).collect();
        let is_there = |goal: &Goal| is_among(&titles, &goal.title);
        for (row, (n, goal, stood)) in drawn.goals.iter().enumerate() {
            let row = shows.scroll.bounds_for_item(drawn.messages.len() + row);
            let row = row.filter(|_| *stood && !fades && goal.is_over() && !is_there(goal));
            leaving.extend(row.filter(|_| !cx.reduce_motion()).map(|row| Leaving {
                what: (*n, goal.clone()),
                since: now,
                height: row.size.height,
            }));
        }
        // A question comes alone, and does not move.
        let is_asked = shape == Shape::Bubble && !fades && self.asks_user(mode);
        leaving
            .retain(|it| !is_asked && now.duration_since(it.since) < GOES && !is_there(&it.what.1));
        if !leaving.is_empty() {
            window.request_animation_frame();
        }
        for it in leaving.iter() {
            let (n, goal) = &it.what;
            let at = goals.iter().position(|(other, ..)| other >= n);
            goals.insert(at.unwrap_or(goals.len()), (*n, goal.clone(), it.gone(now)));
        }
        goals
    }

    /// The rows that scroll, and which one the user is to see first.
    fn render_rows(
        &self,
        mode: &Mode,
        shape: Shape,
        messages: Vec<(&Told, Gone)>,
        goals: Vec<(usize, Goal, Gone)>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> (Vec<AnyElement>, usize) {
        let came = self.voice.shows.came.borrow();
        let mut unread = messages
            .iter()
            .position(|(told, _)| !came.contains_key(&told.number));
        drop(came);
        let (left, levels) = (self.left_around_rows(shape), self.levels(mode, window, cx));
        let messages = messages.into_iter().map(|(told, gone)| {
            let level = levels.get(&told.number).map_or(1., |level| level / left);
            let message = render_message(told, shape, cx).opacity(level.min(1.));
            goes(message.into_any_element(), gone)
        });
        let mut rows: Vec<_> = messages.collect();
        let mut first = unread.take().unwrap_or(rows.len().saturating_sub(1));
        // In the island all text begins where that of a message does.
        let (sign, edge) = match shape {
            Shape::Drawer => (0., 0.),
            _ => (5.5, 4.),
        };
        rows.extend(goals.iter().map(|(n, goal, gone)| {
            let is_short = shape == Shape::Bubble;
            let row = render_goal(*n, goal, is_short, cx).pl(chrome_rems(sign));
            goes(row.pr(chrome_rems(edge * 3.)).into_any_element(), *gone)
        }));
        if !mode.asks.is_empty() {
            first = rows.len();
            let scene = self.voice_scene(cx);
            for ask in &mode.asks {
                let ask = render_ask(ask, &scene, cx);
                let ask = div().flex_none().px(chrome_rems(edge)).child(ask);
                rows.push(ask.into_any_element());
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
            .children(self.render_thinks(mode, cx))
            .children(self.render_ways(mode, cx))
    }

    fn render_thinks(&self, mode: &Mode, cx: &App) -> Option<Div> {
        let sign = working::Turning {
            size: px(13.),
            color: cx.theme().muted_foreground,
        };
        let sign = div()
            .flex_none()
            .debug_selector(|| "assistant-thinks".into())
            .child(sign);
        mode.thinks().then_some(sign)
    }

    /// The ways to all messages and to the end.
    fn render_ways(&self, mode: &Mode, cx: &mut Context<Self>) -> Vec<Div> {
        let muted = cx.theme().muted_foreground;
        let control = |id: &'static str, icon: IconName, label: &'static str| {
            Button::new(id)
                .debug_selector(move || id.into())
                .icon(Icon::new(icon).text_color(muted))
                .xsmall()
                .ghost()
                .accessibility_label(label)
                .tooltip(label)
        };
        let all = (!mode.goals.told().is_empty()).then(|| {
            let all = control("assistant-show-all", IconName::Maximize, "All messages");
            pressed(all.on_click(cx.listener(|this, _, window, cx| {
                cx.stop_propagation();
                this.show_all_messages(window, cx);
            })))
        });
        let close = control("assistant-close", IconName::X, close_label(mode));
        let close = pressed(close.on_click(cx.listener(|this, _, window, cx| {
            cx.stop_propagation();
            this.close_assistant(window, cx);
        })));
        all.into_iter().chain([close]).collect()
    }

    /// The button of the microphone. It moves with the voice while that is
    /// open.
    fn render_ear(&self, mode: &Mode, cx: &mut Context<Self>) -> impl IntoElement {
        let (label, tip) = ear_tip(mode, cx);
        let sign = match mode.listens() {
            true => level(mode.level, cx.theme().foreground).into_any_element(),
            false => Icon::new(IconName::MicOff)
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
                // Whoever pauses it in there goes on by typing.
                if this.voice.mode.as_ref().is_some_and(|it| !it.listens()) {
                    this.focus_assistant(window, cx);
                }
            }))
    }

    fn render_trouble(&self, trouble: &Trouble, cx: &mut Context<Self>) -> Div {
        let row = div()
            .debug_selector(|| "assistant-trouble".into())
            .flex()
            .items_center()
            .gap(chrome_rems(8.))
            .flex_none()
            .flex_wrap()
            .px(chrome_rems(12.))
            .py(chrome_rems(8.))
            .child(
                div()
                    .flex_initial()
                    .min_w_0()
                    .text_color(cx.theme().warning)
                    .child(trouble.text.clone()),
            );
        row.when(trouble.is_about_the_key, |row| {
            row.child(pressed(
                Button::new("assistant-settings")
                    .label("Settings")
                    .xsmall()
                    .outline()
                    .on_click(
                        cx.listener(|this, _, window, cx| this.show_assistant_page(window, cx)),
                    ),
            ))
        })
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

/// How long somebody takes to read this.
fn time_for(text: &str) -> Duration {
    let letters = text.chars().count() as u32;
    (READS + READS_LETTER * letters).min(READS_AT_MOST)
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

/// What a click on the microphone does, by its name and in full.
fn ear_tip(mode: &Mode, cx: &App) -> (&'static str, String) {
    if mode.listens() {
        let name = "Pause listening";
        return (name, format!("{name}, its work goes on"));
    }
    let name = "Listen";
    let tip = match crate::keys::label(KeyCommand::Assistant, cx) {
        Some(key) => format!("{name} (hold {key} to talk)"),
        None => name.to_owned(),
    };
    (name, tip)
}

/// The end takes along what it works on.
fn close_label(mode: &Mode) -> &'static str {
    match mode.goals.is_open() {
        true => "Stop and close",
        false => "Close",
    }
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
/// can be there. In a bubble it needs no frame of its own.
fn render_message(told: &Told, shape: Shape, cx: &App) -> Div {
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
        .map(|message| match shape {
            Shape::Drawer => message
                .px(chrome_rems(8.))
                .py(chrome_rems(6.))
                .rounded(chrome_rems(7.))
                .bg(cx.theme().foreground.opacity(0.05)),
            _ => message.px(chrome_rems(12.)).py(chrome_rems(3.)),
        })
        .when(
            (shape == Shape::Drawer && !told.title.is_empty()) || told.outcome != Outcome::Reached,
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

/// A row on its way out. It fades first, and then the others close up. Nobody
/// can click what is not there any more.
fn goes(row: AnyElement, gone: Gone) -> AnyElement {
    let Some((time, height)) = gone else {
        return row;
    };
    let (fades, closes) = ((time / 0.5).min(1.), ((time - 0.4) / 0.6).max(0.));
    let closed = closes * closes * (3. - 2. * closes);
    div()
        .flex()
        .flex_none()
        .flex_col()
        .h(height * (1. - closed))
        .mb(chrome_rems(-GAPS * closed))
        .overflow_hidden()
        .opacity(1. - fades)
        .child(Untouched(row).into_any_element())
        .into_any_element()
}

/// A goal with its sign. `is_short` has one line for its title.
fn render_goal(n: usize, goal: &Goal, is_short: bool, cx: &App) -> Div {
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
            .when(is_short, |title| title.truncate())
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

/// Which file it is, for whoever decides about it. What is in the folder of the
/// explorer needs only its name.
fn exactly(path: &str, folder: &str, home: &UserHome) -> String {
    let inside = path.strip_prefix(folder.trim_end_matches('/'));
    let inside = inside.and_then(|path| path.strip_prefix('/'));
    match inside.filter(|path| !path.is_empty() && !path.starts_with('~')) {
        Some(path) => exact(path),
        None => exact(&home.short(path)),
    }
}

/// The same words with a capital.
fn sentence(words: &str) -> String {
    let mut letters = words.chars();
    let first = letters.next().into_iter().flat_map(char::to_uppercase);
    first.chain(letters).collect()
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
                View::Changes { .. } | View::File(_) | View::Entry(_) => None,
            };
            ("Open this page?".into(), scene.place_of(pane), body)
        }
        Action::Files {
            pane,
            folder,
            home,
            what,
            ..
        } => {
            let at = |path: &String| exactly(path, folder, home);
            let (what, paths) = match what {
                Files::Download(those) => ("Download?".into(), those.paths.as_slice()),
                Files::Move { those, folder } => {
                    (format!("Move to {}?", at(folder)), those.paths.as_slice())
                }
                Files::Rename { path, name } => (
                    format!("Rename to {}?", exact(name)),
                    std::slice::from_ref(path),
                ),
                Files::NewFolder(path) => ("Make this folder?".into(), std::slice::from_ref(path)),
            };
            let more = paths.len().saturating_sub(MOST_NAMED);
            let more = (more > 0).then(|| caption(format!("and {more} more")));
            let named: Vec<_> = paths.iter().take(MOST_NAMED).map(at).collect();
            let body = frame().children(named.iter().map(command)).children(more);
            let place = [scene.place_of(pane), exact(&home.short(folder))];
            (what, place.join(" · "), Some(body))
        }
        Action::Run(KeyCommand::UndoMove) => {
            let last = match &ask.job.ground {
                Some(Ground::Moved(Some((_, last)))) => Some(last),
                _ => None,
            };
            let host = last.and_then(|last| last.host.as_deref());
            let place = format!("On {}", host.unwrap_or("this computer"));
            // All of it: each entry could go back into another folder.
            let body = last.map(|last| {
                let ways = last.back().into_iter().map(|back| {
                    let way = div().flex().flex_col().gap(chrome_rems(4.));
                    way.child(caption(sentence(&back.way)))
                        .child(frame().child(command(&back.names.join(", "))))
                });
                let body = div().flex().flex_col().gap(chrome_rems(8.));
                body.children(ways)
            });
            (format!("{}?", KeyCommand::UndoMove.title()), place, body)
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

#[cfg(test)]
mod tests {
    use super::{exactly, UserHome};

    #[test]
    fn a_question_says_exactly_which_file_it_is() {
        let home = UserHome::new(&["/home/me".into()], None);
        for (path, shown) in [
            ("/home/me/app/docs/a.md", "\"docs/a.md\""),
            ("/home/me/app", "\"~/app\""),
            ("/home/me/app/~", "\"~/app/~\""),
            ("/home/me/b.md", "\"~/b.md\""),
            ("/home/you/app/a.md", "\"/home/you/app/a.md\""),
            ("/home/me/app/@this-computer", "\"@this-computer\""),
            ("/home/me/app/a\u{2028}b", "\"a\\u2028b\""),
            ("/home/me/app/a\u{fffd}b", "\"a\u{fffd}b\""),
            ("/home/me/app/a\u{202e}gpj.exe", "\"a\\u202egpj.exe\""),
            ("/home/me/app/a.md ", "\"a.md \""),
        ] {
            let told = exactly(path, "/home/me/app", &home);
            assert_eq!(told, shown, "{path:?}");
        }
        assert_eq!(exactly("/etc", "/", &home), "\"etc\"");
    }
}
