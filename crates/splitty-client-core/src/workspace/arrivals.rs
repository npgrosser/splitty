//! A document that a program shows comes to the front of its group in the
//! window that holds its Screen (`viewer-panes`, A Document Comes To The
//! Front). Where it would cover something in use it waits behind, with a mark.
use super::*;

impl ScreenModel {
    /// Note the documents that `next` shows for the first time or again. What
    /// the first state of a Screen has was there before.
    pub(super) fn note_arrivals(&mut self, next: &ScreenState) {
        if let Some(last) = self.server_snapshot() {
            let arrived = arrivals(last, next);
            self.arrived.extend(arrived);
        }
    }

    /// The same for the time between two connections, whose first state says
    /// nothing about it. `last` is this Screen on the one before.
    pub(super) fn note_missed(&mut self, last: &Self) {
        if let (Some(last), Some(next)) = (last.server_snapshot(), self.server_snapshot()) {
            let arrived = arrivals(last, next);
            self.arrived.extend(arrived);
        }
    }

    /// Bring what has arrived to the front of its group. The keyboard goes
    /// along where it was in the pane that the document covers. `written` are
    /// the panes that somebody writes in.
    pub(super) fn show_arrivals(&mut self, written: &[&str]) {
        let arrived = std::mem::take(&mut self.arrived);
        let Some(screen) = self.snapshot.clone() else {
            return;
        };
        for document in arrived {
            let Some(slot) = find_slot(&screen, &document) else {
                continue;
            };
            let Some(front) = self.selected_pane(slot).map(str::to_owned) else {
                continue;
            };
            if front == document {
                continue;
            }
            if written.contains(&front.as_str()) || self.stays_in_front(&screen, &front, &document)
            {
                self.waiting.insert(document);
                continue;
            }
            // Shown again, it comes back from where it was put aside alone.
            let id = slot.id().as_str();
            if self.is_minimized_alone(&document) {
                if self.is_minimized(id) {
                    self.waiting.insert(document);
                    continue;
                }
                self.bring_back(id, &document);
            }
            if self.focused_pane.as_ref() == Some(&front) {
                self.focused_pane = Some(document.clone());
            }
            self.waiting.remove(&document);
            self.show_tab(slot.id().to_string(), document);
        }
    }

    /// A document covers the terminal that it was opened from and other
    /// documents, except one that a process waits for the review of.
    fn stays_in_front(&self, screen: &ScreenState, front: &str, document: &str) -> bool {
        let viewer = |pane: &str| screen.panes.get(&PaneId::from(pane))?.viewer.as_ref();
        if viewer(front).is_some() {
            return self.review_waits.contains_key(front);
        }
        let origin = viewer(document).and_then(|viewer| viewer.origin_pane_id.as_ref());
        origin.is_none_or(|origin| origin.as_str() != front)
    }

    /// Have a document that covers the terminal it was opened from, as a tab of
    /// the same group, give way to it. The keyboard goes along where the
    /// document had it.
    pub(super) fn uncover_terminal(&mut self, document: &str) -> bool {
        let covered = self.snapshot().and_then(|screen| {
            let slot = find_slot(screen, document)?;
            let LayoutNode::Slot { id, pane_ids, .. } = slot else {
                return None;
            };
            let viewer = screen.panes.get(&PaneId::from(document))?.viewer.as_ref()?;
            let origin = viewer.origin_pane_id.as_ref()?;
            let covers = self.selected_pane(slot) == Some(document)
                && pane_ids.contains(origin)
                && !self.minimized.holds_tab(origin.as_str());
            covers.then(|| (id.to_string(), origin.to_string()))
        });
        let Some((slot, terminal)) = covered else {
            return false;
        };
        if self.focused_pane.as_deref() == Some(document) {
            self.focused_pane = Some(terminal.clone());
        }
        self.show_tab(slot, terminal);
        true
    }

    /// Whether a document waits behind the tab that its group shows.
    pub(super) fn document_waits(&self, pane: &str) -> bool {
        self.waiting.contains(pane)
    }

    /// Take over the mark of a document that has come from another Screen.
    /// Returns whether it is here.
    fn take_mark(&mut self, document: &str) -> bool {
        let slot = self.snapshot().and_then(|it| find_slot(it, document));
        let Some(slot) = slot else {
            return false;
        };
        if self.selected_pane(slot) != Some(document) {
            self.waiting.insert(document.to_owned());
        }
        true
    }
}

/// The documents that `next` shows for the first time since `last`, or again.
fn arrivals(last: &ScreenState, next: &ScreenState) -> Vec<String> {
    let revision = |screen: &ScreenState, pane: &PaneId| {
        let viewer = screen.panes.get(pane)?.viewer.as_ref()?;
        Some(viewer.revision)
    };
    let is_active = |pane: &&PaneId| {
        matches!(find_slot(next, pane.as_str()), Some(LayoutNode::Slot { active_pane_id, .. })
            if active_pane_id.as_ref() == Some(*pane))
    };
    let panes = next.panes.keys();
    // A pane that was not there has no revision, which is the least.
    let shown = panes.filter(|pane| revision(next, pane) > revision(last, pane));
    shown.filter(is_active).map(ToString::to_string).collect()
}

/// The documents that waited on the Screens of a source before its last event,
/// each with its Screen. One that moves to another Screen keeps its mark, though
/// the two Screens can report it one after the other.
#[derive(Clone, Default)]
pub(super) struct Marks(Vec<(String, String)>);

impl Marks {
    /// More of them are not remembered while no Screen has them.
    const LIMIT: usize = 64;

    /// Take in what waits, before a state of the service can move it.
    pub(super) fn note(&mut self, screens: &HashMap<String, ScreenModel>) {
        self.0
            .retain(|(id, document)| !is_on(screens, id, document));
        self.0.truncate(Self::LIMIT);
        for (id, screen) in screens {
            let waiting = screen.waiting.iter();
            self.0
                .extend(waiting.map(|document| (id.clone(), document.clone())));
        }
    }

    /// Give the marks that a Screen has lost to the Screen that has the
    /// document now. The others wait for it.
    pub(super) fn follow(&mut self, screens: &mut HashMap<String, ScreenModel>) {
        self.0.retain(|(id, document)| {
            !is_on(screens, id, document)
                && !screens
                    .values_mut()
                    .any(|screen| screen.take_mark(document))
        });
    }
}

fn is_on(screens: &HashMap<String, ScreenModel>, id: &str, document: &str) -> bool {
    let screen = screens.get(id).and_then(ScreenModel::snapshot);
    screen.is_some_and(|screen| find_slot(screen, document).is_some())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A window whose Screen has the terminals `a` and `b` as the tabs of one
    /// group, with `a` in front and focused, and `c` beside it.
    fn window() -> ScreenModel {
        let ids = ScreenIds {
            screen_id: "screen".into(),
            pane_id: "a".into(),
        };
        let mut model = ScreenModel::new(ids, Uuid::new_v4());
        let terminal = |id: &str| {
            (
                id.to_owned(),
                json!({"id": id, "sessionId": format!("s{id}")}),
            )
        };
        let session = |id: &str| {
            (
                format!("s{id}"),
                json!({"id": format!("s{id}"), "status": "running"}),
            )
        };
        let of = |entry: &dyn Fn(&str) -> (String, Value)| {
            Value::Object(["a", "b", "c"].map(entry).into_iter().collect())
        };
        let screen = json!({
            "id": "screen", "revision": 1,
            "root": {"type": "split", "id": "root", "axis": "horizontal", "sizes": [0.5, 0.5], "children": [
                {"type": "slot", "id": "group", "paneIds": ["a", "b"], "activePaneId": "a"},
                {"type": "slot", "id": "beside", "paneIds": ["c"]}]},
            "panes": of(&terminal), "sessions": of(&session),
        });
        arrive(&mut model, screen, &[]);
        model
    }

    /// The window takes over a state of the Screen while `written` are in use.
    fn arrive(model: &mut ScreenModel, screen: Value, written: &[&str]) {
        let event = json!({"type": "mux.screen_snapshot", "screen": screen});
        let connection = model.connection_id;
        assert!(
            model
                .apply_snapshot(connection, &event)
                .unwrap()
                .snapshot_changed
        );
        model.show_arrivals(written);
    }

    /// The service's next state, in which `terminal` has opened `path`.
    fn opened(model: &ScreenModel, terminal: &str, path: &str) -> (Value, String) {
        let op = json!({
            "type": "open_viewer", "paneId": terminal, "placement": "tab",
            "source": {"kind": "file", "path": path},
        });
        let op = serde_json::from_value(op).unwrap();
        let last = model.server_snapshot().unwrap().clone();
        let (mut next, _) = mux::reduce_screen(last, op).unwrap();
        next.revision += 1;
        let document = next.panes.values().find(|pane| {
            matches!(pane.viewer.as_ref().map(|viewer| &viewer.source),
                Some(splitty_core::mux::ViewerSource::File { path: shown, .. }) if shown == path)
        });
        let document = document.unwrap().id.to_string();
        (serde_json::to_value(next).unwrap(), document)
    }

    fn open(model: &mut ScreenModel, terminal: &str, path: &str, written: &[&str]) -> String {
        let (screen, document) = opened(model, terminal, path);
        arrive(model, screen, written);
        document
    }

    #[test]
    fn a_document_covers_its_terminal_and_takes_the_keyboard_from_there_only() {
        let mut model = window();
        let plan = open(&mut model, "a", "/plan.md", &[]);
        assert_eq!(model.displayed_panes(), [plan.as_str(), "c"]);
        assert_eq!(model.focused_pane(), Some(plan.as_str()));

        // Shown again, after the user went back to the terminal.
        model.select_tab("a");
        assert_eq!(open(&mut model, "a", "/plan.md", &[]), plan);
        assert_eq!(model.displayed_panes(), [plan.as_str(), "c"]);

        // Another state without a new document moves nothing.
        model.select_tab("a");
        let mut same = model.server_snapshot().unwrap().clone();
        same.revision += 1;
        arrive(&mut model, serde_json::to_value(same).unwrap(), &[]);
        assert_eq!(model.displayed_panes(), ["a", "c"]);

        // The keyboard is elsewhere and stays there.
        model.focus_pane("c");
        let notes = open(&mut model, "a", "/notes.md", &[]);
        assert_eq!(model.displayed_panes(), [notes.as_str(), "c"]);
        assert_eq!(model.focused_pane(), Some("c"));
    }

    #[test]
    fn a_document_put_aside_comes_back_when_it_is_shown_again() {
        let mut model = window();
        let plan = open(&mut model, "a", "/plan.md", &[]);
        assert!(model.minimize_tab("group", &plan));
        assert!(model.focus_pane("a"));
        // Somebody writes in the terminal: it stays where it is, with a mark.
        open(&mut model, "a", "/plan.md", &["a"]);
        assert!(model.is_minimized_alone(&plan) && model.document_waits(&plan));
        assert_eq!(model.focused_pane(), Some("a"));
        open(&mut model, "a", "/plan.md", &[]);
        assert!(!model.is_minimized_tab(&plan));
        assert_eq!(model.focused_pane(), Some(plan.as_str()));
        assert_eq!(model.displayed_panes(), [plan.as_str(), "c"]);
        // Its group is aside as well: nothing comes back by itself, and the
        // group keeps the tab that it had in front.
        assert!(model.minimize_tab("group", &plan));
        assert_eq!(model.focused_pane(), Some("b"));
        assert!(model.minimize("group", "b"));
        open(&mut model, "b", "/plan.md", &[]);
        assert_eq!(model.displayed_panes(), ["c"]);
        assert_eq!(model.focused_pane(), Some("c"));
        assert_eq!(model.minimized()[1].shown, "b");
        assert!(model.document_waits(&plan));
    }

    #[test]
    fn an_answered_document_gives_way_to_the_terminal_that_it_covers() {
        let mut model = window();
        let plan = open(&mut model, "a", "/plan.md", &[]);
        assert!(model.uncover_terminal(&plan));
        assert_eq!(model.displayed_panes(), ["a", "c"]);
        assert_eq!(model.focused_pane(), Some("a"));
        assert!(!model.uncover_terminal(&plan), "it is behind already");

        // The user has gone on in another terminal meanwhile.
        model.select_tab(&plan);
        model.focus_pane("c");
        assert!(model.uncover_terminal(&plan));
        assert_eq!(model.displayed_panes(), ["a", "c"]);
        assert_eq!(model.focused_pane(), Some("c"));

        model.select_tab("b");
        assert!(!model.uncover_terminal(&plan));
        assert_eq!(model.displayed_panes(), ["b", "c"], "another tab in front");
        let beside = open(&mut model, "c", "/notes.md", &[]);
        let mut screen = model.server_snapshot().unwrap().clone();
        screen.revision += 1;
        let document = screen.panes.get_mut(&PaneId::from(beside.as_str()));
        document.unwrap().viewer.as_mut().unwrap().origin_pane_id = Some("a".into());
        arrive(&mut model, serde_json::to_value(screen).unwrap(), &[]);
        assert!(!model.uncover_terminal(&beside), "in another group");
    }

    /// The service's next state, after `op`.
    fn after(model: &ScreenModel, op: Value) -> Value {
        let last = model.server_snapshot().unwrap().clone();
        let op = serde_json::from_value(op).unwrap();
        let (mut next, _) = mux::reduce_screen(last, op).unwrap();
        next.revision += 1;
        serde_json::to_value(next).unwrap()
    }

    /// The menu for a new tab with another shell or an agent needs a terminal to
    /// start from.
    #[test]
    fn a_group_with_a_document_in_front_has_the_terminal_behind_it() {
        fn terminal<'a>(model: &'a ScreenModel, pane: &str) -> Option<&'a str> {
            let slot = find_slot(model.snapshot().unwrap(), pane).unwrap();
            model.slot_terminal(slot)
        }
        let changed = |model: &ScreenModel, change: &dyn Fn(&mut ScreenState)| {
            let mut screen = model.server_snapshot().unwrap().clone();
            screen.revision += 1;
            change(&mut screen);
            serde_json::to_value(screen).unwrap()
        };
        let mut model = window();
        assert_eq!(terminal(&model, "a"), Some("a"));
        let starting = changed(&model, &|screen| {
            screen.panes.get_mut(&"a".into()).unwrap().session_id = None;
        });
        let ready = model.server_snapshot().unwrap().clone();
        arrive(&mut model, starting, &[]);
        assert_eq!(terminal(&model, "a"), None, "not another one instead");
        let ready = ScreenState {
            revision: ready.revision + 2,
            ..ready
        };
        arrive(&mut model, serde_json::to_value(ready).unwrap(), &[]);

        let notes = open(&mut model, "c", "/notes.md", &[]);
        let from_a = changed(&model, &|screen| {
            let notes = screen.panes.get_mut(&notes.as_str().into()).unwrap();
            notes.viewer.as_mut().unwrap().origin_pane_id = Some("a".into());
        });
        arrive(&mut model, from_a, &[]);
        assert_eq!(terminal(&model, &notes), Some("c"), "of its own group");
        model.focus_pane(&notes);
        assert_eq!(model.terminal_in_use(), Some("c"));
        let alone = after(&model, json!({"type": "float_pane", "paneId": notes}));
        arrive(&mut model, alone, &[]);
        model.focus_pane(&notes);
        assert_eq!(terminal(&model, &notes), None);
        assert_eq!(model.terminal_in_use(), Some("a"), "where it came from");
        model.focus_pane("c");
        assert_eq!(model.terminal_in_use(), Some("c"));

        model.select_tab("b");
        let plan = open(&mut model, "b", "/plan.md", &[]);
        assert_eq!(terminal(&model, "a"), Some("b"), "where it was opened from");
        let closed = after(&model, json!({"type": "close_pane", "paneId": "b"}));
        arrive(&mut model, closed, &[]);
        model.select_tab(&plan);
        assert_eq!(terminal(&model, "a"), Some("a"));
        let alone = after(&model, json!({"type": "float_pane", "paneId": plan}));
        arrive(&mut model, alone, &[]);
        model.focus_pane(&plan);
        assert_eq!(model.terminal_in_use(), None, "both are gone");
    }

    /// The window takes over the state after pane `pane` was closed.
    fn close(model: &mut ScreenModel, pane: &str) {
        let closed = after(model, json!({"type": "close_pane", "paneId": pane}));
        arrive(model, closed, &[]);
    }

    /// workspace-model, Active Pane of a Stack.
    #[test]
    fn a_closed_tab_gives_way_to_the_one_shown_before() {
        // The documents are further tabs of the group; `c` is their origin in
        // another group, so that only the order they were shown in counts.
        let with_tabs = || {
            let mut model = window();
            let tabs = ["/x", "/y"].map(|path| open(&mut model, "a", path, &[]));
            let mut screen = model.server_snapshot().unwrap().clone();
            screen.revision += 1;
            for tab in &tabs {
                let tab = screen.panes.get_mut(&tab.as_str().into()).unwrap();
                tab.viewer.as_mut().unwrap().origin_pane_id = Some("c".into());
            }
            arrive(&mut model, serde_json::to_value(screen).unwrap(), &[]);
            (model, tabs)
        };
        let (mut model, [x, y]) = with_tabs();
        for tab in ["a", "b", &x, &y, "b", &y] {
            model.select_tab(tab);
        }
        close(&mut model, &y);
        assert_eq!(model.displayed_panes(), ["b", "c"]);
        assert_eq!(model.focused_pane(), Some("b"), "with the keyboard");
        close(&mut model, "b");
        assert_eq!(model.displayed_panes(), [x.as_str(), "c"]);

        // A tab behind the one in front changes nothing.
        let (mut model, [x, y]) = with_tabs();
        model.select_tab("b");
        close(&mut model, &y);
        assert_eq!(model.displayed_panes(), ["b", "c"]);

        // What is put aside stays there, and a moved tab counts as gone.
        model.select_tab(&x);
        model.select_tab("a");
        assert!(model.minimize_tab("group", &x));
        let moved = after(&model, json!({"type": "float_pane", "paneId": "a"}));
        arrive(&mut model, moved, &[]);
        assert_eq!(model.displayed_panes()[0], "b");
        assert!(model.is_minimized_tab(&x));
    }

    #[test]
    fn a_closed_document_gives_way_to_its_terminal_first() {
        let mut model = window();
        model.select_tab("b");
        let shot = open(&mut model, "b", "/shot.png", &[]);
        model.select_tab("a");
        model.select_tab(&shot);
        close(&mut model, &shot);
        assert_eq!(model.displayed_panes(), ["b", "c"]);
    }

    /// workspace-model, Active Pane of a Stack (Close a document that was
    /// opened from another).
    #[test]
    fn a_closed_document_gives_way_to_the_one_it_was_opened_from() {
        let linked = || {
            let mut model = window();
            model.select_tab("b");
            let plan = open(&mut model, "b", "/plan.md", &[]);
            let notes = open(&mut model, &plan, "/notes.md", &[]);
            assert_eq!(model.displayed_panes(), [notes.as_str(), "c"]);
            (model, plan, notes)
        };
        let (mut model, plan, notes) = linked();
        // Also where another tab was in front in between.
        model.select_tab("a");
        model.select_tab(&notes);
        close(&mut model, &notes);
        assert_eq!(model.displayed_panes(), [plan.as_str(), "c"]);
        assert_eq!(model.focused_pane(), Some(plan.as_str()));
        close(&mut model, &plan);
        assert_eq!(model.displayed_panes(), ["b", "c"]);

        // Put aside, it stays there, and the terminal follows.
        let (mut model, plan, notes) = linked();
        assert!(model.minimize_tab("group", &plan));
        close(&mut model, &notes);
        assert_eq!(model.displayed_panes(), ["b", "c"]);
        assert!(model.is_minimized_tab(&plan));
    }

    /// The order is kept for a new connection.
    #[test]
    fn the_tab_shown_before_outlasts_a_lost_connection() {
        let mut last = window();
        let plan = open(&mut last, "a", "/plan.md", &[]);
        for tab in [plan.as_str(), "b", "a"] {
            last.select_tab(tab);
        }
        let mut model = window();
        let state = serde_json::to_value(last.server_snapshot().unwrap()).unwrap();
        arrive(&mut model, state, &[]);
        model.follow_choices(&last);
        close(&mut model, "a");
        assert_eq!(model.displayed_panes(), ["b", "c"]);
    }

    #[test]
    fn the_keyboard_stays_in_the_group_whose_pane_was_closed() {
        let mut model = window();
        model.focus_pane("c");
        let plan = open(&mut model, "c", "/plan.md", &[]);
        assert_eq!(model.focused_pane(), Some(plan.as_str()));
        let closed = after(&model, json!({"type": "close_pane", "paneId": plan}));
        arrive(&mut model, closed, &[]);
        assert_eq!(model.displayed_panes(), ["a", "c"]);
        assert_eq!(model.focused_pane(), Some("c"));
        // Without the group it goes to the first one.
        let closed = after(&model, json!({"type": "close_pane", "paneId": "c"}));
        arrive(&mut model, closed, &[]);
        assert_eq!(model.focused_pane(), Some("a"));
    }

    #[test]
    fn a_document_waits_behind_what_is_in_use_until_it_was_in_front() {
        let mut model = window();
        let plan = open(&mut model, "a", "/plan.md", &["a"]);
        assert_eq!(model.displayed_panes(), ["a", "c"], "somebody writes");
        assert_eq!(model.focused_pane(), Some("a"));
        assert!(model.document_waits(&plan));
        model.select_tab(&plan);
        assert!(!model.document_waits(&plan));
        model.select_tab("a");
        assert!(!model.document_waits(&plan), "it was in front");

        // Another terminal than the one that shows the document.
        model.select_tab("b");
        let notes = open(&mut model, "a", "/notes.md", &[]);
        assert_eq!(model.displayed_panes(), ["b", "c"]);
        assert!(model.document_waits(&notes));

        // It comes to the front with its terminal in view, or without a tab
        // before it.
        model.select_tab("a");
        open(&mut model, "a", "/notes.md", &[]);
        assert_eq!(model.displayed_panes(), [notes.as_str(), "c"]);
        assert!(!model.document_waits(&notes));
    }

    #[test]
    fn a_document_covers_another_one_unless_its_review_is_asked_for() {
        let mut model = window();
        let plan = open(&mut model, "a", "/plan.md", &[]);
        let (mut screen, notes) = opened(&model, "a", "/notes.md");
        screen["panes"][&plan]["viewer"]["reviewWait"] = json!({"id": "wait-1", "title": "claude"});
        let mut asked = model.clone();
        arrive(&mut asked, screen, &[]);
        assert_eq!(asked.displayed_panes(), [plan.as_str(), "c"]);
        assert!(asked.document_waits(&notes));

        let notes = open(&mut model, "a", "/notes.md", &[]);
        assert_eq!(model.displayed_panes(), [notes.as_str(), "c"]);
    }

    #[test]
    fn only_a_document_in_front_of_its_group_in_the_service_comes_forward() {
        let mut model = window();
        let (mut screen, plan) = opened(&model, "a", "/plan.md");
        screen["root"]["children"][0]["activePaneId"] = json!("b");
        arrive(&mut model, screen, &[]);
        assert_eq!(model.displayed_panes(), ["a", "c"]);
        assert!(!model.document_waits(&plan), "somebody chose another tab");
    }

    #[test]
    fn a_document_no_longer_waits_once_nothing_is_before_it_or_it_is_gone() {
        for closed in ["a", "the document"] {
            let mut model = window();
            let plan = open(&mut model, "a", "/plan.md", &["a"]);
            assert!(model.document_waits(&plan));
            let pane = if closed == "a" { "a" } else { plan.as_str() };
            let op = json!({"type": "close_pane", "paneId": pane});
            let last = model.server_snapshot().unwrap().clone();
            let op = serde_json::from_value(op).unwrap();
            let (mut next, _) = mux::reduce_screen(last, op).unwrap();
            next.revision += 1;
            arrive(&mut model, serde_json::to_value(next).unwrap(), &[]);
            assert!(!model.document_waits(&plan), "{closed}");
            let front = if closed == "a" { plan.as_str() } else { "a" };
            assert_eq!(model.displayed_panes(), [front, "c"]);
        }
    }

    /// A window that opens a Screen, or whose host is back, shows what it
    /// chose before, or what the service has in front.
    #[test]
    fn the_first_state_of_a_screen_brings_no_document_forward() {
        let mut model = window();
        let plan = open(&mut model, "a", "/plan.md", &[]);
        let screen = serde_json::to_value(model.server_snapshot().unwrap()).unwrap();
        model.select_tab("a");
        model.reset_connection(Uuid::new_v4());
        arrive(&mut model, screen.clone(), &[]);
        assert_eq!(model.displayed_panes(), ["a", "c"]);

        let mut other = ScreenModel::new(model.ids.clone(), Uuid::new_v4());
        arrive(&mut other, screen, &[]);
        assert_eq!(other.displayed_panes(), [plan.as_str(), "c"]);
        assert!(!other.document_waits(&plan));
    }
}
