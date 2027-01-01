//! Dictation in a window, against a service of the test and a microphone that
//! hears nobody.
mod assistant;

use super::{Dictated, Phase};
use crate::terminal;
use crate::voice::{Stored, Voice};
use crate::windows::Windows;
use crate::workspace::chrome::view_tests::with_view;
use crate::workspace::command_tests::{
    attached_model, copy_picture, inputs, open_chat, pass, press, setup, update, Cli,
};
use crate::workspace::file_transfer::StoreTarget;
use crate::workspace::windows_tests::{two_windows, SECOND};
use crate::workspace::{agent, Command, KeyCommand, WorkerCommand, Workspace};
use gpui_kit::{
    px, size, ClipboardEntry, ClipboardItem, Entity, ExternalPaths, KeyDownEvent, KeyUpEvent,
    Keystroke, VisualTestContext,
};
use serde_json::json;
use splitty_client_core::agent::Frame;
use splitty_client_core::hub::{HostDirectorySnapshot, HostDirectoryState, HubUpdate};
use splitty_client_core::native_workspace::FileUpdate;
use splitty_client_core::workspace::{WindowId, WindowWorkspace};
use splitty_voice::pcm;
use splitty_voice::service::{Failure, Key, Service};
use splitty_voice::settings::{VoiceFile, VoiceSettings};
use splitty_voice::testing::{heard, key, serve, sound, transcript, Session, KEY};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

/// Speech in all windows of this test goes to `service`.
fn speech(
    window: &mut VisualTestContext,
    service: &Service,
    key: Option<Key>,
    settings: VoiceSettings,
) -> tempfile::TempDir {
    let directory = tempfile::tempdir().unwrap();
    let mut file = VoiceFile::open(directory.path().join("voice.json"));
    // What the assistant shows comes and goes at once.
    let is_still = settings.assistant;
    file.save(settings).unwrap();
    window.executor().allow_parking();
    let key = key.map_or(Stored::Missing, Stored::Kept);
    window.update(|_, cx| {
        cx.set_reduce_motion(is_still);
        Voice::fixture(service.clone(), key, file, cx);
    });
    directory
}

/// For each dictation the service writes the first words at once, where there
/// are some, and the text when the test says so. Without a text it breaks off.
fn slowly(
    dictations: &'static [(&str, &str)],
) -> (
    Service,
    std::thread::JoinHandle<()>,
    mpsc::UnboundedSender<()>,
) {
    let (release, mut wait) = mpsc::unbounded_channel();
    let (service, script) = serve(move |fake| async move {
        for (words, text) in dictations {
            let mut session = fake.accept().await;
            session.greet().await;
            if !words.is_empty() {
                writes(&mut session, words).await;
            }
            session.recording().await;
            wait.recv().await.unwrap();
            if !text.is_empty() {
                session.send(transcript(text)).await;
                session.rest().await;
            }
        }
    });
    (service, script, release)
}

/// The recording has begun, or is over and its text on the way.
fn is_at(window: &mut VisualTestContext, view: &Entity<Workspace>, wanted: Phase) {
    until(window, "the phase", |window| {
        (phase(window, view).as_ref() == Some(&wanted)).then_some(())
    });
}

/// No dictation is left.
fn is_over(window: &mut VisualTestContext, view: &Entity<Workspace>) {
    until(window, "the end", |window| {
        phase(window, view).is_none().then_some(())
    });
}

fn has_words(window: &mut VisualTestContext, panel: &Entity<agent::Panel>, words: &str) {
    until(window, words, |window| {
        (draft(window, panel) == words).then_some(())
    });
}

/// Waits for what the service or the microphone brings about, while the time
/// of the window goes on.
#[track_caller]
fn until<T>(
    window: &mut VisualTestContext,
    what: &str,
    mut look: impl FnMut(&mut VisualTestContext) -> Option<T>,
) -> T {
    // On a busy computer the frames take longer than what they wait for.
    let (since, most) = (Instant::now(), Duration::from_secs(10));
    let mut passed = Duration::ZERO;
    loop {
        pass(window, 10);
        if let Some(found) = look(window) {
            return found;
        }
        passed += Duration::from_millis(10);
        assert!(since.elapsed().min(passed) < most, "never: {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn down(window: &mut VisualTestContext, keys: &'static str, is_held: bool) {
    window.simulate_event(KeyDownEvent {
        keystroke: Keystroke::parse(keys).unwrap(),
        is_held,
        prefer_character_input: false,
    });
}

fn up(window: &mut VisualTestContext, keys: &'static str) {
    window.simulate_event(KeyUpEvent {
        keystroke: Keystroke::parse(keys).unwrap(),
    });
    window.run_until_parked();
}

/// Down and up again before it counts as held.
fn tap(window: &mut VisualTestContext, keys: &'static str) {
    down(window, keys, false);
    pass(window, 90);
    up(window, keys);
    pass(window, 0);
}

fn draft(window: &mut VisualTestContext, panel: &Entity<agent::Panel>) -> String {
    window.update(|_, cx| {
        let composer = panel.read(cx).composer().clone();
        composer.read(cx).value().to_string()
    })
}

/// Screens "Work" and "Second", the first one in view.
fn two_screens() -> WindowWorkspace {
    let mut model = attached_model();
    model
        .ui_test_screen_order_fixture(&[("work", "Work"), ("second", "Second")], None)
        .unwrap();
    model
}

/// The other Screen comes into view.
fn shows_second(window: &mut VisualTestContext, view: &Entity<Workspace>) {
    update(window, view, |w, window, cx| {
        let mut model = w.model.clone().unwrap();
        let second = model.opened()[1].key().clone();
        model.select(model.lifecycle_token(), &second).unwrap();
        w.reconcile(model, window, cx);
    });
    pass(window, 0);
}

fn phase(window: &mut VisualTestContext, view: &Entity<Workspace>) -> Option<Phase> {
    update(window, view, |w, _, _| {
        w.voice.shown_dictation().map(|it| it.phase.clone())
    })
}

/// The terminal with the keyboard shows words that no program has.
fn composes(window: &mut VisualTestContext, view: &Entity<Workspace>) {
    until(window, "words in the terminal", |window| {
        update(window, view, |w, window, cx| {
            use gpui_kit::EntityInputHandler as _;
            let terminal = w.focused_terminal()?;
            terminal.update(cx, |terminal, cx| {
                terminal.marked_text_range(window, cx).map(drop)
            })
        })
    });
}

/// The connection breaks, which the window says without closing the
/// microphone. At the end of the recording there is this failure.
fn fails(window: &mut VisualTestContext, view: &Entity<Workspace>, failure: Failure) {
    until(window, "the notice", |window| {
        let notice = update(window, view, |w, _, _| w.voice_message())?;
        notice.ends_with("The recording goes on.").then_some(())
    });
    until(window, "the microphone", |window| {
        (phase(window, view) == Some(Phase::Listens)).then_some(())
    });
    tap(window, "alt-shift-s");
    until(window, "the failure", |window| {
        (phase(window, view) == Some(Phase::Failed(failure.clone()))).then_some(())
    });
}

/// What the program in the terminal gets next.
fn receives(
    window: &mut VisualTestContext,
    receiver: &mut mpsc::Receiver<WorkerCommand>,
) -> String {
    let bytes = until(window, "the text", |_| {
        let bytes = inputs(&sent(receiver)).concat();
        (!bytes.is_empty()).then_some(bytes)
    });
    String::from_utf8(bytes).unwrap()
}

/// The service writes these words once it has enough sound for a text.
async fn writes(session: &mut Session, words: &str) {
    let mut samples = 0;
    while samples < pcm::samples(200) {
        samples += sound(&session.expect("input_audio_buffer.append").await).len();
    }
    session.send(heard(words)).await;
}

/// The host shows another conversation in the pane of the chat.
fn at_conversation(frame: &mut Frame, id: &str) {
    frame.sessions[0].id = id.into();
    frame.sessions[0].address = agentctl_protocol::Address::new("claude", id).unwrap();
    crate::workspace::command_tests::found(frame);
}

fn click(window: &mut VisualTestContext, name: &'static str) {
    let button = until(window, name, |window| window.debug_bounds(name));
    window.simulate_click(button.center(), Default::default());
    pass(window, 0);
}

fn sent(receiver: &mut mpsc::Receiver<WorkerCommand>) -> Vec<WorkerCommand> {
    std::iter::from_fn(|| receiver.try_recv().ok()).collect()
}

#[test]
fn held_words_go_into_the_composer_and_nowhere_else() {
    let (service, script) = serve(|fake| async move {
        let mut session = fake.accept().await;
        session.greet().await;
        writes(&mut session, "Wie ist").await;
        session.recording().await;
        session.send(transcript("Wie ist der Stand?")).await;
        session.rest().await;
    });
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let mut cli = Cli::default();
        let (panel, terminal, _requests) = open_chat(window, &view, &mut receiver, &mut cli);
        let _directory = speech(window, &service, Some(key()), VoiceSettings::default());
        window.simulate_input("Hallo.");
        assert_eq!(draft(window, &panel), "Hallo.");
        down(window, "alt-shift-s", false);
        until(window, "the first words", |window| {
            (draft(window, &panel) == "Hallo. Wie ist").then_some(())
        });
        // The key repeats while it is down.
        down(window, "alt-shift-s", true);
        pass(window, 900);
        // The composer says so itself, and nothing lies over it.
        assert!(window.debug_bounds("agent-dictation").is_some());
        assert!(window.debug_bounds("dictation").is_none());
        up(window, "alt-shift-s");
        until(window, "the text", |window| {
            (draft(window, &panel) == "Hallo. Wie ist der Stand?").then_some(())
        });
        assert!(window.debug_bounds("agent-dictation").is_none());
        cli.run(window, &mut receiver, &terminal);
        assert!(cli.sent.is_empty() && cli.keys.is_empty());
    });
    script.join().unwrap();
}

/// Whoever sends before the text is there sends the text all the same, and
/// once, however long the key is down.
#[test]
fn enter_and_the_button_send_a_dictation_once_it_is_written() {
    let (service, script) = serve(|fake| async move {
        for _ in 0..2 {
            let mut session = fake.accept().await;
            session.greet().await;
            writes(&mut session, "Mach").await;
            session.recording().await;
            session.send(transcript("Mach weiter.")).await;
            session.rest().await;
        }
    });
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let mut cli = Cli::default();
        let (panel, terminal, _requests) = open_chat(window, &view, &mut receiver, &mut cli);
        let _directory = speech(window, &service, Some(key()), VoiceSettings::default());
        for is_enter in [true, false] {
            tap(window, "alt-shift-s");
            until(window, "the first words", |window| {
                (draft(window, &panel) == "Mach").then_some(())
            });
            match is_enter {
                true => down(window, "enter", false),
                false => {
                    let button = window.debug_bounds("agent-send").unwrap();
                    window.simulate_click(button.center(), Default::default());
                }
            }
            until(window, "the message", |window| {
                cli.run(window, &mut receiver, &terminal);
                (!cli.sent.is_empty()).then_some(())
            });
            if is_enter {
                down(window, "enter", true);
                up(window, "enter");
                pass(window, 1000);
                cli.run(window, &mut receiver, &terminal);
            }
            assert_eq!(std::mem::take(&mut cli.sent), ["Mach weiter."]);
            assert_eq!(draft(window, &panel), "");
        }
    });
    script.join().unwrap();
}

#[test]
fn a_tap_goes_on_until_the_next_and_escape_takes_the_words_back() {
    let (service, script) = serve(|fake| async move {
        for _ in 0..2 {
            let mut session = fake.accept().await;
            session.greet().await;
            writes(&mut session, "cargo test").await;
            loop {
                let event = session.next().await;
                match event.as_ref().map(|event| event["type"].as_str().unwrap()) {
                    Some("input_audio_buffer.commit") => {
                        session.send(transcript("cargo\ntest\u{7}")).await;
                    }
                    Some(_) => {}
                    None => break,
                }
            }
        }
    });
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let _directory = speech(window, &service, Some(key()), VoiceSettings::default());
        let terminal = update(window, &view, |w, _, _| w.focused_terminal().unwrap());
        let shown = |window: &mut VisualTestContext| {
            window.update(|window, cx| {
                use gpui_kit::EntityInputHandler as _;
                terminal.update(cx, |t, cx| t.marked_text_range(window, cx).is_some())
            })
        };
        tap(window, "alt-shift-s");
        composes(window, &view);
        // Only the terminal of this window shows them so far.
        assert!(inputs(&sent(&mut receiver)).is_empty());
        let keys = press(window, &mut receiver, "escape");
        assert!(inputs(&keys).is_empty(), "the program gets no Escape");
        assert!(!shown(window) && window.debug_bounds("dictation").is_none());

        tap(window, "alt-shift-s");
        composes(window, &view);
        tap(window, "alt-shift-s");
        let text = receives(window, &mut receiver);
        assert_eq!(text, "cargo test", "no key and no line");
        assert!(phase(window, &view).is_none());
    });
    script.join().unwrap();
}

#[test]
fn without_a_key_dictation_leads_to_its_settings() {
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let mut cli = Cli::default();
        open_chat(window, &view, &mut receiver, &mut cli);
        let nobody = Service::local(9);
        let _directory = speech(window, &nobody, None, VoiceSettings::default());
        window.simulate_resize(size(px(1200.), px(1600.)));
        for is_button in [true, false] {
            match is_button {
                true => click(window, "agent-dictate"),
                false => tap(window, "alt-shift-s"),
            }
            until(window, "the page", |window| {
                window.debug_bounds("voice-key-save").map(|_| ())
            });
            assert!(phase(window, &view).is_none());
            if is_button {
                update(window, &view, |w, window, cx| w.close_settings(window, cx));
                pass(window, 0);
            }
        }
        // The field of the key goes with the key, and the keyboard stays.
        let _directory = speech(window, &nobody, Some(key()), VoiceSettings::default());
        window.refresh().unwrap();
        pass(window, 0);
        assert!(window.debug_bounds("voice-key-remove").is_some());
        assert!(window.debug_bounds("voice-key-save").is_none());
    });
}

/// The service learns no more of the window than names, and those only where
/// the user allows it.
#[test]
fn names_go_along_unless_the_user_turns_that_off() {
    let (service, script) = serve(|fake| async move {
        for is_allowed in [true, false] {
            let mut session = fake.accept().await;
            let settings = session.greet().await;
            let names = &settings["audio"]["input"]["transcription"]["keywords"];
            match is_allowed {
                // The Screen in view comes first, and no account goes along.
                true => {
                    assert_eq!([&names[0], &names[1]], ["Second", "Work"]);
                    let all = names.as_array().unwrap().iter();
                    let all: Vec<_> = all.map(|name| name.as_str().unwrap()).collect();
                    let is_host = |name: &&&str| name.contains("build.example");
                    assert_eq!(
                        all.iter().filter(is_host).collect::<Vec<_>>(),
                        [&"build.example"]
                    );
                }
                false => assert!(names.is_null(), "{names}"),
            }
            writes(&mut session, "eins").await;
            session.recording().await;
            session.send(transcript("Eins.")).await;
            session.rest().await;
        }
    });
    with_view(|window, view| {
        let _receiver = setup(window, &view, two_screens());
        window.update(|window, _| window.activate_window());
        shows_second(window, &view);
        update(window, &view, |w, _, _| {
            let owner = w.lifecycle_token().unwrap().connection_id();
            let targets = ["one@build.example", "other@build.example"];
            let hosts = HostDirectorySnapshot::ui_test_fixture(owner, 1, &targets).unwrap();
            w.hosts.set_owner(owner);
            assert!(w.hosts.accept(HubUpdate {
                connection_id: owner,
                generation: 1,
                state: HostDirectoryState::Ready(Arc::new(hosts)),
            }));
        });
        for names in [true, false] {
            let settings = VoiceSettings {
                names,
                ..VoiceSettings::default()
            };
            let _directory = speech(window, &service, Some(key()), settings);
            // Without a terminal in view, a field takes it.
            update(window, &view, |w, window, cx| w.toggle_palette(window, cx));
            pass(window, 0);
            tap(window, "alt-shift-s");
            until(window, "the first words", |window| {
                let has_words = window.debug_bounds("dictation").is_some();
                (has_words && phase(window, &view) == Some(Phase::Listens)).then_some(())
            });
            pass(window, 100);
            tap(window, "alt-shift-s");
            until(window, "the end", |window| {
                phase(window, &view).is_none().then_some(())
            });
            update(window, &view, |w, window, cx| w.close_palette(window, cx));
        }
    });
    script.join().unwrap();
}

/// Where nothing takes text, and where the text would be a secret, the
/// microphone stays closed.
#[test]
fn a_secret_and_a_place_without_text_are_not_for_dictation() {
    with_view(|window, view| {
        let _receiver = setup(window, &view, attached_model());
        let nobody = Service::local(9);
        let _directory = speech(window, &nobody, None, VoiceSettings::default());
        let says = |window: &mut VisualTestContext, what: &str| {
            tap(window, "alt-shift-s");
            let notice = update(window, &view, |w, _, _| w.voice_message()).unwrap();
            assert!(notice.contains(what), "{notice}");
            assert!(phase(window, &view).is_none());
        };
        // Its field for the key has the keyboard.
        update(window, &view, |w, window, cx| w.show_voice_page(window, cx));
        pass(window, 0);
        says(window, "passwords and keys");
        let _directory = speech(window, &nobody, Some(key()), VoiceSettings::default());
        update(window, &view, |w, window, cx| w.focus.focus(window, cx));
        pass(window, 0);
        says(window, "chats, text fields and terminals");
    });
}

/// The pad saves its text by itself, so the words are beside it before they
/// are final. One step takes them back.
#[test]
fn a_scratchpad_takes_the_words_like_typed_ones() {
    let (service, script, release) = slowly(&[("reconnect text", "Reconnect-Test")]);
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let _directory = speech(window, &service, Some(key()), VoiceSettings::default());
        update(window, &view, |w, window, cx| {
            w.toggle_scratchpad("p0", window, cx)
        });
        window.simulate_input("Als Nächstes:");
        tap(window, "alt-shift-s");
        until(window, "the first words", |window| {
            let words = update(window, &view, |w, _, _| {
                w.voice.shown_dictation().unwrap().unseen_words().to_owned()
            });
            (words == "reconnect text").then_some(())
        });
        assert!(window.debug_bounds("dictation").is_some());
        let mut saved = |window: &mut VisualTestContext| {
            pass(window, 5000);
            let sent = sent(&mut receiver).into_iter();
            let texts = sent.filter_map(|command| match command.kind() {
                Command::SetScratchpad { text, .. } => Some(text.clone()),
                _ => None,
            });
            texts.last()
        };
        assert_eq!(saved(window).as_deref(), Some("Als Nächstes:"));
        tap(window, "alt-shift-s");
        release.send(()).unwrap();
        is_over(window, &view);
        let all = "Als Nächstes: Reconnect-Test";
        assert_eq!(saved(window).as_deref(), Some(all));
        window.simulate_keystrokes("secondary-z");
        assert_eq!(saved(window).as_deref(), Some("Als Nächstes:"));
    });
    script.join().unwrap();
}

/// Whoever types on goes on behind the words, and their final text still takes
/// their place unless they have been changed.
#[test]
fn typing_ends_a_dictation_into_a_chat() {
    let ends = [
        ("!", "Mach weiter.!?"),
        ("shift-enter", "Mach weiter.\n"),
        ("secondary-v", "Mach weiter. x"),
        ("backspace", "Mac"),
    ];
    let (service, script) = serve(move |fake| async move {
        for _ in ends {
            let mut session = fake.accept().await;
            session.greet().await;
            writes(&mut session, "Mach").await;
            session.recording().await;
            session.send(transcript("Mach weiter.")).await;
            session.rest().await;
        }
    });
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let mut cli = Cli::default();
        let (panel, terminal, _requests) = open_chat(window, &view, &mut receiver, &mut cli);
        let _directory = speech(window, &service, Some(key()), VoiceSettings::default());
        window.update(|_, cx| cx.write_to_clipboard(ClipboardItem::new_string("x".into())));
        for (keys, left) in ends {
            tap(window, "alt-shift-s");
            until(window, "the first words", |window| {
                (draft(window, &panel) == "Mach").then_some(())
            });
            window.simulate_keystrokes(keys);
            if keys == "backspace" {
                // What came after the words that they have changed.
                is_at(window, &view, Phase::Homeless("Mach weiter.".into()));
                click(window, "dictation-discard");
            }
            is_over(window, &view);
            if keys == "!" {
                window.simulate_keystrokes("?");
            }
            pass(window, 1000);
            assert_eq!(draft(window, &panel), left, "{keys}");
            window.update(|window, cx| {
                let composer = panel.read(cx).composer().clone();
                composer.update(cx, |composer, cx| composer.set_value("", window, cx));
            });
        }
        cli.run(window, &mut receiver, &terminal);
        assert!(cli.sent.is_empty());
    });
    script.join().unwrap();
}

/// A program gets the words first and then all that was entered after them,
/// in one go. An Enter that ends the recording does nothing else, however long
/// it is down.
#[test]
fn a_terminal_gets_what_is_typed_behind_the_words() {
    const ECHO: (&str, &str) = ("echo", "echo hello");
    let (service, script, release) = slowly(&[ECHO, ECHO, ECHO, ECHO, ("half", "")]);
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let _directory = speech(window, &service, Some(key()), VoiceSettings::default());
        let begins = |window: &mut VisualTestContext| {
            tap(window, "alt-shift-s");
            composes(window, &view);
        };
        sent(&mut receiver);
        begins(window);
        window.simulate_keystrokes("!");
        is_at(window, &view, Phase::Writes);
        window.simulate_keystrokes("enter");
        assert!(inputs(&sent(&mut receiver)).is_empty());
        release.send(()).unwrap();
        assert_eq!(receives(window, &mut receiver), "echo hello!\r");

        // However late it is that a key begins to repeat.
        begins(window);
        down(window, "enter", false);
        is_at(window, &view, Phase::Writes);
        for _ in 0..2 {
            pass(window, 5000);
            down(window, "enter", true);
        }
        up(window, "enter");
        release.send(()).unwrap();
        assert_eq!(receives(window, &mut receiver), "echo hello");
        window.simulate_keystrokes("enter");
        assert_eq!(receives(window, &mut receiver), "\r");

        // One right after the end is not another end, although the recording
        // has not told of it yet.
        begins(window);
        update(window, &view, |w, window, cx| {
            w.finish_dictation(cx);
            let enter = Keystroke::parse("enter").unwrap();
            assert!(!w.dictation_key(&enter, None, window, cx));
        });
        window.simulate_keystrokes("enter");
        release.send(()).unwrap();
        assert_eq!(receives(window, &mut receiver), "echo hello\r");

        // Ctrl+C is for the program now, and takes back what was to come.
        begins(window);
        tap(window, "alt-shift-s");
        window.simulate_keystrokes("x ctrl-c");
        assert_eq!(receives(window, &mut receiver), "\x03");
        assert!(phase(window, &view).is_none());
        release.send(()).unwrap();

        // Without the words nothing runs. Those that had come can do.
        begins(window);
        tap(window, "alt-shift-s");
        window.simulate_keystrokes("! enter");
        release.send(()).unwrap();
        assert_eq!(receives(window, &mut receiver), "!");
        is_at(window, &view, Phase::Failed(Failure::Unreachable));
        let notice = update(window, &view, |w, _, _| w.voice_message());
        assert!(notice.unwrap().contains("so Enter and what followed"));
        click(window, "dictation-accept");
        assert_eq!(receives(window, &mut receiver), "half");
        is_over(window, &view);
    });
    script.join().unwrap();
}

/// A stop is against everything that is on its way, whatever waits for what.
#[test]
fn a_stop_takes_back_all_that_was_to_come() {
    let (release, mut wait) = mpsc::unbounded_channel::<()>();
    let (service, script) = serve(|fake| async move {
        let mut first = fake.accept().await;
        first.greet().await;
        writes(&mut first, "one").await;
        first.recording().await;
        let mut second = fake.accept().await;
        second.greet().await;
        second.recording().await;
        second.send(transcript("two")).await;
        second.rest().await;
        wait.recv().await.unwrap();
    });
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let _directory = speech(window, &service, Some(key()), VoiceSettings::default());
        sent(&mut receiver);
        tap(window, "alt-shift-s");
        composes(window, &view);
        tap(window, "alt-shift-s");
        is_at(window, &view, Phase::Writes);
        tap(window, "alt-shift-s");
        is_at(window, &view, Phase::Listens);
        tap(window, "alt-shift-s");
        until(window, "the second text", |window| {
            let has_text = |w: &mut Workspace| w.voice.dictations[1].has_text();
            update(window, &view, |w, _, _| has_text(w)).then_some(())
        });
        window.simulate_keystrokes("enter ctrl-c");
        assert_eq!(receives(window, &mut receiver), "\x03");
        assert!(phase(window, &view).is_none());
        release.send(()).unwrap();
        pass(window, 50);
        assert!(inputs(&sent(&mut receiver)).is_empty());
    });
    script.join().unwrap();
}

fn pastes(window: &mut VisualTestContext, view: &Entity<Workspace>) {
    update(window, view, |w, window, cx| {
        w.run_command(KeyCommand::Paste, window, cx)
    });
}

fn a_file() -> ExternalPaths {
    ExternalPaths(vec![std::path::PathBuf::from("/tmp/a.pdf")].into())
}

fn pastes_a_file(window: &mut VisualTestContext, view: &Entity<Workspace>) {
    window.update(|_, cx| {
        let mut item = ClipboardItem::new_string(String::new());
        item.entries.push(ClipboardEntry::ExternalPaths(a_file()));
        cx.write_to_clipboard(item);
    });
    pastes(window, view);
}

/// It has no path before it is stored.
fn pastes_a_picture(window: &mut VisualTestContext, view: &Entity<Workspace>) {
    copy_picture(window);
    pastes(window, view);
}

fn drops_a_file(window: &mut VisualTestContext, view: &Entity<Workspace>) {
    let terminal = update(window, view, |w, _, _| w.focused_terminal().unwrap());
    window.update(|_, cx| terminal.update(cx, |it, cx| it.dropped(&a_file(), cx)));
}

/// The path of a file is there at once, and that of a picture once it is
/// stored. The next dictation can be there before the text of the first.
#[test]
fn no_line_runs_without_the_file_that_was_pasted_into_it() {
    type Gives = fn(&mut VisualTestContext, &Entity<Workspace>);
    for (gives, speaks_on, expected) in [
        (pastes_a_file as Gives, false, "echo /tmp/a.pdf\r"),
        (drops_a_file, false, "echo /tmp/a.pdf\r"),
        (pastes_a_picture, false, "echo "),
        (pastes_a_file, true, "echo /tmp/a.pdf two\r"),
        (pastes_a_picture, true, "echo  two"),
    ] {
        let (release, mut wait) = mpsc::unbounded_channel::<()>();
        let (service, script) = serve(move |fake| async move {
            let mut first = fake.accept().await;
            first.greet().await;
            writes(&mut first, "echo").await;
            first.recording().await;
            if speaks_on {
                let mut second = fake.accept().await;
                second.greet().await;
                second.recording().await;
                second.send(transcript("two")).await;
                second.rest().await;
            }
            wait.recv().await.unwrap();
            first.send(transcript("echo")).await;
            first.rest().await;
        });
        with_view(|window, view| {
            let mut receiver = setup(window, &view, attached_model());
            let _directory = speech(window, &service, Some(key()), VoiceSettings::default());
            sent(&mut receiver);
            tap(window, "alt-shift-s");
            composes(window, &view);
            tap(window, "alt-shift-s");
            window.simulate_keystrokes("space");
            gives(window, &view);
            if speaks_on {
                window.simulate_keystrokes("space");
                tap(window, "alt-shift-s");
                is_at(window, &view, Phase::Listens);
                tap(window, "alt-shift-s");
                until(window, "the second text", |window| {
                    let has_text = |w: &mut Workspace| w.voice.dictations[1].has_text();
                    update(window, &view, |w, _, _| has_text(w)).then_some(())
                });
            }
            window.simulate_keystrokes("enter");
            release.send(()).unwrap();
            is_over(window, &view);
            pass(window, 50);
            let text = String::from_utf8(inputs(&sent(&mut receiver)).concat()).unwrap();
            assert_eq!(text, expected);
        });
        script.join().unwrap();
    }
}

/// Something before it has failed, so the user has the last word about the
/// line. The next one is whole again.
#[test]
fn no_enter_that_has_waited_runs_a_line_with_a_gap() {
    const ECHO: (&str, &str) = ("echo", "echo hello");
    let (service, script, release) = slowly(&[("half", ""), ECHO, ECHO, ECHO, ECHO, ECHO, ECHO]);
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let _directory = speech(window, &service, Some(key()), VoiceSettings::default());
        let speaks = |window: &mut VisualTestContext| {
            tap(window, "alt-shift-s");
            composes(window, &view);
            tap(window, "alt-shift-s");
        };
        let is_told = |window: &mut VisualTestContext| {
            let notice = update(window, &view, |w, _, _| w.voice_message());
            notice.is_some_and(|notice| notice.contains("so Enter and what"))
        };
        // Its first words can still come.
        speaks(window);
        release.send(()).unwrap();
        is_at(window, &view, Phase::Failed(Failure::Unreachable));
        sent(&mut receiver);
        for expected in ["echo hello", "echo hello\r"] {
            speaks(window);
            window.simulate_keystrokes("enter");
            release.send(()).unwrap();
            assert_eq!(receives(window, &mut receiver), expected);
            assert_eq!(is_told(window), !expected.ends_with('\r'));
            update(window, &view, |w, _, _| w.voice.notice = None);
            window.simulate_keystrokes("enter");
            assert_eq!(receives(window, &mut receiver), "\r");
        }

        // A picture that is not stored has no path.
        pastes_a_picture(window, &view);
        let sent = sent(&mut receiver);
        let stores = sent.iter().find_map(|it| match it.kind() {
            Command::StoreFiles { request_id, .. } => Some((it.source_token()?, *request_id)),
            _ => None,
        });
        let (source, request_id) = stores.unwrap();
        for (is_failed, expected) in [(true, "echo hello"), (false, "echo hello\r")] {
            speaks(window);
            window.simulate_keystrokes("enter");
            if is_failed {
                update(window, &view, |w, window, cx| {
                    let reason = "disk full".into();
                    let failed = FileUpdate::StoreFailed {
                        source,
                        request_id,
                        reason,
                        needs_update: false,
                    };
                    w.file_update(failed, window, cx)
                });
            }
            release.send(()).unwrap();
            assert_eq!(receives(window, &mut receiver), expected);
            assert_eq!(is_told(window), is_failed);
            update(window, &view, |w, _, _| w.voice.notice = None);
            window.simulate_keystrokes("ctrl-c");
            assert_eq!(receives(window, &mut receiver), "\x03");
        }

        // One for a host waits for the user, and the words get before it.
        for (is_asked, expected) in [(true, "echo hello"), (false, " echo hello")] {
            update(window, &view, |w, _, _| {
                let its = w.panes.values().next().unwrap();
                let target = StoreTarget::Terminal {
                    route: its.route.clone(),
                    terminal: its.terminal.downgrade(),
                };
                w.file_drops.clear();
                if is_asked {
                    let asked = (Vec::new(), target, None);
                    w.file_drops.insert(uuid::Uuid::new_v4(), asked);
                }
            });
            speaks(window);
            window.simulate_keystrokes("enter");
            release.send(()).unwrap();
            assert_eq!(receives(window, &mut receiver), expected);
            assert!(is_told(window), "also when the file is there by now");
        }
    });
    script.join().unwrap();
}

/// The chat around it decides about everything that is entered there.
#[test]
fn a_terminal_inside_a_chat_takes_no_words() {
    const ECHO: (&str, &str) = ("echo", "echo hello");
    let (service, script, release) = slowly(&[ECHO, ECHO, ECHO]);
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let _directory = speech(window, &service, Some(key()), VoiceSettings::default());
        let terminal = update(window, &view, |w, _, _| w.focused_terminal().unwrap());
        let is_inside = |window: &mut VisualTestContext, is_inside: bool| {
            let room = is_inside.then_some(px(300.));
            window.update(|_, cx| terminal.update(cx, |it, cx| it.set_inset(room, cx)));
        };
        is_inside(window, true);
        tap(window, "alt-shift-s");
        assert!(phase(window, &view).is_none());
        let notice = update(window, &view, |w, _, _| w.voice_message());
        assert!(notice.unwrap().contains("does not answer here"));

        // It can also get there while the text is on its way, and be back
        // before that comes. What it asks then is something else.
        for is_back in [false, true] {
            is_inside(window, false);
            tap(window, "alt-shift-s");
            composes(window, &view);
            tap(window, "alt-shift-s");
            window.simulate_keystrokes("! enter");
            is_inside(window, true);
            is_inside(window, !is_back);
            sent(&mut receiver);
            release.send(()).unwrap();
            is_at(window, &view, Phase::Homeless("echo hello".into()));
            assert!(inputs(&sent(&mut receiver)).is_empty());
            let notice = update(window, &view, |w, _, _| w.voice_message());
            assert!(notice.unwrap().contains("did not get what you entered"));
            click(window, "dictation-discard");
            is_over(window, &view);
        }
        // What is spoken after that does not make up for it.
        tap(window, "alt-shift-s");
        composes(window, &view);
        tap(window, "alt-shift-s");
        window.simulate_keystrokes("enter");
        release.send(()).unwrap();
        assert_eq!(receives(window, &mut receiver), "echo hello");
        window.simulate_keystrokes("x");
        assert_eq!(receives(window, &mut receiver), "x");
    });
    script.join().unwrap();
}

/// Its Screen goes to another window, for example, where nothing would tell of
/// the words.
#[test]
fn a_terminal_that_leaves_the_window_is_lost_to_the_words() {
    let (service, script, release) = slowly(&[("echo", "echo hello")]);
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let _directory = speech(window, &service, Some(key()), VoiceSettings::default());
        tap(window, "alt-shift-s");
        composes(window, &view);
        tap(window, "alt-shift-s");
        window.simulate_keystrokes("! enter");
        update(window, &view, |w, window, cx| {
            w.reconcile(attached_model(), window, cx)
        });
        let notice = update(window, &view, |w, _, _| w.voice_message());
        assert!(notice.unwrap().contains("did not get what you entered"));
        release.send(()).unwrap();
        is_at(window, &view, Phase::Homeless("echo hello".into()));
        assert!(inputs(&sent(&mut receiver)).is_empty());
    });
    script.join().unwrap();
}

/// The program takes no input at the moment, and an Enter alone would run
/// whatever stands there.
#[test]
fn words_that_a_terminal_does_not_take_are_for_the_clipboard() {
    let (service, script, release) = slowly(&[("echo", "echo hello")]);
    with_view(|window, view| {
        let _receiver = setup(window, &view, attached_model());
        let _directory = speech(window, &service, Some(key()), VoiceSettings::default());
        tap(window, "alt-shift-s");
        composes(window, &view);
        tap(window, "alt-shift-s");
        window.simulate_keystrokes("enter");
        let tried = Rc::new(RefCell::new(Vec::new()));
        update(window, &view, |w, _, cx| {
            let (terminal, tried) = (w.focused_terminal().unwrap(), tried.clone());
            let commands = move |command| {
                let mut tried = tried.borrow_mut();
                if let terminal::Command::Input { bytes, .. } = command {
                    tried.push(bytes);
                }
                match tried.len() {
                    1 => Err("The queue is full.".into()),
                    _ => Ok(()),
                }
            };
            terminal.update(cx, |terminal, _| terminal.replace_commands(commands));
        });
        release.send(()).unwrap();
        is_at(window, &view, Phase::Homeless("echo hello".into()));
        assert_eq!(*tried.borrow(), [b"echo hello"]);
    });
    script.join().unwrap();
}

/// Whatever is on its way into a composer is not sent before it is final.
#[test]
fn a_message_waits_for_its_words() {
    let (service, script, release) =
        slowly(&[("", "hello"), ("Mach", "Mach weiter."), ("half", "")]);
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let mut cli = Cli::default();
        let (panel, terminal, _requests) = open_chat(window, &view, &mut receiver, &mut cli);
        let _directory = speech(window, &service, Some(key()), VoiceSettings::default());
        // The words belong where the user was when they spoke.
        tap(window, "alt-shift-s");
        is_at(window, &view, Phase::Listens);
        window.simulate_keystrokes("!");
        is_at(window, &view, Phase::Writes);
        release.send(()).unwrap();
        has_words(window, &panel, "hello!");

        // Every way to send waits.
        tap(window, "alt-shift-s");
        has_words(window, &panel, "hello! Mach");
        tap(window, "alt-shift-s");
        is_at(window, &view, Phase::Writes);
        let sends = |window: &mut VisualTestContext| {
            let chat = window.update(|_, cx| panel.read(cx).composer_for().cloned());
            update(window, &view, |w, _, _| {
                w.dictated_into(panel.entity_id(), chat.as_ref())
            })
        };
        assert_eq!(sends(window).map(|(_, it)| it), Some(Dictated::Writes));
        window.simulate_keystrokes("secondary-enter");
        assert_eq!(sends(window).map(|(_, it)| it), Some(Dictated::Sends));
        cli.run(window, &mut receiver, &terminal);
        assert!(cli.sent.is_empty());
        release.send(()).unwrap();
        until(window, "the message", |window| {
            cli.run(window, &mut receiver, &terminal);
            (!cli.sent.is_empty()).then_some(())
        });
        assert_eq!(cli.sent, ["hello! Mach weiter."]);

        // Words that are not final are no part of a message.
        cli.sent.clear();
        tap(window, "alt-shift-s");
        has_words(window, &panel, "half");
        tap(window, "alt-shift-s");
        release.send(()).unwrap();
        is_at(window, &view, Phase::Failed(Failure::Unreachable));
        assert_eq!(draft(window, &panel), "");
        window.simulate_keystrokes("enter");
        cli.run(window, &mut receiver, &terminal);
        assert!(cli.sent.is_empty());
        click(window, "dictation-accept");
        assert_eq!(draft(window, &panel), "half");
    });
    script.join().unwrap();
}

/// What the user puts there instead is another message, and nobody has sent
/// that.
#[test]
fn a_message_that_was_changed_waits_for_its_user() {
    let (service, script, release) = slowly(&[("", "hello"), ("echo", "echo")]);
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let mut cli = Cli::default();
        let (panel, terminal, _requests) = open_chat(window, &view, &mut receiver, &mut cli);
        let _directory = speech(window, &service, Some(key()), VoiceSettings::default());
        // A paste can begin like what it takes the place of.
        window.simulate_input("test");
        window.simulate_keystrokes("secondary-a");
        tap(window, "alt-shift-s");
        is_at(window, &view, Phase::Listens);
        window.update(|_, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string("testing".into()));
        });
        window.simulate_keystrokes("secondary-v");
        is_at(window, &view, Phase::Writes);
        release.send(()).unwrap();
        has_words(window, &panel, "hello testing");

        window.simulate_keystrokes("secondary-a backspace");
        tap(window, "alt-shift-s");
        has_words(window, &panel, "echo");
        click(window, "agent-send");
        is_at(window, &view, Phase::Writes);
        window.simulate_keystrokes("secondary-a backspace");
        window.simulate_input("private");
        let notice = update(window, &view, |w, _, _| w.voice_message());
        assert!(notice.unwrap().contains("not sent"));
        release.send(()).unwrap();
        is_over(window, &view);
        cli.run(window, &mut receiver, &terminal);
        assert!(cli.sent.is_empty());
        assert_eq!(draft(window, &panel), "private");
    });
    script.join().unwrap();
}

/// The composer does not tell of every change by itself.
#[test]
fn a_message_that_changes_without_a_key_is_not_sent_either() {
    use gpui_kit::EntityInputHandler as _;
    const ECHO: (&str, &str) = ("echo", "echo hello");
    let (service, script, release) = slowly(&[ECHO, ECHO]);
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let mut cli = Cli::default();
        let (panel, terminal, _requests) = open_chat(window, &view, &mut receiver, &mut cli);
        let _directory = speech(window, &service, Some(key()), VoiceSettings::default());
        let is_kept = |window: &mut VisualTestContext, draft_then: &str| {
            release.send(()).unwrap();
            is_over(window, &view);
            pass(window, 50);
            assert_eq!(draft(window, &panel), draft_then);
            let notice = update(window, &view, |w, _, _| w.voice_message());
            assert!(notice.unwrap().contains("not sent"));
        };
        // What an input method has under way is not in the message yet.
        tap(window, "alt-shift-s");
        has_words(window, &panel, "echo");
        click(window, "agent-send");
        window.simulate_keystrokes("right");
        window.update(|window, cx| {
            let composer = panel.read(cx).composer().clone();
            composer.update(cx, |composer, cx| {
                composer.replace_and_mark_text_in_range(None, "秘密", None, window, cx);
            });
        });
        is_kept(window, "echo hello 秘密");

        window.simulate_keystrokes("secondary-a backspace");
        for _ in 0..2 {
            copy_picture(window);
            window.simulate_keystrokes("secondary-v");
            pass(window, 0);
        }
        tap(window, "alt-shift-s");
        has_words(window, &panel, "[Image #1] [Image #2] echo");
        click(window, "agent-send");
        click(window, "agent-remove-image");
        is_kept(window, "[Image #1] echo hello");
        cli.run(window, &mut receiver, &terminal);
        assert!(cli.sent.is_empty());
    });
    script.join().unwrap();
}

/// The chat asks the window to store the pictures of a message.
#[test]
fn a_message_with_a_picture_waits_for_its_words_as_well() {
    let (service, script, release) = slowly(&[("Schau", "Schau mal.")]);
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let mut cli = Cli::default();
        let (panel, _terminal, _requests) = open_chat(window, &view, &mut receiver, &mut cli);
        let _directory = speech(window, &service, Some(key()), VoiceSettings::default());
        copy_picture(window);
        window.simulate_keystrokes("secondary-v");
        pass(window, 0);
        assert_eq!(draft(window, &panel), "[Image #1] ");
        tap(window, "alt-shift-s");
        has_words(window, &panel, "[Image #1] Schau");
        click(window, "agent-send");
        sent(&mut receiver);
        release.send(()).unwrap();
        until(window, "the picture on its way", |_| {
            let commands = sent(&mut receiver);
            let stores = |it: &WorkerCommand| matches!(it.kind(), Command::StoreFiles { .. });
            commands.iter().any(stores).then_some(())
        });
    });
    script.join().unwrap();
}

/// Whoever speaks on after the send button begins the next message.
#[test]
fn the_next_dictation_is_no_part_of_the_message_before() {
    let (service, script, release) = slowly(&[("Eins", "Eins."), ("Zwei", "Zwei.")]);
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let mut cli = Cli::default();
        let (panel, terminal, _requests) = open_chat(window, &view, &mut receiver, &mut cli);
        let _directory = speech(window, &service, Some(key()), VoiceSettings::default());
        tap(window, "alt-shift-s");
        has_words(window, &panel, "Eins");
        click(window, "agent-send");
        is_at(window, &view, Phase::Writes);
        tap(window, "alt-shift-s");
        is_at(window, &view, Phase::Listens);
        release.send(()).unwrap();
        until(window, "the message", |window| {
            cli.run(window, &mut receiver, &terminal);
            (!cli.sent.is_empty()).then_some(())
        });
        assert_eq!(cli.sent, ["Eins."]);
        assert!(update(window, &view, |w, _, _| w.is_dictating()));
        has_words(window, &panel, "Zwei");
        tap(window, "alt-shift-s");
        release.send(()).unwrap();
        has_words(window, &panel, "Zwei.");
    });
    script.join().unwrap();
}

/// The chat shows another conversation by the time the text is there. That one
/// keeps its draft, and nothing is sent.
#[test]
fn a_message_goes_to_no_other_conversation() {
    let (service, script, release) = slowly(&[("echo", "echo hello")]);
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let mut cli = Cli::default();
        let (panel, terminal, _requests) = open_chat(window, &view, &mut receiver, &mut cli);
        let _directory = speech(window, &service, Some(key()), VoiceSettings::default());
        let shows = |window: &mut VisualTestContext, id: &str| {
            window.update(|window, cx| {
                let change = |frame: &mut Frame| at_conversation(frame, id);
                panel.update(cx, |panel, cx| panel.frame_fixture(change, window, cx));
            });
            pass(window, 100);
        };
        shows(window, "other");
        window.simulate_input("private draft");
        shows(window, "test");
        assert_eq!(draft(window, &panel), "");
        tap(window, "alt-shift-s");
        has_words(window, &panel, "echo");
        click(window, "agent-send");
        is_at(window, &view, Phase::Writes);
        shows(window, "other");
        // It is not this composer that waits for words.
        assert!(window.debug_bounds("agent-dictation").is_none());
        assert!(window.debug_bounds("dictation").is_some());
        release.send(()).unwrap();
        is_over(window, &view);
        let notice = update(window, &view, |w, _, _| w.voice_message());
        assert!(notice.unwrap().contains("Nothing was sent"));
        cli.run(window, &mut receiver, &terminal);
        assert!(cli.sent.is_empty());
        assert_eq!(draft(window, &panel), "private draft");
        shows(window, "test");
        assert_eq!(draft(window, &panel), "echo hello");
    });
    script.join().unwrap();
}

/// The system can ask the user for its store, and by then they are elsewhere.
#[test]
fn no_microphone_opens_behind_another_window() {
    with_view(|window, view| {
        let _receiver = setup(window, &view, attached_model());
        let directory = tempfile::tempdir().unwrap();
        let file = || VoiceFile::open(directory.path().join("voice.json"));
        let nobody = Service::local(9);
        for has_left in [true, false] {
            window.update(|_, cx| Voice::fixture(nobody.clone(), Stored::Unknown, file(), cx));
            update(window, &view, |w, window, cx| {
                w.toggle_dictation(window, cx);
                assert!(w.is_dictating());
                if has_left {
                    w.voice_window_left(cx);
                }
            });
            pass(window, 100);
            assert!(phase(window, &view).is_none());
            // Nobody has stored a key, which leads to its page.
            assert_eq!(window.debug_bounds("voice-key-save").is_none(), has_left);
        }
    });
}

/// A button of the window has the keyboard. The user means the terminal that
/// they see.
#[test]
fn without_a_place_the_active_pane_takes_the_words() {
    let (service, script, release) = slowly(&[("ls", "ls")]);
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let _directory = speech(window, &service, Some(key()), VoiceSettings::default());
        update(window, &view, |w, window, cx| {
            w.settings_trigger.focus(window, cx)
        });
        pass(window, 0);
        sent(&mut receiver);
        tap(window, "alt-shift-s");
        composes(window, &view);
        window.simulate_keystrokes("enter");
        release.send(()).unwrap();
        assert_eq!(receives(window, &mut receiver), "ls");
    });
    script.join().unwrap();
}

/// The user has gone on to another Screen, where the window still shows the
/// microphone.
#[test]
fn the_text_finds_the_chat_that_it_was_spoken_for() {
    let (service, script) = serve(|fake| async move {
        let mut session = fake.accept().await;
        session.greet().await;
        writes(&mut session, "Wie ist").await;
        session.recording().await;
        session.send(transcript("Wie ist der Stand?")).await;
        session.rest().await;
    });
    with_view(|window, view| {
        let mut receiver = setup(window, &view, two_screens());
        let mut cli = Cli::default();
        let (panel, terminal, _requests) = open_chat(window, &view, &mut receiver, &mut cli);
        let _directory = speech(window, &service, Some(key()), VoiceSettings::default());
        tap(window, "alt-shift-s");
        until(window, "the first words", |window| {
            (draft(window, &panel) == "Wie ist").then_some(())
        });
        assert!(window.debug_bounds("dictation").is_none());
        shows_second(window, &view);
        click(window, "dictation-stop");
        until(window, "the text", |window| {
            (draft(window, &panel) == "Wie ist der Stand?").then_some(())
        });
        assert!(inputs(&sent(&mut receiver)).is_empty());
        cli.run(window, &mut receiver, &terminal);
        assert!(cli.sent.is_empty());
    });
    script.join().unwrap();
}

#[test]
fn a_text_whose_terminal_has_gone_is_for_the_clipboard() {
    for is_closed in [true, false] {
        let (service, script) = serve(|fake| async move {
            let mut session = fake.accept().await;
            session.greet().await;
            writes(&mut session, "git").await;
            session.recording().await;
            session.send(transcript("git status")).await;
            session.rest().await;
        });
        with_view(|window, view| {
            let mut receiver = setup(window, &view, two_screens());
            let _directory = speech(window, &service, Some(key()), VoiceSettings::default());
            tap(window, "alt-shift-s");
            composes(window, &view);
            update(window, &view, |w, window, cx| match is_closed {
                true => {
                    let mut model = w.model.clone().unwrap();
                    let left = [("second", "Second")];
                    model.ui_test_screen_order_fixture(&left, None).unwrap();
                    w.reconcile(model, window, cx);
                }
                // Its host has gone away.
                false => {
                    let terminal = w.focused_terminal().unwrap();
                    terminal.update(cx, |terminal, cx| terminal.lose(cx));
                }
            });
            // Nobody speaks there any more, so the microphone closes.
            click(window, "dictation-copy");
            let copied = window.update(|_, cx| cx.read_from_clipboard()).unwrap();
            assert_eq!(copied.text().as_deref(), Some("git status"));
            assert!(phase(window, &view).is_none());
            assert!(inputs(&sent(&mut receiver)).is_empty());
        });
        script.join().unwrap();
    }
}

/// What breaks while the user speaks is sent again at the end, and after that
/// when they want. A program that wants pastes in brackets gets one.
#[test]
fn a_dictation_that_has_failed_is_sent_again() {
    let (service, script) = serve(|fake| async move {
        let mut session = fake.accept().await;
        session.greet().await;
        writes(&mut session, "git").await;
        drop(session);
        fake.refuse(503, "").await;
        let mut session = fake.accept().await;
        session.greet().await;
        assert!(session.recording().await.0 >= pcm::samples(200));
        session.send(transcript("git status")).await;
        session.rest().await;
    });
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let _directory = speech(window, &service, Some(key()), VoiceSettings::default());
        update(window, &view, |w, _, cx| {
            let terminal = w.focused_terminal().unwrap();
            terminal.update(cx, |t, cx| t.feed(b"\x1b[?2004h", false, cx));
        });
        sent(&mut receiver);
        tap(window, "alt-shift-s");
        fails(window, &view, Failure::Unreachable);
        click(window, "dictation-retry");
        let text = receives(window, &mut receiver);
        assert_eq!(text, "\x1b[200~git status\x1b[201~");
    });
    script.join().unwrap();
}

/// The recording outlasts a key that the service refuses.
#[test]
fn another_key_is_another_attempt() {
    const OTHER: &str = "sk-other-0123456789abcdef";
    let (service, script) = serve(|fake| async move {
        fake.refuse(401, "{}").await;
        fake.refuse(401, "{}").await;
        // The page checks the other one.
        let mut session = fake.accept().await;
        session.send(json!({"type": "session.created"})).await;
        session.rest().await;
        let mut session = fake.accept().await;
        assert_eq!(session.authorization, format!("Bearer {OTHER}"));
        session.greet().await;
        session.recording().await;
        session.send(transcript("ls")).await;
        session.rest().await;
    });
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let _directory = speech(window, &service, Some(key()), VoiceSettings::default());
        window.simulate_resize(size(px(1200.), px(1600.)));
        sent(&mut receiver);
        tap(window, "alt-shift-s");
        fails(window, &view, Failure::Key);
        click(window, "dictation-settings");
        click(window, "voice-key-remove");
        update(window, &view, |w, window, cx| w.show_voice_page(window, cx));
        pass(window, 0);
        window.simulate_input(OTHER);
        click(window, "voice-key-save");
        until(window, "the key", |window| {
            window.debug_bounds("voice-key-remove").map(|_| ())
        });
        click(window, "dictation-retry");
        assert_eq!(receives(window, &mut receiver), "ls");
        assert!(phase(window, &view).is_none());
    });
    script.join().unwrap();
}

/// Whoever speaks on at once loses nothing, and the order stays.
#[test]
fn a_second_dictation_waits_for_the_text_of_the_first() {
    let (service, script) = serve(|fake| async move {
        let mut first = fake.accept().await;
        first.greet().await;
        writes(&mut first, "Eins").await;
        first.recording().await;
        let mut second = fake.accept().await;
        second.greet().await;
        writes(&mut second, "zwei").await;
        second.recording().await;
        second.send(transcript("Zwei.")).await;
        second.rest().await;
        first.send(transcript("Eins.")).await;
        first.rest().await;
    });
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let _directory = speech(window, &service, Some(key()), VoiceSettings::default());
        sent(&mut receiver);
        tap(window, "alt-shift-s");
        composes(window, &view);
        tap(window, "alt-shift-s");
        until(window, "the end of the first", |window| {
            (phase(window, &view) == Some(Phase::Writes)).then_some(())
        });
        tap(window, "alt-shift-s");
        until(window, "the second", |window| {
            (phase(window, &view) == Some(Phase::Listens)).then_some(())
        });
        tap(window, "alt-shift-s");
        let mut text = String::new();
        while !text.contains("Zwei") {
            text += &receives(window, &mut receiver);
        }
        assert_eq!(text, "Eins. Zwei.");
        assert!(phase(window, &view).is_none());
    });
    script.join().unwrap();
}

#[test]
fn another_microphone_than_the_chosen_one_is_named() {
    with_view(|window, view| {
        let _receiver = setup(window, &view, attached_model());
        // It answers nothing: a refusal would be told in place of the microphone.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let silent = Service::local(listener.local_addr().unwrap().port());
        for (microphone, is_told) in [("hum", false), ("headset", true)] {
            let settings = VoiceSettings {
                microphone: Some(microphone.into()),
                ..VoiceSettings::default()
            };
            let _directory = speech(window, &silent, Some(key()), settings);
            tap(window, "alt-shift-s");
            until(window, "the microphone", |window| {
                (phase(window, &view) == Some(Phase::Listens)).then_some(())
            });
            let notice = update(window, &view, |w, _, _| w.voice_message());
            let names_it = |notice: &String| notice.contains("microphone");
            assert_eq!(notice.as_ref().is_some_and(names_it), is_told, "{notice:?}");
            window.simulate_keystrokes("escape");
        }
    });
}

/// No release of a held key arrives behind another window, and nobody expects
/// to be heard there.
#[test]
fn whoever_leaves_the_window_closes_the_microphone() {
    let (service, script) = serve(|fake| async move {
        let mut session = fake.accept().await;
        session.greet().await;
        writes(&mut session, "ls").await;
        session.recording().await;
        session.send(transcript("ls")).await;
        session.rest().await;
    });
    with_view(|window, view| {
        let mut receiver = setup(window, &view, attached_model());
        let _directory = speech(window, &service, Some(key()), VoiceSettings::default());
        window.update(|window, _| window.activate_window());
        pass(window, 0);
        sent(&mut receiver);
        down(window, "alt-shift-s", false);
        composes(window, &view);
        down(window, "alt-shift-s", true);
        pass(window, 1000);
        window.deactivate_window();
        let text = receives(window, &mut receiver);
        assert_eq!(text, "ls", "the repeated key is no input");
        assert!(phase(window, &view).is_none());
    });
    script.join().unwrap();
}

/// It also has the settings that were changed in the first one.
#[test]
fn a_second_window_takes_the_microphone_over() {
    let (service, script) = serve(|fake| async move {
        let names = |settings: serde_json::Value| {
            settings["audio"]["input"]["transcription"]["keywords"].clone()
        };
        let mut first = fake.accept().await;
        assert!(!names(first.greet().await).is_null());
        writes(&mut first, "eins").await;
        // The other window begins, and that is the end of this one.
        first.recording().await;
        first.send(transcript("eins")).await;
        let mut second = fake.accept().await;
        assert!(names(second.greet().await).is_null());
        writes(&mut second, "zwei").await;
        second.recording().await;
        second.send(transcript("zwei")).await;
        second.rest().await;
    });
    let (app, _commands) = two_windows();
    let mut windows = [WindowId::FIRST, SECOND].map(|id| {
        let found = app.update(|cx| Windows::ui_test_window(id, cx));
        let (handle, view) = found.expect("an open window");
        (VisualTestContext::from_window(handle, &app), view)
    });
    let _directory = speech(
        &mut windows[0].0,
        &service,
        Some(key()),
        VoiceSettings::default(),
    );
    for (window, view) in &mut windows {
        update(window, view, |w, window, cx| w.focus_current(window, cx));
        tap(window, "alt-shift-s");
        composes(window, view);
        window.simulate_resize(size(px(1200.), px(1600.)));
        if window.update(|_, cx| Voice::settings(cx).names) {
            update(window, view, |w, window, cx| w.show_voice_page(window, cx));
            click(window, "voice-names");
        }
    }
    let [(first, view), (second, other)] = &mut windows;
    assert!(!update(first, view, |w, _, _| w.is_dictating()));
    assert!(update(second, other, |w, _, _| w.is_dictating()));
    tap(second, "alt-shift-s");
    assert!(!update(second, other, |w, _, _| w.is_dictating()));
    until(second, "the end", |window| {
        (phase(window, other) != Some(Phase::Writes)).then_some(())
    });
    script.join().unwrap();
}

/// One that the service refuses is not kept, and no page shows one again.
#[test]
fn a_key_is_checked_before_it_is_kept() {
    let (service, script) = serve(|fake| async move {
        let quotes = json!({"error": {"message": format!("Wrong key {KEY}")}});
        fake.refuse(401, &quotes.to_string()).await;
        let mut session = fake.accept().await;
        assert_eq!(session.authorization, format!("Bearer {KEY}"));
        session.send(json!({"type": "session.created"})).await;
        session.rest().await;
    });
    with_view(|window, view| {
        let _receiver = setup(window, &view, attached_model());
        let _directory = speech(window, &service, None, VoiceSettings::default());
        window.simulate_resize(size(px(1200.), px(1600.)));
        update(window, &view, |w, window, cx| w.show_voice_page(window, cx));
        pass(window, 0);
        window.simulate_input(KEY);
        click(window, "voice-key-save");
        until(window, "the refusal", |window| {
            window.debug_bounds("voice-key-bad").map(|_| ())
        });
        assert!(window.update(|_, cx| Voice::key(cx)).is_none());
        click(window, "voice-key-save");
        until(window, "the key", |window| {
            window.debug_bounds("voice-key-remove").map(|_| ())
        });
        assert_eq!(window.update(|_, cx| Voice::key(cx)), Some(key()));
        click(window, "voice-key-remove");
        until(window, "the field", |window| {
            window.debug_bounds("voice-key-save").map(|_| ())
        });
        assert!(window.update(|_, cx| Voice::key(cx)).is_none());
    });
    script.join().unwrap();
}

/// Only what the service reports is added up, and only for whoever wants that.
#[test]
fn costs_are_added_up_once_the_user_turns_that_on() {
    for costs in [false, true] {
        let (service, script) = serve(|fake| async move {
            let mut session = fake.accept().await;
            session.greet().await;
            session.recording().await;
            let mut text = transcript("Mach weiter.");
            text["usage"] = json!({"type": "duration", "seconds": 120});
            session.send(text).await;
            session.rest().await;
        });
        with_view(|window, view| {
            let _receiver = setup(window, &view, attached_model());
            let settings = VoiceSettings {
                costs,
                ..VoiceSettings::default()
            };
            let directory = speech(window, &service, Some(key()), settings);
            tap(window, "alt-shift-s");
            pass(window, 400);
            tap(window, "alt-shift-s");
            is_over(window, &view);
            pass(window, 100);
            let cost = window.update(|_, cx| {
                let today = crate::voice::today();
                Voice::costs(cx).cost(splitty_voice::costs::Item::Dictation, &today)
            });
            let expected = if costs { 0.034 } else { 0. };
            assert!((cost.dollars - expected).abs() < 1e-9, "{cost:?}");
            let file = directory.path().join("voice-costs.json");
            assert_eq!(file.exists(), costs);
        });
        script.join().unwrap();
    }
}
