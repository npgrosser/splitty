//! What the assistant does with files. It goes through an explorer, as the user
//! does: that shows what happens, never replaces anything, and can take it back.
use super::acts::{CameTo, Done, GONE};
use super::*;
use crate::workspace::viewer::{into_folder, Ended};
use splitty_client_core::assistant::{became, Files, Those};
use splitty_client_core::document::entries::{split, Action as Arrange};
use splitty_client_core::workspace::PaneKey;

/// Splitty says itself how it goes, and where the files are in the end.
const LOADS: &str = "It has begun. The user sees when it is done.";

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

/// The model hears what has become of it.
pub(super) fn told(ends: Task<Ended>, cx: &Context<Workspace>) -> Done {
    Done::Later(cx.spawn(async move |_, _| {
        let ended = ends.await;
        let text = became(&ended.all, ended.stopped.as_deref())?;
        Ok((text.into(), CameTo::Success))
    }))
}

impl Workspace {
    pub(super) fn with_files(
        &mut self,
        pane: &PaneKey,
        what: &Files,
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
        Ok(told(ends, cx))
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
    use super::of_one_folder;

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
