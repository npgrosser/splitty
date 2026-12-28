//! Which output of a terminal costs a frame, and what a frame draws again.
use super::{
    chrome::view_tests::with_view,
    command_tests::{
        attached_model, model, no_floats, open_chat, press, setup, side_by_side, update, Cli,
    },
    *,
};
use crate::terminal::surface::TOGETHER;
use gpui_kit::VisualTestContext;
use std::cell::Cell;

thread_local! {
    static FRAMES: Cell<usize> = const { Cell::new(0) };
}

/// Every frame lays out the workspace.
pub(super) fn note_frame() {
    FRAMES.set(FRAMES.get() + 1);
}

pub(super) fn drawn() -> usize {
    FRAMES.get()
}

/// How many frames it takes to `run` this. A test window draws as soon as
/// something asks for it.
fn frames(window: &mut VisualTestContext, run: impl FnOnce(&mut VisualTestContext)) -> usize {
    window.run_until_parked();
    let before = drawn();
    run(window);
    window.run_until_parked();
    drawn() - before
}

/// Somebody works in the window, and no panel moves: that would change the
/// size of the panes with each frame.
fn still(window: &mut VisualTestContext) {
    window.update(|window, cx| {
        cx.set_reduce_motion(true);
        window.activate_window();
    });
}

/// Time goes by, and nothing is drawn that did not ask for it.
fn wait(window: &mut VisualTestContext, millis: u64) {
    let time = std::time::Duration::from_millis(millis);
    window.executor().advance_clock(time);
    window.run_until_parked();
}

fn feed(window: &mut VisualTestContext, terminal: &Entity<Terminal>, text: &str) {
    window.update(|_, cx| terminal.update(cx, |t, cx| t.feed(text.as_bytes(), false, cx)));
}

fn terminal(
    window: &mut VisualTestContext,
    view: &Entity<Workspace>,
    pane: &str,
) -> Entity<Terminal> {
    update(window, view, |workspace, _, _| {
        let mut panes = workspace.panes.iter();
        let (_, view) = panes.find(|(key, _)| key.pane_id() == pane).unwrap();
        view.terminal.clone()
    })
}

/// How often it was painted, and whether that is what it has now.
fn painted(window: &mut VisualTestContext, terminal: &Entity<Terminal>) -> (usize, bool) {
    window.update(|_, cx| {
        let terminal = terminal.read(cx);
        (terminal.frames, terminal.painted_current())
    })
}

/// Pass the instant at which all terminals show their output, and stop well
/// before the next one.
fn next_instant(window: &mut VisualTestContext) {
    let now = window.executor().now();
    let rest = crate::terminal::surface::until_next(TOGETHER, now);
    window.executor().advance_clock(rest + TOGETHER / 8);
    window.run_until_parked();
}

#[core::prelude::v1::test]
fn output_that_nobody_sees_draws_nothing() {
    with_view(|window, view| {
        still(window);
        let slot = |id: &str, panes: [&str; 2]| serde_json::json!({"type":"slot","id":id,"paneIds":panes,"activePaneId":panes[0]});
        let root = slot("slot", ["p0", "p1"]);
        let _commands = setup(window, &view, model(root, no_floats(), &["p0", "p1"], "p0"));
        let hidden = terminal(window, &view, "p1");
        let shown = terminal(window, &view, "p0");
        for terminal in [&shown, &hidden] {
            feed(window, terminal, "ready");
        }
        wait(window, 1000);
        let work = |window: &mut VisualTestContext| {
            for step in 0..20 {
                feed(window, &hidden, &format!("\r\nstep {step}"));
                wait(window, 50);
            }
        };
        assert_eq!(frames(window, work), 0);
        let before = painted(window, &hidden);
        assert!(!before.1);
        update(window, &view, |workspace, window, cx| {
            workspace.select("p1", window, cx)
        });
        window.run_until_parked();
        assert!(painted(window, &hidden).1, "it is up to date in sight");
    });
}

/// The chat asks its terminal for this and that whenever it is drawn.
#[core::prelude::v1::test]
fn output_behind_a_chat_draws_nothing_and_reaches_the_chat() {
    with_view(|window, view| {
        still(window);
        let mut commands = setup(window, &view, attached_model());
        let mut cli = Cli::default();
        let (_panel, terminal, _requests) = open_chat(window, &view, &mut commands, &mut cli);
        assert!(window.debug_bounds("agent-panel").is_some());
        for _ in 0..20 {
            wait(window, 200);
        }
        let work = |window: &mut VisualTestContext| {
            for step in 0..20 {
                feed(
                    window,
                    &terminal,
                    &format!("\x1b7\x1b[9;1Hstep {step}\x1b8"),
                );
                wait(window, 50);
            }
        };
        assert_eq!(frames(window, work), 0);
        assert!(window.debug_bounds("agent-terminal").is_none());
        cli.dialog = Some("Do you want to proceed?");
        cli.paint(window, &terminal);
        for _ in 0..3 {
            wait(window, 200);
        }
        assert!(window.debug_bounds("agent-terminal").is_some());
        assert!(painted(window, &terminal).1);
    });
}

#[core::prelude::v1::test]
fn terminals_that_nobody_uses_share_a_frame_and_the_used_one_does_not_wait() {
    with_view(|window, view| {
        still(window);
        let slot = |id: &str, pane: &str| serde_json::json!({"type":"slot","id":id,"paneIds":[pane],"activePaneId":pane});
        let root = serde_json::json!({"type":"split","id":"split","axis":"horizontal",
            "sizes":[1,1,1],"children":[slot("a", "p0"), slot("b", "p1"), slot("c", "p2")]});
        let panes = ["p0", "p1", "p2"];
        let mut commands = setup(window, &view, model(root, no_floats(), &panes, "p0"));
        let [used, b, c] = panes.map(|pane| terminal(window, &view, pane));
        for terminal in [&used, &b, &c] {
            feed(window, terminal, "ready");
        }
        wait(window, 2000);
        next_instant(window);
        let before = [&used, &b, &c].map(|t| painted(window, t).0);

        // They write one after the other, and more than once.
        let apart = |window: &mut VisualTestContext| {
            for text in ["1", "2"] {
                for terminal in [&b, &c] {
                    feed(window, terminal, text);
                    wait(window, 5);
                }
            }
        };
        assert_eq!(frames(window, apart), 0);
        assert!(!painted(window, &b).1 && !painted(window, &c).1);
        assert_eq!(frames(window, next_instant), 1);
        assert!(painted(window, &b).1 && painted(window, &c).1);
        // Nothing has changed in the third.
        let after = [&used, &b, &c].map(|t| painted(window, t).0);
        assert_eq!(after, [before[0], before[1] + 1, before[2] + 1]);

        // The terminal with the keyboard shows an echo at once.
        assert_eq!(frames(window, |window| feed(window, &used, "x")), 1);
        assert!(painted(window, &used).1);
        assert_eq!(painted(window, &b).0, after[1]);
        // Neither does one that comes right after something else, with or
        // without a key before it.
        wait(window, 100);
        for text in ["busy", "x"] {
            assert_eq!(frames(window, |window| feed(window, &used, text)), 1);
        }
        for key in ["a", "b", "c"] {
            assert!(!press(window, &mut commands, key).is_empty());
            assert_eq!(frames(window, |window| feed(window, &used, key)), 1);
        }
        // A flood takes a frame now and then, and its end is not lost.
        let flood = |window: &mut VisualTestContext| {
            for line in 0..64 {
                feed(window, &used, &format!("\r\n{line}"));
                wait(window, 1);
            }
        };
        let taken = frames(window, flood);
        assert!((3..=5).contains(&taken), "{taken}");
        wait(window, 20);
        assert!(painted(window, &used).1);

        // The pointer scrolls a program without the keyboard. Its answer does
        // not wait either, and neither does what follows for a while.
        window.update(|_, cx| b.update(cx, |t, _| assert!(t.press("down", false))));
        next_instant(window);
        assert_eq!(frames(window, |window| feed(window, &b, "3")), 1);
        wait(window, 20);
        assert_eq!(frames(window, |window| feed(window, &b, "4")), 1);
        wait(window, 1100);
        next_instant(window);
        assert_eq!(frames(window, |window| feed(window, &b, "5")), 0);
        assert_eq!(frames(window, next_instant), 1);
        // A program that asks its terminal gets an answer, but nobody uses it.
        for text in ["\x1b[6n", "6"] {
            assert_eq!(frames(window, |window| feed(window, &b, text)), 0);
            assert_eq!(frames(window, next_instant), 1);
        }
    });
}

/// A terminal keeps its pixels, but not those of another place or look.
#[core::prelude::v1::test]
fn a_quiet_terminal_is_drawn_again_when_its_place_or_look_changes() {
    with_view(|window, view| {
        still(window);
        let _commands = setup(
            window,
            &view,
            model(side_by_side(), no_floats(), &["p0", "p1"], "p0"),
        );
        let quiet = terminal(window, &view, "p1");
        let other = terminal(window, &view, "p0");
        for terminal in [&other, &quiet] {
            feed(window, terminal, "ready");
        }
        wait(window, 1000);
        let mut last = painted(window, &quiet).0;
        let mut again = |window: &mut VisualTestContext, what: &str, drawn: bool| {
            window.run_until_parked();
            wait(window, 1000);
            let (now, current) = painted(window, &quiet);
            assert_eq!((now > last, current), (drawn, true), "{what}");
            last = now;
        };
        update(window, &view, |_, _, cx| cx.notify());
        again(window, "a frame for something else", false);
        let whole = window.update(|window, _| window.viewport_size());
        window.simulate_resize(gpui_kit::size(whole.width * 0.7, whole.height * 0.8));
        again(window, "another size", true);
        window.update(|_, cx| gpui_kit::component::theme::Theme::update(cx, |_| ()));
        again(window, "another theme", true);
        update(window, &view, |workspace, window, cx| {
            workspace.focus_pane_terminal("p1", window, cx)
        });
        again(window, "the keyboard", true);
        window.update(|_, cx| quiet.update(cx, |t, cx| t.lose(cx)));
        again(window, "a lost host", true);
    });
}

/// Every layout of a terminal that cannot get ready is like the one before.
#[core::prelude::v1::test]
fn a_terminal_without_an_engine_asks_for_no_frames() {
    with_view(|window, view| {
        still(window);
        let _commands = setup(
            window,
            &view,
            model(side_by_side(), no_floats(), &["p0", "p1"], "p0"),
        );
        let broken = terminal(window, &view, "p1");
        for terminal in [&terminal(window, &view, "p0"), &broken] {
            feed(window, terminal, "ready");
        }
        wait(window, 1000);
        window.update(|_, cx| broken.update(cx, |t, _| t.ui_test_lose_engine()));
        let look = |window: &mut VisualTestContext| {
            update(window, &view, |_, window, _| window.refresh());
            wait(window, 100);
        };
        // The first one finds out. An endless loop would not get here.
        assert!(frames(window, look) <= 2);
        for _ in 0..3 {
            assert_eq!(frames(window, look), 1);
        }
    });
}
