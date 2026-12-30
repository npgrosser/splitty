//! The Voice page of the settings: the key of the service, what is sent to it,
//! and how speech is heard.
use super::*;
use crate::voice::{Stored, Voice};
use gpui_kit::component::{
    form::{Field, Form},
    input::Input,
    select::{SearchableVec, Select, SelectEvent, SelectState},
    switch::Switch,
    IndexPath,
};
use splitty_voice::capture::{microphones, Microphone};
use splitty_voice::service::{self, Key};
use splitty_voice::settings::VoiceSettings;

const SYSTEM: &str = "System default";

type Choice = Entity<SelectState<SearchableVec<String>>>;

/// What the page says about the key at hand.
enum Checked {
    Nothing,
    Checking,
    Good,
    Bad(String),
}

pub(in crate::workspace) struct VoicePage {
    focus: FocusHandle,
    key: Entity<InputState>,
    languages: Entity<InputState>,
    microphone: Choice,
    microphones: Vec<Microphone>,
    checked: Checked,
    /// Why the last change was not taken.
    problem: Option<String>,
    is_open: bool,
    _subscriptions: [Subscription; 3],
}

impl VoicePage {
    pub(in crate::workspace) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let key = cx.new(|cx| InputState::new(window, cx).masked(true).placeholder("sk-…"));
        let languages = cx.new(|cx| InputState::new(window, cx));
        let microphone = cx
            .new(|cx| SelectState::new(SearchableVec::new(Vec::<String>::new()), None, window, cx));
        let entered = |event: &InputEvent| matches!(event, InputEvent::PressEnter { .. });
        let subscriptions = [
            cx.subscribe_in(&key, window, move |this, _, event, window, cx| {
                if entered(event) {
                    this.keep_key(window, cx);
                }
            }),
            cx.subscribe_in(&languages, window, move |this, _, event, _, cx| {
                if entered(event) || matches!(event, InputEvent::Blur) {
                    this.keep_languages(cx);
                }
            }),
            cx.subscribe_in(
                &microphone,
                window,
                |this, _, event: &SelectEvent<SearchableVec<String>>, _, cx| {
                    if let SelectEvent::Confirm(Some(name)) = event {
                        let mut all = this.microphones.iter();
                        let chosen = all.find(|microphone| microphone.name == *name);
                        let chosen = chosen.map(|microphone| microphone.id.clone());
                        this.change(|settings| settings.microphone = chosen, cx);
                    }
                },
            ),
        ];
        Self {
            focus: cx.focus_handle(),
            key,
            languages,
            microphone,
            microphones: Vec::new(),
            checked: Checked::Nothing,
            problem: None,
            is_open: false,
            _subscriptions: subscriptions,
        }
    }

    /// The page comes into view. Only now the system is asked for its
    /// microphones and for the key.
    pub(in crate::workspace) fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.is_open = true;
        self.problem = None;
        self.show_languages(window, cx);
        cx.spawn_in(window, async move |this, cx| {
            Voice::find_key(cx).await;
            let found = cx
                .background_executor()
                .spawn(async { microphones() })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.microphones = found;
                this.show_microphone(window, cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(in crate::workspace) fn focus_key(&self, window: &mut Window, cx: &mut App) {
        self.key.update(cx, |input, cx| input.focus(window, cx));
    }

    /// The chosen languages, or behind them those that count without any.
    fn show_languages(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = Voice::settings(cx).languages.join(", ");
        let expected = match Voice::languages(cx) {
            all if all.is_empty() => "Any".to_owned(),
            all => all.join(", "),
        };
        self.languages.update(cx, |input, cx| {
            input.set_value(chosen, window, cx);
            input.set_placeholder(expected, window, cx);
        });
    }

    fn show_microphone(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = Voice::settings(cx).microphone;
        let names = self
            .microphones
            .iter()
            .map(|microphone| microphone.name.clone());
        let names = std::iter::once(SYSTEM.to_owned()).chain(names);
        let mut all = self.microphones.iter();
        let at = all.position(|microphone| Some(&microphone.id) == chosen.as_ref());
        let at = IndexPath::default().row(at.map_or(0, |at| at + 1));
        self.microphone.update(cx, |select, cx| {
            select.set_items(SearchableVec::new(names.collect::<Vec<_>>()), window, cx);
            select.set_selected_index(Some(at), window, cx);
        });
    }

    fn change(&mut self, change: impl FnOnce(&mut VoiceSettings), cx: &mut Context<Self>) {
        let mut settings = Voice::settings(cx);
        change(&mut settings);
        if settings == Voice::settings(cx) {
            return;
        }
        self.problem = Voice::save(settings, cx)
            .err()
            .map(|error| format!("The change was not saved: {error}"));
        cx.notify();
    }

    fn keep_languages(&mut self, cx: &mut Context<Self>) {
        match VoiceSettings::parse_languages(&self.languages.read(cx).value()) {
            Ok(languages) => {
                self.problem = None;
                self.change(|settings| settings.languages = languages, cx);
            }
            Err(problem) => self.problem = Some(problem),
        }
        cx.notify();
    }

    /// The service is asked first. A key that it refuses is not kept, and one
    /// that nobody could check is.
    fn keep_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.checked, Checked::Checking) {
            return;
        }
        let Some(key) = Key::new(&self.key.read(cx).value()) else {
            self.checked = Checked::Bad("This does not look like a key.".into());
            return cx.notify();
        };
        self.checked = Checked::Checking;
        cx.notify();
        let checking = service::check(Voice::service(cx), key.clone());
        cx.spawn_in(window, async move |this, cx| {
            let result = checking.await;
            let is_refused = matches!(result, Err(service::Failure::Key));
            if !is_refused {
                Voice::keep_key(key, cx).await;
            }
            let _ = this.update_in(cx, |this, window, cx| {
                this.checked = match result {
                    Ok(()) => Checked::Good,
                    Err(failure) => Checked::Bad(failure.to_string()),
                };
                if !is_refused {
                    this.key
                        .update(cx, |input, cx| input.set_value("", window, cx));
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn remove_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            let removed = Voice::remove_key(cx).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.checked = removed.map_or_else(Checked::Bad, |()| Checked::Nothing);
                this.focus_key(window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn render_key(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let stored = Voice::stored(cx);
        let has_key = matches!(stored, Stored::Kept(_) | Stored::Unkept(_));
        // The field gives way to what is stored, and the keyboard stays here.
        if has_key && self.key.read(cx).focus_handle(cx).is_focused(window) {
            self.focus.focus(window, cx);
        }
        let is_checking = matches!(self.checked, Checked::Checking);
        let row = div().flex().items_center().gap_2().w_full();
        let row = match has_key {
            true => row
                .child(div().flex_1().text_sm().child(match &stored {
                    Stored::Unkept(_) => "The key works until Splitty quits.",
                    _ => "A key is stored.",
                }))
                .child(
                    Button::new("voice-key-remove")
                        .debug_selector(|| "voice-key-remove".into())
                        .label("Remove")
                        .small()
                        .outline()
                        .on_click(cx.listener(|this, _, window, cx| this.remove_key(window, cx))),
                ),
            false => row
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(Input::new(&self.key).aria_label("OpenAI API key")),
                )
                .child(
                    Button::new("voice-key-save")
                        .debug_selector(|| "voice-key-save".into())
                        .label(if is_checking { "Checking…" } else { "Save" })
                        .small()
                        .primary()
                        .disabled(is_checking)
                        .on_click(cx.listener(|this, _, window, cx| this.keep_key(window, cx))),
                ),
        };
        let is_bad = matches!(self.checked, Checked::Bad(_));
        let (note, color) = match (&self.checked, stored) {
            (Checked::Bad(problem), _) => (problem.clone(), cx.theme().danger),
            (_, Stored::Unkept(_)) => (
                "This system has no keyring to keep it in.".into(),
                cx.theme().warning,
            ),
            (Checked::Good, _) => ("OpenAI accepts the key.".into(), cx.theme().success),
            _ => (
                "Create one at platform.openai.com. It stays in the credential store of this \
                 computer."
                    .into(),
                cx.theme().muted_foreground,
            ),
        };
        div().flex().flex_col().gap_1().w_full().child(row).child(
            div()
                .when(is_bad, |note| {
                    note.debug_selector(|| "voice-key-bad".into())
                })
                .text_sm()
                .text_color(color)
                .child(note),
        )
    }
}

impl Render for VoicePage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let settings = Voice::settings(cx);
        let (muted, border) = (cx.theme().muted_foreground, cx.theme().border);
        let key = crate::keys::label(KeyCommand::Dictate, cx);
        let key = key.unwrap_or_else(|| "no key".into());
        let form = Form::new()
            .child(
                Field::new()
                    .label("OpenAI API key")
                    .child(self.render_key(window, cx)),
            )
            .child(
                Field::new()
                    .label("Languages")
                    .description("Codes of the languages you speak, such as “de, en”. Empty: those of the system.")
                    .child(Input::new(&self.languages).aria_label("Languages")),
            )
            .child(
                Field::new().label("Microphone").child(
                    Select::new(&self.microphone)
                        .id("voice-microphone")
                        .accessibility_label("Microphone")
                        .placeholder(SYSTEM)
                        .w_full(),
                ),
            )
            .child(
                Field::new()
                    .label("Recognize names")
                    .description("It sends the names of screens, hosts and sessions along, so that they are written right.")
                    .child(
                        div().debug_selector(|| "voice-names".into()).child(
                            Switch::new("voice-names")
                                .checked(settings.names)
                                .on_change(cx.listener(|this, on: &bool, _, cx| {
                                    let on = *on;
                                    this.change(|settings| settings.names = on, cx);
                                })),
                        ),
                    ),
            );
        let problem = self.problem.clone().or_else(|| Voice::problem(cx));
        div()
            .debug_selector(|| "voice-page".into())
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .text_sm()
                    .child(
                        div()
                            .flex_none()
                            .min_w(px(96.))
                            .px_2()
                            .rounded(px(4.))
                            .border_1()
                            .border_color(border)
                            .text_center()
                            .child(key),
                    )
                    .child(div().min_w_0().text_color(muted).child(
                        "Dictation, in chats, text fields and terminals. Tap the key to begin \
                         and to end, or hold it while you speak.",
                    )),
            )
            .when_some(problem, |page, problem| {
                page.child(div().text_sm().text_color(cx.theme().danger).child(problem))
            })
            .child(form)
            .child(div().text_sm().text_color(muted).child(
                "What you say goes to OpenAI while Splitty shows that it listens, and your \
                 account there pays for it.",
            ))
    }
}
