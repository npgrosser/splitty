//! Waiting for the program of a job: when its status counts as an outcome, and
//! the cursor that tells a later wait which status its caller knows already.

use super::{now_or, Access, Actor, JobError, Jobs, Result};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde::{Deserialize, Serialize};
use splitty_core::ids::JobId;
use splitty_core::mux::jobs::JobState;
use splitty_core::pty::status::{Standing, Standings, StatusState};
use std::time::Duration;
use tokio::time::Instant;

/// The longest one request waits; callers repeat it.
pub const LONGEST: Duration = Duration::from_secs(30);
/// Waits at the same time, apart from those for output.
pub(super) const WAITS: usize = 128;
pub(super) const WAITS_PER_GRANT: usize = 16;

/// How long a status must stand to count, or `None` while the program works.
/// A turn can go on right after `done` or `blocked`, with the next message or a
/// permission that a hook gives. `idle` comes before the first turn as well,
/// and is the outcome only where nothing follows it, as after a cancelled turn.
fn settles_after(state: StatusState) -> Option<Duration> {
    match state {
        StatusState::Working => None,
        StatusState::Done | StatusState::Error | StatusState::Blocked => {
            Some(Duration::from_secs(1))
        }
        StatusState::Idle => Some(Duration::from_secs(15)),
    }
}

/// The outcomes a caller knows: the last one of the program itself, and the last
/// one of its parts, which are told in the order of their numbers. Another
/// process records the output anew and counts from the start, so a cursor is
/// worth nothing beyond its generation.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Cursor {
    v: u8,
    job: String,
    generation: String,
    program: u64,
    parts: u64,
}

impl Cursor {
    /// What a caller knows after an answer with this outcome. One that ran out
    /// of time says nothing new, whatever is about to count.
    fn after(known: Option<&Self>, job: &JobId, generation: &str, told: Option<&Standing>) -> Self {
        let known = known.filter(|known| known.generation == generation);
        let mut cursor = known.cloned().unwrap_or_else(|| Self {
            v: 1,
            job: job.to_string(),
            generation: generation.into(),
            ..Self::default()
        });
        match told {
            Some(told) if told.part => cursor.parts = told.number,
            Some(told) => cursor.program = told.number,
            None => {}
        }
        cursor
    }

    fn encode(&self) -> String {
        URL_SAFE_NO_PAD
            .encode(serde_json::to_vec(self).expect("a cursor has only strings and numbers"))
    }

    fn parse(text: &str, job: &JobId) -> Result<Self> {
        let invalid = || {
            JobError::new(
                400,
                "invalid_cursor",
                "since is not a cursor of a wait for this job",
            )
        };
        if text.len() > 2048 {
            return Err(invalid());
        }
        let bytes = URL_SAFE_NO_PAD.decode(text).map_err(|_| invalid())?;
        let cursor: Cursor = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
        if cursor.v != 1 || cursor.job != job.as_str() {
            return Err(invalid());
        }
        Ok(cursor)
    }

    fn knows(&self, generation: &str, standing: &Standing) -> bool {
        let last = match standing.part {
            true => self.parts,
            false => self.program,
        };
        self.generation == generation && standing.number <= last
    }
}

/// What a wait finds when it looks.
enum Look {
    Ended,
    Stands(Standing),
    /// Nothing yet; something counts at the given time if it still stands.
    Goes(Option<Instant>),
}

fn look(
    state: JobState,
    program: Option<&(String, Standings)>,
    since: Option<&Cursor>,
    now: Instant,
) -> Look {
    if state.is_terminal() {
        return Look::Ended;
    }
    let Some((generation, standings)) = program else {
        return Look::Goes(None);
    };
    let mut next: Option<Instant> = None;
    for standing in standings.iter() {
        if since.is_some_and(|since| since.knows(generation, standing)) {
            continue;
        }
        let Some(settled) = settles_after(standing.record.state) else {
            continue;
        };
        let counts = Instant::from_std(standing.since) + settled;
        if counts <= now {
            return Look::Stands(standing.clone());
        }
        next = Some(next.map_or(counts, |next| next.min(counts)));
    }
    Look::Goes(next)
}

impl Jobs {
    #[cfg(test)]
    pub(crate) fn waits(&self) -> usize {
        WAITS - self.waits.available_permits()
    }

    /// Wait until the job has an outcome that `since` does not know, for at most
    /// `wait`. The caller gets the job either way.
    pub async fn wait(
        &self,
        actor: &Actor,
        id: &JobId,
        since: Option<&str>,
        wait: Duration,
    ) -> Result<Access> {
        if wait > LONGEST {
            return Err(JobError::new(
                400,
                "invalid_request",
                "wait exceeds 30 seconds",
            ));
        }
        let guard = self.authority(actor).await?;
        let live = self.live(id)?;
        self.owned(actor, id)?;
        let since = since.map(|text| Cursor::parse(text, id)).transpose()?;
        let grant = match actor {
            Actor::Agent(id) => Some(self.grant(id)?),
            Actor::User => None,
        };
        let full = |_| JobError::capacity();
        let _global = self.waits.clone().try_acquire_owned().map_err(full)?;
        let _agent = match &grant {
            Some(grant) => Some(grant.waits.clone().try_acquire_owned().map_err(full)?),
            None => None,
        };
        let mut changes = live.changed.subscribe();
        let mut revocation = grant.as_ref().map(|grant| grant.changed.subscribe());
        drop(guard);
        let deadline = Instant::now() + wait;
        loop {
            // Whoever lost the job or the grant meanwhile learns nothing more.
            let job = self.owned(actor, id)?;
            let session = live.session();
            let mut standings = session.as_ref().map(|session| session.standings_watch());
            let program = || {
                let (session, standings) = (session.as_ref()?, standings.as_ref()?);
                Some((session.generation().to_owned(), standings.borrow().clone()))
            };
            let now = Instant::now();
            let first = look(job.state, program().as_ref(), since.as_ref(), now);
            if !matches!(first, Look::Goes(_)) || now >= deadline {
                // What is answered is what holds under the guards.
                let guard = self.authority(actor).await?;
                let lane = live.lane.clone().lock_owned().await;
                let job = self.owned(actor, id)?;
                let program = program();
                let now = Instant::now();
                let (outcome, told) = match look(job.state, program.as_ref(), since.as_ref(), now) {
                    Look::Ended => (Some("ended"), None),
                    Look::Stands(told) => (Some(told.record.state.as_str()), Some(told)),
                    Look::Goes(_) if now >= deadline => (None, None),
                    Look::Goes(_) => continue,
                };
                let generation = program.map(|(generation, _)| generation);
                let generation = generation.unwrap_or_default();
                let cursor = Cursor::after(since.as_ref(), id, &generation, told.as_ref());
                let mut value = self.view(actor, &job);
                value["outcome"] = serde_json::json!(outcome);
                value["cursor"] = serde_json::json!(cursor.encode());
                if let Some(told) = told.filter(|told| told.part) {
                    // The record of the job has only that of the whole program.
                    value["programStatus"] = serde_json::json!(*told.record);
                }
                return Ok(Access {
                    value,
                    _actor: guard,
                    _job: Some(lane),
                });
            }
            let counts = match first {
                Look::Goes(Some(counts)) => counts.min(deadline),
                _ => deadline,
            };
            tokio::select! {
                () = tokio::time::sleep_until(counts) => {}
                _ = changes.changed() => {}
                () = now_or(standings.as_mut()) => {}
                () = now_or(revocation.as_mut()) => return Err(JobError::missing()),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use splitty_core::pty::status::StatusStore;

    /// managed-jobs, Waiting For A Job: the exact times after which a status
    /// counts.
    #[test]
    fn a_status_counts_once_it_has_stood_for_its_time() {
        let second = Duration::from_secs(1);
        for (report, settled) in [
            ("state=done", Some(second)),
            ("state=error", Some(second)),
            ("state=blocked", Some(second)),
            ("state=idle", Some(15 * second)),
            ("state=working", None),
        ] {
            let mut store = StatusStore::new();
            store.apply(report.as_bytes(), false, 0);
            let standings = store.standings().clone();
            let since = Instant::from_std(standings[0].since);
            let program = Some(("g".to_owned(), standings));
            let look = |after: Duration, state| look(state, program.as_ref(), None, since + after);
            let day = 86400 * second;
            let Some(settled) = settled else {
                assert!(matches!(look(day, JobState::Running), Look::Goes(None)));
                continue;
            };
            let short = settled - Duration::from_millis(1);
            assert!(
                matches!(look(short, JobState::Running), Look::Goes(Some(at)) if at == since + settled),
                "{report}"
            );
            assert!(
                matches!(look(settled, JobState::Running), Look::Stands(told) if report.ends_with(told.record.state.as_str())),
                "{report}"
            );
            assert!(matches!(look(short, JobState::Exited), Look::Ended));
        }
    }

    /// What stands after these reports, all of it for long enough.
    fn stands(reports: &[&str]) -> Standings {
        let mut store = StatusStore::new();
        for report in reports {
            store.apply(report.as_bytes(), false, 0);
        }
        store.standings().clone()
    }

    /// managed-jobs, Waiting For What Comes Next (Cursor of another job, The
    /// server restarted).
    #[test]
    fn a_cursor_is_bound_to_its_job_and_its_generation() {
        let (job, other) = (JobId::new(), JobId::new());
        let (one, two) = (
            ["state=done"],
            ["state=done", "state=working", "state=done"],
        );
        let (one, two) = (stands(&one)[0].clone(), stands(&two)[0].clone());
        let text = Cursor::after(None, &job, "first", Some(&one)).encode();
        let cursor = Cursor::parse(&text, &job).expect("own cursor");
        assert!(cursor.knows("first", &one));
        assert!(!cursor.knows("first", &two));
        // After a restart everything is new, also what has a smaller number.
        assert!(!cursor.knows("second", &one));
        let later = Cursor::after(Some(&cursor), &job, "second", None);
        assert!(!later.knows("second", &one));
        let other = Cursor::parse(&text, &other).expect_err("another job");
        assert_eq!((other.status, other.code), (400, "invalid_cursor"));
        let wrong = URL_SAFE_NO_PAD.encode(br#"{"v":2}"#);
        for text in ["", "no cursor", &wrong, &"A".repeat(4096)] {
            let error = Cursor::parse(text, &job).expect_err("malformed");
            assert_eq!(error.code, "invalid_cursor", "{text}");
        }
    }

    /// managed-jobs, Waiting For What Comes Next: whoever goes on with the cursor
    /// of each answer hears of everything once, in this order.
    #[test]
    fn everything_that_stands_is_told_once() {
        let job = JobId::new();
        let (alpha, beta) = (
            "id=alpha:state=blocked:kind=permission",
            "id=beta:state=blocked:kind=permission",
        );
        let told = |steps: &[&[&str]]| {
            let (mut store, mut cursor, mut told) = (StatusStore::new(), None, Vec::new());
            for reports in steps {
                for report in *reports {
                    store.apply(report.as_bytes(), false, 0);
                }
                let program = Some(("g".to_owned(), store.standings().clone()));
                let later = Instant::now() + Duration::from_secs(60);
                while let Look::Stands(new) =
                    look(JobState::Running, program.as_ref(), cursor.as_ref(), later)
                {
                    let part = if new.part { "part" } else { "program" };
                    told.push((part, new.record.state.as_str(), new.number));
                    cursor = Some(Cursor::after(cursor.as_ref(), &job, "g", Some(&new)));
                    assert!(told.len() < 9, "{told:?}");
                }
            }
            told
        };
        // A question that comes and goes beside an older one is no news of it.
        let steps: [&[&str]; 4] = [&[beta], &[alpha, "id=alpha:state=clear"], &[], &[beta]];
        assert_eq!(told(&steps), [("part", "blocked", 1)]);
        // Two that ask the same are two, whichever is answered first.
        let steps: [&[&str]; 3] = [&[beta, alpha], &["id=beta:state=clear"], &["state=clear"]];
        assert_eq!(
            told(&steps),
            [("part", "blocked", 1), ("part", "blocked", 2)]
        );
        // A result is neither hidden by a question that nobody answers nor told
        // again after the answer.
        let steps: [&[&str]; 4] = [
            &["state=done", beta],
            &["id=beta:state=clear"],
            &[alpha],
            &["state=working", "state=done"],
        ];
        let expected = [
            ("part", "blocked", 2),
            ("program", "done", 1),
            ("part", "blocked", 3),
            ("program", "done", 5),
        ];
        assert_eq!(told(&steps), expected);
        // The program itself can ask as well, in its turn. It is idle only after
        // the last answer.
        let steps: [&[&str]; 3] = [
            &[beta, "state=blocked", alpha],
            &["state=idle", "id=beta:state=clear"],
            &["id=alpha:state=clear"],
        ];
        let expected = [
            ("part", "blocked", 1),
            ("program", "blocked", 2),
            ("part", "blocked", 3),
            ("program", "idle", 4),
        ];
        assert_eq!(told(&steps), expected);
    }

    /// managed-jobs, Waiting For What Comes Next: what has stood for its time
    /// waits for nothing that is about to count.
    #[test]
    fn a_short_question_holds_up_no_result() {
        let program = Some((
            "g".to_owned(),
            stands(&["state=done", "id=a:state=blocked"]),
        ));
        let since = |index: usize| {
            let (_, standings) = program.as_ref().expect("program");
            Instant::from_std(standings[index].since)
        };
        let (asked, done) = (since(0), since(1));
        let second = Duration::from_secs(1);
        let look = |now| look(JobState::Running, program.as_ref(), None, now);
        assert!(matches!(look(done), Look::Goes(Some(at)) if at == done + second));
        assert!(asked > done);
        assert!(matches!(look(done + second), Look::Stands(told) if !told.part));
        // Of two that count, the question comes first.
        assert!(matches!(look(asked + second), Look::Stands(told) if told.part));
    }

    /// managed-jobs, Waiting For What Comes Next (Out of time beside a question).
    #[test]
    fn a_wait_that_ran_out_of_time_knows_nothing_new() {
        let job = JobId::new();
        let program = Some(("g".to_owned(), stands(&["state=blocked"])));
        let since = Instant::from_std(program.as_ref().expect("program").1[0].since);
        let soon = since + Duration::from_millis(10);
        let first = look(JobState::Running, program.as_ref(), None, soon);
        assert!(matches!(first, Look::Goes(Some(_))));
        let cursor = Cursor::after(None, &job, "g", None);
        let later = since + Duration::from_secs(1);
        let next = look(JobState::Running, program.as_ref(), Some(&cursor), later);
        assert!(matches!(next, Look::Stands(_)));
    }
}
