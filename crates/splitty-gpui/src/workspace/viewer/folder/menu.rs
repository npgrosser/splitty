//! The context menu of an explorer: what can be done with the entry under the
//! pointer, with all that are chosen, or in the folder itself.
use super::names::Purpose;
use super::*;
use gpui_kit::component::menu::PopupMenuItem;
use gpui_kit::{ClipboardItem, DismissEvent};
use splitty_client_core::capability;
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Choice {
    Open,
    OpenInTab,
    ShowChanges,
    ShowInFolder,
    Terminal,
    Rename,
    Download,
    Copy,
    NewFile,
    NewFolder,
    UploadFiles,
    UploadFolder,
    Refresh,
}

impl Choice {
    /// It is about what is chosen, and not about the folder.
    pub(super) fn is_about_entries(self) -> bool {
        matches!(self, Self::Rename | Self::Download)
    }
}

/// A folder, and the names of entries in it.
pub(super) type Subject = (String, Vec<String>);

/// A line of a menu; none between two groups.
type Line = Option<(Choice, String)>;

/// What a menu can offer on a machine.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Offers {
    /// New files.
    writes: bool,
    /// Other names and new folders.
    arranges: bool,
    downloads: bool,
    /// Also of folders.
    downloads_folders: bool,
    uploads: bool,
}

impl Offers {
    pub(super) fn downloads_all(&self, entries: &[&Entry]) -> bool {
        let is_folder = |entry: &&Entry| entry.kind == ItemKind::Folder;
        self.downloads && (self.downloads_folders || !entries.iter().any(is_folder))
    }
}

/// What the menu is about.
#[derive(Debug)]
struct On<'a> {
    /// The chosen entries; none for the folder itself.
    entries: &'a [&'a Entry],
    /// The list has the changed files at any depth.
    is_changed_list: bool,
    has_changes: bool,
    /// Only the last commit has it.
    is_deleted: bool,
}

fn lines(on: &On, offers: Offers) -> Vec<Line> {
    use Choice::*;
    let item = |choice, label: &str| Some((choice, label.to_owned()));
    let when = |is_offered: bool, choice, label: &str| match is_offered {
        true => item(choice, label),
        false => None,
    };
    let is_file = |entry: &&Entry| entry.kind == ItemKind::File;
    let groups = match on.entries {
        [] => vec![
            vec![
                when(offers.writes && !on.is_changed_list, NewFile, "New File…"),
                when(
                    offers.arranges && !on.is_changed_list,
                    NewFolder,
                    "New Folder…",
                ),
            ],
            vec![
                when(
                    offers.uploads && !on.is_changed_list,
                    UploadFiles,
                    "Upload Files…",
                ),
                when(
                    offers.uploads && !on.is_changed_list,
                    UploadFolder,
                    "Upload Folder…",
                ),
            ],
            vec![
                item(Terminal, "Open Terminal Here"),
                item(Copy, "Copy Path"),
                item(Refresh, "Refresh"),
            ],
        ],
        [entry] => {
            let is_folder = entry.kind == ItemKind::Folder;
            let is_there = !on.is_deleted;
            vec![
                vec![
                    when(is_folder || is_file(entry), Open, "Open"),
                    when(is_file(entry) && is_there, OpenInTab, "Open in New Tab"),
                    when(is_folder, Terminal, "Open Terminal Here"),
                    when(
                        is_file(entry) && on.has_changes,
                        ShowChanges,
                        "Show Changes",
                    ),
                    when(
                        on.is_changed_list && is_there,
                        ShowInFolder,
                        "Show in Folder",
                    ),
                ],
                vec![
                    when(offers.arranges && !on.is_changed_list, Rename, "Rename…"),
                    when(
                        offers.downloads_all(on.entries)
                            && is_there
                            && (is_folder || is_file(entry)),
                        Download,
                        "Download",
                    ),
                    when(offers.uploads && is_folder, UploadFiles, "Upload Files…"),
                ],
                vec![item(Copy, "Copy Path")],
            ]
        }
        several => vec![vec![
            when(
                offers.downloads_all(several),
                Download,
                &format!("Download {} Items", several.len()),
            ),
            item(Copy, "Copy Paths"),
        ]],
    };
    let mut lines = Vec::new();
    for group in groups {
        let group: Vec<_> = group.into_iter().flatten().collect();
        if group.is_empty() {
            continue;
        }
        if !lines.is_empty() {
            lines.push(None);
        }
        lines.extend(group.into_iter().map(Some));
    }
    lines
}

fn shortcut(choice: Choice) -> Option<&'static str> {
    match choice {
        Choice::Rename => Some("F2"),
        Choice::Refresh => Some("F5"),
        _ => None,
    }
}

impl Workspace {
    pub(super) fn folder_offers(&self, key: &PaneKey) -> Offers {
        let model = self.model_for_source(key.source_id());
        Offers {
            writes: self.saves_files(key),
            arranges: self.can(key, capability::VIEWER_FILES),
            downloads: model.is_some_and(SourceWorkspace::ranges_supported),
            downloads_folders: self.can(key, capability::VIEWER_TREES),
            uploads: self.can_upload(key),
        }
    }

    /// The right button went down on the row with this name, or beside all.
    pub(super) fn press_for_menu(&mut self, key: &PaneKey, name: Option<&str>) {
        let Some(folder) = self.viewers.get_mut(key).and_then(|it| it.folder.as_mut()) else {
            return;
        };
        let Some(name) = name else {
            folder.menu_on = false;
            return;
        };
        folder.menu_on = true;
        // The preview stays what it is.
        if !folder.marked().iter().any(|(_, entry)| entry.name == name) {
            folder.chosen.these(std::iter::once(name));
        }
    }

    /// What the open menu is about: entries that are chosen in a folder, or
    /// without any the folder itself.
    fn menu_subject(&self, key: &PaneKey) -> Option<Subject> {
        let folder = self.viewers.get(key)?.folder.as_deref()?;
        let marked = match folder.menu_on {
            true => folder.marked(),
            false => Vec::new(),
        };
        let names = marked.iter().map(|(_, entry)| entry.name.clone());
        Some((folder.directory.clone(), names.collect()))
    }

    /// What a command is about, as if the menu had been opened for it.
    pub(super) fn subject_of(&mut self, key: &PaneKey, choice: Choice) -> Option<Subject> {
        let folder = self.viewers.get_mut(key)?.folder.as_mut()?;
        folder.menu_on = choice.is_about_entries();
        self.menu_subject(key)
    }

    /// Whether the menu has a line for this.
    pub(super) fn offers_in_menu(&self, key: &PaneKey, choice: Choice) -> bool {
        let lines = self.folder_menu_lines(key);
        lines
            .iter()
            .flatten()
            .any(|(offered, _)| *offered == choice)
    }

    /// The lines of the menu as it opens now.
    fn folder_menu_lines(&self, key: &PaneKey) -> Vec<Line> {
        let folder = self.viewers.get(key).and_then(|it| it.folder.as_deref());
        let Some(folder) = folder.filter(|_| self.folder_owner(key).is_some()) else {
            return Vec::new();
        };
        let marked = match folder.menu_on {
            true => folder.marked(),
            false => Vec::new(),
        };
        let entries: Vec<&Entry> = marked.iter().map(|(_, entry)| *entry).collect();
        let first = marked.first().map(|(index, _)| *index);
        let on = On {
            entries: &entries,
            is_changed_list: folder.only_changed,
            has_changes: first.is_some_and(|index| folder.mark(index).is_some()),
            is_deleted: first.is_some_and(|index| folder.is_deleted(index)),
        };
        lines(&on, self.folder_offers(key))
    }

    pub(super) fn folder_menu(
        owner: &WeakEntity<Self>,
        key: &PaneKey,
        menu: PopupMenu,
        cx: &mut Context<PopupMenu>,
    ) -> PopupMenu {
        let is_open = |owner: &WeakEntity<Self>, key: &PaneKey, menu, cx: &mut App| {
            let _ = owner.update(cx, |this, cx| {
                let folder = this.viewers.get_mut(key).and_then(|it| it.folder.as_mut());
                if let Some(folder) = folder {
                    folder.menu = menu;
                    cx.notify();
                }
            });
        };
        is_open(owner, key, Some(cx.weak_entity()), cx);
        let (open_in, menu_key) = (owner.clone(), key.clone());
        let closes = move |_: &mut PopupMenu, _: &DismissEvent, cx: &mut Context<PopupMenu>| {
            is_open(&open_in, &menu_key, None, cx);
        };
        cx.subscribe_self(closes).detach();
        let lines = owner.read_with(cx, |this, _| this.folder_menu_lines(key));
        menu_of(owner, key, menu, lines.unwrap_or_default(), cx)
    }

    /// What can be made in the folder, for the button above the list.
    pub(super) fn new_menu(
        owner: &WeakEntity<Self>,
        key: &PaneKey,
        menu: PopupMenu,
        cx: &mut App,
    ) -> PopupMenu {
        let _ = owner.update(cx, |this, _| this.press_for_menu(key, None));
        let lines = owner.read_with(cx, |this, _| {
            let all = this.folder_menu_lines(key).into_iter();
            let is_new = |line: &Line| {
                use Choice::*;
                let choice = line.as_ref().map(|(choice, _)| *choice);
                !matches!(choice, Some(Terminal | Copy | Refresh))
            };
            let mut lines: Vec<_> = all.filter(is_new).collect();
            while lines.pop_if(|line| line.is_none()).is_some() {}
            lines
        });
        menu_of(owner, key, menu, lines.unwrap_or_default(), cx)
    }

    pub(super) fn choose_in_folder(
        &mut self,
        key: &PaneKey,
        choice: Choice,
        about: &Subject,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((screen, source)) = self.folder_owner(key) else {
            return;
        };
        // The list can have changed under the open menu.
        if self.menu_subject(key).as_ref() != Some(about) {
            self.status = "This is no longer in the folder".into();
            return cx.notify();
        }
        self.use_pane(key, window, cx);
        let Some(folder) = self.viewers.get(key).and_then(|it| it.folder.as_deref()) else {
            return;
        };
        let here = folder.directory.clone();
        let on = match folder.menu_on {
            true => folder.marked(),
            false => Vec::new(),
        };
        let index = on.first().map(|(index, _)| *index);
        let name = on.first().map(|(_, entry)| entry.name.clone());
        let paths: Vec<String> = on
            .iter()
            .filter_map(|(_, entry)| row_target(&here, &entry.name)?.path())
            .collect();
        let path = paths.first().cloned().unwrap_or_else(|| here.clone());
        match choice {
            Choice::Open => {
                if let Some(index) = index {
                    self.folder_row(key, index, true, window, cx);
                }
            }
            Choice::ShowChanges => {
                if let Some(index) = index {
                    self.folder_row(key, index, true, window, cx);
                    if let Some(entry) = self.viewers.get_mut(key) {
                        entry.show_changes = true;
                    }
                    cx.notify();
                }
            }
            Choice::OpenInTab => self.open_folder_file(key, path, FileTab::Beside, cx),
            Choice::ShowInFolder => self.show_entry(key, &path, cx),
            Choice::Terminal => self.send_captured(
                source,
                Command::TabInFolder {
                    screen,
                    pane: key.pane_id().to_owned(),
                    directory: path,
                },
                cx,
            ),
            Choice::Rename => {
                if let Some(name) = name {
                    self.name_entry(key, Purpose::Rename(name), window, cx);
                }
            }
            Choice::NewFile => self.name_entry(key, Purpose::File, window, cx),
            Choice::NewFolder => self.name_entry(key, Purpose::Folder, window, cx),
            Choice::Copy => {
                let text = match paths.is_empty() {
                    true => here,
                    false => paths.join("\n"),
                };
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            }
            Choice::Download => self.download_entries(key, cx),
            Choice::UploadFiles => self.choose_uploads(key, path, false, cx),
            Choice::UploadFolder => self.choose_uploads(key, path, true, cx),
            Choice::Refresh => self.folder_action(key, Action::Refresh, window, cx),
        }
    }

    /// Show the folder of an entry, with that chosen.
    pub(super) fn show_entry(&mut self, key: &PaneKey, path: &str, cx: &mut Context<Self>) {
        let Some((directory, name)) = splitty_client_core::document::entries::split(path)
            .filter(|_| self.folder_owner(key).is_some())
        else {
            return;
        };
        let Some(folder) = self.viewers.get_mut(key).and_then(|it| it.folder.as_mut()) else {
            return;
        };
        folder.only_changed = false;
        folder.navigate(directory.to_owned());
        folder.awaited = vec![name.to_owned()];
        self.sync_viewers(cx);
        cx.notify();
    }
}

fn menu_of(
    owner: &WeakEntity<Workspace>,
    key: &PaneKey,
    menu: PopupMenu,
    lines: Vec<Line>,
    cx: &App,
) -> PopupMenu {
    let about = owner.read_with(cx, |this, _| this.menu_subject(key));
    let Some(about) = about.ok().flatten().map(Rc::new) else {
        return menu;
    };
    lines.into_iter().fold(menu, |menu, line| {
        let Some((choice, label)) = line else {
            return menu.separator();
        };
        let (owner, key, about) = (owner.clone(), key.clone(), about.clone());
        let shown = label.clone();
        let item = PopupMenuItem::element(move |_, cx| {
            let hint = shortcut(choice).map(|key| {
                let muted = cx.theme().muted_foreground;
                div().text_color(muted).text_xs().child(key)
            });
            div()
                .debug_selector(move || format!("folder-menu-{choice:?}"))
                .flex()
                .flex_1()
                .items_center()
                .justify_between()
                .gap_4()
                .child(shown.clone())
                .children(hint)
        })
        .accessibility_label(label);
        menu.item(item.on_click(move |_, window, cx| {
            let _ = owner.update(cx, |this, cx| {
                this.choose_in_folder(&key, choice, &about, window, cx)
            });
        }))
    })
}

#[cfg(test)]
mod tests {
    use super::{lines, Choice, Entry, ItemKind, Offers, On};

    const ALL: Offers = Offers {
        writes: true,
        arranges: true,
        downloads: true,
        downloads_folders: true,
        uploads: true,
    };

    fn entry(name: &str, kind: ItemKind) -> Entry {
        Entry {
            name: name.into(),
            kind,
            size: 0,
            link: false,
        }
    }

    fn shown(entries: &[&Entry], offers: Offers) -> Vec<Option<Choice>> {
        let on = On {
            entries,
            is_changed_list: false,
            has_changes: false,
            is_deleted: false,
        };
        let lines = lines(&on, offers).into_iter();
        lines.map(|line| line.map(|(choice, _)| choice)).collect()
    }

    #[test]
    fn a_menu_offers_what_the_entry_and_its_machine_can_do() {
        use Choice::*;
        let (file, folder) = (entry("a", ItemKind::File), entry("b", ItemKind::Folder));
        let other = entry("c", ItemKind::Other);
        let all = shown(&[&file], ALL);
        let expected = [
            Some(Open),
            Some(OpenInTab),
            None,
            Some(Rename),
            Some(Download),
            None,
        ];
        assert_eq!(all, [&expected[..], &[Some(Copy)]].concat());
        let all = shown(&[&folder], ALL);
        assert!(all.contains(&Some(Terminal)) && all.contains(&Some(UploadFiles)));
        assert!(!all.contains(&Some(OpenInTab)));
        assert_eq!(shown(&[&other], ALL), [Some(Rename), None, Some(Copy)]);
        assert_eq!(shown(&[&file, &folder], ALL), [Some(Download), Some(Copy)]);
        let files_alone = Offers {
            downloads_folders: false,
            ..ALL
        };
        assert!(shown(&[&file], files_alone).contains(&Some(Download)));
        assert!(!shown(&[&folder], files_alone).contains(&Some(Download)));
        assert!(!shown(&[&file, &folder], files_alone).contains(&Some(Download)));
        // An older service gets no request that it does not know, and no line
        // stands at an end or beside another.
        for entries in [&[][..], &[&file], &[&folder], &[&file, &folder]] {
            let all = shown(entries, Offers::default());
            let not_offered = [
                NewFile,
                NewFolder,
                Rename,
                Download,
                UploadFiles,
                UploadFolder,
            ];
            assert!(!all
                .iter()
                .flatten()
                .any(|choice| not_offered.contains(choice)));
            assert!(all.first().is_some_and(Option::is_some));
            assert!(all.last().is_some_and(Option::is_some));
            assert!(!all.windows(2).any(|two| two == [None, None]));
        }
    }

    #[test]
    fn a_deleted_file_of_the_changed_list_can_only_be_looked_at() {
        use Choice::*;
        let file = entry("src/a.rs", ItemKind::File);
        let choices = |is_deleted| {
            let on = On {
                entries: &[&file],
                is_changed_list: true,
                has_changes: true,
                is_deleted,
            };
            let lines = lines(&on, ALL).into_iter().flatten();
            lines.map(|(choice, _)| choice).collect::<Vec<_>>()
        };
        assert_eq!(choices(true), [Open, ShowChanges, Copy]);
        let there = [Open, OpenInTab, ShowChanges, ShowInFolder, Download, Copy];
        assert_eq!(choices(false), there);
    }
}
