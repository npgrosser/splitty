//! Descriptor/task admission is independent of byte budgets. Quota objects are
//! assigned by the authenticated native broker, never decoded from peer
//! strings. There is no waiting queue and a failed promotion rolls back fully.
//! The opens of a window may try again (`retry_opening`).
use crate::{
    budget::{Budget, Exhausted, Permit},
    queue,
};
use std::{
    future::Future,
    io,
    sync::{Arc, OnceLock},
    time::Duration,
};

pub const CARRIERS: usize = 256;
pub const STREAMS: usize = 128;
pub const OPENING: usize = 16;
pub const BACKEND_STREAMS: usize = 64;
pub const DOMAIN_STREAMS: usize = 32;
pub const DOMAIN_OPENING: usize = 4;
pub const WORKERS: usize = 32;

/// How long an open is tried again while others are pending. Local ones take
/// milliseconds, one that asks for a password can take minutes.
pub const RETRY_FOR: Duration = Duration::from_secs(10);
const RETRY_AFTER: Duration = Duration::from_millis(20);

#[derive(Clone, Copy, Debug, thiserror::Error, Eq, PartialEq)]
pub enum Refused {
    /// Other opens are on their way. It says so also between processes.
    #[error("too many connections are being opened at once")]
    Pending,
    #[error("too many connections are open")]
    Full,
}

impl From<Exhausted> for Refused {
    fn from(_: Exhausted) -> Self {
        Self::Full
    }
}

impl From<Refused> for io::Error {
    fn from(refused: Refused) -> Self {
        Self::new(io::ErrorKind::WouldBlock, refused)
    }
}

/// The opens that a window needs together at its start are more than may be
/// pending. One that is refused for that is tried again for a bounded time. It
/// holds no slot in between, so opens cannot wait for each other.
pub async fn retry_opening<T, F: Future<Output = io::Result<T>>>(
    context: &queue::Context,
    mut open: impl FnMut() -> F,
) -> io::Result<T> {
    let end = tokio::time::Instant::now() + RETRY_FOR;
    let mut closing = context.closing();
    let mut waiting = None;
    loop {
        let error = match open().await {
            Err(error) if pending(&error) => error,
            result => return result,
        };
        if waiting.is_none() {
            let Ok(place) = Admission::global().waiting.acquire(1) else {
                return Err(error);
            };
            waiting = Some(place);
        }
        tokio::select! { biased;
            _ = closing.wait_for(|closed| *closed) => return Err(error),
            () = tokio::time::sleep(RETRY_AFTER) => {}
        }
        // Looked at after the pause, which can take longer than asked for.
        if tokio::time::Instant::now() >= end {
            return Err(error);
        }
    }
}

fn pending(error: &io::Error) -> bool {
    let refused = error.get_ref().and_then(|e| e.downcast_ref());
    refused == Some(&Refused::Pending)
}

pub struct Admission {
    carriers: Arc<Budget>,
    streams: Arc<Budget>,
    opening: Arc<Budget>,
    workers: Arc<Budget>,
    /// Opens that are tried again.
    waiting: Arc<Budget>,
}
pub struct Backend {
    streams: Arc<Budget>,
}
pub struct Domain {
    streams: Arc<Budget>,
    opening: Arc<Budget>,
}
#[derive(Clone)]
pub struct Assignment {
    backend: Arc<Backend>,
    domain: Arc<Domain>,
}
pub struct Carrier {
    _slot: Permit,
}
pub struct Opening {
    slots: StreamSlots,
    _process: Permit,
    _domain: Permit,
}
struct StreamSlots {
    _process: Permit,
    _backend: Permit,
    _domain: Permit,
    _assignment: Assignment,
}
#[derive(Clone)]
pub struct Stream {
    _slots: Arc<StreamSlots>,
}
#[derive(Debug, Eq, PartialEq)]
pub struct Counts {
    pub carriers: usize,
    pub streams: usize,
    pub opening: usize,
    pub workers: usize,
}

impl Default for Admission {
    fn default() -> Self {
        Self {
            carriers: Budget::new(CARRIERS),
            streams: Budget::new(STREAMS),
            opening: Budget::new(OPENING),
            workers: Budget::new(WORKERS),
            waiting: Budget::new(STREAMS),
        }
    }
}
impl Admission {
    pub fn global() -> Arc<Self> {
        static GLOBAL: OnceLock<Arc<Admission>> = OnceLock::new();
        GLOBAL.get_or_init(|| Arc::new(Self::default())).clone()
    }
    pub fn carrier(&self) -> Result<Carrier, Refused> {
        Ok(Carrier {
            _slot: self.carriers.acquire(1)?,
        })
    }
    pub fn begin(self: &Arc<Self>, assignment: Assignment) -> Result<Opening, Refused> {
        // Reserve the eventual live capacity before any dial/setup/spawn.
        // Promotion must never discover quota exhaustion after upstream work.
        // It comes first: where that is taken too, waiting for others is vain.
        let slots = StreamSlots {
            _process: self.streams.acquire(1)?,
            _backend: assignment.backend.streams.acquire(1)?,
            _domain: assignment.domain.streams.acquire(1)?,
            _assignment: assignment,
        };
        let turn = |slots: &Arc<Budget>| slots.acquire(1).map_err(|_| Refused::Pending);
        let process = turn(&self.opening)?;
        let domain = turn(&slots._assignment.domain.opening)?;
        Ok(Opening {
            slots,
            _process: process,
            _domain: domain,
        })
    }
    pub(crate) fn worker(&self) -> Result<Permit, Exhausted> {
        self.workers.acquire(1)
    }
    pub fn counts(&self) -> Counts {
        Counts {
            carriers: self.carriers.used(),
            streams: self.streams.used(),
            opening: self.opening.used(),
            workers: self.workers.used(),
        }
    }
}
impl Backend {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            streams: Budget::new(BACKEND_STREAMS),
        })
    }
}
impl Domain {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            streams: Budget::new(DOMAIN_STREAMS),
            opening: Budget::new(DOMAIN_OPENING),
        })
    }
}
impl Assignment {
    pub fn new(backend: Arc<Backend>, domain: Arc<Domain>) -> Self {
        Self { backend, domain }
    }
}
impl Opening {
    pub fn admit(self) -> Result<Stream, Refused> {
        Ok(Stream {
            _slots: Arc::new(self.slots),
        })
    }
}

/// An aborted accept belongs to one peer, while resource exhaustion needs a
/// short pause. Neither failure should terminate other admitted connections.
pub fn accept_backoff(error: &std::io::Error) -> Option<std::time::Duration> {
    match error.kind() {
        std::io::ErrorKind::ConnectionAborted
        | std::io::ErrorKind::ConnectionReset
        | std::io::ErrorKind::ConnectionRefused
        | std::io::ErrorKind::Interrupted => None,
        _ => Some(std::time::Duration::from_secs(1)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn an_admitted_stream_retains_its_trusted_quota_identity() {
        let admission = Arc::new(Admission::default());
        let backend = Backend::new();
        let weak = Arc::downgrade(&backend);
        let stream = admission
            .begin(Assignment::new(backend, Domain::new()))
            .unwrap()
            .admit()
            .unwrap();
        assert!(
            weak.upgrade().is_some(),
            "a registry must reuse an active stream's backend quota"
        );
        drop(stream);
        assert!(weak.upgrade().is_none());
    }
    #[test]
    fn anonymous_carriers_and_handshakes_are_bounded_before_upstream_work() {
        let admission = Arc::new(Admission::default());
        let carriers: Vec<_> = (0..CARRIERS)
            .map(|_| admission.carrier().unwrap())
            .collect();
        assert!(admission.carrier().is_err());
        let assignment = Assignment::new(Backend::new(), Domain::new());
        let pending: Vec<_> = (0..DOMAIN_OPENING)
            .map(|_| admission.begin(assignment.clone()).unwrap())
            .collect();
        assert!(admission.begin(assignment).is_err());
        assert_eq!(admission.counts().opening, DOMAIN_OPENING);
        drop(pending);
        let pending: Vec<_> = (0..OPENING)
            .map(|_| {
                admission
                    .begin(Assignment::new(Backend::new(), Domain::new()))
                    .unwrap()
            })
            .collect();
        assert!(admission
            .begin(Assignment::new(Backend::new(), Domain::new()))
            .is_err());
        drop(pending);
        drop(carriers);
        assert_eq!(
            admission.counts(),
            Counts {
                carriers: 0,
                streams: 0,
                opening: 0,
                workers: 0
            }
        );
    }
    #[tokio::test(start_paused = true)]
    async fn an_open_is_tried_again_only_while_others_are_pending() {
        let admission = Arc::new(Admission::default());
        let assignment = Assignment::new(Backend::new(), Domain::new());
        let begin = || async { Ok(admission.begin(assignment.clone())?) };
        let context = queue::Context::default();
        let mut others: Vec<_> = (0..DOMAIN_OPENING)
            .map(|_| admission.begin(assignment.clone()).unwrap())
            .collect();
        let later = async {
            tokio::time::sleep(RETRY_FOR / 2).await;
            assert_eq!(admission.counts().opening, DOMAIN_OPENING);
            others.pop();
        };
        let (opened, ()) = tokio::join!(retry_opening(&context, begin), later);
        // Nothing is tried for ever.
        let start = tokio::time::Instant::now();
        let refused = retry_opening(&context, begin).await.err().unwrap();
        assert!(pending(&refused) && refused.kind() == io::ErrorKind::WouldBlock);
        assert!((RETRY_FOR / 2..=RETRY_FOR).contains(&start.elapsed()));
        // Nor for somebody who is gone.
        let start = tokio::time::Instant::now();
        let close = async {
            tokio::time::sleep(RETRY_AFTER * 3).await;
            context.close();
        };
        let (refused, ()) = tokio::join!(retry_opening(&context, begin), close);
        assert!(refused.is_err() && start.elapsed() <= RETRY_AFTER * 4);
        drop((opened, others));
        assert_eq!(admission.counts().opening, 0);

        // Live streams do not end by waiting, also while others are pending.
        let streams: Vec<_> = (DOMAIN_OPENING..DOMAIN_STREAMS)
            .map(|_| admission.begin(assignment.clone()).unwrap().admit())
            .collect();
        let others: Vec<_> = (0..DOMAIN_OPENING)
            .map(|_| admission.begin(assignment.clone()).unwrap())
            .collect();
        let start = tokio::time::Instant::now();
        let refused = retry_opening(&queue::Context::default(), begin).await;
        assert!(!pending(&refused.err().unwrap()) && start.elapsed().is_zero());
        drop((streams, others));
        assert_eq!(admission.counts().streams, 0);
    }
    #[test]
    fn streams_are_limited_by_process_backend_and_shared_trust_domain() {
        let admission = Arc::new(Admission::default());
        let backend = Backend::new();
        let domain = Domain::new();
        let assignment = Assignment::new(backend.clone(), domain);
        let mut streams: Vec<_> = (0..DOMAIN_STREAMS)
            .map(|_| {
                admission
                    .begin(assignment.clone())
                    .unwrap()
                    .admit()
                    .unwrap()
            })
            .collect();
        assert!(
            admission.begin(assignment).is_err(),
            "a saturated domain cannot start upstream setup"
        );
        for _ in DOMAIN_STREAMS..BACKEND_STREAMS {
            streams.push(
                admission
                    .begin(Assignment::new(backend.clone(), Domain::new()))
                    .unwrap()
                    .admit()
                    .unwrap(),
            );
        }
        assert!(
            admission
                .begin(Assignment::new(backend, Domain::new()))
                .is_err(),
            "a saturated backend cannot dial"
        );
        for _ in BACKEND_STREAMS..STREAMS {
            streams.push(
                admission
                    .begin(Assignment::new(Backend::new(), Domain::new()))
                    .unwrap()
                    .admit()
                    .unwrap(),
            );
        }
        assert!(
            admission
                .begin(Assignment::new(Backend::new(), Domain::new()))
                .is_err(),
            "process stream capacity is reserved before spawn"
        );
        assert_eq!(admission.counts().streams, STREAMS);
        assert_eq!(admission.counts().opening, 0);
        drop(streams);
        assert_eq!(admission.counts().streams, 0);
    }
}
