//! What the app says about the devices that use its Screens.
use crate::workspace::chrome::view_tests::{click, with_view};
use crate::workspace::command_tests::setup;
use crate::workspace::{Command, WorkerCommand, Workspace};
use gpui_kit::{px, size, Entity, VisualTestContext};
use serde_json::{json, Value};
use splitty_client_core::workspace::{WindowId, WindowWorkspace};
use tokio::sync::mpsc;
use uuid::Uuid;

fn device(name: &str, sessions: &[&str]) -> Value {
    json!({"name": name, "sessions": sessions})
}

fn show(window: &mut VisualTestContext, view: &Entity<Workspace>, model: &WindowWorkspace) {
    let model = model.projection(WindowId::FIRST).unwrap();
    window.update(|window, cx| {
        view.update(cx, |workspace, cx| workspace.reconcile(model, window, cx));
        window.draw(cx).clear(cx);
    });
}

fn shows(window: &mut VisualTestContext, selector: String) -> bool {
    let selector = Box::leak(selector.into_boxed_str());
    window.debug_bounds(selector).is_some()
}

fn start(
    window: &mut VisualTestContext,
    view: &Entity<Workspace>,
    model: &WindowWorkspace,
) -> mpsc::Receiver<WorkerCommand> {
    window.simulate_resize(size(px(1000.), px(700.)));
    let commands = setup(window, view, model.projection(WindowId::FIRST).unwrap());
    window.update(|window, cx| {
        view.update(cx, |workspace, _| {
            workspace.drawer_visible = true;
            // The worker of the fixture has shut down. Here it goes on.
            workspace.worker_finished = std::sync::Arc::default();
            workspace.cleanup_complete = std::sync::Arc::default();
        });
        window.draw(cx).clear(cx);
    });
    commands
}

/// server-modes, Devices Shown In The App.
#[test]
fn a_screen_names_the_devices_that_have_it_open() {
    with_view(|window, view| {
        let mut model = WindowWorkspace::new(Uuid::new_v4());
        let keys = model.ui_test_local_screens_fixture(&["a", "b"]).unwrap();
        model.ui_test_devices(&json!([device("laptop", &["s-a"])]), &Value::Null);
        let _commands = start(window, &view, &model);
        let mark = |index: usize, label: &str| format!("drawer-devices-{}-{label}", keys[index]);
        assert!(shows(window, mark(0, "laptop")));
        assert!(!shows(window, mark(1, "laptop")));

        let both = json!([device("laptop", &["s-a"]), device("phone", &["s-a", "s-b"])]);
        model.ui_test_devices(&both, &Value::Null);
        show(window, &view, &model);
        assert!(shows(window, mark(0, "laptop +1")));
        assert!(shows(window, mark(1, "phone")));
    });
}

/// Where the row is short, the Screen keeps its name.
#[test]
fn the_name_of_a_device_gives_way_before_that_of_the_screen() {
    with_view(|window, view| {
        let (short, long) = ("a", "the-plan-for-the-whole-of-next-year");
        let mut model = WindowWorkspace::new(Uuid::new_v4());
        let keys = model.ui_test_local_screens_fixture(&[short, long]);
        let keys = keys.unwrap();
        let sessions = [format!("s-{short}"), format!("s-{long}")];
        let laptop = device("laptop", &sessions.each_ref().map(String::as_str));
        model.ui_test_devices(&json!([laptop]), &Value::Null);
        let _commands = start(window, &view, &model);
        let mut width = |selector: String| {
            let selector = Box::leak(selector.into_boxed_str());
            f32::from(window.debug_bounds(selector).unwrap().size.width)
        };
        let mark = |index: usize| format!("drawer-devices-{}-laptop", keys[index]);
        let (whole, icon) = (width(mark(0)), width(mark(1)));
        assert!(whole > 40. && icon < 14., "{whole} {icon}");
        assert!(width(format!("drawer-screen-label-{}-{long}", keys[1])) > 60.);
    });
}

/// server-modes, Devices Shown In The App (Somebody was here).
#[test]
fn a_visit_is_told_until_the_user_has_seen_it() {
    with_view(|window, view| {
        let mut model = WindowWorkspace::new(Uuid::new_v4());
        model.ui_test_local_screens_fixture(&["a"]).unwrap();
        let left = |until: u64| json!({"name": "laptop", "until": until});
        model.ui_test_devices(&json!([]), &left(2_000));
        let _commands = start(window, &view, &model);
        assert!(shows(window, "device-visit".into()));
        click(window, "put-away-visit");
        window.update(|window, cx| window.draw(cx).clear(cx));
        assert!(!shows(window, "device-visit".into()));

        // Another visit is another thing to say.
        model.ui_test_devices(&json!([]), &left(4_000));
        show(window, &view, &model);
        assert!(shows(window, "device-visit".into()));
    });
}

/// server-modes, Devices Shown In The App (Quitting).
#[test]
fn the_end_of_the_app_names_the_devices_that_use_it() {
    // One that only looks at the list of Screens loses nothing.
    let (phone, laptop) = (device("phone", &[]), device("laptop", &["s-a"]));
    for (devices, asks) in [(json!([phone]), false), (json!([phone, laptop]), true)] {
        with_view(|window, view| {
            let mut model = WindowWorkspace::new(Uuid::new_v4());
            model.ui_test_local_screens_fixture(&["a"]).unwrap();
            model.ui_test_devices(&devices, &Value::Null);
            let mut commands = start(window, &view, &model);
            window.update(|window, cx| view.update(cx, |w, cx| w.quit(window, cx)));
            let sent = std::iter::from_fn(|| commands.try_recv().ok());
            let mut sent = sent.filter(|c| matches!(c.kind(), Command::AssessClose { .. }));
            let asked = sent.next().expect("the service is asked what ends");
            window.update(|window, cx| {
                view.update(cx, |workspace, cx| {
                    assert!(workspace.answer_close_assessment_for_test(&asked, window, cx));
                });
            });
            assert_eq!(window.has_pending_prompt(), asks);
            if !asks {
                return;
            }
            let (_, detail) = window.pending_prompt().unwrap();
            assert!(
                detail.starts_with("laptop is using Screens of this app"),
                "{detail}"
            );
            window.simulate_prompt_answer("Keep open");
            window.run_until_parked();
            window.update(|_, cx| assert!(view.read(cx).pending_close.is_none()));
        });
    }
}
