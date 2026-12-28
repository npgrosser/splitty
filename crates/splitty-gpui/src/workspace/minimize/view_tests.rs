//! In-process tests of the groups put aside through the real workspace view.
// Not all of `super`: the toolkit has a `test` attribute of its own.
use super::super::maximize::view_tests::{group, with_groups, with_screen, Groups, LEFT, RIGHT};
use super::super::KeyCommand;
use gpui_kit::{point, px, Bounds, Modifiers, MouseButton, Pixels};
use serde_json::json;

const SHELF: &str = "group-shelf";

#[test]
fn a_minimized_group_waits_on_the_shelf_and_comes_back_from_there() {
    with_groups(|groups| {
        assert!(!groups.shows(SHELF));
        groups.click("group-minimize-left", 1);
        assert_eq!(groups.asked(), ["minimize left"]);
        assert!(groups.shows("minimized-left"));
        assert!(!groups.shows(LEFT[0]) && groups.shows(RIGHT));
        groups.window.update(|_, cx| {
            let workspace = groups.view.read(cx);
            let right = workspace.current_layout_key("right").unwrap();
            assert_eq!(
                workspace.slot_bounds.get(&right),
                workspace.float_viewport.as_ref(),
                "the group that is left has all the room"
            );
        });
        assert!(
            !groups.shows("group-minimize-right"),
            "the last one in sight stays"
        );
        assert!(groups.shows("drawer-pane-minimized-p0"));
        assert!(!groups.shows("drawer-pane-minimized-p2"));
        // A second click of the row is not meant for what is there now.
        groups.click("group-new-tab-right", 2);
        assert_eq!(groups.asked(), [""; 0]);
        groups.click("minimized-left", 1);
        assert_eq!(groups.asked(), ["select p0"]);
        assert!(groups.shows(LEFT[0]) && groups.shows(RIGHT));
        assert!(!groups.shows(SHELF));
    });
}

#[test]
fn commands_put_the_focused_group_aside_and_bring_the_last_one_back() {
    with_groups(|groups| {
        groups.command(KeyCommand::RestoreMinimized);
        groups.command(KeyCommand::MinimizeGroup);
        assert_eq!(groups.asked(), ["minimize left"]);
        // The other group is all that is left.
        groups.command(KeyCommand::MinimizeGroup);
        assert_eq!(groups.asked(), [""; 0]);
        groups.command(KeyCommand::RestoreMinimized);
        assert_eq!(groups.asked(), ["select p0"]);
        assert!(groups.shows(LEFT[0]));
    });
}

/// The next one on the shelf moves up under the pointer.
#[test]
fn a_double_click_on_the_shelf_brings_one_group_back() {
    let rows = [
        group("a", &["p0"]),
        group("b", &["p1"]),
        group("c", &["p2"]),
    ];
    let root = json!({"type":"split","id":"split","axis":"vertical",
        "sizes":[0.3,0.3,0.4],"children":rows});
    with_screen(root, json!([]), &["p0", "p1", "p2"], |groups| {
        groups.click("group-minimize-a", 1);
        groups.click("group-minimize-b", 1);
        assert_eq!(groups.asked(), ["minimize a", "minimize b"]);
        groups.click("minimized-a", 1);
        assert_eq!(groups.asked(), ["select p0"]);
        groups.click("minimized-b", 2);
        assert_eq!(groups.asked(), [""; 0]);
        groups.click("minimized-b", 1);
        assert_eq!(groups.asked(), ["select p1"]);
    });
}

/// It has the keyboard then, so nothing may cover it.
#[test]
fn a_floating_group_comes_back_before_the_others() {
    let float = |id: &str, pane: &str| {
        json!({"id":id,"root":group(&format!("group-{id}"), &[pane]),
            "bounds":{"x":0.2,"y":0.2,"w":0.5,"h":0.5}})
    };
    let floating = json!([float("one", "p1"), float("two", "p2")]);
    let panes = ["p0", "p1", "p2"];
    with_screen(group("left", &["p0"]), floating, &panes, |groups| {
        let source = groups.source;
        groups.change(|model| {
            model.source_mut(source).unwrap().focus_pane("p1");
        });
        groups.command(KeyCommand::MinimizeGroup);
        assert_eq!(groups.asked(), ["minimize group-one"]);
        let top = |groups: &mut super::super::maximize::view_tests::Groups| {
            groups.window.update(|_, cx| {
                let workspace = groups.view.read(cx);
                workspace.float_at(workspace.float_viewport?.center())
            })
        };
        groups.window.update(|_, cx| {
            groups
                .view
                .update(cx, |workspace, cx| workspace.raise_float("two", cx));
        });
        assert_eq!(top(groups).as_deref(), Some("two"));
        groups.command(KeyCommand::RestoreMinimized);
        assert_eq!(groups.asked(), ["select p1"]);
        assert_eq!(top(groups).as_deref(), Some("one"));
    });
}

#[test]
fn the_shelf_leads_to_the_tab_that_waits() {
    with_groups(|groups| {
        groups.click("group-minimize-left", 1);
        groups.asked();
        groups.waits("p1");
        assert!(groups.shows("tab-status-p1-blocked"));
        groups.click("minimized-left", 1);
        assert_eq!(groups.asked(), ["select p1"]);
        assert!(groups.shows(LEFT[1]));
    });
}

impl Groups<'_> {
    fn bounds(&mut self, selector: &'static str) -> Bounds<Pixels> {
        self.window.debug_bounds(selector).expect(selector)
    }

    /// Take hold of `selector` and go a little way.
    fn grab(&mut self, selector: &'static str) {
        let start = self.bounds(selector).center();
        let (left, none) = (MouseButton::Left, Modifiers::default());
        self.window.simulate_mouse_down(start, left, none);
        for way in [9., 12.] {
            let to = start + point(px(way), px(way));
            self.window.simulate_mouse_move(to, left, none);
        }
        self.draw();
    }

    /// Drop what is held at the center of the shelf.
    fn drop_on_shelf(&mut self) {
        let to = self.bounds(SHELF).center();
        let (left, none) = (MouseButton::Left, Modifiers::default());
        self.window.simulate_mouse_move(to, left, none);
        self.draw();
        assert!(self.shows("group-shelf-target"), "it is marked");
        self.window.simulate_mouse_up(to, left, none);
        self.draw();
    }
}

#[test]
fn a_tab_dropped_on_the_shelf_waits_there_alone() {
    with_groups(|groups| {
        let height = |groups: &mut Groups| {
            groups.window.update(|_, cx| {
                let area = groups.view.read(cx).float_viewport;
                area.unwrap().size.height
            })
        };
        let whole = height(groups);
        assert!(!groups.shows(SHELF));
        groups.grab(LEFT[0]);
        assert!(groups.shows(SHELF), "there is one for the drag");
        assert_eq!(height(groups), whole, "over the layout, not beside it");
        groups.drop_on_shelf();
        assert_eq!(groups.asked(), ["minimize p0"]);
        assert!(groups.shows("minimized-p0"));
        assert!(!groups.shows(LEFT[0]) && groups.shows(LEFT[1]) && groups.shows(RIGHT));
        assert!(height(groups) < whole);
        assert!(groups.shows("drawer-pane-minimized-p0"));
        assert!(!groups.shows("drawer-pane-minimized-p1"));
        // Another one beside it: the last of its group.
        groups.grab(LEFT[1]);
        groups.drop_on_shelf();
        assert_eq!(groups.asked(), ["minimize p1"]);
        assert!(groups.shows("minimized-p0") && groups.shows("minimized-left"));
        assert!(!groups.shows(LEFT[1]));
        groups.click("minimized-p0", 1);
        assert_eq!(groups.asked(), ["select p0"]);
        assert!(groups.shows(LEFT[0]) && groups.shows(LEFT[1]));
        assert!(!groups.shows(SHELF));
    });
}

#[test]
fn a_drag_that_ends_elsewhere_leaves_no_shelf() {
    with_groups(|groups| {
        groups.grab(LEFT[0]);
        assert!(groups.shows(SHELF));
        let title = groups.bounds(LEFT[0]).center();
        let none = Modifiers::default();
        groups
            .window
            .simulate_mouse_move(title, MouseButton::Left, none);
        groups
            .window
            .simulate_mouse_up(title, MouseButton::Left, none);
        groups.draw();
        assert!(!groups.shows(SHELF));
        assert_eq!(groups.asked(), [""; 0]);
        // A group goes there by its bar.
        groups.grab("group-grip-left");
        groups.drop_on_shelf();
        assert_eq!(groups.asked(), ["minimize left"]);
        // The last one in sight has no other place than its own.
        groups.grab(RIGHT);
        let shelf = groups.bounds(SHELF).center();
        groups
            .window
            .simulate_mouse_move(shelf, MouseButton::Left, none);
        groups.draw();
        assert!(!groups.shows("group-shelf-target"));
        groups
            .window
            .simulate_mouse_up(shelf, MouseButton::Left, none);
        assert_eq!(groups.asked(), [""; 0]);
        assert!(groups.shows(RIGHT));
    });
}

/// Its tabs cannot be dragged.
#[test]
fn a_tab_of_a_floating_group_is_minimized_from_its_menu() {
    let floating = json!([{"id":"one","root":group("float", &["p1", "p2"]),
        "bounds":{"x":0.2,"y":0.2,"w":0.5,"h":0.5}}]);
    let panes = ["p0", "p1=First", "p2=Second"];
    with_screen(group("left", &["p0"]), floating, &panes, |groups| {
        let tab = groups.bounds("tab-title-p2-Second").center();
        let none = Modifiers::default();
        groups
            .window
            .simulate_mouse_down(tab, MouseButton::Right, none);
        groups
            .window
            .simulate_mouse_up(tab, MouseButton::Right, none);
        groups.draw();
        groups.click("tab-context-minimize", 1);
        assert_eq!(groups.asked(), ["minimize p2"]);
        assert!(groups.shows("minimized-p2") && groups.shows("tab-title-p1-First"));
        assert!(!groups.shows("tab-title-p2-Second"));
    });
}
