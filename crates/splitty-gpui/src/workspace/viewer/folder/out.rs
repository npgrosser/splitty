//! Entries of an explorer that leave the window for another program. Those of
//! this computer go by their paths. Those of a host are promised: once
//! something has taken them, they are read, and the explorer shows that like a
//! download.
use super::drag::EntryDrag;
use super::moves::count;
use super::transfer::{says_failure, says_left_out, watched, Way};
use super::*;
use crate::drag_out::{self, End, Take};
use futures::channel::mpsc::{unbounded, UnboundedReceiver, UnboundedSender};
use futures::executor::block_on;
use futures::StreamExt as _;
use gpui_kit::ExternalDragPayload;
use splitty_client_core::capability;
use splitty_client_core::document::entries::split;
use splitty_client_core::transfers::{reason, Link, Progress, Promise, Promised, Wanted};
use std::future::Future;
use std::path::PathBuf;
use tokio::sync::watch;

enum News {
    /// Something has taken the entries.
    Taken,
    /// So many links and special files do not go with them.
    LeftOut(u64),
    Ended(End),
}

/// Files of a host as another program reads them, on threads of the system that
/// wait for them.
struct OfHost {
    promise: Promise,
    report: watch::Sender<Progress>,
    news: UnboundedSender<News>,
    /// Closed once the user has given it up in the explorer, or that has gone.
    goes_on: watch::Receiver<()>,
}

/// What an explorer keeps of a promise that it has made.
struct Kept {
    what: String,
    source: SourceToken,
    progress: watch::Receiver<Progress>,
    news: UnboundedReceiver<News>,
    goes_on: watch::Sender<()>,
}

fn named(entry: Promised) -> drag_out::Entry {
    drag_out::Entry {
        path: entry.path,
        is_folder: entry.is_folder,
        size: entry.size,
    }
}

impl OfHost {
    fn new(link: Link, wanted: Vec<Wanted>, what: String, source: SourceToken) -> (Self, Kept) {
        let (news, told) = unbounded();
        let (report, progress) = watch::channel(Progress::default());
        let (open, goes_on) = watch::channel(());
        let promise = Self {
            promise: Promise::new(link, wanted),
            report,
            news,
            goes_on,
        };
        let kept = Kept {
            what,
            source,
            progress,
            news: told,
            goes_on: open,
        };
        (promise, kept)
    }

    /// Wait for the host, but no longer than the explorer does. The program that
    /// reads cannot take back what it has asked for.
    fn wait<T>(&self, work: impl Future<Output = Result<T, String>>) -> Result<T, String> {
        let mut goes_on = self.goes_on.clone();
        block_on(async {
            tokio::select! {
                biased;
                _ = goes_on.changed() => Err("The copy was cancelled.".to_owned()),
                done = work => done.map_err(|code| reason(&code).to_owned()),
            }
        })
    }
}

impl drag_out::Promise for OfHost {
    fn items(&self) -> Vec<drag_out::Entry> {
        self.promise.items().into_iter().map(named).collect()
    }

    fn entries(&self) -> Result<Vec<drag_out::Entry>, String> {
        let _ = self.news.unbounded_send(News::Taken);
        let (entries, left_out) = self.wait(self.promise.entries())?;
        let _ = self.news.unbounded_send(News::LeftOut(left_out));
        self.report.send_modify(|now| {
            now.files = entries.iter().filter(|it| !it.is_folder).count();
            now.bytes = entries.iter().map(|it| it.size).sum();
        });
        Ok(entries.into_iter().map(named).collect())
    }

    fn read(&self, entry: usize, offset: u64, length: usize) -> Result<Vec<u8>, String> {
        let bytes = self.wait(self.promise.read(entry, offset, length))?;
        self.report
            .send_modify(|now| now.bytes_done += bytes.len() as u64);
        Ok(bytes)
    }

    fn ended(&self, end: End) {
        let _ = self.news.unbounded_send(News::Ended(end));
    }
}

impl Workspace {
    /// What a drag hands to the system as it leaves the window. None where that
    /// takes nothing of this kind.
    pub(super) fn leaves_window(
        &mut self,
        drag: &EntryDrag,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<ExternalDragPayload> {
        let model = self.model.as_ref()?;
        let is_here = model.is_on_this_computer(drag.key().source_id());
        if !drag_out::is_offered(!is_here, window) {
            return None;
        }
        let take = match is_here {
            true => Take::Files(local_paths(drag, crate::startup::wsl_distro())?),
            false => Take::Promise(Arc::new(self.promise(drag, cx)?)),
        };
        drag_out::payload(take, window, cx)
    }

    fn promise(&mut self, drag: &EntryDrag, cx: &mut Context<Self>) -> Option<OfHost> {
        let key = drag.key().clone();
        let has_folders = drag.entries().iter().any(|entry| entry.is_folder);
        let model = self.model_for_source(key.source_id())?;
        if !model.ranges_supported() || has_folders && !self.can(&key, capability::VIEWER_TREES) {
            return None;
        }
        let link = self.folder_link(&key, cx)?;
        let source = self.viewers.get(&key)?.source;
        let wanted = drag.entries().iter().map(|entry| {
            let (directory, name) = split(&entry.path)?;
            Some(Wanted {
                directory: directory.to_owned(),
                name: name.to_owned(),
                is_folder: entry.is_folder,
                size: entry.size,
            })
        });
        let wanted = wanted.collect::<Option<_>>()?;
        let what = count(drag.entries().iter().map(|it| it.path.as_str()), "items");
        let (promise, mut kept) = OfHost::new(link, wanted, what, source);
        cx.spawn(async move |this, cx| {
            // Most drags that leave the window come back or end nowhere.
            let first = kept.news.next().await;
            let _ = this.update(cx, |this, cx| match first {
                Some(News::Taken) => this.show_copy(&key, kept, cx),
                Some(News::Ended(end)) => this.copy_ended(&kept.what, kept.source, end, 0, cx),
                _ => {}
            });
        })
        .detach();
        Some(promise)
    }

    /// Show how far another program is with what it has taken. It ends with the
    /// line that shows it.
    fn show_copy(&mut self, key: &PaneKey, kept: Kept, cx: &mut Context<Self>) {
        let (id, pane, title) = (Uuid::new_v4(), key.clone(), kept.what.clone());
        let task = cx.spawn(async move |this, cx| {
            let Kept {
                what,
                source,
                progress,
                mut news,
                goes_on: _goes_on,
            } = kept;
            let end = async move {
                let mut left_out = 0;
                loop {
                    match news.next().await {
                        Some(News::Taken) => {}
                        Some(News::LeftOut(count)) => left_out = count,
                        Some(News::Ended(end)) => return (end, left_out),
                        None => return (End::Cancelled, left_out),
                    }
                }
            };
            let (end, left_out) = watched(&this, &pane, id, end, progress, cx).await;
            let _ = this.update(cx, |this, cx| {
                this.end_transfer(&pane, id, cx);
                this.copy_ended(&what, source, end, left_out, cx);
            });
        });
        self.begin_transfer(key, id, title, Way::Out, task, cx);
    }

    /// The other program shows that it has the entries, and that it gives up. It
    /// does not know what is missing.
    fn copy_ended(
        &mut self,
        what: &str,
        source: SourceToken,
        end: End,
        left_out: u64,
        cx: &mut Context<Self>,
    ) {
        match (end, says_left_out(left_out)) {
            (End::Failed(why), _) => {
                self.note_unmoved(source, &says_failure(what, &Way::Out), why, cx);
            }
            (End::Taken, Some(left_out)) => {
                self.note_done(source, format!("Copied {what}"), left_out, cx);
            }
            _ => {}
        }
    }
}

/// The paths of dragged entries for this computer, whose local service runs in
/// the WSL distribution `distro`.
fn local_paths(drag: &EntryDrag, distro: Option<&str>) -> Option<Vec<(PathBuf, bool)>> {
    let paths = drag.entries().iter().map(|entry| {
        let path = match distro {
            Some(distro) => drag_out::wsl_path(&entry.path, distro)?,
            None => PathBuf::from(&entry.path),
        };
        Some((path, entry.is_folder))
    });
    paths.collect()
}

#[cfg(test)]
mod tests {
    use super::{End, Link, News, OfHost, Wanted};
    use crate::drag_out::Promise as _;
    use futures::StreamExt as _;
    use splitty_client_core::workspace::WindowWorkspace;
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    #[test]
    fn a_copy_that_the_user_gives_up_waits_for_no_answer() {
        let source = WindowWorkspace::new(uuid::Uuid::new_v4()).lifecycle_token();
        let asked = Mutex::new(Vec::new());
        let keeps = move |question| {
            asked.lock().unwrap().push(question);
            true
        };
        let silent = Link::new("p", keeps, |_| std::future::pending());
        let wanted = vec![Wanted {
            directory: "/srv".into(),
            name: "docs".into(),
            is_folder: true,
            size: 0,
        }];
        let (promise, mut kept) = OfHost::new(silent, wanted, "docs".into(), source);
        assert_eq!(promise.items().len(), 1);
        let began = Instant::now();
        let reader = std::thread::spawn(move || {
            let entries = promise.entries();
            promise.ended(End::Failed(entries.unwrap_err()));
        });
        let first = futures::executor::block_on(kept.news.next());
        assert!(matches!(first, Some(News::Taken)));
        drop(kept.goes_on);
        reader.join().unwrap();
        let last = futures::executor::block_on(kept.news.next());
        let Some(News::Ended(End::Failed(why))) = last else {
            panic!("no end");
        };
        assert_eq!(why, "The copy was cancelled.");
        assert!(began.elapsed() < Duration::from_secs(20));
    }
}
