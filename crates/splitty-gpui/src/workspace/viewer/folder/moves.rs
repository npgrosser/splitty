//! Moving entries of a folder, and taking it back. Nothing is replaced by
//! either, so a notice is enough where others would ask first.
use super::*;
use crate::workspace::recent::Machine;
use futures::channel::oneshot;
use splitty_client_core::document::entries::{split, Action as Arrange, Outcome, Step, MAX_MOVED};
use splitty_client_core::document::FolderAsk;
use splitty_client_core::transfers::{reason, Link};

fn ends_upload(command: &Command) -> bool {
    matches!(command, Command::AskFolder(request)
        if matches!(request.ask, FolderAsk::CancelUpload(_)))
}

/// The last part of a path, or the root.
pub(super) fn name_of(path: &str) -> String {
    hosts::display(split(path).map_or(path, |(_, name)| name))
}

/// "a.txt", or how many they are.
pub(super) fn count<'a>(mut names: impl ExactSizeIterator<Item = &'a str>, kind: &str) -> String {
    match names.len() {
        1 => name_of(names.next().unwrap_or_default()),
        many => format!("{many} {kind}"),
    }
}

/// Where something is after these steps, if it or a folder above it has moved.
fn followed(path: &str, done: &[Step]) -> Option<String> {
    done.iter().find_map(|step| {
        let rest = path.strip_prefix(step.from.as_deref()?)?;
        let is_it = rest.is_empty() || rest.starts_with('/');
        is_it.then(|| format!("{}{rest}", step.to))
    })
}

/// Where entries are arranged. The connection can be gone by the end.
pub(super) struct At {
    key: PaneKey,
    source: SourceToken,
    machine: Machine,
}

/// What takes the last move or new name back.
pub(super) struct Undo {
    /// The explorer that it was done in.
    key: PaneKey,
    machine: Machine,
    /// What was done.
    steps: Arc<[Step]>,
}

/// What has become of steps with files.
#[derive(Clone, Debug, Default)]
pub(in crate::workspace) struct Ended {
    pub(in crate::workspace) all: Outcome,
    /// The code for which the rest was not tried.
    pub(in crate::workspace) stopped: Option<String>,
}

impl Ended {
    fn disconnected() -> Self {
        Self {
            stopped: Some("disconnected".into()),
            ..Self::default()
        }
    }

    /// Why not everything has been done. Empty where it has.
    fn says_why(&self) -> String {
        let failed = self.all.failed.iter();
        match &self.stopped {
            Some(code) => reason(code).to_owned(),
            None => says_failed(failed.map(|it| (it.path.as_str(), it.code.as_str()))),
        }
    }
}

/// What moves these entries into `directory`.
pub(in crate::workspace) fn into_folder(entries: &[String], directory: &str) -> Vec<Arrange> {
    let parts = entries.chunks(MAX_MOVED).map(|part| Arrange::Move {
        entries: part.to_vec(),
        directory: directory.to_owned(),
    });
    parts.collect()
}

/// What undoes these steps. The last one comes first: a folder can have moved
/// after something in it.
fn undo_of(done: &[Step]) -> Vec<Arrange> {
    let mut undo: Vec<Arrange> = Vec::new();
    for step in done.iter().rev() {
        let Some((from, old)) = step.from.as_deref().and_then(split) else {
            continue;
        };
        let Some((to, name)) = split(&step.to) else {
            continue;
        };
        if old != name {
            undo.push(Arrange::Rename {
                path: step.to.clone(),
                name: old.to_owned(),
            });
        }
        if from == to {
            continue;
        }
        let entry = format!("{}/{old}", to.trim_end_matches('/'));
        match undo.last_mut() {
            Some(Arrange::Move { entries, directory })
                if directory == from && entries.len() < MAX_MOVED =>
            {
                entries.push(entry);
            }
            _ => undo.push(Arrange::Move {
                entries: vec![entry],
                directory: from.to_owned(),
            }),
        }
    }
    undo
}

/// What has happened, for a notice. Nothing where that is in view.
fn says_moved(done: &[Step]) -> Option<String> {
    let first = done.first()?;
    let (from, old) = split(first.from.as_deref()?)?;
    let (to, name) = split(&first.to)?;
    if from == to {
        return Some(format!(
            "Renamed {} to {}",
            hosts::display(old),
            hosts::display(name)
        ));
    }
    let what = count(done.iter().map(|step| step.to.as_str()), "items");
    let is_there = |step: &Step| split(&step.to).is_some_and(|(folder, _)| folder == to);
    Some(match done.iter().all(is_there) {
        true => format!("Moved {what} to {}", name_of(to)),
        false => format!("Moved {what}"),
    })
}

/// Which entries stayed where they were, and why.
pub(super) fn says_failed<'a>(failed: impl ExactSizeIterator<Item = (&'a str, &'a str)>) -> String {
    let all = failed.len();
    let lines = failed
        .take(3)
        .map(|(path, code)| format!("{}: {}", name_of(path), reason(code)));
    let mut lines: Vec<_> = lines.collect();
    if all > lines.len() {
        lines.push(format!("and {} more", all - lines.len()));
    }
    lines.join("\n")
}

impl Workspace {
    /// The machine of a shown folder, as long as it is connected.
    pub(super) fn folder_link(&self, key: &PaneKey, cx: &App) -> Option<Link> {
        let entry = self.viewers.get(key)?;
        entry.folder.as_ref()?;
        let source = self
            .execution_token(key.source_id())
            .filter(|source| *source == entry.source)?;
        let commands = self.commands.clone();
        let executor = cx.background_executor().clone();
        let sender = executor.clone();
        Some(Link::new(
            key.pane_id(),
            move |command| {
                let is_end = ends_upload(&command);
                let command = WorkerCommand::new(source, command);
                if is_end {
                    // Nobody asks for it again.
                    let commands = commands.clone();
                    let sent = async move { commands.send(command).await };
                    sender.spawn(sent).detach();
                    return true;
                }
                commands.try_send(command).is_ok()
            },
            move |time| executor.timer(time),
        ))
    }

    /// Whether the machine of a pane can do what `capability` names.
    pub(super) fn can(&self, key: &PaneKey, capability: &str) -> bool {
        let model = self.model.as_ref();
        model.is_some_and(|model| model.offers(key.source_id(), capability))
    }

    /// Whether files of `one` are those of `other` as well.
    pub(super) fn is_same_machine(&self, one: SourceId, other: SourceId) -> bool {
        let is_same = |model: &WindowWorkspace| {
            let are_known = [one, other].iter().all(|id| model.source(*id).is_some());
            are_known && model.machine(one) == model.machine(other)
        };
        one == other || self.model.as_ref().is_some_and(is_same)
    }

    /// Move entries into a folder of the machine that `key` shows.
    pub(super) fn move_entries(
        &mut self,
        key: &PaneKey,
        entries: Vec<String>,
        directory: String,
        cx: &mut Context<Self>,
    ) {
        self.arrange(key, into_folder(&entries, &directory), cx)
            .detach();
    }

    /// Where the explorer `key` arranges entries now.
    pub(super) fn arranges_at(&self, key: &PaneKey) -> Option<At> {
        let source = self.viewers.get(key)?.source;
        Some(At {
            key: key.clone(),
            source,
            machine: self.machine_of(source.source_id())?,
        })
    }

    /// Carry out `actions` one after the other, and say what has become of it.
    /// Whoever waits for the end hears the same. It comes also without them.
    pub(super) fn arrange(
        &mut self,
        key: &PaneKey,
        actions: Vec<Arrange>,
        cx: &mut Context<Self>,
    ) -> Task<Ended> {
        let failure = match actions.as_slice() {
            [Arrange::Rename { .. }] => "The new name was not taken",
            [Arrange::CreateFolder { .. }] => "The folder was not made",
            _ => "Not everything was moved",
        };
        self.arrange_all(key, actions, failure, None, cx)
    }

    /// `undone` is what this takes back.
    fn arrange_all(
        &mut self,
        key: &PaneKey,
        actions: Vec<Arrange>,
        failure: &'static str,
        undone: Option<Undo>,
        cx: &mut Context<Self>,
    ) -> Task<Ended> {
        let Some((at, link)) = self.arranges_at(key).zip(self.folder_link(key, cx)) else {
            return Task::ready(Ended::disconnected());
        };
        let (ends, end) = oneshot::channel();
        cx.spawn(async move |this, cx| {
            let mut ended = Ended::default();
            for action in actions {
                match link.arrange(action).await {
                    Ok(outcome) => {
                        ended.all.done.extend(outcome.done);
                        ended.all.failed.extend(outcome.failed);
                    }
                    Err(code) => {
                        ended.stopped = Some(code);
                        break;
                    }
                }
            }
            let _ = this.update(cx, |this, cx| {
                if ended.all.done.is_empty() {
                    // It can still be taken back once nothing is in the way.
                    this.explorers.undo = this.explorers.undo.take().or(undone);
                }
                this.arranged(&at, &ended.all.done, cx);
                let why = ended.says_why();
                if !why.is_empty() {
                    this.note_unmoved(at.source, failure, why, cx);
                }
            });
            let _ = ends.send(ended);
        })
        .detach();
        cx.spawn(async move |_, _| end.await.unwrap_or_else(|_| Ended::disconnected()))
    }

    /// What `undo_move` takes back, and where that has happened: the machine, and
    /// the source that it was at the time.
    pub(in crate::workspace) fn last_move(&self) -> Option<(&Machine, SourceId, &Arc<[Step]>)> {
        let undo = self.explorers.undo.as_ref()?;
        Some((&undo.machine, undo.key.source_id(), &undo.steps))
    }

    /// The explorer that takes the last move or new name back: its own, or
    /// another one of the same machine where that has gone. It does not have to
    /// be in view, since the notice about it is there for the whole window. The
    /// error is for the user.
    pub(in crate::workspace) fn undoes_in(&self, cx: &App) -> Result<PaneKey, &'static str> {
        let undo = self.explorers.undo.as_ref();
        let undo = undo.ok_or("Nothing was moved or renamed in this window")?;
        let explorers = self.viewers.iter().filter(|(key, entry)| {
            entry.folder.is_some()
                && self.machine_of(key.source_id()).as_ref() == Some(&undo.machine)
                && self.folder_link(key, cx).is_some()
        });
        let is_other = |key: &&PaneKey| (**key != undo.key, self.folder_owner(key).is_none());
        let key = explorers.map(|(key, _)| key).min_by_key(is_other);
        key.cloned().ok_or("Open the folder again to undo this")
    }

    /// Take the last move or new name back. The error is for the user.
    pub(in crate::workspace) fn undo_move(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Result<Task<Ended>, &'static str> {
        let key = self.undoes_in(cx)?;
        let undo = self.explorers.undo.take().expect("just seen");
        self.forget_arranged(cx);
        let failure = "Not everything was moved back";
        Ok(self.arrange_all(&key, undo_of(&undo.steps), failure, Some(undo), cx))
    }

    /// These entries are somewhere else by now, or new. What takes that back is
    /// kept.
    pub(super) fn arranged(&mut self, at: &At, done: &[Step], cx: &mut Context<Self>) {
        self.follow_moves(&at.key, done, cx);
        // What is new has come from nowhere.
        let moved = done.iter().filter(|step| step.from.is_some());
        let steps: Arc<[Step]> = moved.cloned().collect();
        if !steps.is_empty() {
            self.explorers.undo = Some(Undo {
                key: at.key.clone(),
                machine: at.machine.clone(),
                steps,
            });
        }
        self.note_arranged(at.source, says_moved(done), cx);
    }

    /// The explorers of the machine that `key` shows, with this one.
    pub(super) fn explorers_beside(&self, key: &PaneKey) -> Vec<PaneKey> {
        let all = self.viewers.iter().filter(|(other, entry)| {
            entry.folder.is_some() && self.is_same_machine(key.source_id(), other.source_id())
        });
        all.map(|(other, _)| other.clone()).collect()
    }

    /// Show every list and preview that these steps concern as they are now.
    fn follow_moves(&mut self, key: &PaneKey, done: &[Step], cx: &mut Context<Self>) {
        self.follow_files(key.source_id(), |path| followed(path, done));
        for other in self.explorers_beside(key) {
            let Some(entry) = self.viewers.get_mut(&other) else {
                continue;
            };
            let Some(folder) = entry.folder.as_mut() else {
                continue;
            };
            let has_moved = followed(&folder.directory, done);
            let is_elsewhere = has_moved.is_some();
            if let Some(directory) = has_moved {
                folder.directory = directory;
            }
            let shown = folder.directory.clone();
            let is_in = |path: &str| split(path).is_some_and(|(folder, _)| folder == shown);
            let arrived: Vec<_> = done
                .iter()
                .filter(|step| is_in(&step.to))
                .filter_map(|step| Some(split(&step.to)?.1.to_owned()))
                .collect();
            let has_left = done
                .iter()
                .any(|step| step.from.as_deref().is_some_and(is_in));
            if let Some(path) = folder.follow_preview(done) {
                entry.name = entry.name.take().map(|_| path);
            }
            if other == *key || is_elsewhere || has_left || !arrived.is_empty() {
                folder.awaited = arrived;
                folder.refresh();
            }
        }
        self.sync_viewers(cx);
        cx.notify();
    }
}

impl Folder {
    /// The previewed file is the same under its new path. Returns that.
    fn follow_preview(&mut self, done: &[Step]) -> Option<String> {
        let preview = self.preview.as_mut()?;
        let now = followed(&preview.target.path()?, done)?;
        let (directory, name) = split(&now)?;
        preview.target = Browse {
            directory: directory.to_owned(),
            name: Some(name.to_owned()),
        };
        Some(now)
    }
}

#[cfg(test)]
mod tests {
    use super::{followed, says_failed, says_moved, undo_of, Arrange, Step};

    fn step(from: &str, to: &str) -> Step {
        Step {
            from: (!from.is_empty()).then(|| from.to_owned()),
            to: to.to_owned(),
        }
    }

    #[test]
    fn steps_are_told_and_undone_the_other_way_round() {
        let moved = [
            step("/w/a", "/w/docs/a"),
            step("/w/b", "/w/docs/b"),
            step("/c", "/w/docs/c"),
        ];
        let back = |entries: &[&str], directory: &str| Arrange::Move {
            entries: entries.iter().map(|it| (*it).to_owned()).collect(),
            directory: directory.to_owned(),
        };
        let undo = [
            back(&["/w/docs/c"], "/"),
            back(&["/w/docs/b", "/w/docs/a"], "/w"),
        ];
        assert_eq!(undo_of(&moved), undo);
        // The folder has to be there again for what was in it.
        let both = [step("/w/src/a", "/w/old/a"), step("/w/src", "/w/old/src")];
        let undo = [back(&["/w/old/src"], "/w"), back(&["/w/old/a"], "/w/src")];
        assert_eq!(undo_of(&both), undo);
        let says = |done: &[Step]| says_moved(done);
        assert_eq!(says(&moved).as_deref(), Some("Moved 3 items to docs"));
        assert_eq!(says(&moved[..1]).as_deref(), Some("Moved a to docs"));
        assert_eq!(says(&[step("/w/a", "/a")]).as_deref(), Some("Moved a to /"));
        let apart = [step("/w/a", "/x/a"), step("/w/b", "/y/b")];
        assert_eq!(says(&apart).as_deref(), Some("Moved 2 items"));

        let renamed = [step("/w/a", "/w/b")];
        let name = Arrange::Rename {
            path: "/w/b".into(),
            name: "a".into(),
        };
        assert_eq!(undo_of(&renamed), [name]);
        assert_eq!(says(&renamed).as_deref(), Some("Renamed a to b"));
        // A new folder is in view, and goes by nobody's mistake.
        let made = [step("", "/w/new")];
        assert_eq!((undo_of(&made).len(), says(&made)), (0, None));
        assert_eq!(says(&[]), None);
    }

    #[test]
    fn what_lies_below_a_moved_folder_is_found_again() {
        let done = [step("", "/w/new"), step("/w/src", "/w/lib")];
        for (path, expected) in [
            ("/w/src", Some("/w/lib")),
            ("/w/src/deep/a.rs", Some("/w/lib/deep/a.rs")),
            ("/w/srcs", None),
            ("/w", None),
        ] {
            assert_eq!(followed(path, &done).as_deref(), expected, "{path}");
        }
    }

    #[test]
    fn what_stayed_is_named_with_the_reason() {
        let one = [("/w/a", "exists")];
        assert_eq!(
            says_failed(one.into_iter()),
            "a: Something else has this name"
        );
        let many = ["/a", "/b", "/c", "/d", "/e"].map(|path| (path, "read_only"));
        let says = says_failed(many.into_iter());
        assert!(says.starts_with("a: Writing is not allowed there\nb: "));
        assert!(says.ends_with("\nand 2 more"), "{says}");
        assert_eq!(says_failed([].into_iter()), "");
    }
}
