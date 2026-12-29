//! What a chat shows and sends from the loss of its host to its return.
use super::{mpsc, worker, Address, Arc, AuthorKind, ConversationRole, Entry, Panel, Uuid};
use crate::terminal::Terminal;
use crate::workspace::agent::{fixture_process, helper::NEXT};
use crate::workspace::chrome::view_tests::{click, with_view};
use crate::workspace::command_tests::{agent_model, copy_picture, found, pass, setup, update, Cli};
use crate::workspace::{Command, WorkerCommand, Workspace};
use gpui_kit::{Entity, VisualTestContext, WindowVisibility};
use splitty_client_core::appearance::test_support::{settings_snapshot, Availability};
use splitty_client_core::native_workspace::FileUpdate;
use splitty_client_core::workspace::{SourceId, SourceToken, WindowId, WindowWorkspace};
use std::sync::atomic::{AtomicBool, Ordering};
use worker::{Frame, Hub, Index, Request, Row, Script, Shown, View};

/// The shell of the terminal.
const SHELL: u32 = 40;

/// A window with one terminal, in which an agent runs, on a host that says
/// only what a test has it say.
struct Lab {
    model: WindowWorkspace,
    id: SourceId,
    commands: mpsc::Receiver<WorkerCommand>,
    cli: Cli,
    /// The helper that reads the conversations, and what the chat has with it.
    script: Option<Script>,
    host: Option<View>,
    /// What the helper knows about the conversation.
    frame: Frame,
}

impl Lab {
    /// The strip above the terminal shows its agent.
    fn new(window: &mut VisualTestContext, view: &Entity<Workspace>) -> Self {
        let (hub, script) = Hub::scripted();
        let mut model = WindowWorkspace::new(Uuid::new_v4());
        let fixture = model.ui_test_remote_agent_fixture("vm1", SHELL, hub);
        let (screen, terminal) = fixture.unwrap();
        model.select(model.lifecycle_token(), &screen).unwrap();
        let id = terminal.source_token().source_id();
        Self::with(model, id, script, window, view)
    }

    fn with(
        model: WindowWorkspace,
        id: SourceId,
        script: Script,
        window: &mut VisualTestContext,
        view: &Entity<Workspace>,
    ) -> Self {
        let commands = setup(window, view, model.projection(WindowId::FIRST).unwrap());
        let mut frame = Frame::default();
        found(&mut frame);
        let address = frame.sessions[0].address.clone();
        let author = agentctl_protocol::Author::new(AuthorKind::Assistant, true);
        let mut answer = Entry::new("answer", address, author, "The result");
        answer.role = Some(ConversationRole::Assistant);
        frame.entries = vec![answer];
        let mut lab = Self {
            model,
            id,
            commands,
            cli: Cli::default(),
            script: Some(script),
            host: None,
            frame,
        };
        let terminal = lab.terminal(window, view);
        lab.cli.paint(window, &terminal);
        lab.overview(window, true);
        assert!(shows(window, "agent-strip"));
        lab
    }

    /// With the chat of the agent in place of its terminal.
    fn open(window: &mut VisualTestContext, view: &Entity<Workspace>) -> Self {
        let mut lab = Self::new(window, view);
        lab.enter(window);
        lab
    }

    fn enter(&mut self, window: &mut VisualTestContext) {
        click(window, "agent-toggle");
        self.answers(window, |_| {});
        // The line is read a moment later.
        pass(window, 100);
        assert!(shows(window, "agent-body-answer"));
        assert!(shows(window, "agent-state-Ready"));
    }

    fn show(&self, window: &mut VisualTestContext, view: &Entity<Workspace>) {
        let model = self.model.projection(WindowId::FIRST).unwrap();
        update(window, view, |w, window, cx| w.reconcile(model, window, cx));
        pass(window, 0);
    }

    fn terminal(
        &self,
        window: &mut VisualTestContext,
        view: &Entity<Workspace>,
    ) -> Entity<Terminal> {
        update(window, view, |w, _, _| {
            w.panes.values().next().unwrap().terminal.clone()
        })
    }

    fn chat(
        &self,
        window: &mut VisualTestContext,
        view: &Entity<Workspace>,
    ) -> Option<Entity<Panel>> {
        update(window, view, |w, _, _| {
            w.panes.values().next().unwrap().agent.clone()
        })
    }

    /// Whoever has connected to the helper since the last look.
    fn listens(&mut self) -> bool {
        let new = self.script.as_mut().and_then(Script::view);
        let found = new.is_some();
        self.host = new.or(self.host.take());
        found
    }

    /// The helper names the agent of the terminal, or none.
    fn overview(&mut self, window: &mut VisualTestContext, agent: bool) {
        self.listens();
        let script = self.script.as_ref().unwrap();
        let (query, index) = script.overviews.last().expect("nobody asks");
        let row = |tab: &worker::Tab| Row {
            tab: tab.clone(),
            shown: self.frame.shown,
            compare: false,
            interactive: true,
            fresh: Some(false),
            process: self.frame.process.clone(),
            backend: "claude".into(),
            session: self.frame.sessions.first().cloned(),
            preview: None,
            at: None,
        };
        let tabs = query.borrow().tabs.clone();
        let rows = tabs.iter().filter(|_| agent).map(row).collect();
        index.send_replace(Arc::new(Index {
            ready: true,
            failed: false,
            rows,
        }));
        pass(window, 0);
    }

    /// The helper tells the chat what it knows, with this difference.
    fn answers(&mut self, window: &mut VisualTestContext, change: impl FnOnce(&mut Frame)) {
        self.listens();
        let mut frame = self.frame.clone();
        change(&mut frame);
        let host = self.host.as_ref().expect("no chat has asked");
        host.frames.send_replace(Arc::new(frame));
        pass(window, 0);
    }

    /// The connection ends, and its helper with it.
    fn lose(&mut self, window: &mut VisualTestContext, view: &Entity<Workspace>) {
        (self.script, self.host) = (None, None);
        window.run_until_parked();
        self.model.ui_test_reconnecting(self.id).unwrap();
        self.show(window, view);
    }

    /// The host is connected again and has told its Screens.
    fn returns(&mut self, window: &mut VisualTestContext, view: &Entity<Workspace>) {
        self.reach();
        self.show(window, view);
        self.tell_screens();
        self.show(window, view);
        assert!(!self.listens(), "its terminal is not there yet");
    }

    fn reach(&mut self) {
        self.model.ui_test_reached(self.id).unwrap();
        let (hub, script) = Hub::scripted();
        self.script = Some(script);
        self.model.ui_test_agents(self.id, Some(hub));
    }

    fn tell_screens(&mut self) {
        let screens: [(&str, &[&str]); 1] = [("work", &["p0"])];
        self.model.ui_test_screens_back(self.id, &screens).unwrap();
    }

    /// The window hears of the loss and of the return at the same time.
    fn is_replaced(&mut self, window: &mut VisualTestContext, view: &Entity<Workspace>) {
        self.model.ui_test_reconnecting(self.id).unwrap();
        self.host = None;
        self.reach();
        self.tell_screens();
        self.show(window, view);
        self.attaches(window, view, SHELL);
        assert!(self.listens());
    }

    /// The terminal is there as well, with this shell.
    fn attaches(&mut self, window: &mut VisualTestContext, view: &Entity<Workspace>, shell: u32) {
        let terminal = self.terminal(window, view);
        let screen = format!("\x1b[?2004h{}", self.cli.screen());
        window.update(|window, cx| {
            terminal.update(cx, |terminal, cx| {
                terminal.begin_snapshot(80, 24, true, false);
                terminal.snapshot_chunk(screen.as_bytes());
                terminal.finish_snapshot(window, cx);
            });
        });
        // Another terminal can be attached in between.
        self.show(window, view);
        self.model.ui_test_attach(self.id, "s-p0", shell).unwrap();
        self.show(window, view);
        pass(window, 100);
    }

    fn comes_back(&mut self, window: &mut VisualTestContext, view: &Entity<Workspace>) {
        self.returns(window, view);
        self.attaches(window, view, SHELL);
        assert!(self.listens());
        assert_eq!(self.host.as_ref().unwrap().shell, Some(SHELL));
    }

    /// The terminal has another CLI than Claude Code.
    fn runs(&mut self, cli: &str, window: &mut VisualTestContext, terminal: &Entity<Terminal>) {
        let session = &mut self.frame.sessions[0];
        session.address = Address::new(cli, "chat").unwrap();
        (session.backend, session.id) = (cli.into(), "chat".into());
        self.frame.entries.clear();
        found(&mut self.frame);
        match cli {
            "codex" => self.cli.codex = true,
            _ => self.cli.marker = Some('>'),
        }
        self.cli.paint(window, terminal);
        self.answers(window, |_| {});
        pass(window, 500);
    }

    /// What was typed into the terminal and has not arrived yet.
    fn typed(&mut self) -> Vec<Vec<u8>> {
        let sent = std::iter::from_fn(|| self.commands.try_recv().ok());
        let typed = sent.filter_map(|command| match command.kind() {
            Command::Input { bytes, .. } => Some(bytes.to_vec()),
            _ => None,
        });
        typed.collect()
    }

    /// Nothing arrives anywhere for so many seconds.
    fn stands_still(&self, window: &mut VisualTestContext, seconds: usize) {
        for _ in 0..seconds * 100 {
            let step = std::time::Duration::from_millis(10);
            window.executor().advance_clock(step);
            window.run_until_parked();
        }
    }

    /// Lets the CLI and the chat react to each other. The answer is what the
    /// window has asked for besides.
    fn run(
        &mut self,
        window: &mut VisualTestContext,
        view: &Entity<Workspace>,
    ) -> Vec<WorkerCommand> {
        let terminal = self.terminal(window, view);
        let mut others = Vec::new();
        for _ in 0..3 {
            pass(window, 0);
            others.extend(self.cli.run(window, &mut self.commands, &terminal));
        }
        others
    }
}

/// The CLI is about to draw its screen again.
fn clear(window: &mut VisualTestContext, terminal: &Entity<Terminal>) {
    window.update(|_, cx| {
        let gone = b"\x1b[2J\x1b[H";
        terminal.update(cx, |terminal, cx| terminal.feed(gone, false, cx));
    });
}

fn shows(window: &mut VisualTestContext, selector: &'static str) -> bool {
    window.update(|window, cx| window.draw(cx).clear(cx));
    window.debug_bounds(selector).is_some()
}

/// What stands in the composer, and what the chat says.
fn words(window: &mut VisualTestContext, chat: &Entity<Panel>) -> (String, String) {
    window.update(|_, cx| {
        let chat = chat.read(cx);
        (chat.draft_text(cx).to_string(), chat.notice().to_owned())
    })
}

/// A loss that is over at once shows nowhere. Later the header has a word for
/// it. The page stays until the host knows as much as the chat does.
#[test]
fn a_chat_keeps_its_page_until_its_host_knows_as_much() {
    with_view(|window, view| {
        let mut lab = Lab::open(window, &view);
        let chat = lab.chat(window, &view).unwrap();
        window.simulate_keystrokes("o n e");
        lab.lose(window, &view);
        assert!(shows(window, "agent-body-answer"));
        assert!(shows(window, "agent-state-Ready"));
        pass(window, 600);
        assert!(shows(window, "agent-body-answer"));
        let away = "agent-state-Reconnecting…";
        assert!(shows(window, away));
        window.simulate_keystrokes("space t w o");

        lab.comes_back(window, &view);
        let unready: [fn(&mut Frame); 4] = [
            |frame| *frame = Frame::default(),
            |frame| {
                frame.shown = Some(Shown::Unclear);
                (frame.target, frame.entries) = (None, Vec::new());
            },
            |frame| {
                frame.history_read = Some(false);
                frame.entries.clear();
            },
            |frame| frame.resume_sequence = Some(1),
        ];
        for (index, change) in unready.into_iter().enumerate() {
            lab.answers(window, change);
            assert!(shows(window, "agent-body-answer"), "{index}");
            assert!(shows(window, away), "{index}");
        }
        lab.answers(window, |frame| {
            let mut next = frame.entries[0].clone();
            next.id = "next".into();
            frame.entries.push(next);
        });
        assert!(shows(window, "agent-body-next"));
        assert!(shows(window, "agent-state-Ready"));
        assert_eq!(lab.chat(window, &view), Some(chat.clone()));
        assert_eq!(words(window, &chat), ("one two".into(), "".into()));
        assert!(lab.cli.keys.is_empty() && lab.cli.sent.is_empty());
    });
}

/// The host needs a moment after its return as well, and that has a patience
/// of its own.
#[test]
fn a_short_loss_shows_nowhere() {
    with_view(|window, view| {
        let mut lab = Lab::open(window, &view);
        lab.lose(window, &view);
        pass(window, 400);
        lab.comes_back(window, &view);
        pass(window, 300);
        assert!(shows(window, "agent-state-Ready"));
        lab.answers(window, |_| {});
        pass(window, 5000);
        assert!(shows(window, "agent-state-Ready"));
    });
}

/// A host that cannot tell which conversation it is has two seconds. Then the
/// chat says that nobody knows.
#[test]
fn a_page_goes_when_its_host_does_not_find_the_conversation_again() {
    with_view(|window, view| {
        let mut lab = Lab::open(window, &view);
        lab.lose(window, &view);
        lab.comes_back(window, &view);
        lab.answers(window, |frame| {
            frame.shown = Some(Shown::Unclear);
            (frame.target, frame.entries) = (None, Vec::new());
        });
        assert!(shows(window, "agent-body-answer"));
        pass(window, 2000);
        assert!(!shows(window, "agent-body-answer"));
    });
}

/// What its user has chosen and what it can show is known to the chat alone.
/// The next connection hears about it again.
#[test]
fn a_chat_asks_the_next_connection_for_what_its_user_has_chosen() {
    with_view(|window, view| {
        let mut lab = Lab::open(window, &view);
        let own = lab.frame.sessions[0].address.clone();
        lab.frame.target = Some(worker::Target::manual(own.clone()));
        lab.answers(window, |_| {});
        // The drawer closes first.
        pass(window, 1000);
        click(window, "agent-activity");
        lab.lose(window, &view);
        lab.comes_back(window, &view);
        let host = lab.host.as_mut().unwrap();
        let facts = host.facts.borrow().clone();
        assert!(facts.is_some_and(|facts| facts.files && facts.writing));
        let requests = &mut host.requests;
        let asked: Vec<_> = std::iter::from_fn(|| requests.try_recv().ok()).collect();
        let chosen = |request: &Request| matches!(request, Request::Choose(Some(a)) if *a == own);
        assert!(asked.iter().any(chosen));
        let details = |request: &Request| matches!(request, Request::Details(true));
        assert!(asked.iter().any(details));
        // Until then the host shows what it takes for the conversation.
        lab.answers(window, |frame| {
            let other = Address::new("claude", "other").unwrap();
            frame.target = Some(worker::Target::manual(other));
            frame.entries.clear();
        });
        assert!(shows(window, "agent-body-answer"));
    });
}

/// What reads the conversations of a host is a part of the connection. It can
/// end before the window hears that the connection has, so the chat waits a
/// moment, unless the connection has given it up. After that nobody follows
/// until the next one.
#[test]
fn a_chat_says_that_its_host_reads_no_conversations_any_more() {
    for given_up in [false, true] {
        with_view(|window, view| {
            let mut lab = Lab::open(window, &view);
            let chat = lab.chat(window, &view).unwrap();
            let missing = "agent-state-Not up to date";
            if given_up {
                window.simulate_keystrokes("h i");
                lab.model.ui_test_agents(lab.id, None);
                lab.show(window, &view);
                assert!(shows(window, missing));
                window.simulate_keystrokes("enter");
            } else {
                (lab.script, lab.host) = (None, None);
                pass(window, 0);
                window.simulate_keystrokes("h i enter");
                pass(window, 900);
                assert!(!shows(window, missing));
                assert_eq!(words(window, &chat), Default::default());
                pass(window, 200);
            }
            assert_eq!(lab.chat(window, &view), Some(chat.clone()));
            assert!(shows(window, missing) && shows(window, "agent-body-answer"));
            assert!(
                !shows(window, "agent-try-again"),
                "there is nothing to start"
            );
            let notice = "Not sent. Chat history is unavailable. The terminal works.";
            assert_eq!(words(window, &chat), ("hi".into(), notice.into()));
            lab.lose(window, &view);
            lab.comes_back(window, &view);
            lab.answers(window, |_| {});
            assert!(shows(window, "agent-state-Ready"));
            assert_eq!(words(window, &chat), ("hi".into(), "".into()));
        });
    }
}

/// Enter counts while the host is away. The message goes out once, after the
/// check, also when the host was lost again before that.
#[test]
fn a_message_for_an_absent_host_goes_out_once_after_its_return() {
    for losses in 1..=2 {
        with_view(|window, view| {
            let mut lab = Lab::open(window, &view);
            let chat = lab.chat(window, &view).unwrap();
            for loss in 0..losses {
                lab.lose(window, &view);
                pass(window, 700);
                if loss == 0 {
                    window.simulate_keystrokes("h i enter");
                }
                lab.run(window, &view);
                assert_eq!(words(window, &chat), Default::default());
                assert!(shows(window, "agent-pending"));
                let waits = "agent-message-Goes out when the connection is back";
                assert!(shows(window, waits));
                lab.comes_back(window, &view);
                lab.run(window, &view);
                assert!(!shows(window, waits));
                assert!(lab.cli.keys.is_empty(), "the host has not answered yet");
            }
            lab.answers(window, |_| {});
            lab.run(window, &view);
            assert_eq!(lab.cli.sent, ["hi"]);
            lab.answers(window, |frame| frame.usage = Some("more".into()));
            lab.run(window, &view);
            assert_eq!(lab.cli.sent, ["hi"], "once");
        });
    }
}

/// The next helper has no numbers yet, and asks the CLI for some seconds. Those
/// from before the loss stay until then.
#[test]
fn the_usage_limits_stay_until_the_host_has_new_ones() {
    with_view(|window, view| {
        let mut lab = Lab::open(window, &view);
        let limits = |used: Option<u8>| {
            let short = |used| worker::LimitWindow {
                minutes: Some(300),
                used,
                ..Default::default()
            };
            Some(worker::Limits {
                windows: used.map(short).into_iter().collect(),
                asking: used.is_none(),
                ..Default::default()
            })
        };
        let shown = |window: &mut VisualTestContext| {
            let all: [&'static str; 2] = ["5h 12%", "5h 34%"];
            all.into_iter().find(|used| shows(window, used))
        };
        update(window, &view, |workspace, window, cx| {
            let owner = workspace.lifecycle_token().unwrap().connection_id();
            let settings = settings_snapshot(owner, 1, Availability::Full);
            workspace.apply_appearance(&settings, window, cx);
        });
        // They are of interest only where somebody sees them.
        window.simulate_visibility_change(WindowVisibility::Visible);
        window.update(|window, _| window.activate_window());
        pass(window, 2000);
        lab.answers(window, |frame| frame.limits = limits(Some(12)));
        assert_eq!(shown(window), Some("5h 12%"));
        lab.lose(window, &view);
        pass(window, 5000);
        assert_eq!(shown(window), Some("5h 12%"));
        lab.comes_back(window, &view);
        assert_eq!(shown(window), Some("5h 12%"));
        lab.answers(window, |frame| frame.limits = limits(None));
        assert_eq!(shown(window), Some("5h 12%"));
        let requests = &mut lab.host.as_mut().unwrap().requests;
        let mut asked = std::iter::from_fn(|| requests.try_recv().ok());
        assert!(asked.any(|request| matches!(request, Request::Limits(false))));
        lab.answers(window, |frame| frame.limits = limits(Some(34)));
        assert_eq!(shown(window), Some("5h 34%"));
        lab.answers(window, |frame| frame.limits = limits(None));
        assert_eq!(shown(window), None, "the old ones are forgotten");
    });
}

/// Its writer can be elsewhere by then.
#[test]
fn a_message_for_an_absent_host_goes_out_while_nobody_looks() {
    with_view(|window, view| {
        let mut lab = Lab::open(window, &view);
        lab.lose(window, &view);
        window.simulate_keystrokes("h i enter");
        update(window, &view, |w, window, cx| w.show_settings(window, cx));
        pass(window, 0);
        lab.comes_back(window, &view);
        lab.answers(window, |_| {});
        lab.run(window, &view);
        assert_eq!(lab.cli.sent, ["hi"]);
    });
}

type Upload = (Option<SourceToken>, Uuid);

/// The pictures that the window sends to the host.
fn uploads(commands: Vec<WorkerCommand>) -> Vec<Upload> {
    let ids = commands.iter().filter_map(|command| match command.kind() {
        Command::StoreFiles { request_id, .. } => Some((command.source_token(), *request_id)),
        _ => None,
    });
    ids.collect()
}

fn send_a_picture(window: &mut VisualTestContext) {
    copy_picture(window);
    window.simulate_keystrokes("secondary-v");
    pass(window, 0);
    window.simulate_keystrokes("h i enter");
}

/// The host has the one picture of this message.
fn stores(window: &mut VisualTestContext, view: &Entity<Workspace>, upload: &[Upload]) {
    let [(Some(source), request_id)] = *upload else {
        panic!("one upload: {upload:?}");
    };
    update(window, view, |w, window, cx| {
        let paths = vec!["/tmp/a.png".into()];
        let stored = FileUpdate::Stored {
            source,
            request_id,
            paths,
        };
        w.file_update(stored, window, cx);
    });
}

/// They would not reach the host any sooner.
#[test]
fn the_pictures_of_a_message_wait_for_its_host() {
    for while_away in [true, false] {
        with_view(|window, view| {
            let mut lab = Lab::open(window, &view);
            lab.lose(window, &view);
            if while_away {
                send_a_picture(window);
                assert_eq!(uploads(lab.run(window, &view)), []);
                assert!(shows(window, "agent-pending"));
                pass(window, 30_000);
            }
            lab.comes_back(window, &view);
            if !while_away {
                send_a_picture(window);
            }
            let unconfirmed = uploads(lab.run(window, &view));
            assert_eq!(unconfirmed, [], "nobody has confirmed it");
            lab.answers(window, |_| {});
            let upload = uploads(lab.run(window, &view));
            assert_eq!(upload.len(), 1);
            assert_eq!(upload[0].0, lab.model.execution_token(lab.id));
            // Its minute stands still until they are there.
            pass(window, 50_000);
            lab.run(window, &view);
            assert!(lab.cli.keys.is_empty(), "it does not go without them");
            stores(window, &view, &upload);
            assert_eq!(uploads(lab.run(window, &view)), []);
            assert_eq!(lab.cli.keys[0], b"\x1b[200~/tmp/a.png\x1b[201~");
            assert_eq!(lab.cli.sent, ["[Image #1] hi"]);
        });
    }
}

/// The host has the picture, but the CLI may not.
#[test]
fn a_message_with_a_picture_begins_anew_in_an_empty_line() {
    for arrives in [false, true] {
        with_view(|window, view| {
            let mut lab = Lab::open(window, &view);
            let chat = lab.chat(window, &view).unwrap();
            send_a_picture(window);
            let upload = uploads(lab.run(window, &view));
            stores(window, &view, &upload);
            pass(window, 100);
            let picture = b"\x1b[200~/tmp/a.png\x1b[201~";
            let typed = lab.typed();
            assert_eq!(typed, [picture]);
            if arrives {
                lab.cli.take(&typed[0]);
            }
            lab.lose(window, &view);
            lab.comes_back(window, &view);
            lab.answers(window, |_| {});
            lab.cli.keys.clear();
            assert_eq!(uploads(lab.run(window, &view)), [], "the host has it");
            if arrives {
                assert!(lab.cli.keys.is_empty());
                assert_eq!(words(window, &chat).1, UNSENT);
            } else {
                assert_eq!(lab.cli.keys, [&picture[..], b" hi", b"\r"]);
                assert_eq!(lab.cli.sent, ["[Image #1] hi"]);
            }
        });
    }
}

/// The terminal behind the chat is a click away, also while the host is.
#[test]
fn a_chat_and_its_terminal_change_places_while_their_host_is_away() {
    with_view(|window, view| {
        let mut lab = Lab::open(window, &view);
        let chat = lab.chat(window, &view);
        window.simulate_keystrokes("o n e");
        lab.lose(window, &view);
        for shown in [false, true] {
            update(window, &view, |w, window, cx| {
                w.toggle_focused_agent(window, cx)
            });
            pass(window, 1000);
            assert_eq!(shows(window, "agent-panel"), shown);
            assert_eq!(shows(window, "agent-strip"), !shown);
        }
        lab.comes_back(window, &view);
        lab.answers(window, |_| {});
        assert_eq!(lab.chat(window, &view), chat);
        assert_eq!(words(window, &chat.unwrap()).0, "one");
    });
}

/// Where the terminal shows something else by then, or it took too long, the
/// message is in the composer again.
#[test]
fn a_message_for_an_absent_host_comes_back_when_something_has_changed() {
    let changes = ["conversation", "process", "question", "late", "offline"];
    let begun = [false, true].map(|begun| changes.map(|change| (change, begun)));
    for (change, begun) in begun.into_iter().flatten() {
        with_view(|window, view| {
            let mut lab = Lab::open(window, &view);
            let chat = lab.chat(window, &view).unwrap();
            if !begun {
                lab.lose(window, &view);
            }
            window.simulate_keystrokes("h i enter");
            if begun {
                pass(window, 100);
                assert_eq!(lab.typed(), [b"hi"]);
                lab.lose(window, &view);
                pass(window, 100);
            }
            assert_eq!(words(window, &chat), Default::default());
            match change {
                "late" => pass(window, 60_000),
                "offline" => {
                    lab.model.ui_test_offline(lab.id).unwrap();
                    lab.show(window, &view);
                    assert!(shows(window, "agent-state-Offline"));
                }
                _ => {
                    lab.cli.dialog = (change == "question").then_some("Allow it?");
                    lab.comes_back(window, &view);
                    lab.answers(window, |frame| match change {
                        "conversation" => {
                            let other = Address::new("claude", "other").unwrap();
                            frame.sessions[0].address = other.clone();
                            frame.sessions[0].id = "other".into();
                            frame.entries.clear();
                            found(frame);
                        }
                        "process" => {
                            frame.process = Some(fixture_process(456));
                        }
                        _ => {}
                    });
                    pass(window, 1000);
                }
            }
            lab.run(window, &view);
            assert!(lab.cli.keys.is_empty(), "{change}");
            let (text, notice) = words(window, &chat);
            assert_eq!(text, "hi", "{change}");
            assert!(notice.starts_with("Not sent."), "{change}: {notice}");
            if change == "offline" {
                window.simulate_keystrokes("enter");
                assert_eq!(words(window, &chat), (text, notice), "nobody takes it");
                lab.model.retry(lab.id).unwrap();
                lab.show(window, &view);
                assert!(shows(window, "agent-state-Reconnecting…"));
                lab.comes_back(window, &view);
                lab.answers(window, |_| {});
                assert_eq!(words(window, &chat), ("hi".into(), "".into()));
            }
            if change == "late" {
                lab.comes_back(window, &view);
                lab.answers(window, |_| {});
                window.simulate_keystrokes("enter");
                lab.run(window, &view);
                // A part of one that had begun can stand in the line.
                let sent = if begun { &[][..] } else { &["hi"] };
                assert_eq!(lab.cli.sent, sent, "Enter alone");
            }
        });
    }
}

const UNSENT: &str = "Not sent. Check the input line in the terminal.";

/// Into an empty line a message is typed once more. Nobody can tell whose text
/// another line holds, so then it comes back, and it is up to its user.
#[test]
fn a_message_whose_connection_ends_before_enter_needs_an_empty_line() {
    let long = "It has two parts. ".repeat(9);
    for (cli, line) in [
        ("claude", "empty"),
        ("claude", "empty, at once"),
        ("claude", "empty, and hidden at first"),
        ("codex", "empty"),
        ("agy", "empty"),
        ("claude", "the beginning"),
        ("claude", "all of it"),
        ("claude", "a draft of somebody"),
        ("claude", "a draft behind a slow cursor"),
    ] {
        with_view(|window, view| {
            let mut lab = Lab::open(window, &view);
            let chat = lab.chat(window, &view).unwrap();
            let terminal = lab.terminal(window, &view);
            // The stand-in wraps no text as Codex does.
            let message = if cli == "codex" {
                "hi"
            } else {
                long.trim_end()
            };
            if cli != "claude" {
                lab.runs(cli, window, &terminal);
            }
            window.simulate_input(message);
            window.simulate_keystrokes("enter");
            pass(window, 100);
            let typed = lab.typed();
            assert_eq!(typed.len(), 1, "a text without Enter");
            match line {
                "the beginning" => lab.cli.take(&typed[0]),
                "all of it" => lab.cli.draft = message.into(),
                "a draft of somebody" => lab.cli.draft = "It".into(),
                "a draft behind a slow cursor" => {
                    lab.cli.draft = "private".into();
                    lab.cli.home = true;
                }
                _ => {}
            }
            let stands = lab.cli.draft.clone();
            if line.ends_with("at once") {
                lab.is_replaced(window, &view);
            } else {
                lab.lose(window, &view);
                pass(window, 600);
                let waits = "agent-message-Goes out when the connection is back";
                assert!(shows(window, waits), "{line}");
                lab.comes_back(window, &view);
            }
            if line.ends_with("hidden at first") {
                clear(window, &terminal);
            }
            lab.answers(window, |_| {});
            if line.ends_with("hidden at first") {
                pass(window, 100);
                lab.cli.paint(window, &terminal);
            }
            if lab.cli.home {
                pass(window, 500);
                assert_eq!(lab.typed(), [b"\x05"], "is it a hint?");
                lab.cli.take(b"\x05");
                lab.cli.paint(window, &terminal);
            }
            lab.cli.keys.clear();
            lab.run(window, &view);
            if stands.is_empty() {
                assert_eq!(lab.cli.sent, [message], "{cli} {line}");
                assert_eq!(lab.cli.draft, "", "{cli} {line}");
                assert_eq!(words(window, &chat), Default::default(), "{line}");
                return;
            }
            assert!(lab.cli.keys.is_empty(), "{line}: {:?}", lab.cli.keys);
            let returned = (message.to_owned(), UNSENT.to_owned());
            assert_eq!(words(window, &chat), returned, "{line}");
            window.simulate_keystrokes("enter");
            lab.run(window, &view);
            assert!(lab.cli.sent.is_empty(), "{line}: Enter alone sends nothing");
            click(window, "agent-send");
            lab.run(window, &view);
            assert_eq!(lab.cli.sent, [message], "{line}");
            assert_eq!(lab.cli.draft, stands, "{line}: it is back");
        });
    }
}

/// Claude Code has room for one draft that is put aside, and Codex quits when
/// the key for that meets an empty line. So neither happens twice by itself.
#[test]
fn a_draft_that_was_put_aside_outlasts_the_next_attempt() {
    for cli in ["claude", "codex"] {
        with_view(|window, view| {
            let mut lab = Lab::open(window, &view);
            let chat = lab.chat(window, &view).unwrap();
            let terminal = lab.terminal(window, &view);
            if cli == "codex" {
                lab.runs(cli, window, &terminal);
            }
            lab.cli.draft = "private".into();
            lab.cli.paint(window, &terminal);
            window.simulate_keystrokes("h i enter");
            pass(window, 100);
            let aside = lab.typed();
            assert_eq!(aside.len(), 1);
            if cli == "claude" {
                lab.cli.take(&aside[0]);
                lab.cli.paint(window, &terminal);
                pass(window, 100);
                let text = lab.typed();
                assert_eq!(text, [b"hi"]);
                lab.cli.take(&text[0]);
            }
            lab.lose(window, &view);
            lab.comes_back(window, &view);
            lab.answers(window, |_| {});
            lab.cli.keys.clear();
            lab.run(window, &view);
            assert!(lab.cli.keys.is_empty(), "{cli}: {:?}", lab.cli.keys);
            assert_eq!(words(window, &chat).1, UNSENT, "{cli}");
            if cli == "codex" {
                lab.cli.take(&aside[0]);
                assert!(!lab.cli.has_quit);
                return;
            }
            click(window, "agent-send");
            lab.run(window, &view);
            assert!(lab.cli.keys.is_empty(), "{:?}", lab.cli.keys);
            let line = (&*lab.cli.draft, &*lab.cli.stash);
            assert_eq!(line, ("hi", "private"));
            let notice = words(window, &chat).1;
            assert!(notice.starts_with("Not sent. The terminal has text"));
        });
    }
}

/// The text of a lost connection stands in the line for every window. Only the
/// same words say that somebody has sent it.
#[test]
fn a_message_that_somebody_else_has_sent_meanwhile_does_not_go_out() {
    for (sent, late) in [("go on?", false), ("go on?", true), ("Go on!", false)] {
        with_view(|window, view| {
            let mut lab = Lab::open(window, &view);
            let terminal = lab.terminal(window, &view);
            window.simulate_input("go on?");
            window.simulate_keystrokes("enter");
            pass(window, 100);
            assert_eq!(lab.typed().len(), 1);
            lab.lose(window, &view);
            lab.comes_back(window, &view);
            if late {
                // It is in the line once more and rests there.
                lab.answers(window, |_| {});
                pass(window, 100);
                assert_eq!(lab.typed(), [b"go on?"]);
                lab.cli.draft = "go on?".into();
                lab.cli.paint(window, &terminal);
                pass(window, 100);
            }
            lab.answers(window, |frame| {
                let address = frame.sessions[0].address.clone();
                let author = agentctl_protocol::Author::new(AuthorKind::Human, true);
                let mut sent = Entry::new("sent", address, author, sent);
                sent.role = Some(ConversationRole::User);
                frame.entries.push(sent);
            });
            lab.run(window, &view);
            if sent == "go on?" {
                assert!(lab.cli.keys.is_empty(), "{late}: {:?}", lab.cli.keys);
                assert!(!shows(window, "agent-pending"));
            } else {
                assert_eq!(lab.cli.sent, ["go on?"]);
            }
        });
    }
}

/// After Enter an empty line tells that a message has arrived. Nobody knows
/// what another Enter would meet, so anything else needs a click.
#[test]
fn a_message_whose_connection_ends_after_enter_arrives_once() {
    for case in [
        "it has arrived",
        "it has arrived, and waits",
        "it has arrived, and the line is hidden at first",
        "it has arrived, and the line is empty and hidden at first",
        "it has arrived, but a draft is back",
        "it has arrived, but somebody types",
        "it has not arrived",
        "it has not arrived, and the cursor stands before it",
        "it has not arrived, and the line is hidden at first",
        "it has not arrived, and the line is empty at first",
        "it has not arrived, and the line is hidden and empty at first",
        "it has not arrived, and the line is empty and hidden at first",
        "it has not arrived within a minute",
        "it arrives after the return",
        "it arrives after two losses",
    ] {
        with_view(|window, view| {
            let mut lab = Lab::open(window, &view);
            let chat = lab.chat(window, &view).unwrap();
            let terminal = lab.terminal(window, &view);
            window.simulate_keystrokes("h i enter");
            pass(window, 100);
            for bytes in lab.typed() {
                lab.cli.take(&bytes);
            }
            lab.cli.paint(window, &terminal);
            pass(window, 100);
            let pressed = lab.typed();
            assert_eq!(pressed, [b"\r"], "{case}");
            if case.starts_with("it has arrived") {
                lab.cli.take(&pressed[0]);
            }
            let behind = match case {
                "it has arrived, and waits" => Some("Press up to edit queued messages"),
                "it has arrived, but a draft is back" => Some("private"),
                "it has not arrived, and the cursor stands before it" => Some("hi"),
                _ => None,
            };
            if let Some(text) = behind {
                lab.cli.draft = text.into();
                lab.cli.home = true;
            }
            if case.ends_with("somebody types") {
                lab.cli.take(b"another thing");
            }
            lab.cli.keys.clear();
            lab.lose(window, &view);
            pass(window, 600);
            let checks = "agent-message-Checked when the connection is back";
            assert!(shows(window, checks), "{case}");
            if case.ends_with("within a minute") {
                pass(window, 60_000);
            }
            lab.comes_back(window, &view);
            if case.ends_with("two losses") {
                // The second one comes while the chat waits for the line.
                clear(window, &terminal);
                lab.answers(window, |_| {});
                pass(window, 100);
                assert_eq!(words(window, &chat), Default::default());
                lab.lose(window, &view);
                pass(window, 600);
                lab.comes_back(window, &view);
            }
            let mut first = ["hidden", "empty"].to_vec();
            first.retain(|sight| case.contains(sight));
            first.sort_by_key(|sight| case.find(sight));
            for (at, sight) in first.iter().enumerate() {
                if *sight == "hidden" {
                    clear(window, &terminal);
                } else {
                    let text = std::mem::take(&mut lab.cli.draft);
                    lab.cli.paint(window, &terminal);
                    lab.cli.draft = text;
                }
                if at == 0 {
                    lab.answers(window, |_| {});
                }
                pass(window, 200);
            }
            lab.cli.paint(window, &terminal);
            if first.is_empty() {
                lab.answers(window, |_| {});
            }
            lab.run(window, &view);
            let (text, notice) = words(window, &chat);
            assert!(lab.cli.keys.is_empty(), "{case}: {:?}", lab.cli.keys);
            if case.starts_with("it has arrived") && !case.contains("but") {
                assert_eq!((text, notice), Default::default(), "{case}");
                assert_eq!(lab.cli.sent, ["hi"], "{case}");
                assert!(shows(window, "agent-pending"), "{case}: until its record");
                return;
            }
            assert_eq!(text, "hi", "{case}");
            let why = "The connection to the terminal was lost. Check the history";
            assert!(notice.starts_with(why), "{case}: {notice}");
            window.simulate_keystrokes("enter");
            lab.run(window, &view);
            assert!(lab.cli.sent.len() < 2, "{case}: Enter alone sends nothing");
            if case.starts_with("it arrives") {
                lab.cli.take(&pressed[0]);
                assert_eq!(lab.cli.sent, ["hi"], "{case}");
            } else if case.starts_with("it has not arrived") {
                click(window, "agent-send");
                lab.run(window, &view);
                assert_eq!(lab.cli.sent, ["hi"], "{case}");
            }
        });
    }
}

/// A busy CLI can have the text of the lost connection before it and not show
/// it yet, or a draft with the same words behind its cursor. Then it has them
/// twice, and that does not go out.
#[test]
fn a_message_that_a_busy_terminal_gets_twice_does_not_go_out() {
    for (text, draft) in [("go", false), ("👍", false), ("go", true)] {
        with_view(|window, view| {
            let mut lab = Lab::open(window, &view);
            let chat = lab.chat(window, &view).unwrap();
            let terminal = lab.terminal(window, &view);
            if draft {
                lab.cli.draft = text.into();
                lab.cli.home = true;
                lab.cli.paint(window, &terminal);
                pass(window, 100);
            }
            window.simulate_input(text);
            window.simulate_keystrokes("enter");
            pass(window, 100);
            let mut late = lab.typed();
            if draft {
                assert_eq!(late, [b"\x05"]);
                // The old draft itself could pass for an echo. Never
                // append a second copy while the cursor has not moved.
                pass(window, 1_500);
                assert!(lab.typed().is_empty());
                assert_eq!(lab.cli.draft, text);
                assert_eq!(words(window, &chat).0, text);
                assert!(lab.cli.sent.is_empty());
                return;
            } else {
                assert_eq!(late, [text.as_bytes()]);
                lab.lose(window, &view);
                lab.comes_back(window, &view);
                lab.answers(window, |_| {});
                pass(window, 100);
            }
            late.extend(lab.typed());
            assert_eq!(late.last().unwrap(), text.as_bytes());
            assert_eq!(late.len(), 2);
            for bytes in &late {
                lab.cli.take(bytes);
                lab.cli.paint(window, &terminal);
                pass(window, 100);
            }
            assert_eq!(lab.cli.draft, text.repeat(2));
            lab.run(window, &view);
            assert!(lab.cli.sent.is_empty(), "{text}");
            assert_eq!(words(window, &chat), (text.to_owned(), UNSENT.to_owned()));
        });
    }
}

/// Above the rows in sight can be a draft whose cursor moved late, or the
/// message once more. So nothing goes out by itself that begins out of sight.
#[test]
fn a_message_that_begins_out_of_sight_does_not_go_out_by_itself() {
    for above in ["nothing", "a draft", "the message"] {
        with_view(|window, view| {
            let mut lab = Lab::open(window, &view);
            let chat = lab.chat(window, &view).unwrap();
            let terminal = lab.terminal(window, &view);
            lab.cli.height = Some(6);
            let rows = ["review", "these", "rows"].repeat(4);
            for row in &rows {
                window.simulate_input(row);
                window.simulate_keystrokes("shift-enter");
            }
            window.simulate_keystrokes("backspace enter");
            pass(window, 100);
            let text = rows.join("\n");
            assert_eq!(lab.typed(), [text.as_bytes()]);
            lab.lose(window, &view);
            lab.comes_back(window, &view);
            if above == "a draft" {
                lab.cli.draft = "private ".into();
                lab.cli.home = true;
                lab.cli.paint(window, &terminal);
            }
            lab.answers(window, |_| {});
            pass(window, 1200);
            let mut late = lab.typed();
            assert_eq!(late.pop().unwrap(), text.as_bytes());
            late.push(text.clone().into_bytes());
            for bytes in late {
                lab.cli.take(&bytes);
            }
            lab.cli.paint(window, &terminal);
            pass(window, 100);
            if above == "the message" {
                lab.cli.take(text.as_bytes());
                lab.cli.paint(window, &terminal);
            }
            let stands = lab.cli.draft.clone();
            lab.run(window, &view);
            assert!(lab.cli.sent.is_empty(), "{above}: {:?}", lab.cli.sent);
            let returned = (text.clone(), UNSENT.to_owned());
            assert_eq!(words(window, &chat), returned, "{above}");
            click(window, "agent-send");
            lab.run(window, &view);
            assert_eq!(lab.cli.sent, [text], "{above}");
            assert_eq!(lab.cli.draft, stands, "{above}: it is back");
        });
    }
}

/// The agent can ask something while the message waits for its Enter.
#[test]
fn a_question_that_opens_before_enter_gets_no_answer() {
    with_view(|window, view| {
        let mut lab = Lab::open(window, &view);
        let terminal = lab.terminal(window, &view);
        window.simulate_keystrokes("g o enter");
        pass(window, 100);
        assert_eq!(lab.typed(), [b"go"]);
        lab.lose(window, &view);
        lab.comes_back(window, &view);
        lab.answers(window, |_| {});
        pass(window, 100);
        for bytes in lab.typed() {
            lab.cli.take(&bytes);
        }
        lab.cli.paint(window, &terminal);
        pass(window, 100);
        assert!(lab.typed().is_empty(), "it rests");
        lab.cli.dialog = Some("Allow this command?");
        lab.cli.paint(window, &terminal);
        pass(window, 3000);
        assert!(lab.typed().is_empty(), "Enter would allow it");
    });
}

/// The CLIs suggest messages in an empty line, and somebody can send one.
#[test]
fn a_message_that_the_terminal_suggests_goes_out_after_a_loss() {
    with_view(|window, view| {
        let mut lab = Lab::open(window, &view);
        let terminal = lab.terminal(window, &view);
        window.simulate_input("fix it");
        window.simulate_keystrokes("enter");
        pass(window, 100);
        assert_eq!(lab.typed(), [b"fix it"]);
        lab.lose(window, &view);
        lab.comes_back(window, &view);
        // A suggestion has the same letters as a draft, rendered faint.
        lab.cli.draft = "\x1b[2mfix it\x1b[22m".into();
        lab.cli.home = true;
        lab.cli.paint(window, &terminal);
        lab.answers(window, |_| {});
        // No key moves the cursor behind a hint.
        pass(window, 1200);
        assert_eq!(lab.typed(), [&b"\x05"[..], b"fix it"]);
        lab.cli.draft = "fix it".into();
        lab.cli.home = false;
        lab.cli.paint(window, &terminal);
        lab.run(window, &view);
        assert_eq!(lab.cli.sent, ["fix it"]);
    });
}

/// A host that does not answer can still do so on the same connection. What
/// was typed waits for its echo, and nothing else is typed before that.
#[test]
fn a_message_waits_for_a_host_that_does_not_answer() {
    with_view(|window, view| {
        let mut lab = Lab::open(window, &view);
        let chat = lab.chat(window, &view).unwrap();
        window.simulate_keystrokes("h i enter");
        // The window knows about the silence some seconds later.
        lab.stands_still(window, 8);
        lab.model.ui_test_silent(lab.id, true);
        lab.show(window, &view);
        lab.stands_still(window, 30);
        window.simulate_keystrokes("m o r e");
        assert!(shows(window, "agent-pending"));
        window.simulate_keystrokes("enter");
        assert!(shows(
            window,
            "agent-message-Goes out when the terminal answers"
        ));
        lab.stands_still(window, 1);
        assert_eq!(words(window, &chat), Default::default());
        lab.model.ui_test_silent(lab.id, false);
        lab.show(window, &view);
        lab.run(window, &view);
        lab.run(window, &view);
        assert_eq!(lab.cli.sent, ["hi", "more"]);
        // While the host is silent none begins either.
        lab.model.ui_test_silent(lab.id, true);
        lab.show(window, &view);
        window.simulate_keystrokes("l a s t enter");
        lab.stands_still(window, 1);
        assert!(lab.typed().is_empty());
        lab.model.ui_test_silent(lab.id, false);
        lab.show(window, &view);
        lab.run(window, &view);
        assert_eq!(lab.cli.sent, ["hi", "more", "last"]);
    });
}

/// A question stays in sight with the last picture of its terminal, and no key
/// answers it.
#[test]
fn a_question_stays_on_display_while_its_host_is_away() {
    for answered in [false, true] {
        with_view(|window, view| {
            let mut lab = Lab::open(window, &view);
            let terminal = lab.terminal(window, &view);
            lab.cli.dialog = Some("Allow it?");
            lab.cli.paint(window, &terminal);
            pass(window, 1000);
            assert!(shows(window, "agent-terminal"));
            lab.lose(window, &view);
            pass(window, 600);
            assert!(shows(window, "agent-terminal"));
            window.simulate_keystrokes("1");
            if answered {
                lab.cli.dialog = None;
            }
            lab.returns(window, &view);
            assert!(shows(window, "agent-terminal"));
            lab.attaches(window, &view, SHELL);
            assert_eq!(shows(window, "agent-terminal"), !answered);
            pass(window, 1000);
            // The host has not said yet whether it still asks.
            window.simulate_keystrokes("2");
            lab.answers(window, |_| {});
            assert_eq!(shows(window, "agent-terminal"), !answered);
            lab.run(window, &view);
            assert!(lab.cli.keys.is_empty());
            let chat = lab.chat(window, &view).unwrap();
            let written = if answered { "2" } else { "" };
            assert_eq!(words(window, &chat), (written.into(), "".into()));
            // Now it counts.
            window.simulate_keystrokes("3");
            lab.run(window, &view);
            assert_eq!(lab.cli.keys.len(), usize::from(!answered));
        });
    }
}

/// One behind its terminal is made anew when it is wanted, unless somebody has
/// written something in it.
#[test]
fn a_chat_behind_its_terminal_stays_with_its_draft() {
    for writes in [true, false] {
        with_view(|window, view| {
            let mut lab = Lab::open(window, &view);
            let chat = lab.chat(window, &view).unwrap();
            if writes {
                window.simulate_keystrokes("o n e");
            }
            let toggle = |window: &mut VisualTestContext| {
                update(window, &view, |w, window, cx| {
                    w.toggle_focused_agent(window, cx)
                });
                pass(window, 0);
            };
            toggle(window);
            assert!(!shows(window, "agent-panel"));
            lab.lose(window, &view);
            assert_eq!(lab.chat(window, &view).is_some(), writes);
            if writes {
                lab.returns(window, &view);
                lab.attaches(window, &view, SHELL);
                toggle(window);
                assert_eq!(lab.chat(window, &view), Some(chat.clone()));
                assert_eq!(words(window, &chat).0, "one");
            }
        });
    }
}

/// The overview can know sooner than the chat that it is another conversation.
#[test]
fn a_page_does_not_return_when_its_terminal_has_another_conversation() {
    with_view(|window, view| {
        let mut lab = Lab::open(window, &view);
        update(window, &view, |w, window, cx| w.show_settings(window, cx));
        pass(window, 0);
        lab.lose(window, &view);
        lab.returns(window, &view);
        lab.attaches(window, &view, SHELL);
        let other = Address::new("claude", "other").unwrap();
        lab.frame.sessions[0].address = other.clone();
        lab.frame.sessions[0].id = "other".into();
        lab.overview(window, true);
        update(window, &view, |w, window, cx| w.close_settings(window, cx));
        pass(window, 0);
        assert!(lab.listens());
        assert!(!shows(window, "agent-body-answer"));
    });
}

/// A chat that nobody looks at asks its host for nothing until then.
#[test]
fn a_chat_out_of_sight_goes_on_when_somebody_looks() {
    with_view(|window, view| {
        let mut lab = Lab::open(window, &view);
        let chat = lab.chat(window, &view).unwrap();
        window.simulate_keystrokes("o n e");
        update(window, &view, |w, window, cx| w.show_settings(window, cx));
        pass(window, 0);
        lab.lose(window, &view);
        pass(window, 5000);
        lab.returns(window, &view);
        lab.attaches(window, &view, SHELL);
        assert!(!lab.listens());
        update(window, &view, |w, window, cx| w.close_settings(window, cx));
        pass(window, 0);
        assert!(lab.listens());
        assert!(shows(window, "agent-body-answer"));
        assert!(shows(window, "agent-state-Ready"), "nothing to say yet");
        lab.answers(window, |_| {});
        assert_eq!(lab.chat(window, &view), Some(chat.clone()));
        assert_eq!(words(window, &chat).0, "one");
    });
}

/// Another shell in the same terminal has nothing to do with the old chat.
#[test]
fn a_chat_ends_with_the_shell_of_its_terminal() {
    with_view(|window, view| {
        let mut lab = Lab::open(window, &view);
        window.simulate_keystrokes("o n e");
        lab.lose(window, &view);
        lab.returns(window, &view);
        assert!(lab.chat(window, &view).is_some());
        lab.attaches(window, &view, SHELL + 1);
        assert!(lab.chat(window, &view).is_none());
        assert!(!shows(window, "agent-panel"));
    });
}

/// What names the agent of a terminal keeps its place and its words. The first
/// answers after the return can lack the terminal or its conversation, so they
/// count two seconds later.
#[test]
fn the_signs_of_an_agent_stay_while_its_host_is_away() {
    for runs in [true, false] {
        with_view(|window, view| {
            let mut lab = Lab::new(window, &view);
            let signs = |window: &mut VisualTestContext| {
                let agent = update(window, &view, |w, _, cx| {
                    let pane = w.panes.keys().next().unwrap().clone();
                    w.pane_agent(&pane, cx).map(str::to_owned)
                });
                let ready = shows(window, "agent-state-Ready");
                (agent, window.debug_bounds("agent-strip"), ready)
            };
            let number = |window: &mut VisualTestContext| {
                update(window, &view, |w, _, _| w.agent_numbers().0)
            };
            // The drawer closes first.
            pass(window, 1000);
            let before = signs(window);
            assert!(before.0.is_some() && before.1.is_some() && before.2);
            lab.lose(window, &view);
            assert_eq!((signs(window), number(window)), (before.clone(), 1));
            pass(window, 5000);
            assert_eq!((signs(window), number(window)), (before.clone(), 0));
            lab.returns(window, &view);
            assert_eq!(signs(window), before);
            lab.attaches(window, &view, SHELL);
            assert_eq!((signs(window), number(window)), (before.clone(), 1));
            lab.overview(window, false);
            assert_eq!(signs(window), before, "not asked about it yet");
            let sessions = std::mem::take(&mut lab.frame.sessions);
            lab.frame.shown = Some(Shown::New);
            lab.overview(window, true);
            assert_eq!(signs(window), before, "not found yet");
            lab.frame.sessions = sessions;
            lab.frame.shown = Some(Shown::Session);
            lab.overview(window, runs);
            assert_eq!(signs(window), before);
            pass(window, 2000);
            let after = if runs { before } else { (None, None, false) };
            assert_eq!(signs(window), after);
            // One that has ended does not return with the next loss.
            lab.lose(window, &view);
            assert_eq!(signs(window), after);
        });
    }
}

/// The host of a connection that has lasted is believed at once.
#[test]
fn an_agent_that_ends_leaves_its_terminal_at_once() {
    with_view(|window, view| {
        let mut lab = Lab::new(window, &view);
        pass(window, 2000);
        lab.overview(window, false);
        assert!(!shows(window, "agent-strip"));
    });
}

/// Nor does it stay there when nobody can tell any more whether it has.
#[test]
fn a_terminal_names_no_agent_when_nobody_reads_its_host() {
    for given_up in [true, false] {
        with_view(|window, view| {
            let mut lab = Lab::new(window, &view);
            pass(window, 5000);
            if given_up {
                lab.model.ui_test_agents(lab.id, None);
                lab.show(window, &view);
            } else {
                (lab.script, lab.host) = (None, None);
                pass(window, 1000);
                assert!(shows(window, "agent-strip"), "another one can follow");
                pass(window, 1000);
            }
            assert!(!shows(window, "agent-strip"));
        });
    }
}

/// The next helpers of this computer.
fn next_helpers<const COUNT: usize>() -> [Script; COUNT] {
    std::array::from_fn(|_| {
        let (hub, script) = Hub::scripted();
        NEXT.with_borrow_mut(|next| next.push_back(hub));
        script
    })
}

/// A window with the chat of an agent on this computer.
fn open_here(script: Script, window: &mut VisualTestContext, view: &Entity<Workspace>) -> Lab {
    let model = agent_model();
    let id = model.lifecycle_token().source_id();
    let mut lab = Lab::with(model, id, script, window, view);
    lab.enter(window);
    lab
}

/// The helper of this computer is a process of its own on Windows. When it
/// ends another one follows, and nobody has to do anything.
#[test]
fn the_chats_of_this_computer_go_on_with_the_next_helper() {
    let [first, second] = next_helpers();
    with_view(|window, view| {
        let mut lab = open_here(first, window, &view);
        let chat = lab.chat(window, &view).unwrap();
        pass(window, 60_000);
        (lab.script, lab.host) = (None, None);
        pass(window, 0);
        window.simulate_keystrokes("h i enter");
        assert!(shows(window, "agent-body-answer"));
        pass(window, 600);
        assert!(shows(window, "agent-state-Reconnecting…"));
        lab.script = Some(second);
        assert!(!lab.listens());
        // It has run for long, so this is no failure.
        pass(window, 400);
        pass(window, 0);
        assert!(lab.listens());
        lab.run(window, &view);
        assert!(lab.cli.keys.is_empty(), "it has not answered yet");
        lab.answers(window, |_| {});
        lab.run(window, &view);
        assert_eq!(lab.cli.sent, ["hi"]);
        assert!(shows(window, "agent-state-Ready"));
        assert_eq!(lab.chat(window, &view), Some(chat));
    });
}

/// Without the service of this computer its terminals are gone. Another helper
/// would start a WSL again that somebody has shut down.
#[test]
fn no_helper_is_started_for_a_service_that_has_ended() {
    for first_ends in ["helper", "service", "service, unheard"] {
        let [first, mut second] = next_helpers();
        with_view(|window, view| {
            let mut lab = open_here(first, window, &view);
            let chat = lab.chat(window, &view).unwrap();
            let lost = Arc::<AtomicBool>::default();
            window.update(|_, cx| crate::workspace::agent::follow_service(lost.clone(), cx));
            pass(window, 60_000);
            if first_ends == "service" {
                lab.model.ui_test_end_service("ended");
                lab.show(window, &view);
                assert!(lab.script.as_ref().unwrap().is_left(), "it goes as well");
            }
            (lab.script, lab.host) = (None, None);
            pass(window, 0);
            if first_ends == "service, unheard" {
                // The worker still tidies up, or the window is busy.
                lost.store(true, Ordering::Release);
                pass(window, 20_000);
                assert!(second.view().is_none() && second.overviews.is_empty());
            }
            if first_ends != "service" {
                lab.model.ui_test_end_service("ended");
                lab.show(window, &view);
            }
            pass(window, 2000);
            assert!(shows(window, "agent-state-Offline"), "{first_ends}");
            assert!(shows(window, "agent-body-answer"));
            window.simulate_keystrokes("h i enter");
            for _ in 0..20 {
                pass(window, 5000);
            }
            assert!(second.view().is_none() && second.overviews.is_empty());
            let notice = "Not sent. The terminal is not connected.";
            assert_eq!(words(window, &chat), ("hi".into(), notice.into()));
        });
        NEXT.with_borrow_mut(|next| next.clear());
    }
}

/// The way to a host leads through the service of this computer.
#[test]
fn the_chat_of_a_host_is_offline_once_the_own_service_has_ended() {
    with_view(|window, view| {
        let mut lab = Lab::open(window, &view);
        let chat = lab.chat(window, &view).unwrap();
        window.simulate_keystrokes("o n e");
        (lab.script, lab.host) = (None, None);
        lab.model.ui_test_end_service("ended");
        lab.show(window, &view);
        pass(window, 60_000);
        assert!(shows(window, "agent-state-Offline"));
        assert!(shows(window, "agent-body-answer"));
        window.simulate_keystrokes("enter");
        pass(window, 60_000);
        assert!(lab.typed().is_empty());
        let notice = "Not sent. The terminal is not connected.";
        assert_eq!(words(window, &chat), ("one".into(), notice.into()));
    });
}

/// After five helpers that ended at once the chat says that nobody reads its
/// conversation, and offers one more.
#[test]
fn a_chat_without_a_helper_offers_to_try_again() {
    let [first, others @ ..] = next_helpers::<6>();
    with_view(|window, view| {
        let mut lab = open_here(first, window, &view);
        let chat = lab.chat(window, &view).unwrap();
        (lab.script, lab.host) = (None, None);
        pass(window, 0);
        window.simulate_keystrokes("h i enter");
        assert_eq!(words(window, &chat), Default::default());
        let mut others = others.into_iter();
        for helper in others.by_ref().take(4) {
            drop(helper);
        }
        for second in 0..30 {
            assert!(!shows(window, "agent-try-again") || second > 20, "{second}");
            pass(window, 1000);
        }
        assert!(shows(window, "agent-try-again"));
        assert!(shows(window, "agent-body-answer"));
        let notice = "Not sent. Chat history is unavailable. The terminal works.";
        assert_eq!(words(window, &chat), ("hi".into(), notice.into()));
        lab.script = others.next();
        assert!(!lab.listens());
        click(window, "agent-try-again");
        pass(window, 0);
        assert!(lab.listens());
        lab.answers(window, |_| {});
        assert!(!shows(window, "agent-try-again"));
        assert!(shows(window, "agent-state-Ready"));
        assert_eq!(words(window, &chat), ("hi".into(), "".into()));
    });
}
