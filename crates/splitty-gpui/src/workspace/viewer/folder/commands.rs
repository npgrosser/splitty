//! The commands for files: what the palette, a key of the user or the assistant
//! has an explorer do. Each does what the control of the explorer does, and
//! says why where that is not offered.
use super::menu::{Choice, Subject};
use super::moves::Ended;
use super::*;
use crate::workspace::KeyCommand;
use splitty_client_core::assistant::exact;
use splitty_client_core::capability;
use splitty_client_core::document::entries::Action as Arrange;
use splitty_client_core::transfers::Wanted;

const NO_EXPLORER: &str = "Open a file explorer first";
const SEVERAL: &str = "Click into one of the file explorers first";
const AWAY: &str = "This folder cannot be reached now";
const UNSEEN: &str = "The file explorer is not in view any more";
const OLDER: &str = "The Splitty on that computer is too old for this";
const ONLY_CHANGED: &str = "Only changed files are listed. Show all files first";
const NO_CHANGES: &str = "Git knows nothing about this folder";
const NONE_CHOSEN: &str = "Choose a file or folder first";
const TOO_MANY: &str = "Choose only one file or folder";
const DELETED: &str = "This file is deleted";
const SPECIAL: &str = "Only files and folders can be downloaded";
/// So often is looked whether a list has come.
const LOOKS: Duration = Duration::from_millis(50);

impl Workspace {
    /// The explorer that a command is about: the one that has the focus, and
    /// without one the only one in view.
    fn explorer_in_use(&self) -> Result<PaneKey, &'static str> {
        let model = self.selected_model();
        let model = model.filter(|_| self.destination == Destination::Screens);
        let model = model.ok_or(NO_EXPLORER)?;
        let explorer = |pane: &str| {
            let key = model.pane_key(pane);
            self.folder_path(&key).is_some().then_some(key)
        };
        if let Some(key) = model.focused_pane().and_then(explorer) {
            return Ok(key);
        }
        let shown = model.displayed_panes();
        let mut shown = shown.iter().filter_map(|pane| explorer(pane));
        match (shown.next(), shown.next()) {
            (Some(key), None) => Ok(key),
            (Some(_), Some(_)) => Err(SEVERAL),
            (None, _) => Err(NO_EXPLORER),
        }
    }

    /// Carries out a command for files. None where it is another one. The error
    /// is for the user.
    pub(in crate::workspace) fn file_command(
        &mut self,
        command: KeyCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Result<(), &'static str>> {
        let choice = match command {
            KeyCommand::NewFile => Choice::NewFile,
            KeyCommand::NewFolder => Choice::NewFolder,
            KeyCommand::RenameFile => Choice::Rename,
            KeyCommand::Download if self.download_focused(cx) => return Some(Ok(())),
            KeyCommand::Download => Choice::Download,
            KeyCommand::UploadFiles => Choice::UploadFiles,
            KeyCommand::UploadFolder => Choice::UploadFolder,
            KeyCommand::UndoMove => return Some(self.undo_move(cx).map(Task::detach)),
            KeyCommand::ChangedFilesOnly => return Some(self.list_only_changed(window, cx)),
            KeyCommand::FileExplorer => return Some(self.explore_focused(cx)),
            KeyCommand::CompareBranch => return Some(self.compare_focused(window, cx)),
            _ => return None,
        };
        let chosen = self
            .explorer_in_use()
            .and_then(|key| self.choose_by_command(&key, choice, window, cx));
        Some(chosen)
    }

    /// Save the file that the focused pane shows, if that is no explorer.
    fn download_focused(&mut self, cx: &mut Context<Self>) -> bool {
        let model = self.selected_model();
        let focused = model.and_then(|model| Some(model.pane_key(model.focused_pane()?)));
        let file = focused.filter(|key| self.folder_path(key).is_none());
        file.is_some_and(|key| self.save_copy(&key, cx))
    }

    /// Does what a line of the menu does, as long as the menu would have it.
    fn choose_by_command(
        &mut self,
        key: &PaneKey,
        choice: Choice,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let about = self.allowed(key, choice)?;
        // Asked the same again, its field would go away.
        self.explorers.naming = None;
        self.choose_in_folder(key, choice, &about, window, cx);
        Ok(())
    }

    /// What this is about in an explorer, if its menu has a line for it.
    fn allowed(&mut self, key: &PaneKey, choice: Choice) -> Result<Subject, &'static str> {
        let about = self.subject_of(key, choice).ok_or(NO_EXPLORER)?;
        if choice.is_about_entries() && about.1.is_empty() {
            return Err(NONE_CHOSEN);
        }
        match self.offers_in_menu(key, choice) {
            true => Ok(about),
            false => Err(self.why_not(key, choice)),
        }
    }

    /// The names of what is chosen in an explorer, as its list has them. What is
    /// deleted is no longer there.
    pub(in crate::workspace) fn chosen_entries(&self, key: &PaneKey) -> Vec<&str> {
        let folder = self.viewers.get(key).and_then(|it| it.folder.as_deref());
        let chosen = folder.into_iter().flat_map(|folder| {
            let marked = folder.marked().into_iter();
            marked.filter(|(index, _)| !folder.is_deleted(*index))
        });
        chosen.map(|(_, entry)| entry.name.as_str()).collect()
    }

    pub(in crate::workspace) fn lists_only_changed(&self, key: &PaneKey) -> bool {
        let folder = self.viewers.get(key).and_then(|it| it.folder.as_deref());
        folder.is_some_and(|folder| folder.only_changed)
    }

    /// Save what is chosen in an explorer, as its menu does.
    pub(in crate::workspace) fn download_chosen(
        &mut self,
        key: &PaneKey,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        self.allowed(key, Choice::Download)?;
        self.download_entries(key, cx);
        Ok(())
    }

    /// Save these entries of one folder. The explorer goes there, and the user
    /// sees them chosen in it. The answer comes as soon as it has begun. It does
    /// not where the user has left the explorer until then.
    pub(in crate::workspace) fn download_named(
        &mut self,
        key: &PaneKey,
        directory: String,
        names: Vec<String>,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), String>> {
        let owner = self.folder_owner(key);
        let folder = self.viewers.get_mut(key).and_then(|it| it.folder.as_mut());
        let Some((owner, folder)) = owner.zip(folder) else {
            return Task::ready(Err(AWAY.into()));
        };
        folder.only_changed = false;
        folder.navigate(directory.clone());
        folder.awaited = names.clone();
        self.sync_viewers(cx);
        cx.notify();
        let (key, since) = (key.clone(), cx.background_executor().now());
        cx.spawn(async move |this, cx| loop {
            let listed = this.update(cx, |this, cx| {
                if this.folder_owner(&key).as_ref() != Some(&owner) {
                    return Some(Err(UNSEEN.into()));
                }
                let wanted = this.listed_there(&key, &directory, &names)?;
                Some(wanted.map(|wanted| this.download(&key, wanted, 0, cx)))
            });
            let waited = cx.background_executor().now().duration_since(since);
            match listed {
                Ok(Some(begun)) => return begun,
                Ok(None) if waited < ANSWER_TIMEOUT => {}
                _ => return Err(AWAY.into()),
            }
            cx.background_executor().timer(LOOKS).await;
        })
    }

    /// These entries of a folder that an explorer has gone to. None until it has
    /// a new list. The error is for whoever has named them.
    fn listed_there(
        &self,
        key: &PaneKey,
        directory: &str,
        names: &[String],
    ) -> Option<Result<Vec<Wanted>, String>> {
        let folder = self.viewers.get(key).and_then(|it| it.folder.as_deref());
        let Some(folder) = folder.filter(|folder| folder.directory == directory) else {
            return Some(Err("The file explorer shows another folder by now".into()));
        };
        if let Some(error) = folder.error {
            return Some(Err(error.into()));
        }
        let is_list = |read: &FolderRead| read.target.name.is_none();
        let is_coming = folder.pending.as_ref().is_some_and(is_list);
        let entries = &folder.listing.as_ref().filter(|_| !is_coming)?.entries;
        let wanted = |name: &String| {
            let entry = entries.iter().find(|entry| entry.name == *name);
            let entry = entry
                .ok_or_else(|| format!("{} is not in the list of that folder", exact(name)))?;
            if entry.kind == ItemKind::Other {
                return Err(format!("{}: {SPECIAL}", exact(name)));
            }
            if !self.folder_offers(key).downloads_all(&[entry]) {
                return Err(OLDER.into());
            }
            Ok(Wanted {
                directory: directory.to_owned(),
                name: name.clone(),
                is_folder: entry.kind == ItemKind::Folder,
                size: entry.size,
            })
        };
        Some(names.iter().map(wanted).collect())
    }

    /// Move, rename or make something on the machine of an explorer in view.
    pub(in crate::workspace) fn arrange_by_path(
        &mut self,
        key: &PaneKey,
        actions: Vec<Arrange>,
        cx: &mut Context<Self>,
    ) -> Result<Task<Ended>, &'static str> {
        if self.folder_owner(key).is_none() {
            return Err(AWAY);
        }
        if !self.can(key, capability::VIEWER_FILES) {
            return Err(OLDER);
        }
        Ok(self.arrange(key, actions, cx))
    }

    /// Why the menu of an explorer does not have this line.
    fn why_not(&self, key: &PaneKey, choice: Choice) -> &'static str {
        let folder = self.viewers.get(key).and_then(|it| it.folder.as_deref());
        let Some(folder) = folder.filter(|_| self.folder_owner(key).is_some()) else {
            return AWAY;
        };
        let marked = folder.marked();
        let is_file_or_folder = |entry: &Entry| entry.kind != ItemKind::Other;
        match choice {
            Choice::Download => match marked.as_slice() {
                [(index, _)] if folder.is_deleted(*index) => DELETED,
                [(_, entry)] if !is_file_or_folder(entry) => SPECIAL,
                _ => OLDER,
            },
            _ if folder.only_changed => ONLY_CHANGED,
            Choice::Rename if marked.len() > 1 => TOO_MANY,
            _ => OLDER,
        }
    }

    /// List only what has changed, or everything again.
    fn list_only_changed(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let key = self.explorer_in_use()?;
        let folder = self.viewers.get(&key).and_then(|it| it.folder.as_deref());
        let folder = folder.filter(|_| self.folder_owner(&key).is_some());
        let folder = folder.ok_or(AWAY)?;
        if !folder.can_list_changed() {
            return Err(folder.changed.error.unwrap_or(NO_CHANGES));
        }
        self.folder_action(&key, Action::Changed, window, cx);
        Ok(())
    }

    /// Filter the list, as the key for finding does there. False where the pane
    /// is no explorer.
    pub(in crate::workspace::viewer) fn find_in_folder(
        &mut self,
        key: &PaneKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let is_explorer = self.folder_path(key).is_some();
        if is_explorer {
            self.folder_action(key, Action::Filter, window, cx);
        }
        is_explorer
    }
}
