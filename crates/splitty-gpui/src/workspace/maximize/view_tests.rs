//! In-process tests of the maximized view through the real workspace view.
// Not all of `super`: the toolkit has a `test` attribute of its own.
use super::super::chrome::view_tests::with_view;
use super::super::{Command, Destination, KeyCommand, WorkerCommand, Workspace};
use gpui_kit::{
    px, size, Entity, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, Pixels, Point,
    VisualTestContext,
};
use serde_json::{json, Value};
use splitty_client_core::workspace::{SourceId, WindowWorkspace};
use std::time::Duration;
use tokio::sync::mpsc;
use uuid::Uuid;

pub(in crate::workspace) const LEFT: [&str; 2] =
    ["tab-title-p0-Terminal 1", "tab-title-p1-Terminal 2"];
pub(in crate::workspace) const RIGHT: &str = "tab-title-p2-Terminal 1";
const RESTORE: &str = "group-restore-button";

pub(in crate::workspace) fn group(id: &str, tabs: &[&str]) -> Value {
    json!({"type":"slot","id":id,"paneIds":tabs,"activePaneId":tabs[0]})
}

/// Two groups: `left` with the tabs p0 and p1, `right` with p2.
pub(in crate::workspace) fn with_groups(run: impl FnOnce(&mut Groups)) {
    let columns = [group("left", &["p0", "p1"]), group("right", &["p2"])];
    let root = json!({"type":"split","id":"split","axis":"horizontal",
        "sizes":[0.5,0.5],"children":columns});
    with_screen(root, json!([]), &["p0", "p1", "p2"], run)
}

/// A window with one Screen of this layout, whose panes are `panes`, each with
/// a title after a `=` if it has one.
pub(in crate::workspace) fn with_screen(
    root: Value,
    floating: Value,
    panes: &[&str],
    run: impl FnOnce(&mut Groups),
) {
    let entries = |entry: &dyn Fn(&str, &str) -> (String, Value)| {
        let entries = panes.iter().map(|pane| {
            let (pane, title) = pane.split_once('=').unwrap_or((pane, ""));
            entry(pane, title)
        });
        Value::Object(entries.collect())
    };
    let screen = json!({"type":"mux.screen_snapshot","screen":{
        "id":"work","revision":2,"root":root,"floating":floating,
        "panes": entries(&|pane, title| (pane.into(),
            json!({"id":pane,"title":title,"sessionId":format!("s-{pane}")}))),
        "sessions": entries(&|pane, _| (format!("s-{pane}"),
            json!({"id":format!("s-{pane}"),"status":"running"})))
    }});
    with_view(|window, view| {
        let owner = Uuid::new_v4();
        let mut model = WindowWorkspace::new(owner);
        model.ui_test_local_screen_fixture("Work").unwrap();
        let source = model.lifecycle_token().source_id();
        model
            .source_mut(source)
            .unwrap()
            .apply_snapshot(owner, &screen)
            .unwrap();
        let (commands, receiver) = mpsc::channel(256);
        window.update(|_, cx| {
            view.update(cx, |workspace, cx| {
                workspace.model = Some(model);
                workspace.commands = commands.into();
                workspace.destination = Destination::Screens;
                cx.notify();
            });
        });
        window.simulate_resize(size(px(1400.), px(700.)));
        let mut groups = Groups {
            window,
            view,
            source,
            receiver,
        };
        groups.draw();
        run(&mut groups);
    });
}

pub(in crate::workspace) struct Groups<'a> {
    pub(in crate::workspace) window: &'a mut VisualTestContext,
    pub(in crate::workspace) view: Entity<Workspace>,
    pub(in crate::workspace) source: SourceId,
    receiver: mpsc::Receiver<WorkerCommand>,
}

impl Groups<'_> {
    pub(in crate::workspace) fn draw(&mut self) {
        self.window.update(|window, cx| {
            window.draw(cx).clear(cx);
            window.draw(cx).clear(cx);
        });
    }

    pub(in crate::workspace) fn shows(&mut self, selector: &'static str) -> bool {
        self.window.debug_bounds(selector).is_some()
    }

    /// The `clicks`th click of a row, on `selector`.
    pub(in crate::workspace) fn click(&mut self, selector: &'static str, clicks: usize) {
        let position = self.window.debug_bounds(selector).expect(selector).center();
        self.click_at(position, clicks);
    }

    /// The same at a place of the window, whatever is there.
    fn click_at(&mut self, position: Point<Pixels>, clicks: usize) {
        self.window.simulate_event(MouseDownEvent {
            button: MouseButton::Left,
            position,
            click_count: clicks,
            modifiers: Modifiers::default(),
            first_mouse: false,
        });
        self.window.simulate_event(MouseUpEvent {
            button: MouseButton::Left,
            position,
            click_count: clicks,
            modifiers: Modifiers::default(),
        });
    }

    pub(in crate::workspace) fn double_click(&mut self, selector: &'static str) {
        self.click(selector, 1);
        self.click(selector, 2);
    }

    pub(in crate::workspace) fn command(&mut self, command: KeyCommand) {
        self.window.update(|window, cx| {
            self.view.update(cx, |workspace, cx| {
                workspace.run_command(command, window, cx);
            });
        });
    }

    /// Show the model after a change, as the worker does.
    pub(in crate::workspace) fn change(&mut self, change: impl FnOnce(&mut WindowWorkspace)) {
        self.window.update(|window, cx| {
            self.view.update(cx, |workspace, cx| {
                let mut next = workspace.model.clone().unwrap();
                change(&mut next);
                workspace.reconcile(next, window, cx);
            });
        });
        self.draw();
    }

    /// What the window has asked for since the last call. What belongs to its
    /// view is carried out as the worker does.
    pub(in crate::workspace) fn asked(&mut self) -> Vec<String> {
        let source = self.source;
        let mut asked = Vec::new();
        while let Ok(command) = self.receiver.try_recv() {
            let said = match command.kind() {
                Command::SetMaximized { target, .. } => {
                    self.change(|model| {
                        let mut source = model.source_mut(source).unwrap();
                        assert!(source.set_maximized(target.as_ref()));
                    });
                    let slot = target.as_ref().map(|target| &target.slot);
                    slot.map_or("restore".into(), |slot| format!("maximize {slot}"))
                }
                Command::Minimize {
                    slot, pane, alone, ..
                } => {
                    self.change(|model| {
                        let mut source = model.source_mut(source).unwrap();
                        assert!(if *alone {
                            source.minimize_tab(slot, pane)
                        } else {
                            source.minimize(slot, pane)
                        });
                    });
                    format!("minimize {}", if *alone { pane } else { slot })
                }
                Command::Select { pane, .. } => {
                    self.change(|model| {
                        model.source_mut(source).unwrap().focus_pane(pane);
                    });
                    format!("select {pane}")
                }
                Command::AssessClose { .. } | Command::RequestClose { .. } => "close".into(),
                Command::Tab { .. } => "new tab".into(),
                // Which terminals are in sight, and their sizes.
                Command::Visible { .. } | Command::ResizePane { .. } => continue,
                _ => "something else".into(),
            };
            asked.push(said);
        }
        asked
    }

    /// The program in `pane` waits for the user.
    pub(in crate::workspace) fn waits(&mut self, pane: &str) {
        let source = self.source;
        let event = json!({"type":"program_status.changed","id":"status","timestamp":1,
            "sessionId":format!("s-{pane}"),"paneId":pane,"screenId":"work",
            "status":{"state":"blocked","kind":"question","updatedAt":1},"notify":true,
            "notice":{"kind":"program-status","severity":"warning","title":"Waiting",
                "setting":"programStatus"}});
        self.change(|model| {
            assert!(model.ui_test_program_status(source, &event).unwrap());
        });
    }
}

#[test]
fn a_double_click_in_a_tab_bar_shows_its_group_alone_and_the_next_one_the_layout() {
    with_groups(|groups| {
        groups.click(LEFT[1], 1);
        assert_eq!(groups.asked(), ["select p1"]);
        assert!(!groups.shows(RESTORE));
        // On a tab, which its first click brings to the front.
        groups.double_click(LEFT[0]);
        assert_eq!(groups.asked(), ["select p0", "maximize left"]);
        assert!(groups.shows(LEFT[0]) && groups.shows(LEFT[1]));
        assert!(groups.shows(RESTORE) && !groups.shows(RIGHT));
        assert!(!groups.shows("group-maximize-left"));
        // Beside the tabs, to begin a view as well as to end it.
        groups.double_click("group-grip-left");
        assert_eq!(groups.asked(), ["restore"]);
        assert!(groups.shows(RIGHT) && !groups.shows(RESTORE));
        groups.double_click("group-grip-left");
        assert_eq!(groups.asked(), ["maximize left"]);
        groups.double_click(LEFT[1]);
        assert_eq!(groups.asked(), ["select p1", "restore"]);
        assert!(groups.shows(RIGHT));
    });
}

/// The first click of a row can bring something else under the pointer. What
/// the further ones do is about what that one hit.
#[test]
fn a_row_of_clicks_belongs_to_what_its_first_one_hit() {
    with_groups(|groups| {
        // Selecting the first tab has scrolled the bar.
        groups.click(LEFT[0], 1);
        groups.click(LEFT[1], 2);
        assert_eq!(groups.asked(), ["select p0", "maximize left"]);
        // The row goes on where the restore button is now.
        groups.click(RESTORE, 3);
        assert_eq!(groups.asked(), [""; 0]);
        groups.click(RESTORE, 4);
        assert_eq!(groups.asked(), ["restore"]);
        // A button, or another bar, begins no double click on a tab.
        groups.click("group-new-tab-left", 1);
        groups.click(LEFT[1], 2);
        groups.click("group-grip-right", 1);
        groups.click("group-grip-left", 2);
        assert_eq!(groups.asked(), ["new tab"]);
        // Nor does the restore button, or a maximize button under it later.
        groups.click("group-maximize-left", 1);
        assert_eq!(groups.asked(), ["maximize left"]);
        groups.click(RESTORE, 1);
        assert_eq!(groups.asked(), ["restore"]);
        groups.click(LEFT[0], 2);
        groups.click("group-maximize-right", 2);
        assert_eq!(groups.asked(), [""; 0]);
    });
}

/// Selecting a tab can bring its button to close it under the pointer, which
/// stays where it is for the second click.
#[test]
fn a_double_click_closes_no_tab() {
    let long = "a title that is longer than a tab can ever be";
    let tabs = [format!("p0={long}"), format!("p1={long}"), "p2".to_owned()];
    let columns = [group("left", &["p0", "p1"]), group("right", &["p2"])];
    let root = json!({"type":"split","id":"split","axis":"horizontal",
        "sizes":[0.5,0.5],"children":columns});
    with_screen(
        root,
        json!([]),
        &tabs.each_ref().map(String::as_str),
        |groups| {
            const CLOSE: &str = "tab-close-p1";
            groups.window.update(|_, cx| {
                groups.view.update(cx, |workspace, cx| {
                    workspace.tab_prefs.close_selected_only = true;
                    cx.notify();
                });
            });
            groups.draw();
            assert!(!groups.shows(CLOSE));
            let title = "tab-title-p1-a title that is longer than a tab can ever be";
            let before = groups.window.debug_bounds(title).unwrap();
            groups.click(title, 1);
            assert_eq!(groups.asked(), ["select p1"]);
            groups.draw();
            let close = groups.window.debug_bounds(CLOSE).unwrap();
            assert!(before.contains(&close.center()), "{before:?} {close:?}");
            groups.click_at(close.center(), 2);
            assert_eq!(groups.asked(), ["maximize left"]);
            // One tab after the other can be closed all the same, but nothing
            // that comes under the pointer after another click.
            groups.click(RESTORE, 1);
            assert_eq!(groups.asked(), ["restore"]);
            groups.click(CLOSE, 2);
            assert_eq!(groups.asked(), [""; 0]);
            for clicks in [1, 2] {
                groups.click(CLOSE, clicks);
                assert_eq!(groups.asked(), ["close"]);
                groups.window.update(|_, cx| {
                    groups
                        .view
                        .update(cx, |workspace, _| workspace.pending_close = None);
                });
            }
            // The row that began on that button maximizes nothing either.
            groups.click(title, 4);
            groups.click("group-grip-left", 4);
            assert_eq!(groups.asked(), [""; 0]);
        },
    );
}

#[test]
fn what_hides_nothing_offers_and_begins_no_view() {
    let tabs = ["p0", "p1"];
    with_screen(group("only", &tabs), json!([]), &tabs, |groups| {
        assert!(!groups.shows("group-maximize-only") && !groups.shows("group-minimize-only"));
        groups.double_click(LEFT[1]);
        groups.double_click("group-grip-only");
        groups.command(KeyCommand::MaximizePane);
        assert_eq!(groups.asked(), ["select p1"]);
        assert!(!groups.shows(RESTORE));
    });
}

#[test]
fn a_floating_group_fills_the_window_and_has_a_way_back() {
    let floating = json!([{"id":"float","root":group("floating", &["p2"]),
        "bounds":{"x":0.2,"y":0.2,"w":0.5,"h":0.5}}]);
    let root = group("left", &["p0", "p1"]);
    with_screen(root, floating, &["p0", "p1", "p2"], |groups| {
        groups.click("float-maximize-float", 1);
        assert_eq!(groups.asked(), ["maximize floating"]);
        assert!(!groups.shows(LEFT[0]) && groups.shows(RESTORE));
        groups.click(RESTORE, 1);
        assert_eq!(groups.asked(), ["restore"]);
        assert!(groups.shows(LEFT[0]) && groups.shows(RIGHT));
        groups.click("float-minimize-float", 1);
        assert_eq!(groups.asked(), ["minimize floating"]);
        assert!(!groups.shows(RIGHT) && groups.shows("minimized-floating"));
    });
}

#[test]
fn the_restore_button_tells_who_waits_out_of_sight() {
    with_groups(|groups| {
        const MARK: &str = "group-restore-waiting";
        groups.waits("p2");
        groups.double_click("group-grip-left");
        assert_eq!(groups.asked(), ["maximize left"]);
        assert!(groups.shows(MARK));
        // What waits in sight needs no mark there.
        groups.double_click("group-grip-left");
        assert_eq!(groups.asked(), ["restore"]);
        groups.double_click("group-grip-right");
        assert_eq!(groups.asked(), ["maximize right"]);
        assert!(groups.shows(RESTORE) && !groups.shows(MARK));
    });
}

/// The outline is there while the group changes its place, and only then.
#[test]
fn an_outline_shows_where_a_group_goes() {
    const OUTLINE: &str = "group-motion";
    with_groups(|groups| {
        let source = groups.source;
        let after = |groups: &mut Groups, millis| {
            let time = Duration::from_millis(millis);
            groups.window.executor().advance_clock(time);
            groups.draw();
        };
        let minimize = |model: &mut WindowWorkspace| {
            assert!(model.source_mut(source).unwrap().minimize("left", "p0"));
        };
        let back = |model: &mut WindowWorkspace| {
            model.source_mut(source).unwrap().focus_pane("p0");
        };
        groups.change(|_| {});
        assert!(!groups.shows(OUTLINE));
        let place = groups.window.debug_bounds("group-grip-left").unwrap();
        groups.change(minimize);
        after(groups, 60);
        let outline = groups.window.debug_bounds(OUTLINE).expect("on its way");
        assert!(outline.size.width < px(1000.) && outline.bottom() > place.bottom());
        after(groups, 200);
        assert!(!groups.shows(OUTLINE), "it has arrived");
        groups.change(back);
        after(groups, 60);
        assert!(groups.shows(OUTLINE), "it comes back as well");
        groups.window.update(|_, cx| cx.set_reduce_motion(true));
        groups.change(minimize);
        after(groups, 10);
        assert!(!groups.shows(OUTLINE), "not where motion is reduced");
    });
}
