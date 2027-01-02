//! An ordinary idle session says nothing about whether an answer is new.
//! Only infer an outcome across observations of the same live conversation.
use super::*;
use agentctl_protocol::WaitingFor;
use splitty_client_core::workspace::BlockedKind;

pub(super) struct Known {
    pub row: Row,
    pub unseen: bool,
    /// The catalog can still say Busy when the terminal has already finished.
    /// Keep a seen completion through a cleared report until the catalog catches up.
    reported: bool,
}

impl Known {
    pub fn observe(
        row: &Row,
        old: Option<&Self>,
        watching: bool,
        report: Option<ProgramState>,
    ) -> Self {
        let old = old.filter(|old| old.same_conversation(row));
        let current = row
            .session
            .as_ref()
            .filter(|s| s.state.stale != Some(true) && !waiting(s));
        let unseen = !watching
            && report.is_none()
            && current.is_some_and(|s| matches!(s.state.status, Status::Idle | Status::Failed))
            && old.is_some_and(|old| old.unseen || (old.busy() && !old.reported));
        let reported = current.is_some_and(|s| s.state.status == Status::Busy)
            && match report {
                Some(ProgramState::Done | ProgramState::Error) => true,
                None => old.is_some_and(|old| old.reported),
                _ => false,
            };
        Self {
            row: row.clone(),
            unseen,
            reported,
        }
    }

    fn busy(&self) -> bool {
        self.row.session.as_ref().is_some_and(|s| {
            s.state.status == Status::Busy && s.state.stale != Some(true) && !waiting(s)
        })
    }

    fn same_conversation(&self, row: &Row) -> bool {
        let (Some(before), Some(now)) = (self.row.session.as_ref(), row.session.as_ref()) else {
            return false;
        };
        self.row.tab == row.tab && self.row.process == row.process && before.address == now.address
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Activity {
    Request(Option<BlockedKind>),
    Failed,
    Done,
    Working,
    Quiet,
}

impl Activity {
    pub fn of(
        row: &Row,
        report: Option<(ProgramState, Option<BlockedKind>)>,
        unseen: bool,
    ) -> Self {
        if let Some((state, kind)) = report {
            return match state {
                ProgramState::Blocked => Self::Request(kind),
                ProgramState::Working => Self::Working,
                ProgramState::Error if unseen => Self::Failed,
                ProgramState::Done if unseen => Self::Done,
                _ => Self::Quiet,
            };
        }
        let Some(session) = row.session.as_ref().filter(|s| s.state.stale != Some(true)) else {
            return Self::Quiet;
        };
        if waiting(session) {
            return Self::Request(match session.state.waiting_for {
                Some(WaitingFor::Permission) => Some(BlockedKind::Permission),
                Some(WaitingFor::UserInput) => Some(BlockedKind::Question),
                _ => None,
            });
        }
        match session.state.status {
            Status::Busy => Self::Working,
            Status::Idle if unseen => Self::Done,
            Status::Failed if unseen => Self::Failed,
            _ => Self::Quiet,
        }
    }

    pub fn in_inbox(self) -> bool {
        matches!(self, Self::Request(_) | Self::Failed | Self::Done)
    }
}

impl Workspace {
    pub(super) fn agent_activity(&self, view: &PaneView, known: &Known) -> Activity {
        let route = &view.route;
        let record = self
            .model_for_source(route.source_token().source_id())
            .and_then(|source| source.session_program_status(route.session_id()));
        let unseen = match record {
            Some(_) => self.tab_program_status(&route.pane_key()).is_some(),
            None => known.unseen,
        };
        Activity::of(&known.row, record.map(|r| (r.state(), r.kind())), unseen)
    }

    pub(in crate::workspace) fn see_agent_outcome(
        &mut self,
        pane: &PaneKey,
        reported: bool,
    ) -> bool {
        let Some(view) = self.panes.get(pane) else {
            return false;
        };
        self.agents
            .known
            .get_mut(&view.agent_route)
            .is_some_and(|known| {
                if reported && known.busy() {
                    known.reported = true;
                }
                std::mem::take(&mut known.unseen)
            })
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Activity, Address, BlockedKind, Known, ProgramState, Row, Session, SessionState, Shown,
        Status, Tab,
    };
    #[cfg(feature = "ui-test-support")]
    use super::{Arc, VisualTestContext};

    fn row(id: &str, state: Status) -> Row {
        Row {
            tab: Tab {
                route: "a".into(),
                shell: Some(40),
                picker: false,
                link: None,
            },
            process: None,
            backend: "codex".into(),
            session: Some(Session::new(
                Address::new("codex", id).unwrap(),
                SessionState::new(state),
            )),
            shown: Some(Shown::Session),
            compare: false,
            interactive: true,
            fresh: None,
            at: None,
            preview: None,
        }
    }

    #[test]
    fn only_a_turn_that_ended_out_of_sight_is_new() {
        let idle = row("one", Status::Idle);
        let busy = Known::observe(&row("one", Status::Busy), None, false, None);
        assert!(!Known::observe(&idle, None, false, None).unseen);
        assert!(!Known::observe(&idle, Some(&busy), true, None).unseen);
        assert!(!Known::observe(&row("two", Status::Idle), Some(&busy), false, None).unseen);
        let mut replaced = idle.clone();
        replaced.process =
            Some(serde_json::from_value(serde_json::json!({"pid":40, "start":2})).unwrap());
        assert!(!Known::observe(&replaced, Some(&busy), false, None).unseen);
        let mut stale = idle.clone();
        stale.session.as_mut().unwrap().state.stale = Some(true);
        assert!(!Known::observe(&stale, Some(&busy), false, None).unseen);
        for state in [Status::Idle, Status::Failed] {
            let result = row("one", state);
            let fresh = Known::observe(&result, Some(&busy), false, None);
            assert!(fresh.unseen);
            let repeated = Known::observe(&result, Some(&fresh), false, None);
            assert!(repeated.unseen);
            let seen = Known::observe(&result, Some(&repeated), true, None);
            assert!(!Known::observe(&result, Some(&seen), false, None).unseen);
            assert!(!Known::observe(&busy.row, Some(&repeated), false, None).unseen);
        }
    }

    #[test]
    fn live_reports_win_over_the_catalog() {
        let busy = row("one", Status::Busy);
        let request = Some(BlockedKind::Question);
        assert_eq!(
            Activity::of(&busy, Some((ProgramState::Blocked, request)), false),
            Activity::Request(request)
        );
        for state in [ProgramState::Done, ProgramState::Error] {
            let report = Some((state, None));
            assert!(Activity::of(&busy, report, true).in_inbox());
            assert!(!Activity::of(&busy, report, false).in_inbox());
        }
        let waiting = row("one", Status::Waiting);
        assert!(Activity::of(&waiting, None, false).in_inbox());
        assert!(!Activity::of(&waiting, Some((ProgramState::Idle, None)), true).in_inbox());
    }

    #[test]
    fn one_turn_can_end_in_the_terminal_before_the_catalog() {
        let row_busy = row("one", Status::Busy);
        let idle = row("one", Status::Idle);
        for state in [ProgramState::Done, ProgramState::Error] {
            let reported = Known::observe(&row_busy, None, false, Some(state));
            let cleared = Known::observe(&row_busy, Some(&reported), false, None);
            let caught_up = Known::observe(&idle, Some(&cleared), false, None);
            assert!(!caught_up.unseen);
            let next = Known::observe(&row_busy, Some(&caught_up), false, None);
            assert!(Known::observe(&idle, Some(&next), false, None).unseen);
        }
    }

    #[cfg(feature = "ui-test-support")]
    #[test]
    fn the_inbox_follows_seen_panes_but_a_request_outlasts_a_visit() {
        use crate::workspace::chrome::view_tests::with_view;
        use crate::workspace::command_tests::{
            model, no_floats, pass, setup, side_by_side, update,
        };
        use serde_json::json;
        with_view(|window, view| {
            let mut model = model(side_by_side(), no_floats(), &["p0", "p1"], "p0");
            let source = model.lifecycle_token().source_id();
            model.ui_test_attach(source, "s0", 40).unwrap();
            model.ui_test_attach(source, "s1", 41).unwrap();
            assert!(model
                .ui_test_program_status(
                    source,
                    &json!({
                        "type":"program_status.changed","id":"e","timestamp":1,
                        "screenId":"work","paneId":"p0","sessionId":"s0",
                        "status":{"state":"blocked","kind":"permission","updatedAt":1}
                    })
                )
                .unwrap());
            let _receiver = setup(window, &view, model);
            let change = |window: &mut VisualTestContext, state| {
                update(window, &view, |w, _, cx| {
                    let sub = w.agents.sources.values_mut().next().unwrap();
                    for row in &mut Arc::get_mut(&mut sub.index).unwrap().rows {
                        row.session.as_mut().unwrap().state = SessionState::new(state);
                    }
                    w.answered(cx);
                });
            };
            let count = |window: &mut VisualTestContext| {
                update(window, &view, |w, _, cx| {
                    let numbers = w.agent_numbers();
                    // The assistant knows as many as the menu counts.
                    assert_eq!(w.agent_inbox(cx).len(), numbers.1);
                    numbers
                })
            };
            update(window, &view, |w, _, cx| {
                w.fixture_running(&["p0", "p1"], false, cx);
                w.fixture_conversation("work", cx);
            });
            assert_eq!(count(window), (2, 1));
            change(window, Status::Busy);
            change(window, Status::Idle);
            assert_eq!(count(window), (2, 2));
            window.update(|window, _| window.activate_window());
            pass(window, 600);
            assert_eq!(count(window), (2, 2));
            pass(window, 400);
            assert_eq!(count(window), (2, 1));
            change(window, Status::Idle);
            assert_eq!(count(window), (2, 1));

            // A report may arrive, be read, and clear between catalog polls.
            // p0 is watched, p1 supplies an independent fallback outcome.
            let report = |window: &mut VisualTestContext, status, at| {
                update(window, &view, |w, win, cx| {
                    let mut model = w.model.clone().unwrap();
                    assert!(model.ui_test_program_status(source, &json!({
                        "type":"program_status.changed","id":format!("e{at}"),"timestamp":at,
                        "screenId":"work","paneId":"p0","sessionId":"s0","status":status
                    })).unwrap());
                    w.reconcile(model, win, cx);
                });
                pass(window, 0);
            };
            change(window, Status::Busy);
            report(window, json!({"state":"done","updatedAt":2}), 2);
            assert_eq!(count(window), (2, 0));
            window.deactivate_window();
            pass(window, 0);
            report(window, json!(null), 3);
            change(window, Status::Busy);
            change(window, Status::Idle);
            assert_eq!(count(window), (2, 1));
            change(window, Status::Busy);
            change(window, Status::Idle);
            assert_eq!(count(window), (2, 2));
        });
    }
}
