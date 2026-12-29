//! When the app asks who holds the device: at its start, after a while in the
//! background, and when the device's key needs it for a login. The system asks,
//! with a fingerprint or the device's own PIN, pattern or password.
use std::{
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};
use tokio::sync::watch;

/// How long the app may be in the background without locking.
pub const AWAY: Duration = Duration::from_secs(5 * 60);

/// Why the system did not confirm the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The user closed the question.
    Declined,
    /// The system closed it, as when the app leaves the screen.
    Interrupted,
    /// The device cannot ask, or stopped asking after wrong answers.
    Failed(String),
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Declined => f.write_str("It was not confirmed that this is you."),
            Self::Interrupted => f.write_str("The system closed the question."),
            Self::Failed(reason) => f.write_str(reason),
        }
    }
}

pub type Answer = Result<(), Refusal>;

/// The system's question for the user of the device.
pub trait Asker: Send + Sync {
    /// Asks, and calls `answered` once from any thread.
    fn ask(&self, answered: Box<dyn FnOnce(Answer) + Send>);
}

struct State {
    locked: bool,
    /// When the app left the screen, while it is away.
    left: Option<Duration>,
    /// Whether a question was open when the app left. The system's question can
    /// itself be what took the screen.
    left_for_question: bool,
    /// The open question, for everyone who waits for its answer.
    question: Option<watch::Receiver<Option<Answer>>>,
}

impl State {
    fn asking(&self) -> bool {
        // A question whose asker is gone is not open any more.
        (self.question.as_ref()).is_some_and(|question| question.has_changed().is_ok())
    }
}

pub struct Lock {
    asker: Box<dyn Asker>,
    /// A clock that goes on while the device sleeps.
    now: fn() -> Duration,
    state: Mutex<State>,
    /// Tells those who wait for `available`.
    changed: watch::Sender<()>,
}

impl Lock {
    /// The lock of an app that starts, which is closed.
    pub fn new(asker: Box<dyn Asker>, now: fn() -> Duration) -> Arc<Self> {
        Arc::new(Self {
            asker,
            now,
            state: Mutex::new(State {
                locked: true,
                left: None,
                left_for_question: false,
                question: None,
            }),
            changed: watch::Sender::new(()),
        })
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().expect("lock")
    }

    pub fn locked(&self) -> bool {
        self.state().locked
    }

    /// The app is no longer on the screen.
    pub fn left(&self) {
        let mut state = self.state();
        if state.left.is_none() {
            state.left = Some((self.now)());
            state.left_for_question = state.asking();
        }
    }

    /// The app is back on the screen. `false` where it was not away, or comes
    /// back from the system's question: what follows from a return, a question
    /// for a locked app included, would follow from each declined one.
    pub fn returned(&self) -> bool {
        let mut state = self.state();
        let Some(left) = state.left.take() else {
            return false;
        };
        state.locked |= (self.now)().saturating_sub(left) >= AWAY;
        let on_its_own = !state.left_for_question;
        drop(state);
        self.changed.send_replace(());
        on_its_own
    }

    /// Asks the user, which opens the lock. Everyone who asks meanwhile gets the
    /// answer to the one question.
    pub async fn confirm(self: &Arc<Self>) -> Answer {
        let mut answer = {
            let mut state = self.state();
            if state.asking() {
                state.question.clone().expect("an open question")
            } else {
                let (sender, answer) = watch::channel(None);
                state.question = Some(answer.clone());
                drop(state);
                let lock = self.clone();
                self.asker
                    .ask(Box::new(move |answer| lock.answered(&sender, answer)));
                answer
            }
        };
        let answer = answer.wait_for(Option::is_some).await;
        answer.map_or(Err(Refusal::Interrupted), |answer| {
            answer.clone().expect("an answer")
        })
    }

    fn answered(&self, waiting: &watch::Sender<Option<Answer>>, answer: Answer) {
        let mut state = self.state();
        state.question = None;
        state.locked &= answer.is_err();
        drop(state);
        waiting.send_replace(Some(answer));
        self.changed.send_replace(());
    }

    /// Waits until the app is open and on the screen, where it can ask.
    pub async fn available(&self) {
        let mut changed = self.changed.subscribe();
        let open = |_: &()| {
            let state = self.state();
            !state.locked && state.left.is_none()
        };
        // The sender lives as long as `self`.
        let _ = changed.wait_for(open).await;
    }
}

/// The time since the device started, its sleep included. `Instant` stands still
/// while an Android device sleeps, which is when a lost one lies around.
#[cfg(any(target_os = "linux", target_os = "android"))]
pub fn boot_time() -> Duration {
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `time` is a valid place for the answer.
    let result = unsafe { libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut time) };
    assert_eq!(result, 0, "the system has a boot clock");
    Duration::new(time.tv_sec as u64, time.tv_nsec as u32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        sync::atomic::{AtomicU64, Ordering},
        thread::LocalKey,
    };

    type Open = Arc<Mutex<Vec<Box<dyn FnOnce(Answer) + Send>>>>;
    struct Questions(Open);
    impl Asker for Questions {
        fn ask(&self, answered: Box<dyn FnOnce(Answer) + Send>) {
            self.0.lock().unwrap().push(answered);
        }
    }

    thread_local!(static NOW: AtomicU64 = const { AtomicU64::new(0) });
    fn now() -> Duration {
        Duration::from_secs(read(&NOW))
    }
    fn read(now: &'static LocalKey<AtomicU64>) -> u64 {
        now.with(|now| now.load(Ordering::SeqCst))
    }
    fn pass(time: Duration) {
        NOW.with(|now| now.fetch_add(time.as_secs(), Ordering::SeqCst));
    }

    fn lock() -> (Arc<Lock>, Open) {
        let open = Open::default();
        (Lock::new(Box::new(Questions(open.clone())), now), open)
    }

    /// Lets `task` run until it waits.
    async fn settle() {
        for _ in 0..10 {
            tokio::task::yield_now().await;
        }
    }

    async fn answer(lock: &Arc<Lock>, open: &Open, answer: Answer) -> Answer {
        let asked = lock.clone();
        let asked = tokio::spawn(async move { asked.confirm().await });
        settle().await;
        let question = open.lock().unwrap().pop().expect("a question");
        question(answer);
        asked.await.unwrap()
    }

    #[tokio::test]
    async fn only_a_confirmed_user_opens_the_lock() {
        let (lock, open) = lock();
        assert!(lock.locked(), "an app that starts");
        for refusal in [Refusal::Declined, Refusal::Interrupted] {
            let answered = answer(&lock, &open, Err(refusal.clone())).await;
            assert_eq!(answered, Err(refusal));
            assert!(lock.locked());
        }
        assert_eq!(answer(&lock, &open, Ok(())).await, Ok(()));
        assert!(!lock.locked());
        let refused = answer(&lock, &open, Err(Refusal::Declined)).await;
        assert_eq!(refused, Err(Refusal::Declined));
        assert!(!lock.locked(), "a login that was declined locks nothing");
    }

    #[tokio::test]
    async fn a_while_in_the_background_locks() {
        let (lock, open) = lock();
        answer(&lock, &open, Ok(())).await.unwrap();
        lock.left();
        pass(AWAY - Duration::from_secs(1));
        assert!(lock.returned() && !lock.locked());
        lock.left();
        pass(AWAY / 2);
        lock.left();
        pass(AWAY / 2);
        assert!(lock.returned() && lock.locked(), "counted from the first");
        assert!(!lock.returned(), "one return counts once");
    }

    #[tokio::test]
    async fn a_question_that_took_the_screen_does_not_ask_again() {
        let (lock, open) = lock();
        let asked = lock.clone();
        let asked = tokio::spawn(async move { asked.confirm().await });
        settle().await;
        lock.left();
        open.lock().unwrap().pop().unwrap()(Err(Refusal::Declined));
        assert!(!lock.returned(), "the user just declined");
        assert_eq!(asked.await.unwrap(), Err(Refusal::Declined));
        lock.left();
        assert!(lock.returned() && lock.locked(), "a later return asks");
    }

    #[tokio::test]
    async fn everyone_waits_for_one_question() {
        let (lock, open) = lock();
        let asked: Vec<_> = (0..3)
            .map(|_| {
                let lock = lock.clone();
                tokio::spawn(async move { lock.confirm().await })
            })
            .collect();
        settle().await;
        let question = open.lock().unwrap().pop().unwrap();
        assert!(open.lock().unwrap().is_empty());
        question(Ok(()));
        for asked in asked {
            assert_eq!(asked.await.unwrap(), Ok(()));
        }
        // An asker that never answers leaves nobody waiting, and the next
        // question is a new one.
        let asked = lock.clone();
        let asked = tokio::spawn(async move { asked.confirm().await });
        settle().await;
        drop(open.lock().unwrap().pop().unwrap());
        assert_eq!(asked.await.unwrap(), Err(Refusal::Interrupted));
        assert_eq!(answer(&lock, &open, Ok(())).await, Ok(()));
    }

    #[tokio::test]
    async fn a_login_waits_for_an_open_app_on_the_screen() {
        let (lock, open) = lock();
        let waiting = lock.clone();
        let waiting = tokio::spawn(async move { waiting.available().await });
        lock.left();
        settle().await;
        answer(&lock, &open, Ok(())).await.unwrap();
        settle().await;
        assert!(!waiting.is_finished(), "not on the screen yet");
        lock.returned();
        waiting.await.unwrap();
    }
}
