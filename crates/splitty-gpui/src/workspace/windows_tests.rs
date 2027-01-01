//! Several windows of the application on one worker: each view reads its part
//! of the one stream, a Screen changes windows with its terminal views, and a
//! window closes by handing its Screens over.
use super::command_tests::{copy_picture, found, named, nameless, pass, rests, Answer, Cli};
use super::{agent, Commands, Update, WorkerLink, Workspace};
use crate::windows::Windows;
use gpui_kit::{App, AppContext, Context, Entity, EntityId, Task, TestAppContext};
use gpui_kit::{VisualTestContext, Window, WindowOptions};
use splitty_client_core::agent::Frame;
use splitty_client_core::keymap::Command as KeyCommand;
use splitty_client_core::native_workspace::{
    Command as WorkerCommand, CommandKind, FileUpdate, WindowPresenceCell, WindowStart,
};
use splitty_client_core::workspace::{PaneKey, ScreenKey, WindowId, WindowWorkspace};
use std::sync::{atomic::AtomicBool, Arc};
use std::time::Duration;
use tokio::sync::mpsc;
use uuid::Uuid;

pub(super) const SECOND: WindowId = WindowId::new(1);

fn open_test_window(id: WindowId, link: WorkerLink, cx: &mut App) -> Task<anyhow::Result<()>> {
    let opening = cx.open_window(WindowOptions::default(), move |window, cx| {
        let view = cx.new(|cx| {
            Workspace::new_in_app(false, Arc::new(AtomicBool::new(false)), link, window, cx)
        });
        Windows::register(id, window.window_handle(), &view, cx);
        cx.new(|cx| gpui_kit::base::Root::new(view, window, cx))
    });
    cx.spawn(async move |_| opening.await.map(drop))
}

/// An application with its first window, and what its windows send.
fn application() -> (TestAppContext, mpsc::Receiver<WorkerCommand>) {
    let app = TestAppContext::single();
    app.update(gpui_kit::init);
    let (commands, sent) = mpsc::channel(32);
    let (_, stream) = mpsc::channel(1);
    let link = WorkerLink {
        window: WindowId::FIRST,
        commands: Commands::new(commands, WindowId::FIRST),
        presence: WindowPresenceCell::default(),
        stopping: Arc::default(),
        cleanup_complete: Arc::default(),
        service_lost: Arc::default(),
        worker_finished: Arc::default(),
    };
    let first = link.for_window(WindowId::FIRST, WindowPresenceCell::default());
    app.update(|cx| {
        Windows::start(link, stream, open_test_window, cx);
        open_test_window(WindowId::FIRST, first, cx).detach();
    });
    app.run_until_parked();
    assert_eq!(app.windows().len(), 1);
    (app, sent)
}

fn view(app: &mut TestAppContext, id: WindowId) -> Option<Entity<Workspace>> {
    app.update(|cx| Windows::ui_test_window(id, cx).map(|(_, view)| view))
}

/// What the worker sends window `id` when the model changed.
fn model_for(app: &mut TestAppContext, model: &WindowWorkspace, id: WindowId) {
    let update = Update::Workspace(Box::new(model.projection(id).expect("an open window")));
    let update = if id == WindowId::FIRST {
        update
    } else {
        Update::ForWindow {
            window: id,
            update: Box::new(update),
        }
    };
    app.update(|cx| Windows::ui_test_deliver(update, cx));
    app.run_until_parked();
}

fn terminal(
    app: &mut TestAppContext,
    id: WindowId,
    model: &WindowWorkspace,
    pane: &str,
) -> Option<EntityId> {
    let key = model.local_source().pane_key(pane);
    let view = view(app, id)?;
    app.update(|cx| {
        view.read(cx)
            .panes
            .get(&key)
            .map(|pane| pane.terminal.entity_id())
    })
}

fn shown(app: &mut TestAppContext, id: WindowId) -> Option<ScreenKey> {
    let view = view(app, id)?;
    app.update(|cx| view.read(cx).current_screen_key())
}

fn run(app: &mut TestAppContext, id: WindowId, command: KeyCommand) {
    let (handle, view) = app
        .update(|cx| Windows::ui_test_window(id, cx))
        .expect("an open window");
    app.update(|cx| {
        handle
            .update(cx, |_, window, cx| {
                view.update(cx, |view, cx| view.run_command(command, window, cx));
            })
            .unwrap();
    });
    app.run_until_parked();
}

fn sent(commands: &mut mpsc::Receiver<WorkerCommand>) -> Vec<WorkerCommand> {
    std::iter::from_fn(|| commands.try_recv().ok()).collect()
}

/// Two windows with a terminal each.
pub(super) fn two_windows() -> (TestAppContext, mpsc::Receiver<WorkerCommand>) {
    let (mut app, commands) = application();
    let mut model = WindowWorkspace::new(Uuid::new_v4());
    let keys = model
        .ui_test_local_screens_fixture(&["work", "notes"])
        .unwrap();
    model_for(&mut app, &model, WindowId::FIRST);
    run(&mut app, WindowId::FIRST, KeyCommand::NewWindow);
    model.ui_test_open_window(SECOND).unwrap();
    model.ui_test_move_screen(&keys[0], SECOND).unwrap();
    model_for(&mut app, &model, WindowId::FIRST);
    model_for(&mut app, &model, SECOND);
    (app, commands)
}

#[test]
fn a_screen_changes_windows_with_its_terminal_view() {
    let (mut app, mut commands) = application();
    let mut model = WindowWorkspace::new(Uuid::new_v4());
    let keys = model
        .ui_test_local_screens_fixture(&["work", "notes"])
        .unwrap();
    model_for(&mut app, &model, WindowId::FIRST);
    assert_eq!(shown(&mut app, WindowId::FIRST), Some(keys[0].clone()));
    let work = terminal(&mut app, WindowId::FIRST, &model, "p-work").expect("its terminal view");
    let notes = terminal(&mut app, WindowId::FIRST, &model, "p-notes").expect("its terminal view");
    assert_ne!(work, notes);
    sent(&mut commands);

    // The shown Screen goes to a new window: the window opens, and the
    // worker hears from the window that asked what the new one starts with.
    run(&mut app, WindowId::FIRST, KeyCommand::MoveScreenToNewWindow);
    assert_eq!(app.update(|cx| Windows::count(cx)), 2);
    let opened = sent(&mut commands);
    assert!(opened.iter().any(|command| {
        command.window() == WindowId::FIRST
            && matches!(command.kind(), CommandKind::OpenWindow { window, start: WindowStart::Screen(screen), .. }
                if *window == SECOND && screen == &keys[0])
    }));

    // The worker's models: the window that gave the Screen reads first.
    model.ui_test_open_window(SECOND).unwrap();
    model.ui_test_move_screen(&keys[0], SECOND).unwrap();
    model_for(&mut app, &model, WindowId::FIRST);
    assert_eq!(terminal(&mut app, WindowId::FIRST, &model, "p-work"), None);
    model_for(&mut app, &model, SECOND);
    assert_eq!(
        terminal(&mut app, SECOND, &model, "p-work"),
        Some(work),
        "the same terminal view, with what it shows"
    );
    assert_eq!(
        terminal(&mut app, WindowId::FIRST, &model, "p-notes"),
        Some(notes)
    );
    assert_eq!(shown(&mut app, SECOND), Some(keys[0].clone()));
    assert_eq!(shown(&mut app, WindowId::FIRST), Some(keys[1].clone()));

    // Each window's commands name it, and act on what it shows.
    sent(&mut commands);
    run(&mut app, SECOND, KeyCommand::MoveScreenToNextWindow);
    let moved = sent(&mut commands);
    assert!(moved.iter().any(|command| {
        command.window() == SECOND
            && matches!(command.kind(), CommandKind::MoveScreenToWindow { screen, target }
                if screen == &keys[0] && *target == WindowId::FIRST)
    }));

    // The second window asked for a Screen the first one holds: the first
    // window shows it, by its own command.
    app.update(|cx| {
        Windows::ui_test_deliver(
            Update::ForWindow {
                window: SECOND,
                update: Box::new(Update::ScreenElsewhere {
                    screen: keys[1].clone(),
                    window: WindowId::FIRST,
                }),
            },
            cx,
        )
    });
    app.run_until_parked();
    let shown = sent(&mut commands);
    assert!(shown.iter().any(|command| {
        command.window() == WindowId::FIRST
            && matches!(command.kind(), CommandKind::SwitchScreen(screen) if screen == &keys[1])
    }));
    assert!(!shown.iter().any(|command| command.window() == SECOND));
}

/// An agent in the Screen `work`, whose chat goes from window to window.
struct Agent {
    app: TestAppContext,
    commands: mpsc::Receiver<WorkerCommand>,
    model: WindowWorkspace,
    screen: ScreenKey,
}

impl Agent {
    /// The first window shows the chat, the second one is open.
    fn new() -> Self {
        let (mut app, commands) = application();
        let mut model = WindowWorkspace::new(Uuid::new_v4());
        let keys = model
            .ui_test_local_screens_fixture(&["work", "notes"])
            .unwrap();
        let source = model.lifecycle_token().source_id();
        model.ui_test_attach(source, "s-work", 40).unwrap();
        model_for(&mut app, &model, WindowId::FIRST);
        run(&mut app, WindowId::FIRST, KeyCommand::NewWindow);
        model.ui_test_open_window(SECOND).unwrap();
        let screen = keys[0].clone();
        let mut agent = Self {
            app,
            commands,
            model,
            screen,
        };
        agent.toggle(WindowId::FIRST);
        agent
    }

    /// Its Screen goes to the second window, or back when that one closes.
    fn go(&mut self, to: WindowId) {
        let first = WindowId::FIRST;
        if to == SECOND {
            self.model
                .ui_test_move_screen(&self.screen, SECOND)
                .unwrap();
            model_for(&mut self.app, &self.model, first);
        } else {
            self.model.ui_test_close_window(SECOND, first).unwrap();
            let (window, update) = (SECOND, Update::WindowClosed { window: SECOND });
            let update = Update::ForWindow {
                window,
                update: Box::new(update),
            };
            self.app.update(|cx| Windows::ui_test_deliver(update, cx));
            let owner = self.model.lifecycle_token();
            self.model.select(owner, &self.screen).unwrap();
        }
        model_for(&mut self.app, &self.model, to);
    }

    fn toggle(&mut self, id: WindowId) {
        run(&mut self.app, id, KeyCommand::ToggleAgentChat);
    }

    fn with<R>(
        &mut self,
        id: WindowId,
        run: impl FnOnce(&mut Workspace, &PaneKey, &mut Window, &mut Context<Workspace>) -> R,
    ) -> R {
        let (handle, view) = self
            .app
            .update(|cx| Windows::ui_test_window(id, cx))
            .expect("an open window");
        let key = self.model.local_source().pane_key("p-work");
        VisualTestContext::from_window(handle, &self.app)
            .update(|window, cx| view.update(cx, |view, cx| run(view, &key, window, cx)))
    }

    /// Whether this window shows the chat, or only the terminal.
    fn shows(&mut self, id: WindowId) -> bool {
        self.with(id, |view, key, _, _| view.panes[key].show_agent)
    }

    /// The chat in this window with an answer of its host.
    fn chat(&mut self, id: WindowId, answer: Answer) -> Chat {
        let (terminal, panel, requests) = self.with(id, |view, key, window, cx| {
            view.fixture_running(&["p-work"], false, cx);
            view.fixture_conversation("test", cx);
            let pane = &view.panes[key];
            let (terminal, panel) = (pane.terminal.clone(), pane.agent.clone().expect("a chat"));
            let requests = panel.update(cx, |panel, cx| {
                let requests = panel.fixture_host(cx);
                let answer = |frame: &mut Frame| {
                    answer(frame);
                    frame.foreground = Some("claude".into());
                };
                panel.frame_fixture(answer, window, cx);
                requests
            });
            (terminal, panel, requests)
        });
        let handle = self.app.update(|cx| Windows::ui_test_window(id, cx));
        let mut window = VisualTestContext::from_window(handle.unwrap().0, &self.app);
        Cli::default().paint(&mut window, &terminal);
        pass(&mut window, 100);
        pass(&mut window, 0);
        Chat {
            window,
            panel,
            terminal,
            requests,
        }
    }

    /// The pictures of a message are on the host.
    fn store(&mut self, id: WindowId) {
        let asked = sent(&mut self.commands);
        let request_id = asked.iter().find_map(|command| match command.kind() {
            CommandKind::StoreFiles { request_id, .. } => Some(*request_id),
            _ => None,
        });
        self.with(id, |view, _, window, cx| {
            let stored = FileUpdate::Stored {
                source: view.lifecycle_token().unwrap(),
                request_id: request_id.expect("pictures"),
                paths: vec!["/tmp/a.png".into()],
            };
            view.file_update(stored, window, cx);
        });
    }

    /// Whether anything went into a terminal or to its host.
    fn sent(&mut self) -> bool {
        sent(&mut self.commands).iter().any(|command| {
            matches!(
                command.kind(),
                CommandKind::Input { .. } | CommandKind::StoreFiles { .. }
            )
        })
    }
}

struct Chat {
    window: VisualTestContext,
    panel: Entity<agent::Panel>,
    terminal: Entity<crate::terminal::Terminal>,
    requests: mpsc::Receiver<agent::TestRequest>,
}

impl Chat {
    fn text(&mut self) -> String {
        let panel = &self.panel;
        self.window
            .update(|_, cx| panel.read(cx).draft_text(cx).to_string())
    }

    fn notice(&mut self) -> String {
        let panel = &self.panel;
        self.window
            .update(|_, cx| panel.read(cx).notice().to_owned())
    }

    fn has(&mut self, selector: &'static str) -> bool {
        self.window.debug_bounds(selector).is_some()
    }
}

/// A panel belongs to its window, so the other one builds its own. What is
/// written goes along. A message that waits is in the composer again.
#[test]
fn a_chat_changes_windows_with_what_is_written_in_it() {
    for case in [
        "a draft",
        "a new conversation",
        "a message that waits",
        "a picture on its way",
        "a message that has begun",
        "behind its terminal",
        "the window closes",
    ] {
        let mut agent = Agent::new();
        let (from, to) = match case {
            "the window closes" => (SECOND, WindowId::FIRST),
            _ => (WindowId::FIRST, SECOND),
        };
        if from == SECOND {
            agent.go(SECOND);
        }
        let new = case == "a new conversation";
        let mut chat = agent.chat(from, if new { nameless } else { found });

        // A picture with some words.
        copy_picture(&mut chat.window);
        chat.window.update(|window, cx| {
            chat.panel
                .update(cx, |panel, cx| panel.focus_draft(window, cx));
            window.draw(cx).clear(cx);
        });
        chat.window.simulate_keystrokes("secondary-v");
        pass(&mut chat.window, 0);
        assert!(chat.has("agent-draft-image"));
        chat.window.simulate_keystrokes("n o");
        let text = chat.text();
        assert!(text.ends_with(" no"), "{text}");
        match case {
            "a message that waits" => {
                agent.with(from, |view, _, window, cx| view.show_settings(window, cx));
                pass(&mut chat.window, 0);
                rests(chat.requests.try_recv().ok());
                agent.with(from, |view, _, window, cx| {
                    view.close_settings(window, cx);
                    view.focus_current(window, cx);
                });
                pass(&mut chat.window, 0);
                chat.window.simulate_keystrokes("enter");
                pass(&mut chat.window, 1000);
                pass(&mut chat.window, 0);
                assert!(chat.has("agent-check") && chat.has("agent-pending"));
                assert_eq!(chat.text(), "");
            }
            "a picture on its way" | "a message that has begun" => {
                chat.window.simulate_keystrokes("enter");
                assert_eq!(chat.text(), "");
                if case == "a message that has begun" {
                    agent.store(from);
                    pass(&mut chat.window, 100);
                    assert!(agent.sent());
                }
            }
            "behind its terminal" => agent.toggle(from),
            _ => {}
        }
        let gone = chat.panel.downgrade();
        drop(chat);
        agent.sent();

        agent.go(to);
        assert!(gone.upgrade().is_none(), "{case}");
        if case == "behind its terminal" {
            assert!(!agent.shows(to));
            agent.toggle(to);
        }
        assert!(agent.shows(to), "{case}");
        let mut chat = agent.chat(to, if new { named } else { found });
        pass(&mut chat.window, 2000);
        assert_eq!(chat.text(), text, "{case}");
        assert!(chat.has("agent-draft-image"), "{case}");
        let unsent = matches!(case, "a message that waits" | "a picture on its way");
        assert_eq!(chat.notice().starts_with("Not sent."), unsent, "{case}");
        assert_eq!(chat.notice().is_empty(), !unsent, "{case}");
        // Whether that one has arrived is not known, so Enter is not enough.
        if case == "a message that has begun" {
            chat.window.simulate_keystrokes("enter");
            pass(&mut chat.window, 0);
        }
        chat.window.simulate_keystrokes("x");
        assert_eq!(chat.text(), format!("{text}x"), "{case}");
        assert!(!agent.sent(), "{case}");
    }
}

/// Whoever has chosen the terminal finds it in the other window as well, also
/// while the overview there does not know its agent yet, and from there on.
#[test]
fn a_chosen_terminal_changes_windows_without_its_chat() {
    for to in [SECOND, WindowId::FIRST] {
        let mut agent = Agent::new();
        drop(agent.chat(WindowId::FIRST, found));
        agent.toggle(WindowId::FIRST);
        agent.with(WindowId::FIRST, |_, _, _, cx| cx.notify());
        agent.app.run_until_parked();
        agent.go(SECOND);
        if to == WindowId::FIRST {
            agent.go(to);
        }
        // Whether there is a chat, open or in preparation, after this answer.
        let chat_after = |agent: &mut Agent, runs: &[&str], fresh| {
            agent.with(to, |view, _, _, cx| {
                view.tab_prefs.agent_chat = Some(true);
                view.fixture_running(runs, fresh, cx);
            });
            for _ in 0..3 {
                agent.app.executor().advance_clock(Duration::from_secs(1));
                agent.app.run_until_parked();
            }
            agent.with(to, |view, key, _, _| view.panes[key].agent.is_some())
        };
        for runs in [&["p-work"][..], &[]] {
            assert!(!chat_after(&mut agent, runs, false), "{to:?}: {runs:?}");
        }
        // The choice was for that agent. The next one opens its chat.
        assert!(chat_after(&mut agent, &["p-work"], true), "{to:?}");
    }
}

/// A message that the terminal has is not lost either, only not confirmed yet.
#[test]
fn a_delivered_message_changes_windows_with_its_chat() {
    let mut agent = Agent::new();
    let mut chat = agent.chat(WindowId::FIRST, found);
    chat.window.update(|window, cx| {
        chat.panel
            .update(cx, |panel, cx| panel.focus_draft(window, cx));
    });
    chat.window.simulate_keystrokes("h i enter");
    let mut cli = Cli::default();
    cli.run(&mut chat.window, &mut agent.commands, &chat.terminal);
    assert_eq!(cli.sent, ["hi"]);
    drop(chat);
    agent.go(SECOND);
    let mut chat = agent.chat(SECOND, |frame| {
        found(frame);
        frame.problem = Some("History unavailable".into());
    });
    let unconfirmed = "agent-message-Sent, but the history has not confirmed it";
    assert!(chat.has("agent-pending") && !chat.has(unconfirmed));
    pass(&mut chat.window, 60_000);
    pass(&mut chat.window, 0);
    assert!(chat.has(unconfirmed));
    assert!(!agent.sent());
}

// The worker hears of a window once it is open, so nothing it sends is lost,
// and a window the worker cannot be told of goes again.
#[test]
fn a_new_window_is_open_before_the_worker_hears_of_it() {
    let (mut app, mut commands) = application();
    let mut model = WindowWorkspace::new(Uuid::new_v4());
    model
        .ui_test_local_screens_fixture(&["work", "notes"])
        .unwrap();
    model_for(&mut app, &model, WindowId::FIRST);
    sent(&mut commands);
    let new_window = |app: &mut TestAppContext| {
        let (handle, view) = app
            .update(|cx| Windows::ui_test_window(WindowId::FIRST, cx))
            .unwrap();
        app.update(|cx| {
            handle
                .update(cx, |_, window, cx| {
                    view.update(cx, |view, cx| {
                        view.run_command(KeyCommand::NewWindow, window, cx)
                    });
                })
                .unwrap()
        });
    };
    let announced = |commands: &mut mpsc::Receiver<WorkerCommand>| {
        sent(commands)
            .iter()
            .any(|command| matches!(command.kind(), CommandKind::OpenWindow { .. }))
    };

    new_window(&mut app);
    assert_eq!(app.update(|cx| Windows::count(cx)), 1, "still on its way");
    assert!(!announced(&mut commands));
    // From the step on in which it counts, the worker knows it: no window
    // takes itself for one of two while the worker has only heard of one.
    while app.update(|cx| Windows::count(cx)) == 1 {
        assert!(app.executor().tick(), "the window opens");
    }
    assert!(announced(&mut commands));
    app.run_until_parked();

    // The worker can refuse it.
    let refused = Update::ForWindow {
        window: SECOND,
        update: Box::new(Update::WindowClosed { window: SECOND }),
    };
    app.update(|cx| Windows::ui_test_deliver(refused, cx));
    app.run_until_parked();
    assert_eq!(app.windows().len(), 1, "no window is left without a model");
    new_window(&mut app);
    app.run_until_parked();
    assert_eq!(app.update(|cx| Windows::count(cx)), 2);

    drop(commands);
    new_window(&mut app);
    app.run_until_parked();
    assert_eq!(app.update(|cx| Windows::count(cx)), 2);
    assert_eq!(app.windows().len(), 2, "no window is left without a worker");
}

// Nobody is left to ask, and nothing is left to end.
#[test]
fn one_of_two_windows_closes_at_once_when_the_service_has_ended() {
    let (mut app, mut commands) = application();
    let mut model = WindowWorkspace::new(Uuid::new_v4());
    let keys = model
        .ui_test_local_screens_fixture(&["work", "notes"])
        .unwrap();
    model_for(&mut app, &model, WindowId::FIRST);
    run(&mut app, WindowId::FIRST, KeyCommand::NewWindow);
    model.ui_test_open_window(SECOND).unwrap();
    model.ui_test_move_screen(&keys[1], SECOND).unwrap();
    model.ui_test_end_service("ended");
    model_for(&mut app, &model, WindowId::FIRST);
    model_for(&mut app, &model, SECOND);
    sent(&mut commands);

    run(&mut app, SECOND, KeyCommand::CloseWindow);
    assert_eq!(app.windows().len(), 1);
    assert!(view(&mut app, SECOND).is_none());
    assert_eq!(shown(&mut app, WindowId::FIRST), Some(keys[0].clone()));
    let first = view(&mut app, WindowId::FIRST).unwrap();
    let stops = app.update(|cx| first.read(cx).stopping.clone());
    let stops = stops.load(std::sync::atomic::Ordering::Acquire);
    assert!(!stops, "the application stays");
}

// The service ends while it is asked what the window's Screens still do.
#[test]
fn a_window_closes_when_the_service_ends_before_it_has_answered() {
    let (mut app, mut commands) = application();
    let mut model = WindowWorkspace::new(Uuid::new_v4());
    let keys = model
        .ui_test_local_screens_fixture(&["work", "notes"])
        .unwrap();
    model_for(&mut app, &model, WindowId::FIRST);
    run(&mut app, WindowId::FIRST, KeyCommand::NewWindow);
    model.ui_test_open_window(SECOND).unwrap();
    model.ui_test_move_screen(&keys[1], SECOND).unwrap();
    model_for(&mut app, &model, WindowId::FIRST);
    model_for(&mut app, &model, SECOND);
    sent(&mut commands);
    run(&mut app, SECOND, KeyCommand::CloseWindow);
    let is_question = |c: &WorkerCommand| matches!(c.kind(), CommandKind::AssessClose { .. });
    assert!(sent(&mut commands).iter().any(is_question));

    model.ui_test_end_service("ended");
    model_for(&mut app, &model, SECOND);
    model_for(&mut app, &model, WindowId::FIRST);
    assert!(view(&mut app, SECOND).is_none());
    assert_eq!(shown(&mut app, WindowId::FIRST), Some(keys[0].clone()));
}

// The question is open when the service ends. The answer still counts.
#[test]
fn a_window_closes_after_its_question_though_the_service_has_ended() {
    for (answer, closes) in [
        ("Close", true),
        ("Move to Other Window", true),
        ("Keep open", false),
    ] {
        let (mut app, mut commands) = application();
        let mut model = WindowWorkspace::new(Uuid::new_v4());
        let keys = model
            .ui_test_local_screens_fixture(&["work", "notes"])
            .unwrap();
        model_for(&mut app, &model, WindowId::FIRST);
        run(&mut app, WindowId::FIRST, KeyCommand::NewWindow);
        model.ui_test_open_window(SECOND).unwrap();
        model.ui_test_move_screen(&keys[1], SECOND).unwrap();
        model_for(&mut app, &model, WindowId::FIRST);
        model_for(&mut app, &model, SECOND);
        sent(&mut commands);
        run(&mut app, SECOND, KeyCommand::CloseWindow);
        let asked = sent(&mut commands);
        let request_id = asked.iter().find_map(|command| match command.kind() {
            CommandKind::AssessClose { request_id, .. } => Some(*request_id),
            _ => None,
        });
        let (handle, second) = app
            .update(|cx| Windows::ui_test_window(SECOND, cx))
            .unwrap();
        let assessed = Update::CloseAssessed {
            source: model.lifecycle_token(),
            request_id: request_id.unwrap(),
            impact: splitty_client_core::workspace::CloseImpact::Unknown,
        };
        let assessed = Update::ForWindow {
            window: SECOND,
            update: Box::new(assessed),
        };
        app.update(|cx| Windows::ui_test_deliver(assessed, cx));
        app.run_until_parked();
        let window = gpui_kit::VisualTestContext::from_window(handle, &app);
        assert!(window.has_pending_prompt());

        app.update(|cx| {
            let done = &second.read(cx).cleanup_complete;
            done.store(true, std::sync::atomic::Ordering::Release);
        });
        model.ui_test_end_service("ended");
        model_for(&mut app, &model, SECOND);
        assert!(window.has_pending_prompt());
        window.simulate_prompt_answer(answer);
        app.run_until_parked();
        assert_eq!(view(&mut app, SECOND).is_none(), closes, "{answer}");
    }
}

// The new instance is there for all windows, whichever has asked for it.
#[test]
fn the_application_starts_again_once_for_all_of_its_windows() {
    use super::restart::{HOSTS, STARTS};
    let (mut app, _commands) = application();
    let mut model = WindowWorkspace::new(Uuid::new_v4());
    let mut keys = model
        .ui_test_local_screens_fixture(&["work", "notes"])
        .unwrap();
    let hosts = ["one.test", "two.test"];
    for host in hosts {
        let screens = model.ui_test_screen_order_fixture(&[("api", "api")], Some(host));
        keys.extend(screens.unwrap());
    }
    model_for(&mut app, &model, WindowId::FIRST);
    run(&mut app, WindowId::FIRST, KeyCommand::NewWindow);
    model.ui_test_open_window(SECOND).unwrap();
    for moved in [1, 3] {
        model.ui_test_move_screen(&keys[moved], SECOND).unwrap();
    }
    model.ui_test_end_service("ended");
    model_for(&mut app, &model, WindowId::FIRST);
    model_for(&mut app, &model, SECOND);
    let [first, second] = [WindowId::FIRST, SECOND].map(|id| view(&mut app, id).unwrap());
    let stopping = app.update(|cx| first.read(cx).stopping.clone());

    let gone = std::io::Error::other("it is gone");
    STARTS.with_borrow_mut(|starts| starts.extend([Err(gone), Ok(())]));
    let left = || STARTS.with_borrow(|starts| starts.len());
    // One is on its way, and the window that has asked for it closes.
    let ask = |app: &mut TestAppContext, view: &Entity<Workspace>| {
        app.update(|cx| view.update(cx, |view, cx| view.start_again(cx)));
    };
    ask(&mut app, &first);
    ask(&mut app, &second);
    app.run_until_parked();
    assert_eq!(left(), 1, "one was asked for");
    assert_eq!(HOSTS.take().unwrap(), hosts);
    assert!(!stopping.load(std::sync::atomic::Ordering::Acquire));
    for view in [&first, &second] {
        let said = app.update(|cx| view.read(cx).status.clone());
        assert_eq!(said, "Splitty could not be started again: it is gone");
    }
    ask(&mut app, &second);
    app.update(|cx| {
        let (handle, _) = Windows::ui_test_window(SECOND, cx).unwrap();
        let close = |window: &mut Window, cx: &mut App| {
            second.update(cx, |view, cx| view.request_window_close(window, cx));
        };
        handle
            .update(cx, |_, window, cx| close(window, cx))
            .unwrap();
    });
    drop(second);
    app.run_until_parked();
    assert_eq!((app.windows().len(), left()), (1, 0));
    assert_eq!(HOSTS.take().unwrap(), hosts);
    assert!(stopping.load(std::sync::atomic::Ordering::Acquire));
}

#[test]
fn a_window_asks_before_its_screens_close_and_can_hand_them_over_instead() {
    let (mut app, mut commands) = application();
    let mut model = WindowWorkspace::new(Uuid::new_v4());
    let keys = model
        .ui_test_local_screens_fixture(&["work", "notes"])
        .unwrap();
    model_for(&mut app, &model, WindowId::FIRST);
    run(&mut app, WindowId::FIRST, KeyCommand::NewWindow);
    assert!(sent(&mut commands).iter().any(|command| matches!(
        command.kind(),
        CommandKind::OpenWindow { window, start: WindowStart::NewScreen, .. } if *window == SECOND
    )));
    model.ui_test_open_window(SECOND).unwrap();
    model.ui_test_move_screen(&keys[1], SECOND).unwrap();
    model_for(&mut app, &model, WindowId::FIRST);
    model_for(&mut app, &model, SECOND);
    let notes = terminal(&mut app, SECOND, &model, "p-notes").expect("its terminal view");

    // One of two windows: its Screen is assessed, and since a program runs
    // in it one question is asked. Nothing closes and nothing moves before
    // the answer.
    let (handle, second) = app
        .update(|cx| Windows::ui_test_window(SECOND, cx))
        .unwrap();
    let mut window = gpui_kit::VisualTestContext::from_window(handle, &app);
    let ask = |app: &mut TestAppContext,
               commands: &mut mpsc::Receiver<WorkerCommand>,
               window: &mut gpui_kit::VisualTestContext| {
        run(app, SECOND, KeyCommand::CloseWindow);
        let asked = sent(commands);
        assert!(!asked.iter().any(|command| matches!(
            command.kind(),
            CommandKind::CloseWindow | CommandKind::RequestClose { .. }
        )));
        let assess = asked
            .into_iter()
            .find(|command| {
                command.window() == SECOND
                    && matches!(command.kind(), CommandKind::AssessClose { .. })
            })
            .expect("the window's Screens are assessed");
        // The service's answer: a program runs in the window's Screen.
        let CommandKind::AssessClose { request_id, .. } = assess.kind() else {
            unreachable!("found as an assessment");
        };
        let (source, request_id) = (assess.source_token().expect("its source"), *request_id);
        let assessment: splitty_client_core::workspace::CloseAssessment =
            serde_json::from_value(serde_json::json!({
                "confirm": true, "running": 1, "starting": 0, "scratchpads": 0,
                "annotations": 0,
                "entries": [{
                    "screenId": "notes", "paneId": "p-notes", "sessionId": "s-notes",
                    "running": true, "starting": false, "scratchpad": false,
                    "annotations": 0,
                }],
            }))
            .expect("assessment");
        window.update(|window, cx| {
            second.update(cx, |workspace, cx| {
                workspace.close_assessed(
                    source,
                    request_id,
                    splitty_client_core::workspace::CloseImpact::Assessed(assessment),
                    window,
                    cx,
                );
            })
        });
        let (title, detail) = window.pending_prompt().expect("one question");
        assert_eq!(title, "Close this window?");
        assert!(detail.contains("Its Screen closes"), "{detail}");
        assert!(detail.contains("Running sessions: 1"), "{detail}");
    };
    ask(&mut app, &mut commands, &mut window);
    window.simulate_prompt_answer("Keep open");
    window.run_until_parked();
    assert!(
        sent(&mut commands).is_empty(),
        "the window and its Screen stay"
    );
    assert_eq!(app.update(|cx| Windows::count(cx)), 2);

    // Closing: the Screen's close is submitted, confirmed. The window goes
    // once it is empty, as after any last Screen.
    ask(&mut app, &mut commands, &mut window);
    window.simulate_prompt_answer("Close");
    window.run_until_parked();
    let closing = sent(&mut commands);
    assert!(closing.iter().any(|command| command.window() == SECOND
        && matches!(command.kind(), CommandKind::RequestClose { .. })));
    assert!(!closing
        .iter()
        .any(|command| matches!(command.kind(), CommandKind::CloseWindow)));
    window.update(|_, cx| second.update(cx, |workspace, _| workspace.pending_close = None));

    // Moving instead: the worker is asked to remove the window, whose
    // Screens it hands to another one, and the window stays until it did.
    ask(&mut app, &mut commands, &mut window);
    window.simulate_prompt_answer("Move to Other Window");
    window.run_until_parked();
    let asked = sent(&mut commands);
    assert!(asked
        .iter()
        .any(|command| command.window() == SECOND
            && matches!(command.kind(), CommandKind::CloseWindow)));
    assert!(!asked
        .iter()
        .any(|command| matches!(command.kind(), CommandKind::RequestClose { .. })));
    assert_eq!(app.update(|cx| Windows::count(cx)), 2);

    // The worker removed it: the window goes, and the heir shows the same
    // terminal view when it reads that it holds the Screen.
    model.ui_test_close_window(SECOND, WindowId::FIRST).unwrap();
    app.update(|cx| {
        Windows::ui_test_deliver(
            Update::ForWindow {
                window: SECOND,
                update: Box::new(Update::WindowClosed { window: SECOND }),
            },
            cx,
        )
    });
    app.run_until_parked();
    assert_eq!(app.update(|cx| Windows::count(cx)), 1);
    assert!(view(&mut app, SECOND).is_none());
    model_for(&mut app, &model, WindowId::FIRST);
    assert_eq!(
        terminal(&mut app, WindowId::FIRST, &model, "p-notes"),
        Some(notes)
    );
    assert_eq!(shown(&mut app, WindowId::FIRST), Some(keys[0].clone()));

    // The last window closes the application: its close is assessed.
    sent(&mut commands);
    run(&mut app, WindowId::FIRST, KeyCommand::CloseWindow);
    let last = sent(&mut commands);
    assert!(!last
        .iter()
        .any(|command| matches!(command.kind(), CommandKind::CloseWindow)));
    assert!(last.iter().any(|command| matches!(
        command.kind(),
        CommandKind::AssessClose { .. } | CommandKind::RequestClose { .. }
    )));
}

#[test]
fn a_window_whose_screens_end_nothing_closes_them_without_a_question() {
    let (mut app, mut commands) = application();
    let mut model = WindowWorkspace::new(Uuid::new_v4());
    let keys = model
        .ui_test_local_screens_fixture(&["work", "notes"])
        .unwrap();
    model_for(&mut app, &model, WindowId::FIRST);
    run(&mut app, WindowId::FIRST, KeyCommand::NewWindow);
    model.ui_test_open_window(SECOND).unwrap();
    model.ui_test_move_screen(&keys[1], SECOND).unwrap();
    // A device that uses a Screen of the app is asked about when that ends.
    let laptop = serde_json::json!([{"name": "laptop", "sessions": ["s-work"]}]);
    model.ui_test_devices(&laptop, &serde_json::Value::Null);
    model_for(&mut app, &model, WindowId::FIRST);
    model_for(&mut app, &model, SECOND);
    sent(&mut commands);

    run(&mut app, SECOND, KeyCommand::CloseWindow);
    let assess = sent(&mut commands)
        .into_iter()
        .find(|command| matches!(command.kind(), CommandKind::AssessClose { .. }))
        .expect("the window's Screens are assessed");
    let (handle, second) = app
        .update(|cx| Windows::ui_test_window(SECOND, cx))
        .unwrap();
    let mut window = gpui_kit::VisualTestContext::from_window(handle, &app);
    window.update(|window, cx| {
        second.update(cx, |workspace, cx| {
            assert!(workspace.answer_close_assessment_for_test(&assess, window, cx));
        })
    });
    assert!(!window.has_pending_prompt(), "an idle shell asks nothing");
    let closing = sent(&mut commands);
    assert!(closing.iter().any(|command| command.window() == SECOND
        && matches!(command.kind(), CommandKind::RequestClose { .. })));
    assert!(!closing
        .iter()
        .any(|command| matches!(command.kind(), CommandKind::CloseWindow)));
}

#[test]
fn quit_closes_the_application_from_any_window_and_an_emptied_window_closes() {
    let (mut app, mut commands) = application();
    let mut model = WindowWorkspace::new(Uuid::new_v4());
    let keys = model
        .ui_test_local_screens_fixture(&["work", "notes"])
        .unwrap();
    model_for(&mut app, &model, WindowId::FIRST);
    run(&mut app, WindowId::FIRST, KeyCommand::NewWindow);
    model.ui_test_open_window(SECOND).unwrap();
    model.ui_test_move_screen(&keys[1], SECOND).unwrap();
    model_for(&mut app, &model, WindowId::FIRST);
    model_for(&mut app, &model, SECOND);
    sent(&mut commands);

    // Quit is the application's close whichever window it comes from.
    run(&mut app, SECOND, KeyCommand::Quit);
    let quit = sent(&mut commands);
    assert!(!quit
        .iter()
        .any(|command| matches!(command.kind(), CommandKind::CloseWindow)));
    assert!(quit.iter().any(|command| {
        command.window() == SECOND
            && matches!(
                command.kind(),
                CommandKind::AssessClose { .. } | CommandKind::RequestClose { .. }
            )
    }));

    // A window whose last Screen left it asks to be removed.
    model
        .ui_test_move_screen(&keys[1], WindowId::FIRST)
        .unwrap();
    model_for(&mut app, &model, SECOND);
    assert!(sent(&mut commands)
        .iter()
        .any(|command| command.window() == SECOND
            && matches!(command.kind(), CommandKind::CloseWindow)));
}

#[test]
fn a_question_of_the_local_service_is_asked_once_for_all_windows() {
    let (mut app, mut commands) = application();
    let mut model = WindowWorkspace::new(Uuid::new_v4());
    let keys = model
        .ui_test_local_screens_fixture(&["work", "notes"])
        .unwrap();
    model_for(&mut app, &model, WindowId::FIRST);
    run(&mut app, WindowId::FIRST, KeyCommand::NewWindow);
    model.ui_test_open_window(SECOND).unwrap();
    model.ui_test_move_screen(&keys[1], SECOND).unwrap();
    model_for(&mut app, &model, WindowId::FIRST);
    model_for(&mut app, &model, SECOND);
    sent(&mut commands);

    // The worker tells every window of the question.
    let question = Arc::new(vec![splitty_client_core::native_workspace::SshPrompt {
        id: "a".repeat(64),
        target: "me@192.0.2.1".into(),
        prompt: "Enter passphrase".into(),
        confirm: false,
    }]);
    for window in [WindowId::FIRST, SECOND] {
        let update = Update::SshPrompts(question.clone());
        let update = if window == WindowId::FIRST {
            update
        } else {
            Update::ForWindow {
                window,
                update: Box::new(update),
            }
        };
        app.update(|cx| Windows::ui_test_deliver(update, cx));
        app.run_until_parked();
    }
    assert_eq!(
        app.update(|cx| cx.global::<crate::askpass::Prompts>().asked()),
        1,
        "one dialog asks"
    );
    // The question went: its dialog goes for the whole application.
    app.update(|cx| Windows::ui_test_deliver(Update::SshPrompts(Arc::new(Vec::new())), cx));
    app.run_until_parked();
    assert_eq!(
        app.update(|cx| cx.global::<crate::askpass::Prompts>().asked()),
        0
    );
}

#[test]
fn a_whole_group_goes_to_another_window_with_one_command() {
    let (mut app, mut commands) = application();
    let mut model = WindowWorkspace::new(Uuid::new_v4());
    let keys = model
        .ui_test_local_screens_fixture(&["work", "notes"])
        .unwrap();
    model_for(&mut app, &model, WindowId::FIRST);
    sent(&mut commands);

    // To a new window: it opens, and starts with the group.
    run(
        &mut app,
        WindowId::FIRST,
        KeyCommand::MoveScreenGroupToNewWindow,
    );
    assert_eq!(app.update(|cx| Windows::count(cx)), 2);
    assert!(sent(&mut commands).iter().any(|command| matches!(
        command.kind(),
        CommandKind::OpenWindow { window, start: WindowStart::Screens(screens), .. }
            if *window == SECOND && screens == &keys
    )));
    model.ui_test_open_window(SECOND).unwrap();
    for key in keys.iter().rev() {
        model.ui_test_move_screen(key, SECOND).unwrap();
    }
    model_for(&mut app, &model, WindowId::FIRST);
    model_for(&mut app, &model, SECOND);
    sent(&mut commands);

    // To the next open window: one command names every Screen of the group.
    run(&mut app, SECOND, KeyCommand::MoveScreenGroupToNextWindow);
    assert!(sent(&mut commands).iter().any(|command| {
        command.window() == SECOND
            && matches!(command.kind(), CommandKind::MoveScreensToWindow { screens, target }
                if screens == &keys && *target == WindowId::FIRST)
    }));
}

#[test]
fn the_screens_menu_moves_it_to_a_new_window_by_a_click() {
    use gpui_kit::{Modifiers, VisualTestContext};
    let (mut app, mut commands) = application();
    let mut model = WindowWorkspace::new(Uuid::new_v4());
    let keys = model
        .ui_test_local_screens_fixture(&["work", "notes"])
        .unwrap();
    model_for(&mut app, &model, WindowId::FIRST);
    sent(&mut commands);
    let (handle, view) = app
        .update(|cx| Windows::ui_test_window(WindowId::FIRST, cx))
        .unwrap();
    let mut window = VisualTestContext::from_window(handle, &app);
    let key = keys[1].clone();
    // The menu a right click on the Screen's row opens.
    window.update(|window, cx| {
        cx.set_reduce_motion(true);
        window.resize(gpui_kit::size(gpui_kit::px(900.), gpui_kit::px(620.)));
        view.update(cx, |workspace, cx| {
            workspace.drawer_visible = true;
            let at = gpui_kit::point(gpui_kit::px(60.), gpui_kit::px(120.));
            workspace.open_screen_menu(&key, at, window, cx);
        });
        window.draw(cx).clear(cx);
    });
    let entry = window
        .debug_bounds("popover-move-to-new-window")
        .expect("the menu's entry");
    window.simulate_click(entry.center(), Modifiers::default());
    window.run_until_parked();
    assert!(sent(&mut commands).iter().any(|command| matches!(
        command.kind(),
        CommandKind::OpenWindow { start: WindowStart::Screen(screen), .. } if screen == &keys[1]
    )));
    assert_eq!(app.update(|cx| Windows::count(cx)), 2);
}

#[test]
fn a_hosts_screen_changes_windows_with_its_terminal_view() {
    let (mut app, mut commands) = application();
    let mut model = WindowWorkspace::new(Uuid::new_v4());
    let local = model.ui_test_local_screen_fixture("work").unwrap();
    let (remote, _) = model.ui_test_remote_terminal_fixture("host.test").unwrap();
    assert_ne!(remote.source_id(), local.source_id());
    model_for(&mut app, &model, WindowId::FIRST);
    assert_eq!(shown(&mut app, WindowId::FIRST), Some(remote.clone()));
    let views = |app: &mut TestAppContext, id: WindowId| -> Vec<EntityId> {
        let Some(view) = view(app, id) else {
            return Vec::new();
        };
        app.update(|cx| {
            view.read(cx)
                .panes
                .iter()
                .filter(|(pane, _)| pane.source_id() == remote.source_id())
                .map(|(_, pane)| pane.terminal.entity_id())
                .collect()
        })
    };
    let before = views(&mut app, WindowId::FIRST);
    assert_eq!(before.len(), 1, "the host Screen's terminal view");
    sent(&mut commands);

    // The host's Screen goes to a new window over the connection the
    // application already has: no command connects the host again.
    run(&mut app, WindowId::FIRST, KeyCommand::MoveScreenToNewWindow);
    assert_eq!(app.update(|cx| Windows::count(cx)), 2);
    let opened = sent(&mut commands);
    assert!(opened.iter().any(|command| matches!(
        command.kind(),
        CommandKind::OpenWindow { window, start: WindowStart::Screen(screen), .. }
            if *window == SECOND && screen == &remote
    )));
    assert!(!opened
        .iter()
        .any(|command| matches!(command.kind(), CommandKind::ConnectHost { .. })));

    model.ui_test_open_window(SECOND).unwrap();
    model.ui_test_move_screen(&remote, SECOND).unwrap();
    model_for(&mut app, &model, WindowId::FIRST);
    model_for(&mut app, &model, SECOND);
    assert_eq!(shown(&mut app, SECOND), Some(remote.clone()));
    assert_eq!(shown(&mut app, WindowId::FIRST), Some(local));
    assert!(views(&mut app, WindowId::FIRST).is_empty());
    assert_eq!(
        views(&mut app, SECOND),
        before,
        "the same terminal view, with what it shows"
    );

    // Closing the window that holds only the host's Screen detaches it:
    // its sessions stay on the host, so nothing is assessed or asked.
    sent(&mut commands);
    run(&mut app, SECOND, KeyCommand::CloseWindow);
    let closing = sent(&mut commands);
    assert!(closing.iter().any(|command| matches!(
        command.kind(),
        CommandKind::DetachRemoteScreen { screen } if screen == &remote
    )));
    assert!(!closing.iter().any(|command| matches!(
        command.kind(),
        CommandKind::AssessClose { .. } | CommandKind::CloseWindow
    )));
}

#[test]
fn drawer_pinning_is_per_window_and_persists_when_all_windows_agree() {
    use splitty_client_core::appearance::{
        test_support::{settings_snapshot_with_pin, Availability},
        DrawerVisibilityOutcome, DrawerVisibilityResult,
    };

    let (mut app, mut commands) = application();
    let owner = Uuid::new_v4();
    let mut model = WindowWorkspace::new(owner);
    let keys = model
        .ui_test_local_screens_fixture(&["work", "notes"])
        .unwrap();
    model_for(&mut app, &model, WindowId::FIRST);
    sent(&mut commands);

    // Open a second window and prime both with saved `drawer.pinned = true`.
    run(&mut app, WindowId::FIRST, KeyCommand::MoveScreenToNewWindow);
    model.ui_test_open_window(SECOND).unwrap();
    model.ui_test_move_screen(&keys[1], SECOND).unwrap();
    model_for(&mut app, &model, WindowId::FIRST);
    model_for(&mut app, &model, SECOND);
    let deliver_appearance = |app: &mut TestAppContext, generation: u64, pinned: bool| {
        let snapshot = settings_snapshot_with_pin(owner, generation, Availability::Full, pinned);
        for id in [WindowId::FIRST, SECOND] {
            let update = Update::Appearance(snapshot.clone());
            let update = if id == WindowId::FIRST {
                update
            } else {
                Update::ForWindow {
                    window: id,
                    update: Box::new(update),
                }
            };
            app.update(|cx| Windows::ui_test_deliver(update, cx));
        }
        app.run_until_parked();
    };
    deliver_appearance(&mut app, 1, true);
    sent(&mut commands);

    let pinned = |app: &mut TestAppContext, id: WindowId| {
        let view = view(app, id).unwrap();
        app.update(|cx| view.read(cx).drawer_pinned())
    };
    let toggle = |app: &mut TestAppContext, id: WindowId| {
        let view = view(app, id).unwrap();
        app.update(|cx| view.update(cx, |workspace, cx| workspace.toggle_drawer(cx)));
    };
    assert!(pinned(&mut app, WindowId::FIRST));
    assert!(pinned(&mut app, SECOND));

    // Unpinning only the second window leaves the first pinned and does not
    // overwrite the persisted default.
    toggle(&mut app, SECOND);
    assert!(pinned(&mut app, WindowId::FIRST));
    assert!(!pinned(&mut app, SECOND));
    assert!(!sent(&mut commands)
        .iter()
        .any(|c| matches!(c.kind(), CommandKind::SetDrawerVisibility { .. })));

    // An unrelated appearance broadcast (same `drawer.pinned`) keeps the
    // second window unpinned.
    deliver_appearance(&mut app, 2, true);
    assert!(pinned(&mut app, WindowId::FIRST));
    assert!(!pinned(&mut app, SECOND));

    // Unpinning the first window too makes all open windows agree on `false`,
    // so the new default is persisted.
    toggle(&mut app, WindowId::FIRST);
    assert!(!pinned(&mut app, WindowId::FIRST));
    assert!(!pinned(&mut app, SECOND));
    let request_id = sent(&mut commands)
        .into_iter()
        .find_map(|c| match c.kind() {
            CommandKind::SetDrawerVisibility {
                request_id,
                pinned: false,
                ..
            } => Some(*request_id),
            _ => None,
        })
        .expect("agreeing windows persist drawer.pinned = false");
    app.update(|cx| {
        Windows::ui_test_deliver(
            Update::DrawerVisibility(DrawerVisibilityResult {
                connection_id: owner,
                request_id,
                outcome: DrawerVisibilityOutcome::Confirmed(false),
            }),
            cx,
        );
    });
    deliver_appearance(&mut app, 3, false);

    // Pinning only the second window again stays local and does not persist.
    sent(&mut commands);
    toggle(&mut app, SECOND);
    assert!(!pinned(&mut app, WindowId::FIRST));
    assert!(pinned(&mut app, SECOND));
    assert!(!sent(&mut commands)
        .iter()
        .any(|c| matches!(c.kind(), CommandKind::SetDrawerVisibility { .. })));

    // An explicit Settings change to `drawer.pinned = true` updates all windows.
    deliver_appearance(&mut app, 4, true);
    assert!(pinned(&mut app, WindowId::FIRST));
    assert!(pinned(&mut app, SECOND));
}

/// settings, HTML Files That Run By Themselves (A window that opens later): it
/// gets what every window shows as it is, also what came behind something else.
#[test]
fn a_new_window_starts_with_the_latest_of_what_every_window_shows() {
    use splitty_client_core::appearance::test_support::{settings_snapshot, Availability};
    use splitty_client_core::ports::ForwardSnapshot;
    let (mut app, _commands) = application();
    let owner = Uuid::new_v4();
    let mut model = WindowWorkspace::new(owner);
    let keys = model
        .ui_test_local_screens_fixture(&["work", "notes"])
        .unwrap();
    model_for(&mut app, &model, WindowId::FIRST);
    let token = model.lifecycle_token();
    let settings = |generation| settings_snapshot(owner, generation, Availability::Full);
    let forwards = |generation| {
        let list = ForwardSnapshot::ui_test_fixture(token, generation, Some("[]"), None);
        Update::Forwards(Arc::new(list.unwrap()))
    };
    let nothing = || Update::Status(String::new());
    for batch in [
        vec![Update::Appearance(settings(1)), forwards(1)],
        vec![nothing(), Update::Appearance(settings(2)), forwards(2)],
        vec![forwards(3), nothing(), Update::Appearance(settings(3))],
        vec![nothing(), forwards(4), forwards(5)],
    ] {
        app.update(|cx| Windows::ui_test_deliver_batch(batch, cx));
    }
    run(&mut app, WindowId::FIRST, KeyCommand::MoveScreenToNewWindow);
    model.ui_test_open_window(SECOND).unwrap();
    model.ui_test_move_screen(&keys[0], SECOND).unwrap();
    model_for(&mut app, &model, WindowId::FIRST);
    // Its model may come behind something as well.
    let first = Update::Workspace(Box::new(model.projection(SECOND).unwrap()));
    let batch = [nothing(), first].map(|update| Update::ForWindow {
        window: SECOND,
        update: Box::new(update),
    });
    app.update(|cx| Windows::ui_test_deliver_batch(batch.into(), cx));
    app.run_until_parked();
    let view = view(&mut app, SECOND).unwrap();
    app.update(|cx| {
        let view = view.read(cx);
        assert_eq!(view.settings.read(cx).ui_test_generation(), Some(3));
        let forwards = view.ports.snapshot.as_ref();
        assert_eq!(forwards.map(|list| list.generation()), Some(5));
    });
}

/// The HTML file of a viewer pane in window `id`, with its content there.
fn html_file(app: &mut TestAppContext, model: &mut WindowWorkspace, id: WindowId, screen: &str) {
    use super::command_tests::{no_floats, side_by_side};
    use splitty_client_core::native_workspace::{ViewerContent, ViewerUpdate};
    let source = model.lifecycle_token();
    model.ui_test_reviews(source.source_id());
    let (terminal, viewer) = (format!("p-{screen}"), format!("v-{screen}"));
    let mut root = side_by_side().to_string();
    for (from, to) in [("p0", &terminal), ("p1", &viewer)] {
        root = root.replace(&format!("\"{from}\""), &format!("\"{to}\""));
    }
    let root: serde_json::Value = serde_json::from_str(&root).unwrap();
    let event = serde_json::json!({"type":"mux.screen_snapshot","screen":{
        "id":screen,"revision":5,"root":root,"floating":no_floats(),
        "panes":{
            &terminal:{"id":terminal,"sessionId":format!("s-{screen}")},
            &viewer:{"id":viewer,"role":"viewer","viewer":{
                "source":{"kind":"file","path":format!("/srv/{screen}.html")},
                "originPaneId":terminal,"revision":5
            }}
        },
        "sessions":{format!("s-{screen}"):{"id":format!("s-{screen}"),"status":"running"}}
    }});
    let connection = source.connection_id();
    let mut local = model.source_mut(source.source_id()).unwrap();
    local.apply_snapshot(connection, &event).unwrap();
    drop(local);
    model_for(app, model, id);
    let shown = view(app, id).unwrap();
    app.update(|cx| {
        shown.update(cx, |view, cx| {
            view.sync_viewers(cx);
            let content = ViewerContent::Document {
                version: "1".into(),
                bytes: b"<p>one".to_vec().into(),
            };
            let source = view.selected_model().unwrap().source_token();
            view.viewer_update(
                ViewerUpdate {
                    source,
                    pane: viewer.clone(),
                    picture: 0,
                    content,
                },
                cx,
            );
            view.verify_test_document(&viewer, cx);
        })
    });
}

/// How many files run in the windows.
fn running(app: &mut TestAppContext) -> usize {
    for _ in 0..2 {
        for id in [WindowId::FIRST, SECOND] {
            let window = app.update(|cx| Windows::ui_test_window(id, cx));
            let Some((handle, view)) = window else {
                continue;
            };
            app.update(|cx| {
                handle
                    .update(cx, |_, window, cx| {
                        view.update(cx, |view, cx| view.sync_running(window, cx))
                    })
                    .unwrap()
            });
            app.run_until_parked();
        }
    }
    crate::web_view::fake::Document::all().len()
}

/// Turns HTML files on or off in window `id`, as the switch in its settings
/// does, and gives the request for it.
fn run_html(
    app: &mut TestAppContext,
    commands: &mut mpsc::Receiver<WorkerCommand>,
    id: WindowId,
    runs: bool,
) -> Uuid {
    sent(commands);
    let view = view(app, id).unwrap();
    app.update(|cx| {
        let settings = view.read(cx).settings.clone();
        settings.update(cx, |settings, cx| settings.ui_test_run_html(runs, cx));
    });
    let mut sent = sent(commands).into_iter();
    let request = sent.find_map(|command| match command.kind() {
        CommandKind::UpdateSettings { request_id, .. } => Some(*request_id),
        _ => None,
    });
    request.expect("the change is on its way")
}

/// settings, HTML Files That Run By Themselves (A window that opens later, The
/// confirmation is lost): "off" is for the app, whatever has become of it.
#[test]
fn html_files_that_were_turned_off_run_in_no_window() {
    use splitty_client_core::appearance::test_support::settings_snapshot_for_html;
    use splitty_client_core::local_service::{
        SettingsReconciled, SettingsWriteOutcome, SettingsWriteResult,
    };
    use splitty_client_core::settings::{SettingsDomain, SettingsField};
    let reason = || "no answer".to_owned();
    let confirmed = SettingsWriteOutcome::Confirmed;
    // What the service has said when the other window opens, and has saved.
    for (outcome, is_saved) in [
        (None, true),
        (Some(confirmed.clone()), true),
        (
            Some(SettingsWriteOutcome::Uncertain { reason: reason() }),
            true,
        ),
        (
            Some(SettingsWriteOutcome::Uncertain { reason: reason() }),
            false,
        ),
        (
            Some(SettingsWriteOutcome::Rejected { reason: reason() }),
            false,
        ),
    ] {
        let (mut app, mut commands) = application();
        let owner = Uuid::new_v4();
        let mut model = WindowWorkspace::new(owner);
        let screens = ["work", "notes"];
        let keys = model.ui_test_local_screens_fixture(&screens).unwrap();
        model_for(&mut app, &model, WindowId::FIRST);
        let deliver =
            |app: &mut TestAppContext, windows: &[WindowId], update: &dyn Fn() -> Update| {
                for id in windows {
                    let update = match *id {
                        WindowId::FIRST => update(),
                        window => Update::ForWindow {
                            window,
                            update: Box::new(update()),
                        },
                    };
                    app.update(|cx| Windows::ui_test_deliver(update, cx));
                }
            };
        let told = |app: &mut TestAppContext, windows: &[WindowId], generation, runs| {
            let snapshot = settings_snapshot_for_html(owner, generation, runs);
            deliver(app, windows, &|| Update::Appearance(snapshot.clone()));
        };
        let answered = |app: &mut TestAppContext, id, request, generation, outcome| {
            let field = SettingsField::RunHtml;
            let result =
                SettingsWriteResult::ui_test_fixture(owner, request, field, generation, outcome);
            deliver(app, &[id], &|| Update::SettingsWrite(result.clone()));
        };
        let both = [WindowId::FIRST, SECOND];
        told(&mut app, &both[..1], 1, true);
        html_file(&mut app, &mut model, WindowId::FIRST, "work");
        assert_eq!(running(&mut app), 1);

        let off = run_html(&mut app, &mut commands, WindowId::FIRST, false);
        assert_eq!(running(&mut app), 0);
        if let Some(outcome) = &outcome {
            answered(&mut app, WindowId::FIRST, off, 2, outcome.clone());
        }
        run(&mut app, WindowId::FIRST, KeyCommand::MoveScreenToNewWindow);
        model.ui_test_open_window(SECOND).unwrap();
        model.ui_test_move_screen(&keys[0], SECOND).unwrap();
        model_for(&mut app, &model, WindowId::FIRST);
        model_for(&mut app, &model, SECOND);
        html_file(&mut app, &mut model, SECOND, "work");
        html_file(&mut app, &mut model, WindowId::FIRST, "notes");
        assert_eq!(running(&mut app), 0, "{outcome:?}");
        // Settings from before the change arrive late, and then the answer.
        told(&mut app, &both, 1, true);
        if outcome.is_none() {
            answered(&mut app, WindowId::FIRST, off, 2, confirmed.clone());
        }
        if matches!(outcome, Some(SettingsWriteOutcome::Uncertain { .. })) {
            let requests = vec![(SettingsField::RunHtml, off)];
            let domain = SettingsDomain::Appearance;
            let read = SettingsReconciled::ui_test_fixture(owner, 2, domain, requests);
            deliver(&mut app, &both, &|| {
                Update::SettingsReconciled(read.clone())
            });
        }
        assert_eq!(running(&mut app), 0, "{outcome:?}");
        // The next settings decide, for both.
        told(&mut app, &both[..1], 2, !is_saved);
        if is_saved {
            assert_eq!(running(&mut app), 0, "the other one still has the old ones");
        }
        told(&mut app, &both[1..], 2, !is_saved);
        assert_eq!(
            running(&mut app),
            if is_saved { 0 } else { 2 },
            "{outcome:?}"
        );
        if is_saved {
            // Either window can turn it on again.
            let on = run_html(&mut app, &mut commands, SECOND, true);
            answered(&mut app, SECOND, on, 3, confirmed.clone());
            told(&mut app, &both, 3, true);
            assert_eq!(running(&mut app), 2, "{outcome:?}");
        }
        // It holds no longer than that, and works once more.
        let off = run_html(&mut app, &mut commands, SECOND, false);
        assert_eq!(running(&mut app), 0);
        answered(&mut app, SECOND, off, 4, confirmed.clone());
        told(&mut app, &both, 4, false);
        told(&mut app, &both, 5, true);
        assert_eq!(running(&mut app), 2);
        // Its window closes before the change is sent, and the answer finds
        // none any more.
        let off = run_html(&mut app, &mut commands, SECOND, false);
        model.ui_test_close_window(SECOND, WindowId::FIRST).unwrap();
        deliver(&mut app, &both[1..], &|| Update::WindowClosed {
            window: SECOND,
        });
        model_for(&mut app, &model, WindowId::FIRST);
        assert!(view(&mut app, SECOND).is_none());
        assert_eq!(running(&mut app), 0);
        let refused = SettingsWriteOutcome::Rejected { reason: reason() };
        answered(&mut app, SECOND, off, 0, refused);
        told(&mut app, &both[..1], 5, true);
        assert_eq!(running(&mut app), 1);
        // Nothing takes the change any more, so there is none.
        drop(commands);
        let first = view(&mut app, WindowId::FIRST).unwrap();
        app.update(|cx| {
            let settings = first.read(cx).settings.clone();
            settings.update(cx, |settings, cx| settings.ui_test_run_html(false, cx));
        });
        assert_eq!(running(&mut app), 1);
        app.update(|cx| first.update(cx, |view, _| view.viewers.clear()));
    }
}
