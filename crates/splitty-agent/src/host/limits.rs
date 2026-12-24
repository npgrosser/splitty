//! Usage limits, one result per provider for all panels, in memory only. The
//! desktop tells what the user sees. Here alone is decided whether that starts
//! a query.
use super::*;
use libagentctl::NativeLimits;
use std::sync::{Mutex, PoisonError};

/// Seconds for which numbers, a failure or "no limits" are recent enough.
const RECENT: i64 = 5 * 60;

#[derive(Default)]
pub(super) struct Store(Mutex<BTreeMap<String, State>>);

#[derive(Default)]
struct State {
    /// What the last query has brought, with the plan that was named last.
    answer: NativeLimits,
    /// What a session has recorded last, if that was after the answer.
    record: NativeLimits,
    /// End of the last query with an answer.
    answered: Option<i64>,
    /// End of the last query, however it went.
    tried: Option<i64>,
    /// A session has named another plan since the last query began.
    moved: bool,
    asking: bool,
    problem: Option<LimitsProblem>,
}

impl Store {
    fn with<T>(&self, provider: &str, work: impl FnOnce(&mut State, i64) -> T) -> T {
        // One provider must not take the others along if something panics.
        let mut states = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let state = states.entry(provider.into()).or_default();
        // The wall clock. A monotonic one stands still while the machine sleeps.
        let now = OffsetDateTime::now_utc().unix_timestamp();
        state.settle(now);
        work(state, now)
    }

    /// Numbers that a session has recorded, new or old.
    pub(super) fn record(&self, provider: &str, limits: NativeLimits) {
        self.with(provider, |state, now| state.record(limits, now));
    }
}

/// Without limits in its frame a desktop asks for none.
pub(super) fn project(host: &Host, frame: &mut Frame) {
    let adapter = frame.selected().and_then(|s| host.adapter(&s.backend));
    let adapter = adapter.filter(|a| a.reports_limits());
    let limits = |a: &dyn Backend| host.limits.with(a.kind(), |state, now| state.project(now));
    frame.limits = adapter.map(limits);
}

/// The query goes on without the panel that wanted it.
pub(super) fn ask(host: &Arc<Host>, provider: &str, refresh: bool) {
    let mut adapters = host.adapters.iter();
    let adapter = adapters.find(|a| a.kind() == provider && a.reports_limits());
    let Some(adapter) = adapter.cloned() else {
        return;
    };
    if !host.limits.with(provider, |s, now| s.begin(refresh, now)) {
        return;
    }
    let (host, provider) = (host.clone(), provider.to_owned());
    tokio::spawn(async move {
        // On its own, so that a panic counts as a failure and frees the slot.
        let limits = tokio::spawn(async move { adapter.limits().await }).await;
        let limits = limits.ok().and_then(Result::ok);
        host.limits.with(&provider, |s, now| s.finish(limits, now));
    });
}

impl State {
    /// After the clock was set back, what is known counts as new.
    fn settle(&mut self, now: i64) {
        let windows = [&mut self.answer.windows, &mut self.record.windows];
        let times = windows.into_iter().flatten().map(|w| &mut w.at);
        for at in times.chain(&mut self.answered).chain(&mut self.tried) {
            *at = now.min(*at);
        }
    }

    /// A limit that both name has the numbers of the record.
    fn known(&self) -> NativeLimits {
        let mut known = self.answer.clone();
        known.follow(self.record.clone());
        known
    }

    fn begin(&mut self, refresh: bool, now: i64) -> bool {
        let start = !self.asking && (refresh || self.due(now));
        self.asking |= start;
        self.moved &= !start;
        start
    }

    fn due(&self, now: i64) -> bool {
        let windows = self.known().windows;
        let Some(last) = self.tried.max(windows.iter().map(|w| w.at).min()) else {
            return true;
        };
        let mut resets = windows.iter().filter_map(|w| w.resets);
        let reset = resets.any(|at| last < at && at <= now);
        self.moved || reset || now.saturating_sub(last) >= RECENT
    }

    fn finish(&mut self, limits: Option<NativeLimits>, now: i64) {
        self.asking = false;
        self.tried = Some(now);
        self.problem = Some(LimitsProblem::Failed);
        if let Some(limits) = limits {
            self.answered = Some(now);
            self.problem = limits.windows.is_empty().then_some(LimitsProblem::NoLimits);
            self.answer = limits;
            self.record = NativeLimits::default();
        }
    }

    /// Sessions come in any order. Only the newest record counts, as a whole.
    fn record(&mut self, mut limits: NativeLimits, now: i64) {
        limits
            .windows
            .retain(|w| self.answered < Some(w.at) && w.at <= now);
        let last = |limits: &NativeLimits| limits.windows.iter().map(|w| w.at).max();
        if last(&limits).is_none_or(|at| last(&self.record) > Some(at)) {
            return;
        }
        if let Some(plan) = &limits.plan {
            let before = self.answer.plan.replace(plan.clone());
            if before.is_some_and(|before| before != *plan) {
                // Another account. Not even the answer about the last one stays.
                self.answer.windows.clear();
                self.moved = true;
            }
        }
        self.record = limits;
    }

    fn project(&self, now: i64) -> Limits {
        let NativeLimits { plan, mut windows } = self.known();
        windows.retain(|w| {
            // Without a known reset a number is good for the length of its window.
            let end = |minutes| w.at.saturating_add(i64::from(minutes) * 60);
            w.resets.or(w.minutes.map(end)).is_none_or(|end| now < end)
        });
        windows.sort_by_key(|w| (w.scope.is_some(), w.minutes.unwrap_or(u32::MAX)));
        windows.truncate(16);
        // Newer numbers than the last query leave nothing of its problem.
        let newer = windows.iter().any(|w| Some(w.at) > self.tried);
        Limits {
            plan,
            at: windows.iter().map(|w| w.at).min(),
            windows: windows
                .into_iter()
                .map(|w| LimitWindow {
                    scope: w.scope,
                    minutes: w.minutes,
                    used: w.used,
                    resets: w.resets,
                })
                .collect(),
            asking: self.asking,
            problem: self.problem.filter(|_| !newer),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use libagentctl::NativeWindow;

    const T: i64 = 1_766_600_000;

    fn window(scope: Option<&str>, used: u8, at: i64) -> NativeWindow {
        NativeWindow {
            scope: scope.map(Into::into),
            minutes: Some(300),
            used,
            resets: Some(T + 9000),
            at,
        }
    }

    fn limits(windows: Vec<NativeWindow>) -> NativeLimits {
        NativeLimits {
            plan: Some("pro".into()),
            windows,
        }
    }

    fn shown(state: &State) -> Vec<(Option<String>, u8)> {
        let windows = state.project(T + 1000).windows.into_iter();
        windows.map(|w| (w.scope, w.used)).collect()
    }

    #[test]
    fn a_query_is_due_when_the_last_one_and_the_numbers_are_old() {
        let mut state = State::default();
        assert!(state.due(T), "nothing is known");
        // An answer, "no limits" and a failure keep the next one away alike.
        let answers = [
            Some(limits(vec![window(None, 6, T)])),
            Some(NativeLimits::default()),
            None,
        ];
        for answer in answers {
            state.finish(answer, T);
            let due = [0, 299, 300].map(|later| state.due(T + later));
            assert_eq!(due, [false, false, true]);
        }
        // Records of turns do so too, as long as they cover every limit.
        let mut state = State::default();
        state.record(limits(vec![window(None, 6, T)]), T);
        assert!(!state.due(T + 299) && state.due(T + 300));
        state.record(limits(vec![window(None, 7, T + 200)]), T + 200);
        assert!(!state.due(T + 499));
        let both = vec![window(None, 6, T), window(Some("Other"), 1, T)];
        state.finish(Some(limits(both)), T);
        state.record(limits(vec![window(None, 7, T + 200)]), T + 200);
        assert!(state.due(T + 300));
    }

    #[test]
    fn a_time_ahead_of_the_clock_is_worth_nothing() {
        let mut state = State::default();
        state.record(limits(vec![window(None, 6, i64::MIN)]), T);
        assert!(state.due(T) && state.project(T).windows.len() == 1);
        let mut state = State::default();
        state.finish(None, T);
        for at in [T + 1, i64::MAX] {
            let mut ahead = window(None, 6, at);
            ahead.resets = None;
            state.record(limits(vec![ahead]), T);
            // Neither does it hide the failure nor the time of the last query.
            assert!(!state.due(T + 299) && state.due(T + 300));
            let sent = state.project(T);
            assert_eq!(sent.windows, []);
            assert_eq!(sent.problem, Some(LimitsProblem::Failed));
        }

        // The clock was wrong and is set back.
        state.finish(Some(limits(vec![window(None, 6, T)])), T);
        let earlier = T - 3600;
        state.settle(earlier);
        assert!(!state.due(earlier + 299) && state.due(earlier + 300));
        state.record(limits(vec![window(None, 7, earlier + 10)]), earlier + 10);
        assert_eq!(shown(&state), [(None, 7)]);
        state.finish(None, earlier + 20);
        assert!(state.project(earlier + 20).problem.is_some());
    }

    #[test]
    fn a_panic_over_one_provider_leaves_the_others_alone() {
        let store = Store::default();
        let fails = || store.with("codex", |_, _| panic!("part of the test"));
        assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(fails)).is_err());
        assert!(store.with("claude", |state, now| state.begin(false, now)));
    }

    #[test]
    fn a_window_that_has_reset_makes_a_query_due_once() {
        let mut state = State::default();
        let mut short = window(None, 90, T);
        short.resets = Some(T + 60);
        state.finish(Some(limits(vec![short])), T);
        assert!(!state.due(T + 59) && state.due(T + 60));
        state.finish(None, T + 61);
        assert!(!state.due(T + 62));
    }

    #[test]
    fn one_query_runs_at_a_time_and_only_a_refresh_comes_early() {
        let mut state = State::default();
        assert!(state.begin(false, T));
        assert!(!state.begin(false, T) && !state.begin(true, T + 900));
        assert!(state.project(T).asking);
        state.finish(None, T);
        assert!(!state.begin(false, T + 1) && !state.project(T).asking);
        assert!(state.begin(true, T + 1));
    }

    #[test]
    fn the_newest_record_stands_beside_the_last_answer() {
        let own = |used, at| limits(vec![window(None, used, at)]);
        let both = |used, at| limits(vec![window(None, used, at), window(Some("Other"), 1, at)]);
        let other = || (Some("Other".to_owned()), 1);
        let mut state = State::default();
        // Sessions come in any order. Nothing of an earlier record is left.
        state.record(both(5, T), T);
        state.record(own(9, T + 10), T + 10);
        state.record(both(4, T - 10), T + 10);
        assert_eq!(shown(&state), [(None, 9)]);
        // What was recorded before an answer does not come back.
        state.finish(Some(both(10, T + 20)), T + 20);
        state.record(own(9, T + 10), T + 20);
        assert_eq!(shown(&state), [(None, 10), other()]);
        // A failure keeps the numbers, and those from after it outweigh it.
        state.finish(None, T + 30);
        assert_eq!(state.project(T + 30).problem, Some(LimitsProblem::Failed));
        state.record(own(11, T + 40), T + 40);
        assert_eq!(shown(&state), [(None, 11), other()]);
        assert_eq!(state.project(T + 40).problem, None);
        // Another plan is another account. Nothing of the previous one stays.
        let mut moved = own(2, T + 50);
        moved.plan = Some("plus".into());
        state.record(moved, T + 50);
        assert_eq!(shown(&state), [(None, 2)]);
        assert_eq!(state.project(T + 50).plan.as_deref(), Some("plus"));
        state.finish(Some(NativeLimits::default()), T + 60);
        state.record(own(11, T + 40), T + 60);
        assert_eq!(shown(&state), []);
        assert_eq!(state.project(T).problem, Some(LimitsProblem::NoLimits));
    }

    #[test]
    fn nothing_of_a_previous_plan_comes_back() {
        let plan = |name: Option<&str>, windows| NativeLimits {
            plan: name.map(Into::into),
            windows,
        };
        let mut state = State::default();
        let model = window(Some("Other"), 92, T);
        state.finish(Some(plan(Some("pro"), vec![window(None, 5, T), model])), T);
        state.record(plan(Some("plus"), vec![window(None, 2, T + 10)]), T + 10);
        assert_eq!(shown(&state), [(None, 2)]);
        state.record(plan(None, vec![window(None, 3, T + 20)]), T + 20);
        assert_eq!(shown(&state), [(None, 3)]);
        assert_eq!(state.project(T + 20).plan.as_deref(), Some("plus"));
        // The last query was about the other account. One is enough again.
        assert!(state.begin(false, T + 20));
        state.finish(None, T + 30);
        assert!(!state.due(T + 30));
        assert_eq!(shown(&state), [(None, 3)]);
        // One that was under way at the change may have asked about either.
        assert!(state.begin(true, T + 40));
        state.record(plan(Some("pro"), vec![window(None, 4, T + 50)]), T + 50);
        state.finish(
            Some(plan(Some("plus"), vec![window(None, 3, T + 60)])),
            T + 60,
        );
        assert!(state.due(T + 60));
    }

    #[test]
    fn a_frame_gets_current_windows_in_order_and_within_bounds() {
        let mut state = State::default();
        let mut week = window(None, 6, T);
        (week.minutes, week.resets) = (Some(10_080), None);
        let mut reset = window(None, 99, T);
        reset.resets = Some(T + 1000);
        let mut ended = window(None, 98, T - 18_000 + 1000);
        ended.resets = None;
        let mut unknown = window(None, 3, T + 5);
        (unknown.minutes, unknown.resets) = (None, None);
        state.answer = limits(vec![
            window(Some("Extra"), 1, T),
            unknown,
            week,
            reset,
            ended,
            window(None, 12, T + 7),
        ]);
        let extra = (Some("Extra".to_owned()), 1);
        assert_eq!(shown(&state), [(None, 12), (None, 6), (None, 3), extra]);
        let sent = state.project(T + 1000);
        assert_eq!((sent.at, sent.plan.as_deref()), (Some(T), Some("pro")));
        state.answer.windows = (0..17).map(|n| window(Some("Extra"), n, T)).collect();
        state.answer.windows.push(window(None, 50, T));
        let sent = state.project(T);
        assert_eq!((sent.windows.len(), sent.windows[0].used), (16, 50));
    }

    #[test]
    fn frames_of_other_versions_stay_readable() {
        use serde_json::json;
        let older = serde_json::to_value(Frame::default()).unwrap();
        assert!(older.get("limits").is_none());
        let mut newer = older;
        newer["limits"] = json!({"windows":[{"used":6,"news":1},{}],"problem":"asleep","news":1});
        let limits = serde_json::from_value::<Frame>(newer).unwrap().limits;
        let limits = limits.unwrap();
        assert_eq!(limits.windows[0].used, 6);
        assert_eq!(limits.windows[1], LimitWindow::default());
        assert_eq!(limits.problem, Some(LimitsProblem::Failed));
        assert_eq!(json!(LimitsProblem::NoLimits), "no_limits");
    }
}
