//! Dictation: what is spoken is written where the keyboard was when the user
//! began. Until the text is final no program, no message and no file has it.
use super::place::{joined, same_words, Edit, Place, Words};
use super::*;
use crate::terminal::Held;
use agentctl_protocol::Address;
use gpui_kit::component::input::{AnyInputState, EditorState, InputEvent, TextareaState};
use gpui_kit::EntityInputHandler as _;
use splitty_voice::dictation::{Dictation, Ending, Event, Hints};
use splitty_voice::service::Failure;

const WHERE: &str = "Dictation works in chats, text fields and terminals.";
const QUESTION: &str = "Dictation does not answer here. Switch this pane to its terminal for that.";
const SECRET: &str = "Dictation does not write into fields for passwords and keys.";
const NOT_SENT: &str = "The words are in the draft of their own conversation. Nothing was sent.";
const CHANGED: &str = "You have changed the message, so it was not sent.";
const NO_WORDS: &str = "No words were heard.";
const GAP: &str = "Something is missing in this line, so Enter and what followed it were dropped.";
const LOST: &str = "The terminal did not get what you entered after the words.";
/// A key that stays down repeats before this, however slowly the user has set
/// it. Without its release it counts again after that.
const REPEATS: Duration = Duration::from_secs(6);

/// The text field that a dictation goes to.
#[derive(Clone)]
enum Input {
    Line(WeakEntity<InputState>),
    Area(WeakEntity<TextareaState>),
    Editor(WeakEntity<EditorState>),
}

/// Runs `$body` on the field, or gives `$gone` where it is not there any more.
macro_rules! field {
    ($input:expr, $cx:expr, $gone:expr, |$state:ident, $inner:ident| $body:expr) => {
        match $input {
            Input::Line(input) => input.update($cx, |$state, $inner| $body).unwrap_or($gone),
            Input::Area(input) => input.update($cx, |$state, $inner| $body).unwrap_or($gone),
            Input::Editor(input) => input.update($cx, |$state, $inner| $body).unwrap_or($gone),
        }
    };
}

impl Input {
    fn id(&self) -> EntityId {
        match self {
            Self::Line(input) => input.entity_id(),
            Self::Area(input) => input.entity_id(),
            Self::Editor(input) => input.entity_id(),
        }
    }
}

/// A conversation in the chat of a pane.
type Conversation = (WeakEntity<agent::Panel>, Option<Address>);

struct Field {
    input: Input,
    place: Place,
    /// What a composer was open at. Only a composer shows words that can still
    /// change, for nothing acts on its text but Enter, which waits for them.
    /// Other fields save, search or rename by themselves.
    chat: Option<Conversation>,
    /// Tell of what the user changes and selects there.
    _changes: [Subscription; 2],
}

enum Target {
    Field(Box<Field>),
    /// With what is entered there before the words are.
    Terminal(WeakEntity<Terminal>, Rc<RefCell<Vec<Held>>>),
}

#[derive(Clone, Copy, PartialEq)]
enum Text {
    /// It can still change.
    Provisional,
    Final,
    /// What was there before.
    Before,
}

/// The words have no place any more.
struct Homeless;

/// The text as one paste for a terminal: nothing in it can act as a key.
pub(super) fn for_terminal(text: &str) -> String {
    let text = text.replace("\r\n", " ");
    let plain = text.chars().filter_map(|c| match c {
        '\r' | '\n' | '\t' => Some(' '),
        c if c.is_control() => None,
        c => Some(c),
    });
    plain.collect()
}

impl Field {
    /// Whether the composer shows another conversation than that of the words.
    fn is_elsewhere(&self, cx: &App) -> bool {
        self.chat.as_ref().is_some_and(|(panel, place)| {
            let is_here = panel.read_with(cx, |panel, _| panel.composer_for() == place.as_ref());
            is_here.is_ok_and(|is_here| !is_here)
        })
    }

    fn is_same_text(&self, other: &Self) -> bool {
        let place = |field: &Self| field.chat.as_ref().map(|(_, place)| place.clone());
        self.input.id() == other.input.id() && place(self) == place(other)
    }

    /// True where the user has changed the text since the last look.
    fn follow(&mut self, is_edit: bool, cx: &mut App) -> bool {
        if self.is_elsewhere(cx) {
            return false;
        }
        let place = &mut self.place;
        field!(&self.input, cx, false, |state, _cx| {
            place.follow(&state.value(), state.selected_range(), is_edit)
        })
    }

    /// The user can have selected something else.
    fn select(&mut self, cx: &mut App) {
        let place = &mut self.place;
        field!(&self.input, cx, (), |state, _cx| {
            place.select(&state.value(), state.selected_range())
        });
    }

    /// Whether the user has decided about the words, so that nothing is left to
    /// write.
    fn is_decided(place: &Place, text: &str, kind: Text) -> Result<bool, Homeless> {
        match place.words() {
            Words::Deleted => Ok(true),
            // What came after the words that they have changed is not lost.
            Words::Changed(before) if kind == Text::Final && !same_words(before, text) => {
                Err(Homeless)
            }
            Words::Changed(_) => Ok(true),
            Words::Awaited => Ok(kind == Text::Before),
            Words::Shown { .. } => Ok(false),
        }
    }

    /// What stands there afterwards, and what of the words that is.
    fn wording(place: &Place, text: &str, kind: Text, is_composition: bool) -> (String, Words) {
        match kind {
            Text::Before => (place.before().to_owned(), Words::Awaited),
            Text::Provisional | Text::Final => {
                (place.spaced(text), Words::Shown { is_composition })
            }
        }
    }

    /// Shows or inserts the words in place of those before, and tells what has
    /// changed in the text.
    fn write(
        &mut self,
        text: &str,
        kind: Text,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<Option<Edit>, Homeless> {
        if kind == Text::Provisional && self.chat.is_none() {
            return Ok(None);
        }
        if self.is_elsewhere(cx) {
            return self.write_elsewhere(text, kind, cx);
        }
        let place = &mut self.place;
        field!(&self.input, cx, Err(Homeless), |state, cx| {
            if !state.is_editable() {
                return Err(Homeless);
            }
            let value = state.value();
            place.follow(&value, state.selected_range(), false);
            if Self::is_decided(place, text, kind)? {
                return Ok(None);
            }
            let range = place.range();
            let units = |end: usize| value[..end].encode_utf16().count();
            let around = Some(units(range.start)..units(range.end));
            let selected = state.selected_range();
            // Whoever is at another place of the text by now stays there. A
            // field without the keyboard ends a composition itself.
            let follows = selected == range || selected == (range.end..range.end);
            let is_composition =
                kind == Text::Provisional && follows && state.focus_handle(cx).is_focused(window);
            let (text, words) = Self::wording(place, text, kind, is_composition);
            // A composition is one step for undo, up to its last text.
            state.replace_and_mark_text_in_range(around, &text, None, window, cx);
            if !is_composition {
                state.unmark_text(window, cx);
            }
            // The field can have changed it, as line breaks in one line.
            let now = state.value();
            let came = (now.len() + range.len()).saturating_sub(value.len());
            let end = range.start + came;
            if !is_composition && selected.start >= range.end {
                let [from, to] = [selected.start, selected.end].map(|at| at - range.end + end);
                state.set_selected_range(from..to, cx);
            } else if !is_composition && selected.end <= range.start {
                state.set_selected_range(selected, cx);
            }
            Ok(Some(place.write(&now, came, words, state.selected_range())))
        })
    }

    /// The composer shows another conversation now. The text goes to the draft
    /// of its own.
    fn write_elsewhere(
        &mut self,
        text: &str,
        kind: Text,
        cx: &mut App,
    ) -> Result<Option<Edit>, Homeless> {
        let Some((panel, Some(conversation))) = &self.chat else {
            return Err(Homeless);
        };
        if kind == Text::Provisional {
            return Ok(None);
        }
        let place = &mut self.place;
        let written = panel.update(cx, |panel, _| {
            panel.change_draft(conversation, |draft| {
                let end = |draft: &str| draft.len()..draft.len();
                place.follow(draft, end(draft), false);
                if Self::is_decided(place, text, kind)? {
                    return Ok(None);
                }
                let (text, words) = Self::wording(place, text, kind, false);
                draft.replace_range(place.range(), &text);
                Ok(Some(place.write(draft, text.len(), words, end(draft))))
            })
        });
        written.unwrap_or(Err(Homeless))
    }

    /// The words so far become ordinary text. What another input method has
    /// under way stays as it is.
    fn keep(&mut self, window: &mut Window, cx: &mut App) {
        if self.place.settle() {
            field!(&self.input, cx, (), |state, cx| state
                .unmark_text(window, cx));
        }
    }

    /// Send the message, as the user wanted before the text was there. False
    /// where the composer is that of another conversation now.
    fn send(&self, window: &mut Window, cx: &mut App) -> bool {
        match &self.chat {
            Some((panel, _)) if !self.is_elsewhere(cx) => {
                let sent = panel.update(cx, |panel, cx| panel.send_words(window, cx));
                sent.is_ok()
            }
            _ => false,
        }
    }
}

impl Target {
    fn write(
        &mut self,
        text: &str,
        kind: Text,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<Option<Edit>, Homeless> {
        let terminal = match self {
            Self::Field(field) => return field.write(text, kind, window, cx),
            Self::Terminal(terminal, _) => terminal,
        };
        let is_taken = terminal.update(cx, |terminal, cx| {
            // All that is known of the line is what was dictated there.
            let text = joined(terminal.dictated().then_some('.'), text, None);
            if kind == Text::Provisional {
                terminal.replace_and_mark_text_in_range(None, &text, None, window, cx);
                return true;
            }
            terminal.unmark_text(window, cx);
            kind == Text::Before || terminal.take_text(&for_terminal(&text), cx)
        });
        match is_taken {
            Ok(true) => Ok(None),
            // Nothing to take back there.
            Err(_) if kind == Text::Before => Ok(None),
            _ => Err(Homeless),
        }
    }

    /// Whether the text still has a place.
    fn is_there(&self, cx: &mut App) -> bool {
        match self {
            Self::Terminal(terminal, _) => {
                let takes = |terminal: &Terminal| !terminal.is_away() && !terminal.is_inset();
                let is_there = terminal.read_with(cx, |terminal, _| takes(terminal));
                is_there.unwrap_or(false)
            }
            Self::Field(field) => {
                field!(&field.input, cx, false, |state, _cx| state.is_editable())
            }
        }
    }

    fn has_keyboard(&self, window: &Window, cx: &mut App) -> bool {
        match self {
            Self::Terminal(terminal, _) => {
                let focused = terminal.read_with(cx, |terminal, _| terminal.has_focus(window));
                focused.unwrap_or(false)
            }
            Self::Field(field) => {
                !field.is_elsewhere(cx)
                    && field!(&field.input, cx, false, |state, cx| {
                        state.focus_handle(cx).is_focused(window)
                    })
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Phase {
    /// The microphone is about to give sound.
    Opens,
    Listens,
    /// The recording is over and its text on the way.
    Writes,
    Failed(Failure),
    /// The text has no place any more.
    Homeless(String),
}

pub(super) struct Dictating {
    pub(super) id: u64,
    target: Target,
    recording: Dictation,
    _events: Task<()>,
    pub(super) phase: Phase,
    pub(super) level: f32,
    /// The words so far.
    words: String,
    /// What has come and is not written yet.
    comes: Option<(String, Text)>,
    /// The user went on typing, so no more words show up between the keys.
    is_settled: bool,
    /// The message goes once it has the words.
    sends: bool,
    /// The user has ended it. The recording tells of its end a moment later.
    is_ended: bool,
}

impl Dictating {
    pub(super) fn is_recording(&self) -> bool {
        matches!(self.phase, Phase::Opens | Phase::Listens)
    }

    /// Whether a key can still be the one that ends it.
    fn is_open(&self) -> bool {
        self.is_recording() && !self.is_ended
    }

    /// Whether its text does not come without the user.
    pub(super) fn needs_user(&self) -> bool {
        matches!(self.phase, Phase::Failed(_) | Phase::Homeless(_))
    }

    #[cfg(all(test, feature = "ui-test-support"))]
    pub(super) fn has_text(&self) -> bool {
        matches!(self.comes, Some((_, Text::Final)))
    }

    /// Whether an Enter waits for the text.
    pub(super) fn has_enter(&self) -> bool {
        match &self.target {
            Target::Terminal(_, queue) => queue.borrow().iter().any(Held::is_enter),
            Target::Field(_) => self.sends,
        }
    }

    /// What the user has said, as far as it is not to be seen at its place.
    pub(super) fn unseen_words(&self) -> &str {
        match (&self.phase, &self.target) {
            (Phase::Homeless(text), _) => text,
            (Phase::Failed(_), _) => &self.words,
            (_, Target::Terminal(..)) => "",
            (_, Target::Field(_)) => &self.words,
        }
    }

    /// Where the words appear in a terminal.
    pub(super) fn cursor(&self, window: &mut Window, cx: &mut App) -> Option<Bounds<Pixels>> {
        let Target::Terminal(terminal, _) = &self.target else {
            return None;
        };
        let cursor = terminal.update(cx, |terminal, cx| {
            terminal.bounds_for_range(0..0, Bounds::default(), window, cx)
        });
        cursor.ok().flatten()
    }
}

/// What a composer shows of a dictation into it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::workspace) enum Dictated {
    Opens,
    /// How loud the microphone hears the user.
    Listens(f32),
    Writes,
    /// The same, and then the message goes.
    Sends,
}

impl State {
    fn dictation(&mut self, id: u64) -> Option<&mut Dictating> {
        self.dictations.iter_mut().find(|it| it.id == id)
    }

    /// The dictation that the user has to know of: an open microphone, then
    /// one that needs them.
    pub(super) fn shown_dictation(&self) -> Option<&Dictating> {
        let last = self.dictations.last()?;
        let mut others = self.dictations.iter();
        let stuck = others.find(|it| it.needs_user() && !last.is_recording());
        Some(stuck.unwrap_or(last))
    }

    /// Writes at the place of one dictation, and tells the others in the same
    /// text. False where the words have no place any more.
    fn write_words(
        &mut self,
        at: usize,
        text: &str,
        kind: Text,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        let (before, rest) = self.dictations.split_at_mut(at);
        let Some((dictating, after)) = rest.split_first_mut() else {
            return false;
        };
        let (edit, writer) = match dictating.target.write(text, kind, window, cx) {
            Err(Homeless) => return false,
            Ok(edit) => (edit, &dictating.target),
        };
        if let (Some(edit), Target::Field(writer)) = (edit, writer) {
            for (others, is_after) in [(before, false), (after, true)] {
                for other in others {
                    if let Target::Field(other) = &mut other.target {
                        if other.is_same_text(writer) {
                            let (now, selected) = (writer.place.text(), writer.place.selected());
                            other.place.give_way(&edit, now, is_after, selected);
                        }
                    }
                }
            }
        }
        true
    }

    /// Keeps the places of the words in their fields, and tells for which of
    /// them somebody else has changed the text.
    fn follow_fields(&mut self, is_edit: bool, cx: &mut App) -> Vec<u64> {
        let fields = self.dictations.iter_mut();
        let changed = fields.filter_map(|dictating| match &mut dictating.target {
            Target::Field(field) => field.follow(is_edit, cx).then_some(dictating.id),
            Target::Terminal(..) => None,
        });
        changed.collect()
    }

    fn follow_selections(&mut self, cx: &mut App) {
        for dictating in &mut self.dictations {
            if let Target::Field(field) = &mut dictating.target {
                field.select(cx);
            }
        }
    }

    /// The program of a terminal gets the words first and then what the user
    /// enters after them.
    fn hold_terminals(&self, cx: &mut App) {
        for dictating in self.dictations.iter().filter(|it| !it.needs_user()) {
            if let Target::Terminal(terminal, queue) = &dictating.target {
                let _ = terminal.update(cx, |terminal, _| terminal.hold(queue));
            }
        }
    }
}

impl Workspace {
    /// The dictation into this conversation in the composer of this chat, while
    /// it goes well.
    pub(in crate::workspace) fn dictated_into(
        &self,
        panel: EntityId,
        conversation: Option<&Address>,
    ) -> Option<(u64, Dictated)> {
        let mut dictations = self.voice.dictations.iter().rev();
        dictations.find_map(|dictating| {
            let dictated = match dictating.phase {
                Phase::Opens => Dictated::Opens,
                Phase::Listens => Dictated::Listens(dictating.level),
                Phase::Writes if dictating.sends => Dictated::Sends,
                Phase::Writes => Dictated::Writes,
                Phase::Failed(_) | Phase::Homeless(_) => return None,
            };
            let Target::Field(field) = &dictating.target else {
                return None;
            };
            let (chat, place) = field.chat.as_ref()?;
            let is_here = chat.entity_id() == panel && place.as_ref() == conversation;
            is_here.then_some((dictating.id, dictated))
        })
    }

    /// Whether a composer in view shows the dictation, so that nothing else
    /// has to.
    pub(super) fn is_in_composer(&self, dictating: &Dictating, cx: &App) -> bool {
        let Some(model) = self
            .selected_model()
            .filter(|_| self.destination == Destination::Screens && !dictating.needs_user())
        else {
            return false;
        };
        let Target::Field(field) = &dictating.target else {
            return false;
        };
        let Some((chat, _)) = field.chat.as_ref().filter(|_| !field.is_elsewhere(cx)) else {
            return false;
        };
        let panes = model.displayed_panes().into_iter();
        let mut views = panes.filter_map(|pane| self.panes.get(&model.pane_key(&pane)));
        views.any(|view| {
            let panel = view.agent.as_ref().filter(|_| view.show_agent);
            panel.is_some_and(|panel| panel.entity_id() == chat.entity_id())
        })
    }

    /// The user is done and wants to send what they have said.
    pub(in crate::workspace) fn send_dictation(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(dictating) = self.voice.dictation(id) {
            dictating.sends = true;
        }
        self.finish_dictation(cx);
    }

    /// From the palette: begin, or end what is under way.
    pub(in crate::workspace) fn toggle_dictation(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_dictating() {
            self.finish_dictation(cx);
        } else {
            self.begin_dictation(window, cx);
        }
    }

    /// The same from the button of a composer.
    pub(in crate::workspace) fn toggle_dictation_in(
        &mut self,
        panel: &Entity<agent::Panel>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_dictating() {
            self.finish_dictation(cx);
        } else {
            let target = Self::composer_target(panel, window, cx);
            self.begin_dictation_in(Ok(target), window, cx);
        }
    }

    /// Whether a dictation of this window records, or is about to.
    pub(in crate::workspace) fn is_dictating(&self) -> bool {
        let last = self.voice.dictations.last();
        self.voice.is_awaited || last.is_some_and(Dictating::is_recording)
    }

    fn field_target(
        input: Input,
        chat: Option<Conversation>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Target {
        let place = field!(&input, cx, Place::new("", 0..0), |state, _cx| {
            Place::new(&state.value(), state.selected_range())
        });
        macro_rules! changes {
            ($input:expr) => {
                $input.upgrade().map(|input| {
                    let changes = |this: &mut Self, event: &InputEvent, cx: &mut Context<Self>| {
                        if matches!(event, InputEvent::Change) {
                            this.field_changed(true, cx);
                        }
                    };
                    [
                        cx.subscribe_in(&input, window, move |this, _, event, _, cx| {
                            changes(this, event, cx)
                        }),
                        cx.observe(&input, |this, _, cx| this.voice.follow_selections(cx)),
                    ]
                })
            };
        }
        let changes = match &input {
            Input::Line(input) => changes!(input),
            Input::Area(input) => changes!(input),
            Input::Editor(input) => changes!(input),
        };
        let nothing = || Subscription::new(|| {});
        Target::Field(Box::new(Field {
            input,
            place,
            chat,
            _changes: changes.unwrap_or_else(|| [nothing(), nothing()]),
        }))
    }

    fn composer_target(
        panel: &Entity<agent::Panel>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Target {
        let chat = panel.read(cx);
        let input = Input::Area(chat.composer().downgrade());
        let conversation = (panel.downgrade(), chat.composer_for().cloned());
        Self::field_target(input, Some(conversation), window, cx)
    }

    /// The terminal that has the keyboard, or the composer of the chat that
    /// has it at any place.
    fn surface_target(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Result<Target, &'static str>> {
        let mut terminals = self.panes.values().map(|view| &view.terminal);
        if let Some(terminal) = terminals.find(|terminal| terminal.read(cx).has_focus(window)) {
            let shown = terminal.read(cx);
            return Some(match (shown.is_away(), shown.is_inset()) {
                (true, _) => Err("The host of this terminal is away."),
                // The chat around it decides about each key, and it can be
                // over before the text is there.
                (_, true) => Err(QUESTION),
                _ => Ok(Target::Terminal(terminal.downgrade(), Rc::default())),
            });
        }
        let model = self.selected_model()?;
        let view = self.panes.get(&model.pane_key(model.focused_pane()?))?;
        let is_shown = view.show_agent && self.agent_in_sight(&view.route);
        let panel = view.agent.clone().filter(|_| is_shown)?;
        if !panel.read(cx).has_focus(window, cx) {
            return None;
        }
        // The next keys are for the words, as Enter at their end.
        panel.update(cx, |panel, cx| panel.focus_draft(window, cx));
        Some(Ok(Self::composer_target(&panel, window, cx)))
    }

    /// The place that has the keyboard, or else the active pane.
    fn dictation_target(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Target, &'static str> {
        let line = || crate::voice::Voice::focused_field(window, cx).map(AnyInputState::Input);
        if let Some(focused) = line().or_else(|| window.focused_input(cx)) {
            let (input, is_secret, is_editable) = match focused {
                AnyInputState::Input(state) => {
                    let line = state.read(cx);
                    let (secret, editable) = (line.presentation().is_masked(), line.is_editable());
                    (Input::Line(state.downgrade()), secret, editable)
                }
                AnyInputState::Textarea(state) => {
                    let editable = state.read(cx).is_editable();
                    let chat = self.panes.values().filter_map(|view| view.agent.as_ref());
                    let mut chat = chat.filter(|panel| *panel.read(cx).composer() == state);
                    if let Some(panel) = chat.next().filter(|_| editable) {
                        return Ok(Self::composer_target(panel, window, cx));
                    }
                    (Input::Area(state.downgrade()), false, editable)
                }
                AnyInputState::Editor(state) => {
                    let editable = state.read(cx).is_editable();
                    (Input::Editor(state.downgrade()), false, editable)
                }
                AnyInputState::Otp(_) => return Err(SECRET),
            };
            return match (is_secret, is_editable) {
                (true, _) => Err(SECRET),
                (false, true) => Ok(Self::field_target(input, None, window, cx)),
                (false, false) => Err(WHERE),
            };
        }
        let target = self.surface_target(window, cx);
        if let Some(target) = target.filter(|_| self.destination == Destination::Screens) {
            return target;
        }
        if self.destination != Destination::Screens {
            return Err(WHERE);
        }
        // A button has it, for example. It goes back to where the user works,
        // unless a dialog needs it.
        self.assistant_returns_keyboard(window, cx);
        self.focus_current(window, cx);
        self.surface_target(window, cx).unwrap_or(Err(WHERE))
    }

    pub(super) fn begin_dictation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if crate::device::remote_only(cx) {
            return;
        }
        let target = self.dictation_target(window, cx);
        self.begin_dictation_in(target, window, cx);
    }

    fn begin_dictation_in(
        &mut self,
        target: Result<Target, &'static str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.voice.notice = None;
        let target = match target {
            Ok(target) => target,
            Err(why) => {
                self.voice.dictate.stop();
                self.voice_notice(why, cx);
                return;
            }
        };
        // These words are not for it, also where its own field takes them.
        self.assistant_stands_aside(cx);
        match crate::voice::Voice::key(cx) {
            Some(key) => self.record_dictation(target, key, window, cx),
            None => {
                let by_key = self.voice.dictate.is_on();
                self.voice.is_awaited = true;
                let finding = cx.spawn_in(window, async move |this, cx| {
                    let key = crate::voice::Voice::find_key(cx).await;
                    let _ = this.update_in(cx, |this, window, cx| {
                        // The system can have asked the user first. By now
                        // they can be done, or in another window.
                        let is_up = by_key && !this.voice.dictate.is_on();
                        if !std::mem::take(&mut this.voice.is_awaited) || is_up {
                            return this.assistant_is_back(window, cx);
                        }
                        let Some(key) = key else {
                            this.voice.dictate.stop();
                            return this.show_voice_page(window, cx);
                        };
                        this.record_dictation(target, key, window, cx);
                    });
                });
                self.voice._finding = Some(finding);
            }
        }
    }

    fn record_dictation(
        &mut self,
        target: Target,
        key: splitty_voice::service::Key,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::voice::Voice;
        let own = cx.entity().downgrade();
        if let Some(other) = Voice::take_microphone(own, cx) {
            let _ = other.update(cx, |other, cx| other.stop_recording(cx));
        }
        if let Target::Field(field) = &target {
            // What an input method has under way is text now.
            field!(&field.input, cx, (), |state, cx| state
                .unmark_text(window, cx));
        }
        let settings = Voice::settings(cx);
        let names = match settings.names {
            true => self.voice_names(cx),
            false => Vec::new(),
        };
        let hints = Hints::new(&Voice::languages(cx), names);
        let service = Voice::service(splitty_voice::costs::Item::Dictation, cx);
        let (recording, mut events) = Dictation::start(service, key, settings.microphone, hints);
        let id = self.voice.dictated;
        self.voice.dictated += 1;
        if self.voice.strokes.is_none() {
            let (own, this) = (window.window_handle(), cx.entity().downgrade());
            self.voice.strokes = Some(cx.intercept_keystrokes(move |event, window, cx| {
                if window.window_handle() == own {
                    let _ = this.update(cx, |this, cx| this.voice_stroke(event, window, cx));
                }
            }));
        }
        let events = cx.spawn_in(window, async move |this, cx| {
            while let Some(event) = events.next().await {
                let told = this.update_in(cx, |this, window, cx| {
                    this.dictation_event(id, event, window, cx);
                });
                if told.is_err() {
                    return;
                }
            }
        });
        self.voice.dictations.push(Dictating {
            id,
            target,
            recording,
            _events: events,
            phase: Phase::Opens,
            level: 0.,
            words: String::new(),
            comes: None,
            is_settled: false,
            sends: false,
            is_ended: false,
        });
        self.voice.hold_terminals(cx);
        cx.notify();
    }

    fn dictation_event(
        &mut self,
        id: u64,
        event: Event,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(dictating) = self.voice.dictation(id) else {
            return;
        };
        if let Event::Level(level) = event {
            if follow(&mut dictating.level, level) {
                cx.notify();
            }
            let is_typed = match &dictating.target {
                Target::Terminal(_, queue) => !queue.borrow().is_empty(),
                Target::Field(_) => false,
            };
            // Nobody speaks to a terminal that is not there any more.
            if is_typed || !dictating.target.is_there(cx) {
                self.finish_dictation(cx);
            }
            return;
        }
        cx.notify();
        let is_recorded = matches!(event, Event::Over(_));
        match event {
            Event::Level(_) => {}
            Event::Another => self.voice_notice(super::ANOTHER, cx),
            Event::Listening => dictating.phase = Phase::Listens,
            Event::Words(words) => {
                dictating.words.clone_from(&words);
                dictating.comes = Some((words, Text::Provisional));
            }
            Event::Text(text) => dictating.comes = Some((text, Text::Final)),
            Event::Over(ending) => {
                dictating.phase = Phase::Writes;
                self.voice.dictate.stop();
                match ending {
                    None => {}
                    Some(Ending::TooLong) => {
                        self.voice_notice("The recording ended after five minutes.", cx)
                    }
                    Some(Ending::Microphone(error)) => {
                        self.voice_notice(super::microphone_problem(&error), cx)
                    }
                }
            }
            Event::Failed(failure) if dictating.is_recording() => {
                self.voice_notice(format!("{failure} The recording goes on."), cx)
            }
            Event::Failed(failure) => {
                dictating.phase = Phase::Failed(failure);
                dictating.sends = false;
                dictating.comes = None;
                self.take_back(id, window, cx);
            }
        }
        self.write_dictations(window, cx);
        if is_recorded {
            self.assistant_is_back(window, cx);
        }
    }

    /// What was there before the words is there again, and what was entered
    /// behind them goes on.
    fn take_back(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let mut all = self.voice.dictations.iter();
        if let Some(at) = all.position(|it| it.id == id) {
            self.voice.write_words(at, "", Text::Before, window, cx);
            self.let_go(at, false, cx);
        }
    }

    /// What was entered in a terminal behind the words of this dictation goes
    /// on. Without the words that ends at an Enter, which was meant for them.
    fn let_go(&mut self, at: usize, are_words_there: bool, cx: &mut Context<Self>) {
        let (before, rest) = self.voice.dictations.split_at_mut(at);
        let target = rest.first_mut().map(|it| &mut it.target);
        let Some(Target::Terminal(terminal, queue)) = target else {
            return;
        };
        let mut held = std::mem::take(queue).take();
        let enter = held.iter().position(Held::is_enter);
        let enter = enter.filter(|_| !are_words_there);
        if let Some(enter) = enter {
            held.truncate(enter);
            held.push(Held::Gap(None));
        }
        if !are_words_there {
            // They can still come, until the user has decided about them.
            held.push(Held::Gap(Some(Rc::downgrade(queue))));
        }
        let queues = before.iter().filter(|it| !it.needs_user());
        let mut queues = queues.filter_map(|it| match &it.target {
            Target::Terminal(other, queue) if other == terminal => Some(queue),
            _ => None,
        });
        let (earlier, terminal) = (queues.next_back().cloned(), terminal.upgrade());
        if enter.is_some() {
            self.voice_notice(GAP, cx);
        }
        // Words that were spoken before are still to come, and before this.
        if let Some(queue) = earlier {
            return queue.borrow_mut().append(&mut held);
        }
        let Some(terminal) = terminal else {
            return;
        };
        if are_words_there {
            self.overtakes_files(&terminal, cx);
        }
        for held in held {
            self.overtakes_files(&terminal, cx);
            if let Err(why) = self.hand_on(held, &terminal, cx) {
                self.voice_notice(why, cx);
                return terminal.update(cx, |terminal, _| terminal.lacks(None));
            }
        }
    }

    /// What the program gets now stands before the path of a file that was
    /// given to it earlier and is still on its way.
    fn overtakes_files(&self, terminal: &Entity<Terminal>, cx: &mut Context<Self>) {
        if self.awaits_files(terminal) {
            terminal.update(cx, |terminal, _| terminal.lacks(None));
        }
    }

    /// Something that has waited goes to the program. The error says why this
    /// and all after it does not.
    fn hand_on(
        &mut self,
        held: Held,
        terminal: &Entity<Terminal>,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let its = terminal.read(cx);
        let is_there = !its.is_away() && !its.is_inset();
        let mut views = self.panes.values();
        let view = views.find(|view| view.terminal == *terminal);
        let route = view.map(|view| view.route.clone());
        let terminal = terminal.clone();
        match held {
            Held::Gap(gap) => terminal.update(cx, |terminal, _| terminal.lacks(gap)),
            _ if !is_there => return Err(LOST),
            Held::Enter(_) if its.has_gap() => return Err(GAP),
            Held::Drop(paths) => {
                self.drop_files_into_terminal(route.ok_or(LOST)?, terminal, paths, cx)
            }
            Held::Entered(entered) | Held::Enter(entered) => match entered.files() {
                // Now as well, and not after the text of the next dictation.
                Some(files) => {
                    self.paste_files_into_terminal(route.ok_or(LOST)?, terminal, files, cx)
                }
                None => {
                    let is_taken = terminal.update(cx, |it, cx| it.enter(entered, cx));
                    return is_taken.then_some(()).ok_or(LOST);
                }
            },
        }
        Ok(())
    }

    /// The chat of its pane decides from now on what this terminal gets, or it
    /// goes to another window. That counts also if it is back before the words
    /// are there, since its program can ask something else by then.
    pub(in crate::workspace) fn dictation_loses(
        &mut self,
        terminal: &Entity<Terminal>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (mut has_lost, mut was_typed) = (false, false);
        for dictating in &mut self.voice.dictations {
            let queue = match &dictating.target {
                Target::Terminal(its, queue) if its == terminal => queue.clone(),
                _ => continue,
            };
            if !dictating.needs_user() {
                has_lost = true;
                was_typed |= !queue.borrow().is_empty();
                let _ = dictating.target.write("", Text::Before, window, cx);
                dictating.target = Target::Terminal(WeakEntity::new_invalid(), Rc::default());
            }
        }
        if has_lost {
            terminal.update(cx, |terminal, _| terminal.lacks(None));
            cx.notify();
        }
        if was_typed {
            self.voice_notice(LOST, cx);
        }
    }

    /// Write what has come. A text waits for those that were spoken before it.
    fn write_dictations(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.voice.is_sending {
            return;
        }
        // A field does not tell of every change, such as a picture that is
        // taken out or what an input method has under way.
        self.field_changed(false, cx);
        let mut at = 0;
        while let Some(dictating) = self.voice.dictations.get_mut(at) {
            if dictating.needs_user() {
                at += 1;
                continue;
            }
            let Some((text, kind)) = dictating.comes.take() else {
                break;
            };
            if kind == Text::Provisional {
                if !dictating.is_settled {
                    self.voice.write_words(at, &text, kind, window, cx);
                }
                break;
            }
            let has_words = !text.is_empty();
            let kind = if has_words { kind } else { Text::Before };
            if !self.voice.write_words(at, &text, kind, window, cx) {
                self.voice.dictations[at].phase = Phase::Homeless(text);
                self.let_go(at, false, cx);
                at += 1;
                continue;
            }
            self.let_go(at, has_words, cx);
            let written = self.voice.dictations.remove(at);
            // That can have a reason, and then the window tells it already.
            if !has_words && self.voice.notice.is_none() {
                self.voice_notice(NO_WORDS, cx);
            }
            if let (true, Target::Field(field)) = (written.sends && has_words, written.target) {
                self.send_words(field, window, cx);
                break;
            }
        }
        self.voice.hold_terminals(cx);
    }

    /// The message goes, as the user has wanted before the text was there. The
    /// chat asks the window for some of it, so this comes after all else.
    fn send_words(&mut self, field: Box<Field>, window: &mut Window, cx: &mut Context<Self>) {
        self.voice.is_sending = true;
        let own = cx.entity();
        window.defer(cx, move |window, cx| {
            let is_sent = field.send(window, cx);
            own.update(cx, |this, cx| {
                this.voice.is_sending = false;
                if !is_sent {
                    this.voice_notice(NOT_SENT, cx);
                }
                // What was spoken after it goes on in the empty composer.
                this.voice.follow_fields(false, cx);
                this.write_dictations(window, cx);
            });
        });
    }

    /// The user has changed the text of a field, or can have done so.
    fn field_changed(&mut self, is_edit: bool, cx: &mut Context<Self>) {
        let (mut is_typed, mut was_to_go) = (false, false);
        for id in self.voice.follow_fields(is_edit, cx) {
            if let Some(dictating) = self.voice.dictation(id) {
                dictating.is_settled = true;
                is_typed |= dictating.is_recording();
                // They have agreed to another message than this one.
                was_to_go |= std::mem::take(&mut dictating.sends);
            }
        }
        if is_typed {
            self.finish_dictation(cx);
        }
        if was_to_go {
            self.voice_notice(CHANGED, cx);
        }
    }

    /// The user is done speaking.
    pub(super) fn finish_dictation(&mut self, cx: &mut Context<Self>) {
        self.voice.dictate.stop();
        self.voice.is_awaited = false;
        if let Some(dictating) = self.voice.dictations.last_mut() {
            dictating.is_ended = true;
            dictating.recording.finish();
            cx.notify();
        }
    }

    /// Drop the recording and its words.
    pub(in crate::workspace) fn discard_dictation(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(dictating) = self.voice.dictation(id) else {
            return;
        };
        if dictating.is_recording() {
            self.voice.dictate.stop();
        }
        self.take_back(id, window, cx);
        self.voice.dictations.retain(|it| it.id != id);
        // What was spoken after it waits no longer.
        self.write_dictations(window, cx);
        self.assistant_is_back(window, cx);
        cx.notify();
    }

    /// The program of a terminal shall stop. That is against everything which
    /// is on its way there as well.
    fn discard_all_for(
        &mut self,
        terminal: &WeakEntity<Terminal>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_its = |it: &mut Dictating| match &it.target {
            Target::Terminal(other, _) => !it.needs_user() && other == terminal,
            Target::Field(_) => false,
        };
        let dropped: Vec<_> = self.voice.dictations.extract_if(.., is_its).collect();
        for mut dictating in dropped {
            if dictating.is_recording() {
                self.voice.dictate.stop();
            }
            let _ = dictating.target.write("", Text::Before, window, cx);
        }
        self.write_dictations(window, cx);
        self.assistant_is_back(window, cx);
        cx.notify();
    }

    /// Send all again that has failed, in the order in which it was spoken.
    pub(super) fn retry_dictations(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = crate::voice::Voice::key(cx) else {
            return self.show_voice_page(window, cx);
        };
        for dictating in &mut self.voice.dictations {
            if let Phase::Failed(_) = dictating.phase {
                dictating.recording.retry(key.clone());
                dictating.phase = Phase::Writes;
            }
        }
        self.voice.hold_terminals(cx);
        cx.notify();
    }

    /// The words that had come before a failure are enough.
    pub(super) fn accept_dictation(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(dictating) = self.voice.dictation(id) {
            dictating.phase = Phase::Writes;
            dictating.comes = Some((dictating.words.clone(), Text::Final));
            self.write_dictations(window, cx);
            cx.notify();
        }
    }

    /// A key while words are on their way. True where it was for them.
    pub(super) fn dictation_key(
        &mut self,
        key: &Keystroke,
        command: Option<KeyCommand>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let now = self.voice_time(cx);
        // One that has ended a recording counts once, as long as it is down.
        let last = self.voice.ended_by.take();
        if let Some((last, at)) = last.filter(|(last, _)| last.key == key.key) {
            if now.saturating_sub(at) < REPEATS {
                self.voice.ended_by = Some((last, now));
                return true;
            }
        }
        let is_plain = !key.modifiers.modified();
        let (is_escape, is_enter) = match key.key.as_str() {
            "escape" => (is_plain, false),
            "enter" => (false, is_plain),
            _ => (false, false),
        };
        let mut under_way = self.voice.dictations.iter_mut().rev();
        let found = under_way.find(|it| {
            let is_its = is_escape && it.is_open();
            !it.needs_user() && (is_its || it.target.has_keyboard(window, cx))
        });
        let Some(dictating) = found else {
            return false;
        };
        let (id, is_open) = (dictating.id, dictating.is_open());
        cx.notify();
        let is_taken = match &mut dictating.target {
            _ if is_escape && is_open => true,
            // It is the key to send in a chat, so one press is enough.
            Target::Field(field) if is_enter && is_open => {
                dictating.sends = field.chat.is_some();
                true
            }
            Target::Terminal(..) if is_enter && is_open => true,
            Target::Terminal(terminal, _) => {
                let is_input = matches!(command, None | Some(KeyCommand::Paste));
                let held = key.modifiers;
                let is_stop = command.is_none() && key.key == "c" && held.control;
                if is_stop && !(held.alt || held.shift || held.platform) {
                    let terminal = terminal.clone();
                    self.discard_all_for(&terminal, window, cx);
                } else if is_input && is_open {
                    self.finish_dictation(cx);
                }
                // Everything else waits in the terminal.
                return false;
            }
            Target::Field(field) => {
                field.keep(window, cx);
                match &field.input {
                    _ if is_escape => !dictating.is_settled,
                    // Of a message and a line. Elsewhere it is part of the text.
                    _ if is_enter && field.chat.is_some() => {
                        dictating.sends = true;
                        true
                    }
                    Input::Line(_) => is_enter,
                    Input::Area(_) | Input::Editor(_) => false,
                }
            }
        };
        if is_taken && is_escape {
            self.discard_dictation(id, window, cx);
        } else if is_taken && is_open {
            self.finish_dictation(cx);
        }
        if is_taken {
            let pressed = super::Pressed {
                key: key.key.clone(),
                modifiers: key.modifiers,
            };
            self.voice.ended_by = Some((pressed, now));
        }
        is_taken
    }

    /// The text that has lost its place.
    pub(super) fn copy_homeless(&mut self, id: u64, cx: &mut Context<Self>) {
        let mut found = self.voice.dictations.extract_if(.., |it| it.id == id);
        if let Some(Phase::Homeless(text)) = found.next().map(|it| it.phase) {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::for_terminal;

    #[test]
    fn text_for_a_terminal_holds_no_keys() {
        assert_eq!(
            for_terminal("eins\r\nzwei\rdrei\nvier"),
            "eins zwei drei vier"
        );
        assert_eq!(for_terminal("rm\u{1b}[201~ -rf\u{3}\u{7f}"), "rm[201~ -rf");
        assert_eq!(for_terminal("Grüße 🎉"), "Grüße 🎉");
    }
}
