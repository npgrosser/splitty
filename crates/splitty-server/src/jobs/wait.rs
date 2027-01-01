//! Waiting for the program of a job: when its status counts as an outcome, and
//! the cursor that tells a later wait which status its caller knows already.

use super::{now_or, Access, Actor, JobError, Jobs, Result};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde::{Deserialize, Serialize};
use splitty_core::ids::JobId;
use splitty_core::mux::jobs::JobState;
use splitty_core::pty::status::{Standing, StatusState};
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

/// The status a caller has seen. Another process records the output anew and
/// counts from the start, so a cursor is worth nothing beyond its generation.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Cursor {
    v: u8,
    job: String,
    generation: String,
    standing: u64,
}

impl Cursor {
    fn encode(job: &JobId, generation: &str, standing: u64) -> String {
        let cursor = Cursor {
            v: 1,
            job: job.to_string(),
            generation: generation.into(),
            standing,
        };
        URL_SAFE_NO_PAD
            .encode(serde_json::to_vec(&cursor).expect("a cursor has only strings and numbers"))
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
        self.generation == generation && standing.number <= self.standing
    }
}

/// What a wait finds when it looks.
enum Look {
    Over(&'static str),
    /// Nothing yet; the status counts at the given time if it still stands.
    Goes(Option<Instant>),
}

fn look(
    state: JobState,
    program: Option<&(String, Standing)>,
    since: Option<&Cursor>,
    now: Instant,
) -> Look {
    if state.is_terminal() {
        return Look::Over("ended");
    }
    let Some((generation, standing)) = program else {
        return Look::Goes(None);
    };
    let (Some(record), false) = (
        &standing.record,
        since.is_some_and(|since| since.knows(generation, standing)),
    ) else {
        return Look::Goes(None);
    };
    let Some(settled) = settles_after(record.state) else {
        return Look::Goes(None);
    };
    let counts = Instant::from_std(standing.since) + settled;
    if counts <= now {
        Look::Over(record.state.as_str())
    } else {
        Look::Goes(Some(counts))
    }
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
            let mut standing = session.as_ref().map(|session| session.standing_watch());
            let program = || {
                let (session, standing) = (session.as_ref()?, standing.as_ref()?);
                Some((session.generation().to_owned(), standing.borrow().clone()))
            };
            let now = Instant::now();
            let first = look(job.state, program().as_ref(), since.as_ref(), now);
            if matches!(first, Look::Over(_)) || now >= deadline {
                // What is answered is what holds under the guards.
                let guard = self.authority(actor).await?;
                let lane = live.lane.clone().lock_owned().await;
                let job = self.owned(actor, id)?;
                let program = program();
                let now = Instant::now();
                let outcome = match look(job.state, program.as_ref(), since.as_ref(), now) {
                    Look::Over(outcome) => Some(outcome),
                    Look::Goes(_) if now >= deadline => None,
                    Look::Goes(_) => continue,
                };
                let (generation, standing) =
                    program.unwrap_or_else(|| (String::new(), Standing::default()));
                let mut value = self.view(actor, &job);
                value["outcome"] = serde_json::json!(outcome);
                value["cursor"] =
                    serde_json::json!(Cursor::encode(id, &generation, standing.number));
                if outcome == Some(StatusState::Blocked.as_str()) {
                    // It can be a part of the program that waits.
                    value["programStatus"] = serde_json::json!(standing.record);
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
                () = now_or(standing.as_mut()) => {}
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
            let standing = store.standing().clone();
            let since = Instant::from_std(standing.since);
            let program = Some(("g".to_owned(), standing));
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
                matches!(look(settled, JobState::Running), Look::Over(state) if report.ends_with(state)),
                "{report}"
            );
            assert!(matches!(look(short, JobState::Exited), Look::Over("ended")));
        }
    }

    fn standing(number: u64) -> Standing {
        Standing {
            number,
            ..Standing::default()
        }
    }

    /// managed-jobs, Waiting For What Comes Next (Cursor of another job, The
    /// server restarted).
    #[test]
    fn a_cursor_is_bound_to_its_job_and_its_generation() {
        let (job, other) = (JobId::new(), JobId::new());
        let text = Cursor::encode(&job, "first", 4);
        let cursor = Cursor::parse(&text, &job).expect("own cursor");
        assert!(cursor.knows("first", &standing(3)));
        assert!(cursor.knows("first", &standing(4)));
        assert!(!cursor.knows("first", &standing(5)));
        // After a restart everything is new, also what has a smaller number.
        assert!(!cursor.knows("second", &standing(1)));
        let other = Cursor::parse(&text, &other).expect_err("another job");
        assert_eq!((other.status, other.code), (400, "invalid_cursor"));
        let wrong = URL_SAFE_NO_PAD.encode(br#"{"v":2}"#);
        for text in ["", "no cursor", &wrong, &"A".repeat(4096)] {
            let error = Cursor::parse(text, &job).expect_err("malformed");
            assert_eq!(error.code, "invalid_cursor", "{text}");
        }
    }
}
