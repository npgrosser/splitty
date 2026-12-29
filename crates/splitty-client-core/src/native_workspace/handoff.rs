//! A single ordered stream for the helper's retained Screen list and explicit
//! changes. The CLI can change the list too, without a mux layout change.
use super::{ScreenKey, SourceToken, WindowId, WindowWorkspace};
use crate::{
    api_stream::{decode, ApiStream},
    owned_service::OwnedService,
};
use serde::Deserialize;
use splitty_core::native_api::Operation;
use splitty_transport::{budget::Charged, queue};
use std::{future::Future, io, pin::Pin, sync::Arc, time::Duration};
use tokio::time::Instant;

#[derive(Deserialize, PartialEq)]
struct Held {
    instance: String,
    screens: Vec<String>,
}

#[derive(Clone)]
pub struct HandoffState {
    owner: SourceToken,
    known: Option<Arc<Charged<Held>>>,
    pending: Option<ScreenKey>,
    generation: u64,
}

/// The immutable menu target. A removed Screen can be recreated with its
/// old ID and revision, so the helper checks a terminal from that Screen too.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HandoffAction {
    owner: SourceToken,
    screen: ScreenKey,
    session: String,
    revision: u64,
    generation: u64,
    keep: bool,
}

impl HandoffAction {
    pub fn screen(&self) -> &ScreenKey {
        &self.screen
    }
    pub fn keep(&self) -> bool {
        self.keep
    }

    fn body(&self) -> serde_json::Value {
        serde_json::json!({"screen":self.screen.screen_id(), "session":self.session,
            "revision":self.revision, "keep":self.keep})
    }
}

impl HandoffState {
    pub fn owner(&self) -> SourceToken {
        self.owner
    }
    pub fn pending(&self) -> Option<&ScreenKey> {
        self.pending.as_ref()
    }
    pub fn desktop_id(&self) -> Option<&str> {
        Some(&self.known.as_ref()?.instance)
    }
    pub fn kept(&self, key: &ScreenKey) -> Option<bool> {
        if key.source_id() != self.owner.source_id() {
            return None;
        }
        Some(
            self.known
                .as_ref()?
                .screens
                .iter()
                .any(|id| id == key.screen_id()),
        )
    }
    pub fn action(&self, model: &WindowWorkspace, key: &ScreenKey) -> Option<HandoffAction> {
        if model.holder(key) != Some(model.window()) {
            return None;
        }
        self.action_for_holder(model, key)
    }

    fn action_for_holder(&self, model: &WindowWorkspace, key: &ScreenKey) -> Option<HandoffAction> {
        if self.pending.is_some()
            || self.owner != model.lifecycle_token()
            || model.execution_token(key.source_id()) != Some(self.owner)
        {
            return None;
        }
        let screen = model.local_source().screen(key.screen_id())?.snapshot()?;
        let session = screen
            .panes
            .values()
            .filter_map(|p| p.session_id.as_ref())
            .map(|session| session.as_str())
            .min()?;
        Some(HandoffAction {
            owner: self.owner,
            screen: key.clone(),
            session: session.to_owned(),
            revision: screen.revision,
            generation: self.generation,
            keep: !self.kept(key)?,
        })
    }

    #[cfg(any(test, feature = "ui-test-support"))]
    #[doc(hidden)]
    pub fn ui_test(owner: SourceToken, screens: Option<Vec<String>>) -> Self {
        Self {
            owner,
            known: screens.map(|screens| {
                Arc::new(
                    splitty_transport::budget::ConnectionBudget::default()
                        .charge(256, false, || Held {
                            instance: "a".repeat(32),
                            screens,
                        })
                        .unwrap(),
                )
            }),
            pending: None,
            generation: 1,
        }
    }
}

type Reply = io::Result<Charged<Held>>;
type Job<'a> = Pin<Box<dyn Future<Output = (Option<ApiStream>, Reply)> + Send + 'a>>;

pub(super) struct Runtime<'a> {
    service: &'a OwnedService,
    client: Option<ApiStream>,
    context: queue::Context,
    running: Option<Job<'a>>,
    writing: bool,
    due: Instant,
    instance: Option<String>,
    change: Option<(WindowId, HandoffAction)>,
    pub state: HandoffState,
}

pub(super) struct Report {
    pub state: HandoffState,
    pub notice: Option<(WindowId, String)>,
}

impl<'a> Runtime<'a> {
    pub fn new(service: &'a OwnedService, owner: SourceToken) -> Self {
        Self {
            service,
            client: None,
            context: queue::Context::default(),
            running: None,
            writing: false,
            due: Instant::now(),
            instance: None,
            change: None,
            state: HandoffState {
                owner,
                known: None,
                pending: None,
                generation: 0,
            },
        }
    }

    pub fn submit(&mut self, model: &WindowWorkspace, action: HandoffAction) -> io::Result<()> {
        if self.change.is_some() {
            return Err(io::Error::other("A Screen handoff is already pending"));
        }
        if self.state.action(model, action.screen()).as_ref() != Some(&action) {
            return Err(io::Error::other(
                "Screen or handoff state changed. Reopen its menu.",
            ));
        }
        self.state.pending = Some(action.screen.clone());
        self.change = Some((model.window(), action));
        Ok(())
    }

    // Keep the entire request across select! cancellation, including setup.
    // A write is issued at most once. A missing reply triggers a read.
    pub async fn next(&mut self, model: &WindowWorkspace) -> Report {
        loop {
            if self.running.is_none() {
                if self.change.is_none() && self.due > Instant::now() {
                    tokio::time::sleep_until(self.due).await;
                }
                let body = if let Some((sender, action)) = &self.change {
                    let mut view = self.state.clone();
                    view.pending = None;
                    if model.holder(action.screen()) != Some(*sender)
                        || view.action_for_holder(model, action.screen()).as_ref() != Some(action)
                    {
                        let sender = *sender;
                        self.change = None;
                        self.state.pending = None;
                        return Report {
                            state: self.state.clone(),
                            notice: Some((
                                sender,
                                "Screen changed before handoff. Reopen its menu.".into(),
                            )),
                        };
                    }
                    Some(action.body())
                } else {
                    None
                };
                self.writing = body.is_some();
                let client = self.client.take();
                // An idle writer may have ended since the menu opened. It
                // is safe to reconnect before submitting, never after sending.
                let reopen =
                    self.writing && client.as_ref().is_some_and(|c| c.sender().writer_closed());
                if client.is_none() || reopen {
                    self.context = queue::Context::default();
                }
                let context = self.context.clone();
                let service = self.service;
                self.running = Some(Box::pin(async move {
                    let client = match client {
                        Some(client) if reopen => {
                            let _ = client.finish().await;
                            None
                        }
                        other => other,
                    };
                    let mut client = match client {
                        Some(client) => client,
                        None => match service.api_stream_with_context(context).await {
                            Ok(client) => client,
                            Err(error) => return (None, Err(error)),
                        },
                    };
                    let reply = request(&mut client, body).await;
                    if reply.is_err() && client.sender().writer_closed() {
                        let _ = client.finish().await;
                        return (None, reply);
                    }
                    (Some(client), reply)
                }));
            }
            let (client, reply) = self.running.as_mut().unwrap().await;
            self.running = None;
            self.client = client;
            if let Some(report) = self.accept(reply) {
                return report;
            }
        }
    }

    fn accept(&mut self, reply: Reply) -> Option<Report> {
        let change = if self.writing {
            self.writing = false;
            self.state.pending = None;
            self.change.take()
        } else {
            None
        };
        let checked = reply.and_then(|mut held| {
            if self
                .instance
                .as_ref()
                .is_some_and(|id| id != &held.instance)
                || crate::owned_service::DesktopHandoff::resume(&held.instance).is_err()
            {
                return Err(io::Error::other("Unexpected desktop instance"));
            }
            held.value.screens.sort_unstable();
            if let Some((_, action)) = &change {
                if held
                    .screens
                    .iter()
                    .any(|id| id == action.screen.screen_id())
                    != action.keep
                {
                    return Err(io::Error::other(
                        "Helper did not confirm the requested Screen state",
                    ));
                }
            }
            self.instance = Some(held.instance.clone());
            Ok(held)
        });
        self.due = Instant::now() + Duration::from_secs(2);
        let notice = change.map(|(sender, action)| {
            let message = match &checked {
                Ok(_) if action.keep => {
                    "Screen kept. Reopen Splitty to return to its running terminals.".into()
                }
                Ok(_) => "This Screen’s terminals will end when you quit Splitty.".into(),
                Err(error) => {
                    self.due = Instant::now();
                    format!("Screen setting unconfirmed. {error}")
                }
            };
            (sender, message)
        });
        let known = checked.ok();
        if notice.is_none()
            && self.state.generation != 0
            && self.state.known.as_ref().map(|h| &h.value) == known.as_ref().map(|h| &h.value)
        {
            return None;
        }
        self.state.generation += 1;
        self.state.known = known.map(Arc::new);
        Some(Report {
            state: self.state.clone(),
            notice,
        })
    }

    pub async fn finish(mut self) -> io::Result<()> {
        if let Some(job) = self.running.take() {
            if !self.writing {
                self.context.close();
            }
            self.client = job.await.0;
        }
        if let Some(client) = self.client {
            client.finish().await?;
        }
        Ok(())
    }
}

async fn request(client: &mut ApiStream, body: Option<serde_json::Value>) -> Reply {
    let mut args = serde_json::Map::new();
    let operation = if let Some(body) = body {
        args.insert("body".into(), body);
        Operation::DesktopHandoffUpdate
    } else {
        Operation::DesktopHandoffGet
    };
    let reply = client.request(operation, args).await?;
    if !(200..300).contains(&reply.status) && reply.body.len() <= 4096 {
        #[derive(Deserialize)]
        struct Failure {
            error: String,
        }
        if let Ok(reason) = serde_json::from_str::<Failure>(&reply.body) {
            return Err(io::Error::other(
                reason
                    .error
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(240)
                    .collect::<String>(),
            ));
        }
    }
    decode(client, &reply)
}

#[cfg(all(test, not(target_os = "windows")))]
mod tests {
    use super::*;
    use splitty_server::service::{DesktopHandoff, HandoffUpdate};
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Desktop {
        updates: Arc<AtomicUsize>,
        applied: Arc<tokio::sync::Notify>,
        release: Arc<tokio::sync::Notify>,
    }

    #[async_trait::async_trait]
    impl DesktopHandoff for Desktop {
        fn retained(&self) -> Vec<String> {
            if self.updates.load(Ordering::SeqCst) == 0 {
                Vec::new()
            } else {
                vec!["work".into()]
            }
        }

        async fn update(&self, action: HandoffUpdate) -> io::Result<()> {
            assert!(action.keep);
            self.updates.fetch_add(1, Ordering::SeqCst);
            self.applied.notify_one();
            self.release.notified().await;
            Ok(())
        }
    }

    #[tokio::test]
    async fn handoff_reopens_after_idle_eof_and_reads_back_a_lost_confirmation() {
        handoff_with_closed_writer(false).await
    }

    #[tokio::test]
    async fn handoff_reopens_before_a_write_when_the_writer_already_ended() {
        handoff_with_closed_writer(true).await
    }

    async fn handoff_with_closed_writer(before_write: bool) {
        let (backend, _) = crate::appearance::local::tests::fixture();
        let updates = Arc::new(AtomicUsize::new(0));
        let applied = Arc::new(tokio::sync::Notify::new());
        let release = Arc::new(tokio::sync::Notify::new());
        assert!(backend
            .state
            .desktop_handoff
            .set(Box::new(Desktop {
                updates: updates.clone(),
                applied: applied.clone(),
                release: release.clone(),
            }))
            .is_ok());
        let clients = backend.state.client_state.clone();
        let service = OwnedService::from(crate::EmbeddedService::from_runtime(backend));
        let mut model = WindowWorkspace::new(uuid::Uuid::new_v4());
        let key = model
            .ui_test_local_screens_fixture(&["work"])
            .unwrap()
            .remove(0);
        let mut runtime = Runtime::new(&service, model.lifecycle_token());
        let initial = runtime.next(&model).await.state;
        assert_eq!(initial.kept(&key), Some(false));
        let sender = runtime.client.as_ref().unwrap().sender();
        clients
            .clients
            .lock()
            .unwrap()
            .values()
            .next()
            .unwrap()
            .sender
            .close();
        tokio::time::timeout(Duration::from_secs(5), sender.wait_for_writer_close())
            .await
            .unwrap();
        assert!(
            !sender.context().is_closed(),
            "orderly EOF leaves input drainable"
        );
        runtime.due = Instant::now();
        let lost = runtime.next(&model).await;
        assert_eq!(lost.state.kept(&key), None);
        runtime.due = Instant::now();
        let recovered = tokio::time::timeout(Duration::from_secs(5), runtime.next(&model))
            .await
            .expect("a new stream reads confirmed state")
            .state;
        assert_eq!(recovered.kept(&key), Some(false));
        runtime
            .submit(&model, recovered.action(&model, &key).unwrap())
            .unwrap();
        let sender = runtime.client.as_ref().unwrap().sender();
        tokio::time::timeout(Duration::from_secs(5), async {
            if before_write {
                sender.close();
                sender.wait_for_writer_close().await;
            }
            let (report, ()) = tokio::join!(runtime.next(&model), async {
                applied.notified().await;
                if !before_write {
                    sender.close();
                }
                release.notify_one();
            });
            if before_write {
                assert!(report.notice.unwrap().1.starts_with("Screen kept."));
                assert_eq!(report.state.kept(&key), Some(true));
            } else {
                assert!(report.notice.unwrap().1.contains("unconfirmed"));
                assert_eq!(runtime.next(&model).await.state.kept(&key), Some(true));
            }
        })
        .await
        .expect("lost confirmation triggers a fresh read");
        assert_eq!(updates.load(Ordering::SeqCst), 1);
        runtime.finish().await.unwrap();
        service.close().await.unwrap();
    }

    fn held(screens: &[&str]) -> Reply {
        Ok(splitty_transport::budget::ConnectionBudget::default()
            .charge(256, false, || Held {
                instance: "a".repeat(32),
                screens: screens.iter().map(|s| s.to_string()).collect(),
            })
            .unwrap())
    }

    #[tokio::test]
    async fn handoff_requires_confirmed_local_state_and_the_captured_terminal() {
        let (runtime, path) = crate::appearance::local::tests::fixture();
        let service = OwnedService::from(crate::EmbeddedService::from_runtime(runtime));
        let mut model = WindowWorkspace::new(uuid::Uuid::new_v4());
        let key = model
            .ui_test_local_screens_fixture(&["work"])
            .unwrap()
            .remove(0);
        let remote = model
            .ui_test_screen_order_fixture(&[("work", "remote")], Some("example.test"))
            .unwrap()
            .remove(0);
        let mut runtime = Runtime::new(&service, model.lifecycle_token());
        // Ordinary helpers decline this operation. An unreadable state never
        // authorizes a change, even if a local Screen has a terminal.
        let initial = runtime.next(&model).await;
        assert!(initial.state.action(&model, &key).is_none());
        let ready = runtime.accept(held(&[])).unwrap().state;
        assert!(ready.action(&model, &remote).is_none());
        let keep = ready.action(&model, &key).unwrap();
        assert_eq!(
            keep.body(),
            serde_json::json!({"screen":"work","session":"s-work","revision":1,"keep":true})
        );
        let mut recycled = keep.clone();
        recycled.session = "old".into();
        assert!(runtime.submit(&model, recycled).is_err());
        runtime.submit(&model, keep.clone()).unwrap();
        assert!(runtime.submit(&model, keep.clone()).is_err());
        assert_eq!(runtime.state.kept(&key), Some(false));
        assert_eq!(runtime.state.pending(), Some(&key));
        // A poll already in progress observed a concurrent CLI change.
        runtime.accept(held(&["work"])).unwrap();
        let cancelled = runtime.next(&model).await;
        assert!(cancelled.notice.unwrap().1.contains("changed"));
        assert!(cancelled.state.pending().is_none());
        assert_eq!(cancelled.state.kept(&key), Some(true));
        assert!(runtime.submit(&model, keep).is_err());
        let take = cancelled.state.action(&model, &key).unwrap();
        assert!(!take.keep());
        runtime.submit(&model, take).unwrap();
        // Real API rejection invalidates the remembered list immediately.
        let rejected = runtime.next(&model).await;
        assert!(rejected.notice.unwrap().1.contains("not enabled"));
        assert_eq!(rejected.state.kept(&key), None);
        runtime.finish().await.unwrap();
        service.close().await.unwrap();
        let _ = std::fs::remove_dir_all(path);
    }

    #[tokio::test]
    async fn handoff_only_reports_success_for_a_matching_confirmation() {
        let (runtime, path) = crate::appearance::local::tests::fixture();
        let service = OwnedService::from(crate::EmbeddedService::from_runtime(runtime));
        let mut model = WindowWorkspace::new(uuid::Uuid::new_v4());
        let key = model
            .ui_test_local_screens_fixture(&["work"])
            .unwrap()
            .remove(0);
        let mut runtime = Runtime::new(&service, model.lifecycle_token());
        let ready = runtime.accept(held(&[])).unwrap().state;
        assert!(runtime.accept(held(&[])).is_none());
        runtime
            .submit(&model, ready.action(&model, &key).unwrap())
            .unwrap();
        runtime.writing = true;
        let kept = runtime.accept(held(&["work"])).unwrap();
        assert_eq!(kept.state.kept(&key), Some(true));
        assert!(kept.notice.unwrap().1.contains("Reopen Splitty"));
        runtime
            .submit(&model, kept.state.action(&model, &key).unwrap())
            .unwrap();
        runtime.writing = true;
        let failed = runtime.accept(held(&["work"])).unwrap();
        assert!(failed.notice.unwrap().1.contains("unconfirmed"));
        assert_eq!(failed.state.kept(&key), None);
        runtime.finish().await.unwrap();
        service.close().await.unwrap();
        let _ = std::fs::remove_dir_all(path);
    }
}
