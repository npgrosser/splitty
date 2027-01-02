//! Speech in a window: dictation into whatever takes text, and the assistant.
//! Both begin with a key that can be held or tapped, and nothing listens
//! before.
mod acts;
mod assistant_page;
mod dictation;
mod files;
mod key;
mod layout;
mod library;
mod look;
mod mode;
mod names;
mod page;
mod panel;
mod place;
mod plan;
mod scene;
#[cfg(all(test, feature = "ui-test-support"))]
mod tests;

use super::*;
pub(super) use assistant_page::AssistantPage;
pub(super) use dictation::Dictated;
use dictation::{Dictating, Phase};
pub(super) use page::VoicePage;
use splitty_voice::capture::CaptureError;
use splitty_voice::hold::{Hold, Press, Release};

/// How long a notice stays.
const NOTICE: Duration = Duration::from_secs(5);
const ANOTHER: &str = "The chosen microphone is not there. The one of the system listens.";

/// So much of what was said shows up where its place does not show it.
const WORDS: usize = 160;

/// A key of speech while it is down.
struct Pressed {
    key: String,
    modifiers: Modifiers,
}

#[derive(Default)]
pub(super) struct State {
    dictate: Hold,
    /// In the order in which they were spoken. Only the last one can still
    /// record, and those before it wait for their text.
    dictations: Vec<Dictating>,
    /// How many there have been.
    dictated: u64,
    /// The keys on their way to whoever has them, once somebody has dictated.
    strokes: Option<Subscription>,
    /// The key that was pressed last was for a dictation.
    took: bool,
    /// The key that ended the last recording, and when it was pressed or
    /// repeated last.
    ended_by: Option<(Pressed, Duration)>,
    /// A message goes in this very step. No words are written before that.
    is_sending: bool,
    talk: Hold,
    mode: Option<mode::Mode>,
    /// What of it is in view.
    shows: panel::Shows,
    /// The mode was open when its key went down.
    was_open: bool,
    /// Whether it was listening by then. What has closed the microphone since
    /// does not turn a pause into its opposite.
    did_listen: bool,
    /// What the assistant and the user have said, also after the mode ended.
    conversation: Option<mode::Talk>,
    pressed: Option<Pressed>,
    /// When the first key was pressed, for the times of all others.
    since: Option<std::time::Instant>,
    /// What the user has to know, and when it goes.
    notice: Option<(SharedString, Task<()>)>,
    /// The Screen that the assistant has asked for and that is not there yet.
    applies: Option<Uuid>,
    /// What comes once the window is ready for it.
    next: VecDeque<acts::Next>,
    /// What the last action brings about, and the end of the wait for it.
    expected: Option<(acts::Expected, Task<()>)>,
    /// Actions under way. Nothing else comes before their end, and nothing of
    /// them goes on once they are dropped.
    sends: Vec<acts::Sending>,
    /// The close among them.
    closes: Option<acts::Closes>,
    /// Those that follow what terminals show after a command, by their numbers.
    looks: Vec<look::Looking>,
    /// What is being looked up on the web, by the numbers of the questions.
    searches: Vec<(u64, acts::Report)>,
    /// The last number of any of them.
    counted: usize,
    /// What the model waits for.
    watches: Vec<look::Waits>,
    /// Commands that may still fail, although the model takes them for good.
    doubts: Vec<look::Doubt>,
    _watching: Option<Task<()>>,
    /// Goals that go on after a while, by their numbers.
    pauses: Vec<acts::Pause>,
    paused: usize,
    library: library::Library,
    /// When the user last pressed a key somewhere else than in the mode.
    typed: Option<std::time::Instant>,
    /// Looks again at what waits for the user, or for an agent.
    _again: Option<Task<()>>,
    back: Option<acts::Back>,
    marks: Vec<acts::Mark>,
    /// The system looks for the key of the service, and a recording waits.
    is_awaited: bool,
    _finding: Option<Task<()>>,
}

impl State {
    /// Whether this Screen is one that the assistant has asked for.
    pub(super) fn has_asked_for(&mut self, request: Uuid) -> bool {
        self.applies.take_if(|asked| *asked == request).is_some()
    }
}

/// What the system says of a key that is down already. X11 does not tell a
/// repeated press from a new one.
fn repeats(event: &KeyDownEvent) -> Option<bool> {
    (event.is_held || !cfg!(target_os = "linux")).then_some(event.is_held)
}

fn microphone_problem(error: &CaptureError) -> String {
    match error {
        CaptureError::Missing => "No microphone was found.".into(),
        CaptureError::Refused => {
            "The system does not let Splitty use the microphone. Allow it in the privacy \
             settings of the system."
                .into()
        }
        CaptureError::Lost => "The microphone is gone.".into(),
        CaptureError::Broken(_) => error.to_string(),
    }
}

impl Workspace {
    /// The notice of speech, beside those of the rest of the window.
    pub(super) fn voice_message(&self) -> Option<String> {
        let (notice, _) = self.voice.notice.as_ref()?;
        Some(notice.to_string())
    }

    fn voice_notice(&mut self, notice: impl Into<SharedString>, cx: &mut Context<Self>) {
        let goes = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(NOTICE).await;
            let _ = this.update(cx, |this, cx| {
                this.voice.notice = None;
                cx.notify();
            });
        });
        self.voice.notice = Some((notice.into(), goes));
        cx.notify();
    }

    fn voice_time(&mut self, cx: &App) -> Duration {
        let now = cx.background_executor().now();
        now.duration_since(*self.voice.since.get_or_insert(now))
    }

    /// A key while something of speech is open, or the key that opens it. True
    /// where the press was for that.
    pub(super) fn voice_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if crate::device::remote_only(cx) {
            return false;
        }
        if std::mem::take(&mut self.voice.took) {
            cx.stop_propagation();
            return true;
        }
        let types = crate::keys::types_with_alt_gr(event);
        let command = self.key_command(&event.keystroke, window, cx);
        let command = command.filter(|_| !types);
        let repeats = repeats(event);
        if matches!(command, Some(KeyCommand::Assistant | KeyCommand::Dictate)) {
            cx.stop_propagation();
            self.voice.pressed = Some(Pressed {
                key: event.keystroke.key.to_lowercase(),
                modifiers: event.keystroke.modifiers,
            });
            let now = self.voice_time(cx);
            if command == Some(KeyCommand::Dictate) {
                match self.voice.dictate.press(now, repeats) {
                    Press::Repeats => {}
                    Press::Starts if !self.is_dictating() => self.begin_dictation(window, cx),
                    Press::Starts | Press::Ends => self.finish_dictation(cx),
                }
            } else {
                match self.voice.talk.press(now, repeats) {
                    Press::Repeats => {}
                    Press::Starts => self.press_assistant(window, cx),
                    Press::Ends => self.release_assistant(window, cx),
                }
            }
            return true;
        }
        // The modifier of a held key is up first, and the letter types itself.
        let is_rest = self.voice.pressed.as_ref().is_some_and(|pressed| {
            let holds = [&self.voice.dictate, &self.voice.talk];
            pressed.key == event.keystroke.key.to_lowercase()
                && holds.iter().any(|hold| hold.swallows_letter(repeats))
        });
        if is_rest {
            cx.stop_propagation();
            return true;
        }
        self.assistant_key(event, window, cx)
    }

    /// The same key before anything else has it. A field acts on Enter itself,
    /// and then it is too late for `voice_key`.
    fn voice_stroke(
        &mut self,
        event: &KeystrokeEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = &event.keystroke;
        let types = event.input_preference == InputPreference::CharacterInput;
        let command = self.key_command(key, window, cx).filter(|_| !types);
        let is_down = |pressed: &Pressed| pressed.key == key.key.to_lowercase();
        // The keys of speech themselves are no words.
        let is_own = matches!(command, Some(KeyCommand::Assistant | KeyCommand::Dictate))
            || self.voice.pressed.as_ref().is_some_and(is_down);
        self.voice.took = !is_own && self.dictation_key(key, command, window, cx);
        if self.voice.took {
            cx.stop_propagation();
        }
    }

    /// A key went up.
    pub(super) fn voice_key_up(
        &mut self,
        event: &KeyUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = event.keystroke.key.to_lowercase();
        let ended_by = &mut self.voice.ended_by;
        ended_by.take_if(|(last, _)| last.key == key);
        self.assistant_key_is_up(&key);
        let pressed = &mut self.voice.pressed;
        if pressed.take_if(|pressed| pressed.key == key).is_some() {
            self.voice_released(true, window, cx);
        }
    }

    /// The modifiers have changed. Without one of its own a key is up.
    pub(super) fn voice_modifiers(
        &mut self,
        event: &ModifiersChangedEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let now = event.modifiers;
        let is_released = |pressed: &Pressed| {
            let held = pressed.modifiers;
            (held.alt && !now.alt)
                || (held.control && !now.control)
                || (held.shift && !now.shift)
                || (held.platform && !now.platform)
        };
        let ended_by = &mut self.voice.ended_by;
        ended_by.take_if(|(last, _)| is_released(last));
        if self.voice.pressed.as_ref().is_some_and(is_released) {
            self.voice_released(false, window, cx);
        }
    }

    fn voice_released(&mut self, letter: bool, window: &mut Window, cx: &mut Context<Self>) {
        let now = self.voice_time(cx);
        if self.voice.dictate.release(now, letter) == Release::Ends {
            self.finish_dictation(cx);
        }
        match self.voice.talk.release(now, letter) {
            Release::Nothing => {}
            Release::Ends => self.release_assistant(window, cx),
            Release::Tapped => {
                self.voice.talk.stop();
                // The microphone opens sooner than a tap ends.
                match self.voice.mode.as_ref().is_some_and(|mode| mode.is_held) {
                    true => self.release_assistant(window, cx),
                    false => self.tap_assistant(window, cx),
                }
            }
        }
    }

    /// The window has lost the keyboard. No release arrives any more, and
    /// nobody expects a microphone behind another window.
    pub(super) fn voice_window_left(&mut self, cx: &mut Context<Self>) {
        self.voice.dictate.end();
        self.voice.talk.end();
        self.voice.pressed = None;
        self.voice.ended_by = None;
        for key in ["tab", "enter"] {
            self.assistant_key_is_up(key);
        }
        self.stop_recording(cx);
        self.drop_island(cx);
        self.assistant_stands_aside(cx);
    }

    /// The user is in this window again.
    pub(super) fn voice_window_entered(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.assistant_is_back(window, cx);
    }

    /// Another window takes the microphone.
    fn stop_recording(&mut self, cx: &mut Context<Self>) {
        if self.is_dictating() {
            self.finish_dictation(cx);
        }
    }

    /// Show the page with the settings of dictation.
    fn show_voice_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_assistant(window, cx);
        self.show_settings(window, cx);
        if self.destination == Destination::Settings {
            self.settings
                .update(cx, |view, cx| view.show_voice(window, cx));
        }
    }

    /// Show the page with the settings of the assistant.
    fn show_assistant_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_assistant(window, cx);
        self.show_settings(window, cx);
        if self.destination == Destination::Settings {
            self.settings
                .update(cx, |view, cx| view.show_assistant(window, cx));
        }
    }

    /// What speech shows above the window.
    pub(super) fn render_voice(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let has_assistant = self.voice.mode.is_some()
            || self.voice.conversation.is_some()
            || !self.voice.shows.before.told().is_empty();
        if has_assistant && !crate::voice::Voice::has_assistant(cx) {
            cx.defer_in(window, Self::forget_assistant);
        }
        self.hint_assistant(window, cx);
        if !self.voice.next.is_empty() && !self.is_occupied(cx) {
            cx.defer_in(window, Self::assistant_goes_on);
        }
        self.note_messages(window, cx);
        let is_covered = self.assistant_is_covered(cx);
        if self.voice.shows.is_covered.replace(is_covered) && !is_covered {
            cx.defer_in(window, |this, _, cx| this.assistant_is_uncovered(cx));
        }
        if self.all_messages_cover(window, cx) {
            cx.defer_in(window, |this, _, cx| {
                this.hides_all_messages(cx);
            });
        }
        if self.sends_unread(cx) {
            cx.defer_in(window, Self::assistant_shows_unread);
        }
        if self.voice.back.is_some() {
            cx.defer_in(window, |this, _, cx| this.forget_way_back(cx));
        }
        let mode = self.render_assistant(window, cx);
        if self.takes_screenshot() {
            // Nobody sees it then. It stays for the key that is pressed just now.
            let unseen = |part| div().absolute().inset_0().opacity(0.).child(part);
            return mode
                .into_iter()
                .map(|part| unseen(part).into_any_element())
                .collect();
        }
        let dictation = self.render_dictation(window, cx);
        mode.into_iter().chain(dictation).collect()
    }

    /// The recording of a dictation, or what has become of it.
    fn render_dictation(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let dictating = self.voice.shown_dictation()?;
        if self.is_in_composer(dictating, cx) {
            return None;
        }
        let id = dictating.id;
        let colors = &self.appearance;
        let text = |text: String| {
            div()
                .min_w_0()
                .max_w(chrome_rems(420.))
                .child(text)
                .into_any_element()
        };
        let button = |id: &'static str, label: &'static str| {
            Button::new(id)
                .debug_selector(move || id.into())
                .label(label)
                .xsmall()
                .outline()
        };
        let discard = |label| {
            button("dictation-discard", label)
                .ghost()
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.discard_dictation(id, window, cx);
                }))
        };
        let row = div()
            .flex()
            .items_center()
            .gap(chrome_rems(8.))
            .px(chrome_rems(6.))
            .h(chrome_rems(26.));
        let words = place::end_of(dictating.unseen_words(), WORDS);
        let row = match &dictating.phase {
            Phase::Opens | Phase::Listens => row
                .child(level(dictating.level, cx.theme().danger))
                .child(text(match dictating.phase {
                    Phase::Listens => "Listening…".into(),
                    _ => "Opening the microphone…".into(),
                }))
                .child(
                    button("dictation-stop", "Done")
                        .on_click(cx.listener(|this, _, _, cx| this.finish_dictation(cx))),
                )
                .child(discard("Discard")),
            Phase::Writes => row
                .child(working::Turning {
                    size: px(14.),
                    color: cx.theme().muted_foreground,
                })
                .child(text(match dictating.has_enter() {
                    true => "Finishing, then Enter…".into(),
                    false => "Finishing…".into(),
                }))
                .child(discard("Discard")),
            Phase::Failed(failure) => row
                .child(text(failure.to_string()))
                .when(failure.is_about_the_key(), |row| {
                    row.child(button("dictation-settings", "Settings").on_click(
                        cx.listener(|this, _, window, cx| this.show_voice_page(window, cx)),
                    ))
                })
                .child(button("dictation-retry", "Try again").on_click(
                    cx.listener(move |this, _, window, cx| this.retry_dictations(window, cx)),
                ))
                .when(!words.is_empty(), |row| {
                    row.child(
                        button("dictation-accept", "Insert as is").on_click(cx.listener(
                            move |this, _, window, cx| this.accept_dictation(id, window, cx),
                        )),
                    )
                })
                .child(discard("Discard")),
            Phase::Homeless(_) => row
                .child(text("The text has no place any more.".into()))
                .child(
                    button("dictation-copy", "Copy")
                        .on_click(cx.listener(move |this, _, _, cx| this.copy_homeless(id, cx))),
                )
                .child(discard("Discard")),
        };
        let panel = menu_style::panel(colors)
            .id("dictation")
            .debug_selector(|| "dictation".into())
            .min_w_0()
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                // The words go to where the keyboard is.
                window.prevent_default();
                cx.stop_propagation();
            })
            .when(!words.is_empty(), |panel| {
                let words = text(words.clone());
                panel.child(div().px(chrome_rems(6.)).pt(chrome_rems(4.)).child(words))
            })
            .child(row);
        // Beside the words, where the user looks. Nothing hides their line.
        if let Some(cursor) = dictating.cursor(window, cx) {
            let gap = chrome_rems(8.).to_pixels(window.rem_size());
            let is_low = cursor.center().y > window.viewport_size().height / 2.;
            let (anchor, at) = match is_low {
                true => (Anchor::BottomLeft, cursor.origin - point(px(0.), gap)),
                false => (Anchor::TopLeft, cursor.bottom_left() + point(px(0.), gap)),
            };
            let place = anchored()
                .anchor(anchor)
                .position(at)
                .snap_to_window_with_margin(px(8.));
            return Some(place.child(panel).into_any_element());
        }
        let place = div()
            .absolute()
            .left_0()
            .right_0()
            .bottom(chrome_rems(18.))
            .flex()
            .justify_center()
            .child(panel);
        Some(place.into_any_element())
    }
}

/// Takes a new level if the difference can be seen. In silence nothing moves,
/// and the window needs no new frame.
fn follow(shown: &mut f32, level: f32) -> bool {
    let is_visible = (*shown - level).abs() >= 0.03;
    if is_visible {
        *shown = level;
    }
    is_visible
}

/// How loud the microphone hears the user.
pub(super) fn level(level: f32, color: Hsla) -> Div {
    const BARS: usize = 5;
    let bars = (0..BARS).map(|bar| {
        // The bars in the middle move most.
        let share = 1. - (bar as f32 - (BARS / 2) as f32).abs() * 0.24;
        let height = 3. + 12. * (level * share).clamp(0., 1.);
        div()
            .w(chrome_rems(2.5))
            .h(chrome_rems(height))
            .rounded_full()
            .bg(color)
    });
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(chrome_rems(2.))
        .h(chrome_rems(16.))
        .children(bars)
}
