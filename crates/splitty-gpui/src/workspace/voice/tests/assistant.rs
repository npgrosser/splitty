//! The assistant in a window.
mod files;
use super::super::acts::{Ground, Next};
use super::super::mode::{Agrees, ASKED, UNANSWERED};
use super::*;
use crate::terminal::{LocalAction, ScrollStep};
use crate::voice::Membership;
use crate::workspace::command_tests::{agent_model, model, no_floats, side_by_side, tabs};
use crate::workspace::screenshot;
use agentctl_protocol::Status;
use gpui_kit::SharedString;
use gpui_kit::{point, MouseButton};
use serde_json::Value;
use splitty_client_core::assistant::{
    Action, Goal, Outcome, Stage, CHANGED, PICTURED, RESTLESS, UNSEEN,
};
use splitty_client_core::hub::{HostDirectorySnapshot, HostDirectoryState, HubUpdate};
use splitty_client_core::templates::{
    Skill, Skills, SkillsRequest, TemplateApiOutcome, TemplateApiRequest, TemplateApiResult,
    TemplateCatalogSnapshot, TemplateDraft,
};
use splitty_client_core::workspace::{CloseImpact, ScreenKey, SourceToken};
use splitty_voice::capture::Sound;
use splitty_voice::costs::{self, Amount, Item, Usage};
use splitty_voice::plan::{Payer, Plan, Provider};
use splitty_voice::settings::Asks;
use splitty_voice::settings::{Place, Spot};
use splitty_voice::testing::{call, incomplete, told, Fake};
use splitty_voice::{ear, scribe};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use uuid::Uuid;

/// The mode is open: with its panel, or as a small island.
fn is_open(window: &mut VisualTestContext) -> bool {
    let parts = ["assistant", "assistant-pill"];
    parts.map(|part| window.debug_bounds(part).is_some()) != [false; 2]
}

/// Whether the next key goes into the panel.
fn has_keyboard(window: &mut VisualTestContext, view: &Entity<Workspace>) -> bool {
    update(window, view, |w, window, cx| {
        let mode = w.voice.mode.as_ref();
        mode.is_some_and(|mode| mode.has_keyboard(window, cx))
    })
}

/// The service shows what the window has asked for.
fn show(window: &mut VisualTestContext, view: &Entity<Workspace>, screen: &ScreenKey) {
    update(window, view, |w, window, cx| {
        let mut model = w.model.clone().unwrap();
        model.select(model.lifecycle_token(), screen).unwrap();
        w.reconcile(model, window, cx);
    });
}

/// The Screen that the window wants to see.
fn wanted(commands: &[WorkerCommand]) -> Option<ScreenKey> {
    commands.iter().find_map(|command| match command.kind() {
        Command::SwitchScreen(screen) => Some(screen.clone()),
        _ => None,
    })
}

/// The user has been connected to this host before.
fn knows(window: &mut VisualTestContext, view: &Entity<Workspace>, target: &str, screens: &[&str]) {
    update(window, view, |w, _, _| {
        let owner = w.lifecycle_token().unwrap().connection_id();
        let known = HostDirectorySnapshot::ui_test_seen_fixture(owner, target, screens);
        w.hosts.set_owner(owner);
        assert!(w.hosts.accept(HubUpdate {
            connection_id: owner,
            generation: 1,
            state: HostDirectoryState::Ready(Arc::new(known)),
        }));
    });
}

/// Waits until the window connects this host, and until its panel shows that.
fn connects(
    window: &mut VisualTestContext,
    view: &Entity<Workspace>,
    receiver: &mut mpsc::Receiver<WorkerCommand>,
    host: &str,
) {
    let is_it = |command: &WorkerCommand| matches!(command.kind(), Command::ConnectHost { target } if target == host);
    until(window, "the connection", |_| {
        sent(receiver).iter().any(is_it).then_some(())
    });
    update(window, view, |w, window, cx| {
        assert_eq!(w.drawer_popover_host(), Some(host));
        let mode = w.voice.mode.as_ref().unwrap();
        assert!(
            !mode.has_keyboard(window, cx),
            "a password goes to the host"
        );
    });
}

/// A program begins in the terminal of `attached_model`, or has ended.
fn runs(view: &Entity<Workspace>, window: &mut VisualTestContext, is_busy: bool) {
    run_in(view, window, &[is_busy]);
}

/// The Screen has a terminal for each of these. A program runs there or not.
fn run_in(view: &Entity<Workspace>, window: &mut VisualTestContext, busy: &[bool]) {
    let ids: Vec<_> = (0..busy.len()).map(|at| format!("p{at}")).collect();
    let ids: Vec<_> = ids.iter().map(String::as_str).collect();
    lay_out(view, window, &tabs(&ids, "p0"), busy);
}

/// The same with the terminals in this order.
fn lay_out(view: &Entity<Workspace>, window: &mut VisualTestContext, root: &Value, busy: &[bool]) {
    static REVISION: AtomicU64 = AtomicU64::new(3);
    let revision = REVISION.fetch_add(1, Ordering::Relaxed);
    let (mut panes, mut sessions) = (json!({}), json!({}));
    for (at, is_busy) in busy.iter().enumerate() {
        let (pane, session) = (format!("p{at}"), format!("s{at}"));
        panes[&pane] = json!({"id": pane, "sessionId": session});
        sessions[&session] = json!({"id": session, "status": "running", "busy": is_busy});
    }
    update(window, view, |w, window, cx| {
        let mut model = w.model.clone().unwrap();
        let owner = model.lifecycle_token();
        let mut source = model.source_mut(owner.source_id()).unwrap();
        let screen = json!({
            "id": "work", "revision": revision, "root": root, "floating": no_floats(),
            "panes": panes, "sessions": sessions,
        });
        let screen = json!({"type": "mux.screen_snapshot", "screen": screen});
        source
            .apply_snapshot(owner.connection_id(), &screen)
            .unwrap();
        for at in 0..busy.len() {
            source.observe_attached(owner.connection_id(), &format!("s{at}"));
        }
        drop(source);
        w.reconcile(model, window, cx);
    });
}

/// What the open ear tells this window.
fn hears(window: &mut VisualTestContext, view: &Entity<Workspace>, event: ear::Event) {
    update(window, view, |w, _, cx| w.assistant_hears(event, cx));
    window.run_until_parked();
}

/// Somebody begins to speak. They go on until this is dropped.
fn begins(
    window: &mut VisualTestContext,
    view: &Entity<Workspace>,
) -> mpsc::UnboundedSender<Sound> {
    let (sound, receiver) = mpsc::unbounded_channel();
    for _ in 0..10 {
        sound.send(Sound::Samples(vec![700; 1200])).unwrap();
    }
    hears(window, view, ear::Event::Speaks(receiver));
    sound
}

/// Somebody speaks for half a second.
fn speaks(window: &mut VisualTestContext, view: &Entity<Workspace>) {
    drop(begins(window, view));
    hears(window, view, ear::Event::Pauses);
}

fn asks(window: &mut VisualTestContext, view: &Entity<Workspace>) -> Vec<Action> {
    update(window, view, |w, _, _| {
        let asks = w.voice.mode.as_ref().map(|mode| mode.asked_for());
        let asks = asks.unwrap_or_default().into_iter();
        asks.map(|(action, _)| action).collect()
    })
}

/// The user is asked for this reason.
fn is_asked(window: &mut VisualTestContext, view: &Entity<Workspace>) -> SharedString {
    until(window, "the question", |window| {
        update(window, view, |w, _, _| {
            let asked = w.voice.mode.as_ref()?.asked_for();
            asked.into_iter().next().map(|(_, why)| why)
        })
    })
}

/// Two Screens with a terminal each.
fn two_terminals() -> WindowWorkspace {
    with_second_terminal(two_screens(), None)
}

/// The same, with shells whose processes are known: agents are looked for there.
fn two_shells() -> WindowWorkspace {
    let mut model = agent_model();
    model
        .ui_test_screen_order_fixture(&[("work", "Work"), ("second", "Second")], None)
        .unwrap();
    with_second_terminal(model, Some(41))
}

fn with_second_terminal(mut model: WindowWorkspace, shell: Option<u32>) -> WindowWorkspace {
    let owner = model.lifecycle_token();
    let mut source = model.source_mut(owner.source_id()).unwrap();
    let screen = json!({
        "id": "second", "revision": 2, "root": tabs(&["q0"], "q0"), "floating": no_floats(),
        "panes": {"q0": {"id": "q0", "sessionId": "t0"}},
        "sessions": {"t0": {"id": "t0", "status": "running"}},
    });
    let screen = json!({"type": "mux.screen_snapshot", "screen": screen});
    source
        .apply_snapshot(owner.connection_id(), &screen)
        .unwrap();
    if shell.is_none() {
        source.observe_attached(owner.connection_id(), "t0");
    }
    drop(source);
    if let Some(shell) = shell {
        model
            .ui_test_attach(owner.source_id(), "t0", shell)
            .unwrap();
    }
    model
}

/// The Screens that are open, in their order.
fn opened(window: &mut VisualTestContext, view: &Entity<Workspace>) -> [ScreenKey; 2] {
    update(window, view, |w, _, _| {
        let opened = w.model.as_ref().unwrap().opened();
        [0, 1].map(|place| opened[place].key().clone())
    })
}

/// The picture for an agent is on its host.
fn stored(
    window: &mut VisualTestContext,
    view: &Entity<Workspace>,
    (source, request_id): (SourceToken, Uuid),
) {
    let stored = FileUpdate::Stored {
        source,
        request_id,
        paths: vec!["/tmp/screenshot.png".into()],
    };
    update(window, view, |w, window, cx| {
        w.file_update(stored, window, cx)
    });
}

/// The user has turned the assistant on.
fn talking() -> VoiceSettings {
    VoiceSettings {
        assistant: true,
        // An island as well, unless the drawer is pinned.
        place: Place::Sidebar,
        ..VoiceSettings::default()
    }
}

/// The mode listens only once the user wants that.
fn typing() -> VoiceSettings {
    VoiceSettings {
        listen: false,
        ..talking()
    }
}

/// What opens it on this system.
const OPENS: &str = if cfg!(target_os = "macos") {
    "alt-cmd-s"
} else {
    "alt-s"
};

/// The window types this for the mode and sends it.
fn asks_for(window: &mut VisualTestContext, text: &str) {
    tap(window, OPENS);
    goes_on(window, text);
}

/// The same while it is open.
fn goes_on(window: &mut VisualTestContext, text: &str) {
    window.simulate_input(text);
    window.simulate_keystrokes("enter");
    up(window, "enter");
}

/// It leaves by itself once it is done and the user goes on elsewhere.
fn closes(window: &mut VisualTestContext, view: &Entity<Workspace>) {
    update(window, view, |w, window, cx| {
        w.assistant_returns_keyboard(window, cx)
    });
    let since = Instant::now();
    while is_open(window) {
        assert!(since.elapsed() < Duration::from_secs(10), "it stays open");
        pass(window, 100);
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The page with the settings, in a window that shows all of it.
fn shows_page(window: &mut VisualTestContext, view: &Entity<Workspace>) {
    window.simulate_resize(size(px(1200.), px(2000.)));
    update(window, view, |w, window, cx| {
        w.show_assistant_page(window, cx)
    });
    until(window, "the page", |window| {
        window.debug_bounds("assistant-page").map(|_| ())
    });
}

/// The lines of the application to the model and to the one who writes down
/// what is said, in whichever order they come.
async fn both(fake: &Fake) -> (Session, Session) {
    let (first, second) = (fake.accept().await, fake.accept().await);
    match first.place == "responses" {
        true => (first, second),
        false => (second, first),
    }
}

/// The model wants this for a goal.
fn act(id: &str, name: &str, goal: &str, is_last: bool, mut arguments: Value) -> Value {
    (arguments["goal"], arguments["last"]) = (json!(goal), json!(is_last));
    call(id, name, &arguments)
}

/// The model has reached a goal.
fn done(id: &str, goal: &str, said: &str) -> Value {
    call(
        id,
        "done",
        &json!({"goal": goal, "state": "reached", "say": said}),
    )
}

fn harmless() -> Value {
    json!({"asked": true, "effect": "harmless", "why": ""})
}

#[test]
fn without_a_key_the_assistant_leads_to_its_settings() {
    with_view(|window, view| {
        let _receiver = setup(window, &view, attached_model());
        let nobody = Service::local(9);
        let _directory = speech(window, &nobody, None, talking());
        tap(window, OPENS);
        until(window, "the page", |window| {
            window.debug_bounds("voice-key-save").map(|_| ())
        });
        let _directory = speech(window, &nobody, Some(key()), talking());
        window.refresh().unwrap();
        pass(window, 0);
        assert!(window.debug_bounds("voice-key-remove").is_some());
        tap(window, OPENS);
        assert!(is_open(window));
    });
}

/// Whoever types goes on with that, since their next words must not run in a
/// terminal. It leaves once they go on elsewhere, and hears later what has
/// changed meanwhile, also where that is as before again.
#[test]
fn a_typed_request_acts_and_the_mode_stays_for_the_next() {
    let (service, script) = serve(|fake| async move {
        let mut mind = fake.accept().await;
        assert_eq!(mind.place, "responses");
        let told_now = told(&mind.asked().await);
        let is_there = |list: &str| list.contains("screen s1 \"Work\" (visible)");
        assert!(is_there(&told_now[0]), "{told_now:?}");
        assert!(told_now[0].contains("screen s2 \"Second\""), "{told_now:?}");
        assert_eq!(told_now[1], "user: [typed] geh zu second");
        let show = act("c1", "show", "Second", true, json!({"target": "s2"}));
        mind.respond("r1", [show]).await;
        let told_later = told(&mind.asked().await);
        assert!(told_later[0].starts_with("c1: "), "{told_later:?}");
        assert!(is_there(&told_later[1]), "{told_later:?}");
        mind.respond("r2", []).await;
        mind.rest().await;
    });
    with_view(|window, view| {
        let mut receiver = setup(window, &view, two_screens());
        let _directory = speech(window, &service, Some(key()), typing());
        window.update(|window, _| window.activate_window());
        tap(window, OPENS);
        assert!(is_open(window));
        window.simulate_input("geh zu second");
        let mut commands = press(window, &mut receiver, "enter");
        assert!(inputs(&commands).is_empty(), "the terminal gets none of it");
        until(window, "the goal", |window| {
            window.debug_bounds("assistant-goal-0").map(|_| ())
        });
        let second = until(window, "the way there", |_| {
            commands.extend(sent(&mut receiver));
            wanted(&commands)
        });
        assert_eq!(second.screen_id(), "second");
        show(window, &view, &second);
        pass(window, 6000);
        assert!(is_open(window) && has_keyboard(window, &view));
        // Back with a shortcut of their own, they go on there.
        window.simulate_keystrokes("alt-1");
        let work = wanted(&sent(&mut receiver)).unwrap();
        show(window, &view, &work);
        assert!(is_open(window) && !has_keyboard(window, &view));
        closes(window, &view);
        update(window, &view, |w, window, cx| {
            assert!(w.focus.contains_focused(window, cx), "it had the keyboard");
        });
        asks_for(window, "und jetzt?");
        pass(window, 500);
    });
    script.join().unwrap();
}

/// "Go to the next agent": one that has finished out of sight, and not the one
/// that is as ready but was seen.
#[test]
fn it_goes_to_the_agent_that_is_in_the_inbox() {
    let (service, script) = serve(|fake| async move {
        let mut mind = fake.accept().await;
        let first = told(&mind.asked().await);
        let inbox = |list: &str| {
            let mut lines = list.lines();
            let line = lines.find(|line| line.starts_with("inbox of agents: "));
            line.map(str::to_owned)
        };
        let line = inbox(&first[0]).unwrap();
        let id = line.strip_prefix("inbox of agents: ").unwrap();
        let id = id.strip_suffix(" (finished)").unwrap();
        let pane = first[0]
            .lines()
            .skip_while(|line| !line.contains("\"Second\""));
        let pane = pane.skip(1).next().unwrap();
        assert!(pane.contains(&format!("pane {id} chat")), "{first:?}");
        mind.respond(
            "r1",
            [act("c1", "show", "Next", true, json!({"target": id}))],
        )
        .await;
        let later = told(&mind.asked().await);
        let lines: Vec<_> = later.iter().filter_map(|part| inbox(part)).collect();
        assert_eq!(lines.last().unwrap(), "inbox of agents: empty", "{later:?}");
        let stays = format!("pane {id} chat");
        assert!(later.iter().any(|part| part.contains(&stays)), "{later:?}");
        mind.respond("r2", [done("c2", "More", "Nobody waits.")])
            .await;
        // The same line again is about another result.
        let again = told(&mind.asked().await);
        let lines: Vec<_> = again.iter().filter_map(|part| inbox(part)).collect();
        assert_eq!(lines, [line.as_str()], "{again:?}");
        mind.respond("r3", [done("c3", "Who", "Codex.")]).await;
        let twice = told(&mind.asked().await);
        let lines: Vec<_> = twice.iter().filter_map(|part| inbox(part)).collect();
        assert_eq!(lines, [line.as_str()], "{twice:?}");
        mind.respond("r4", [done("c4", "Again", "Codex again.")])
            .await;
        mind.rest().await;
    });
    with_view(|window, view| {
        let mut receiver = setup(window, &view, two_shells());
        let _directory = speech(window, &service, Some(key()), typing());
        window.update(|window, _| window.activate_window());
        update(window, &view, |w, _, cx| {
            w.fixture_running(&["p0", "q0"], false, cx);
            w.fixture_conversation("work", cx);
        });
        pass(window, 1500);
        for status in [Status::Busy, Status::Idle] {
            for pane in ["p0", "q0"] {
                update(window, &view, |w, _, cx| w.fixture_status(pane, status, cx));
            }
        }
        sent(&mut receiver);
        asks_for(window, "geh zum nächsten offenen Agenten");
        let mut commands = Vec::new();
        let second = until(window, "the way there", |_| {
            commands.extend(sent(&mut receiver));
            wanted(&commands)
        });
        assert_eq!(second.screen_id(), "second");
        show(window, &view, &second);
        // Once it was in view for a while, it has been seen.
        pass(window, 1500);
        assert!(inputs(&commands).is_empty(), "nothing is sent to it");
        let says = |window: &mut VisualTestContext, text: &str, answer: usize| {
            goes_on(window, text);
            until(window, "the answer", |window| {
                update(window, &view, |w, _, _| {
                    let told = w.voice.mode.as_ref()?.goals.told();
                    (told.len() == answer).then_some(())
                })
            });
        };
        says(window, "und weiter", 1);
        window.deactivate_window();
        pass(window, 0);
        for (text, answer) in [("wer wartet?", 2), ("und jetzt?", 3)] {
            for status in [Status::Busy, Status::Idle] {
                update(window, &view, |w, _, cx| w.fixture_status("q0", status, cx));
            }
            says(window, text, answer);
        }
    });
    script.join().unwrap();
}

/// The model sees what has become of its command, and goes on from there.
#[test]
fn a_goal_is_pursued_until_it_is_reached() {
    let (service, script) = serve(|fake| async move {
        let mut mind = fake.accept().await;
        let list = told(&mind.asked().await).remove(0);
        assert!(
            list.contains("pane p1 terminal, at its shell prompt"),
            "{list}"
        );
        let run = |id: &str, command: &str| {
            let arguments = json!({"pane": "p1", "command": command});
            act(id, "run", "Codex starten", true, arguments)
        };
        mind.respond("r1", [run("c1", "Codex")]).await;
        let question = mind.judged(&harmless()).await;
        assert!(
            question.contains(r#""action":"run `Codex`""#)
                && question.contains(r#""words":["Codex starten"]"#),
            "{question}"
        );
        let result = told(&mind.asked().await).remove(0);
        let reason = "as data:\nzsh: command not found: Codex";
        assert!(
            result.starts_with("c1: p1: It is back at its prompt."),
            "{result}"
        );
        assert!(result.ends_with(reason), "{result}");
        mind.respond("r2", [run("c2", "codex")]).await;
        mind.rest().await;
    });
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let settings = VoiceSettings {
            contents: true,
            ..typing()
        };
        let _directory = speech(window, &service, Some(key()), settings);
        let terminal = update(window, &view, |w, _, _| w.focused_terminal().unwrap());
        let shows = |window: &mut VisualTestContext, text: &str| {
            window.update(|_, cx| {
                terminal.update(cx, |t, cx| t.feed(text.as_bytes(), false, cx));
            });
        };
        let mut typed = |window: &mut VisualTestContext| {
            until(window, "the command", |_| {
                let bytes = inputs(&sent(&mut receiver)).concat();
                (!bytes.is_empty()).then(|| String::from_utf8(bytes).unwrap())
            })
        };
        shows(window, "~ ❯ ");
        asks_for(window, "Codex starten");
        assert_eq!(typed(window), "Codex\r");
        shows(window, "Codex\r\nzsh: command not found: Codex\r\n~ ❯ ");
        assert_eq!(typed(window), "codex\r");
        // It takes messages once its input line is there.
        let mut cli = Cli::default();
        cli.codex = true;
        cli.paint(window, &terminal);
        update(window, &view, |w, _, cx| {
            w.fixture_agents_menu("p0", false, cx);
            w.fixture_new(cx);
        });
        closes(window, &view);
    });
    script.join().unwrap();
}

/// Splitty hears of an agent some seconds after its start.
#[test]
fn a_message_waits_for_an_agent_that_has_just_started() {
    let (service, script) = serve(|fake| async move {
        let mut mind = fake.accept().await;
        mind.asked().await;
        let copies =
            |id: &str, goal: &str, text: &str| act(id, "copy", goal, true, json!({"text": text}));
        let message = json!({"pane": "p1", "text": "Schau mal"});
        let message = act("c1", "message", "Codex", false, message);
        let after = copies("c2", "Codex", "nach Codex");
        let other = copies("c3", "Anderes", "sofort");
        mind.respond("r1", [message, after, other]).await;
        for _ in 0..3 {
            mind.judged(&harmless()).await;
        }
        mind.rest().await;
    });
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let _directory = speech(window, &service, Some(key()), typing());
        runs(&view, window, true);
        let terminal = update(window, &view, |w, _, _| w.focused_terminal().unwrap());
        asks_for(window, "sag Codex er soll schauen");
        let copied = |window: &mut VisualTestContext, text: &str| {
            let item = window.read_from_clipboard();
            (item?.text()? == text).then_some(())
        };
        until(window, "the other goal", |window| copied(window, "sofort"));
        pass(window, 5000);
        let waits = update(window, &view, |w, _, _| w.voice.next.len());
        assert_eq!(waits, 2, "the message, and what follows for its goal");
        let mut cli = Cli::default();
        cli.codex = true;
        cli.paint(window, &terminal);
        update(window, &view, |w, _, cx| {
            w.fixture_agents_menu("p0", false, cx)
        });
        until(window, "what follows the message", |window| {
            cli.run(window, &mut receiver, &terminal);
            copied(window, "nach Codex")
        });
        assert_eq!(cli.sent, ["Schau mal"]);
    });
    script.join().unwrap();
}

/// Whoever has begun a line of their own finds it as they have left it.
#[test]
fn nothing_is_typed_behind_the_words_of_the_user() {
    for is_dictated in [false, true] {
        let (service, script) = serve(move |fake| async move {
            let mut mind = fake.accept().await;
            mind.asked().await;
            let run = json!({"pane": "p1", "command": "htop"});
            let run = act("c1", "run", "htop", true, run);
            // It would throw the line away.
            let press = json!({"pane": "p1", "keys": ["ctrl+c"]});
            let press = act("c2", "press", "Abbrechen", true, press);
            mind.respond("r1", [run, press]).await;
            mind.judged(&harmless()).await;
            let results = told(&mind.asked().await);
            for refused in [
                "c1: Problem: The user has begun",
                "c2: Problem: The user has begun",
            ] {
                let is_refused = results.iter().any(|it| it.starts_with(refused));
                assert!(is_refused, "{results:?}");
            }
            let ends = [done("c3", "htop", ""), done("c4", "Abbrechen", "")];
            mind.respond("r2", ends).await;
            mind.rest().await;
        });
        with_view(|window, view| {
            let mut receiver = setup(window, &view, attached_model());
            let _directory = speech(window, &service, Some(key()), typing());
            let terminal = update(window, &view, |w, _, _| w.focused_terminal().unwrap());
            window.update(|_, cx| {
                terminal.update(cx, |t, cx| t.feed("~ ❯ ".as_bytes(), false, cx));
            });
            // Words of a dictation are on their way there, or it is typed.
            let queue = Rc::default();
            if is_dictated {
                window.update(|_, cx| terminal.update(cx, |t, _| t.hold(&queue)));
            }
            window.simulate_input("git commit ");
            let typed: &[u8] = if is_dictated { b"" } else { b"git commit " };
            assert_eq!(inputs(&sent(&mut receiver)).concat(), typed);
            asks_for(window, "starte htop");
            closes(window, &view);
            let after = inputs(&sent(&mut receiver)).concat();
            assert!(!is_dictated || after.is_empty(), "{after:?}");
            assert!(!String::from_utf8_lossy(&after).contains("htop"));
        });
        script.join().unwrap();
    }
}

/// What could do harm waits, and the user changes a word of it.
#[test]
fn a_grave_message_waits_for_a_new_key_and_leaves_the_draft_alone() {
    for confirms in ["tab", "enter"] {
        a_grave_message_waits_for(confirms);
    }
}

fn a_grave_message_waits_for(confirms: &'static str) {
    let (service, script) = serve(|fake| async move {
        let mut mind = fake.accept().await;
        let list = told(&mind.asked().await).remove(0);
        assert!(list.contains("pane p1 chat, "), "{list}");
        let message = json!({"pane": "p1", "text": "Ja, mach"});
        let message = act("c1", "message", "Freigabe", false, message);
        mind.respond("r1", [message]).await;
        let verdict = json!({"asked": true, "effect": "permission", "why": "Gibt etwas frei"});
        let question = mind.judged(&verdict).await;
        assert!(
            question.contains(r#"to an agent: \"Ja, mach\""#),
            "{question}"
        );
        let told = told(&mind.asked().await);
        assert_eq!(told[0], format!("c1: {ASKED}"));
        let news = "developer: [Splitty] For “Freigabe” the user has agreed to this: send this \
                    message to an agent: \"Ja, mach!\". It has the message.";
        assert_eq!(told.last().unwrap(), news);
        mind.respond("r2", [done("c2", "Freigabe", "")]).await;
        mind.rest().await;
    });
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let mut cli = Cli::default();
        let (panel, terminal, _requests) = open_chat(window, &view, &mut receiver, &mut cli);
        let _directory = speech(window, &service, Some(key()), typing());
        window.simulate_input("My own words");
        tap(window, OPENS);
        window.simulate_input("gib ihm die Freigabe");
        down(window, confirms, false);
        let shown =
            |window: &mut VisualTestContext| window.debug_bounds("assistant-asks").is_some();
        until(window, "the question", |window| shown(window).then_some(()));
        assert!(
            window.debug_bounds("assistant-frame").is_some(),
            "where it goes"
        );
        // A key that was meant for the field sends nothing.
        up(window, confirms);
        down(window, confirms, false);
        pass(window, 400);
        // Nor does one that is still down, and X11 does not say that it is.
        for is_held in [true, false] {
            down(window, confirms, is_held);
            assert!(shown(window));
        }
        cli.run(window, &mut receiver, &terminal);
        assert!(cli.sent.is_empty() && cli.keys.is_empty());
        up(window, confirms);
        // What they type is for the assistant, and Escape takes that back
        // before it means the question.
        window.simulate_input("nein");
        window.simulate_keystrokes("escape");
        assert!(shown(window));
        window.simulate_keystrokes("down");
        window.simulate_input("!");
        down(window, confirms, false);
        cli.run(window, &mut receiver, &terminal);
        assert_eq!(cli.sent, ["Ja, mach!"]);
        closes(window, &view);
        window.simulate_input(" go on");
        assert_eq!(draft(window, &panel), "My own words go on");
    });
    script.join().unwrap();
}

/// A yes that they had begun to say before the last change is for the wording
/// before it.
#[test]
fn a_spoken_yes_is_for_no_later_wording() {
    let (service, script) = serve(|fake| async move {
        let mut mind = fake.accept().await;
        mind.asked().await;
        let message = json!({"pane": "p1", "text": "Deploy"});
        let message = act("c1", "message", "Deploy", true, message);
        mind.respond("r1", [message]).await;
        while told(&mind.asked().await).last().unwrap() != "user: ja" {
            mind.respond("r", [call("n", "nothing", &json!({}))]).await;
        }
        mind.respond("r2", [call("c2", "nothing", &json!({}))])
            .await;
        mind.rest().await;
    });
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let mut cli = Cli::default();
        let (_panel, terminal, _requests) = open_chat(window, &view, &mut receiver, &mut cli);
        let settings = VoiceSettings {
            asks: Asks::Messages,
            ..typing()
        };
        let _directory = speech(window, &service, Some(key()), settings);
        asks_for(window, "sag Deploy");
        is_asked(window, &view);
        pass(window, 1000);
        let says_yes = |window: &mut VisualTestContext, begun: Instant| {
            update(window, &view, |w, window, cx| {
                w.assistant_is_told("ja", Some(begun), window, cx)
            });
            pass(window, 500);
        };
        let begun = window.executor().now();
        pass(window, 300);
        window.simulate_keystrokes("down");
        window.simulate_input(" now");
        says_yes(window, begun);
        assert_eq!(asks(window, &view).len(), 1);
        cli.run(window, &mut receiver, &terminal);
        assert!(cli.sent.is_empty());
        let begun = window.executor().now();
        says_yes(window, begun);
        until(window, "the message", |window| {
            cli.run(window, &mut receiver, &terminal);
            (!cli.sent.is_empty()).then_some(())
        });
        assert_eq!(cli.sent, ["Deploy now"]);
    });
    script.join().unwrap();
}

/// Whoever changes a message goes on with that while another question goes.
#[test]
fn a_wording_keeps_the_keyboard_while_another_question_goes() {
    let (writes, has_written) = std::sync::mpsc::channel();
    let (service, script) = serve(move |fake| async move {
        let mut mind = fake.accept().await;
        mind.asked().await;
        let message = json!({"pane": "p1", "text": "Deploy"});
        let message = act("c1", "message", "Deploy", false, message);
        let copy = act("c2", "copy", "Kopie", false, json!({"text": "main"}));
        mind.respond("r1", [message, copy]).await;
        while told(&mind.asked().await).last().unwrap() != "user: [typed] Kopier nichts" {
            mind.respond("r", [call("n", "nothing", &json!({}))]).await;
        }
        has_written.recv().unwrap();
        let stops = json!({"goal": "Kopie", "state": "stopped", "say": ""});
        mind.respond("r2", [call("c3", "done", &stops)]).await;
        mind.rest().await;
    });
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let mut cli = Cli::default();
        let (_panel, terminal, _requests) = open_chat(window, &view, &mut receiver, &mut cli);
        let settings = VoiceSettings {
            asks: Asks::Always,
            ..typing()
        };
        let _directory = speech(window, &service, Some(key()), settings);
        let are_asked = |window: &mut VisualTestContext, many: usize| {
            until(window, "the questions", |window| {
                (asks(window, &view).len() == many).then_some(())
            });
        };
        asks_for(window, "sag Deploy und kopier main");
        are_asked(window, 2);
        goes_on(window, "Kopier nichts");
        window.simulate_keystrokes("down");
        window.simulate_input(" to staging");
        writes.send(()).unwrap();
        are_asked(window, 1);
        pass(window, 500);
        window.simulate_input(" only");
        window.simulate_keystrokes("enter");
        until(window, "the message", |window| {
            cli.run(window, &mut receiver, &terminal);
            (!cli.sent.is_empty()).then_some(())
        });
        assert_eq!(cli.sent, ["Deploy to staging only"]);
    });
    script.join().unwrap();
}

/// Where the model has asked something as well, nobody can tell which question
/// a word is for, also not once one of them has an answer. The one of the
/// window still has its key.
#[test]
fn a_word_that_can_be_for_the_model_is_no_yes() {
    let (service, script) = serve(|fake| async move {
        let mut mind = fake.accept().await;
        mind.asked().await;
        let push = json!({"pane": "p1", "command": "git push"});
        let push = act("c1", "run", "Push", true, push);
        let asks = |id: &str, goal: &str, question: &str| {
            call(id, "ask", &json!({"goal": goal, "question": question}))
        };
        let name = asks("c2", "Name", "Wie soll er heißen?");
        let example = asks("c3", "Beispiel", "Welche Sprache?");
        mind.respond("r1", [push, name, example]).await;
        for (word, answer) in [
            ("Project", done("c4", "Name", "")),
            ("Go", done("c5", "Beispiel", "main.go")),
            ("ja", call("c6", "nothing", &json!({}))),
        ] {
            let heard = told(&mind.asked().await);
            assert_eq!(heard.last().unwrap(), &format!("user: [typed] {word}"));
            mind.respond("r2", [answer]).await;
        }
        mind.rest().await;
    });
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let _directory = speech(window, &service, Some(key()), typing());
        let terminal = update(window, &view, |w, _, _| w.focused_terminal().unwrap());
        window.update(|_, cx| {
            terminal.update(cx, |t, cx| t.feed("~ ❯ ".as_bytes(), false, cx));
        });
        asks_for(
            window,
            "push das, benenn den Screen und zeig mir ein Beispiel",
        );
        until(window, "the questions", |window| {
            let questions = update(window, &view, |w, _, _| {
                let mode = w.voice.mode.as_ref().unwrap();
                mode.goals.iter().filter(|goal| goal.said.is_some()).count()
            });
            (questions == 2 && !asks(window, &view).is_empty()).then_some(())
        });
        pass(window, 500);
        for word in ["Project", "Go", "ja"] {
            goes_on(window, word);
            pass(window, 1000);
            assert_eq!(asks(window, &view).len(), 1, "{word}");
            assert!(inputs(&sent(&mut receiver)).is_empty(), "{word}");
        }
        window.simulate_keystrokes("tab");
        let typed = until(window, "the push", |_| {
            let typed = inputs(&sent(&mut receiver)).concat();
            (!typed.is_empty()).then_some(typed)
        });
        assert_eq!(typed, b"git push\r");
    });
    script.join().unwrap();
}

/// What the model has asked before has its answer. A yes is for what was asked
/// last then. It can be for another question of the model that is still in view.
#[test]
fn a_yes_is_for_the_question_that_came_after_the_answer() {
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Other {
        None,
        /// It has ended a goal, and the words were for the first one.
        WithAnEnd,
        /// The words were for something else.
        StillOpen,
    }
    for other in [Other::None, Other::WithAnEnd, Other::StillOpen] {
        let (service, script) = serve(move |fake| async move {
            let mut mind = fake.accept().await;
            mind.asked().await;
            let question = json!({"goal": "Push", "question": "Welcher Branch?"});
            let ends = done("c0", "Beispiel", "In main.go. Soll ich es testen?");
            let ends = (other == Other::WithAnEnd).then_some(ends).into_iter();
            mind.respond("r1", ends.chain([call("c1", "ask", &question)]))
                .await;
            mind.asked().await;
            let goal = match other {
                Other::StillOpen => "Etwas anderes",
                _ => "Push",
            };
            let push = json!({"pane": "p1", "command": "git push origin main"});
            mind.respond("r2", [act("c2", "run", goal, true, push)])
                .await;
            mind.rest().await;
        });
        with_view(|window, view| {
            let mut receiver = setup(window, &view, attached_model());
            let _directory = speech(window, &service, Some(key()), typing());
            let terminal = update(window, &view, |w, _, _| w.focused_terminal().unwrap());
            window.update(|_, cx| {
                terminal.update(cx, |t, cx| t.feed("~ ❯ ".as_bytes(), false, cx));
            });
            asks_for(window, "zeig mir ein Beispiel und push das");
            until(window, "the question of the model", |window| {
                let asks = update(window, &view, |w, _, _| {
                    let mode = w.voice.mode.as_ref().unwrap();
                    mode.goals.iter().any(|goal| goal.stage == Stage::Asks)
                });
                asks.then_some(())
            });
            goes_on(window, "main");
            is_asked(window, &view);
            pass(window, 500);
            goes_on(window, "ja");
            if other != Other::None {
                pass(window, 1000);
                assert!(inputs(&sent(&mut receiver)).is_empty());
                window.simulate_keystrokes("tab");
            }
            let typed = until(window, "the push", |_| {
                let typed = inputs(&sent(&mut receiver)).concat();
                (!typed.is_empty()).then_some(typed)
            });
            assert_eq!(typed, b"git push origin main\r");
        });
        script.join().unwrap();
    }
}

/// The steps of a goal build on each other. Where one comes to nothing, the
/// next ones do not happen, nor those that are still on their way. Nobody is
/// told of something whose end nobody knows.
#[test]
fn a_step_that_comes_to_nothing_takes_along_what_builds_on_it() {
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Comes {
        /// The user has begun a line there before they agree.
        Draft,
        /// They say no while the model still speaks.
        Late,
        /// A program runs there before the model has said what it wants.
        Busy,
        /// The shell does not know the command.
        Fails,
        /// Only the shell tells that it has failed.
        Status,
        /// It says nothing and goes on.
        Runs,
        Works,
    }
    use Comes::*;
    for comes in [Draft, Late, Busy, Fails, Status, Runs, Works] {
        let (goes_on, may_go_on) = std::sync::mpsc::channel();
        let (tells, is_told) = std::sync::mpsc::channel();
        let (service, script) = serve(move |fake| async move {
            let mut mind = fake.accept().await;
            mind.asked().await;
            if comes == Busy {
                may_go_on.recv().unwrap();
            }
            let command = match comes {
                Draft | Late => "git push",
                _ => "make",
            };
            let run = json!({"pane": "p1", "command": command});
            mind.send(act("c1", "run", "Push", false, run)).await;
            if !matches!(comes, Draft | Late | Busy) {
                mind.judged(&harmless()).await;
            }
            if comes == Late {
                may_go_on.recv().unwrap();
            }
            let copy = act("c2", "copy", "Push", false, json!({"text": "pushed"}));
            mind.respond("r1", [copy]).await;
            if !matches!(comes, Late | Busy) {
                mind.judged(&harmless()).await;
            }
            let mut results = String::new();
            while !results.contains("c2: ") {
                results += &told(&mind.asked().await).join("\n");
                mind.respond("r2", [call("n", "nothing", &json!({}))]).await;
            }
            tells.send(results).unwrap();
            mind.rest().await;
        });
        with_view(|window, view| {
            let mut receiver = setup(window, &view, attached_model());
            let _directory = speech(window, &service, Some(key()), typing());
            let terminal = update(window, &view, |w, _, _| w.focused_terminal().unwrap());
            let shows = |window: &mut VisualTestContext, text: &str| {
                window.update(|_, cx| {
                    terminal.update(cx, |t, cx| t.feed(text.as_bytes(), false, cx));
                });
            };
            shows(window, "~ ❯ ");
            asks_for(window, "push das und kopier dann pushed");
            match comes {
                Draft | Late => {
                    is_asked(window, &view);
                    pass(window, 500);
                }
                Busy => {}
                Fails | Status | Runs | Works => {
                    until(window, "the command", |_| {
                        let typed = inputs(&sent(&mut receiver)).concat();
                        (typed == b"make\r").then_some(())
                    });
                    pass(window, 300);
                    assert_eq!(copied(window), None, "nobody knows yet what comes of it");
                }
            }
            match comes {
                Draft => {
                    update(window, &view, |w, window, cx| {
                        w.assistant_returns_keyboard(window, cx)
                    });
                    window.simulate_input("git status");
                    update(window, &view, |w, window, cx| w.focus_assistant(window, cx));
                    pass(window, 1500);
                    window.simulate_keystrokes("tab");
                }
                Late => {
                    window.simulate_keystrokes("escape");
                    goes_on.send(()).unwrap();
                }
                Busy => {
                    runs(&view, window, true);
                    goes_on.send(()).unwrap();
                }
                Fails => shows(window, "make\r\nzsh: command not found: make\r\n~ ❯ "),
                Status => shows(window, &ended("make", "Stop.", 2)),
                Runs => {
                    shows(window, "make\r\n");
                    runs(&view, window, true);
                }
                Works => shows(window, &ended("make", "1 passed; 0 failed", 0)),
            }
            let results = until(window, "the results", |_| is_told.try_recv().ok());
            let says = match comes {
                Works => "c2: It is in the clipboard.",
                Runs => "c2: Not done: nobody can tell yet",
                _ => "c2: Not done: a call before it",
            };
            assert!(results.contains(says), "{comes:?}: {results}");
            assert_eq!(copied(window).is_some(), comes == Works, "{comes:?}");
        });
        script.join().unwrap();
    }
}

/// What a shell with the integration shows for a command, up to its next
/// prompt.
fn ended(command: &str, output: &str, status: i32) -> String {
    format!("{command}\r\n\x1b]133;C\x07{output}\r\n\x1b]133;D;{status}\x07~ ❯ ")
}

fn copied(window: &mut VisualTestContext) -> Option<String> {
    window.read_from_clipboard().and_then(|item| item.text())
}

/// A command that goes on counts as what was wanted. If it fails after that,
/// the model hears of it, unless the user has done something there. Where its
/// words sound bad meanwhile, the model decides whether it was what they wanted.
#[test]
fn a_command_that_fails_later_is_told() {
    for (says, is_touched) in [("ready", false), ("ready", true), ("1 failed", false)] {
        let is_fine = says == "ready";
        let (tells, is_told) = std::sync::mpsc::channel();
        let (service, script) = serve(move |fake| async move {
            let mut mind = fake.accept().await;
            mind.asked().await;
            let run = json!({"pane": "p1", "command": "npm run dev"});
            mind.respond("r1", [act("c1", "run", "Dev", true, run)])
                .await;
            mind.judged(&harmless()).await;
            if !is_fine {
                let news = told(&mind.asked().await).join("\n");
                let runs = "c1: p1: It is running. Some of its words sound like a failure.";
                assert!(news.contains(runs), "{news}");
                mind.respond("r2", [done("c2", "Dev", "")]).await;
            }
            let news = told(&mind.asked().await).join("\n");
            tells.send(news).unwrap();
            mind.rest().await;
        });
        with_view(|window, view| {
            let mut receiver = setup(window, &view, attached_model());
            let _directory = speech(window, &service, Some(key()), typing());
            let terminal = update(window, &view, |w, _, _| w.focused_terminal().unwrap());
            let shows = |window: &mut VisualTestContext, text: &str| {
                window.update(|_, cx| {
                    terminal.update(cx, |t, cx| t.feed(text.as_bytes(), false, cx));
                });
            };
            shows(window, "~ ❯ ");
            asks_for(window, "starte den Dev-Server");
            until(window, "the command", |_| {
                let typed = inputs(&sent(&mut receiver)).concat();
                (typed == b"npm run dev\r").then_some(())
            });
            shows(window, &format!("npm run dev\r\n\x1b]133;C\x07{says}\r\n"));
            // Whoever writes keeps the panel open.
            window.simulate_input("und");
            let is_open = |window: &mut VisualTestContext| {
                update(window, &view, |w, _, _| {
                    w.voice.mode.as_ref().unwrap().goals.is_open()
                })
            };
            until(window, "the goal", |window| {
                (!is_open(window)).then_some(())
            });
            pass(window, 1000);
            if is_touched {
                update(window, &view, |w, window, cx| {
                    w.assistant_returns_keyboard(window, cx)
                });
                window.simulate_keystrokes("ctrl-c");
            }
            shows(window, "^C\r\n\x1b]133;D;1\x07~ ❯ ");
            pass(window, 1500);
            assert_eq!(is_open(window), !is_touched);
            if is_touched {
                update(window, &view, |w, window, cx| w.focus_assistant(window, cx));
                goes_on(window, " was läuft?");
            }
            let news = until(window, "the news", |_| is_told.try_recv().ok());
            let says = "[Splitty] p1 runs the command for “Dev” no more. It has ended with \
                        status 1.";
            assert_eq!(news.contains(says), !is_touched, "{news}");
        });
        script.join().unwrap();
    }
}

/// The next command for a terminal waits until the one before it is over. It
/// does not happen if that has failed, or where nobody knows whether it runs.
#[test]
fn a_command_waits_for_the_one_before_it() {
    for status in [Some(0), Some(1), None] {
        let (tells, is_told) = std::sync::mpsc::channel();
        let (service, script) = serve(move |fake| async move {
            let mut mind = fake.accept().await;
            mind.asked().await;
            let run = |id: &str, command: &str| {
                let run = json!({"pane": "p1", "command": command});
                act(id, "run", "Dateien", false, run)
            };
            mind.respond("r1", [run("c1", "cd api"), run("c2", "ls")])
                .await;
            let mut results = String::new();
            while !results.contains("c2: ") {
                results += &told(&mind.asked().await).join("\n");
                mind.respond("r2", [call("n", "nothing", &json!({}))]).await;
            }
            tells.send(results).unwrap();
            mind.rest().await;
        });
        with_view(|window, view| {
            let mut receiver = setup(window, &view, attached_model());
            let _directory = speech(window, &service, Some(key()), typing());
            let terminal = update(window, &view, |w, _, _| w.focused_terminal().unwrap());
            let shows = |window: &mut VisualTestContext, text: &str| {
                window.update(|_, cx| {
                    terminal.update(cx, |t, cx| t.feed(text.as_bytes(), false, cx));
                });
            };
            let mut gets = |window: &mut VisualTestContext, command: &[u8]| {
                until(window, "the command", |_| {
                    let typed = inputs(&sent(&mut receiver)).concat();
                    (!typed.is_empty()).then(|| assert_eq!(typed, command))
                });
            };
            shows(window, "~ ❯ ");
            asks_for(window, "zeig mir, was in api liegt");
            gets(window, b"cd api\r");
            // Its letters can take a while to come back from a host.
            pass(window, 3000);
            match status {
                Some(status) => shows(window, &ended("cd api", "", status)),
                None => pass(window, 5000),
            }
            if status == Some(0) {
                gets(window, b"ls\r");
                shows(window, &ended("ls", "main.rs", 0));
            }
            let results = until(window, "the results", |_| is_told.try_recv().ok());
            let says = match status {
                Some(0) => "c2: p1: It is back at its prompt.",
                Some(_) => "c2: Not done: a call before it",
                None => "c2: Problem: Nothing has come from there",
            };
            assert!(results.contains(says), "{results}");
            assert!(inputs(&sent(&mut receiver)).is_empty());
        });
        script.join().unwrap();
    }
}

/// The model hears what becomes of a command once that has settled, and of its
/// end later. A key that the user has asked for since waits for neither.
#[test]
fn a_key_stops_a_command_at_once() {
    let (service, script) = serve(|fake| async move {
        let mut mind = fake.accept().await;
        mind.asked().await;
        let run = json!({"pane": "p1", "command": "make"});
        let run = act("c1", "run", "Bauen", false, run);
        let wait = act("c0", "wait", "Bauen", false, json!({"pane": "p1"}));
        mind.respond("r1", [run, wait]).await;
        mind.judged(&harmless()).await;
        mind.asked().await;
        let press = json!({"pane": "p1", "keys": ["ctrl+c"]});
        mind.respond("r2", [act("c2", "press", "Bauen", true, press)])
            .await;
        mind.judged(&harmless()).await;
        mind.rest().await;
    });
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let _directory = speech(window, &service, Some(key()), typing());
        let terminal = update(window, &view, |w, _, _| w.focused_terminal().unwrap());
        let shows = |window: &mut VisualTestContext, text: &str| {
            window.update(|_, cx| {
                terminal.update(cx, |t, cx| t.feed(text.as_bytes(), false, cx));
            });
        };
        let mut line = 0;
        let mut gets = |window: &mut VisualTestContext, keys: &[u8], is_loud: bool| {
            until(window, "the keys", |window| {
                line += 1;
                let says = format!("cc {line}.c\r\n");
                shows(window, if is_loud { &says } else { "" });
                let typed = inputs(&sent(&mut receiver)).concat();
                (typed == keys).then_some(())
            });
        };
        shows(window, "~ ❯ ");
        asks_for(window, "bau das und sag Bescheid");
        gets(window, b"make\r", false);
        shows(window, "make\r\n\x1b]133;C\x07");
        let begun = window.executor().now();
        // No word for a stop, which ends everything anyway.
        goes_on(window, "drück dort Strg+C");
        gets(window, b"\x03", true);
        let took = window.executor().now().duration_since(begun);
        assert!(took < Duration::from_secs(3), "{took:?}");
    });
    script.join().unwrap();
}

/// A shell can do something itself, such as a loop, and no program runs then.
/// The end of something short is told with what became of it.
#[test]
fn a_wait_ends_with_what_the_shell_does_itself() {
    const LOOP: &str = "for n in 1 2 3; do read -t 9; done";
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Comes {
        Long,
        Short,
        /// Nothing comes back for a while, and then all of it.
        Late,
    }
    use Comes::*;
    for comes in [Long, Short, Late] {
        let (tells, is_told) = std::sync::mpsc::channel();
        let (service, script) = serve(move |fake| async move {
            let mut mind = fake.accept().await;
            mind.asked().await;
            let run = json!({"pane": "p1", "command": LOOP});
            let run = act("c1", "run", "Zählen", false, run);
            let wait = act("c2", "wait", "Zählen", false, json!({"pane": "p1"}));
            let copy = act("c3", "copy", "Zählen", true, json!({"text": "3"}));
            mind.respond("r1", [run, wait, copy]).await;
            for command in ["read -t 9", "clipboard"] {
                let question = mind.judged(&harmless()).await;
                assert!(question.contains(command), "{question}");
            }
            let mut news = String::new();
            while !["[Splitty] ", "What you `wait` for"]
                .iter()
                .any(|it| news.contains(it))
            {
                news += &told(&mind.asked().await).join("\n");
                mind.respond("r2", []).await;
            }
            tells.send(news).unwrap();
            mind.rest().await;
        });
        with_view(|window, view| {
            let mut receiver = setup(window, &view, attached_model());
            let _directory = speech(window, &service, Some(key()), typing());
            let terminal = update(window, &view, |w, _, _| w.focused_terminal().unwrap());
            let shows = |window: &mut VisualTestContext, text: &str| {
                window.update(|_, cx| {
                    terminal.update(cx, |t, cx| t.feed(text.as_bytes(), false, cx));
                });
            };
            shows(window, "~ ❯ ");
            asks_for(window, "zähl bis drei und sag Bescheid");
            until(window, "the command", |_| {
                let typed = inputs(&sent(&mut receiver)).concat();
                (!typed.is_empty()).then_some(())
            });
            let status = if comes == Short { 0 } else { 3 };
            match comes {
                Short => shows(window, &ended(LOOP, "", status)),
                Long => {
                    shows(window, &format!("{LOOP}\r\n\x1b]133;C\x07"));
                    pass(window, 8000);
                    assert!(is_told.try_recv().is_err(), "it has not ended");
                    let doubts = update(window, &view, |w, _, _| w.voice.doubts.len());
                    assert_eq!(doubts, 0, "its end tells of a failure as well");
                    shows(window, &format!("\x1b]133;D;{status}\x07~ ❯ "));
                }
                Late => {
                    pass(window, 13_000);
                    assert!(is_told.try_recv().is_err(), "nobody knows yet");
                    shows(window, &ended(LOOP, "", status));
                }
            }
            let begun = window.executor().now();
            let news = until(window, "the end", |_| is_told.try_recv().ok());
            let took = window.executor().now().duration_since(begun);
            let says = match comes {
                Short => format!(
                    "c1: p1: What you `wait` for has ended. It is back at its prompt and has \
                     shown nothing. Its command has ended with status {status}."
                ),
                _ => format!("[Splitty] p1 has ended what it did, with status {status}."),
            };
            assert!(news.contains(&says), "{news}");
            let left_out = "c3: Not done: it comes after a `wait`";
            assert!(news.contains(left_out), "{news}");
            assert!(took < Duration::from_secs(3), "{took:?}");
        });
        script.join().unwrap();
    }
}

/// The user has cleared what a terminal shows, and its prompt with it. The
/// shell still waits there.
#[test]
fn a_cleared_terminal_takes_a_command_at_once() {
    let (service, script) = serve(|fake| async move {
        let mut mind = fake.accept().await;
        mind.asked().await;
        let run = json!({"pane": "p1", "command": "htop"});
        mind.respond("r1", [act("c1", "run", "htop", true, run)])
            .await;
        mind.rest().await;
    });
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let _directory = speech(window, &service, Some(key()), typing());
        let terminal = update(window, &view, |w, _, _| w.focused_terminal().unwrap());
        window.update(|window, cx| {
            terminal.update(cx, |t, cx| {
                t.feed("~ ❯ ".as_bytes(), false, cx);
                t.local_action(crate::terminal::LocalAction::ClearBuffer, window, cx);
            });
        });
        asks_for(window, "starte htop");
        is_open(window);
        let begun = window.executor().now();
        until(window, "the command", |_| {
            let typed = inputs(&sent(&mut receiver)).concat();
            (typed == b"htop\r").then_some(())
        });
        let took = window.executor().now().duration_since(begun);
        assert!(took < Duration::from_secs(3), "{took:?}");
    });
    script.join().unwrap();
}

/// What was to follow the end of a program does not happen before that. The
/// model is called again then.
#[test]
fn what_follows_a_wait_comes_after_the_end() {
    let (service, script) = serve(|fake| async move {
        let mut mind = fake.accept().await;
        mind.asked().await;
        let copy = |id: &str| act(id, "copy", "Tests", true, json!({"text": "fertig"}));
        let wait = act("c1", "wait", "Tests", false, json!({"pane": "p1"}));
        let show = act("c3", "show", "Tests", false, json!({"target": "p1"}));
        let read = act("c5", "read", "Tests", false, json!({"pane": "p1"}));
        mind.respond("r1", [wait, copy("c2"), show, read]).await;
        let news = told(&mind.asked().await).join("\n");
        assert!(news.contains("c5: It shows this now"), "{news}");
        for id in ["c2", "c3"] {
            let left_out = format!("{id}: Not done: it comes after a `wait`");
            assert!(news.contains(&left_out), "{news}");
        }
        mind.respond("r2", []).await;
        // Nobody reminds it of a goal that waits.
        let news = told(&mind.asked().await).join("\n");
        let says = "[Splitty] p1 has ended what it did.";
        assert!(news.contains(says), "of another command: {news}");
        mind.respond("r2", [copy("c4")]).await;
        mind.judged(&harmless()).await;
        mind.rest().await;
    });
    with_view(|window, view| {
        let _receiver = setup(window, &view, attached_model());
        let settings = VoiceSettings {
            contents: true,
            ..typing()
        };
        let _directory = speech(window, &service, Some(key()), settings);
        let terminal = update(window, &view, |w, _, _| w.focused_terminal().unwrap());
        window.update(|_, cx| {
            terminal.update(cx, |t, cx| {
                // The assistant was there before the user.
                t.follow_command();
                t.feed(ended("ls", "", 0).as_bytes(), false, cx);
                t.feed(b"make test\r\n", false, cx);
            });
        });
        runs(&view, window, true);
        asks_for(window, "kopier fertig, wenn die Tests durch sind");
        until(window, "the wait", |window| {
            let waits = update(window, &view, |w, _, _| w.voice.watches.len());
            (waits == 1).then_some(())
        });
        pass(window, 1500);
        assert_eq!(copied(window), None);
        runs(&view, window, false);
        until(window, "the text", copied);
    });
    script.join().unwrap();
}

/// The window stays with a new terminal until that has its command, and no
/// other one opens in front of it before that.
#[test]
fn a_new_terminal_gets_its_command_before_anything_leads_away() {
    let (service, script) = serve(|fake| async move {
        let mut mind = fake.accept().await;
        mind.asked().await;
        let split = json!({"pane": "p1", "direction": "right", "command": "htop"});
        let split = act("c1", "split", "htop", true, split);
        let show = act("c2", "show", "Second", true, json!({"target": "s2"}));
        let copy = act("c3", "copy", "Kopie", true, json!({"text": "main"}));
        mind.respond("r1", [split, show, copy]).await;
        mind.judged(&harmless()).await;
        mind.rest().await;
    });
    with_view(|window, view| {
        let mut receiver = setup(window, &view, two_terminals());
        let _directory = speech(window, &service, Some(key()), typing());
        asks_for(window, "mach daneben htop auf und zeig Second");
        let splits = |command: &WorkerCommand| matches!(command.kind(), Command::Split { .. });
        until(window, "the split", |_| {
            sent(&mut receiver).iter().any(splits).then_some(())
        });
        pass(window, 1000);
        assert_eq!(wanted(&sent(&mut receiver)), None, "it is not there yet");
        // That is no reason to wait with the others.
        until(window, "the copy", |window| {
            (copied(window).as_deref() == Some("main")).then_some(())
        });
        lay_out(&view, window, &side_by_side(), &[false, false]);
        let terminal = update(window, &view, |w, _, _| {
            let mut panes = w.panes.iter();
            let (_, pane) = panes.find(|(key, _)| key.pane_id() == "p1").unwrap();
            pane.terminal.clone()
        });
        pass(window, 1000);
        assert_eq!(wanted(&sent(&mut receiver)), None, "it has no prompt yet");
        window.update(|_, cx| {
            terminal.update(cx, |t, cx| t.feed("~ ❯ ".as_bytes(), false, cx));
        });
        let mut typed = Vec::new();
        let second = until(window, "the other Screen", |_| {
            let commands = sent(&mut receiver);
            typed.extend(inputs(&commands).concat());
            wanted(&commands)
        });
        assert_eq!(second.screen_id(), "second");
        assert_eq!(typed, b"htop\r");
    });
    script.join().unwrap();
}

#[test]
fn a_message_that_does_not_get_through_is_a_result_as_well() {
    let (service, script) = serve(|fake| async move {
        let mut mind = fake.accept().await;
        mind.asked().await;
        let message = json!({"pane": "p1", "text": "weiter"});
        mind.respond("r1", [act("c1", "message", "Weiter", true, message)])
            .await;
        mind.judged(&harmless()).await;
        let result = told(&mind.asked().await).remove(0);
        assert!(result.starts_with("c1: Problem: "), "{result}");
        let failed = json!({"goal": "Weiter", "state": "failed", "say": "Codex fragt etwas."});
        mind.respond("r2", [call("c2", "done", &failed)]).await;
        mind.rest().await;
    });
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let mut cli = Cli::default();
        let (panel, terminal, _requests) = open_chat(window, &view, &mut receiver, &mut cli);
        let _directory = speech(window, &service, Some(key()), typing());
        // The agent asks something of its own by now.
        cli.dialog = Some("Allow it?");
        cli.paint(window, &terminal);
        asks_for(window, "sag weiter");
        until(window, "why it was not sent", |window| {
            cli.run(window, &mut receiver, &terminal);
            window.debug_bounds("assistant-says").map(|_| ())
        });
        assert!(cli.sent.is_empty(), "nothing answers the dialog");
        assert_eq!(draft(window, &panel), "");
        pass(window, 5000);
        assert!(is_open(window), "the user has yet to read it");
        window.simulate_keystrokes("escape");
        pass(window, 0);
        assert!(!is_open(window));
    });
    script.join().unwrap();
}

/// Several goals at once: each Screen is one of its own, and the service makes
/// one at a time.
#[test]
fn screens_open_one_after_the_other_without_a_question() {
    let (service, script) = serve(|fake| async move {
        let mut mind = fake.accept().await;
        mind.asked().await;
        let open = [("c1", "Eins"), ("c2", "Zwei")].map(|(id, name)| {
            let screen = json!({"name": name, "host": "local", "folder": "~/tmp"});
            let mut screen = act(id, "open_screen", "Codex starten", true, screen);
            let mut arguments: Value =
                serde_json::from_str(screen["item"]["arguments"].as_str().unwrap()).unwrap();
            arguments["commands"] = json!(["codex"]);
            screen["item"]["arguments"] = json!(arguments.to_string());
            screen
        });
        mind.respond("r1", open).await;
        mind.rest().await;
    });
    with_view(|window, view| {
        let mut model = two_screens();
        model.ui_test_templates(model.lifecycle_token().source_id());
        let mut receiver = setup(window, &view, model);
        let _directory = speech(window, &service, Some(key()), typing());
        asks_for(window, "starte zwei Codex-Sessions in tmp");
        let mut opened = Vec::new();
        for name in ["Eins", "Zwei"] {
            let plan = until(window, "the Screen", |_| {
                let commands = sent(&mut receiver);
                let mut plans = commands.iter().filter_map(|command| match command.kind() {
                    Command::ApplyTemplate { plan, .. } => Some(plan.clone()),
                    _ => None,
                });
                let plan = plans.next();
                assert!(plans.next().is_none(), "one after the other");
                plan
            });
            assert_eq!(plan.display_name(), name);
            let template = plan.draft().template();
            let pane = template.panes.values().next().unwrap();
            assert_eq!(
                (pane.command.as_str(), pane.dir.as_str()),
                ("codex", "~/tmp")
            );
            assert!(asks(window, &view).is_empty());
            opened.push(plan);
            update(window, &view, |w, _, cx| {
                w.pending_template_apply = None;
                cx.notify();
            });
        }
        assert_eq!(opened.len(), 2);
    });
    script.join().unwrap();
}

/// The model wants all of it at once. The window keeps the time.
#[test]
fn screens_are_shown_one_after_the_other_for_a_while() {
    const GOAL: &str = "Alle Screens zeigen";
    let (service, script) = serve(|fake| async move {
        let mut mind = fake.accept().await;
        mind.asked().await;
        let show = |id, screen: &str, is_last| {
            let target = json!({"target": screen});
            act(id, "show", GOAL, is_last, target)
        };
        let pause = call("c2", "pause", &json!({"goal": GOAL, "seconds": 2}));
        let calls = [show("c1", "s2", false), pause, show("c3", "s1", true)];
        mind.respond("r1", calls).await;
        mind.rest().await;
    });
    with_view(|window, view| {
        let mut receiver = setup(window, &view, two_screens());
        let _directory = speech(window, &service, Some(key()), typing());
        asks_for(window, "zeig mir jeden Screen zwei Sekunden");
        let second = until(window, "the first", |_| wanted(&sent(&mut receiver)));
        assert_eq!(second.screen_id(), "second");
        show(window, &view, &second);
        for _ in 0..19 {
            pass(window, 100);
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(wanted(&sent(&mut receiver)), None);
        let work = until(window, "the next", |_| wanted(&sent(&mut receiver)));
        assert_eq!(work.screen_id(), "work");
        show(window, &view, &work);
        closes(window, &view);
    });
    script.join().unwrap();
}

/// A pause alone is a reminder. Nothing has to wait for it, and what the user
/// does not want any more takes the rest of its calls along.
#[test]
fn a_reminder_comes_by_itself_and_a_goal_that_is_over_does_nothing_more() {
    const GOAL: &str = "Rundgang";
    let (service, script) = serve(|fake| async move {
        let mut mind = fake.accept().await;
        mind.asked().await;
        let tea = json!({"goal": "Tee", "seconds": 60});
        mind.respond("r1", [call("c1", "pause", &tea)]).await;
        let over = told(&mind.asked().await);
        assert_eq!(over[0], "c1: You are called again when the time is over.");
        assert_eq!(over[1], "developer: [Splitty] The time for “Tee” is over.");
        mind.respond("r2", [done("c2", "Tee", "Der Tee ist fertig.")])
            .await;

        mind.asked().await;
        let pause = call("c3", "pause", &json!({"goal": GOAL, "seconds": 30}));
        let show = act("c4", "show", GOAL, true, json!({"target": "s2"}));
        mind.respond("r3", [pause, show]).await;
        let told = told(&mind.asked().await);
        assert!(told[0].contains("Still under way."), "{told:?}");
        let stopped = json!({"goal": GOAL, "state": "stopped", "say": ""});
        mind.respond("r4", [call("c5", "done", &stopped)]).await;
        mind.rest().await;
    });
    with_view(|window, view| {
        let mut receiver = setup(window, &view, two_screens());
        let _directory = speech(window, &service, Some(key()), typing());
        asks_for(window, "erinnere mich in einer Minute an den Tee");
        let says = |window: &mut VisualTestContext| {
            update(window, &view, |w, _, _| {
                let mode = w.voice.mode.as_ref()?;
                let goals: Vec<_> = mode
                    .goals
                    .iter()
                    .filter_map(|goal| goal.said.clone())
                    .collect();
                goals.first().cloned()
            })
        };
        let waits = |window: &mut VisualTestContext| {
            let pauses = update(window, &view, |w, _, _| w.voice.pauses.len());
            (pauses == 1).then_some(())
        };
        until(window, "the pause", waits);
        pass(window, 1_000);
        pass(window, 50_000);
        assert!(is_open(window));
        assert_eq!(says(window), None);
        pass(window, 9_500);
        let said = until(window, "the reminder", says);
        assert_eq!(said, "Der Tee ist fertig.");

        goes_on(window, "zeig mir gleich second");
        until(window, "the pause", waits);
        goes_on(window, "ach nein, bleib hier");
        until(window, "the end of the goal", |window| {
            waits(window).is_none().then_some(())
        });
        // It has said something, so it stays until the user closes it.
        update(window, &view, |w, window, cx| {
            w.assistant_returns_keyboard(window, cx)
        });
        pass(window, 6_000);
        assert!(is_open(window));
        pass(window, 31_000);
        assert_eq!(wanted(&sent(&mut receiver)), None);
    });
    script.join().unwrap();
}

/// The next request to the library of templates, with its connection.
fn asks_library(
    window: &mut VisualTestContext,
    receiver: &mut mpsc::Receiver<WorkerCommand>,
) -> (Uuid, Uuid, TemplateApiRequest) {
    until(window, "a request to the library", |_| {
        let commands = sent(receiver);
        commands.iter().find_map(|command| match command.kind() {
            Command::TemplateApi {
                connection,
                request_id,
                request,
            } => Some((*connection, *request_id, request.clone())),
            _ => None,
        })
    })
}

fn answers_library(
    window: &mut VisualTestContext,
    view: &Entity<Workspace>,
    (connection_id, request_id): (Uuid, Uuid),
    outcome: TemplateApiOutcome,
) {
    let result = TemplateApiResult {
        connection_id,
        request_id,
        outcome,
    };
    update(window, view, |w, window, cx| {
        w.template_result(result, window, cx)
    });
}

/// A layout with this command, from the library.
fn layout(owner: Uuid, name: &str, command: &str) -> TemplateApiOutcome {
    let layout = TemplateDraft::side_by_side(owner, name, "", &[command.to_owned()]);
    TemplateApiOutcome::Draft(Arc::new(layout.unwrap()))
}

/// The window reads the library, where Monitoring runs this.
fn reads_monitoring(
    window: &mut VisualTestContext,
    view: &Entity<Workspace>,
    receiver: &mut mpsc::Receiver<WorkerCommand>,
    command: &str,
) -> Uuid {
    let (owner, request, asked) = asks_library(window, receiver);
    assert!(matches!(asked, TemplateApiRequest::List));
    let library = &[("monitoring", "Monitoring")];
    let library = TemplateCatalogSnapshot::ui_test_fixture(owner, library);
    let library = TemplateApiOutcome::Catalog(Arc::new(library));
    answers_library(window, view, (owner, request), library);
    let (_, request, asked) = asks_library(window, receiver);
    assert!(matches!(asked, TemplateApiRequest::Load { slug } if slug == "monitoring"));
    let monitoring = layout(owner, "Monitoring", command);
    answers_library(window, view, (owner, request), monitoring);
    pass(window, 10);
    owner
}

/// The model knows the library, and what of it runs. Its commands are looked
/// at like those of anybody else, and nothing else opens then.
#[test]
fn a_layout_is_saved_and_opened_by_its_name() {
    let (service, script) = serve(|fake| async move {
        let mut mind = fake.accept().await;
        let list = told(&mind.asked().await).remove(0);
        let saved = "saved templates: \"Monitoring\" (runs \"htop\")";
        assert!(list.contains(saved), "{list}");
        let save = json!({"screen": "s1", "name": "Dev", "replace": false});
        let save = act("c1", "save_template", "Vorlagen", false, save);
        let open = json!({"name": "monitoring", "host": "local"});
        let open = act("c2", "open_template", "Vorlagen", true, open);
        mind.respond("r1", [save, open]).await;
        mind.rest().await;
    });
    with_view(|window, view| {
        let mut model = two_screens();
        model.ui_test_templates(model.lifecycle_token().source_id());
        let mut receiver = setup(window, &view, model);
        let mut settings = typing();
        settings.asks = Asks::Always;
        let _directory = speech(window, &service, Some(key()), settings);
        tap(window, OPENS);
        let owner = reads_monitoring(window, &view, &mut receiver, "htop");

        window.simulate_input("sichere das als Dev und öffne Monitoring");
        window.simulate_keystrokes("enter");
        let request = until(window, "the layout", |_| {
            let commands = sent(&mut receiver);
            commands.iter().find_map(|command| match command.kind() {
                Command::ExtractTemplate {
                    request_id,
                    screen,
                    name,
                    ..
                } => {
                    assert_eq!((screen.as_str(), name.as_str()), ("work", "Dev"));
                    Some(*request_id)
                }
                _ => None,
            })
        });
        let dev = layout(owner, "Dev", "npm run dev");
        answers_library(window, &view, (owner, request), dev);
        let (_, request, asked) = asks_library(window, &mut receiver);
        let TemplateApiRequest::Save {
            name,
            included_commands,
            overwrite_confirmed: false,
            ..
        } = asked
        else {
            panic!("{asked:?}");
        };
        assert_eq!((name.as_str(), included_commands.len()), ("Dev", 1));
        let saved = TemplateApiOutcome::Saved { slug: "dev".into() };
        answers_library(window, &view, (owner, request), saved);
        // Somebody saves another one under its name while the user is asked.
        is_asked(window, &view);
        reads_monitoring(window, &view, &mut receiver, "make");
        pass(window, 400);
        tap(window, "tab");
        let plan = until(window, "the Screen", |_| {
            let commands = sent(&mut receiver);
            commands.iter().find_map(|command| match command.kind() {
                Command::ApplyTemplate { plan, .. } => Some(plan.clone()),
                _ => None,
            })
        });
        assert_eq!(plan.display_name(), "Monitoring");
        let mut panes = plan.draft().template().panes.values();
        assert_eq!(panes.next().unwrap().command, "htop");
    });
    script.join().unwrap();
}

/// What the user can do by hand with files, the list and the window.
#[test]
fn it_shows_files_arranges_screens_and_goes_when_it_is_told_to() {
    let (service, script) = serve(|fake| async move {
        let mut mind = fake.accept().await;
        mind.asked().await;
        let step = |id, name, arguments| act(id, name, "Umräumen", false, arguments);
        let view = json!({"pane": "p1", "what": "/etc/hosts"});
        let calls = [
            act("c1", "view", "Hosts", true, view),
            step(
                "c2",
                "move",
                json!({"what": "s2", "to": "s1", "side": "tab"}),
            ),
            step("c3", "command", json!({"name": "Toggle Full Screen"})),
        ];
        mind.respond("r1", calls).await;
        let told = told(&mind.asked().await);
        let nothing = "c1: Problem: Nothing new has opened. There may be no such file, or it was \
                       open already";
        assert_eq!(told[0], nothing);
        assert_eq!(told[1], "c2: It is there.");
        assert_eq!(told[2], "c3: Done.");
        mind.respond("r2", [call("c4", "leave", &json!({"what": "panel"}))])
            .await;
        mind.rest().await;
    });
    with_view(|window, view| {
        let mut receiver = setup(window, &view, two_screens());
        let _directory = speech(window, &service, Some(key()), talking());
        asks_for(window, "räum mal um, und dann war es das");
        let mut commands = Vec::new();
        until(window, "the order of the list", |window| {
            // That no file opens turns out after a while.
            pass(window, 200);
            commands.extend(sent(&mut receiver));
            let moves = |command: &WorkerCommand| {
                matches!(command.kind(), Command::MoveScreen { screen, before: Some(before) }
                    if (screen.screen_id(), before.screen_id()) == ("second", "work"))
            };
            commands.iter().any(moves).then_some(())
        });
        let opens = |command: &WorkerCommand| matches!(command.kind(), Command::OpenFile { path, .. } if path == "/etc/hosts");
        assert!(commands.iter().any(opens));
        // It listens, and leaves all the same.
        closes(window, &view);
        assert!(window.update(|window, _| window.is_fullscreen()));
    });
    script.join().unwrap();
}

/// Nothing ends where the user does not see it. They keep the Screen, are back
/// where they were, and the model decides about the rest of the request. They
/// have typed it, and what they type next goes into the panel as well.
#[test]
fn a_close_goes_there_first_and_what_follows_goes_with_it() {
    let (service, script) = serve(|fake| async move {
        let mut mind = fake.accept().await;
        mind.asked().await;
        let close = act("c1", "close", "Aufräumen", false, json!({"target": "s2"}));
        let rename = |id: &str| {
            let rename = json!({"screen": "s2", "name": "Shop"});
            act(id, "rename", "Aufräumen", false, rename)
        };
        mind.respond("r1", [close, rename("c2")]).await;
        let results = told(&mind.asked().await);
        for (at, result) in [
            "c1: The user keeps it open.",
            "c2: Not done: a call before it",
        ]
        .iter()
        .enumerate()
        {
            assert!(results[at].starts_with(result), "{results:?}");
        }
        mind.respond("r2", [rename("c3")]).await;
        assert_eq!(told(&mind.asked().await)[0], "c3: It has the new name.");
        mind.respond("r3", [done("c4", "Aufräumen", "")]).await;
        mind.rest().await;
    });
    with_view(|window, view| {
        let mut receiver = setup(window, &view, two_screens());
        let _directory = speech(window, &service, Some(key()), typing());
        asks_for(window, "schließ second oder nenn es wenigstens um");
        let second = until(window, "the way there", |_| wanted(&sent(&mut receiver)));
        assert_eq!(second.screen_id(), "second");
        let work = update(window, &view, |w, _, _| {
            assert!(w.assessing_close.is_none(), "the user does not see it yet");
            w.current_screen_key().unwrap()
        });
        show(window, &view, &second);
        assert!(has_keyboard(window, &view));
        let (source, request) = until(window, "the close", |window| {
            update(window, &view, |w, _, _| {
                let close = w.assessing_close.as_ref()?;
                Some((close.source, close.request_id))
            })
        });
        update(window, &view, |w, window, cx| {
            w.close_assessed(source, request, CloseImpact::Unknown, window, cx)
        });
        assert!(window.has_pending_prompt());
        pass(window, 100);
        assert_eq!(wanted(&sent(&mut receiver)), None);
        window.simulate_prompt_answer("Keep open");
        let back = until(window, "the way back", |_| wanted(&sent(&mut receiver)));
        assert_eq!(back, work);
        show(window, &view, &back);
        assert!(has_keyboard(window, &view));
        until(window, "the new name", |_| {
            let commands = sent(&mut receiver);
            let mut commands = commands.iter();
            let renames = |command: &WorkerCommand| matches!(command.kind(), Command::RenameScreen { name, .. } if name == "Shop");
            commands.any(renames).then_some(())
        });
        closes(window, &view);
    });
    script.join().unwrap();
}

/// Their next words would run in a terminal otherwise. Only what wants the
/// keyboard for itself gets it.
#[test]
fn a_command_leaves_the_keyboard_to_whoever_types() {
    for opens in ["Command Palette", "Recent Tabs"] {
        let (service, script) = serve(move |fake| async move {
            let mut mind = fake.accept().await;
            for (id, name) in [("r1", "Focus Pane Right"), ("r2", opens)] {
                mind.asked().await;
                let run = act(id, "command", name, true, json!({"name": name}));
                mind.respond(id, [run]).await;
            }
            mind.rest().await;
        });
        with_view(|window, view| {
            let model = model(side_by_side(), no_floats(), &["p0", "p1"], "p0");
            let _receiver = setup(window, &view, model);
            let _directory = speech(window, &service, Some(key()), typing());
            asks_for(window, "geh nach rechts");
            until(window, "the pane on the right", |window| {
                update(window, &view, |w, _, _| {
                    let focused = w.selected_model()?.focused_pane()?;
                    (focused == "p1").then_some(())
                })
            });
            assert!(has_keyboard(window, &view));
            goes_on(window, "öffne die Liste");
            until(window, "the palette", |window| {
                update(window, &view, |w, _, _| w.palette.is_some().then_some(()))
            });
            assert!(!has_keyboard(window, &view), "{opens}");
        });
        script.join().unwrap();
    }
}

/// The service of the terminals says that programs in so many of them end with
/// a close, and whether a text does as well.
fn assessed(
    window: &mut VisualTestContext,
    view: &Entity<Workspace>,
    running: usize,
    has_text: bool,
) {
    let (source, request) = until(window, "the close", |window| {
        update(window, view, |w, _, _| {
            let close = w.assessing_close.as_ref()?;
            Some((close.source, close.request_id))
        })
    });
    let loss = |at: usize| {
        json!({
            "screenId": "work", "paneId": format!("p{at}"), "sessionId": format!("s{at}"),
            "running": true, "scratchpad": has_text,
        })
    };
    let losses: Vec<_> = (0..running).map(loss).collect();
    let impact = json!({
        "confirm": true, "running": running, "starting": 0, "annotations": 0,
        "scratchpads": u32::from(has_text), "entries": losses,
    });
    let impact = CloseImpact::Assessed(serde_json::from_value(impact).unwrap());
    update(window, view, |w, window, cx| {
        w.close_assessed(source, request, impact, window, cx);
    });
}

/// Whoever agrees to a close agrees to as many programs as the question says.
/// Splitty itself asks about what has begun since.
#[test]
fn a_yes_to_a_close_holds_for_what_ran_by_then() {
    for has_begun in [true, false] {
        let (service, script) = serve(|fake| async move {
            let mut mind = fake.accept().await;
            mind.asked().await;
            let close = act("c1", "close", "Zu", true, json!({"target": "s1"}));
            mind.respond("r1", [close]).await;
            mind.rest().await;
        });
        with_view(|window, view| {
            let mut receiver = setup(window, &view, attached_model());
            let mut settings = typing();
            settings.asks = Asks::Always;
            let _directory = speech(window, &service, Some(key()), settings);
            run_in(&view, window, &[true, false, false]);
            asks_for(window, "mach den Screen zu");
            is_asked(window, &view);
            pass(window, 400);
            if has_begun {
                run_in(&view, window, &[true, true, false]);
            }
            sent(&mut receiver);
            tap(window, "tab");
            let running = if has_begun { 2 } else { 1 };
            assessed(window, &view, running, false);
            assert_eq!(window.has_pending_prompt(), has_begun);
        });
        script.join().unwrap();
    }
}

/// What was asked for and loses nothing closes without another question, and
/// what would lose a text does not.
#[test]
fn a_close_that_was_judged_needs_no_second_question() {
    let (service, script) = serve(|fake| async move {
        let mut mind = fake.accept().await;
        for (request, scratchpad) in [("r1", false), ("r2", true)] {
            let asked = told(&mind.asked().await);
            assert_eq!(asked.last().unwrap(), "user: [typed] mach das zu");
            let close = json!({"target": "p1"});
            let close = act(request, "close", "Schließen", true, close);
            mind.respond(request, [close]).await;
            let question = mind.judged(&harmless()).await;
            assert!(question.contains("runs a program"), "{question}");
            if !scratchpad {
                continue;
            }
            let kept = told(&mind.asked().await);
            assert!(kept[0].contains("The user keeps it open."), "{kept:?}");
            let stopped = json!({"goal": "Schließen", "state": "stopped", "say": ""});
            mind.respond("r3", [call("c3", "done", &stopped)]).await;
        }
        mind.rest().await;
    });
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let _directory = speech(window, &service, Some(key()), typing());
        runs(&view, window, true);
        sent(&mut receiver);
        asks_for(window, "mach das zu");
        assessed(window, &view, 1, false);
        assert!(!window.has_pending_prompt());
        let closes_pane = |command: &WorkerCommand| {
            matches!(
                command.kind(),
                Command::RequestClose {
                    confirmed: true,
                    ..
                }
            )
        };
        assert!(sent(&mut receiver).iter().any(closes_pane));
        // The service refuses it, and the user asks once more.
        update(window, &view, |w, window, cx| {
            w.pending_close = None;
            w.stop_assistant(cx);
            w.close_assistant(window, cx);
        });
        asks_for(window, "mach das zu");
        assessed(window, &view, 1, true);
        assert!(window.has_pending_prompt());
        window.simulate_prompt_answer("Keep open");
        // The panel gives way to the question of Splitty.
        until(window, "the panel", |window| is_open(window).then_some(()));
        closes(window, &view);
    });
    script.join().unwrap();
}

#[test]
fn a_held_key_listens_and_its_release_is_the_request() {
    let (service, script) = serve(|fake| async move {
        let (mut mind, mut ear) = both(&fake).await;
        ear.greet().await;
        ear.expect("input_audio_buffer.append").await;
        ear.send(heard("Wie viele Screens")).await;
        ear.recording().await;
        ear.send(transcript("Wie viele Screens?")).await;
        let words = told(&mind.asked().await).remove(1);
        assert_eq!(words, "user: Wie viele Screens?");
        let answer = done("c1", "Screens zählen", "Zwei Screens sind offen.");
        mind.respond("r1", [answer]).await;
        mind.rest().await;
    });
    with_view(|window, view| {
        let mut receiver = setup(window, &view, two_screens());
        let _directory = speech(window, &service, Some(key()), typing());
        down(window, OPENS, false);
        pass(window, 200);
        let sound = begins(window, &view);
        pass(window, 400);
        // Whoever only holds it to talk goes on where they are.
        assert!(!is_in_view(window, "assistant") && !has_keyboard(window, &view));
        // Alt goes up first and the letter would type itself.
        window.simulate_modifiers_change(Default::default());
        down(window, "s", true);
        up(window, "s");
        drop(sound);
        until(window, "the answer", |window| {
            window.debug_bounds("assistant-says").map(|_| ())
        });
        update(window, &view, |w, _, _| {
            assert!(!w.voice.mode.as_ref().unwrap().listens());
        });
        assert!(inputs(&sent(&mut receiver)).is_empty());
        assert!(!has_keyboard(window, &view));
        // The same when they let go soon.
        let listens = |window: &mut VisualTestContext| {
            update(window, &view, |w, _, _| {
                w.voice.mode.as_ref().unwrap().listens()
            })
        };
        down(window, OPENS, false);
        pass(window, 220);
        assert!(listens(window));
        up(window, OPENS);
        assert!(!listens(window) && !has_keyboard(window, &view));
        tap(window, OPENS);
        window.simulate_keystrokes("escape");
        pass(window, 0);
        assert!(!is_open(window));
    });
    script.join().unwrap();
}

/// The goals tell what it has made of the words.
#[test]
fn what_it_hears_is_shown_on_request() {
    for shows_words in [false, true] {
        let (service, script) = serve(|fake| async move {
            let (_mind, mut ear) = both(&fake).await;
            ear.greet().await;
            while ear.next().await.is_some() {}
        });
        with_view(|window, view| {
            let _receiver = setup(window, &view, attached_model());
            let settings = VoiceSettings {
                shows_words,
                ..talking()
            };
            let _directory = speech(window, &service, Some(key()), settings);
            tap(window, OPENS);
            update(window, &view, |w, window, cx| {
                w.assistant_returns_keyboard(window, cx)
            });
            let small = until(window, "the ear", |window| {
                let is_on = window.update(|_, cx| Voice::hearing(cx) == Some(true));
                window.debug_bounds("assistant-pill").filter(|_| is_on)
            });
            update(window, &view, |w, window, cx| {
                w.assistant_reads(scribe::Event::Words("Starte htop".into()), window, cx);
            });
            pass(window, 0);
            let now = window.debug_bounds("assistant-pill").unwrap();
            assert_eq!(now.size.width > small.size.width, shows_words);
            update(window, &view, |w, window, cx| w.close_assistant(window, cx));
        });
        script.join().unwrap();
    }
}

/// One request follows the other without a key, and the
/// user goes on in their terminal meanwhile.
#[test]
fn a_conversation_goes_on_until_the_user_ends_it() {
    let (service, script) = serve(|fake| async move {
        let (mut mind, mut ear) = both(&fake).await;
        ear.greet().await;
        for (id, words, answer) in [
            ("c1", "Split the pane. Wie viele?", "Zwei."),
            ("c2", "Und welcher ist vorn?", "Work."),
        ] {
            ear.expect("input_audio_buffer.append").await;
            ear.send(heard(words)).await;
            ear.recording().await;
            ear.send(transcript(words)).await;
            let told = told(&mind.asked().await);
            assert_eq!(*told.last().unwrap(), format!("user: {words}"));
            mind.respond(id, [done(id, "Frage", answer)]).await;
        }
        mind.rest().await;
    });
    with_view(|window, view| {
        let mut receiver = setup(window, &view, two_screens());
        let _directory = speech(window, &service, Some(key()), talking());
        tap(window, OPENS);
        let says = |window: &mut VisualTestContext| {
            update(window, &view, |w, _, _| {
                let goals = w.voice.mode.as_ref()?.goals.iter();
                let mut said = goals.filter_map(|goal| goal.said.clone());
                said.next_back()
            })
        };
        for answer in ["Zwei.", "Work."] {
            speaks(window, &view);
            until(window, "the answer", |window| {
                (says(window).as_deref() == Some(answer)).then_some(())
            });
            window.simulate_input("ls");
            assert_eq!(inputs(&sent(&mut receiver)).concat(), b"ls");
            pass(window, 6000);
            assert!(is_open(window));
        }
        // Its key only pauses it.
        tap(window, OPENS);
        assert!(is_open(window));
        assert_eq!(window.update(|_, cx| Voice::hearing(cx)), None);
    });
    script.join().unwrap();
}

/// "Tell Codex … and then …": the first half alone must not go out.
#[test]
fn nothing_final_happens_while_the_user_speaks() {
    let (service, script) = serve(|fake| async move {
        let (mut mind, mut ear) = both(&fake).await;
        ear.greet().await;
        ear.recording().await;
        ear.send(transcript("Sag Codex, er soll testen")).await;
        mind.asked().await;
        let message = |id: &str, text: &str| {
            let arguments = json!({"pane": "p1", "text": text});
            act(id, "message", "Codex", true, arguments)
        };
        mind.respond("r1", [message("c1", "Teste")]).await;
        ear.recording().await;
        ear.send(transcript("und danach committen.")).await;
        let told = told(&mind.asked().await);
        assert!(told[0].starts_with("c1: Not done yet"), "{told:?}");
        assert_eq!(*told.last().unwrap(), "user: und danach committen.");
        mind.respond("r2", [message("c2", "Teste und committe danach")])
            .await;
        mind.judged(&harmless()).await;
        mind.rest().await;
    });
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let mut cli = Cli::default();
        let (_panel, terminal, _requests) = open_chat(window, &view, &mut receiver, &mut cli);
        let _directory = speech(window, &service, Some(key()), talking());
        tap(window, OPENS);
        speaks(window, &view);
        let sound = begins(window, &view);
        until(window, "the call", |window| {
            update(window, &view, |w, _, _| {
                w.voice.mode.as_ref()?.has_held_back().then_some(())
            })
        });
        cli.run(window, &mut receiver, &terminal);
        assert!(cli.sent.is_empty());
        drop(sound);
        hears(window, &view, ear::Event::Pauses);
        until(window, "the message", |window| {
            cli.run(window, &mut receiver, &terminal);
            (!cli.sent.is_empty()).then_some(())
        });
        assert_eq!(cli.sent, ["Teste und committe danach"]);
    });
    script.join().unwrap();
}

/// A yes is heard by the application. Everything else is for the model.
#[test]
fn a_question_is_answered_by_voice() {
    let (service, script) = serve(|fake| async move {
        let (mut mind, mut ear) = both(&fake).await;
        ear.greet().await;
        ear.recording().await;
        ear.send(transcript("Was zeigt das Terminal?")).await;
        mind.asked().await;
        let screen = |id: &str, name: &str| {
            let arguments = json!({
                "name": name, "host": "local", "folder": "", "commands": ["sudo htop"],
            });
            act(id, "open_screen", "htop", true, arguments)
        };
        let read = json!({"pane": "p1", "goal": "Lesen"});
        mind.respond("r1", [call("c1", "read", &read)]).await;
        // These words began before the question was there.
        ear.recording().await;
        ear.send(transcript("Ja.")).await;
        let told_first = told(&mind.asked().await);
        assert_eq!(*told_first.last().unwrap(), "user: Ja.");
        mind.respond("r2", [call("c2", "nothing", &json!({}))])
            .await;
        ear.recording().await;
        ear.send(transcript("Nein. Starte htop als Admin.")).await;
        let other = told(&mind.asked().await);
        assert_eq!(*other.last().unwrap(), "user: Starte htop als Admin.");
        mind.respond("r3", [screen("c3", "Last")]).await;
        ear.recording().await;
        ear.send(transcript("Nein, nenn ihn Monitor.")).await;
        let correction = told(&mind.asked().await);
        let no = "developer: [Splitty] For “htop” the user has said no to this: run `sudo htop`.";
        assert!(
            correction.iter().any(|part| part.starts_with(no)),
            "{correction:?}"
        );
        assert_eq!(*correction.last().unwrap(), "user: nenn ihn Monitor.");
        mind.respond("r4", [screen("c4", "Monitor")]).await;
        ear.recording().await;
        ear.send(transcript("Ja, bitte.")).await;
        mind.rest().await;
    });
    with_view(|window, view| {
        let mut model = two_screens();
        model.ui_test_templates(model.lifecycle_token().source_id());
        let mut receiver = setup(window, &view, model);
        let _directory = speech(window, &service, Some(key()), talking());
        let named = |name: &'static str| {
            move |window: &mut VisualTestContext, view: &Entity<Workspace>| {
                let asks = asks(window, view);
                let asked = asks.first();
                matches!(asked, Some(Action::NewScreen { name: asked, .. }) if asked == name)
                    .then_some(())
            }
        };
        tap(window, OPENS);
        speaks(window, &view);
        let sound = begins(window, &view);
        until(window, "the question", |window| {
            let asks = asks(window, &view);
            matches!(asks.first(), Some(Action::Read(_))).then_some(())
        });
        drop(sound);
        hears(window, &view, ear::Event::Pauses);
        until(window, "the early yes", |window| {
            update(window, &view, |w, _, _| {
                let talk = w.voice.conversation.as_ref()?;
                talk.has_heard("Ja.").then_some(())
            })
        });
        assert_eq!(asks(window, &view).len(), 1, "it was no answer");
        speaks(window, &view);
        until(window, "the other question", |window| {
            named("Last")(window, &view)
        });
        speaks(window, &view);
        until(window, "the next question", |window| {
            named("Monitor")(window, &view)
        });
        let applies = |command: &WorkerCommand| matches!(command.kind(), Command::ApplyTemplate { plan, .. } if plan.display_name() == "Monitor");
        assert!(!sent(&mut receiver).iter().any(applies));
        speaks(window, &view);
        until(window, "the Screen", |_| {
            sent(&mut receiver).iter().any(applies).then_some(())
        });
    });
    script.join().unwrap();
}

/// "Once the build is through, …": the model rests and is called again.
#[test]
fn the_end_of_a_program_is_told_and_a_stop_ends_all() {
    let (service, script) = serve(|fake| async move {
        let mut mind = fake.accept().await;
        mind.asked().await;
        let wait = |id: &str| call(id, "wait", &json!({"pane": "p1", "goal": "Build"}));
        mind.respond("r1", [wait("c1")]).await;
        let stop = told(&mind.asked().await);
        assert!(stop[0].starts_with("c1: You are called again"), "{stop:?}");
        assert_eq!(*stop.last().unwrap(), "user: [typed] stopp");
        mind.respond("r2", [call("c2", "nothing", &json!({}))])
            .await;
        let again = told(&mind.asked().await);
        assert_eq!(*again.last().unwrap(), "user: [typed] warte doch darauf");
        mind.respond("r3", [wait("c3")]).await;
        let end = told(&mind.asked().await);
        let ended = "developer: [Splitty] p1 has ended what it did.";
        assert_eq!(*end.last().unwrap(), ended);
        mind.respond("r4", [done("c4", "Build", "Er ist durch.")])
            .await;
        mind.rest().await;
    });
    with_view(|window, view| {
        let _receiver = setup(window, &view, attached_model());
        let _directory = speech(window, &service, Some(key()), typing());
        runs(&view, window, true);
        asks_for(window, "wenn der Build durch ist, sag Bescheid");
        let waits = |window: &mut VisualTestContext| {
            update(window, &view, |w, _, _| !w.voice.watches.is_empty())
        };
        until(window, "the wait", |window| waits(window).then_some(()));
        pass(window, 5000);
        assert!(waits(window) && is_open(window));
        window.simulate_input("stopp");
        window.simulate_keystrokes("enter");
        assert!(!waits(window), "at once, and not once the model agrees");
        closes(window, &view);
        asks_for(window, "warte doch darauf");
        until(window, "the wait", |window| waits(window).then_some(()));
        runs(&view, window, false);
        until(window, "the news", |window| {
            window.debug_bounds("assistant-says").map(|_| ())
        });
    });
    script.join().unwrap();
}

/// A question does not take the stop for itself.
#[test]
fn a_stop_is_more_than_a_no() {
    let (service, script) = serve(|fake| async move {
        let (mut mind, mut ear) = both(&fake).await;
        ear.greet().await;
        ear.recording().await;
        ear.send(transcript("Sag Bescheid, wenn der Build durch ist."))
            .await;
        mind.asked().await;
        let build = json!({"pane": "p1", "goal": "Build"});
        let (wait, read) = (call("c1", "wait", &build), call("c2", "read", &build));
        mind.respond("r1", [wait, read]).await;
        ear.recording().await;
        ear.send(transcript("Stopp.")).await;
        let stop = told(&mind.asked().await);
        assert_eq!(*stop.last().unwrap(), "user: Stopp.");
        mind.rest().await;
    });
    with_view(|window, view| {
        let _receiver = setup(window, &view, attached_model());
        let _directory = speech(window, &service, Some(key()), talking());
        runs(&view, window, true);
        tap(window, OPENS);
        speaks(window, &view);
        until(window, "the question", |window| {
            (asks(window, &view).len() == 1).then_some(())
        });
        let waits =
            |window: &mut VisualTestContext| update(window, &view, |w, _, _| w.voice.watches.len());
        assert_eq!(waits(window), 1);
        speaks(window, &view);
        until(window, "the stop", |window| {
            asks(window, &view).is_empty().then_some(())
        });
        assert_eq!(waits(window), 0);
    });
    script.join().unwrap();
}

/// The steps of a goal keep their order, also where the user decides about one
/// of them. With a no none of them happens, nor once the goal was stopped.
#[test]
fn what_follows_a_question_for_the_same_goal_waits_for_the_answer() {
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Says {
        Yes,
        No,
        /// The model learns of it, and the question goes with the goal. The
        /// Enter behind the words is no yes.
        Something,
    }
    use Says::*;
    for says in [Yes, No, Something] {
        let (tells, is_told) = std::sync::mpsc::channel();
        let (service, script) = serve(move |fake| async move {
            let mut mind = fake.accept().await;
            mind.asked().await;
            let push = json!({"pane": "p1", "command": "git push"});
            let push = act("c1", "run", "Push", false, push);
            let copy = act("c2", "copy", "Push", false, json!({"text": "pushed"}));
            let pause = call("c3", "pause", &json!({"goal": "Push", "seconds": 600}));
            // Another goal has nothing to wait for.
            let rename = json!({"screen": "s1", "name": "Shop"});
            let rename = act("c4", "rename", "Name", true, rename);
            mind.respond("r1", [push, copy, pause, rename]).await;
            mind.judged(&harmless()).await;
            let mut results = String::new();
            while !results.contains("c2: ") {
                results += &told(&mind.asked().await).join("\n");
                let stops = json!({"goal": "Push", "state": "stopped", "say": ""});
                let answer = match results.contains("lass das") {
                    true => call("c5", "done", &stops),
                    false => call("c5", "nothing", &json!({})),
                };
                mind.respond("r2", [answer]).await;
            }
            tells.send(results).unwrap();
            mind.rest().await;
        });
        with_view(|window, view| {
            let mut receiver = setup(window, &view, attached_model());
            let _directory = speech(window, &service, Some(key()), typing());
            let terminal = update(window, &view, |w, _, _| w.focused_terminal().unwrap());
            let shows = |window: &mut VisualTestContext, text: &str| {
                window.update(|_, cx| {
                    terminal.update(cx, |t, cx| t.feed(text.as_bytes(), false, cx));
                });
            };
            shows(window, "~ ❯ ");
            let copied = |window: &mut VisualTestContext| {
                let item = window.read_from_clipboard();
                item.and_then(|item| item.text())
            };
            let has_pause = |window: &mut VisualTestContext| {
                update(window, &view, |w, _, _| !w.voice.pauses.is_empty())
            };
            asks_for(window, "push das, kopier pushed und nenn den Screen Shop");
            let mut commands = Vec::new();
            until(window, "the question and the other goal", |window| {
                commands.extend(sent(&mut receiver));
                let renames = |command: &WorkerCommand| {
                    matches!(command.kind(), Command::RenameScreen { .. })
                };
                let is_asked = !asks(window, &view).is_empty();
                (is_asked && commands.iter().any(renames)).then_some(())
            });
            pass(window, 1000);
            assert_eq!((copied(window), has_pause(window)), (None, false));
            // Whoever speaks meanwhile can still answer with a key.
            for words in ["hm", ""] {
                let words = scribe::Event::Words(words.into());
                update(window, &view, |w, window, cx| {
                    w.assistant_reads(words, window, cx)
                });
            }
            assert!(has_keyboard(window, &view));
            let mut typed = Vec::new();
            match says {
                Yes => {
                    window.simulate_keystrokes("tab");
                    until(window, "the push", |_| {
                        typed.extend(inputs(&sent(&mut receiver)).concat());
                        (!typed.is_empty()).then_some(())
                    });
                    shows(window, "git push\r\nDone\r\n~ ❯ ");
                    until(window, "all of them", |window| {
                        has_pause(window).then_some(())
                    });
                }
                No => window.simulate_keystrokes("escape"),
                Something => goes_on(window, "lass das mit dem Push"),
            }
            let results = until(window, "the results", |_| is_told.try_recv().ok());
            assert_eq!(results.contains("c2: Not done"), says != Yes, "{results}");
            until(window, "the end of the question", |window| {
                asks(window, &view).is_empty().then_some(())
            });
            pass(window, 3000);
            typed.extend(inputs(&sent(&mut receiver)).concat());
            let (expected, last) = match says {
                Yes => (&b"git push\r"[..], Some("pushed")),
                No | Something => (&b""[..], None),
            };
            assert_eq!(typed, expected);
            assert_eq!(copied(window).as_deref(), last);
            assert_eq!(has_pause(window), says == Yes);
        });
        script.join().unwrap();
    }
}

/// The place that a question is about stays in view, unless the user wants to
/// see something else after it.
#[test]
fn what_leads_away_from_a_question_waits_for_its_answer() {
    let (service, script) = serve(|fake| async move {
        let mut mind = fake.accept().await;
        mind.asked().await;
        let run = |id: &str| {
            let arguments = json!({"pane": "p1", "command": "pwd"});
            act(id, "run", "pwd", false, arguments)
        };
        let show = |id: &str| act(id, "show", "Second", true, json!({"target": "s2"}));
        mind.respond("r1", [run("c1"), show("c2")]).await;
        // It is told of what has happened in between.
        for (words, wish) in [
            ("user: Nochmal pwd in Work.", run("c3")),
            ("user: Zeig mir erst Second.", show("c4")),
        ] {
            while told(&mind.asked().await).last().unwrap() != words {
                mind.respond("r", [call("n", "nothing", &json!({}))]).await;
            }
            mind.respond("r2", [wish]).await;
        }
        mind.rest().await;
    });
    with_view(|window, view| {
        let mut receiver = setup(window, &view, two_screens());
        let settings = VoiceSettings {
            asks: Asks::Always,
            ..typing()
        };
        let _directory = speech(window, &service, Some(key()), settings);
        let (work, terminal) = update(window, &view, |w, _, _| {
            (
                w.current_screen_key().unwrap(),
                w.focused_terminal().unwrap(),
            )
        });
        let shows = |window: &mut VisualTestContext, text: &str| {
            window.update(|_, cx| {
                terminal.update(cx, |t, cx| t.feed(text.as_bytes(), false, cx));
            });
        };
        shows(window, "~ ❯ ");
        let question = |window: &mut VisualTestContext| {
            until(window, "the question", |window| {
                (asks(window, &view).len() == 1).then_some(())
            });
        };
        asks_for(window, "führ in Work pwd aus und zeig dann Second");
        question(window);
        pass(window, 500);
        assert_eq!(wanted(&sent(&mut receiver)), None);
        window.simulate_keystrokes("tab");
        let (mut typed, mut shown) = (Vec::new(), None);
        until(window, "both, one after the other", |_| {
            let commands = sent(&mut receiver);
            typed.extend(inputs(&commands).concat());
            shown = wanted(&commands);
            shown.clone()
        });
        assert_eq!(typed, b"pwd\r");
        let second = shown.unwrap();
        assert_eq!(second.screen_id(), "second");
        show(window, &view, &second);
        shows(window, "pwd\r\n/home\r\n~ ❯ ");

        show(window, &view, &work);
        let says = |window: &mut VisualTestContext, words: &str| {
            let text = scribe::Event::Text(words.into());
            update(window, &view, |w, window, cx| {
                w.assistant_reads(text, window, cx)
            });
        };
        says(window, "Nochmal pwd in Work.");
        question(window);
        sent(&mut receiver);
        says(window, "Zeig mir erst Second.");
        until(window, "the other Screen", |_| wanted(&sent(&mut receiver)));
        assert_eq!(asks(window, &view).len(), 1, "it still waits");
    });
    script.join().unwrap();
}

/// What a terminal shows at the end of a wait goes to the model, and the user
/// sees where that is.
#[test]
fn what_is_read_after_a_wait_is_marked() {
    let (service, script) = serve(|fake| async move {
        let mut mind = fake.accept().await;
        mind.asked().await;
        let wait = call("c1", "wait", &json!({"pane": "p1", "goal": "Build"}));
        mind.respond("r1", [wait]).await;
        let end = told(&mind.asked().await);
        assert!(end.last().unwrap().contains("build finished"), "{end:?}");
        mind.rest().await;
    });
    with_view(|window, view| {
        let _receiver = setup(window, &view, attached_model());
        let settings = VoiceSettings {
            contents: true,
            ..typing()
        };
        let _directory = speech(window, &service, Some(key()), settings);
        runs(&view, window, true);
        asks_for(window, "was sagt der Build, wenn er durch ist");
        until(window, "the wait", |window| {
            update(window, &view, |w, _, _| !w.voice.watches.is_empty()).then_some(())
        });
        let is_marked = |window: &mut VisualTestContext| {
            update(window, &view, |w, _, _| !w.voice.marks.is_empty())
        };
        assert!(!is_marked(window));
        update(window, &view, |w, _, cx| {
            let terminal = w.focused_terminal().unwrap();
            terminal.update(cx, |t, cx| t.feed(b"build finished\r\n$ ", false, cx));
        });
        runs(&view, window, false);
        until(window, "the mark", |window| is_marked(window).then_some(()));
    });
    script.join().unwrap();
}

#[test]
fn reading_waits_for_the_user_unless_they_allow_it() {
    let (service, script) = serve(|fake| async move {
        let mut mind = fake.accept().await;
        mind.asked().await;
        let read = |id: &str| call(id, "read", &json!({"pane": "p1", "goal": "Build"}));
        mind.respond("r1", [read("c1")]).await;
        let first = told(&mind.asked().await);
        assert!(
            first.last().unwrap().contains("build finished"),
            "{first:?}"
        );
        mind.respond("r2", [read("c2")]).await;
        let second = told(&mind.asked().await);
        assert!(
            second.last().unwrap().contains("build finished"),
            "{second:?}"
        );
        mind.respond("r3", [read("c3")]).await;
        let third = told(&mind.asked().await);
        assert!(third[0].starts_with("c3: It shows this now"), "{third:?}");
        mind.respond("r4", [done("c4", "Build", "Ja.")]).await;
        mind.rest().await;
    });
    with_view(|window, view| {
        let _receiver = setup(window, &view, two_screens());
        let _directory = speech(window, &service, Some(key()), typing());
        update(window, &view, |w, _, cx| {
            let terminal = w.focused_terminal().unwrap();
            terminal.update(cx, |t, cx| t.feed(b"build finished\r\n$ ", false, cx));
        });
        asks_for(window, "ist der Build durch");
        let is_free =
            |window: &mut VisualTestContext| window.update(|_, cx| Voice::settings(cx).contents);
        for (button, is_free_then) in [("assistant-confirm", false), ("assistant-always", true)] {
            let place = until(window, "the question", |window| window.debug_bounds(button));
            pass(window, 400);
            window.simulate_click(place.center(), Default::default());
            assert_eq!(is_free(window), is_free_then);
        }
        until(window, "the answer", |window| {
            window.debug_bounds("assistant-says").map(|_| ())
        });
        assert!(asks(window, &view).is_empty());
    });
    script.join().unwrap();
}

/// The model sees what the window draws, the user gets it, and an agent as well.
#[test]
fn a_picture_is_seen_copied_and_sent_along() {
    let (service, script) = serve(|fake| async move {
        let mut mind = fake.accept().await;
        mind.asked().await;
        let look = call("c1", "look", &json!({"of": "p1", "goal": "Bild"}));
        let copy = json!({"name": "Copy Screenshot of Window"});
        let copy = act("c2", "command", "Bild", false, copy);
        mind.respond("r1", [look, copy]).await;
        let seen = mind.asked().await;
        assert_eq!(told(&seen)[1], "c2: The screenshot is in the clipboard");
        let picture = &seen["input"][0]["output"][1];
        assert_eq!(picture["type"], "input_image");
        let picture = picture["image_url"].as_str().unwrap();
        assert!(picture.starts_with("data:image/png;base64,"));
        let message = json!({"pane": "p1", "text": "Schau mal", "picture": "window"});
        mind.respond("r2", [act("c3", "message", "Bild", true, message)])
            .await;
        let question = mind.judged(&harmless()).await;
        assert!(
            question.contains("with a picture of the whole window"),
            "{question}"
        );
        mind.rest().await;
    });
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        draws(window);
        let mut cli = Cli::default();
        let (panel, terminal, _requests) = open_chat(window, &view, &mut receiver, &mut cli);
        let mut settings = typing();
        settings.contents = true;
        let _directory = speech(window, &service, Some(key()), settings);
        asks_for(window, "schau dir das an und schick es Codex");
        let on_its_way = until(window, "the picture on its way", |window| {
            stores(&cli.run(window, &mut receiver, &terminal))
        });
        assert!(cli.sent.is_empty());
        stored(window, &view, on_its_way);
        until(window, "the message", |window| {
            cli.run(window, &mut receiver, &terminal);
            (!cli.sent.is_empty()).then_some(())
        });
        assert!(cli.sent[0].contains("Schau mal"), "{:?}", cli.sent);
        assert_eq!(draft(window, &panel), "");
        closes(window, &view);
    });
    script.join().unwrap();
}

/// The window draws this for a picture, after a while.
fn draws(window: &mut VisualTestContext) {
    let drawn = screenshot::tests::Draws(800, 600, Duration::from_millis(50));
    window.update(|_, cx| cx.set_global(drawn));
}

/// What the window wants to have stored for an agent, and for which request.
fn stores(commands: &[WorkerCommand]) -> Option<(SourceToken, Uuid)> {
    commands.iter().find_map(|it| match it.kind() {
        Command::StoreFiles { request_id, .. } => Some((it.source_token()?, *request_id)),
        _ => None,
    })
}

/// A picture for an agent leaves the window as well. The user sees it before
/// that, and where it goes.
#[test]
fn a_picture_for_an_agent_needs_the_same_permission() {
    let (service, script) = serve(|fake| async move {
        let mut mind = fake.accept().await;
        mind.asked().await;
        let message = json!({"pane": "p1", "text": "Schau mal", "picture": "window"});
        mind.respond("r1", [act("c1", "message", "Bild", true, message)])
            .await;
        mind.rest().await;
    });
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        draws(window);
        let mut cli = Cli::default();
        let (_panel, terminal, _requests) = open_chat(window, &view, &mut receiver, &mut cli);
        let _directory = speech(window, &service, Some(key()), typing());
        asks_for(window, "schick Codex ein Bild");
        assert_eq!(is_asked(window, &view), PICTURED);
        pass(window, 0);
        assert!(window.debug_bounds("assistant-ask-picture").is_some());
        for _ in 0..10 {
            assert!(stores(&cli.run(window, &mut receiver, &terminal)).is_none());
            pass(window, 100);
        }
        tap(window, "tab");
        until(window, "the picture on its way", |window| {
            stores(&cli.run(window, &mut receiver, &terminal))
        });
    });
    script.join().unwrap();
}

/// The window goes to the agent of a message, also to ask about it. What the
/// user wants to have sent is what they have seen before that.
#[test]
fn a_picture_shows_the_window_as_it_was_asked_for() {
    let (service, script) = serve(|fake| async move {
        let mut mind = fake.accept().await;
        mind.asked().await;
        let message = json!({"pane": "p1", "text": "Schau mal", "picture": "window"});
        mind.respond("r1", [act("c1", "message", "Bild", true, message)])
            .await;
        mind.rest().await;
    });
    with_view(|window, view| {
        let mut receiver = setup(window, &view, two_terminals());
        draws(window);
        let mut cli = Cli::default();
        let _chat = open_chat(window, &view, &mut receiver, &mut cli);
        let _directory = speech(window, &service, Some(key()), typing());
        let [work, second] = opened(window, &view);
        show(window, &view, &second);
        sent(&mut receiver);
        asks_for(window, "schick Codex ein Bild");
        until(window, "the picture", |window| {
            update(window, &view, |w, _, _| {
                let mut sends = w.voice.sends.iter();
                sends.any(|it| it.takes_picture()).then_some(())
            })
        });
        assert_eq!(wanted(&sent(&mut receiver)), None);
        let there = until(window, "the way there", |_| wanted(&sent(&mut receiver)));
        assert_eq!(there, work);
        show(window, &view, &work);
        assert_eq!(is_asked(window, &view), PICTURED);
    });
    script.join().unwrap();
}

/// Whatever was still to go out ends with the assistant, also while a picture
/// for it is on its way.
#[test]
fn a_message_ends_with_the_assistant() {
    for is_stored in [false, true] {
        let (service, script) = serve(|fake| async move {
            let mut mind = fake.accept().await;
            mind.asked().await;
            let message = json!({"pane": "p1", "text": "Schau mal", "picture": "window"});
            mind.respond("r1", [act("c1", "message", "Bild", true, message)])
                .await;
            mind.judged(&harmless()).await;
            mind.rest().await;
        });
        with_view(|window, view| {
            let mut receiver = setup(window, &view, attached_model());
            draws(window);
            let mut cli = Cli::default();
            let (_panel, terminal, _requests) = open_chat(window, &view, &mut receiver, &mut cli);
            let mut settings = typing();
            settings.contents = true;
            let _directory = speech(window, &service, Some(key()), settings);
            asks_for(window, "schick Codex ein Bild");
            until(window, "the picture", |window| {
                update(window, &view, |w, _, _| {
                    let mut sends = w.voice.sends.iter();
                    sends.any(|it| it.takes_picture()).then_some(())
                })
            });
            let mut on_its_way =
                |window: &mut VisualTestContext| stores(&cli.run(window, &mut receiver, &terminal));
            let picture =
                is_stored.then(|| until(window, "the picture on its way", &mut on_its_way));
            update(window, &view, |w, window, cx| w.close_assistant(window, cx));
            if let Some(picture) = picture {
                stored(window, &view, picture);
            }
            for _ in 0..30 {
                assert!(on_its_way(window).is_none());
                pass(window, 100);
            }
            assert!(cli.sent.is_empty(), "{:?}", cli.sent);
            // The panel is only out of sight for the picture.
            tap(window, OPENS);
            assert!(is_open(window));
        });
        script.join().unwrap();
    }
}

/// The words that came after a request count for it, also where it waits for a
/// judge. The model hears at once that it was not done, with all that follows.
#[test]
fn a_correction_comes_before_what_was_still_to_go() {
    let (service, script) = serve(|fake| async move {
        let mut mind = fake.accept().await;
        mind.asked().await;
        let message = |id: &str, text: &str| {
            let arguments = json!({"pane": "p1", "text": text});
            act(id, "message", "Codex", false, arguments)
        };
        let wait = call("c2", "wait", &json!({"pane": "p1", "goal": "Codex"}));
        mind.respond("r1", [message("c1", "Teste"), wait]).await;
        let question = mind.asked().await;
        let told = told(&mind.asked().await);
        for (part, call) in told.iter().zip(["c1", "c2"]) {
            let undone = format!("{call}: Not done: the user has said more");
            assert!(part.starts_with(&undone), "{told:?}");
        }
        assert_eq!(told.last().unwrap(), "user: [typed] nein, baue es nur");
        mind.judge(&question, &harmless()).await;
        mind.respond("r2", [message("c3", "Baue es")]).await;
        mind.judged(&harmless()).await;
        mind.asked().await;
        mind.respond("r3", [done("c4", "Codex", "")]).await;
        mind.rest().await;
    });
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let mut cli = Cli::default();
        let (_panel, terminal, _requests) = open_chat(window, &view, &mut receiver, &mut cli);
        let _directory = speech(window, &service, Some(key()), typing());
        asks_for(window, "sag Codex er soll testen");
        until(window, "the wait for a judge", |window| {
            update(window, &view, |w, _, _| {
                (w.voice.next.len() == 2).then_some(())
            })
        });
        goes_on(window, "nein, baue es nur");
        until(window, "the message", |window| {
            cli.run(window, &mut receiver, &terminal);
            (!cli.sent.is_empty()).then_some(())
        });
        assert_eq!(cli.sent, ["Baue es"]);
    });
    script.join().unwrap();
}

/// A message has begun once its agent gets letters of it. Until then the words
/// of the user count, also while its picture still travels.
#[test]
fn a_message_is_taken_back_until_it_is_typed() {
    let (service, script) = serve(|fake| async move {
        let mut mind = fake.accept().await;
        mind.asked().await;
        let message = json!({"pane": "p1", "text": "Teste", "picture": "window"});
        mind.respond("r1", [act("c1", "message", "Codex", true, message)])
            .await;
        mind.judged(&harmless()).await;
        let told = told(&mind.asked().await);
        let undone = "c1: Not done: the user has said more";
        assert!(told.iter().any(|it| it.starts_with(undone)), "{told:?}");
        let message = json!({"pane": "p1", "text": "Baue es"});
        mind.respond("r2", [act("c2", "message", "Codex", true, message)])
            .await;
        mind.judged(&harmless()).await;
        mind.rest().await;
    });
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        draws(window);
        let mut cli = Cli::default();
        let (_panel, terminal, _requests) = open_chat(window, &view, &mut receiver, &mut cli);
        let mut settings = typing();
        settings.contents = true;
        let _directory = speech(window, &service, Some(key()), settings);
        asks_for(window, "schick Codex das Bild, er soll testen");
        let on_its_way = until(window, "the picture on its way", |window| {
            stores(&cli.run(window, &mut receiver, &terminal))
        });
        goes_on(window, "nein, ohne Bild, und er soll bauen");
        stored(window, &view, on_its_way);
        until(window, "the message", |window| {
            cli.run(window, &mut receiver, &terminal);
            (!cli.sent.is_empty()).then_some(())
        });
        closes(window, &view);
        assert_eq!(cli.sent, ["Baue es"]);
    });
    script.join().unwrap();
}

/// The panel is not in a picture, but whoever types there goes on meanwhile. A
/// key that nobody has seen go up does not hold the next one back.
#[test]
fn a_picture_leaves_the_keyboard_where_it_is() {
    let (service, script) = serve(|fake| async move {
        let mut mind = fake.accept().await;
        mind.asked().await;
        let message = json!({"pane": "p1", "text": "Schau mal", "picture": "window"});
        mind.respond("r1", [act("c1", "message", "Bild", true, message)])
            .await;
        mind.judged(&harmless()).await;
        for words in ["warte", "doch nicht"] {
            let told = told(&mind.asked().await);
            assert_eq!(told.last().unwrap(), &format!("user: [typed] {words}"));
            mind.respond("r2", [call("c2", "nothing", &json!({}))])
                .await;
        }
        mind.rest().await;
    });
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        draws(window);
        let mut cli = Cli::default();
        open_chat(window, &view, &mut receiver, &mut cli);
        let mut settings = typing();
        settings.contents = true;
        let _directory = speech(window, &service, Some(key()), settings);
        asks_for(window, "schick Codex ein Bild");
        until(window, "the picture", |window| {
            update(window, &view, |w, _, _| w.takes_screenshot().then_some(()))
        });
        let has_heard = |window: &mut VisualTestContext, words: &str| {
            update(window, &view, |w, _, _| {
                let talk = w.voice.conversation.as_ref()?;
                talk.has_heard(words).then_some(())
            })
        };
        window.simulate_input("warte");
        assert!(update(window, &view, |w, _, _| w.takes_screenshot()));
        window.simulate_keystrokes("enter");
        until(window, "the words", |window| has_heard(window, "warte"));
        goes_on(window, "doch nicht");
        until(window, "the other words", |window| {
            has_heard(window, "doch nicht")
        });
    });
    script.join().unwrap();
}

/// Its picture is still on its way when somebody begins to speak. That can
/// change the message, so it goes out once it is known that it does not.
#[test]
fn a_message_waits_while_somebody_speaks() {
    for has_chat in [true, false] {
        let (service, script) = serve(|fake| async move {
            let (mut mind, mut ear) = both(&fake).await;
            ear.greet().await;
            ear.recording().await;
            ear.send(transcript("Schick Codex das Bild.")).await;
            mind.asked().await;
            let message = json!({"pane": "p1", "text": "Schau mal", "picture": "window"});
            mind.respond("r1", [act("c1", "message", "Codex", true, message)])
                .await;
            mind.judged(&harmless()).await;
            ear.recording().await;
            ear.send(transcript("…")).await;
            mind.rest().await;
        });
        with_view(|window, view| {
            let mut receiver = setup(window, &view, attached_model());
            draws(window);
            let mut cli = Cli::default();
            let terminal = match has_chat {
                true => open_chat(window, &view, &mut receiver, &mut cli).1,
                false => {
                    cli.codex = true;
                    update(window, &view, |w, _, cx| {
                        w.fixture_agents_menu("p0", false, cx);
                        w.focused_terminal().unwrap()
                    })
                }
            };
            cli.paint(window, &terminal);
            let settings = VoiceSettings {
                contents: true,
                ..talking()
            };
            let _directory = speech(window, &service, Some(key()), settings);
            tap(window, OPENS);
            speaks(window, &view);
            let picture = until(window, "the picture on its way", |window| {
                stores(&cli.run(window, &mut receiver, &terminal))
            });
            let sound = begins(window, &view);
            stored(window, &view, picture);
            for _ in 0..10 {
                cli.run(window, &mut receiver, &terminal);
                pass(window, 100);
            }
            assert!(
                cli.sent.is_empty() && cli.draft.is_empty(),
                "{:?}",
                cli.sent
            );
            drop(sound);
            hears(window, &view, ear::Event::Pauses);
            until(window, "the message", |window| {
                cli.run(window, &mut receiver, &terminal);
                (!cli.sent.is_empty()).then_some(())
            });
            assert!(cli.sent[0].contains("Schau mal"), "{:?}", cli.sent);
        });
        script.join().unwrap();
    }
}

/// What comes after a pause waits on while the user talks about something else.
/// It only waits for the answer to that as well, which could end its goal.
#[test]
fn what_comes_after_a_pause_outlasts_other_words() {
    for types in [false, true] {
        a_step_after_a_pause(types);
    }
}

fn a_step_after_a_pause(types: bool) {
    let (waits, has_waited) = std::sync::mpsc::channel();
    let (service, script) = serve(move |fake| async move {
        let mut mind = fake.accept().await;
        mind.asked().await;
        let pause = call("c1", "pause", &json!({"goal": "Später", "seconds": 5}));
        let step = match types {
            true => ("run", json!({"pane": "p1", "command": "make"})),
            false => ("copy", json!({"text": "make"})),
        };
        let step = act("c2", step.0, "Später", true, step.1);
        mind.respond("r1", [pause, step]).await;
        mind.judged(&harmless()).await;
        let told = told(&mind.asked().await);
        assert_eq!(told.last().unwrap(), "user: [typed] wie viele Screens?");
        assert!(!told.concat().contains("Not done"), "{told:?}");
        has_waited.recv().unwrap();
        mind.respond("r2", [done("c3", "Zählen", "Einer.")]).await;
        mind.rest().await;
    });
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let _directory = speech(window, &service, Some(key()), typing());
        let terminal = update(window, &view, |w, _, _| w.focused_terminal().unwrap());
        window.update(|_, cx| {
            terminal.update(cx, |t, cx| t.feed("~ ❯ ".as_bytes(), false, cx));
        });
        sent(&mut receiver);
        let mut is_there = |window: &mut VisualTestContext| {
            let is_there = match types {
                true => inputs(&sent(&mut receiver)).concat() == b"make\r",
                false => {
                    let item = window.read_from_clipboard();
                    item.and_then(|item| item.text()).as_deref() == Some("make")
                }
            };
            is_there.then_some(())
        };
        asks_for(window, "mach das in fünf Sekunden");
        until(window, "the pause", |window| {
            update(window, &view, |w, _, _| {
                (w.voice.pauses.len() == 1).then_some(())
            })
        });
        goes_on(window, "wie viele Screens?");
        for _ in 0..12 {
            pass(window, 1000);
        }
        assert_eq!(is_there(window), None);
        waits.send(()).unwrap();
        until(window, "the step", is_there);
    });
    script.join().unwrap();
}

/// The first call of an answer is not all of it. What follows may end what was
/// still to come, and so does an answer that never comes.
#[test]
fn nothing_goes_on_before_the_model_has_said_all() {
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Ends {
        Stops,
        /// It has words of its own for the goal.
        Renames,
        /// The same where several could be meant.
        IsUnclear,
        IsCutOff,
        Fails,
    }
    use Ends::*;
    for ends in [Stops, Renames, IsUnclear, IsCutOff, Fails] {
        let has_reminder = matches!(ends, IsUnclear | Fails);
        let (waits, has_waited) = std::sync::mpsc::channel();
        let (service, script) = serve(move |fake| async move {
            let mut mind = fake.accept().await;
            mind.asked().await;
            let pause = |id: &str, goal: &str, seconds: usize| {
                call(id, "pause", &json!({"goal": goal, "seconds": seconds}))
            };
            let copy = act("c2", "copy", "Später", true, json!({"text": "make"}));
            let reminder = has_reminder.then(|| pause("c0", "Tee", 60));
            let question = json!({"goal": "Datei öffnen", "question": "Welche?"});
            let question = (ends == Fails).then(|| call("c5", "ask", &question));
            let wants = [pause("c1", "Später", 5), copy].into_iter();
            let wants = wants.chain(reminder).chain(question);
            mind.respond("r1", wants).await;
            mind.judged(&harmless()).await;
            mind.asked().await;
            let show = act("c3", "show", "Zeigen", true, json!({"target": "s2"}));
            mind.send(show).await;
            has_waited.recv().unwrap();
            let stopped = |goal: &str| {
                let stopped = json!({"goal": goal, "state": "stopped", "say": ""});
                call("c4", "done", &stopped)
            };
            match ends {
                Stops => {}
                Fails => return drop((mind, fake)),
                IsCutOff => {
                    mind.send(incomplete()).await;
                    mind.asked().await;
                }
                Renames => {
                    mind.respond("r2", [stopped("Kopieren")]).await;
                    return mind.rest().await;
                }
                IsUnclear => {
                    mind.respond("r2", [stopped("Kopieren")]).await;
                    let told = told(&mind.asked().await).concat();
                    assert!(told.contains("No goal is called “Kopieren”"), "{told}");
                }
            }
            mind.respond("r3", [stopped("Später")]).await;
            mind.rest().await;
        });
        with_view(|window, view| {
            let mut receiver = setup(window, &view, two_screens());
            let _directory = speech(window, &service, Some(key()), typing());
            asks_for(window, "kopier das in fünf Sekunden");
            let has_pause = |window: &mut VisualTestContext| {
                update(window, &view, |w, _, _| {
                    let mut pauses = w.voice.pauses.iter();
                    pauses.any(|pause| pause.report.goal == "Später")
                })
            };
            until(window, "the pause", |window| {
                has_pause(window).then_some(())
            });
            goes_on(window, "lass das und zeig second");
            until(window, "the Screen", |_| wanted(&sent(&mut receiver)));
            for _ in 0..12 {
                pass(window, 1000);
            }
            assert!(window.read_from_clipboard().is_none(), "{ends:?}");
            waits.send(()).unwrap();
            until(window, "the end of the pause", |window| {
                (!has_pause(window)).then_some(())
            });
            for _ in 0..5 {
                pass(window, 1000);
            }
            assert!(window.read_from_clipboard().is_none(), "{ends:?}");
            // The user reads why, and is reminded all the same.
            let (goals, pauses) = update(window, &view, |w, _, _| {
                let goals = w.voice.mode.iter().flat_map(|mode| mode.goals.iter());
                (goals.cloned().collect::<Vec<_>>(), w.voice.pauses.len())
            });
            assert_eq!(pauses, usize::from(has_reminder), "{ends:?}");
            if ends == Fails {
                let said = |title: &str| {
                    let goal = goals.iter().find(|goal| goal.title == title);
                    goal.and_then(|goal| goal.said.as_deref())
                };
                assert_eq!(said("Später"), Some(UNANSWERED), "{goals:?}");
                assert_eq!(said("Datei öffnen"), Some("Welche?"), "{goals:?}");
            }
        });
        script.join().unwrap();
    }
}

/// The model says something about another matter while a step is scheduled. The
/// user goes on seeing that, and a stop finds it under any title.
#[test]
fn what_is_scheduled_ends_with_no_other_goal() {
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Says {
        AnAnswer,
        /// The model has called the goal reached in advance.
        AnAnswerAfterAll,
        AFailure,
    }
    use Says::*;
    for says in [AnAnswer, AnAnswerAfterAll, AFailure] {
        let (service, script) = serve(move |fake| async move {
            let mut mind = fake.accept().await;
            mind.asked().await;
            let pause = call("c1", "pause", &json!({"goal": "Später", "seconds": 600}));
            let copy = act("c2", "copy", "Später", true, json!({"text": "make"}));
            let early = (says == AnAnswerAfterAll).then(|| done("c3", "Später", "Gleich."));
            let wants = [pause, copy].into_iter().chain(early);
            mind.respond("r1", wants).await;
            mind.judged(&harmless()).await;
            mind.asked().await;
            let ends = |id: &str, goal: &str, state: &str, said: &str| {
                let ends = json!({"goal": goal, "state": state, "say": said});
                call(id, "done", &ends)
            };
            if says == AFailure {
                let failed = ends("c4", "Kürzel ändern", "failed", "Einer.");
                mind.respond("r2", [failed]).await;
                return mind.rest().await;
            }
            mind.respond("r2", [done("c4", "Zählen", "Einer.")]).await;
            mind.asked().await;
            let stopped = ends("c5", "Zwischenablage", "stopped", "");
            mind.respond("r3", [stopped]).await;
            mind.rest().await;
        });
        with_view(|window, view| {
            let _receiver = setup(window, &view, attached_model());
            let _directory = speech(window, &service, Some(key()), typing());
            let has_pause = |window: &mut VisualTestContext| {
                update(window, &view, |w, _, _| !w.voice.pauses.is_empty())
            };
            let goal = |window: &mut VisualTestContext, is_it: fn(&Goal) -> bool| {
                update(window, &view, |w, _, _| {
                    let mut goals = w.voice.mode.iter().flat_map(|mode| mode.goals.iter());
                    goals.find(|goal| is_it(goal)).cloned()
                })
            };
            asks_for(window, "kopier das in zehn Minuten");
            until(window, "the pause", |window| {
                has_pause(window).then_some(())
            });
            goes_on(window, "wie viele Screens?");
            until(window, "the answer", |window| {
                goal(window, |goal| goal.said.as_deref() == Some("Einer."))
            });
            let later = goal(window, |goal| goal.title == "Später").unwrap();
            assert_eq!(later.is_over(), says == AnAnswerAfterAll);
            assert!(later.stage == Stage::Works || later.said.as_deref() == Some("Gleich."));
            if says != AFailure {
                goes_on(window, "lass die Zwischenablage");
                until(window, "the stop", |window| {
                    (!has_pause(window)).then_some(())
                });
            }
            for _ in 0..61 {
                pass(window, 10_000);
            }
            let copied = window.read_from_clipboard().and_then(|item| item.text());
            let expected = (says == AFailure).then_some("make");
            assert_eq!(copied.as_deref(), expected, "{says:?}");
        });
        script.join().unwrap();
    }
}

/// The same for a command whose terminal is not ready for it yet.
#[test]
fn a_command_that_was_overtaken_is_not_typed() {
    let (service, script) = serve(|fake| async move {
        let mut mind = fake.accept().await;
        mind.asked().await;
        let run = json!({"pane": "p1", "command": "make"});
        mind.respond("r1", [act("c1", "run", "Bauen", true, run)])
            .await;
        mind.judged(&harmless()).await;
        // It is told with these words or after them.
        let is_not_typed = |part: &String| part.contains("the command was not typed");
        while !told(&mind.asked().await).iter().any(is_not_typed) {
            mind.respond("r2", [call("c2", "nothing", &json!({}))])
                .await;
        }
        mind.respond("r3", [done("c3", "Bauen", "")]).await;
        mind.rest().await;
    });
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let _directory = speech(window, &service, Some(key()), typing());
        let terminal = update(window, &view, |w, _, _| w.focused_terminal().unwrap());
        asks_for(window, "bau das");
        until(window, "the wait for a prompt", |window| {
            update(window, &view, |w, _, _| {
                (!w.voice.looks.is_empty()).then_some(())
            })
        });
        goes_on(window, "nein, lass es");
        window.update(|_, cx| {
            terminal.update(cx, |t, cx| t.feed("~ ❯ ".as_bytes(), false, cx));
        });
        closes(window, &view);
        let typed = inputs(&sent(&mut receiver)).concat();
        assert!(typed.is_empty(), "{typed:?}");
    });
    script.join().unwrap();
}

/// Its effect is on the screen, so it is judged by what is there when its turn
/// comes, and once more where that has changed by then. Seconds that go on
/// are no change, and any other number is.
#[test]
fn a_key_is_judged_by_what_is_shown_when_it_goes() {
    let (changes, is_changed) = std::sync::mpsc::channel();
    let (service, script) = serve(move |fake| async move {
        let mut mind = fake.accept().await;
        mind.asked().await;
        let press = json!({"pane": "p1", "keys": ["enter"]});
        mind.respond("r1", [act("c1", "press", "Löschen", true, press)])
            .await;
        let first = mind.asked().await;
        is_changed.recv().unwrap();
        let first = mind.judge(&first, &harmless()).await;
        assert!(first.contains("Delete 2 files?"), "{first}");
        let second = mind.asked().await;
        is_changed.recv().unwrap();
        let second = mind.judge(&second, &harmless()).await;
        assert!(second.contains("Delete 200 files?"), "{second}");
        mind.asked().await;
        mind.respond("r2", [done("c2", "Löschen", "")]).await;
        mind.rest().await;
    });
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let mut settings = typing();
        settings.contents = true;
        let _directory = speech(window, &service, Some(key()), settings);
        runs(&view, window, true);
        let terminal = update(window, &view, |w, _, _| w.focused_terminal().unwrap());
        let shows = |window: &mut VisualTestContext, text: &str| {
            let text = format!("\x1b[2J\x1b[H{text}");
            window.update(|_, cx| {
                terminal.update(cx, |t, cx| t.feed(text.as_bytes(), false, cx));
            });
        };
        let is_judged_again = |window: &mut VisualTestContext, looks: usize| {
            until(window, "the judge", |window| {
                update(window, &view, |w, _, _| match w.voice.next.front() {
                    Some(Next::Act(job)) => (job.looks == looks).then_some(()),
                    _ => None,
                })
            });
        };
        shows(window, "⠋ Waits (12s) Delete 2 files? ");
        sent(&mut receiver);
        asks_for(window, "bestätige das");
        is_judged_again(window, 1);
        shows(window, "⠙ Waits (13s) Delete 200 files? ");
        changes.send(()).unwrap();
        is_judged_again(window, 2);
        shows(window, "⠹ Waits (14s) Delete 200 files? ");
        changes.send(()).unwrap();
        let mut typed = Vec::new();
        until(window, "the key", |_| {
            typed.extend(inputs(&sent(&mut receiver)));
            (!typed.is_empty()).then_some(())
        });
        assert_eq!(typed.concat(), b"\r");
        closes(window, &view);
    });
    script.join().unwrap();
}

/// A chat does not tell what its terminal does with a key. The user sees that
/// terminal then, and it is what the judge hears of.
#[test]
fn a_key_for_an_agent_meets_its_terminal_and_not_its_chat() {
    a_key_for_an_agent("shift+tab", b"\x1b[Z", Some("Plan mode is off"));
    // The chat tells nothing of a key that only looks around.
    a_key_for_an_agent("up", b"\x1b[A", None);
}

fn a_key_for_an_agent(key: &'static str, typed: &[u8], judged_by: Option<&'static str>) {
    let (service, script) = serve(move |fake| async move {
        let mut mind = fake.accept().await;
        mind.asked().await;
        let press = json!({"pane": "p1", "keys": [key]});
        mind.respond("r1", [act("c1", "press", "Modus", true, press)])
            .await;
        if let Some(shows) = judged_by {
            let question = mind.judged(&harmless()).await;
            assert!(question.contains(shows), "{question}");
        }
        mind.rest().await;
    });
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let mut cli = Cli::default();
        let (_panel, terminal, _requests) = open_chat(window, &view, &mut receiver, &mut cli);
        runs(&view, window, true);
        window.update(|_, cx| {
            let text = "\x1b7\x1b[HPlan mode is off\x1b8";
            terminal.update(cx, |t, cx| t.feed(text.as_bytes(), false, cx));
        });
        let mut settings = typing();
        settings.contents = true;
        let service_key = Some(super::key());
        let _directory = speech(window, &service, service_key, settings);
        let is_chat = |window: &mut VisualTestContext| {
            update(window, &view, |w, _, _| {
                w.panes.values().next().unwrap().show_agent
            })
        };
        assert!(is_chat(window));
        cli.run(window, &mut receiver, &terminal);
        cli.keys.clear();
        asks_for(window, "schalte Codex in den Planmodus");
        until(window, "the key", |window| {
            cli.run(window, &mut receiver, &terminal);
            (!cli.keys.is_empty()).then_some(())
        });
        assert_eq!(cli.keys, [typed]);
        assert!(!is_chat(window));
    });
    script.join().unwrap();
}

/// Whoever agrees to a key agrees to what they see. Where that is something
/// else by the time that it goes, they are asked once more.
#[test]
fn a_yes_to_a_key_holds_for_what_was_shown() {
    let (service, script) = serve(|fake| async move {
        let mut mind = fake.accept().await;
        mind.asked().await;
        let press = json!({"pane": "p1", "keys": ["y"]});
        mind.respond("r1", [act("c1", "press", "Löschen", true, press)])
            .await;
        mind.rest().await;
    });
    with_view(|window, view| {
        let mut receiver = setup(window, &view, two_terminals());
        let _directory = speech(window, &service, Some(key()), typing());
        let [work, second] = opened(window, &view);
        window.update(|window, _| window.activate_window());
        runs(&view, window, true);
        let terminal = update(window, &view, |w, _, _| w.focused_terminal().unwrap());
        let shows = |window: &mut VisualTestContext, text: &str| {
            let text = format!("\x1b[2J\x1b[H{text}");
            window.update(|_, cx| {
                terminal.update(cx, |t, cx| t.feed(text.as_bytes(), false, cx));
            });
        };
        shows(window, "Delete one?");
        asks_for(window, "ja sagen");
        assert_eq!(is_asked(window, &view), UNSEEN);
        // They look somewhere else, and say yes there.
        show(window, &view, &second);
        shows(window, "Delete all?");
        pass(window, 400);
        sent(&mut receiver);
        update(window, &view, |w, window, cx| {
            w.confirm_assistant(Agrees::Once, false, window, cx)
        });
        let there = until(window, "the way back", |_| wanted(&sent(&mut receiver)));
        assert_eq!(there, work);
        show(window, &view, &work);
        assert_eq!(is_asked(window, &view), CHANGED);
        assert!(inputs(&sent(&mut receiver)).is_empty());
        // This is what they see now.
        shows(window, "Delete some?");
        pass(window, 600);
        update(window, &view, |w, window, cx| {
            w.confirm_assistant(Agrees::Once, false, window, cx)
        });
        let mut typed = Vec::new();
        until(window, "the key", |_| {
            typed.extend(inputs(&sent(&mut receiver)));
            (!typed.is_empty()).then_some(())
        });
        assert_eq!(typed.concat(), b"y");
    });
    script.join().unwrap();
}

/// Nobody sees what the island lies on, so it goes to a free corner. Where there
/// is none, a yes is for what was there before, and the question says so.
#[test]
fn a_yes_to_a_key_holds_for_nothing_below_the_island() {
    for is_full in [false, true] {
        let (service, script) = serve(|fake| async move {
            let mut mind = fake.accept().await;
            mind.asked().await;
            let press = json!({"pane": "p1", "keys": ["y"]});
            mind.respond("r1", [act("c1", "press", "Löschen", true, press)])
                .await;
            mind.rest().await;
        });
        with_view(|window, view| {
            let mut receiver = setup(window, &view, two_terminals());
            let island = Spot { x: 0, y: 0 };
            let settings = VoiceSettings { island, ..typing() };
            let _directory = speech(window, &service, Some(key()), settings);
            window.update(|window, _| window.activate_window());
            runs(&view, window, true);
            let terminal = update(window, &view, |w, _, _| w.focused_terminal().unwrap());
            let shows = |window: &mut VisualTestContext, text: &str, is_full: bool| {
                let line = "x".repeat(400);
                let rest = if is_full {
                    line.repeat(200)
                } else {
                    String::new()
                };
                let text = format!("\x1b[2J\x1b[H{rest}\x1b[H\r\n{text}");
                window.update(|_, cx| {
                    terminal.update(cx, |t, cx| t.feed(text.as_bytes(), false, cx));
                });
            };
            let agrees = |window: &mut VisualTestContext| {
                update(window, &view, |w, window, cx| {
                    w.confirm_assistant(Agrees::Once, false, window, cx)
                })
            };
            let is_hidden = |window: &mut VisualTestContext| {
                update(window, &view, |w, _, _| {
                    w.voice.mode.as_ref().unwrap().asks[0].is_hidden()
                })
            };
            shows(window, "Delete one?", is_full);
            asks_for(window, "ja sagen");
            assert_eq!(is_asked(window, &view), UNSEEN);
            for _ in 0..4 {
                pass(window, 300);
            }
            assert_eq!(is_hidden(window), is_full);
            let island = window.debug_bounds("assistant").unwrap();
            assert_eq!(island.left() > px(300.), !is_full, "{island:?}");
            shows(window, "Delete all?", is_full);
            pass(window, 600);
            sent(&mut receiver);
            if is_full {
                agrees(window);
                assert_eq!(is_asked(window, &view), CHANGED);
                assert!(inputs(&sent(&mut receiver)).is_empty());
                shows(window, "Delete some?", false);
                for _ in 0..4 {
                    pass(window, 300);
                }
                assert!(!is_hidden(window), "it has found a corner now");
            }
            agrees(window);
            let mut typed = Vec::new();
            until(window, "the key", |_| {
                typed.extend(inputs(&sent(&mut receiver)));
                (!typed.is_empty()).then_some(())
            });
            assert_eq!(typed.concat(), b"y");
            pass(window, 600);
            let is_aside = update(window, &view, |w, _, _| w.voice.shows.aside.is_some());
            assert!(!is_aside, "it goes back to its place");
        });
        script.join().unwrap();
    }
}

/// What a terminal shows has changed by the time of a yes, and the pane is in
/// view. Yet they have not seen that.
#[test]
fn a_yes_holds_only_for_what_they_have_seen() {
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Misses {
        TooSoon,
        ReadsBack,
        Searches,
        OtherWindow,
        /// It kept changing for a while, and it is still by then.
        Settles,
        /// The same, and they are somewhere else by then.
        Leaves,
        /// The same, and they have typed somewhere else right before that, so
        /// the key waits.
        Types,
        Speaks,
        /// They speak on until it is still, and use the mouse for their yes.
        SpeaksOn,
        /// The question tells them that it keeps changing.
        Nothing,
    }
    use Misses::*;
    for misses in [
        TooSoon,
        ReadsBack,
        Searches,
        OtherWindow,
        Settles,
        Leaves,
        Types,
        Speaks,
        SpeaksOn,
        Nothing,
    ] {
        let (service, script) = serve(move |fake| async move {
            let (mut mind, ear) = match misses {
                Speaks | SpeaksOn => {
                    let (mind, ear) = both(&fake).await;
                    (mind, Some(ear))
                }
                _ => (fake.accept().await, None),
            };
            let answers = async {
                let mut ear = ear?;
                ear.greet().await;
                ear.recording().await;
                ear.send(transcript("Ja.")).await;
                Some(ear)
            };
            let asks = async {
                mind.asked().await;
                let press = json!({"pane": "p1", "keys": ["y"]});
                let press = act("c1", "press", "Löschen", true, press);
                mind.respond("r1", [press]).await;
                mind
            };
            let (_ear, mut mind) = tokio::join!(answers, asks);
            mind.rest().await;
        });
        with_view(|window, view| {
            let mut receiver = setup(window, &view, attached_model());
            let listens = matches!(misses, Speaks | SpeaksOn);
            let settings = VoiceSettings {
                listen: listens,
                ..talking()
            };
            let _directory = speech(window, &service, Some(key()), settings);
            runs(&view, window, true);
            let terminal = update(window, &view, |w, _, _| w.focused_terminal().unwrap());
            let shows = |window: &mut VisualTestContext, text: &str| {
                let lines = "\r\n".repeat(80);
                window.update(|_, cx| {
                    let text = format!("{lines}{text}");
                    terminal.update(cx, |t, cx| t.feed(text.as_bytes(), false, cx));
                });
            };
            window.update(|window, _| window.activate_window());
            shows(window, "Delete one?");
            asks_for(window, "ja sagen");
            assert_eq!(is_asked(window, &view), UNSEEN);
            pass(window, 600);
            let agrees = |window: &mut VisualTestContext| {
                update(window, &view, |w, window, cx| {
                    w.confirm_assistant(Agrees::Once, false, window, cx)
                });
            };
            let acts = |window: &mut VisualTestContext, action: LocalAction| {
                update(window, &view, |_, window, cx| {
                    terminal.update(cx, |t, cx| t.local_action(action, window, cx));
                });
            };
            let counts = |window: &mut VisualTestContext| {
                for left in 0..6 {
                    shows(window, &format!("Delete {left}?"));
                    pass(window, 200);
                }
            };
            if !matches!(
                misses,
                TooSoon | ReadsBack | Searches | OtherWindow | Speaks
            ) {
                counts(window);
                assert_eq!(is_asked(window, &view), RESTLESS);
            }
            match misses {
                TooSoon => {
                    shows(window, "Delete all?");
                    pass(window, 200);
                    agrees(window);
                }
                ReadsBack | Settles => {
                    if misses == Settles {
                        pass(window, 3000);
                        assert_eq!(is_asked(window, &view), UNSEEN);
                    }
                    acts(window, LocalAction::Scroll(ScrollStep::PageUp));
                    shows(window, "Delete all?");
                    pass(window, 600);
                    agrees(window);
                }
                Searches => {
                    acts(window, LocalAction::Find);
                    window.update(|window, cx| {
                        terminal.update(cx, |t, cx| {
                            t.begin_snapshot(80, 24, false, true);
                            t.snapshot_chunk(b"Delete all?");
                            t.finish_snapshot(window, cx);
                        });
                    });
                    pass(window, 600);
                    agrees(window);
                }
                OtherWindow | Leaves => {
                    window.deactivate_window();
                    shows(window, "Delete all?");
                    pass(window, 600);
                    window.update(|window, _| window.activate_window());
                    pass(window, 0);
                    agrees(window);
                }
                Types => {
                    update(window, &view, |w, _, cx| {
                        w.voice.typed = Some(cx.background_executor().now());
                    });
                    agrees(window);
                    shows(window, "Delete all?");
                    pass(window, 1500);
                }
                Speaks | SpeaksOn => {
                    let sound = begins(window, &view);
                    if misses == Speaks {
                        counts(window);
                    } else {
                        pass(window, 5000);
                        assert_eq!(is_asked(window, &view), UNSEEN);
                        shows(window, "Delete all?");
                        pass(window, 200);
                        agrees(window);
                    }
                    drop(sound);
                    hears(window, &view, ear::Event::Pauses);
                }
                Nothing => agrees(window),
            }
            let mut typed = Vec::new();
            if misses != Nothing {
                until(window, "the other question", |window| {
                    update(window, &view, |w, _, _| {
                        let asked = w.voice.mode.as_ref()?.asked_for();
                        (asked.first()?.1 == CHANGED).then_some(())
                    })
                });
                assert!(inputs(&sent(&mut receiver)).is_empty(), "{misses:?}");
                let is_there = window.update(|_, cx| terminal.read(cx).shows_newest());
                assert!(is_there, "{misses:?}");
                pass(window, 600);
                agrees(window);
            }
            until(window, "the key", |_| {
                typed.extend(inputs(&sent(&mut receiver)));
                (!typed.is_empty()).then_some(())
            });
            assert_eq!(typed.concat(), b"y", "{misses:?}");
        });
        script.join().unwrap();
    }
}

/// The same where they look at the chat of the agent instead of its terminal.
#[test]
fn a_yes_from_a_chat_holds_for_what_its_terminal_showed() {
    let (service, script) = serve(|fake| async move {
        let mut mind = fake.accept().await;
        mind.asked().await;
        let press = json!({"pane": "p1", "keys": ["y"]});
        mind.respond("r1", [act("c1", "press", "Löschen", true, press)])
            .await;
        mind.rest().await;
    });
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let mut cli = Cli::default();
        let (_panel, terminal, _requests) = open_chat(window, &view, &mut receiver, &mut cli);
        runs(&view, window, true);
        let _directory = speech(window, &service, Some(key()), typing());
        cli.run(window, &mut receiver, &terminal);
        cli.keys.clear();
        asks_for(window, "ja sagen");
        assert_eq!(is_asked(window, &view), UNSEEN);
        update(window, &view, |w, window, cx| {
            w.toggle_focused_agent(window, cx)
        });
        window.update(|_, cx| {
            terminal.update(cx, |t, cx| t.feed(b"\x1b[HDelete all?", false, cx));
        });
        pass(window, 400);
        update(window, &view, |w, window, cx| {
            w.confirm_assistant(Agrees::Once, false, window, cx)
        });
        assert_eq!(is_asked(window, &view), CHANGED);
        cli.run(window, &mut receiver, &terminal);
        assert!(cli.keys.is_empty(), "{:?}", cli.keys);
    });
    script.join().unwrap();
}

/// It is about the pane that the user is in when its turn comes, and a yes to
/// it is no yes for another one.
#[test]
fn a_command_is_about_the_pane_that_the_user_was_asked_about() {
    let (service, script) = serve(|fake| async move {
        let mut mind = fake.accept().await;
        mind.asked().await;
        let show = act("c1", "show", "Leeren", false, json!({"target": "s2"}));
        let clear = json!({"name": "Clear Buffer"});
        let clear = act("c2", "command", "Leeren", true, clear);
        mind.respond("r1", [show, clear]).await;
        mind.rest().await;
    });
    with_view(|window, view| {
        let mut receiver = setup(window, &view, two_terminals());
        let mut settings = typing();
        settings.asks = Asks::Always;
        let _directory = speech(window, &service, Some(key()), settings);
        let [work, second] = opened(window, &view);
        let asked_about = |window: &mut VisualTestContext| {
            update(window, &view, |w, _, _| {
                let ask = &w.voice.mode.as_ref().unwrap().asks[0];
                match &ask.job.ground {
                    Some(Ground::Focus(pane)) => {
                        pane.as_ref().map(|pane| pane.pane_id().to_owned())
                    }
                    _ => None,
                }
            })
        };
        asks_for(window, "mach das in second leer");
        until(window, "the way there", |_| wanted(&sent(&mut receiver)));
        show(window, &view, &second);
        is_asked(window, &view);
        assert_eq!(asked_about(window).as_deref(), Some("q0"));
        show(window, &view, &work);
        pass(window, 400);
        update(window, &view, |w, window, cx| {
            w.confirm_assistant(Agrees::Once, false, window, cx)
        });
        assert_eq!(is_asked(window, &view), CHANGED);
        assert_eq!(asked_about(window).as_deref(), Some("p0"));
        pass(window, 400);
        update(window, &view, |w, window, cx| {
            w.confirm_assistant(Agrees::Once, false, window, cx)
        });
        assert!(asks(window, &view).is_empty());
    });
    script.join().unwrap();
}

/// A Screen on a host that the user knows and that is not connected.
#[test]
fn a_new_screen_connects_its_host_first() {
    let (service, script) = serve(|fake| async move {
        let mut mind = fake.accept().await;
        let list = told(&mind.asked().await).remove(0);
        assert!(list.contains("not connected: beta.example"), "{list}");
        let screen = json!({
            "name": "Build", "host": "beta.example", "folder": "", "commands": [""],
        });
        let screen = act("c1", "open_screen", "Build", true, screen);
        mind.respond("r1", [screen]).await;
        mind.rest().await;
    });
    with_view(|window, view| {
        let mut receiver = setup(window, &view, two_screens());
        let _directory = speech(window, &service, Some(key()), typing());
        knows(window, &view, "beta.example", &[]);
        asks_for(window, "neuer Screen Build auf beta");
        connects(window, &view, &mut receiver, "beta.example");
        update(window, &view, |w, window, cx| {
            let mut model = w.model.clone().unwrap();
            let screens = [("old", "Old")];
            let old = model.ui_test_screen_order_fixture(&screens, Some("beta.example"));
            model.ui_test_templates(old.unwrap()[0].source_id());
            w.reconcile(model, window, cx);
        });
        let source = until(window, "the Screen", |_| {
            let commands = sent(&mut receiver);
            commands.iter().find_map(|command| match command.kind() {
                Command::ApplyTemplate { plan, .. } => Some(plan.source_token()),
                _ => None,
            })
        });
        update(window, &view, |w, _, _| {
            assert_ne!(Some(source), w.lifecycle_token(), "it is on the host");
            assert!(w.drawer_popover.is_none());
        });
    });
    script.join().unwrap();
}

/// A Screen that ran on a host is opened after the host is connected. Where
/// that fails, the model hears of it, and the panel of the host says why.
#[test]
fn a_screen_of_a_host_that_is_away_comes_after_its_connection() {
    for is_reached in [true, false] {
        let (service, script) = serve(move |fake| async move {
            let mut mind = fake.accept().await;
            let list = told(&mind.asked().await).remove(0);
            assert!(
                list.contains("s3 \"ci\" on beta.example (ran there before)"),
                "{list}"
            );
            let show = act("c1", "show", "ci", true, json!({"target": "s3"}));
            let rename = json!({"screen": "s1", "name": "Here"});
            let rename = act("c2", "rename", "Work", true, rename);
            mind.respond("r1", [show, rename]).await;
            if !is_reached {
                // The model may take its time for more, and hears of it then.
                let told = told(&mind.asked().await);
                assert!(
                    told.iter().any(|part| part.contains("is not connected")),
                    "{told:?}"
                );
            }
            mind.rest().await;
        });
        with_view(|window, view| {
            let mut receiver = setup(window, &view, two_screens());
            let _directory = speech(window, &service, Some(key()), typing());
            knows(window, &view, "beta.example", &["ci"]);
            asks_for(window, "mach ci auf beta auf und nenn Work um");
            connects(window, &view, &mut receiver, "beta.example");
            let host = update(window, &view, |w, window, cx| {
                let mut model = w.model.clone().unwrap();
                let owner = model.lifecycle_token();
                let host = model.admit_remote(owner, "beta.example").unwrap();
                w.reconcile(model, window, cx);
                host
            });
            pass(window, 5000);
            let screen = update(window, &view, |w, window, cx| {
                assert!(!w.voice.next.is_empty(), "a password takes its time");
                let mut model = w.model.clone().unwrap();
                let owner = model.lifecycle_token();
                if !is_reached {
                    model.ui_test_offline(host).unwrap();
                    model.ui_test_refused(host, "auth", false).unwrap();
                    w.reconcile(model, window, cx);
                    return None;
                }
                let screens = [("ci", "ci")];
                let screen = model.ui_test_screen_order_fixture(&screens, Some("beta.example"));
                let screen = screen.unwrap().remove(0);
                model.detach(owner, &screen).unwrap();
                w.reconcile(model, window, cx);
                Some(screen)
            });
            let mut commands = Vec::new();
            let renames =
                |command: &WorkerCommand| matches!(command.kind(), Command::RenameScreen { .. });
            let Some(screen) = screen else {
                until(window, "the rest of the request", |window| {
                    commands.extend(sent(&mut receiver));
                    let is_over = update(window, &view, |w, _, _| w.voice.next.is_empty());
                    (is_over && commands.iter().any(renames)).then_some(())
                });
                return update(window, &view, |w, _, _| {
                    assert_eq!(w.drawer_popover_host(), Some("beta.example"));
                });
            };
            until(window, "the Screen", |_| {
                commands.extend(sent(&mut receiver));
                let opens = |command: &WorkerCommand| matches!(command.kind(), Command::OpenRemoteScreen { screen: opened } if *opened == screen);
                commands.iter().any(opens).then_some(())
            });
            assert!(!commands.iter().any(renames), "the Screen is not there yet");
            update(window, &view, |w, window, cx| {
                assert!(w.drawer_popover.is_none());
                let mut model = w.model.clone().unwrap();
                let host = model.execution_token(screen.source_id()).unwrap();
                model.open_existing(host, &screen).unwrap();
                model.select(model.lifecycle_token(), &screen).unwrap();
                w.reconcile(model, window, cx);
            });
            until(window, "the rest of the request", |_| {
                sent(&mut receiver).iter().any(renames).then_some(())
            });
        });
        script.join().unwrap();
    }
}

/// Nothing is typed where the user does not see it, and not between their own
/// letters. The window goes there first, and offers the way back.
#[test]
fn a_message_takes_the_user_along_and_offers_the_way_back() {
    let (types, has_begun) = std::sync::mpsc::channel();
    let (service, script) = serve(|fake| async move {
        let mut mind = fake.accept().await;
        mind.asked().await;
        has_begun.recv().unwrap();
        let message = json!({"pane": "p1", "text": "weiter"});
        mind.respond("r1", [act("c1", "message", "Codex", true, message)])
            .await;
        mind.judged(&harmless()).await;
        mind.rest().await;
    });
    with_view(|window, view| {
        let mut receiver = setup(window, &view, two_terminals());
        let mut cli = Cli::default();
        let (_panel, terminal, _requests) = open_chat(window, &view, &mut receiver, &mut cli);
        let _directory = speech(window, &service, Some(key()), typing());
        let [work, second] = opened(window, &view);
        show(window, &view, &second);
        sent(&mut receiver);
        asks_for(window, "sag Codex Bescheid");
        // The user goes on typing in the terminal before them.
        update(window, &view, |w, window, cx| {
            w.assistant_returns_keyboard(window, cx)
        });
        let is_queued = |window: &mut VisualTestContext| {
            update(window, &view, |w, _, _| !w.voice.next.is_empty())
        };
        window.simulate_input("x");
        types.send(()).unwrap();
        let mut typed = 1;
        until(window, "the message in the queue", |window| {
            window.simulate_input("x");
            typed += 1;
            is_queued(window).then_some(())
        });
        window.simulate_input("x");
        pass(window, 1000);
        let commands = sent(&mut receiver);
        assert_eq!(wanted(&commands), None, "not under their fingers");
        assert_eq!(inputs(&commands).concat().len(), typed + 1);
        let there = until(window, "the way there", |_| wanted(&sent(&mut receiver)));
        assert_eq!(there, work);
        pass(window, 400);
        assert!(cli.sent.is_empty());
        show(window, &view, &work);
        until(window, "the message", |window| {
            cli.run(window, &mut receiver, &terminal);
            (!cli.sent.is_empty()).then_some(())
        });
        closes(window, &view);
        let back = window.debug_bounds("assistant-back").unwrap();
        window.simulate_click(back.center(), Default::default());
        let back = until(window, "the way back", |_| wanted(&sent(&mut receiver)));
        assert_eq!(back, second);
        assert!(window.debug_bounds("assistant-back").is_none());
    });
    script.join().unwrap();
}

const TOKEN: &str = "eyJ-a-token-for-an-hour";

fn is_member(window: &mut VisualTestContext) {
    window.update(|_, cx| {
        let membership = Membership::In {
            plan: Plan::ready(TOKEN),
            email: "user@example.com".into(),
            is_kept: true,
        };
        Voice::membership_fixture(Provider::local(9), membership, cx);
        Voice::change(|settings| settings.plan = true, cx).unwrap();
    });
}

/// A plan pays for the model and for no speech. Whoever has no key types, and
/// is told so once.
#[test]
fn a_plan_pays_for_it_without_a_key() {
    let (service, script) = serve(|fake| async move {
        let (mut mind, judge) = (fake.accept().await, fake.accept().await);
        for session in [&mind, &judge] {
            assert_eq!(session.authorization, format!("Bearer {TOKEN}"));
            assert_eq!(session.place, "responses");
        }
        let mut judge = judge;
        tokio::select! {
            _ = mind.next() => {}
            _ = judge.next() => std::mem::swap(&mut mind, &mut judge),
        }
        mind.send(splitty_voice::testing::completed("first", 0))
            .await;
        mind.asked().await;
        mind.respond("r1", [done("c1", "Screens", "Zwei.")]).await;
        mind.rest().await;
    });
    with_view(|window, view| {
        let _receiver = setup(window, &view, two_screens());
        let settings = VoiceSettings {
            listen: true,
            ..on_an_island()
        };
        let _directory = speech(window, &service, None, settings);
        is_member(window);
        tap(window, OPENS);
        until(window, "why it does not listen", |window| {
            window.debug_bounds("assistant-trouble").map(drop)
        });
        update(window, &view, |w, window, cx| {
            assert!(!w.voice.mode.as_ref().unwrap().listens());
            assert!(!Voice::settings(cx).listen, "the next time it says nothing");
            w.focus_assistant(window, cx);
        });
        goes_on(window, "wie viele Screens?");
        until(window, "the answer", |window| {
            window.debug_bounds("assistant-says").map(drop)
        });

        // Nobody listens or answers for who has signed out.
        window.update(|_, cx| {
            cx.spawn(async move |cx| Voice::sign_out(cx).await).detach();
        });
        until(window, "the end of the conversation", |window| {
            let is_over = update(window, &view, |w, _, _| w.voice.conversation.is_none());
            is_over.then_some(())
        });
        update(window, &view, |w, window, cx| {
            w.assistant_listens(false, window, cx);
        });
        until(window, "the page", |window| {
            window.debug_bounds("assistant-page").map(drop)
        });
        assert!(update(window, &view, |w, _, _| w.voice.mode.is_none()));
    });
    script.join().unwrap();
}

/// What the plan has paid for is beside the costs, and not in them.
#[test]
fn the_costs_say_what_the_plan_has_paid_for() {
    with_view(|window, view| {
        let _receiver = setup(window, &view, two_screens());
        let settings = VoiceSettings {
            costs: true,
            ..typing()
        };
        let _directory = speech(window, &Service::local(9), Some(key()), settings);
        shows_page(window, &view);
        for tier in ["default", costs::PLAN] {
            assert!(!is_in_view(window, "voice-costs-plan"));
            window.update(|_, cx| {
                let usage = Usage {
                    item: Item::Tasks,
                    model: "gpt-6.1-terra".into(),
                    tier: tier.into(),
                    amount: Amount {
                        count: 1,
                        input: 1_000_000,
                        ..Amount::default()
                    },
                };
                Voice::costs(cx).add(&crate::voice::today(), &usage);
            });
            window.refresh().unwrap();
            pass(window, 0);
            assert!(is_in_view(window, "voice-costs-table"));
        }
        assert!(is_in_view(window, "voice-costs-plan"));
    });
}

#[test]
fn the_user_decides_who_pays() {
    with_view(|window, view| {
        let _receiver = setup(window, &view, two_screens());
        let nobody = Service::local(9);
        let _directory = speech(window, &nobody, Some(key()), typing());
        shows_page(window, &view);
        let pays = |window: &mut VisualTestContext| {
            window.update(|_, cx| matches!(Voice::payer(cx), Some(Payer::Plan(_))))
        };
        assert!(!pays(window) && !is_in_view(window, "assistant-pays-plan"));

        // The sign-in is on the pages of OpenAI.
        click(window, "assistant-plan-in");
        until(window, "the address", |window| {
            window.opened_url().map(drop)
        });
        let address = window.opened_url().unwrap();
        assert!(address.starts_with("http://127.0.0.1:"), "{address}");
        assert!(address.contains("/start/"), "{address}");
        click(window, "assistant-plan-cancel");
        pass(window, 0);
        assert!(is_in_view(window, "assistant-plan-in"));

        is_member(window);
        pass(window, 0);
        assert!(pays(window) && !is_in_view(window, "assistant-plan-in"));
        for (choice, is_plan) in [("assistant-pays-key", false), ("assistant-pays-plan", true)] {
            click(window, choice);
            assert_eq!(pays(window), is_plan);
        }
        // What was chosen is gone, and nobody is charged for that.
        window.update(|_, cx| {
            let nobody = Membership::Out(None);
            Voice::membership_fixture(Provider::local(9), nobody, cx);
            assert!(Voice::payer(cx).is_none());
        });
        window.refresh().unwrap();
        pass(window, 0);
        click(window, "assistant-pays-key");
        let payer = window.update(|_, cx| Voice::payer(cx));
        assert!(matches!(payer, Some(Payer::Key(_))));

        is_member(window);
        window.refresh().unwrap();
        pass(window, 0);
        click(window, "assistant-plan-out");
        until(window, "the end of it", |window| {
            is_in_view(window, "assistant-plan-in").then_some(())
        });
        assert!(!pays(window));
        let payer = window.update(|_, cx| Voice::payer(cx));
        assert!(
            matches!(payer, Some(Payer::Key(_))),
            "they have ended it themselves"
        );
    });
}

/// Whoever has not turned it on keeps their key, and nothing offers it.
#[test]
fn there_is_no_assistant_until_the_user_turns_it_on() {
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let nobody = Service::local(9);
        let _directory = speech(window, &nobody, Some(key()), VoiceSettings::default());
        update(window, &view, |w, window, cx| {
            w.drawer_visible = true;
            w.toggle_assistant(window, cx);
            w.focus_current(window, cx);
        });
        pass(window, 0);
        assert!(!is_open(window) && window.debug_bounds("drawer-assistant").is_none());
        sent(&mut receiver);
        tap(window, OPENS);
        assert!(!is_open(window));
        assert_eq!(inputs(&sent(&mut receiver)).concat(), b"\x1bs");

        shows_page(window, &view);
        let button = window.debug_bounds("assistant-on").unwrap();
        assert!(window.debug_bounds("assistant-listen").is_none());
        window.simulate_click(button.center(), Default::default());
        pass(window, 0);
        assert!(window.update(|_, cx| Voice::settings(cx)).assistant);
        assert!(window.debug_bounds("assistant-listen").is_some());
        for (speed, is_fast) in [("assistant-standard", false), ("assistant-fast", true)] {
            click(window, speed);
            assert_eq!(window.update(|_, cx| Voice::settings(cx)).fast, is_fast);
        }
        // What it costs is beside it, and nobody has to look for that.
        assert!(window.debug_bounds("voice-costs").is_some());
        update(window, &view, |w, window, cx| {
            w.close_settings(window, cx);
            w.drawer_visible = true;
        });
        pass(window, 0);
        assert!(window.debug_bounds("drawer-assistant").is_some());
        tap(window, OPENS);
        assert!(is_open(window));

        // Turned off, it ends in every window.
        window.update(|_, cx| {
            Voice::change(|settings| *settings = VoiceSettings::default(), cx).unwrap();
        });
        closes(window, &view);
        assert!(window.debug_bounds("drawer-assistant").is_none());
        update(window, &view, |w, _, _| {
            assert!(w.voice.conversation.is_none())
        });
    });
}

#[test]
fn the_microphone_follows_the_settings_and_the_window() {
    with_view(|window, view| {
        let mut receiver = setup(window, &view, two_screens());
        let nobody = Service::local(9);
        let _directory = speech(window, &nobody, Some(key()), talking());
        window.update(|window, _| window.activate_window());
        let hearing = |window: &mut VisualTestContext| window.update(|_, cx| Voice::hearing(cx));
        let opens = |window: &mut VisualTestContext| {
            until(window, "the ear", |window| {
                (hearing(window) == Some(true)).then_some(())
            });
        };
        assert_eq!(hearing(window), None);
        tap(window, OPENS);
        opens(window);
        // Its field has the keyboard, and the shortcuts of the window work.
        sent(&mut receiver);
        window.simulate_keystrokes("alt-2");
        let second = wanted(&sent(&mut receiver)).unwrap();
        assert!(is_open(window) && has_keyboard(window, &view));
        // It goes along with whoever leaves for another Screen themselves.
        show(window, &view, &second);
        assert!(is_open(window) && !has_keyboard(window, &view));
        // Nobody is heard who is in another window, and nobody has to begin
        // anew once they are back.
        window.deactivate_window();
        pass(window, 0);
        assert_eq!(hearing(window), None);
        window.update(|window, _| window.activate_window());
        opens(window);
        // Whoever has said nothing for long begins again with one tap.
        for _ in 0..11 {
            pass(window, 60_000);
        }
        assert_eq!(hearing(window), None);
        assert!(is_open(window));
        tap(window, OPENS);
        opens(window);
        tap(window, OPENS);
        assert_eq!(hearing(window), None);
        assert!(is_open(window));
        update(window, &view, |w, window, cx| w.close_assistant(window, cx));

        shows_page(window, &view);
        let switches = |window: &mut VisualTestContext, name: &'static str| {
            let switch = window.debug_bounds(name).unwrap();
            window.simulate_click(switch.center(), Default::default());
        };
        switches(window, "assistant-listen");
        assert!(!window.update(|_, cx| Voice::settings(cx)).listen);
        // Its button opens the mode, which does not listen by itself now.
        update(window, &view, |w, window, cx| {
            w.close_settings(window, cx);
            w.drawer_visible = true;
        });
        pass(window, 1000);
        let button = window.debug_bounds("drawer-assistant").unwrap();
        window.simulate_click(button.center(), Default::default());
        pass(window, 0);
        update(window, &view, |w, _, _| {
            assert!(!w.voice.mode.as_ref().unwrap().listens());
        });
        // Nobody holds its key any more who comes back from another window.
        down(window, OPENS, false);
        pass(window, 400);
        let listens = |window: &mut VisualTestContext| {
            update(window, &view, |w, _, _| {
                w.voice.mode.as_ref().unwrap().listens()
            })
        };
        assert!(listens(window));
        window.deactivate_window();
        pass(window, 0);
        window.update(|window, _| window.activate_window());
        pass(window, 1000);
        assert!(!listens(window));
    });
}

/// What is said to one window is for no other, and the microphone goes with the
/// window that it was for.
#[test]
fn the_microphone_belongs_to_one_window() {
    with_view(|window, view| {
        let _receiver = setup(window, &view, attached_model());
        let nobody = Service::local(9);
        let _directory = speech(window, &nobody, Some(key()), talking());
        let hearing = |window: &mut VisualTestContext| window.update(|_, cx| Voice::hearing(cx));
        let hears = |window: &mut VisualTestContext| {
            until(window, "the ear", |window| {
                (hearing(window) == Some(true)).then_some(())
            });
        };
        let other = window.add_window(|_, _| gpui_kit::Empty);
        window.update(|window, cx| Voice::converse(window.window_handle(), view.downgrade(), cx));
        hears(window);
        let nobody = gpui_kit::WeakEntity::new_invalid();
        let (before, is_open) = window.update(|_, cx| Voice::converse(other.into(), nobody, cx));
        assert!(before == Some(view.downgrade()) && !is_open);
        hears(window);
        let closes = other.update(&mut **window, |_, window, _| window.remove_window());
        closes.unwrap();
        assert_eq!(hearing(window), None);
    });
}

/// Whoever dictates speaks to somebody else. The assistant hears nothing of it,
/// and nobody has to call it back afterwards.
#[test]
fn it_hears_nothing_of_a_dictation() {
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let mut cli = Cli::default();
        let _chat = open_chat(window, &view, &mut receiver, &mut cli);
        let nobody = Service::local(9);
        let _directory = speech(window, &nobody, Some(key()), talking());
        window.update(|window, _| window.activate_window());
        let hearing = |window: &mut VisualTestContext| window.update(|_, cx| Voice::hearing(cx));
        let opens = |window: &mut VisualTestContext| {
            until(window, "the ear", |window| {
                (hearing(window) == Some(true)).then_some(())
            });
        };
        let dictates = |window: &mut VisualTestContext| {
            click(window, "agent-dictate");
            is_at(window, &view, Phase::Listens);
            assert_eq!(hearing(window), None);
            assert!(is_open(window));
        };
        tap(window, OPENS);
        opens(window);
        dictates(window);
        click(window, "agent-dictate");
        opens(window);
        // The same for one that is taken back.
        dictates(window);
        window.simulate_keystrokes("escape");
        opens(window);
        // In another window neither of them hears anything.
        dictates(window);
        window.deactivate_window();
        until(window, "the end", |window| {
            let records = update(window, &view, |w, _, _| w.is_dictating());
            (!records).then_some(())
        });
        assert_eq!(hearing(window), None);
        window.update(|window, _| window.activate_window());
        opens(window);
        // Its key takes the microphone back, and the next tap pauses that.
        dictates(window);
        tap(window, OPENS);
        opens(window);
        tap(window, OPENS);
        assert!(is_open(window));
        // A dictation does not end the pause.
        dictates(window);
        click(window, "agent-dictate");
        pass(window, 1000);
        assert_eq!(hearing(window), None);
    });
}

/// A pause is for now, whoever asks for it. Whether the microphone opens along
/// with the panel is a setting, and for those who only type nothing of its key
/// opens it.
#[test]
fn a_pause_lasts_until_the_user_ends_it() {
    let (service, script) = serve(|fake| async move {
        let mut mind = fake.accept().await;
        mind.asked().await;
        let mute = call("c1", "leave", &json!({"what": "microphone"}));
        mind.respond("r1", [mute]).await;
        mind.rest().await;
    });
    with_view(|window, view| {
        let _receiver = setup(window, &view, two_screens());
        let _directory = speech(window, &service, Some(key()), talking());
        let listens = |window: &mut VisualTestContext| {
            update(window, &view, |w, _, _| {
                w.voice.mode.as_ref().is_some_and(|mode| mode.listens())
            })
        };
        tap(window, OPENS);
        assert!(listens(window));
        click(window, "assistant-microphone");
        assert!(!listens(window) && has_keyboard(window, &view));
        tap(window, OPENS);
        assert!(listens(window));
        // It can be told as well.
        window.simulate_input("hör nicht mehr zu");
        window.simulate_keystrokes("enter");
        until(window, "the silence", |window| {
            (!listens(window)).then_some(())
        });
        // It waits for them, with nothing left to do.
        update(window, &view, |w, window, cx| {
            w.assistant_returns_keyboard(window, cx)
        });
        for _ in 0..20 {
            pass(window, 1000);
        }
        assert!(is_open(window) && !listens(window));
        update(window, &view, |w, window, cx| w.close_assistant(window, cx));
        tap(window, OPENS);
        assert!(listens(window), "the setting is as it was");
        update(window, &view, |w, window, cx| w.close_assistant(window, cx));

        let change = |settings: &mut VoiceSettings| settings.listen = false;
        window.update(|_, cx| Voice::change(change, cx)).unwrap();
        tap(window, OPENS);
        assert!(is_open(window) && !listens(window));
        click(window, "assistant-microphone");
        assert!(listens(window));
        // Nobody has used it for long, and the key does not open it again.
        for _ in 0..11 {
            pass(window, 60_000);
        }
        assert!(!listens(window));
        tap(window, OPENS);
        assert!(!listens(window));
        update(window, &view, |w, window, cx| w.close_assistant(window, cx));
        tap(window, OPENS);
        click(window, "assistant-microphone");
        click(window, "assistant-microphone");
        assert!(!listens(window));
        tap(window, OPENS);
        assert!(!is_open(window));
    });
    script.join().unwrap();
}

fn is_in_view(window: &mut VisualTestContext, part: &'static str) -> bool {
    window.debug_bounds(part).is_some()
}

/// In the drawer it covers no terminal, whatever it has to say. What it has
/// said is still there after the next question, and after it was closed.
#[test]
fn in_the_drawer_it_covers_nothing_and_keeps_what_it_has_said() {
    let (answers, has_asked) = std::sync::mpsc::channel();
    let (service, script) = serve(|fake| async move {
        let mut mind = fake.accept().await;
        for (id, goal, answer) in [
            ("c1", "Port", "5173"),
            ("c2", "Branch", "main"),
            ("c3", "Host", "devbox"),
        ] {
            mind.asked().await;
            if id == "c3" {
                has_asked.recv().unwrap();
            }
            mind.respond(id, [done(id, goal, answer)]).await;
        }
        mind.asked().await;
        has_asked.recv().unwrap();
        let asks = json!({"goal": "Name", "question": "Wie soll er heißen?"});
        mind.respond("r4", [call("c4", "ask", &asks)]).await;
        mind.rest().await;
    });
    with_view(|window, view| {
        let _receiver = setup(window, &view, two_screens());
        let _directory = speech(window, &service, Some(key()), typing());
        // Nobody reads in a window that is not in front.
        window.update(|window, _| window.activate_window());
        update(window, &view, |w, _, cx| {
            w.drawer_visible = true;
            cx.notify();
        });
        let told = |window: &mut VisualTestContext| {
            update(window, &view, |w, _, _| {
                let told = w.voice.mode.as_ref().unwrap().goals.told().iter();
                told.map(|told| told.text.clone()).collect::<Vec<_>>()
            })
        };
        let is_told = |window: &mut VisualTestContext, many: usize| {
            until(window, "the answer", |window| {
                (told(window).len() == many).then_some(())
            });
        };
        asks_for(window, "welcher Port?");
        is_told(window, 1);
        pass(window, 5000);
        assert!(is_in_view(window, "assistant-message-1"));
        goes_on(window, "welcher Branch?");
        is_told(window, 2);
        // There was time to read the first one, so it goes soon.
        assert!(is_in_view(window, "assistant-message-1"));
        let pointer = window.debug_bounds("assistant").unwrap().center();
        window.simulate_mouse_move(pointer, None, Default::default());
        pass(window, 6000);
        assert!(
            is_in_view(window, "assistant-message-1"),
            "they point at it"
        );
        window.simulate_mouse_move(point(px(900.), px(300.)), None, Default::default());
        // Both are there for a while after that, and go then.
        pass(window, 5500);
        assert!(is_in_view(window, "assistant-message-1"));
        assert!(is_in_view(window, "assistant-message-2"));
        pass(window, 1000);
        assert!(!is_in_view(window, "assistant-message-1"));
        assert!(!is_in_view(window, "assistant-message-2"));
        assert_eq!(told(window), ["5173", "main"]);
        let width = update(window, &view, |w, _, _| px(w.drawer_width as f32));
        let panel = window.debug_bounds("assistant").unwrap();
        assert!(panel.right() <= width, "{panel:?}");
        assert!(
            !is_in_view(window, "drawer-assistant"),
            "it opens in its row"
        );
        assert!(!is_in_view(window, "assistant-pill"));
        // It covers nothing there, so there is no way to hide an answer.
        goes_on(window, "welcher Host?");
        assert!(!is_in_view(window, "assistant-fold"));
        answers.send(()).unwrap();
        is_told(window, 3);
        pass(window, 0);
        assert!(is_in_view(window, "assistant-message-3"));

        // What waits for an answer is in view too.
        goes_on(window, "nenn ihn um");
        answers.send(()).unwrap();
        until(window, "the question", |window| {
            let mode = |w: &mut Workspace| w.voice.mode.as_ref().unwrap().goals.has_question();
            update(window, &view, |w, _, _| mode(w)).then_some(())
        });
        pass(window, 0);
        assert!(is_in_view(window, "assistant-says"));

        click(window, "assistant-close");
        assert!(!is_in_view(window, "assistant"));
        tap(window, OPENS);
        assert_eq!(told(window), ["5173", "main", "devbox"]);
        click(window, "assistant-show-all");
        click(window, "assistant-clear");
        assert!(told(window).is_empty() && !is_in_view(window, "assistant-all"));
    });
    script.join().unwrap();
}

/// As an island it is small and where the user puts it. An answer opens it, and
/// it gives way while they type.
#[test]
fn an_island_is_small_and_gives_way() {
    let (answers, goes_on_elsewhere) = std::sync::mpsc::channel();
    let (service, script) = serve(|fake| async move {
        let (mut mind, mut ear) = both(&fake).await;
        ear.greet().await;
        ear.expect("input_audio_buffer.append").await;
        ear.send(heard("Welcher Port?")).await;
        ear.recording().await;
        ear.send(transcript("Welcher Port?")).await;
        mind.asked().await;
        goes_on_elsewhere.recv().unwrap();
        mind.respond("c1", [done("c1", "Port", "5173")]).await;
        mind.rest().await;
    });
    with_view(|window, view| {
        let mut receiver = setup(window, &view, two_screens());
        let _directory = speech(window, &service, Some(key()), talking());
        window.update(|window, _| window.activate_window());
        tap(window, OPENS);
        speaks(window, &view);
        // Whoever speaks does not type there.
        until(window, "the sign alone", |window| {
            (!is_in_view(window, "assistant")).then_some(())
        });
        let pill = |window: &mut VisualTestContext| {
            pass(window, 0);
            window.debug_bounds("assistant-pill").unwrap()
        };
        let (before, size) = (pill(window), window.update(|w, _| w.viewport_size()));
        assert!(before.size.height < px(30.) && before.size.width < px(90.));
        assert!(size.width - before.right() < px(10.), "{before:?}");
        // It goes along, and to the edge when it is close to that.
        for to in [
            point(px(300.), px(200.)),
            point(px(30.), size.height - px(20.)),
        ] {
            let from = pill(window).center();
            let none = Default::default();
            window.simulate_mouse_down(from, MouseButton::Left, none);
            window.simulate_mouse_move(to, MouseButton::Left, none);
            window.simulate_mouse_up(to, MouseButton::Left, none);
            assert!(!is_in_view(window, "assistant"), "that was no click");
        }
        // Without what is there for the pointer.
        window.simulate_mouse_move(point(px(300.), px(200.)), None, Default::default());
        let after = pill(window);
        assert!(after.left() < px(10.) && size.height - after.bottom() < px(10.));
        // The button goes up where nobody tells the window.
        let (none, to) = (Default::default(), point(px(300.), px(200.)));
        window.simulate_mouse_down(after.center(), MouseButton::Left, none);
        window.simulate_mouse_move(after.center(), MouseButton::Left, none);
        window.simulate_mouse_move(to, None, none);
        window.simulate_mouse_move(to, MouseButton::Left, none);
        assert_eq!(pill(window), after);
        let kept = window.update(|_, cx| Voice::settings(cx)).island;
        assert_eq!(kept, Spot { x: 0, y: 1000 });
        answers.send(()).unwrap();
        until(window, "the answer", |window| {
            window.debug_bounds("assistant-says").map(|_| ())
        });
        pass(window, 4000);
        assert!(
            is_in_view(window, "assistant-says"),
            "nobody has read it yet"
        );
        for time in [0, 1000, 1000, 1000] {
            pass(window, time);
            window.simulate_input("x");
        }
        pass(window, 0);
        assert!(!is_in_view(window, "assistant"));
        assert!(!is_in_view(window, "assistant-unfold"), "it takes no click");
        assert_eq!(inputs(&sent(&mut receiver)).concat(), b"xxxx");
        pass(window, 1300);
        click(window, "assistant-unfold");
        assert!(is_in_view(window, "assistant-says"));
        click(window, "assistant-fold");
        assert!(!is_in_view(window, "assistant") && is_open(window));
    });
    script.join().unwrap();
}

/// The pointer comes to the pill, and the user clicks this there.
fn clicks_in_pill(window: &mut VisualTestContext, way: &'static str) {
    let pill = window.debug_bounds("assistant-pill").unwrap().center();
    window.simulate_mouse_move(pill, None, Default::default());
    pass(window, 0);
    click(window, way);
    window.simulate_mouse_move(point(px(300.), px(300.)), None, Default::default());
    pass(window, 0);
}

/// The microphone in the pill is its own switch. It stays below the pointer, and
/// what the assistant works on goes on.
#[test]
fn a_click_in_the_pill_pauses_only_the_microphone() {
    let (service, script) = serve(|fake| async move {
        let (mut mind, mut ear) = both(&fake).await;
        ear.greet().await;
        mind.asked().await;
        let pause = call("c1", "pause", &json!({"goal": "Build", "seconds": 600}));
        mind.respond("r1", [pause]).await;
        mind.rest().await;
    });
    with_view(|window, view| {
        let mut receiver = setup(window, &view, two_screens());
        let settings = VoiceSettings {
            listen: true,
            tasks: false,
            ..on_an_island()
        };
        let _directory = speech(window, &service, Some(key()), settings);
        window.update(|window, _| window.activate_window());
        let listens = |window: &mut VisualTestContext| {
            update(window, &view, |w, _, _| {
                w.voice.mode.as_ref().unwrap().listens()
            })
        };
        let works = |window: &mut VisualTestContext| {
            update(window, &view, |w, _, _| {
                let mode = w.voice.mode.as_ref().unwrap();
                mode.goals.is_open() && w.voice.pauses.len() == 1
            })
        };
        const EAR: &str = "assistant-pill-microphone";
        const WAYS: [&str; 2] = ["assistant-pill-write", "assistant-pill-close"];
        let has_ways = |window: &mut VisualTestContext| WAYS.map(|way| is_in_view(window, way));
        asks_for(window, "achte auf den Build");
        until(window, "the goal", |window| works(window).then_some(()));
        update(window, &view, |w, window, cx| {
            w.assistant_returns_keyboard(window, cx)
        });
        pass(window, 400);
        // At either edge.
        for x in [1000, 0] {
            let change = |settings: &mut VoiceSettings| settings.island.x = x;
            window.update(|_, cx| Voice::change(change, cx)).unwrap();
            window.simulate_mouse_move(point(px(300.), px(300.)), None, Default::default());
            pass(window, 0);
            pass(window, 0);
            assert!(listens(window));
            let ear = window.debug_bounds(EAR).unwrap();
            assert_eq!(has_ways(window), [false; 2]);
            window.simulate_mouse_move(ear.center(), None, Default::default());
            pass(window, 0);
            assert_eq!(has_ways(window), [true; 2]);
            for is_on in [false, true] {
                assert_eq!(window.debug_bounds(EAR).unwrap(), ear);
                window.simulate_click(ear.center(), Default::default());
                pass(window, 0);
                assert_eq!(listens(window), is_on);
                assert!(works(window) && !has_keyboard(window, &view));
            }
            let size = window.update(|window, _| window.viewport_size());
            for way in WAYS {
                let way = window.debug_bounds(way).unwrap();
                assert!(way.left() > px(0.) && way.right() < size.width, "{way:?}");
                assert!(way.intersect(&ear).is_empty(), "{way:?}");
            }
        }
        // What these lie on is hidden as well, for as long as they are there.
        let hides = |window: &mut VisualTestContext| {
            update(window, &view, |w, _, cx| {
                let pane = w.panes.keys().next().unwrap().clone();
                w.assistant_hides(&pane, cx)
            })
        };
        let terminal = update(window, &view, |w, _, _| w.focused_terminal().unwrap());
        let [near, far] = WAYS.map(|way| window.debug_bounds(way).unwrap());
        let mut cells = (1..5).flat_map(|row| (1..30).map(move |column| (row, column)));
        let is_below = cells.any(|(row, column)| {
            let text = format!("\x1b[2J\x1b[{row};{column}Hx");
            window.update(|_, cx| {
                terminal.update(cx, |t, cx| {
                    t.feed(text.as_bytes(), false, cx);
                    t.is_written_in(far) && !t.is_written_in(near)
                })
            })
        });
        assert!(is_below && hides(window));
        // Its key does the same, and takes nothing away below the pointer.
        tap(window, OPENS);
        assert!(!listens(window) && works(window) && !has_keyboard(window, &view));
        assert_eq!(has_ways(window), [true; 2]);
        window.simulate_mouse_move(point(px(300.), px(300.)), None, Default::default());
        pass(window, 0);
        assert!(!hides(window));
        // Something else has closed the microphone while the key was down.
        tap(window, OPENS);
        assert!(listens(window));
        down(window, OPENS, false);
        pass(window, 90);
        update(window, &view, |w, window, cx| {
            w.turn_assistant_ear(window, cx)
        });
        up(window, OPENS);
        pass(window, 0);
        assert!(!listens(window) && works(window));
        // Held it is heard during a pause, whatever they click meanwhile.
        down(window, OPENS, false);
        pass(window, 220);
        assert!(listens(window));
        pass(window, 400);
        up(window, OPENS);
        pass(window, 0);
        assert!(!listens(window) && works(window));
        down(window, OPENS, false);
        pass(window, 400);
        clicks_in_pill(window, "assistant-pill-write");
        assert!(listens(window));
        up(window, OPENS);
        pass(window, 0);
        assert!(!listens(window) && has_keyboard(window, &view));
        clicks_in_pill(window, "assistant-pill-write");
        assert!(!has_keyboard(window, &view));
        window.simulate_input("ls");
        assert_eq!(inputs(&sent(&mut receiver)).concat(), b"ls");
        pass(window, 3000);
        assert!(window.update(|_, cx| Voice::settings(cx)).listen);

        clicks_in_pill(window, "assistant-pill-write");
        assert!(has_keyboard(window, &view) && !listens(window));
        clicks_in_pill(window, "assistant-pill-write");
        assert!(!has_keyboard(window, &view) && works(window));
        clicks_in_pill(window, "assistant-pill-close");
        pass(window, 400);
        assert!(!is_open(window));
        update(window, &view, |w, _, _| assert!(w.voice.pauses.is_empty()));
    });
    script.join().unwrap();
}

/// An island with what it says beside it.
fn on_an_island() -> VoiceSettings {
    VoiceSettings {
        place: Place::Island,
        ..typing()
    }
}

/// How much of what is open beside the pill has not faded.
fn left(window: &mut VisualTestContext, view: &Entity<Workspace>) -> f32 {
    update(window, view, |w, _, _| w.voice.shows.left.get())
}

/// An answer brings nothing along but itself, and is gone once there was time
/// to read it. Whoever wants to write then finds no answers from before.
#[test]
fn an_answer_comes_alone_and_goes_by_itself() {
    let (answers, goes_on_elsewhere) = std::sync::mpsc::channel();
    let (service, script) = serve(|fake| async move {
        let mut mind = fake.accept().await;
        for (id, goal, answer) in [
            ("c1", "Port", "5173. Soll ich ihn öffnen?"),
            ("c2", "Branch", "main"),
            ("c3", "Host", "devbox"),
        ] {
            mind.asked().await;
            goes_on_elsewhere.recv().unwrap();
            mind.respond(id, [done(id, goal, answer)]).await;
        }
        mind.rest().await;
    });
    with_view(|window, view| {
        let _receiver = setup(window, &view, two_screens());
        let _directory = speech(window, &service, Some(key()), on_an_island());
        window.update(|window, _| window.activate_window());
        let works_on = |window: &mut VisualTestContext| {
            update(window, &view, |w, window, cx| {
                w.assistant_returns_keyboard(window, cx)
            });
            pass(window, 0);
            assert!(!is_in_view(window, "assistant"), "there is nothing to say");
        };
        let is_answered = |window: &mut VisualTestContext| {
            answers.send(()).unwrap();
            until(window, "the answer", |window| {
                window.debug_bounds("assistant-says").map(|_| ())
            });
        };
        let pill = |window: &mut VisualTestContext| window.debug_bounds("assistant-pill").unwrap();
        asks_for(window, "welcher Port?");
        let before = pill(window);
        works_on(window);
        window.update(|_, cx| cx.set_reduce_motion(false));
        is_answered(window);
        let others = [
            "assistant-field",
            "assistant-microphone",
            "assistant-show-all",
            "assistant-close",
        ];
        assert_eq!(others.map(|part| is_in_view(window, part)), [false; 4]);
        assert!(!has_keyboard(window, &view));
        pass(window, 5000);
        assert_eq!(left(window, &view), 1., "there was no time to read it yet");
        pass(window, 1800);
        let faded = left(window, &view);
        assert!(faded > 0. && faded < 1., "{faded}");
        // The pointer brings it back, and it stays for a while after that.
        let answer = window.debug_bounds("assistant-says").unwrap().center();
        window.simulate_mouse_move(answer, None, Default::default());
        pass(window, 50);
        let back = left(window, &view);
        assert!(back > faded && back < 1., "{faded} {back}");
        pass(window, 200);
        assert_eq!(left(window, &view), 1.);
        pass(window, 10_000);
        assert_eq!(left(window, &view), 1.);
        window.simulate_mouse_move(point(px(300.), px(300.)), None, Default::default());
        pass(window, 2500);
        assert_eq!(left(window, &view), 1.);
        pass(window, 2000);
        let faded = left(window, &view);
        assert!(faded > 0. && faded < 1., "{faded}");
        assert!(is_in_view(window, "assistant-says"));
        // It does not wait for an answer, whatever it ends with.
        let is_over = |window: &mut VisualTestContext| {
            update(window, &view, |w, _, _| {
                w.voice.shows.in_view.borrow().is_empty()
            })
        };
        until(window, "its end", |window| is_over(window).then_some(()));
        assert!(is_in_view(window, "assistant-says"), "it fades");
        // A click there is for what lies below.
        let fading = window.debug_bounds("assistant-says").unwrap().center();
        window.simulate_click(fading, Default::default());
        assert!(!has_keyboard(window, &view));
        let right = |bounds: gpui_kit::Bounds<_>| (bounds.right(), bounds.top());
        assert_eq!(right(pill(window)), right(before));
        pass(window, 400);
        assert!(!is_in_view(window, "assistant"));
        assert_eq!(right(pill(window)), right(before));

        clicks_in_pill(window, "assistant-pill-write");
        pass(window, 400);
        assert!(has_keyboard(window, &view));
        assert!(is_in_view(window, "assistant-field") && !is_in_view(window, "assistant-says"));
        // The pill closes it again.
        clicks_in_pill(window, "assistant-pill-write");
        pass(window, 400);
        assert!(!has_keyboard(window, &view) && !is_in_view(window, "assistant"));

        // Nothing goes that the pointer is on, and that is over with what it
        // was on.
        clicks_in_pill(window, "assistant-pill-write");
        goes_on(window, "welcher Branch?");
        works_on(window);
        is_answered(window);
        pass(window, 200);
        assert!(!is_in_view(window, "assistant-message-1"), "it had gone");
        let answer = window.debug_bounds("assistant-says").unwrap().center();
        window.simulate_mouse_move(answer, None, Default::default());
        pass(window, 30_000);
        assert!(is_in_view(window, "assistant-says"));
        click(window, "assistant-fold");
        pass(window, 400);
        assert!(!is_in_view(window, "assistant"));
        clicks_in_pill(window, "assistant-pill-write");
        goes_on(window, "welcher Host?");
        works_on(window);
        window.simulate_mouse_move(point(px(300.), px(300.)), None, Default::default());
        // One that comes while they type is there once they pause.
        window.simulate_input("x");
        answers.send(()).unwrap();
        let is_told = |window: &mut VisualTestContext| {
            update(window, &view, |w, _, _| {
                w.voice.mode.as_ref().unwrap().goals.last_told() == 3
            })
        };
        until(window, "the answer", |window| {
            window.simulate_input("x");
            is_told(window).then_some(())
        });
        for _ in 0..8 {
            window.simulate_input("x");
            pass(window, 500);
            assert!(!is_in_view(window, "assistant-says"));
        }
        until(window, "the answer", |window| {
            window.debug_bounds("assistant-message-3").map(|_| ())
        });
        pass(window, 8000);
        pass(window, 400);
        assert!(!is_in_view(window, "assistant"));
    });
    script.join().unwrap();
}

/// What it works on is beside the pill, without a field or a control, for as
/// long as that takes. It goes for whoever types on or puts it away, and for
/// good for who only wants to see how much there is.
#[test]
fn an_island_lists_what_it_works_on() {
    let (service, script) = serve(|fake| async move {
        let mut mind = fake.accept().await;
        let pause = |id, goal| call(id, "pause", &json!({"goal": goal, "seconds": 600}));
        mind.asked().await;
        let calls = [pause("c1", "Build"), pause("c2", "Tests")];
        mind.respond("r1", calls).await;
        mind.asked().await;
        mind.respond("r2", [pause("c3", "Lint")]).await;
        mind.asked().await;
        let copy = act("c4", "copy", "Kopie", true, json!({"text": "main"}));
        mind.respond("r3", [copy]).await;
        let verdict = json!({"asked": true, "effect": "permission", "why": "Gibt etwas frei"});
        mind.judged(&verdict).await;
        mind.rest().await;
    });
    with_view(|window, view| {
        let _receiver = setup(window, &view, two_screens());
        let _directory = speech(window, &service, Some(key()), on_an_island());
        window.update(|window, _| window.activate_window());
        let lists = |window: &mut VisualTestContext, many: usize| {
            let goals = [
                "assistant-goal-0",
                "assistant-goal-1",
                "assistant-goal-2",
                "assistant-goal-3",
            ];
            goals.iter().filter(|it| is_in_view(window, it)).count() == many
        };
        let works_on = |window: &mut VisualTestContext, goals: usize| {
            until(window, "the goals", |window| {
                let goals_now = update(window, &view, |w, _, _| {
                    w.voice.mode.as_ref().unwrap().goals.iter().count()
                });
                (goals_now == goals).then_some(())
            });
            update(window, &view, |w, window, cx| {
                w.assistant_returns_keyboard(window, cx)
            });
            pass(window, 0);
        };
        let pill = |window: &mut VisualTestContext| {
            window.debug_bounds("assistant-pill").unwrap().size.width
        };
        asks_for(window, "achte auf Build und Tests");
        works_on(window, 2);
        assert!(lists(window, 2) && !is_in_view(window, "assistant-field"));
        let without_number = pill(window);
        // It takes longer than an answer takes to read.
        pass(window, 60_000);
        assert!(lists(window, 2));

        for lists_tasks in [false, true] {
            window.update(|_, cx| {
                let change = |settings: &mut VoiceSettings| settings.tasks = lists_tasks;
                Voice::change(change, cx).unwrap();
            });
            pass(window, 0);
            assert!(lists(window, if lists_tasks { 2 } else { 0 }));
            assert_eq!(pill(window) > without_number, !lists_tasks);
        }

        // A key now and then is not typing on.
        for _ in 0..3 {
            window.simulate_input("x");
            pass(window, 0);
            assert!(lists(window, 0));
            pass(window, 3000);
            assert!(lists(window, 2));
        }
        let types_on = |window: &mut VisualTestContext| {
            for _ in 0..6 {
                window.simulate_input("x");
                pass(window, 500);
                assert!(lists(window, 0));
            }
        };
        // What has come meanwhile is there first.
        window.simulate_input("x");
        update(window, &view, |w, _, cx| {
            w.assistant_fails("The microphone is gone.".into(), false, cx);
        });
        types_on(window);
        pass(window, 3000);
        assert!(lists(window, 2) && is_in_view(window, "assistant-trouble"));
        types_on(window);
        pass(window, 5000);
        assert!(lists(window, 0) && pill(window) > without_number);

        // With the next one all of them are back.
        click(window, "assistant-unfold");
        goes_on(window, "und auf Lint");
        works_on(window, 3);
        assert!(lists(window, 3));
        clicks_in_pill(window, "assistant-pill-write");
        goes_on(window, "kopier den Branch");
        works_on(window, 4);
        // A question comes alone.
        is_asked(window, &view);
        pass(window, 400);
        assert!(lists(window, 0) && pill(window) > without_number);
        // The field comes and goes, and the question stays.
        for writes in [true, false] {
            clicks_in_pill(window, "assistant-pill-write");
            assert_eq!(has_keyboard(window, &view), writes);
            assert!(is_in_view(window, "assistant-confirm"));
        }
        click(window, "assistant-confirm");
        works_on(window, 4);
        assert!(lists(window, 4));
        // What is done goes, and the others stay.
        until(window, "its end", |window| lists(window, 3).then_some(()));
        let goal = window.debug_bounds("assistant-goal-0").unwrap().center();
        window.simulate_mouse_move(goal, None, Default::default());
        pass(window, 0);
        click(window, "assistant-fold");
        pass(window, 0);
        assert!(lists(window, 0) && pill(window) > without_number);
    });
    script.join().unwrap();
}

/// One that has faded stays so while its row closes, also where the next one
/// comes just then. Beside a task only the answer fades.
#[test]
fn an_answer_that_has_faded_does_not_flash() {
    with_view(|window, view| {
        let _receiver = setup(window, &view, two_screens());
        let nobody = Service::local(9);
        let settings = VoiceSettings {
            listen: true,
            ..on_an_island()
        };
        let _directory = speech(window, &nobody, Some(key()), settings);
        window.update(|window, _| window.activate_window());
        tap(window, OPENS);
        window.update(|_, cx| cx.set_reduce_motion(false));
        let answers = |window: &mut VisualTestContext, title: &str| {
            update(window, &view, |w, window, cx| {
                w.assistant_returns_keyboard(window, cx);
                let goals = &mut w.voice.mode.as_mut().unwrap().goals;
                goals.works("Build");
                let reached = splitty_client_core::assistant::Outcome::Reached;
                goals.is_told(title, reached, "5173", &[]).unwrap();
                cx.notify();
            });
            pass(window, 0);
        };
        let level = |window: &mut VisualTestContext| {
            update(window, &view, |w, _, _| {
                w.voice.shows.levels.borrow().get(&1).copied().unwrap()
            })
        };
        answers(window, "Port");
        // 4.2 s to read it, and 3 s in which it fades.
        pass(window, 4000);
        assert_eq!(level(window), 1.);
        pass(window, 2500);
        let fades = level(window);
        assert!(fades > 0. && fades < 0.6, "{fades}");
        assert_eq!(left(window, &view), 1., "the task stays");
        let is_over = |window: &mut VisualTestContext| {
            update(window, &view, |w, _, _| {
                w.voice.shows.in_view.borrow().is_empty()
            })
        };
        until(window, "its end", |window| is_over(window).then_some(()));
        let faded = level(window);
        assert!(faded < 0.1, "{faded}");
        answers(window, "Branch");
        assert!(is_in_view(window, "assistant-message-1"), "its row closes");
        for _ in 0..40 {
            assert!(level(window) <= faded);
            pass(window, 10);
        }
        assert!(is_in_view(window, "assistant-message-2"));
        assert!(!is_in_view(window, "assistant-message-1"));
    });
}

/// A problem goes like an answer. Only what the user has to set right is still
/// told by the sign.
#[test]
fn a_problem_goes_once_it_was_read() {
    with_view(|window, view| {
        let _receiver = setup(window, &view, two_screens());
        let nobody = Service::local(9);
        let settings = VoiceSettings {
            listen: true,
            ..on_an_island()
        };
        let _directory = speech(window, &nobody, Some(key()), settings);
        window.update(|window, _| window.activate_window());
        tap(window, OPENS);
        update(window, &view, |w, window, cx| {
            w.assistant_returns_keyboard(window, cx)
        });
        for is_about_the_key in [false, true] {
            update(window, &view, |w, _, cx| {
                let text = "The connection broke off.";
                w.assistant_fails(text.into(), is_about_the_key, cx);
            });
            pass(window, 0);
            assert!(is_in_view(window, "assistant-trouble"));
            pass(window, 5000);
            assert!(is_in_view(window, "assistant-trouble"));
            pass(window, 5000);
            pass(window, 0);
            assert!(!is_in_view(window, "assistant"));
            let sign = update(window, &view, |w, _, cx| {
                let mode = w.voice.mode.as_ref().unwrap();
                w.news(mode, false, cx).map(|(label, _)| label)
            });
            assert_eq!(sign.is_some(), is_about_the_key, "{sign:?}");
        }
        window.update(|_, cx| cx.set_reduce_motion(false));
        click(window, "assistant-unfold");
        assert!(is_in_view(window, "assistant-trouble"));
        assert!(!has_keyboard(window, &view));
        // It fades like an answer, and is back below the pointer.
        pass(window, 7300);
        let faded = left(window, &view);
        assert!(faded > 0. && faded < 1., "{faded}");
        let trouble = window.debug_bounds("assistant-trouble").unwrap().center();
        window.simulate_mouse_move(trouble, None, Default::default());
        pass(window, 10_000);
        assert_eq!(left(window, &view), 1.);
        window.simulate_mouse_move(point(px(300.), px(300.)), None, Default::default());
        pass(window, 2500);
        assert_eq!(left(window, &view), 1.);
        pass(window, 4000);
        assert!(!is_in_view(window, "assistant"));
    });
}

/// What the model has to know stays in view while the user types, and is put
/// away only by themselves.
#[test]
fn a_question_stays_until_the_user_puts_it_away() {
    let (service, script) = serve(|fake| async move {
        let mut mind = fake.accept().await;
        mind.asked().await;
        let asks = json!({"goal": "Name", "question": "Wie soll er heißen?"});
        mind.respond("r1", [call("c1", "ask", &asks)]).await;
        mind.rest().await;
    });
    with_view(|window, view| {
        let _receiver = setup(window, &view, two_screens());
        let _directory = speech(window, &service, Some(key()), on_an_island());
        window.update(|window, _| window.activate_window());
        asks_for(window, "nenn ihn um");
        update(window, &view, |w, window, cx| {
            w.assistant_returns_keyboard(window, cx)
        });
        let asks = |window: &mut VisualTestContext| is_in_view(window, "assistant-wants-to-know");
        until(window, "the question", |window| asks(window).then_some(()));
        for _ in 0..8 {
            window.simulate_input("x");
            pass(window, 1000);
        }
        pass(window, 60_000);
        assert!(asks(window) && !is_in_view(window, "assistant-field"));
        click(window, "assistant-fold");
        assert!(!asks(window));
        click(window, "assistant-unfold");
        assert!(asks(window));
        // Another goal does not bring it back.
        click(window, "assistant-fold");
        update(window, &view, |w, _, cx| {
            w.voice.mode.as_mut().unwrap().goals.works("Build");
            cx.notify();
        });
        pass(window, 0);
        assert!(is_in_view(window, "assistant-goal-1") && !asks(window));
        // The pill still tells of it, and brings it back.
        click(window, "assistant-unfold");
        assert!(asks(window) && !has_keyboard(window, &view));
        click(window, "assistant-fold");
        // The same words for something else are another question.
        update(window, &view, |w, _, cx| {
            let question = Some("Wie soll er heißen?".to_owned());
            w.voice.mode.as_mut().unwrap().goals.asks("Host", question);
            cx.notify();
        });
        pass(window, 0);
        assert!(asks(window) && !is_in_view(window, "assistant-goal-0"));
        click(window, "assistant-unfold");
        assert!(is_in_view(window, "assistant-goal-0") && !has_keyboard(window, &view));

        // What began behind a question is there after it, also for whoever has
        // typed meanwhile.
        update(window, &view, |w, _, cx| {
            let goals = &mut w.voice.mode.as_mut().unwrap().goals;
            goals.works("Deploy");
            goals.works("Port");
            goals.ends("Port", Outcome::Reached, "5173");
            cx.notify();
        });
        pass(window, 0);
        pass(window, 0);
        assert!(is_in_view(window, "assistant-says"));
        for _ in 0..8 {
            window.simulate_input("x");
            pass(window, 500);
        }
        update(window, &view, |w, _, cx| {
            let goals = &mut w.voice.mode.as_mut().unwrap().goals;
            goals.works("Name");
            goals.works("Host");
            cx.notify();
        });
        pass(window, 3000);
        assert!(!asks(window) && is_in_view(window, "assistant-goal-1"));

        // What was put away stays away, whatever else ends and is typed past.
        update(window, &view, |w, window, cx| {
            w.voice.shows.forget_listed();
            w.fold_assistant(window, cx);
            let goals = &mut w.voice.mode.as_mut().unwrap().goals;
            goals.ends("Build", Outcome::Reached, "fertig");
            cx.notify();
        });
        pass(window, 0);
        pass(window, 0);
        assert!(is_in_view(window, "assistant-says"));
        for _ in 0..6 {
            window.simulate_input("x");
            pass(window, 500);
        }
        pass(window, 3000);
        assert!(!is_in_view(window, "assistant"));
    });
    script.join().unwrap();
}

/// Whoever reads each message before it goes is asked about nothing else that
/// is harmless. They can say so together with the first message.
#[test]
fn messages_can_wait_while_commands_do_not() {
    for asks in [Asks::Messages, Asks::Auto] {
        let (service, script) = serve(move |fake| async move {
            let mut mind = fake.accept().await;
            mind.asked().await;
            let copy = act("c1", "copy", "Kopie", false, json!({"text": "main"}));
            let message = json!({"pane": "p1", "text": "Schau mal"});
            let message = act("c3", "message", "Codex", true, message);
            let name = json!({"name": "Assistant: Review Messages"});
            let review = act("c2", "command", "Codex", false, name);
            let mut wishes = vec![copy, review, message];
            if asks == Asks::Messages {
                wishes.remove(1);
            }
            mind.respond("r1", wishes).await;
            for _ in 0..if asks == Asks::Messages { 1 } else { 2 } {
                mind.judged(&harmless()).await;
            }
            mind.rest().await;
        });
        with_view(|window, view| {
            let mut receiver = setup(window, &view, attached_model());
            let mut cli = Cli::default();
            let (_panel, terminal, _requests) = open_chat(window, &view, &mut receiver, &mut cli);
            let settings = VoiceSettings { asks, ..typing() };
            let _directory = speech(window, &service, Some(key()), settings);
            asks_for(window, "kopier main und sag Codex er soll schauen");
            assert_eq!(is_asked(window, &view), "");
            until(window, "the copy", |window| {
                (copied(window).as_deref() == Some("main")).then_some(())
            });
            pass(window, 1000);
            cli.run(window, &mut receiver, &terminal);
            assert!(cli.sent.is_empty(), "they have not read it yet");
            let now = window.update(|_, cx| Voice::settings(cx)).asks;
            assert_eq!(now, Asks::Messages);
            window.simulate_keystrokes("tab");
            until(window, "the message", |window| {
                cli.run(window, &mut receiver, &terminal);
                (!cli.sent.is_empty()).then_some(())
            });
            assert_eq!(cli.sent, ["Schau mal"]);
        });
        script.join().unwrap();
    }
}

fn skills(all: &[(&str, &str, &str)]) -> TemplateApiOutcome {
    let skill = |(name, description, text): &(&str, &str, &str)| Skill {
        name: (*name).into(),
        description: (*description).into(),
        text: (*text).into(),
    };
    TemplateApiOutcome::Skills(Arc::new(Skills {
        folder: "/home/me/skills".into(),
        ways: Vec::new(),
        skills: all.iter().map(skill).collect(),
        problems: Vec::new(),
    }))
}

/// The window asks for the skills. The library of templates is empty.
fn asks_for_skills(
    window: &mut VisualTestContext,
    view: &Entity<Workspace>,
    receiver: &mut mpsc::Receiver<WorkerCommand>,
) -> ((Uuid, Uuid), SkillsRequest) {
    loop {
        let (owner, request, asked) = asks_library(window, receiver);
        match asked {
            TemplateApiRequest::Skills(asked) => return ((owner, request), asked),
            TemplateApiRequest::List => {
                let none = TemplateCatalogSnapshot::ui_test_fixture(owner, &[]);
                let none = TemplateApiOutcome::Catalog(Arc::new(none));
                answers_library(window, view, (owner, request), none);
            }
            other => panic!("{other:?}"),
        }
    }
}

/// It knows when to use a skill, and reads the rest of it only then. What it is
/// to remember, the user reads and changes before it is saved.
#[test]
fn it_uses_a_skill_and_writes_one_down_once_the_user_agrees() {
    let (service, script) = serve(|fake| async move {
        let mut mind = fake.accept().await;
        let list = told(&mind.asked().await).join("\n");
        assert!(list.contains("skill \"mail\": \"Read my mail\""), "{list}");
        assert!(!list.contains("himalaya"), "{list}");
        let read = json!({"goal": "Mails", "name": "Mail"});
        mind.respond("r1", [call("c1", "skill", &read)]).await;
        let told = told(&mind.asked().await).join("\n");
        assert!(told.contains("himalaya envelope list"), "{told}");
        let learn = json!({
            "name": "wetter", "description": "Das Wetter", "text": "curl wttr.in",
            "replace": false,
        });
        mind.respond("r2", [act("c2", "learn", "Wetter", true, learn)])
            .await;
        mind.rest().await;
    });
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let _directory = speech(window, &service, Some(key()), typing());
        tap(window, OPENS);
        let mail = ("mail", "Read my mail", "himalaya envelope list");
        let (request, asked) = asks_for_skills(window, &view, &mut receiver);
        assert!(matches!(asked, SkillsRequest::Read));
        answers_library(window, &view, request, skills(&[mail]));
        pass(window, 10);
        goes_on(window, "neue Mails? und merk dir das Wetter");
        let (request, asked) = asks_for_skills(window, &view, &mut receiver);
        assert!(matches!(asked, SkillsRequest::Read), "it may have changed");
        answers_library(window, &view, request, skills(&[mail]));
        assert!(is_asked(window, &view).contains("from now on"));
        pass(window, 1000);
        assert!(!sent(&mut receiver)
            .iter()
            .any(|command| matches!(command.kind(), Command::TemplateApi { .. })));
        update(window, &view, |w, window, cx| {
            let ask = &w.voice.mode.as_ref().unwrap().asks[0];
            let text = ask.text.clone().unwrap();
            text.update(cx, |text, cx| {
                text.set_value("curl wttr.in/Berlin", window, cx)
            });
        });
        pass(window, 0);
        click(window, "assistant-confirm");
        let (request, asked) = asks_for_skills(window, &view, &mut receiver);
        let SkillsRequest::Save { skill, replace } = asked else {
            panic!("{asked:?}");
        };
        assert!(!replace && skill.name == "wetter");
        assert_eq!(skill.text, "curl wttr.in/Berlin");
        let weather = ("wetter", "Das Wetter", "curl wttr.in/Berlin");
        answers_library(window, &view, request, skills(&[mail, weather]));
        pass(window, 10);
        let known = update(window, &view, |w, _, cx| w.voice_scene(cx).skills);
        assert_eq!(known.len(), 2);
    });
    script.join().unwrap();
}

/// The settings show what is there and what is wrong with it, and lead to the
/// folder.
#[test]
fn the_settings_list_the_skills_and_open_their_folder() {
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let nobody = Service::local(9);
        let _directory = speech(window, &nobody, Some(key()), typing());
        shows_page(window, &view);
        let (request, asked) = asks_for_skills(window, &view, &mut receiver);
        assert!(matches!(asked, SkillsRequest::Read));
        let old = TemplateApiOutcome::Rejected {
            reason: "unsupported".into(),
        };
        answers_library(window, &view, request, old);
        pass(window, 10);
        click(window, "assistant-skills-folder");
        let (request, asked) = asks_for_skills(window, &view, &mut receiver);
        assert!(matches!(asked, SkillsRequest::Prepare));
        answers_library(window, &view, request, skills(&[]));
        until(window, "the folder", |_| {
            let commands = sent(&mut receiver);
            let mut opened = commands.iter().filter_map(|command| match command.kind() {
                Command::OpenFile { path, .. } => Some(path.clone()),
                _ => None,
            });
            opened.find(|path| path == "/home/me/skills")
        });
        let is_back = update(window, &view, |w, _, _| {
            w.destination == crate::workspace::Destination::Screens
        });
        assert!(is_back);
    });
}

/// Text that the model has read could ask for it.
#[test]
fn only_the_user_lets_it_ask_less() {
    let (service, script) = serve(|fake| async move {
        let mut mind = fake.accept().await;
        mind.asked().await;
        let name = json!({"name": "Assistant: Review Messages"});
        mind.respond("r1", [act("c1", "command", "Weniger", true, name)])
            .await;
        let told = told(&mind.asked().await);
        assert!(told[0].contains("Only the user"), "{told:?}");
        mind.respond("r2", []).await;
        mind.rest().await;
    });
    with_view(|window, view| {
        let _receiver = setup(window, &view, attached_model());
        let settings = VoiceSettings {
            asks: Asks::Always,
            ..typing()
        };
        let _directory = speech(window, &service, Some(key()), settings);
        let asks = |window: &mut VisualTestContext| window.update(|_, cx| Voice::settings(cx)).asks;
        asks_for(window, "frag nicht so viel");
        pass(window, 1000);
        assert_eq!(asks(window), Asks::Always);
        update(window, &view, |w, window, cx| {
            w.run_command(KeyCommand::AskWhenRisky, window, cx)
        });
        assert_eq!(asks(window), Asks::Auto);
        shows_page(window, &view);
        click(window, "assistant-messages");
        assert_eq!(asks(window), Asks::Messages);
    });
    script.join().unwrap();
}

/// Nobody agrees with something that they cannot read: not behind all messages,
/// and not in a narrow drawer of a low window. Small is no place to hide either,
/// neither for a question nor for the keyboard.
#[test]
fn a_question_is_there_to_be_read() {
    let (answers, goes_on_elsewhere) = std::sync::mpsc::channel();
    let (service, script) = serve(|fake| async move {
        let mut mind = fake.accept().await;
        mind.asked().await;
        mind.respond("r1", [done("c1", "Port", "5173")]).await;
        mind.asked().await;
        goes_on_elsewhere.recv().unwrap();
        let message = json!({"pane": "p1", "text": "Schau dir bitte die Tests an"});
        mind.respond("r2", [act("c2", "message", "Codex", true, message)])
            .await;
        mind.asked().await;
        goes_on_elsewhere.recv().unwrap();
        mind.respond("r3", [done("c3", "Start", "Soll ich ihn starten?")])
            .await;
        mind.rest().await;
    });
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let mut cli = Cli::default();
        let (_panel, _terminal, _requests) = open_chat(window, &view, &mut receiver, &mut cli);
        let asks = Asks::Messages;
        let _directory = speech(
            window,
            &service,
            Some(key()),
            VoiceSettings { asks, ..typing() },
        );
        asks_for(window, "welcher Port?");
        until(window, "the answer", |window| {
            window.debug_bounds("assistant-says").map(|_| ())
        });
        goes_on(window, "sag Codex er soll schauen");
        click(window, "assistant-show-all");
        assert!(is_in_view(window, "assistant-all"));
        assert!(!is_in_view(window, "assistant") && !has_keyboard(window, &view));
        answers.send(()).unwrap();
        assert_eq!(is_asked(window, &view), "");
        pass(window, 0);
        assert!(
            !is_in_view(window, "assistant-all"),
            "it covers the question"
        );
        assert!(is_in_view(window, "assistant-confirm"));

        update(window, &view, |w, _, cx| {
            (w.drawer_visible, w.drawer_width) = (true, 150);
            cx.notify();
        });
        // The drawer slides in.
        until(window, "the drawer", |window| {
            let rows = window.debug_bounds("assistant-rows")?;
            let is_there = update(window, &view, |w, _, _| !w.drawer_moves);
            (is_there && rows.left() >= px(0.)).then_some(())
        });
        for height in [360., 400., 560., 760.] {
            window.simulate_resize(size(px(1000.), px(height)));
            pass(window, 0);
            let bounds = |window: &mut VisualTestContext, part: &'static str| {
                let bounds = window.debug_bounds(part);
                bounds.unwrap_or_else(|| panic!("no {part} at {height}"))
            };
            let rows = bounds(window, "assistant-rows").size.height;
            assert!(rows >= px(50.), "{rows:?} of {height}");
            let answers = bounds(window, "assistant-asks");
            assert!(answers.bottom() <= px(height), "{answers:?} of {height}");
        }
        click(window, "assistant-edit");
        assert!(has_keyboard(window, &view));
        tap(window, "escape");
        pass(window, 0);
        assert_eq!(
            has_keyboard(window, &view),
            is_in_view(window, "assistant"),
            "the keyboard is where nobody sees it"
        );

        let is_asked = update(window, &view, |w, _, _| {
            w.voice.mode.as_ref().unwrap().has_question()
        });
        assert!(!is_asked, "they have said no");
        update(window, &view, |w, window, cx| w.focus_assistant(window, cx));
        goes_on(window, "und starte ihn");
        answers.send(()).unwrap();
        until(window, "its question", |window| {
            window.debug_bounds("assistant-says").map(|_| ())
        });
    });
    script.join().unwrap();
}

/// The setting holds for what has begun before it, up to the first letter.
#[test]
fn what_is_under_way_waits_for_whoever_wants_to_read_it() {
    let (service, script) = serve(|fake| async move {
        let mut mind = fake.accept().await;
        mind.asked().await;
        let message = json!({"pane": "p1", "text": "Teste", "picture": "window"});
        mind.respond("r1", [act("c1", "message", "Codex", true, message)])
            .await;
        mind.judged(&harmless()).await;
        mind.rest().await;
    });
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        draws(window);
        let mut cli = Cli::default();
        let (_panel, terminal, _requests) = open_chat(window, &view, &mut receiver, &mut cli);
        let mut settings = typing();
        settings.contents = true;
        let _directory = speech(window, &service, Some(key()), settings);
        asks_for(window, "schick Codex das Bild, er soll testen");
        let on_its_way = until(window, "the picture on its way", |window| {
            stores(&cli.run(window, &mut receiver, &terminal))
        });
        update(window, &view, |w, _, cx| {
            w.set_asks(KeyCommand::ReviewMessages, cx)
        });
        stored(window, &view, on_its_way);
        assert_eq!(is_asked(window, &view), "");
        pass(window, 1000);
        cli.run(window, &mut receiver, &terminal);
        assert!(cli.sent.is_empty(), "{:?}", cli.sent);
    });
    script.join().unwrap();

    let (service, script) = serve(|fake| async move {
        let mut mind = fake.accept().await;
        mind.asked().await;
        let run = json!({"pane": "p1", "command": "codex 'fix tests'"});
        mind.respond("r1", [act("c1", "run", "Codex", true, run)])
            .await;
        mind.judged(&harmless()).await;
        let told = told(&mind.asked().await);
        assert!(told[0].contains("wants to see such a command"), "{told:?}");
        mind.respond("r2", []).await;
        mind.rest().await;
    });
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let _directory = speech(window, &service, Some(key()), typing());
        let terminal = update(window, &view, |w, _, _| w.focused_terminal().unwrap());
        asks_for(window, "Codex soll die Tests reparieren");
        until(window, "the wait for a prompt", |window| {
            update(window, &view, |w, _, _| {
                (!w.voice.looks.is_empty()).then_some(())
            })
        });
        update(window, &view, |w, _, cx| {
            w.set_asks(KeyCommand::ReviewMessages, cx)
        });
        window.update(|_, cx| {
            terminal.update(cx, |t, cx| t.feed("~ ❯ ".as_bytes(), false, cx));
        });
        pass(window, 3000);
        let typed = inputs(&sent(&mut receiver)).concat();
        assert!(typed.is_empty(), "{typed:?}");
    });
    script.join().unwrap();
}

/// Also what it has said before it was closed.
#[test]
fn nothing_is_left_of_it_once_it_is_off() {
    let (service, script) = serve(|fake| async move {
        let mut mind = fake.accept().await;
        mind.asked().await;
        mind.respond("r1", [done("c1", "Port", "5173")]).await;
        mind.rest().await;
    });
    with_view(|window, view| {
        let _receiver = setup(window, &view, two_screens());
        let _directory = speech(window, &service, Some(key()), typing());
        asks_for(window, "welcher Port?");
        until(window, "the answer", |window| {
            window.debug_bounds("assistant-says").map(|_| ())
        });
        click(window, "assistant-close");
        let left = |window: &mut VisualTestContext| {
            update(window, &view, |w, _, _| w.voice.shows.before.told().len())
        };
        assert_eq!(left(window), 1);
        update(window, &view, |w, _, _| w.voice.conversation = None);
        window.update(|_, cx| {
            Voice::change(|settings| settings.assistant = false, cx).unwrap();
        });
        pass(window, 100);
        assert_eq!(left(window), 0);
    });
    script.join().unwrap();
}

/// What it looks up takes a while. Other goals go on meanwhile, what was to
/// follow for the same one is decided anew, and the answer names its pages.
#[test]
fn it_looks_something_up_while_it_does_something_else() {
    let (pages, are_found) = std::sync::mpsc::channel();
    let (service, script) = serve(|fake| async move {
        let mut mind = fake.accept().await;
        mind.asked().await;
        let question = json!({"goal": "Node", "question": "Node.js LTS on Ubuntu 26.04"});
        let early = json!({"pane": "p1", "command": "npm install -g node"});
        let copy = json!({"text": "main"});
        let wishes = [
            call("c1", "search", &question),
            act("c2", "run", "Node", false, early),
            act("c3", "copy", "Kopie", true, copy),
        ];
        mind.respond("r1", wishes).await;
        for _ in 0..3 {
            mind.judged(&harmless()).await;
        }
        let mut web = fake.accept().await;
        let asked = web.asked().await;
        assert_eq!(asked["input"][0]["content"], "Node.js LTS on Ubuntu 26.04");
        // The user says something else meanwhile. That is no result.
        let more = told(&mind.asked().await);
        let early = more.iter().find(|it| it.starts_with("c2")).unwrap();
        assert!(early.contains("is not there yet"), "{early}");
        let again = json!({"pane": "p1", "command": "npm install -g node"});
        mind.respond("r3", [act("c5", "run", "Node", false, again)])
            .await;
        are_found.recv().unwrap();
        let link = json!({"type": "url_citation", "url": "https://nodejs.org/en"});
        let text = json!([{"text": "26.15.1", "annotations": [link]}]);
        for event in splitty_voice::testing::looked_up([
            json!({"type": "web_search_call"}),
            json!({"type": "message", "content": text}),
        ]) {
            web.send(event).await;
        }
        let told = told(&mind.asked().await);
        assert!(told.iter().any(|it| it.contains("26.15.1")), "{told:?}");
        let early = told.iter().find(|it| it.starts_with("c5")).unwrap();
        assert!(early.contains("is not there yet"), "{early}");
        mind.respond("r2", [done("c4", "Node", "26.15.1 ist aktuell.")])
            .await;
        mind.rest().await;
    });
    with_view(|window, view| {
        let mut receiver = setup(window, &view, two_screens());
        let _directory = speech(window, &service, Some(key()), typing());
        asks_for(window, "installier node und kopier main");
        until(window, "the copy", |window| {
            (copied(window).as_deref() == Some("main")).then_some(())
        });
        goes_on(window, "danke");
        pass(window, 1500);
        pages.send(()).unwrap();
        until(window, "the page", |window| {
            window.debug_bounds("assistant-link-1-0").map(|_| ())
        });
        click(window, "assistant-link-1-0");
        assert_eq!(
            window.opened_url().as_deref(),
            Some("https://nodejs.org/en")
        );
        let typed = inputs(&sent(&mut receiver)).concat();
        assert!(typed.is_empty(), "{typed:?}");
    });
    script.join().unwrap();
}

/// A yes is for what the user could read: not for a question below the others,
/// and for none that something else lies on.
#[test]
fn a_yes_waits_until_each_question_was_in_view() {
    let (service, script) = serve(|fake| async move {
        let mut mind = fake.accept().await;
        mind.asked().await;
        let long = "Zeile\n".repeat(40);
        let wishes = [("c1", "Erstes", long), ("c2", "Zweites", "geheim".into())];
        let wishes = wishes.map(|(id, goal, question)| {
            call(id, "search", &json!({"goal": goal, "question": question}))
        });
        let wishes = wishes.into_iter().chain([done("c3", "Drittes", "5173")]);
        mind.respond("r1", wishes).await;
        mind.rest().await;
    });
    with_view(|window, view| {
        let _receiver = setup(window, &view, two_screens());
        window.update(|window, _| window.activate_window());
        let asks = Asks::Always;
        let settings = VoiceSettings { asks, ..typing() };
        let _directory = speech(window, &service, Some(key()), settings);
        update(window, &view, |w, _, cx| {
            w.drawer_visible = true;
            cx.notify();
        });
        let many = |window: &mut VisualTestContext| {
            update(window, &view, |w, _, _| {
                w.voice.mode.as_ref().unwrap().asked_for().len()
            })
        };
        asks_for(window, "schau beides nach");
        until(window, "both questions", |window| {
            (many(window) == 2).then_some(())
        });
        pass(window, 2000);
        // The answer above them is out of view, so nobody has read it.
        pass(window, 60_000);
        assert!(is_in_view(window, "assistant-message-1"));
        // The rest of the first one, and the second one.
        let mut clicks = 0;
        while many(window) > 0 {
            assert!(clicks < 9, "they can never agree");
            click(window, "assistant-confirm");
            pass(window, 2000);
            clicks += 1;
        }
        assert!(clicks > 1, "nobody has seen all of it: {clicks}");
        assert!(is_in_view(window, "assistant-message-1"));
        // Now it is, and the pointer holds it no longer.
        window.simulate_mouse_move(point(px(900.), px(300.)), None, Default::default());
        pass(window, 20_000);
        pass(window, 0);
        assert!(!is_in_view(window, "assistant-message-1"));

        let is_covered = |window: &mut VisualTestContext| {
            update(window, &view, |w, _, cx| w.assistant_is_covered(cx))
        };
        assert!(!is_covered(window));
        let terminal = point(px(700.), px(300.));
        window.simulate_mouse_down(terminal, MouseButton::Right, Default::default());
        window.simulate_mouse_up(terminal, MouseButton::Right, Default::default());
        pass(window, 0);
        assert!(is_covered(window), "a menu lies above it");
        window.simulate_keystrokes("escape");
        pass(window, 0);
        assert!(!is_covered(window));
        update(window, &view, |w, _, _| {
            w.destination = crate::workspace::Destination::Hosts
        });
        assert!(is_covered(window));
    });
    script.join().unwrap();
}

/// The wording of a message counts as a whole, also what is in its middle.
#[test]
fn a_long_message_is_sent_once_all_of_it_was_in_view() {
    // Each line has three in the panel, and one in the terminal.
    let line = "Eine Zeile, die in der schmalen Frage einige Male umbrechen muss.\n";
    let long = line.repeat(40) + "Ende";
    let text = long.clone();
    let (service, script) = serve(|fake| async move {
        let mut mind = fake.accept().await;
        mind.asked().await;
        let message = json!({"pane": "p1", "text": text});
        let message = act("c1", "message", "Codex", true, message);
        mind.respond("r1", [message]).await;
        mind.rest().await;
    });
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let mut cli = Cli::default();
        let (_panel, terminal, _requests) = open_chat(window, &view, &mut receiver, &mut cli);
        let asks = Asks::Messages;
        let settings = VoiceSettings { asks, ..typing() };
        let _directory = speech(window, &service, Some(key()), settings);
        asks_for(window, "sag Codex alles");
        is_asked(window, &view);
        pass(window, 1000);
        let is_waiting = |window: &mut VisualTestContext| {
            update(window, &view, |w, _, _| {
                !w.voice.mode.as_ref().unwrap().asked_for().is_empty()
            })
        };
        // From the beginning to the end in one go, and past the middle.
        let rows = window.debug_bounds("assistant-rows").unwrap();
        for way in [9000., 9000.] {
            window.simulate_event(gpui_kit::ScrollEvent {
                position: rows.center(),
                delta: gpui_kit::ScrollDelta::Pixels(point(px(0.), px(-way))),
                ..Default::default()
            });
            pass(window, 100);
        }
        click(window, "assistant-confirm");
        pass(window, 1000);
        assert!(is_waiting(window), "nobody has seen the middle");
        let mut clicks = 0;
        while is_waiting(window) {
            assert!(clicks < 20, "they can never agree");
            click(window, "assistant-confirm");
            pass(window, 1000);
            clicks += 1;
        }
        assert!(clicks > 1, "nobody has seen all of it: {clicks}");
        until(window, "the message", |window| {
            cli.run(window, &mut receiver, &terminal);
            (!cli.sent.is_empty()).then_some(())
        });
        assert_eq!(cli.sent, [long]);
    });
    script.join().unwrap();
}
