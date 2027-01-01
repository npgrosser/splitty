//! What dictation and the assistant need of an agent: its composer, what it has
//! said last, and a way in for a message that its composer does not hold.
use super::outgoing::{Told, Written, RECHECK};
use super::typing::{self, Left, Refusal};
use super::*;
use crate::terminal_engine::Screen;
use crate::workspace::file_transfer::StoreTarget;
use crate::workspace::voice::{level, Dictated};
use splitty_client_core::assistant::NO_AGENT;

const GONE: &str = "Not sent. The agent is not there any more.";
const ANOTHER: &str = "Not sent. There is another conversation now.";
/// What is told of an agent that has not drawn its input line yet.
pub(in crate::workspace) const STARTING: &str = "starting";
/// More messages than anybody asks about.
const RECENT: usize = 8;

/// Which conversation of which agent a pane has. A message can wait for a
/// while, and must not reach another one that has come meanwhile.
#[derive(Clone, PartialEq)]
pub(in crate::workspace) struct Addressee {
    cli: String,
    process: Option<worker::Identity>,
    /// None for a new conversation, and where nobody knows it.
    session: Option<Address>,
    /// Its host has looked, and nobody has said anything in it.
    is_blank: bool,
}

impl Addressee {
    /// Whether this is the one from then. A new one gets its name later, and
    /// an earlier one can take its place just as well.
    fn is_still(&self, then: &Self) -> bool {
        let is_named_now = then.session.is_none() && self.is_blank;
        self.cli == then.cli
            && (then.process.is_none() || self.process == then.process)
            && (self.session == then.session || is_named_now)
    }
}

/// A message for the agent in a pane, whether its chat or its terminal shows.
pub(in crate::workspace) struct Letter {
    pub(in crate::workspace) pane: PaneKey,
    /// Whom it was written to, where that was known.
    pub(in crate::workspace) to: Option<Addressee>,
    pub(in crate::workspace) text: String,
    /// What goes with it, as PNG.
    pub(in crate::workspace) picture: Option<Vec<u8>>,
    /// Set once it is being typed, which goes on to its end. Nothing is typed
    /// where nobody waits for the answer any more by then.
    pub(in crate::workspace) begun: Rc<Cell<bool>>,
    /// Whether it must not begin now. Asked again and again until it has.
    pub(in crate::workspace) waits: Waits,
}

/// Reads the window, so nothing asks that is a part of a change to it.
pub(in crate::workspace) type Waits = Rc<dyn Fn(&App) -> bool>;

impl Panel {
    /// What a dictation into this composer is doing, and which one that is.
    pub(super) fn dictated(&self, cx: &mut Context<Self>) -> Option<(u64, Dictated)> {
        let owner = self.owner.upgrade()?;
        let conversation = self.composer_for();
        owner.read(cx).dictated_into(cx.entity_id(), conversation)
    }

    /// That in the row of the composer, so that nothing lies over the text.
    pub(super) fn dictation_status(
        &self,
        (id, dictated): (u64, Dictated),
        cx: &mut Context<Self>,
    ) -> Div {
        let muted = cx.theme().muted_foreground;
        let sign = match dictated {
            Dictated::Listens(loudness) => level(loudness, cx.theme().danger).into_any_element(),
            _ => working::Turning {
                size: px(13.),
                color: muted,
            }
            .into_any_element(),
        };
        let status = match dictated {
            Dictated::Opens => "Opening the microphone…",
            Dictated::Listens(_) => "Listening…",
            Dictated::Writes => "Finishing…",
            Dictated::Sends => "Finishing, then sending…",
        };
        chat::row()
            .debug_selector(|| "agent-dictation".into())
            .min_w_0()
            .gap_2()
            .child(sign)
            .child(chat::caption(cx).min_w_0().truncate().child(status))
            .child(
                Button::new("dictation-discard")
                    .debug_selector(|| "agent-dictation-discard".into())
                    .label("Discard")
                    .tooltip("Discard (Esc)")
                    .xsmall()
                    .ghost()
                    .text_color(muted)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let owner = this.owner.clone();
                        window.defer(cx, move |window, cx| {
                            let _ = owner.update(cx, |owner, cx| {
                                owner.discard_dictation(id, window, cx);
                            });
                        });
                    })),
            )
    }

    /// The button is faster than the text, which goes once it is there.
    pub(super) fn send_dictated(&self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let owner = self.owner.clone();
        window.defer(cx, move |_, cx| {
            let _ = owner.update(cx, |owner, cx| owner.send_dictation(id, cx));
        });
    }

    /// Begins a dictation into this composer, or ends the one under way.
    pub(super) fn dictation_button(&self, cx: &mut Context<Self>) -> Button {
        let owner = self.owner.upgrade();
        let is_on = owner.is_some_and(|owner| owner.read(cx).is_dictating());
        let label = if is_on { "Stop dictation" } else { "Dictate" };
        let tip = match crate::keys::label(KeyCommand::Dictate, cx) {
            Some(key) => format!("{label} ({key})"),
            None => label.to_owned(),
        };
        let button = Button::new("dictate")
            .debug_selector(|| "agent-dictate".into())
            .xsmall()
            .icon(Icon::new(match is_on {
                true => IconName::Square,
                false => IconName::Mic,
            }))
            .tooltip(tip)
            .accessibility_label(label);
        let button = match is_on {
            true => button.danger(),
            false => button.ghost().text_color(cx.theme().muted_foreground),
        };
        button.on_click(cx.listener(|this, _, window, cx| {
            this.focus_draft(window, cx);
            let (owner, panel) = (this.owner.clone(), cx.entity());
            // The window reads this panel to find its composer.
            window.defer(cx, move |window, cx| {
                let _ = owner.update(cx, |owner, cx| {
                    owner.toggle_dictation_in(&panel, window, cx);
                });
            });
        }))
    }

    pub(in crate::workspace) fn composer(&self) -> &Entity<TextareaState> {
        &self.draft
    }

    /// The conversation that the composer belongs to.
    pub(in crate::workspace) fn composer_for(&self) -> Option<&Address> {
        self.draft_for.as_ref()
    }

    /// Send what is in the composer, now that the words are there.
    pub(in crate::workspace) fn send_words(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.requires_click() && !self.reading_instead() {
            self.send_draft(window, cx);
        }
    }

    /// Change the draft of a conversation that is not on display.
    pub(in crate::workspace) fn change_draft<T>(
        &mut self,
        conversation: &Address,
        change: impl FnOnce(&mut String) -> T,
    ) -> T {
        let draft = self.drafts.remove(conversation).unwrap_or_default();
        let mut draft = draft.to_string();
        let result = change(&mut draft);
        if !draft.is_empty() {
            self.drafts.insert(conversation.clone(), draft.into());
        }
        result
    }

    /// The last messages. None where the chat rests and may have missed some.
    fn recent(&self) -> Option<String> {
        if self.resume.is_some() || !self.is_live() || self.checks() {
            return None;
        }
        let said = |entry: &&Entry| entry.role != Some(ConversationRole::System);
        let entries = self.frame.entries.iter().rev().filter(said).take(RECENT);
        let mut messages: Vec<_> = entries
            .map(|entry| {
                let who = if chat::prompt(entry) { "User" } else { "Agent" };
                format!("{who}: {}", entry.text.trim())
            })
            .collect();
        messages.reverse();
        let writing = self.frame.writing.iter();
        messages.extend(writing.map(|w| format!("Agent, still writing: {}", w.text.trim())));
        (!messages.is_empty()).then(|| messages.join("\n\n"))
    }

    /// A message that the user has confirmed elsewhere. The composer keeps what
    /// it holds.
    fn tell(
        &mut self,
        letter: &Letter,
        photos: Vec<media::Photo>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<tokio::sync::oneshot::Receiver<Result<(), SharedString>>, SharedString> {
        let closed = || SharedString::from(Refusal::NotReady.message());
        if self.live.opening.is_some() || !self.takes_enter() {
            return Err(self.deaf().unwrap_or_else(closed));
        }
        let place = self.draft_for.clone().ok_or_else(closed)?;
        let (reply, answer) = tokio::sync::oneshot::channel();
        let told = Told {
            answer: reply,
            begun: letter.begun.clone(),
            waits: letter.waits.clone(),
        };
        let text = typing::clean(&letter.text);
        self.deliver(place, text, Written::Elsewhere(told, photos), window, cx);
        Ok(answer)
    }
}

impl Workspace {
    /// The agent in this terminal and what it does, in the words of the
    /// overview. An open chat knows it as well.
    pub(in crate::workspace) fn agent_told(
        &self,
        view: &PaneView,
        cx: &App,
    ) -> Option<(String, String)> {
        let row = self.agent_row(view);
        let panel = view.agent.as_ref().filter(|_| view.show_agent);
        let panel = panel.map(|panel| panel.read(cx));
        let cli = row.map(|row| row.backend.as_str());
        let cli = cli.or_else(|| panel?.cli())?;
        let shown = row.map_or_else(|| panel.and_then(|panel| panel.frame.shown), |r| r.shown);
        let session = match row {
            Some(row) => row.session.as_ref(),
            None => panel.and_then(|panel| panel.frame.selected()),
        };
        let has_turn = |session: &Session| waiting(session) || session.state.status == Status::Busy;
        // The host learns later, or never, that an agent asks something before
        // its first conversation. The chat sees it in the terminal.
        let stage = panel.filter(|panel| panel.is_live() && panel.resume.is_none());
        let stage = stage.filter(|_| !session.is_some_and(has_turn));
        let state = match (stage.map(Panel::stage), session, shown) {
            (Some(Stage::Starting), ..) => STARTING.into(),
            (Some(Stage::Dialog), ..) => "shows a dialog".into(),
            (_, Some(session), _) => status(session).to_lowercase(),
            (_, None, Some(Shown::New)) => "new conversation".into(),
            (_, None, Some(Shown::List)) => "shows its list of sessions".into(),
            (_, None, _) => "open".into(),
        };
        Some((backend_name(cli).into(), state))
    }

    /// Whom a message to this pane reaches now.
    pub(in crate::workspace) fn addressee(&self, pane: &PaneKey, cx: &App) -> Option<Addressee> {
        let view = self.panes.get(pane)?;
        let row = self.agent_row(view);
        let panel = view.agent.as_ref().filter(|_| view.show_agent);
        let panel = panel.map(|panel| panel.read(cx));
        let cli = row.map(|row| row.backend.as_str());
        let session = match panel {
            Some(panel) => panel.composer_for().filter(|place| place.id() != NEW),
            None => row.and_then(|row| Some(&row.session.as_ref()?.address)),
        };
        let age = panel.and_then(|panel| panel.frame.age);
        Some(Addressee {
            cli: cli.or_else(|| panel?.cli())?.to_owned(),
            process: row.and_then(|row| row.process.clone()),
            session: session.cloned(),
            is_blank: age == Some(worker::Age::Blank),
        })
    }

    /// The same at this moment. Where no chat follows the terminal, that is
    /// asked itself whether its agent has an input line.
    pub(in crate::workspace) fn agent_now(
        &self,
        view: &PaneView,
        screen: Option<&Screen>,
        cx: &App,
    ) -> Option<(String, String)> {
        let (name, state) = self.agent_told(view, cx)?;
        let rests = ["ready", "new conversation", "open"].contains(&state.as_str());
        let has_chat = view.show_agent && view.agent.is_some();
        let row = self.agent_row(view).filter(|_| rests && !has_chat);
        let starts = row.zip(screen).is_some_and(|(row, screen)| {
            let cli = row.backend.as_str();
            prompt::find(cli, screen).is_none()
        });
        Some((name, if starts { STARTING.into() } else { state }))
    }

    /// What this pane shows, as text: the last messages of a chat, and the
    /// terminal where there are none or the agent waits for the user there.
    pub(in crate::workspace) fn shown_text(&self, pane: &PaneKey, cx: &mut App) -> Option<String> {
        let view = self.panes.get(pane)?;
        let asks = |row: &worker::Row| row.session.as_ref().is_some_and(waiting);
        let asks = self.agent_row(view).is_some_and(asks);
        let panel = view.agent.as_ref().filter(|_| view.show_agent);
        let messages = panel.and_then(|panel| panel.read(cx).recent());
        let has_to_look = asks || messages.is_none();
        let screen = has_to_look.then(|| self.screen_text(pane, cx)).flatten();
        let parts = messages.into_iter().chain(screen).filter(|p| !p.is_empty());
        let text = parts.collect::<Vec<_>>().join("\n\n");
        (!text.is_empty()).then_some(text)
    }

    /// What the terminal of this pane shows, also where a chat lies over it.
    /// That is what a key meets. None while nobody can tell.
    pub(in crate::workspace) fn screen_text(&self, pane: &PaneKey, cx: &mut App) -> Option<String> {
        let view = self.panes.get(pane)?;
        let screen = view.terminal.update(cx, |terminal, _| terminal.screen())?;
        Some(screen.rows.join("\n").trim().to_owned())
    }

    /// Whether this terminal is about to show something else: it lacks output,
    /// or its program is in the middle of a new picture.
    pub(in crate::workspace) fn draws(&self, pane: &PaneKey, cx: &App) -> bool {
        let view = self.panes.get(pane);
        view.is_some_and(|view| !view.terminal.read(cx).up_to_date())
    }

    /// Whether a pane in view shows what a key in its terminal meets: no chat
    /// lies over that, and it is not at something older.
    pub(in crate::workspace) fn shows_its_end(&self, pane: &PaneKey, cx: &App) -> bool {
        self.panes
            .get(pane)
            .is_some_and(|view| !self.is_covered(view, cx) && view.terminal.read(cx).shows_newest())
    }

    fn is_covered(&self, view: &PaneView, cx: &App) -> bool {
        let panel = view.agent.as_ref().filter(|_| view.show_agent);
        panel.is_some_and(|panel| !panel.read(cx).shows_terminal())
    }

    /// Let it show that. True where it did not.
    pub(in crate::workspace) fn show_its_end(
        &mut self,
        pane: &PaneKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(view) = self
            .panes
            .get(pane)
            .filter(|_| !self.shows_its_end(pane, cx))
        else {
            return false;
        };
        let covered = self.is_covered(view, cx).then(|| view.route.clone());
        view.terminal
            .update(cx, |terminal, cx| terminal.show_newest(window, cx));
        if let Some(route) = covered {
            self.toggle_agent_surface(&route, window, cx);
        }
        true
    }

    /// Send a message. The answer comes when the line of its agent has taken
    /// it.
    pub(in crate::workspace) fn message_agent(
        &mut self,
        mut letter: Letter,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), SharedString>> {
        let Some(picture) = letter.picture.take() else {
            return self.message_with(&letter, Vec::new(), window, cx);
        };
        let photo = cx.background_spawn(async move { media::photo(picture) });
        cx.spawn_in(window, async move |this, cx| {
            let photos = vec![photo.await?];
            let sent = this.update_in(cx, |this, window, cx| {
                this.message_with(&letter, photos, window, cx)
            });
            sent.map_err(|_| GONE)?.await
        })
    }

    fn message_with(
        &mut self,
        letter: &Letter,
        photos: Vec<media::Photo>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), SharedString>> {
        let pane = &letter.pane;
        let Some(view) = self.panes.get(pane) else {
            return Task::ready(Err(GONE.into()));
        };
        let now = self.addressee(pane, cx);
        let is_another = |(now, to): (Addressee, &Addressee)| !now.is_still(to);
        if now.zip(letter.to.as_ref()).is_some_and(is_another) {
            return Task::ready(Err(ANOTHER.into()));
        }
        let row = self.agent_row(view).cloned();
        if let Some(panel) = view.agent.clone().filter(|_| view.show_agent) {
            let told = panel.update(cx, |panel, cx| {
                panel.wake(row.as_ref(), cx);
                panel.tell(letter, photos, window, cx)
            });
            return match told {
                Ok(answer) => cx.spawn(async move |_, _| {
                    // Nobody answers for a pane that was closed meanwhile.
                    answer.await.unwrap_or_else(|_| Err(GONE.into()))
                }),
                Err(why) => Task::ready(Err(why)),
            };
        }
        let Some(row) = row else {
            return Task::ready(Err(NO_AGENT.into()));
        };
        let cli = row.backend.clone();
        let (text, begun) = (typing::clean(&letter.text), letter.begun.clone());
        let waits = letter.waits.clone();
        let (terminal, route) = (view.terminal.downgrade(), view.route.clone());
        let (reply, result) = tokio::sync::oneshot::channel();
        if !photos.is_empty() {
            let (source, files) = (route.source_token(), media::files(&photos));
            let target = StoreTarget::Agent { route, reply };
            self.store_pasted_files(source, files, target, cx);
        }
        let stored = media::stored(photos.len(), result);
        let pane = pane.clone();
        let (told, answer) = tokio::sync::oneshot::channel();
        // What has begun to be typed is typed to its end.
        cx.spawn(async move |this, cx| {
            let sent = match stored.await {
                Ok(images) => {
                    let writes = typing::plan(&cli, &text, &images);
                    let is_held = |cx: &App| !begun.get() && !told.is_closed() && waits(cx);
                    let may = |begins: bool, cx: &mut App| {
                        let same = this.read_with(cx, |this, _| this.is_same_agent(&pane, &row));
                        let is_wanted = begun.get() || (!told.is_closed() && !waits(cx));
                        let may = is_wanted && same.unwrap_or(false);
                        begun.set(begun.get() || (may && begins));
                        may
                    };
                    let left = Left::Nothing;
                    let sent = loop {
                        while cx.update(|cx| is_held(cx)) {
                            cx.background_executor().timer(RECHECK).await;
                        }
                        let sent = typing::deliver(&terminal, &cli, &writes, left, &may, cx).await;
                        if sent != Err(Refusal::Early) || !cx.update(|cx| is_held(cx)) {
                            break sent;
                        }
                    };
                    sent.map_err(|refusal| refusal.message().into())
                }
                Err(why) => Err(why),
            };
            let _ = told.send(sent);
        })
        .detach();
        cx.spawn(async move |_, _| answer.await.unwrap_or_else(|_| Err(GONE.into())))
    }

    /// The agent is still the one that the message is for, in the same
    /// conversation, and asks nothing.
    fn is_same_agent(&self, pane: &PaneKey, then: &worker::Row) -> bool {
        let now = self.panes.get(pane).and_then(|view| self.agent_row(view));
        let session = |row: &worker::Row| row.session.as_ref().map(|s| s.address.clone());
        now.is_some_and(|now| {
            now.backend == then.backend
                && now.process == then.process
                && session(now) == session(then)
                && now.shown != Some(Shown::List)
                && !now.session.as_ref().is_some_and(waiting)
        })
    }
}

#[cfg(all(test, feature = "ui-test-support"))]
mod tests {
    use super::{Addressee, Cell, Left, Letter, Rc, ANOTHER};
    use crate::workspace::chrome::view_tests::with_view;
    use crate::workspace::command_tests::{attached_model, open_chat, setup, update, Cli};

    /// A message waits for the user or for a picture. Whoever has begun
    /// another conversation meanwhile does not get it.
    #[test]
    fn a_message_reaches_only_the_conversation_that_it_was_written_for() {
        with_view(|window, view| {
            let mut receiver = setup(window, &view, attached_model());
            let mut cli = Cli::default();
            let (_panel, terminal, _requests) = open_chat(window, &view, &mut receiver, &mut cli);
            let pane = update(window, &view, |w, _, _| {
                w.panes.keys().next().unwrap().clone()
            });
            let to = update(window, &view, |w, _, cx| w.addressee(&pane, cx)).unwrap();
            assert!(to.session.is_some());
            let new = Addressee {
                session: None,
                ..to.clone()
            };
            // Nobody has said anything in this one, so it has just got its name.
            let named = Addressee {
                is_blank: true,
                ..to.clone()
            };
            assert!(named.is_still(&new) && !to.is_still(&new));
            let another = Addressee {
                session: Some("claude:another".parse().unwrap()),
                ..to.clone()
            };
            let of_another_agent = Addressee {
                cli: "codex".into(),
                ..to.clone()
            };
            for (to, expected) in [
                (Some(another), Err(ANOTHER.into())),
                (Some(of_another_agent), Err(ANOTHER.into())),
                // An earlier conversation has been taken up instead.
                (Some(new), Err(ANOTHER.into())),
                (Some(to), Ok(())),
                // There was no agent to be seen yet.
                (None, Ok(())),
            ] {
                let letter = Letter {
                    pane: pane.clone(),
                    to,
                    text: "Schau mal".into(),
                    picture: None,
                    begun: Rc::default(),
                    waits: Rc::new(|_| false),
                };
                let begun = letter.begun.clone();
                let mut sent = update(window, &view, |w, window, cx| {
                    w.message_agent(letter, window, cx)
                });
                for _ in 0..40 {
                    cli.run(window, &mut receiver, &terminal);
                    window.run_until_parked();
                }
                let sent = futures::FutureExt::now_or_never(&mut sent);
                assert_eq!(begun.get(), expected.is_ok());
                assert_eq!(sent, Some(expected));
            }
            assert_eq!(cli.sent, ["Schau mal", "Schau mal"]);
        });
    }

    /// It can be taken back as long as nothing of it is in the terminal, also
    /// where its connection has ended meanwhile, and once more on the next try.
    #[test]
    fn a_message_has_begun_with_what_it_has_left_behind() {
        with_view(|window, view| {
            let mut receiver = setup(window, &view, attached_model());
            let mut cli = Cli::default();
            let (panel, ..) = open_chat(window, &view, &mut receiver, &mut cli);
            let begun = Rc::new(Cell::new(true));
            let _sent = update(window, &view, |w, window, cx| {
                let letter = Letter {
                    pane: w.panes.keys().next().unwrap().clone(),
                    to: None,
                    text: "Schau mal".into(),
                    picture: None,
                    begun: begun.clone(),
                    waits: Rc::new(|_| false),
                };
                w.message_agent(letter, window, cx)
            });
            for (left, has_begun) in [
                (Left::Nothing, false),
                (Left::Keys, true),
                (Left::Nothing, true),
                (Left::Enter, true),
                (Left::Nothing, true),
            ] {
                window.update(|window, cx| {
                    panel.update(cx, |panel, cx| panel.loses(left, window, cx));
                });
                assert_eq!(begun.get(), has_begun, "{left:?}");
            }
        });
    }
}
