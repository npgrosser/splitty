//! What the assistant does with files. It goes through an explorer, as the user
//! does: that shows what happens, never replaces anything, and can take it back.
use super::acts::{CameTo, Done, GONE};
use super::*;
use crate::workspace::viewer::{into_folder, Told};
use splitty_client_core::assistant::Files;
use splitty_client_core::document::entries::{split, Action as Arrange};
use splitty_client_core::external_links::path_from;
use splitty_client_core::workspace::PaneKey;

/// Splitty says itself how it goes, and where the files are in the end.
const LOADS: &str = "It has begun. The user sees when it is done.";

/// What a call names, from the folder that the explorer shows.
fn located(path: &str, folder: &str) -> Result<String, String> {
    path_from(path, folder).ok_or_else(|| format!("{path} does not work there as a path"))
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

/// The model hears what has become of it.
pub(super) fn told(ends: Task<Told>, cx: &Context<Workspace>) -> Done {
    Done::Later(cx.spawn(async move |_, _| {
        let text = ends.await?;
        let text = text.unwrap_or_else(|| "It is there.".into());
        Ok((text.into(), CameTo::Success))
    }))
}

impl Workspace {
    pub(super) fn with_files(
        &mut self,
        pane: &PaneKey,
        what: &Files,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Done, String> {
        let folder = self.folder_path(pane).ok_or(GONE)?.to_owned();
        let at = |path: &str| located(path, &folder);
        // Without any it is what the user has chosen.
        let those = |this: &Self, paths: &[String]| -> Result<Vec<String>, String> {
            let chosen = this.chosen_entries(pane);
            let named = paths.iter().map(String::as_str);
            let paths: Vec<_> = match paths.is_empty() {
                true => chosen,
                false => named.collect(),
            };
            match paths.is_empty() {
                true => Err("Nothing is chosen there".into()),
                false => paths.into_iter().map(at).collect(),
            }
        };
        let arrange = match what {
            Files::Download(paths) if paths.is_empty() => {
                self.download_chosen(pane, window, cx)?;
                return Ok(Done::Now(LOADS.into()));
            }
            Files::Download(paths) => {
                let (directory, names) = of_one_folder(&those(self, paths)?)?;
                let begins = self.download_named(pane, directory, names, cx);
                return Ok(Done::Later(cx.spawn(async move |_, _| {
                    begins.await?;
                    Ok((LOADS.to_owned().into(), CameTo::Success))
                })));
            }
            Files::Move {
                paths,
                folder: into,
            } => {
                let into = at(into)?;
                let mut entries = those(self, paths)?;
                entries.retain(|path| split(path).is_none_or(|(folder, _)| folder != into));
                if entries.is_empty() {
                    return Err("They are in that folder already".into());
                }
                into_folder(&entries, &into)
            }
            Files::Rename { path, name } => vec![Arrange::Rename {
                path: at(path)?,
                name: name.clone(),
            }],
            Files::NewFolder(path) => {
                let path = at(path)?;
                let (directory, name) = split(&path).ok_or("That is no name for a folder")?;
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
