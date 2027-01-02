//! What the assistant does with files. It goes through an explorer, as the user
//! does: that shows what happens, never replaces anything, and can take it back.
use super::acts::{CameTo, Done, GONE};
use super::*;
use crate::workspace::viewer::{into_folder, Ended};
use splitty_client_core::assistant::{became, Explorer, Files, Those};
use splitty_client_core::document::entries::{split, Action as Arrange};
use splitty_client_core::external_links::UserHome;
use splitty_client_core::workspace::PaneKey;

/// Splitty says itself how it goes, and where the files are in the end.
const LOADS: &str = "It has begun. The user sees when it is done.";

/// So many changes of the explorers are remembered until the next call.
const MOST_SHOWN: usize = 64;

/// What the explorers have shown, each time with how much the model has been
/// told once it knows that.
#[derive(Default)]
pub(super) struct Shown(Vec<(usize, Vec<(PaneKey, Explorer)>)>);

impl Shown {
    pub(super) fn add(&mut self, told: usize, explorers: Vec<(PaneKey, Explorer)>) {
        if self.0.last().is_some_and(|(_, last)| *last == explorers) {
            return;
        }
        if self.0.len() == MOST_SHOWN {
            self.0.remove(0);
        }
        self.0.push((told, explorers));
    }

    /// What the model knew of them when it had been told so much. It knows no
    /// less with its next call. What is forgotten by now it does not know.
    pub(super) fn then(&mut self, knew: usize) -> &[(PaneKey, Explorer)] {
        let Some(at) = self.0.iter().rposition(|(told, _)| *told <= knew) else {
            return &[];
        };
        self.0.drain(..at);
        &self.0[0].1
    }
}

/// The folder that all of these are in, and their names.
fn of_one_folder(paths: &[String]) -> Result<(String, Vec<String>), &'static str> {
    const NONE: &str = "Name the files";
    const SEVERAL: &str = "They are in different folders. Take those of one folder at a time";
    let parts: Option<Vec<_>> = paths.iter().map(|path| split(path)).collect();
    let parts = parts.ok_or(NONE)?;
    let (folder, _) = *parts.first().ok_or(NONE)?;
    if parts.iter().any(|(other, _)| *other != folder) {
        return Err(SEVERAL);
    }
    let names = parts.iter().map(|(_, name)| (*name).to_owned());
    Ok((folder.to_owned(), names.collect()))
}

/// The model hears what has become of it. It knows `home` as `~` there.
pub(super) fn told(ends: Task<Ended>, home: UserHome, cx: &Context<Workspace>) -> Done {
    Done::Later(cx.spawn(async move |_, _| {
        let ended = ends.await;
        let text = became(&ended.all, ended.stopped.as_deref(), &home)?;
        Ok((text.into(), CameTo::Success))
    }))
}

impl Workspace {
    pub(super) fn with_files(
        &mut self,
        pane: &PaneKey,
        what: &Files,
        home: UserHome,
        cx: &mut Context<Self>,
    ) -> Result<Done, String> {
        let arrange = match what {
            Files::Download(those) => return self.saves_files_of(pane, those, cx),
            Files::Move { those, folder } => into_folder(&those.paths, folder),
            Files::Rename { path, name } => vec![Arrange::Rename {
                path: path.clone(),
                name: name.clone(),
            }],
            Files::NewFolder(path) => {
                let (directory, name) = split(path).ok_or("That is no name for a folder")?;
                vec![Arrange::CreateFolder {
                    directory: directory.to_owned(),
                    name: name.to_owned(),
                    existing: false,
                }]
            }
        };
        let ends = self.arrange_by_path(pane, arrange, cx)?;
        Ok(told(ends, home, cx))
    }

    fn saves_files_of(
        &mut self,
        pane: &PaneKey,
        those: &Those,
        cx: &mut Context<Self>,
    ) -> Result<Done, String> {
        // What is chosen in a list of changed files can be in several folders.
        let shown = self.explorer(pane).ok_or(GONE)?;
        if those.are_chosen && those.paths == shown.paths() {
            self.download_chosen(pane, cx)?;
            return Ok(Done::Now(LOADS.into()));
        }
        let (directory, names) = of_one_folder(&those.paths)?;
        let begins = self.download_named(pane, directory, names, cx);
        Ok(Done::Later(cx.spawn(async move |_, _| {
            begins.await?;
            Ok((LOADS.to_owned().into(), CameTo::Success))
        })))
    }
}

#[cfg(test)]
mod tests {
    use super::{of_one_folder, Explorer, Shown, UserHome, MOST_SHOWN};
    use splitty_client_core::workspace::SourceWorkspace;
    use uuid::Uuid;

    #[test]
    fn a_call_knows_what_was_shown_when_it_was_made() {
        let pane = SourceWorkspace::new(Uuid::new_v4()).pane_key("p1");
        let at = |n: usize| {
            let explorer = Explorer {
                connection: None,
                directory: format!("/srv/{n}"),
                home: UserHome::default(),
                chosen: Vec::new(),
                only_changed: false,
            };
            vec![(pane.clone(), explorer)]
        };
        let mut shown = Shown::default();
        assert!(shown.then(9).is_empty());
        shown.add(1, at(1));
        shown.add(2, at(1));
        shown.add(4, at(2));
        assert_eq!(shown.then(3), at(1));
        assert_eq!(shown.then(4), at(2));
        assert!(shown.then(3).is_empty(), "that is over");
        for n in 5..5 + MOST_SHOWN {
            shown.add(n, at(n));
        }
        assert!(shown.then(4).is_empty(), "nobody guesses what is forgotten");
        assert_eq!(shown.then(5), at(5));
        assert_eq!(shown.then(usize::MAX), at(4 + MOST_SHOWN));
    }

    #[test]
    fn a_download_takes_the_entries_of_one_folder() {
        let of = |paths: &[&str]| {
            let paths: Vec<_> = paths.iter().map(|path| (*path).to_owned()).collect();
            of_one_folder(&paths)
        };
        let names = vec!["a.md".to_owned(), "src".to_owned()];
        assert_eq!(of(&["/w/a.md", "/w/src"]), Ok(("/w".into(), names)));
        assert_eq!(of(&["/etc"]), Ok(("/".into(), vec!["etc".into()])));
        for paths in [&["/w/a.md", "/w/src/b.md"][..], &["/"], &[]] {
            assert!(of(paths).is_err(), "{paths:?}");
        }
    }
}
