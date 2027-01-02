//! What the assistant changes about the window itself: where panes and Screens
//! are, and what is shown beside the terminals.
use super::acts::{failed, CameTo, Done, Ends, GONE, SETTLES};
use super::names::Known;
use super::*;
use crate::workspace::hosts::{HostAction, HostGroupTarget};
use crate::workspace::viewer::{no_branches, Start};
use splitty_client_core::assistant::{exact, Place, View};
use splitty_client_core::external_links::{home_of, named_file, path_from, LinkedFile};
use splitty_client_core::native_workspace::{CheckoutQuestion, Choices};
use splitty_client_core::workspace::diff::LAST_COMMIT;
use splitty_client_core::workspace::PaneKey;
use std::collections::HashSet;

/// So often is looked whether something has come.
const AGAIN: Duration = Duration::from_millis(80);
/// So many branches are named where the one that was wanted is not there.
const MAX_NAMED: usize = 30;
const NO_CHANGES: &str = "Nothing has opened. There may be no changes, or no repository of Git";

/// The file or folder on the computer of a pane that works in `folder`. Without
/// the home of the user there, `~` is the one that this folder is in.
fn located(path: &str, folder: Option<&str>, home: Option<&str>) -> Option<LinkedFile> {
    let rest = path.strip_prefix('~');
    let rest = rest.filter(|rest| rest.is_empty() || rest.starts_with('/'));
    let home = home.or_else(|| home_of(folder?));
    let whole = rest.zip(home).map(|(rest, home)| format!("{home}{rest}"));
    let path = whole.as_deref().unwrap_or(path);
    let path = match path.trim_end_matches('/') {
        "." => folder?,
        "" => "/",
        path => return named_file(path, folder),
    };
    Some(LinkedFile {
        path: path.to_owned(),
        place: None,
    })
}

fn last_part(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// What a comparison begins with that somebody calls so who is in `folder` and
/// knows `home` as `~`: a branch, also without what stands before its last `/`,
/// or the folder of another worktree. The error names those that are there.
fn start_called(
    name: &str,
    folder: &str,
    home: Option<&str>,
    found: &Choices,
) -> Result<Start, String> {
    let branches = || found.branches.iter();
    // Everywhere else what stands before a name can be a part of it.
    let is_copy = |branch: &String| {
        let own = branch.strip_prefix("origin/");
        own.is_some_and(|own| branches().any(|other| other == own))
    };
    let is_last = |path: &str| last_part(path).eq_ignore_ascii_case(name);
    let alike: Vec<_> = branches()
        .filter(|it| it.eq_ignore_ascii_case(name))
        .collect();
    let short: Vec<_> = branches()
        .filter(|it| is_last(it) && !is_copy(it))
        .collect();
    let path = path_from(name, folder, home);
    let worktrees = || found.worktrees.iter().map(|worktree| &worktree.path);
    let there: Vec<_> = worktrees()
        .filter(|it| path.as_ref() == Some(it) || is_last(it))
        .collect();
    let same: Vec<_> = branches().filter(|it| *it == name).collect();
    match (&*same, &*alike, &*short, &*there) {
        ([branch, ..], ..) | (_, [branch], ..) | (_, [], [branch], _) => {
            Ok(Start::Branch(Some(branch.to_string())))
        }
        (_, [], [], [worktree]) => Ok(Start::Worktree(worktree.to_string())),
        _ => {
            let named = branches().map(|branch| exact(branch)).take(MAX_NAMED);
            let mut known = named.collect::<Vec<_>>().join(", ");
            let worktrees = worktrees().map(|path| exact(last_part(path)));
            let worktrees = worktrees.take(MAX_NAMED).collect::<Vec<_>>().join(", ");
            if !worktrees.is_empty() {
                known += &format!(". Other worktrees: {worktrees}");
            }
            Err(format!(
                "It is not clear which branch {} is. There are: {known}",
                exact(name)
            ))
        }
    }
}

impl Workspace {
    /// The panes of a Screen that are there, whatever they show.
    fn panes_on(&self, screen: &ScreenKey) -> HashSet<PaneKey> {
        let source = self.model_for_source(screen.source_id());
        let panes = source.and_then(|source| {
            let state = source.screen(screen.screen_id())?.snapshot()?;
            let panes = state.panes.iter();
            Some(panes.map(|(id, _)| source.pane_key(id.as_str())).collect())
        });
        panes.unwrap_or_default()
    }

    /// Wait until something has come of an order. `why` is the answer if
    /// nothing does.
    fn comes_true(
        &self,
        why: &'static str,
        is_done: impl Fn(&Self) -> bool + 'static,
        cx: &mut Context<Self>,
    ) -> Ends {
        let since = cx.background_executor().now();
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(AGAIN).await;
            let waited = cx.background_executor().now().duration_since(since);
            let is_done = this.read_with(cx, |this, _| is_done(this));
            match is_done {
                Err(_) => return Err(GONE.into()),
                Ok(true) => return Ok(("It is there.".into(), CameTo::Success)),
                Ok(false) if waited >= SETTLES => return Err(why.into()),
                Ok(false) => {}
            }
        })
    }

    /// Wait until a pane has come to a Screen beside those that were there
    /// `before`, and knows what it shows. `why` is the answer if none does.
    fn pane_comes(
        &self,
        screen: ScreenKey,
        before: HashSet<PaneKey>,
        why: &'static str,
        cx: &mut Context<Self>,
    ) -> Ends {
        let (on, known) = (screen.clone(), before.clone());
        let is_open = move |this: &Self| !this.panes_on(&on).is_subset(&known);
        let opens = self.comes_true(why, is_open, cx);
        cx.spawn(async move |this, cx| {
            let opened = opens.await?;
            let is_read = move |this: &Self| {
                let now = this.panes_on(&screen);
                let mut new = now.difference(&before);
                new.all(|pane| this.has_been_read(pane))
            };
            // It is there all the same where that takes longer.
            let reads = this.update(cx, |this, cx| this.comes_true("", is_read, cx));
            if let Ok(reads) = reads {
                let _ = reads.await;
            }
            Ok(opened)
        })
    }

    /// Show something in a pane of its own.
    pub(super) fn view_beside(
        &mut self,
        pane: &PaneKey,
        what: &View,
        cx: &mut Context<Self>,
    ) -> Result<Done, String> {
        const NO_TERMINAL: &str = "It has no terminal. Take another pane on that computer";
        let screen = self.screen_of(pane).ok_or(GONE)?;
        let before = self.panes_on(&screen);
        let source = self.execution_token(pane.source_id());
        let source = source.ok_or("Its host is not connected")?;
        let why = match what {
            View::Changes { against, folder } => {
                let folder = folder.clone().or_else(|| self.folder_of(pane, cx));
                let folder = folder.ok_or("The working directory is not known")?;
                if let Some(from) = against {
                    return self.compare_beside(pane, source, screen, folder, from, cx);
                }
                self.review_folder(source, screen.screen_id(), pane.pane_id(), folder, None, cx);
                NO_CHANGES
            }
            View::File(_) | View::Entry(_) => {
                let folder = self.folder_of(pane, cx);
                let machine = self.machine_of(pane.source_id());
                let home = machine.and_then(|machine| self.home_on(&machine));
                let home = home.map(str::to_owned);
                let locate = |folder: Option<&str>| match what {
                    View::File(path) => located(path, folder, home.as_deref()),
                    View::Entry(file) => Some(file.clone()),
                    View::Changes { .. } | View::Page(_) => None,
                };
                if !self.open_file(source, pane.pane_id(), folder, locate, cx) {
                    return Err("This path does not work there. Give the whole path".into());
                }
                "Nothing new has opened. There may be no such file, or it was open already"
            }
            View::Page(page) => {
                let model = self.model_for_source(pane.source_id()).ok_or(GONE)?;
                let route = model.terminal_token(pane.pane_id()).ok_or(NO_TERMINAL)?;
                if !self.shows_pages(&route) {
                    return Err("Web pages cannot be shown in Splitty here".into());
                }
                self.open_page(&route, page.clone(), cx);
                "Nothing new has opened. The page may be open already"
            }
        };
        Ok(Done::Later(self.pane_comes(screen, before, why, cx)))
    }

    /// Show what has changed in a folder from the branch that somebody calls so.
    /// Which ones there are, the computer of the pane knows.
    fn compare_beside(
        &mut self,
        pane: &PaneKey,
        source: SourceToken,
        screen: ScreenKey,
        folder: String,
        from: &str,
        cx: &mut Context<Self>,
    ) -> Result<Done, String> {
        if !self.compares_branches(pane) {
            return Err("The Splitty on that computer is too old for this".into());
        }
        let machine = self.machine_of(pane.source_id());
        let home = machine.and_then(|machine| self.home_on(&machine));
        let home = home.or_else(|| home_of(&folder)).map(str::to_owned);
        let (reply, mut answer) = mpsc::channel(1);
        let is_last_commit = from.eq_ignore_ascii_case(LAST_COMMIT);
        if !is_last_commit {
            let directory = folder.clone();
            self.ask_checkout(source, CheckoutQuestion::Choices { directory, reply });
        }
        let (pane, from) = (pane.pane_id().to_owned(), from.to_owned());
        Ok(Done::Later(cx.spawn(async move |this, cx| {
            let start = match is_last_commit {
                true => Start::Branch(Some(LAST_COMMIT.into())),
                false => match answer.recv().await {
                    Some(Ok(found)) => start_called(&from, &folder, home.as_deref(), &found)?,
                    Some(Err(code)) => return Err(no_branches(&code).into()),
                    None => return Err(no_branches("not_sent").into()),
                },
            };
            let (directory, base) = match start {
                Start::Branch(base) => (folder, base),
                Start::Worktree(directory) => (directory, None),
            };
            let opens = this.update(cx, |this, cx| {
                let before = this.panes_on(&screen);
                this.review_folder(source, screen.screen_id(), &pane, directory, base, cx);
                this.pane_comes(screen, before, NO_CHANGES, cx)
            });
            opens.map_err(|_| GONE)?.await
        })))
    }

    pub(super) fn move_pane_to(
        &mut self,
        pane: &PaneKey,
        to: &Place,
        cx: &mut Context<Self>,
    ) -> Result<Done, String> {
        const STAYS: &str = "It has not moved";
        let from = self.screen_of(pane).ok_or(GONE)?;
        let model = self.selected_model().ok_or("No Screen is open")?;
        if let Place::Beside(other, side) = to {
            let drag = model.capture_drag(pane.pane_id()).ok_or(STAYS)?;
            let target = model.slot_for(other.pane_id()).ok_or(GONE)?.to_owned();
            if !model.check_move(&drag, &target, *side).map_err(failed)? {
                return Ok(Done::Now("It is there already.".into()));
            }
            let place = Command::MovePane {
                drag: drag.clone(),
                target,
                placement: *side,
            };
            self.send_captured(drag.source_token(), place, cx);
            return Ok(Done::Now("It is there.".into()));
        }
        let source = model.capture_pane_action(pane.pane_id()).map_err(failed)?;
        let existing = match to {
            Place::Screen(screen) => Some(screen.screen_id()),
            Place::NewScreen | Place::Beside(..) => None,
        };
        self.choose_transfer_captured(source, existing, cx);
        if self.pending_transfer.is_none() {
            return Err(self.status.clone());
        }
        let pane = pane.clone();
        let is_away = move |this: &Self| {
            let now = this.screen_of(&pane);
            this.pending_transfer.is_none() && now.is_some_and(|now| now != from)
        };
        Ok(Done::Later(self.comes_true(STAYS, is_away, cx)))
    }

    /// Put a Screen before another one in the list, or at its end.
    pub(super) fn arrange_screen(
        &mut self,
        screen: &ScreenKey,
        before: Option<ScreenKey>,
        cx: &mut Context<Self>,
    ) -> Result<Done, String> {
        let owner = self.lifecycle_token().ok_or("There is no workspace yet")?;
        match self.place_screen(owner, screen.clone(), before, cx) {
            true => Ok(Done::Now("It is there.".into())),
            false => Err("It cannot go there now".into()),
        }
    }

    /// Close the connection to a host. Its Screens run on there.
    pub(super) fn disconnect_from(
        &mut self,
        host: &str,
        cx: &mut Context<Self>,
    ) -> Result<Done, String> {
        const AWAY: &str = "This host is not connected";
        let Known { source, .. } = self.known_host(host).ok_or("This host is gone")?;
        let (source, _) = source.ok_or(AWAY)?;
        let model = self.model.as_ref().ok_or(AWAY)?;
        match HostGroupTarget::capture(model, source) {
            Some(group) => self.close_host(&group, cx),
            // Nothing of it is open here.
            None => {
                let host = model.host(source).ok_or(AWAY)?;
                let release = HostAction::Release(host.action_target().clone());
                self.host_action(release, cx);
            }
        }
        Ok(Done::Now("It is disconnected.".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::{located, start_called, Start};
    use splitty_client_core::native_workspace::{Choices, Worktree};

    #[test]
    fn a_branch_or_worktree_is_found_by_what_people_call_it() {
        let worktree = |path: &str| Worktree {
            path: path.into(),
            branch: None,
        };
        let branches = [
            "main",
            "feat/login",
            "origin/main",
            "origin/feat/login",
            "origin/old",
            "fix/Login",
            "fix/export",
            "origin/fix/export",
            "fix/import",
            "me/fix/import",
        ];
        let found = Choices {
            branches: branches.map(Into::into).into(),
            worktrees: vec![worktree("/home/me/trees/next"), worktree("/srv/export")],
        };
        let home = Some("/home/me");
        let start = |name: &str| start_called(name, "/home/me/app", home, &found);
        let branch = |name: &str| Ok(Start::Branch(Some(name.into())));
        for (name, is) in [
            ("main", "main"),
            ("Main", "main"),
            ("origin/main", "origin/main"),
            ("FEAT/login", "feat/login"),
            ("old", "origin/old"),
            // What the remote has of it is no second one.
            ("export", "fix/export"),
        ] {
            assert_eq!(start(name), branch(is), "{name}");
        }
        for (name, path) in [
            ("next", "/home/me/trees/next"),
            ("../trees/next", "/home/me/trees/next"),
            ("~/trees/next", "/home/me/trees/next"),
            ("/srv/export", "/srv/export"),
        ] {
            assert_eq!(start(name), Ok(Start::Worktree(path.into())), "{name}");
        }
        // Two are called so, or none.
        for name in ["login", "import", "gone", ""] {
            let error = start(name).unwrap_err();
            let branches = "\"fix/Login\", \"fix/export\"";
            assert!(
                error.contains(branches) && error.ends_with("\"next\", \"export\""),
                "{name}: {error}"
            );
        }
    }

    #[test]
    fn a_path_is_meant_from_the_folder_of_its_pane() {
        let folder = Some("/home/someone/code/shop");
        for (path, found) in [
            ("README.md", Some("/home/someone/code/shop/README.md")),
            ("src/", Some("/home/someone/code/shop/src")),
            (
                "../api/Cargo.toml",
                Some("/home/someone/code/api/Cargo.toml"),
            ),
            ("~/notes.md", Some("/home/someone/notes.md")),
            ("/etc/hosts", Some("/etc/hosts")),
            (".", folder),
            ("/", Some("/")),
        ] {
            let located = located(path, folder, None).map(|file| file.path);
            assert_eq!(located.as_deref(), found, "{path}");
        }
        assert_eq!(located("README.md", None, None), None);
        for (path, found) in [("~", "/root"), ("~/a.md", "/root/a.md"), ("~b", "/srv/~b")] {
            let located = located(path, Some("/srv"), Some("/root"));
            assert_eq!(located.unwrap().path, found);
        }
    }
}
