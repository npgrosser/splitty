//! In-process tests of the groups put aside through the real workspace view.
// Not all of `super`: the toolkit has a `test` attribute of its own.
use super::super::maximize::view_tests::{group, with_groups, with_screen, LEFT, RIGHT};
use super::super::KeyCommand;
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
