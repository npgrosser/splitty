use super::*;
use serde_json::json;

fn model(ids: &[&str]) -> SourceWorkspace {
    let mut model = SourceWorkspace::new(Uuid::new_v4());
    model.set_catalog_supported(true);
    catalog(&mut model, ids, ids.first().copied());
    model
}
fn catalog(model: &mut SourceWorkspace, ids: &[&str], active: Option<&str>) -> WorkspaceDelta {
    model.catalog_in_flight = Some(model.mutation);
    model
        .apply_catalog(model.connection_id, &catalog_event(ids, active))
        .unwrap()
}
fn catalog_event(ids: &[&str], active: Option<&str>) -> Value {
    json!({"type":"mux.workspace_snapshot", "screens":ids.iter().map(|id| json!({"id":id,"name":id})).collect::<Vec<_>>(), "activeScreenId":active})
}

#[test]
fn remote_rename_requires_an_open_live_reference_and_ready_source() {
    let mut local = model(&["same"]);
    assert!(local.validate_screen_rename("same").is_ok());
    assert!(local.validate_screen_rename("absent").is_err());

    let mut remote = SourceWorkspace::remote(
        SourceId::initial(Uuid::new_v4()),
        Uuid::new_v4(),
        "host.test".into(),
        ConnectionBudget::default(),
    );
    remote.set_catalog_supported(true);
    catalog(&mut remote, &["same", "unopened"], Some("same"));
    remote.open_existing("same").unwrap();
    assert!(remote.validate_screen_rename("same").is_ok());
    assert!(remote.validate_screen_rename("unopened").is_err());
    remote.reconciling = true;
    assert!(remote.validate_screen_rename_target("same").is_ok());
    assert!(remote.validate_screen_rename("same").is_err());
    remote.reconciling = false;

    let mut unconfirmed = remote.clone();
    if let CatalogPolicy::Remote { live, .. } = &mut unconfirmed.policy {
        *live = None;
    }
    assert!(unconfirmed.validate_screen_rename("same").is_err());
    catalog(&mut remote, &[], None);
    assert!(remote.is_missing("same"));
    assert!(remote.validate_screen_rename("same").is_err());
    remote.detach_reference("same").unwrap();
    assert!(remote.validate_screen_rename("same").is_err());

    local.ready = false;
    assert!(local.validate_screen_rename("same").is_err());
}
/// mux-protocol, Server-Chosen Screen Names, Older server: the smallest
/// "Screen N" no Screen of the catalog uses; never a position.
#[test]
fn an_older_service_gets_the_smallest_free_default_name() {
    let mut model = model(&["a"]);
    model.catalog_in_flight = Some(model.mutation);
    model
        .apply_catalog(
            model.connection_id,
            &json!({"type":"mux.workspace_snapshot", "screens":[
                {"id":"a","name":"Screen 1"},{"id":"b","name":""},{"id":"c","name":"Screen 3"}
            ]}),
        )
        .unwrap();
    assert_eq!(model.fallback_screen_name(), "Screen 2");
}
fn snapshot(id: &str, panes: &[&str]) -> Value {
    json!({"type":"mux.screen_snapshot", "screen":{"id":id,"revision":1,
        "root":{"type":"slot","id":format!("slot-{id}"),"paneIds":panes,"activePaneId":panes.first()},
        "panes":panes.iter().map(|pane| (pane.to_string(),json!({"id":pane}))).collect::<serde_json::Map<_,_>>(),
        "sessions":{}}})
}
fn reserve(model: &mut SourceWorkspace, screen: &str, pane: &str, mutation: u64) {
    let screen_model = ScreenModel::new(
        ScreenIds {
            screen_id: screen.into(),
            pane_id: pane.into(),
        },
        model.connection_id,
    );
    model.models.insert(screen.into(), screen_model);
    model
        .pending_screens
        .insert(screen.into(), PendingScreen { mutation });
    model.mutation = mutation;
    model.activate_created = Some(screen.into());
    model.mark_catalog_dirty();
}

fn terminal_snapshot(screen: &str, pane: &str, session: &str, busy: bool) -> Value {
    let mut event = snapshot(screen, &[pane]);
    event["screen"]["panes"][pane]["sessionId"] = json!(session);
    event["screen"]["sessions"][session] = json!({
        "id":session, "status":"running", "busy":busy
    });
    event
}

#[test]
fn source_namespaces_and_captured_targets_reject_collisions_even_with_equal_connection_ids() {
    let mut local = model(&["a", "b"]);
    let mut other = model(&["a", "b"]);
    let connection = local.connection_id();
    other.reset_connection(connection);
    other.set_catalog_supported(true);
    catalog(&mut other, &["a", "b"], Some("a"));
    for workspace in [&mut local, &mut other] {
        workspace
            .apply_snapshot(connection, &terminal_snapshot("a", "p", "s", false))
            .unwrap();
        workspace
            .apply_snapshot(connection, &snapshot("b", &[]))
            .unwrap();
        workspace.observe_attached(connection, "s");
    }
    assert_ne!(local.screen_key("a"), other.screen_key("a"));
    assert_ne!(local.pane_key("p"), other.pane_key("p"));
    assert_ne!(
        local.screen_key("a").layout_key("slot"),
        other.screen_key("a").layout_key("slot")
    );
    assert_ne!(
        local.screen_key("a").layout_key("slot"),
        local.screen_key("b").layout_key("slot")
    );
    assert!(local.accepts_terminal(&local.terminal_token("p").unwrap()));
    assert!(!local.accepts_terminal(&other.terminal_token("p").unwrap()));
    assert!(local
        .validate_pane_action(&other.capture_pane_action("p").unwrap())
        .is_err());
    assert!(local
        .validate_close(&other.assess_close(1, CloseTarget::Window).unwrap(), true)
        .is_err());
    let source = local.capture_pane_action("p").unwrap();
    assert!(local
        .transfer_with(
            Uuid::new_v4(),
            source,
            ScreenTransferTarget::Existing {
                screen: other.screen_key("b")
            },
            |_, _, _, _| panic!("foreign Screen must be rejected before sending")
        )
        .is_err());
}

#[test]
fn terminal_token_survives_same_source_move_and_refresh_but_not_connection_or_session_replacement()
{
    let mut workspace = model(&["a", "b"]);
    let connection = workspace.connection_id();
    workspace
        .apply_snapshot(connection, &terminal_snapshot("a", "p", "s", false))
        .unwrap();
    workspace
        .apply_snapshot(connection, &snapshot("b", &[]))
        .unwrap();
    let token = workspace.terminal_token("p").unwrap();
    let key = workspace.pane_key("p");
    let source = workspace.source_id();
    let mut empty = snapshot("a", &[]);
    empty["screen"]["revision"] = json!(2);
    workspace.apply_snapshot(connection, &empty).unwrap();
    assert!(!workspace.accepts_terminal(&token));
    let mut moved = terminal_snapshot("b", "p", "s", false);
    moved["screen"]["revision"] = json!(2);
    workspace.apply_snapshot(connection, &moved).unwrap();
    workspace.route_generation += 1;
    assert_eq!(workspace.pane_key("p"), key);
    assert!(
        workspace.accepts_terminal(&token),
        "layout fences must not revoke surviving terminal input"
    );
    moved["screen"]["revision"] = json!(3);
    moved["screen"]["panes"]["p"]["sessionId"] = json!("replacement");
    moved["screen"]["sessions"] = json!({"replacement":{"id":"replacement","status":"running"}});
    workspace.apply_snapshot(connection, &moved).unwrap();
    assert!(!workspace.accepts_terminal(&token));
    let before = workspace.source_token();
    workspace.reset_connection(Uuid::new_v4());
    assert_eq!(workspace.source_id(), source);
    assert_eq!(workspace.pane_key("p"), key);
    assert_ne!(workspace.source_token(), before);
    workspace.set_catalog_supported(true);
    catalog(&mut workspace, &["a"], Some("a"));
    workspace
        .apply_snapshot(
            workspace.connection_id(),
            &terminal_snapshot("a", "p", "s", false),
        )
        .unwrap();
    assert!(!workspace.accepts_terminal(&token));
    assert_eq!(
        workspace.capture_pane_action("p").unwrap().source_token(),
        workspace.source_token()
    );
    assert_eq!(
        workspace.capture_drag("p").unwrap().source_token(),
        workspace.source_token()
    );
}

fn split_snapshot(screen: &str, revision: u64, left: &[&str], right: &[&str]) -> Value {
    let panes: Vec<_> = left.iter().chain(right.iter()).copied().collect();
    json!({"type":"mux.screen_snapshot", "screen":{
        "id":screen, "revision":revision,
        "root":{"type":"split","id":format!("root-{screen}"),"axis":"horizontal",
            "sizes":[0.5,0.5],"children":[
                {"type":"slot","id":format!("left-{screen}"),"paneIds":left,"activePaneId":left.first()},
                {"type":"slot","id":format!("right-{screen}"),"paneIds":right,"activePaneId":right.first()}
            ]},
        "panes":panes.iter().map(|pane| (pane.to_string(),json!({"id":pane}))).collect::<serde_json::Map<_,_>>(),
        "sessions":{}
    }})
}

fn alone(slot: &str, pane: &str) -> MaximizeTarget {
    MaximizeTarget {
        slot: slot.into(),
        pane: pane.into(),
    }
}

/// mobile-client, Compact Layout Leaves The Host's Layout Alone.
#[test]
fn a_compact_window_shows_each_pane_alone_and_tells_the_service_nothing() {
    let mut workspace = model(&["a", "b"]);
    workspace.set_tab_selection_supported(true);
    let connection = workspace.connection_id();
    let mut snapshot = split_snapshot("a", 1, &["a1", "a2"], &["a3", "a4"]);
    snapshot["screen"]["panes"]["f"] = json!({"id":"f"});
    snapshot["screen"]["floating"] = json!([{"id":"float","bounds":{"x":0.1,"y":0.1,"w":0.5,"h":0.5},
        "root":{"type":"slot","id":"float-slot","paneIds":["f"],"activePaneId":"f"}}]);
    workspace.apply_snapshot(connection, &snapshot).unwrap();
    let unsent = |workspace: &SourceWorkspace| workspace.models["a"].selections_to_sync();
    assert_eq!(workspace.displayed_panes(), ["a1", "a3", "f"]);

    workspace.set_compact(true);
    assert_eq!(workspace.displayed_panes(), ["a1"]);
    for pane in ["a2", "f", "a4", "a1", "a2"] {
        workspace.select_tab(pane);
        assert_eq!(workspace.displayed_panes(), [pane]);
        assert!(workspace.presented_floats().is_empty());
        assert_eq!(unsent(&workspace), []);
    }
    // A snapshot in between keeps the pane, and a new model is compact too.
    snapshot["screen"]["revision"] = json!(2);
    workspace.apply_snapshot(connection, &snapshot).unwrap();
    assert_eq!(workspace.displayed_panes(), ["a2"]);
    workspace
        .apply_snapshot(connection, &split_snapshot("b", 1, &["b1"], &["b2"]))
        .unwrap();
    workspace.shown = Some("b".into());
    assert_eq!(workspace.displayed_panes(), ["b1"]);
    workspace.shown = Some("a".into());

    // The wide window shows the layout with that pane, still its own choice.
    workspace.set_compact(false);
    assert_eq!(workspace.displayed_panes(), ["a2", "a4", "f"]);
    assert_eq!(workspace.focused_pane(), Some("a2"));
    workspace.focus_pane("a4");
    assert_eq!(unsent(&workspace), []);
    workspace.select_tab("a3");
    workspace.select_tab("a1");
    workspace.select_tab("a2");
    assert_eq!(
        unsent(&workspace),
        [("left-a".to_owned(), "a2".to_owned())],
        "a choice in the wide window counts"
    );
}

#[test]
fn maximized_group_borrows_canonical_slot_and_survives_tabs_and_screen_switches() {
    let mut workspace = model(&["a", "b"]);
    let connection = workspace.connection_id();
    workspace
        .apply_snapshot(connection, &split_snapshot("a", 1, &["a1", "a2"], &["a3"]))
        .unwrap();
    workspace
        .apply_snapshot(connection, &split_snapshot("b", 1, &["b1"], &["b2"]))
        .unwrap();
    let canonical = workspace.snapshot().unwrap().root.clone();
    assert!(workspace.toggle_maximize_focused());
    assert_eq!(workspace.maximized_slot_id(), Some("left-a"));
    assert_eq!(
        workspace.presentation_root().unwrap().id().as_str(),
        "left-a"
    );
    assert_eq!(workspace.displayed_panes(), vec!["a1"]);
    assert!(
        !workspace.set_maximized(Some(&alone("right-a", "a1"))),
        "stale slot/pane pair cannot redirect maximize"
    );
    assert_eq!(workspace.maximized_slot_id(), Some("left-a"));
    workspace.select_tab("a2");
    assert_eq!(workspace.maximized_slot_id(), Some("left-a"));
    assert_eq!(workspace.displayed_panes(), vec!["a2"]);
    assert_eq!(
        serde_json::to_value(&workspace.snapshot().unwrap().root).unwrap(),
        serde_json::to_value(&canonical).unwrap()
    );

    workspace.shown = Some("b".into());
    assert!(workspace.toggle_maximize_focused());
    assert_eq!(workspace.maximized_slot_id(), Some("left-b"));
    workspace.shown = Some("a".into());
    assert_eq!(workspace.maximized_slot_id(), Some("left-a"));
    assert_eq!(workspace.focused_pane(), Some("a2"));
    assert_eq!(
        workspace.screen("b").unwrap().maximized_slot_id(),
        Some("left-b")
    );
    assert!(workspace.focus_pane("a3"));
    assert_eq!(
        workspace.maximized_slot_id(),
        None,
        "explicit outside focus restores"
    );
    assert_eq!(workspace.focused_pane(), Some("a3"));
}

#[test]
fn a_view_that_hides_nothing_does_not_begin_and_ends_by_itself() {
    let mut workspace = model(&["a"]);
    let connection = workspace.connection_id();
    workspace
        .apply_snapshot(connection, &snapshot("a", &["p", "q"]))
        .unwrap();
    assert!(!workspace.can_maximize("slot-a"));
    assert!(!workspace.set_maximized(Some(&alone("slot-a", "p"))));
    // A group that is the last one left has nothing beside it any more.
    workspace
        .apply_snapshot(connection, &split_snapshot("a", 9, &["p"], &["q"]))
        .unwrap();
    assert!(workspace.set_maximized(Some(&alone("left-a", "p"))));
    let mut last = split_snapshot("a", 10, &["p"], &[]);
    last["screen"]["root"] = last["screen"]["root"]["children"][0].clone();
    workspace.apply_snapshot(connection, &last).unwrap();
    assert_eq!(workspace.maximized_slot_id(), None);
    assert_eq!(workspace.displayed_panes(), ["p"]);
    // A floating group fills the window, also over an empty layout.
    let slot = last["screen"]["root"].clone();
    last["screen"]["revision"] = 11.into();
    last["screen"]["root"] = json!({"type":"slot","id":"empty","paneIds":[]});
    last["screen"]["floating"] = json!([{"id":"float","root":slot,
        "bounds":{"x":0.1,"y":0.1,"w":0.5,"h":0.5}}]);
    workspace.apply_snapshot(connection, &last).unwrap();
    assert!(workspace.set_maximized(Some(&alone("left-a", "p"))));
    assert!(workspace.presented_floats().is_empty());
}

fn ids(groups: Vec<&LayoutNode>) -> Vec<&str> {
    groups.iter().map(|group| group.id().as_str()).collect()
}

/// What is put aside, by its group or tab.
fn aside(screen: &ScreenModel) -> Vec<&str> {
    let entries = screen.minimized().into_iter();
    entries.map(|entry| entry.id()).collect()
}

/// Three columns `a`, `b` and `c`, each a group with the tabs given.
fn columns(revision: u64, tabs: [&[&str]; 3]) -> Value {
    let mut event = split_snapshot("s", revision, &tabs.concat(), &[]);
    let slots = ["a", "b", "c"].iter().zip(tabs);
    event["screen"]["root"] = json!({"type":"split","id":"root","axis":"horizontal",
        "sizes":[0.2,0.3,0.5],
        "children":slots.map(|(id, tabs)| json!({"type":"slot","id":id,"paneIds":tabs}))
            .collect::<Vec<_>>()});
    event
}

#[test]
fn a_minimized_group_leaves_the_layout_and_comes_back_to_its_place() {
    let mut workspace = model(&["s"]);
    let connection = workspace.connection_id();
    workspace
        .apply_snapshot(connection, &columns(1, [&["a1", "a2"], &["b1"], &["c1"]]))
        .unwrap();
    let canonical = serde_json::to_value(&workspace.snapshot().unwrap().root).unwrap();
    assert!(workspace.focus_pane("b1"));
    assert!(!workspace.minimize("b", "a1"), "the group has changed");
    assert!(workspace.minimize("b", "b1"));
    assert_eq!(workspace.displayed_panes(), ["a1", "c1"]);
    assert_eq!(workspace.focused_pane(), Some("c1"), "the group after it");
    assert!(
        matches!(workspace.presentation_root(), Some(LayoutNode::Split { sizes, .. })
        if sizes == &[0.2, 0.5])
    );
    assert!(workspace.minimize("a", "a1"));
    let screen = workspace.shown().unwrap();
    assert_eq!(aside(screen), ["b", "a"]);
    assert_eq!(ids(screen.open_groups()), ["c"]);
    assert_eq!(
        serde_json::to_value(&workspace.snapshot().unwrap().root).unwrap(),
        canonical,
        "the service's layout has not changed"
    );
    // The last one stays in sight.
    assert!(!workspace.can_minimize("c") && !workspace.minimize("c", "c1"));
    // Going to one of its tabs brings a group back, with that tab.
    assert!(workspace.focus_pane("a2"));
    assert!(!workspace.is_minimized("a") && workspace.is_minimized("b"));
    assert_eq!(workspace.displayed_panes(), ["a2", "c1"]);
    workspace.select_tab("b1");
    assert_eq!(workspace.displayed_panes(), ["a2", "b1", "c1"]);
    assert_eq!(
        serde_json::to_value(workspace.presentation_root().unwrap()).unwrap(),
        canonical
    );
}

#[test]
fn a_minimized_group_follows_the_service_and_replaces_the_last_one_in_sight() {
    let mut workspace = model(&["s"]);
    let connection = workspace.connection_id();
    let show = |workspace: &mut SourceWorkspace, event: Value| {
        workspace.apply_snapshot(connection, &event).unwrap();
    };
    show(
        &mut workspace,
        columns(1, [&["a1"], &["b1", "b2"], &["c1"]]),
    );
    assert!(workspace.minimize("b", "b1"));
    // A rearrangement gives every group a new ID.
    let mut renamed = columns(2, [&["c1"], &["a1"], &["b1", "b2"]]);
    for (index, id) in ["x", "y", "z"].iter().enumerate() {
        renamed["screen"]["root"]["children"][index]["id"] = (*id).into();
    }
    show(&mut workspace, renamed);
    assert_eq!(aside(workspace.shown().unwrap()), ["z"]);
    assert_eq!(workspace.displayed_panes(), ["c1", "a1"]);
    // Its tabs in a group in sight hide nothing of that.
    show(
        &mut workspace,
        columns(3, [&["a1", "b1"], &["b2"], &["c1"]]),
    );
    assert_eq!(workspace.displayed_panes(), ["a1", "b2", "c1"]);
    // A tab that is moved into one leaves the keyboard to what is in sight.
    assert!(workspace.minimize("b", "b2"));
    assert!(workspace.focus_pane("c1"));
    show(
        &mut workspace,
        columns(4, [&["a1"], &["b2", "c1"], &["b1"]]),
    );
    assert!(workspace.is_minimized("b"));
    assert_eq!(workspace.focused_pane(), Some("b1"));
    // The others close: the last one put aside is in sight again.
    assert!(workspace.minimize("a", "a1"));
    let mut last = columns(5, [&["a1"], &["b2"], &[]]);
    let children = last["screen"]["root"]["children"].as_array_mut().unwrap();
    children.pop();
    last["screen"]["root"]["sizes"] = json!([0.4, 0.6]);
    show(&mut workspace, last);
    assert_eq!(aside(workspace.shown().unwrap()), ["b"]);
    assert_eq!(workspace.displayed_panes(), ["a1"]);
}

#[test]
fn a_tab_is_put_aside_alone_and_comes_back_to_its_place() {
    let mut workspace = model(&["s"]);
    let connection = workspace.connection_id();
    workspace
        .apply_snapshot(
            connection,
            &columns(1, [&["a1", "a2", "a3"], &["b1"], &["c1"]]),
        )
        .unwrap();
    let canonical = serde_json::to_value(&workspace.snapshot().unwrap().root).unwrap();
    let tabs = |workspace: &SourceWorkspace| {
        let (shown, tabs) = workspace.displayed_tabs("a").unwrap();
        format!("{shown} of {}", tabs.join(" "))
    };
    assert!(workspace.focus_pane("a2"));
    assert!(!workspace.minimize_tab("a", "b1"), "in another group");
    assert!(workspace.minimize_tab("a", "a2"));
    assert_eq!(tabs(&workspace), "a3 of a1 a3", "the one after it");
    assert_eq!(workspace.focused_pane(), Some("a3"));
    let screen = workspace.shown().unwrap();
    assert_eq!(aside(screen), ["a2"]);
    assert!(screen.is_minimized_tab("a2") && !screen.is_minimized("a"));
    assert_eq!(screen.tab_number("a3"), Some(3), "a name does not change");
    // The keys go past it.
    let step = |workspace: &mut SourceWorkspace, step| {
        workspace
            .cycle_tab_in_slot(connection, "s", "a", step)
            .unwrap()
    };
    assert!(step(&mut workspace, TabStep::Previous));
    assert_eq!(tabs(&workspace), "a1 of a1 a3");
    // One that is not shown takes the keyboard from nobody.
    assert!(workspace.minimize_tab("a", "a3"));
    assert_eq!(workspace.focused_pane(), Some("a1"));
    // The last one in sight takes the group along.
    assert!(workspace.minimize_tab("a", "a1"));
    let screen = workspace.shown().unwrap();
    assert_eq!(aside(screen), ["a2", "a3", "a"]);
    assert_eq!(screen.minimized()[2].tabs.len(), 1);
    assert_eq!(workspace.displayed_panes(), ["b1", "c1"]);
    assert_eq!(
        serde_json::to_value(&workspace.snapshot().unwrap().root).unwrap(),
        canonical,
        "the service's layout has not changed"
    );
    // Each comes back by itself, and the group with the first of them.
    assert!(workspace.focus_pane("a2"));
    assert_eq!(tabs(&workspace), "a2 of a1 a2");
    assert_eq!(aside(workspace.shown().unwrap()), ["a3"]);
    workspace.select_tab("a3");
    assert_eq!(tabs(&workspace), "a3 of a1 a2 a3");
    // The only tab of a group is the group.
    assert!(workspace.minimize_tab("b", "b1") && workspace.minimize_tab("c", "c1"));
    assert_eq!(aside(workspace.shown().unwrap()), ["b", "c"]);
    assert!(workspace.minimize_tab("a", "a1") && workspace.minimize_tab("a", "a2"));
    assert!(!workspace.can_minimize_tab("a", "a3"), "the last one stays");
}

#[test]
fn a_tab_put_aside_follows_the_service_and_replaces_the_last_one_in_sight() {
    let mut workspace = model(&["s"]);
    let connection = workspace.connection_id();
    let show = |workspace: &mut SourceWorkspace, event: Value| {
        workspace.apply_snapshot(connection, &event).unwrap();
    };
    show(
        &mut workspace,
        columns(1, [&["a1", "a2"], &["b1"], &["c1"]]),
    );
    assert!(workspace.minimize_tab("a", "a2"));
    // It is the same tab in another group, and a new one is in sight.
    show(
        &mut workspace,
        columns(2, [&["a1", "a3"], &["a2", "b1"], &["c1"]]),
    );
    assert_eq!(aside(workspace.shown().unwrap()), ["a2"]);
    assert_eq!(workspace.displayed_tabs("a").unwrap().1, ["a1", "a3"]);
    assert_eq!(workspace.displayed_tabs("b").unwrap().1, ["b1"]);
    // The tab it was beside closes: the group has nothing in sight.
    show(&mut workspace, columns(3, [&["a1"], &["a2"], &["c1"]]));
    assert_eq!(workspace.displayed_panes(), ["a1", "c1"]);
    // It has come into a group that is aside, and the last one in sight closes.
    // It comes back with that group, and not another one that was there before.
    let mut other = workspace.clone();
    show(
        &mut other,
        columns(4, [&["a1"], &["b1", "b2"], &["c1", "a2"]]),
    );
    assert!(other.focus_pane("a2") && other.focus_pane("a1"));
    assert!(other.minimize("a", "a1") && other.minimize("b", "b1"));
    assert!(other.minimize_tab("c", "a2"));
    let mut left = columns(5, [&["a1"], &["b1", "a2"], &[]]);
    left["screen"]["root"]["children"]
        .as_array_mut()
        .unwrap()
        .pop();
    left["screen"]["root"]["sizes"] = json!([0.4, 0.6]);
    show(&mut other, left);
    assert_eq!(aside(other.shown().unwrap()), ["a"]);
    assert_eq!(other.displayed_panes(), ["a2"]);
    // The others close as well.
    let mut last = columns(4, [&["a2"], &[], &[]]);
    last["screen"]["root"] = last["screen"]["root"]["children"][0].clone();
    show(&mut workspace, last);
    assert_eq!(aside(workspace.shown().unwrap()), [""; 0]);
    assert_eq!(workspace.displayed_panes(), ["a2"]);
}

#[test]
fn floating_groups_are_put_aside_and_a_tiled_one_stays_beneath() {
    let mut workspace = model(&["s"]);
    let connection = workspace.connection_id();
    let mut event = split_snapshot("s", 1, &["a"], &["f"]);
    let float = event["screen"]["root"]["children"][1].clone();
    event["screen"]["root"] = event["screen"]["root"]["children"][0].clone();
    event["screen"]["floating"] = json!([{"id":"float","root":float,
        "bounds":{"x":0.1,"y":0.1,"w":0.5,"h":0.5}}]);
    workspace.apply_snapshot(connection, &event).unwrap();
    assert!(!workspace.can_minimize("left-s"), "only a float would stay");
    assert!(workspace.minimize("right-s", "f"));
    assert!(workspace.presented_floats().is_empty());
    assert_eq!(workspace.displayed_panes(), ["a"]);
    assert!(workspace.focus_pane("f"));
    assert_eq!(workspace.presented_floats().len(), 1);
}

#[test]
fn a_maximized_view_counts_without_the_groups_put_aside() {
    let mut workspace = model(&["s"]);
    let connection = workspace.connection_id();
    workspace
        .apply_snapshot(connection, &columns(1, [&["a1"], &["b1"], &["c1"]]))
        .unwrap();
    assert!(workspace.minimize("a", "a1"));
    assert!(!workspace.set_maximized(Some(&alone("a", "a1"))));
    assert!(workspace.set_maximized(Some(&alone("b", "b1"))));
    assert_eq!(workspace.displayed_panes(), ["b1"]);
    // Putting the maximized group aside ends the view.
    assert!(workspace.minimize("b", "b1"));
    assert_eq!(workspace.maximized_slot_id(), None);
    assert_eq!(workspace.displayed_panes(), ["c1"]);
    assert!(!workspace.can_maximize("c"));
}

/// The next connection shows what the lost one did, as far as it is still
/// there.
#[test]
fn a_view_and_the_groups_put_aside_last_over_a_lost_connection() {
    let connected = |tabs| {
        let mut workspace = model(&["s"]);
        let connection = workspace.connection_id();
        workspace
            .apply_snapshot(connection, &columns(1, tabs))
            .unwrap();
        workspace
    };
    let mut last = connected([&["a1"], &["b1", "b2"], &["c1"]]);
    assert!(last.minimize("a", "a1"));
    assert!(last.focus_pane("b2"));
    assert!(last.toggle_maximize_focused());
    let mut next = connected([&["a1"], &["b1", "b2"], &["c1"]]);
    next.follow_choices(&last);
    assert!(next.is_minimized("a"));
    assert_eq!(next.maximized_slot_id(), Some("b"));
    assert_eq!(next.displayed_panes(), ["b2"]);
    // The group has closed meanwhile.
    let mut next = connected([&["a1"], &[], &["c1"]]);
    next.follow_choices(&last);
    assert_eq!(next.maximized_slot_id(), None);
    assert_eq!(next.displayed_panes(), ["c1"]);
}

#[test]
fn a_divider_moves_between_the_groups_in_sight() {
    let mut workspace = model(&["s"]);
    let connection = workspace.connection_id();
    workspace
        .apply_snapshot(connection, &columns(1, [&["a1"], &["b1"], &["c1"]]))
        .unwrap();
    let sizes = |workspace: &SourceWorkspace, sizes: &[f64]| {
        let screen = workspace.shown().unwrap();
        screen.with_hidden_sizes("root", sizes.to_vec())
    };
    assert_eq!(sizes(&workspace, &[0.1, 0.4, 0.5]), [0.1, 0.4, 0.5]);
    assert!(workspace.minimize("b", "b1"));
    assert_eq!(sizes(&workspace, &[0.4, 0.3]), [0.4, 0.3, 0.3]);
}

#[test]
fn removed_maximized_slot_restores_full_view_and_focuses_survivor() {
    let mut workspace = model(&["a"]);
    let connection = workspace.connection_id();
    workspace
        .apply_snapshot(connection, &split_snapshot("a", 1, &["a1"], &["a2"]))
        .unwrap();
    assert!(workspace.toggle_maximize_focused());
    workspace
        .apply_snapshot(connection, &snapshot("a", &["a2"]))
        .unwrap();
    assert_eq!(workspace.maximized_slot_id(), None);
    assert_eq!(workspace.focused_pane(), Some("a2"));
    assert_eq!(workspace.displayed_panes(), vec!["a2"]);
    workspace.reset_connection(Uuid::new_v4());
    assert_eq!(workspace.maximized_slot_id(), None);
}

/// What the server says closing `target` of `screen` ends: `running` and
/// `scratchpad` name panes with that loss.
fn assessed(screen: &str, running: &[&str], scratchpad: &[&str]) -> CloseImpact {
    let mut assessment = mux::CloseAssessment::default();
    for (pane, is_running) in running
        .iter()
        .map(|pane| (pane, true))
        .chain(scratchpad.iter().map(|pane| (pane, false)))
    {
        assessment.entries.push(mux::CloseLoss {
            screen_id: screen.into(),
            pane_id: Some((*pane).into()),
            running: is_running,
            scratchpad: !is_running,
            ..Default::default()
        });
        assessment.running += u32::from(is_running);
        assessment.scratchpads += u32::from(!is_running);
    }
    assessment.confirm = !assessment.entries.is_empty();
    CloseImpact::Assessed(assessment)
}

#[test]
fn close_plan_binds_identities_across_hidden_screens_and_takes_impact_from_the_server() {
    let mut workspace = model(&["a", "b"]);
    let connection = workspace.connection_id;
    workspace
        .apply_snapshot(connection, &terminal_snapshot("a", "pa", "sa", false))
        .unwrap();
    workspace
        .apply_snapshot(connection, &terminal_snapshot("b", "pb", "sb", true))
        .unwrap();
    let plan = workspace.assess_close(7, CloseTarget::Window).unwrap();
    assert_eq!(plan.unresolved_count, 0);
    assert!(
        plan.needs_confirmation(),
        "no answer from the server yet: the window asks"
    );
    let plan = plan.with_impact(&assessed("b", &["pb"], &[]));
    assert_eq!(plan.running_count(), 1, "hidden busy session is included");
    assert!(plan.needs_confirmation());
    assert!(workspace.validate_close(&plan, true).is_ok());
    let mut titled = terminal_snapshot("b", "pb", "sb", true);
    titled["screen"]["panes"]["pb"]["title"] = json!("new title");
    workspace.apply_snapshot(connection, &titled).unwrap();
    assert!(
        workspace.validate_close(&plan, true).is_ok(),
        "title alone is harmless"
    );
    workspace
        .apply_snapshot(
            connection,
            &terminal_snapshot("b", "pb", "replacement", true),
        )
        .unwrap();
    assert!(
        workspace.validate_close(&plan, true).is_err(),
        "same count cannot hide session replacement"
    );
}

#[test]
fn close_plan_asks_from_the_server_answer_and_for_new_unresolved_work() {
    let mut workspace = model(&["a"]);
    let connection = workspace.connection_id;
    // The snapshot's busy flag is not the client's to judge.
    workspace
        .apply_snapshot(connection, &terminal_snapshot("a", "pa", "sa", true))
        .unwrap();
    let pane = CloseTarget::Pane {
        screen: "a".into(),
        pane: "pa".into(),
    };
    let idle = workspace
        .assess_close(1, pane.clone())
        .unwrap()
        .with_impact(&assessed("a", &[], &[]));
    assert!(!idle.needs_confirmation());
    assert!(workspace.validate_close(&idle, false).is_ok());
    // An idle pane whose scratchpad holds text asks (session-scratchpad).
    let text = workspace
        .assess_close(2, pane.clone())
        .unwrap()
        .with_impact(&assessed("a", &[], &["pa"]));
    assert!(text.needs_confirmation());
    assert_eq!(text.running_count(), 0);
    assert!(workspace.validate_close(&text, false).is_err());
    assert!(workspace.validate_close(&text, true).is_ok());
    // Without the server's answer the window asks generically.
    let unknown = workspace
        .assess_close(3, pane)
        .unwrap()
        .with_impact(&CloseImpact::Unknown);
    assert!(unknown.needs_confirmation());
    assert!(workspace.validate_close(&unknown, false).is_err());
    let busy = workspace
        .assess_close(4, CloseTarget::Screen { screen: "a".into() })
        .unwrap()
        .with_impact(&assessed("a", &["pa"], &[]));
    assert!(busy.needs_confirmation());
    assert!(workspace.validate_close(&busy, false).is_err());
    assert!(workspace.validate_close(&busy, true).is_ok());
    workspace
        .models
        .get_mut("a")
        .unwrap()
        .pending_panes
        .insert("new".into());
    assert!(
        workspace.validate_close(&busy, true).is_err(),
        "pending work broadens the close"
    );
}

#[test]
fn an_assessment_of_several_panes_splits_into_one_per_pane() {
    let impact = assessed("a", &["p1"], &["p2"]);
    let pane = |pane: &str| CloseTarget::Pane {
        screen: "a".into(),
        pane: pane.into(),
    };
    let first = impact.for_target(&pane("p1"));
    let first = first.assessment().unwrap();
    assert!(first.confirm);
    assert_eq!((first.running, first.scratchpads), (1, 0));
    let second = impact.for_target(&pane("p2"));
    assert_eq!(second.assessment().unwrap().scratchpads, 1);
    let idle = impact.for_target(&pane("p3"));
    assert!(!idle.assessment().unwrap().confirm);
    assert!(idle.assessment().unwrap().entries.is_empty());
    let other_screen = impact.for_target(&CloseTarget::Screen { screen: "b".into() });
    assert!(!other_screen.assessment().unwrap().confirm);
    assert_eq!(
        impact
            .for_target(&CloseTarget::Window)
            .assessment()
            .unwrap()
            .entries
            .len(),
        2
    );
    assert_eq!(
        CloseImpact::Unknown.for_target(&pane("p1")),
        CloseImpact::Unknown
    );
    assert_eq!(
        serde_json::to_value(close_scope(&pane("p1"))).unwrap(),
        json!({"kind": "panes", "screenId": "a", "paneIds": ["p1"]})
    );
    assert_eq!(
        serde_json::to_value(close_scope(&CloseTarget::Window)).unwrap(),
        json!({"kind": "workspace"})
    );
}

#[test]
fn pending_screen_and_connection_replacement_invalidate_window_close() {
    let mut workspace = model(&["a"]);
    workspace
        .apply_snapshot(
            workspace.connection_id,
            &terminal_snapshot("a", "pa", "sa", false),
        )
        .unwrap();
    let idle = workspace
        .assess_close(3, CloseTarget::Window)
        .unwrap()
        .with_impact(&assessed("a", &[], &[]));
    assert!(!idle.needs_confirmation());
    reserve(&mut workspace, "pending", "new-pane", 1);
    assert!(
        workspace.validate_close(&idle, false).is_err(),
        "pending Screen adds unresolved work"
    );
    let pending = workspace.assess_close(4, CloseTarget::Window).unwrap();
    assert!(pending.needs_confirmation());
    assert!(pending.unresolved_count > 0);
    workspace.reset_connection(Uuid::new_v4());
    assert!(
        workspace.validate_close(&pending, true).is_err(),
        "old connection approval is never reusable"
    );
}

#[test]
fn catalog_preserves_screen_local_selection_and_ignores_later_host_activation() {
    let mut model = model(&["a", "b"]);
    for (id, panes) in [("a", ["a1", "a2"]), ("b", ["b1", "b2"])] {
        model
            .apply_snapshot(model.connection_id, &snapshot(id, &panes))
            .unwrap();
    }
    model.select_tab("a2");
    model.shown = Some("b".into());
    model.select_tab("b2");
    catalog(&mut model, &["b", "a"], Some("a"));
    assert_eq!(model.shown_screen_id(), Some("b"));
    assert_eq!(model.screen("a").unwrap().focused_pane(), Some("a2"));
    assert_eq!(model.screen("b").unwrap().focused_pane(), Some("b2"));
    model.shown = Some("a".into());
    assert_eq!(
        model.selected_pane(&model.snapshot().unwrap().root),
        Some("a2")
    );
}

#[test]
fn older_catalog_does_not_cancel_new_creation_and_refresh_is_coalesced() {
    let mut model = model(&["a"]);
    model.mark_catalog_dirty();
    model.flush_catalog_request(|| Ok(())).unwrap(); // observes mutation 0
    reserve(&mut model, "new", "new-pane", 1);
    model.observe_spawn(model.connection_id, "new-pane", "new-session");
    model
        .flush_catalog_request(|| panic!("one request is already in flight"))
        .unwrap();
    model
        .apply_catalog(model.connection_id, &catalog_event(&["a"], Some("a")))
        .unwrap();
    assert_eq!(model.session_for("new-pane"), Some("new-session"));
    assert!(model.has_pending_create());
    assert_eq!(model.shown_screen_id(), Some("a"));
    model.flush_catalog_request(|| Ok(())).unwrap();
    assert_eq!(model.catalog_in_flight, Some(1));
    model
        .apply_catalog(
            model.connection_id,
            &catalog_event(&["a", "new"], Some("a")),
        )
        .unwrap();
    assert!(!model.has_pending_create());
    assert_eq!(model.shown_screen_id(), Some("new"));
    assert_eq!(
        model.admission_count(),
        1,
        "route and pending pane count once"
    );
}

#[test]
fn failed_refresh_keeps_accepted_reservation_and_can_retry() {
    let mut model = model(&[]);
    reserve(&mut model, "new", "pane", 1);
    let error = model
        .flush_catalog_request(|| Err(capacity("queue full")))
        .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
    assert!(model.catalog_dirty);
    assert_eq!(model.catalog_in_flight, None);
    assert_eq!(model.admission_count(), 1);
    model.flush_catalog_request(|| Ok(())).unwrap();
    model
        .apply_catalog(model.connection_id, &catalog_event(&["new"], Some("new")))
        .unwrap();
    assert_eq!(model.shown_screen_id(), Some("new"));
    assert_eq!(model.admission_count(), 1);
}

#[test]
fn admission_is_global_and_failed_spawn_and_closed_screen_release_it() {
    let mut model = model(&["a", "b"]);
    for i in 0..MAX_ATTACHMENTS {
        let id = if i % 2 == 0 { "a" } else { "b" };
        model
            .models
            .get_mut(id)
            .unwrap()
            .pending_panes
            .insert(format!("pane-{i}"));
    }
    assert!(model.admit_new_pane().is_err());
    model.observe_spawn(model.connection_id, "pane-0", "session-0");
    assert_eq!(model.admission_count(), MAX_ATTACHMENTS);
    model.observe_spawn_failure(model.connection_id, "pane-1");
    assert!(model.admit_new_pane().is_ok());
    let delta = catalog(&mut model, &["b"], Some("b"));
    assert_eq!(delta.removed.len(), 1);
    assert_eq!(model.admission_count(), MAX_ATTACHMENTS / 2 - 1);
}

#[test]
fn rejected_catalog_preserves_routes_and_selection_atomically() {
    let mut model = model(&["a"]);
    model
        .models
        .get_mut("a")
        .unwrap()
        .pending_panes
        .insert("pane".into());
    model.observe_spawn(model.connection_id, "pane", "session");
    model.catalog_in_flight = Some(0);
    let oversized: Vec<_> = (0..=MAX_LOCAL_SCREENS)
        .map(|i| format!("screen-{i}"))
        .collect();
    let ids: Vec<_> = oversized.iter().map(String::as_str).collect();
    assert!(model
        .apply_catalog(model.connection_id, &catalog_event(&ids, None))
        .is_err());
    assert_eq!(model.catalog_in_flight, None);
    model.mark_catalog_dirty();
    model.flush_catalog_request(|| Ok(())).unwrap();
    assert!(model
        .apply_catalog(model.connection_id, &catalog_event(&["a", "a"], None))
        .is_err());
    assert_eq!(model.shown_screen_id(), Some("a"));
    assert_eq!(model.session_for("pane"), Some("session"));
    assert_eq!(model.screens().len(), 1);
    model.mark_catalog_dirty();
    model.flush_catalog_request(|| Ok(())).unwrap();
    model
        .apply_catalog(model.connection_id, &catalog_event(&["a", "b"], Some("b")))
        .unwrap();
    assert_eq!(model.screens().len(), 2);
    assert_eq!(model.shown_screen_id(), Some("a"));
}

#[test]
fn removed_screen_and_old_generation_cannot_reenter_routes() {
    let mut model = model(&["a"]);
    let old = model.connection_id;
    model
        .apply_snapshot(old, &snapshot("a", &["pane"]))
        .unwrap();
    model.observe_spawn(old, "pane", "session");
    catalog(&mut model, &[], None);
    assert!(model.shown_screen_id().is_none());
    assert!(model.observe_spawn(old, "pane", "late").added.is_empty());
    assert!(
        !model
            .apply_snapshot(old, &snapshot("a", &["pane"]))
            .unwrap()
            .snapshot_changed
    );
    assert!(model.routes().is_empty());
    model.reset_connection(Uuid::new_v4());
    model.set_catalog_supported(true);
    model.catalog_in_flight = Some(0);
    model
        .apply_catalog(old, &catalog_event(&["a"], Some("a")))
        .unwrap();
    assert!(model.screens().is_empty());
    assert_eq!(
        model.catalog_in_flight,
        Some(0),
        "stale response does not consume current query"
    );
}

#[test]
fn unknown_active_hint_uses_first_catalog_entry() {
    let mut model = SourceWorkspace::new(Uuid::new_v4());
    model.set_catalog_supported(true);
    catalog(&mut model, &["a", "b"], Some("unlisted"));
    assert_eq!(model.shown_screen_id(), Some("a"));
}

#[test]
fn snapshot_cannot_claim_another_screens_pane_or_session() {
    let mut model = model(&["a", "b"]);
    model
        .apply_snapshot(model.connection_id, &snapshot("a", &["pane"]))
        .unwrap();
    model.observe_spawn(model.connection_id, "pane", "session");
    let before = model.screen("b").unwrap().snapshot().cloned();
    assert!(model
        .apply_snapshot(model.connection_id, &snapshot("b", &["pane"]))
        .is_err());
    assert_eq!(
        model.screen("b").unwrap().snapshot().is_some(),
        before.is_some()
    );
    model
        .apply_snapshot(model.connection_id, &snapshot("b", &["other"]))
        .unwrap();
    assert!(model
        .observe_spawn(model.connection_id, "other", "session")
        .added
        .is_empty());
    assert_eq!(model.session_for("pane"), Some("session"));
    assert!(model.session_for("other").is_none());
}

#[cfg(not(target_os = "windows"))]
mod service {
    use super::*;
    use crate::{EmbeddedService, Event};
    use std::time::Duration;

    struct Window {
        client: Client,
        model: SourceWorkspace,
        output: HashMap<String, Vec<u8>>,
        /// First Screens the service refused because another window's came first.
        refused: Vec<String>,
    }
    impl Window {
        async fn next(&mut self) {
            self.model.flush_catalog(&self.client).unwrap();
            let event: Event =
                tokio::time::timeout(Duration::from_secs(10), self.client.next_event())
                    .await
                    .expect("native event timeout")
                    .expect("native event")
                    .expect("open connection");
            if let Some(output) = event.output() {
                self.output
                    .entry(output.session_id.into())
                    .or_default()
                    .extend_from_slice(output.bytes);
            }
            let Some(value) = event.json() else {
                return;
            };
            let delta = match value["type"].as_str() {
                Some("mux.workspace_snapshot") => self
                    .model
                    .apply_catalog(event.connection_id, value)
                    .unwrap(),
                Some("mux.screen_snapshot") => self
                    .model
                    .apply_snapshot(event.connection_id, value)
                    .unwrap(),
                Some("mux.pane_spawned") => self.model.observe_spawn(
                    event.connection_id,
                    value["paneId"].as_str().unwrap(),
                    value["sessionId"].as_str().unwrap(),
                ),
                Some("attached") => {
                    self.model.observe_attached(
                        event.connection_id,
                        value["sessionId"].as_str().unwrap(),
                    );
                    WorkspaceDelta::default()
                }
                Some("mux.op_failed")
                    if value["op"] == "create_screen"
                        && value["error"] == "the workspace already has screens" =>
                {
                    self.refused
                        .push(value["screenId"].as_str().unwrap_or_default().to_owned());
                    self.model.mark_catalog_dirty();
                    WorkspaceDelta::default()
                }
                Some("mux.op_failed") => panic!("unexpected rejected operation: {value}"),
                _ => WorkspaceDelta::default(),
            };
            for route in delta.removed {
                self.client.detach(&route.session_id).unwrap();
            }
            for route in delta.added {
                self.client.attach(&route.session_id).unwrap();
            }
        }
        async fn until(&mut self, done: impl Fn(&Self) -> bool) {
            tokio::time::timeout(Duration::from_secs(15), async {
                while !done(self) {
                    self.next().await;
                }
            })
            .await
            .expect("workspace condition before timeout");
        }
        fn has_output(&self, session: &str, needle: &[u8]) -> bool {
            self.output
                .get(session)
                .is_some_and(|output| output.windows(needle.len()).any(|part| part == needle))
        }
        fn ready(&self, ids: &ScreenIds) -> bool {
            self.model
                .screen(&ids.screen_id)
                .is_some_and(|screen| screen.snapshot().is_some())
                && self
                    .model
                    .session_for(&ids.pane_id)
                    .is_some_and(|session| self.model.session_ready(session))
        }
    }

    async fn welcomed_window(service: &EmbeddedService) -> Window {
        let mut client = service.connect().await.unwrap();
        let welcome = loop {
            let event = client.next_event().await.unwrap().unwrap();
            if let Some(json) = event.json().filter(|json| json["type"] == "mux.welcome") {
                break json.clone();
            }
        };
        let mut model = SourceWorkspace::new(client.connection_id());
        model.set_catalog_supported(true);
        model.set_screen_names_supported(
            welcome["capabilities"]
                .as_array()
                .is_some_and(|all| all.iter().any(|c| c == "screen-names-v1")),
        );
        model.mark_catalog_dirty();
        let mut window = Window {
            client,
            model,
            output: HashMap::new(),
            refused: Vec::new(),
        };
        window
            .until(|window| window.model.catalog_initialized())
            .await;
        window
    }

    /// mux-protocol, Client Resynchronization, Two windows start against an
    /// empty workspace: both send their first Screen, the service keeps one,
    /// names it, and the other window's catalog drops its own.
    #[tokio::test]
    async fn two_windows_starting_together_share_one_first_screen() {
        if !splitty_core::pty::testing::pty_available() {
            return;
        }
        let service = EmbeddedService::isolated();
        let mut a = welcomed_window(&service).await;
        let mut b = welcomed_window(&service).await;
        assert!(a.model.screens().is_empty() && b.model.screens().is_empty());
        let first_a = a.model.create_first_screen(&a.client).unwrap();
        let first_b = b.model.create_first_screen(&b.client).unwrap();
        a.until(|window| window.ready(&first_a) || !window.refused.is_empty())
            .await;
        b.until(|window| window.ready(&first_b) || !window.refused.is_empty())
            .await;
        let (winner, loser, kept) = if a.refused.is_empty() {
            (&mut a, &mut b, first_a)
        } else {
            (&mut b, &mut a, first_b)
        };
        assert!(winner.refused.is_empty());
        assert_eq!(loser.refused.len(), 1);
        loser
            .until(|window| {
                !window.model.has_pending_create()
                    && window.model.screens().len() == 1
                    && window.model.screens()[0].id.as_str() == kept.screen_id
            })
            .await;
        assert_eq!(loser.model.screens()[0].name.as_deref(), Some("Screen 1"));
        assert_eq!(
            loser.model.shown_screen_id(),
            Some(kept.screen_id.as_str()),
            "the loser shows the service's Screen"
        );
        winner
            .until(|window| window.model.screens().len() == 1)
            .await;
        assert_eq!(winner.model.screens()[0].name.as_deref(), Some("Screen 1"));
        service.close().await.unwrap();
    }

    #[tokio::test]
    async fn local_screens_keep_live_sessions_through_switch_rename_close_and_reopen() {
        if !splitty_core::pty::testing::pty_available() {
            return;
        }
        let service = EmbeddedService::isolated();
        let mut client = service.connect().await.unwrap();
        loop {
            let event = client.next_event().await.unwrap().unwrap();
            if event
                .json()
                .is_some_and(|json| json["type"] == "mux.welcome")
            {
                break;
            }
        }
        let mut model = SourceWorkspace::new(client.connection_id());
        model.set_catalog_supported(true);
        model.set_tab_selection_supported(true);
        model.mark_catalog_dirty();
        let mut window = Window {
            client,
            model,
            output: HashMap::new(),
            refused: Vec::new(),
        };
        window
            .until(|window| window.model.catalog_initialized())
            .await;
        let a = window.model.create_screen(&window.client, "First").unwrap();
        window.until(|window| window.ready(&a)).await;
        let session_a = window.model.session_for(&a.pane_id).unwrap().to_owned();
        window.client.activity(true).unwrap();
        window.client.resize(&session_a, 91, 29, true).unwrap();
        window
            .client
            .input(&session_a, "printf '\\nNATIVE_A_%s\\n' \"$$\"\n")
            .unwrap();
        window
            .until(|window| window.has_output(&session_a, b"NATIVE_A_"))
            .await;
        // Exact placement uses the same ordered connection as output. Reorder
        // hidden tabs without replacing the canonical slot or selecting them.
        window.model.set_tab_placement_supported(true);
        let tab_b = window.model.new_tab(&window.client, &a.pane_id).unwrap();
        window
            .until(|window| {
                window
                    .model
                    .session_for(&tab_b)
                    .is_some_and(|session| window.model.session_ready(session))
            })
            .await;
        let tab_c = window.model.new_tab(&window.client, &a.pane_id).unwrap();
        window
            .until(|window| {
                window
                    .model
                    .session_for(&tab_c)
                    .is_some_and(|session| window.model.session_ready(session))
            })
            .await;
        let session_tab = window.model.session_for(&tab_b).unwrap().to_owned();
        let split = window
            .model
            .split(&window.client, &a.pane_id, Axis::Horizontal)
            .unwrap();
        window
            .until(|window| {
                window
                    .model
                    .session_for(&split)
                    .is_some_and(|session| window.model.session_ready(session))
            })
            .await;
        window.model.select_tab(&a.pane_id);
        let original_slot = window.model.focused_slot_id().unwrap().to_owned();
        assert!(window.model.toggle_maximize_focused());
        let drag = window.model.capture_drag(&tab_b).unwrap();
        window
            .model
            .place_tab(
                &window.client,
                drag,
                original_slot.clone(),
                Some(a.pane_id.clone()),
            )
            .unwrap();
        window
            .until(|window| !window.model.placement_pending())
            .await;
        assert_eq!(window.model.focused_pane(), Some(a.pane_id.as_str()));
        assert_eq!(
            window.model.maximized_slot_id(),
            Some(original_slot.as_str())
        );
        assert_eq!(window.model.session_for(&tab_b), Some(session_tab.as_str()));
        assert!(window
            .model
            .cycle_tab(
                window.client.connection_id(),
                &a.screen_id,
                &original_slot,
                TabStep::Previous
            )
            .unwrap());
        assert_eq!(window.model.focused_pane(), Some(tab_b.as_str()));
        assert!(!window
            .model
            .cycle_tab(
                window.client.connection_id(),
                &a.screen_id,
                &original_slot,
                TabStep::Previous
            )
            .unwrap());
        let target = window
            .model
            .snapshot()
            .unwrap()
            .root
            .find_slot(&PaneId::from(split.as_str()))
            .unwrap()
            .id()
            .to_string();
        let drag = window.model.capture_drag(&tab_b).unwrap();
        window
            .model
            .place_tab(&window.client, drag, target.clone(), Some(split.clone()))
            .unwrap();
        window
            .until(|window| !window.model.placement_pending())
            .await;
        assert_eq!(window.model.focused_pane(), Some(tab_b.as_str()));
        assert_eq!(window.model.focused_slot_id(), Some(target.as_str()));
        assert_eq!(window.model.maximized_slot_id(), None);
        assert_eq!(window.model.session_for(&tab_b), Some(session_tab.as_str()));
        window
            .client
            .input(&session_tab, "printf 'TAB_%s\\n' 'ALIVE'\n")
            .unwrap();
        window
            .until(|window| window.has_output(&session_tab, b"TAB_ALIVE"))
            .await;
        window.model.select_tab(&a.pane_id);
        let b = window
            .model
            .create_screen(&window.client, "Second")
            .unwrap();
        window
            .until(|window| window.ready(&b) && window.model.screens().len() == 2)
            .await;
        let session_b = window.model.session_for(&b.pane_id).unwrap().to_owned();
        assert_ne!(session_a, session_b);
        assert_eq!(window.model.shown_screen_id(), Some(b.screen_id.as_str()));
        window.client.hide(&session_a).unwrap();
        window.client.resize(&session_b, 80, 24, true).unwrap();
        // Output and a real terminal-status reply continue on the hidden route.
        window.client.input(&session_a,"bash -c 'printf \"\\033[6n\"; IFS= read -r -s -d R reply; printf \"\\nHIDDEN_REPLY_OK\\n\"'\n").unwrap();
        window
            .until(|window| window.has_output(&session_a, b"\x1b[6n"))
            .await;
        window.client.input(&session_a, "\x1b[1;1R").unwrap();
        window
            .until(|window| window.has_output(&session_a, b"\r\nHIDDEN_REPLY_OK\r\n"))
            .await;
        window
            .model
            .rename_screen(&window.client, &a.screen_id, "Renamed")
            .unwrap();
        window
            .until(|window| {
                window.model.screens().iter().any(|screen| {
                    screen.id.as_str() == a.screen_id && screen.name.as_deref() == Some("Renamed")
                })
            })
            .await;
        window
            .model
            .switch_screen(&window.client, &a.screen_id)
            .unwrap();
        assert_eq!(
            window.model.session_for(&a.pane_id),
            Some(session_a.as_str())
        );
        assert!(window.model.session_ready(&session_a));
        window.client.hide(&session_b).unwrap();
        window.client.resize(&session_a, 91, 29, true).unwrap();
        window
            .model
            .close_screen(&window.client, &b.screen_id)
            .unwrap();
        window
            .until(|window| window.model.screens().len() == 1)
            .await;
        assert_eq!(
            window.model.session_for(&a.pane_id),
            Some(session_a.as_str())
        );
        assert!(window.model.session_for(&b.pane_id).is_none());
        assert!(window
            .model
            .observe_spawn(window.model.connection_id(), &b.pane_id, &session_b)
            .added
            .is_empty());
        window
            .model
            .close_screen(&window.client, &a.screen_id)
            .unwrap();
        window
            .until(|window| window.model.screens().is_empty())
            .await;
        assert!(window.model.routes().is_empty());
        assert!(window.model.shown_screen_id().is_none());
        let c = window
            .model
            .create_screen(&window.client, "New screen")
            .unwrap();
        window.until(|window| window.ready(&c)).await;
        assert_ne!(c.screen_id, a.screen_id);
        assert_ne!(
            window.model.session_for(&c.pane_id),
            Some(session_a.as_str())
        );
        window.client.finish().await.unwrap();
        service.close().await.unwrap();
    }

    #[tokio::test]
    async fn maximized_projection_withdraws_only_hidden_size_claim_and_restores_measured_size() {
        if !splitty_core::pty::testing::pty_available() {
            return;
        }
        let service = EmbeddedService::isolated();
        let mut client = service.connect().await.unwrap();
        loop {
            if client
                .next_event()
                .await
                .unwrap()
                .unwrap()
                .json()
                .is_some_and(|json| json["type"] == "mux.welcome")
            {
                break;
            }
        }
        let mut model = SourceWorkspace::new(client.connection_id());
        model.set_catalog_supported(true);
        model.mark_catalog_dirty();
        let mut window = Window {
            client,
            model,
            output: HashMap::new(),
            refused: Vec::new(),
        };
        window
            .until(|window| window.model.catalog_initialized())
            .await;
        let ids = window
            .model
            .create_screen(&window.client, "Claims")
            .unwrap();
        window.until(|window| window.ready(&ids)).await;
        let second = window
            .model
            .split(&window.client, &ids.pane_id, Axis::Horizontal)
            .unwrap();
        window
            .until(|window| {
                window
                    .model
                    .session_for(&second)
                    .is_some_and(|session| window.model.session_ready(session))
            })
            .await;
        let first_session = window.model.session_for(&ids.pane_id).unwrap().to_owned();
        let second_session = window.model.session_for(&second).unwrap().to_owned();
        assert_ne!(first_session, second_session);
        assert_eq!(window.model.displayed_panes().len(), 2);

        // A second attached client gives the hidden terminal a distinct size
        // claimant, so its PTY size proves our claim was really withdrawn.
        let mut other = service.connect().await.unwrap();
        loop {
            if other
                .next_event()
                .await
                .unwrap()
                .unwrap()
                .json()
                .is_some_and(|json| json["type"] == "mux.welcome")
            {
                break;
            }
        }
        other.attach(&second_session).unwrap();
        loop {
            if other
                .next_event()
                .await
                .unwrap()
                .unwrap()
                .json()
                .is_some_and(|json| json["type"] == "attached")
            {
                break;
            }
        }
        other.activity(true).unwrap();
        other.resize(&second_session, 120, 40, true).unwrap();
        window.client.activity(true).unwrap();
        window.client.resize(&second_session, 73, 19, true).unwrap();
        window
            .client
            .input(&second_session, "printf 'BEFORE_%s\\n' \"$(stty size)\"\n")
            .unwrap();
        window
            .until(|window| window.has_output(&second_session, b"BEFORE_19 73"))
            .await;

        assert!(window.model.focus_pane(&ids.pane_id));
        let before = window.model.displayed_panes();
        assert!(window.model.toggle_maximize_focused());
        assert_eq!(window.model.displayed_panes(), vec![ids.pane_id.clone()]);
        for pane in before
            .iter()
            .filter(|pane| !window.model.is_displayed_pane(pane))
        {
            window
                .client
                .hide(window.model.session_for(pane).unwrap())
                .unwrap();
        }
        window
            .client
            .input(&second_session, "printf 'HIDDEN_%s\\n' \"$(stty size)\"\n")
            .unwrap();
        window
            .until(|window| window.has_output(&second_session, b"HIDDEN_40 120"))
            .await;
        assert_eq!(
            window.model.session_for(&second),
            Some(second_session.as_str())
        );
        let tab = window.model.new_tab(&window.client, &ids.pane_id).unwrap();
        window
            .until(|window| {
                window
                    .model
                    .session_for(&tab)
                    .is_some_and(|session| window.model.session_ready(session))
            })
            .await;
        assert_eq!(
            window.model.maximized_slot_id(),
            Some(window.model.focused_slot_id().unwrap())
        );
        assert_eq!(window.model.displayed_panes(), vec![tab.clone()]);
        let close = window
            .model
            .assess_close(
                3,
                CloseTarget::Screen {
                    screen: ids.screen_id.clone(),
                },
            )
            .unwrap();
        assert!(close.affected.iter().any(
            |item| matches!(&item.identity, CloseIdentity::Pane { pane, .. } if pane == &second)
        ));

        assert!(window.model.toggle_maximize_focused());
        assert_eq!(window.model.displayed_panes().len(), 2);
        window.client.activity(true).unwrap();
        window.client.resize(&second_session, 73, 19, true).unwrap();
        window
            .client
            .input(
                &second_session,
                "printf 'RESTORED_%s\\n' \"$(stty size)\"\n",
            )
            .unwrap();
        window
            .until(|window| window.has_output(&second_session, b"RESTORED_19 73"))
            .await;
        assert_eq!(
            window.model.session_for(&second),
            Some(second_session.as_str())
        );
        assert!(window.model.toggle_maximize_focused());
        let retained = window.model.maximized_slot_id().unwrap().to_owned();
        assert!(window
            .model
            .split(&window.client, "missing-pane", Axis::Horizontal)
            .is_err());
        assert_eq!(
            window.model.maximized_slot_id(),
            Some(retained.as_str()),
            "failed admission preserves view"
        );
        let target = window
            .model
            .snapshot()
            .unwrap()
            .root
            .find_slot(&PaneId::from(second.as_str()))
            .unwrap()
            .id()
            .to_string();
        let drag = window.model.capture_drag(&tab).unwrap();
        assert!(window
            .model
            .move_pane(&window.client, drag, target, MovePlacement::Tab)
            .unwrap());
        assert_eq!(
            window.model.maximized_slot_id(),
            None,
            "admitted move restores full view"
        );
        window
            .until(|window| {
                window.model.snapshot().is_some_and(|screen| {
                    screen
                        .root
                        .find_slot(&PaneId::from(tab.as_str()))
                        .is_some_and(|slot| slot.id().as_str() != retained)
                })
            })
            .await;
        assert!(window.model.focus_pane(&second));
        assert!(window.model.toggle_maximize_focused());
        let added = window
            .model
            .split(&window.client, &second, Axis::Vertical)
            .unwrap();
        assert_eq!(
            window.model.maximized_slot_id(),
            None,
            "admitted split restores full view"
        );
        window
            .until(|window| {
                window
                    .model
                    .session_for(&added)
                    .is_some_and(|session| window.model.session_ready(session))
            })
            .await;
        other.finish().await.unwrap();
        window.client.finish().await.unwrap();
        service.close().await.unwrap();
    }
}

#[test]
fn relative_screen_order_keeps_selection_and_waits_for_post_mutation_catalog() {
    let mut workspace = model(&["a", "b", "c"]);
    workspace.set_screen_placement_supported(true);
    let connection = workspace.connection_id();
    workspace
        .apply_snapshot(connection, &terminal_snapshot("a", "p", "s", false))
        .unwrap();
    let token = workspace.terminal_token("p").unwrap();
    let route_generation = workspace.route_generation();
    workspace.mark_catalog_dirty();
    workspace.flush_catalog_request(|| Ok(())).unwrap();
    let before_mutation = workspace.mutation_generation();
    assert!(workspace
        .move_screen_with("c", Some("a"), || Ok(()))
        .unwrap());
    assert_eq!(workspace.mutation_generation(), before_mutation + 1);
    assert_eq!(
        workspace.catalog_request_generation(),
        Some(before_mutation)
    );
    assert_eq!(
        workspace
            .screens()
            .iter()
            .map(|entry| entry.id.as_str())
            .collect::<Vec<_>>(),
        ["a", "b", "c"]
    );
    workspace
        .apply_catalog(connection, &catalog_event(&["a", "b", "c"], Some("c")))
        .unwrap();
    assert_eq!(workspace.shown_screen_id(), Some("a"));
    assert!(workspace
        .flush_catalog_request(|| Err(io::ErrorKind::WouldBlock.into()))
        .is_err());
    assert_eq!(workspace.catalog_request_generation(), None);
    workspace.flush_catalog_request(|| Ok(())).unwrap();
    assert_eq!(
        workspace.catalog_request_generation(),
        Some(before_mutation + 1)
    );
    // An independently created Screen remains in the observed result.
    workspace
        .apply_catalog(connection, &catalog_event(&["c", "a", "b", "d"], Some("c")))
        .unwrap();
    assert_eq!(
        workspace
            .screens()
            .iter()
            .map(|entry| entry.id.as_str())
            .collect::<Vec<_>>(),
        ["c", "a", "b", "d"]
    );
    assert_eq!(workspace.shown_screen_id(), Some("a"));
    assert_eq!(workspace.terminal_token("p"), Some(token));
    assert_eq!(workspace.route_generation(), route_generation);
    let generation = workspace.mutation_generation();
    assert!(!workspace
        .move_screen_with("c", Some("a"), || panic!(
            "unchanged order sends no operation"
        ))
        .unwrap());
    assert!(!workspace
        .move_screen_with("a", Some("a"), || panic!("self anchor sends no operation"))
        .unwrap());
    assert!(!workspace
        .move_screen_with("d", None, || panic!("already last sends no operation"))
        .unwrap());
    assert!(workspace
        .move_screen_with("d", Some("gone"), || panic!(
            "removed anchor sends no operation"
        ))
        .is_err());
    assert!(workspace
        .move_screen_with("d", Some("a"), || Err(io::ErrorKind::WouldBlock.into()))
        .is_err());
    assert_eq!(workspace.mutation_generation(), generation);
    let mut refreshed = false;
    workspace
        .flush_catalog_request(|| {
            refreshed = true;
            Ok(())
        })
        .unwrap();
    assert!(
        !refreshed,
        "failed admission does not reserve a post-operation read"
    );
}

#[test]
fn relative_screen_order_requires_both_capabilities_without_legacy_fallback() {
    let mut workspace = model(&["a", "b"]);
    assert!(workspace
        .move_screen_with("b", Some("a"), || panic!("missing placement capability"))
        .is_err());
    workspace.set_screen_placement_supported(true);
    workspace.set_catalog_supported(false);
    assert!(workspace
        .move_screen_with("b", Some("a"), || panic!("missing catalog capability"))
        .is_err());
    workspace.set_catalog_supported(true);
    workspace.ready = false;
    assert!(workspace
        .move_screen_with("b", Some("a"), || panic!("disconnected local source"))
        .is_err());
    workspace.reset_connection(Uuid::new_v4());
    assert!(
        !workspace.screen_placement_supported,
        "new connection must advertise its own support"
    );
}
#[test]
fn a_remote_move_to_a_new_screen_holds_its_place_until_the_host_answers() {
    let mut remote = SourceWorkspace::remote(
        SourceId::initial(Uuid::new_v4()),
        Uuid::new_v4(),
        "host.test".into(),
        ConnectionBudget::default(),
    );
    remote.set_catalog_supported(true);
    catalog(&mut remote, &["a"], Some("a"));
    remote.open_existing("a").unwrap();
    let connection = remote.connection_id();
    remote
        .apply_snapshot(connection, &terminal_snapshot("a", "p", "s", false))
        .unwrap();
    let source = remote.capture_pane_action("p").unwrap();
    let mut sent = None;
    remote
        .transfer_with(
            Uuid::new_v4(),
            source,
            ScreenTransferTarget::New {
                screen_id: "n".into(),
            },
            |from, pane, to, create| {
                sent = Some((from.to_owned(), pane.to_owned(), to.to_owned(), create));
                Ok(())
            },
        )
        .unwrap();
    assert_eq!(
        sent,
        Some(("a".into(), "p".into(), "n".into(), true)),
        "the host is asked to make the Screen"
    );
    assert!(remote.screens().iter().any(|info| info.id.as_str() == "n"));
    // A catalog from before the move does not yet have the new Screen.
    catalog(&mut remote, &["a"], Some("a"));
    assert!(!remote.is_missing("n"));
    let result = remote.finish_transfer(Some("lost".into())).unwrap();
    assert!(matches!(
        result.outcome,
        ScreenTransferOutcome::Unverified(_)
    ));
    assert!(
        !remote.screens().iter().any(|info| info.id.as_str() == "n"),
        "a Screen the host never made leaves the window again"
    );
}

#[test]
fn shell_hint_is_optional_and_scoped_to_the_current_attachment() {
    let mut source = model(&["a"]);
    let connection = source.connection_id();
    source
        .apply_snapshot(connection, &terminal_snapshot("a", "p", "s", false))
        .unwrap();
    let route = source.terminal_token("p").unwrap();
    assert_eq!(source.local_shell_pid(&route), None);
    assert!(!source.attach_with_pid(Uuid::new_v4(), "s", Some(5)));
    assert!(source.attach_with_pid(connection, "s", Some(42)));
    assert!(!source.attach_with_pid(connection, "s", Some(9)));
    assert_eq!(source.local_shell_pid(&route), Some(42));

    // Even the same screen, pane, session and PID need their own host bridge.
    let mut remote = SourceWorkspace::remote(
        SourceId::initial(Uuid::new_v4()),
        Uuid::new_v4(),
        "host.test".into(),
        ConnectionBudget::default(),
    );
    remote.set_catalog_supported(true);
    catalog(&mut remote, &["a"], Some("a"));
    remote.open_existing("a").unwrap();
    let host = remote.connection_id();
    remote
        .apply_snapshot(host, &terminal_snapshot("a", "p", "s", false))
        .unwrap();
    assert!(remote.attach_with_pid(host, "s", Some(42)));
    let host_route = remote.terminal_token("p").unwrap();
    assert!(remote.remote_agent_endpoint(&host_route).is_none());
    let (hub, _stream) = splitty_agent::Hub::start_remote(|_| Ok(()));
    let hub = Arc::new(hub);
    remote.set_remote_agents(Some((hub.clone(), vec![])));
    let (endpoint, pid) = remote.remote_agent_endpoint(&host_route).unwrap();
    assert!(Arc::ptr_eq(&endpoint, &hub));
    assert_eq!(pid, 42);
    assert_eq!(remote.local_shell_pid(&host_route), None);
    assert_eq!(source.local_shell_pid(&host_route), None);
    assert!(remote.remote_agent_endpoint(&route).is_none());
    remote.set_remote_agents(None);
    assert!(remote.remote_agent_endpoint(&host_route).is_none());
    assert_eq!(source.local_shell_pid(&route), Some(42));
    source.reset_connection(Uuid::new_v4());
    assert_eq!(source.local_shell_pid(&route), None);
}
