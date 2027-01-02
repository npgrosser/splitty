//! Dragging entries of an explorer, and dropping entries or files of the
//! system onto it. A folder that the pointer rests on opens.
use super::moves::name_of;
use super::*;
use splitty_client_core::capability;
use splitty_client_core::document::entries::split;
use splitty_client_core::native_workspace::quote_path;
use std::cell::OnceCell;

/// So long the pointer rests on a folder until that opens.
const OPENS: Duration = Duration::from_millis(700);

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Dragged {
    pub(super) path: String,
    pub(super) is_folder: bool,
    pub(super) size: u64,
}

impl Dragged {
    fn holds(&self, directory: &str) -> bool {
        let below = directory.strip_prefix(&self.path);
        self.is_folder && below.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    }
}

/// Entries of an explorer on their way.
pub(crate) struct EntryDrag {
    key: PaneKey,
    /// The row that is dragged. With it go all others that are chosen.
    name: String,
    entries: OnceCell<Vec<Dragged>>,
}

impl EntryDrag {
    /// The explorer that they come from.
    pub(super) fn key(&self) -> &PaneKey {
        &self.key
    }

    pub(super) fn entries(&self) -> &[Dragged] {
        self.entries.get().map_or(&[], Vec::as_slice)
    }

    /// Those that a move into `directory` would move.
    fn moving(&self, directory: &str) -> Vec<String> {
        let entries = self.entries().iter();
        let moves = entries.filter(|entry| {
            let is_there = split(&entry.path).is_none_or(|(folder, _)| folder == directory);
            !is_there && !entry.holds(directory)
        });
        moves.map(|entry| entry.path.clone()).collect()
    }

    /// Whether one of the entries is this folder, or has it somewhere below.
    fn holds(&self, directory: &str) -> bool {
        self.entries().iter().any(|entry| entry.holds(directory))
    }
}

/// The folder that the pointer is on during a drag.
#[derive(Default)]
pub(super) struct Hover {
    now: Option<Over>,
    /// The last one. The explorer itself hears of a move before the folders in
    /// it, and the one that the pointer is still on takes its place again.
    last: Option<Over>,
}

struct Over {
    directory: String,
    /// What a drop does there.
    says: Option<String>,
    /// It opens after a while. Gone with the pointer.
    _opens: Option<Task<()>>,
}

/// What follows the pointer.
struct Preview {
    icon: IconName,
    says: String,
    offset: Point<Pixels>,
}

impl Render for Preview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        div()
            .pl(self.offset.x + px(12.))
            .pt(self.offset.y + px(8.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .rounded(theme.radius)
                    .bg(theme.popover)
                    .border_1()
                    .border_color(theme.border)
                    .text_size(chrome_rems(12.))
                    .text_color(theme.popover_foreground)
                    .child(Icon::new(self.icon).size(chrome_rems(14.)))
                    .child(self.says.clone()),
            )
    }
}

impl Folder {
    /// The entry with this name, and with it all that are chosen if it is one
    /// of them. What only the last commit has is nowhere.
    pub(super) fn dragged(&self, name: &str) -> Vec<Dragged> {
        let marked = self.marked();
        let with_others = marked.iter().any(|(_, entry)| entry.name == name);
        let rows = self.rows().into_iter();
        let rows: Vec<_> = match with_others {
            true => marked,
            false => rows.filter(|(_, entry)| entry.name == name).collect(),
        };
        rows.into_iter()
            .filter(|(index, _)| !self.is_deleted(*index))
            .filter_map(|(_, entry)| {
                Some(Dragged {
                    path: row_target(&self.directory, &entry.name)?.path()?,
                    is_folder: entry.kind == ItemKind::Folder,
                    size: entry.size,
                })
            })
            .collect()
    }
}

/// What a drop target does with entries and with files of the system.
#[derive(Clone, Copy)]
struct Takes {
    entries: bool,
    files: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Target {
    /// The explorer itself, which takes what no folder in it does.
    Whole,
    /// A folder in the list.
    Row,
    /// The button that leads to the parent folder.
    Up,
}

impl Workspace {
    fn takes(&self, key: &PaneKey) -> Takes {
        let connected = self.folder_owner(key).is_some();
        Takes {
            entries: connected && self.can(key, capability::VIEWER_FILES),
            files: connected && self.can_upload(key),
        }
    }

    /// Let a row be dragged.
    pub(super) fn drag_row(
        &self,
        row: Stateful<Div>,
        key: &PaneKey,
        name: &str,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let (weak, owner) = (cx.weak_entity(), cx.weak_entity());
        let drag = EntryDrag {
            key: key.clone(),
            name: name.to_owned(),
            entries: OnceCell::new(),
        };
        row.on_drag(drag, move |drag, offset, _, cx| {
            let entries = weak.update(cx, |this, _| {
                let folder = this.viewers.get_mut(&drag.key)?.folder.as_mut()?;
                folder.hover = Default::default();
                Some(folder.dragged(&drag.name))
            });
            let entries = entries.ok().flatten().unwrap_or_default();
            let entries = drag.entries.get_or_init(|| entries);
            let icon = match entries.as_slice() {
                [one] if one.is_folder => IconName::Folder,
                [_] => IconName::FileText,
                _ => IconName::Files,
            };
            let says = super::moves::count(entries.iter().map(|it| it.path.as_str()), "items");
            cx.new(|_| Preview { icon, says, offset })
        })
        .external_drag_payload(move |drag: &EntryDrag, window, cx| {
            let taken = owner.update(cx, |this, cx| this.leaves_window(drag, window, cx));
            taken.ok().flatten()
        })
    }

    /// Let `element` take entries and files for `directory`.
    pub(super) fn drop_target<E: InteractiveElement>(
        &self,
        element: E,
        key: &PaneKey,
        directory: &str,
        target: Target,
        cx: &mut Context<Self>,
    ) -> E {
        let takes = self.takes(key);
        if !takes.entries && !takes.files {
            return element;
        }
        let is_whole = target == Target::Whole;
        let accent = rgb(self.appearance.accent);
        let lit = move |style: StyleRefinement| match is_whole {
            true => style,
            false => style.bg(Rgba { a: 0.24, ..accent }),
        };
        let machines: HashSet<SourceId> = self
            .viewers
            .keys()
            .map(PaneKey::source_id)
            .filter(|source| self.is_same_machine(*source, key.source_id()))
            .collect();
        let is_near =
            move |drag: &EntryDrag| takes.entries && machines.contains(&drag.key.source_id());
        let fits = {
            let (is_near, directory) = (is_near.clone(), directory.to_owned());
            move |drag: &EntryDrag| is_near(drag) && !drag.moving(&directory).is_empty()
        };
        let (can_drop, is_lit) = (fits.clone(), fits.clone());
        let (pane, folder) = (key.clone(), directory.to_owned());
        let of_entries = {
            let (pane, folder) = (pane.clone(), folder.clone());
            cx.listener(move |this, event: &DragMoveEvent<EntryDrag>, _, cx| {
                let at = event.event.position;
                let drag = event.drag(cx);
                let over = event.bounds.contains(&at).then(|| {
                    let says = fits(drag).then(|| format!("Move to {}", name_of(&folder)));
                    // A folder opens also where it takes nothing: the way to
                    // another one can lead through it. It does not go into itself.
                    (says, !drag.holds(&folder))
                });
                this.drag_over_folder(&pane, &folder, target, at, over, cx);
            })
        };
        let of_files = {
            let (pane, folder) = (pane.clone(), folder.clone());
            cx.listener(move |this, event: &DragMoveEvent<ExternalPaths>, _, cx| {
                let at = event.event.position;
                let over = event.bounds.contains(&at).then(|| {
                    let says = takes
                        .files
                        .then(|| format!("Upload to {}", name_of(&folder)));
                    (says, takes.files)
                });
                this.drag_over_folder(&pane, &folder, target, at, over, cx);
            })
        };
        let drop_pane = pane.clone();
        element
            .can_drop(move |drag, _, _| match drag.downcast_ref::<EntryDrag>() {
                // What a folder does not take is not for the explorer either.
                Some(drag) if !is_whole => is_near(drag),
                Some(drag) => can_drop(drag),
                None => takes.files && drag.is::<ExternalPaths>(),
            })
            .drag_over::<EntryDrag>(move |style, drag, _, _| match is_lit(drag) {
                true => lit(style),
                false => style,
            })
            .drag_over::<ExternalPaths>(move |style, _, _, _| lit(style))
            .on_drag_move(of_entries)
            .on_drag_move(of_files)
            .on_drop(cx.listener(move |this, drag: &EntryDrag, _, cx| {
                let Some(into) = this.dropped_into(&drop_pane) else {
                    return;
                };
                let moving = drag.moving(&into);
                if !moving.is_empty() {
                    this.move_entries(&drop_pane, moving, into, cx);
                }
            }))
            .on_drop(cx.listener(move |this, files: &ExternalPaths, _, cx| {
                if let Some(into) = this.dropped_into(&pane) {
                    this.upload_files(&pane, into, files.paths().to_vec(), cx);
                }
            }))
    }

    /// The end of a drag. It goes into the folder that the hint has named: a
    /// list that has changed since can have another one under the pointer.
    fn dropped_into(&mut self, key: &PaneKey) -> Option<String> {
        let folder = self.viewers.get_mut(key)?.folder.as_mut()?;
        let over = std::mem::take(&mut folder.hover).now?;
        over.says.map(|_| over.directory)
    }

    /// The pointer moves during a drag. `over` says what a drop does if it is
    /// on this target, and whether the folder opens.
    fn drag_over_folder(
        &mut self,
        key: &PaneKey,
        directory: &str,
        target: Target,
        at: Point<Pixels>,
        over: Option<(Option<String>, bool)>,
        cx: &mut Context<Self>,
    ) {
        let Some(folder) = self.viewers.get_mut(key).and_then(|it| it.folder.as_mut()) else {
            return;
        };
        if target == Target::Whole {
            let over = over.and_then(|(says, _)| says).map(|says| Over {
                directory: directory.to_owned(),
                says: Some(says),
                _opens: None,
            });
            folder.hover.last = std::mem::replace(&mut folder.hover.now, over);
            return cx.notify();
        }
        // The list cuts its first and last row off.
        let list = folder.scroll.0.borrow().base_handle.bounds();
        let is_cut = target == Target::Row && !list.contains(&at);
        let Some((says, opens)) = over.filter(|_| !is_cut) else {
            return;
        };
        let last = folder.hover.last.take();
        let last = last.filter(|last| last.directory == directory);
        folder.hover.now = Some(last.unwrap_or_else(|| Over {
            directory: directory.to_owned(),
            says,
            _opens: opens.then(|| open_after_rest(key, directory, cx)),
        }));
        cx.notify();
    }

    /// What a drop would do now.
    pub(super) fn render_drop_hint(&self, folder: &Folder, cx: &App) -> Option<AnyElement> {
        let over = folder.hover.now.as_ref()?;
        let says = over.says.clone().filter(|_| cx.has_active_drag())?;
        let is_whole = over.directory == folder.directory;
        let hint = div()
            .debug_selector(|| "folder-drop-hint".into())
            .max_w(relative(0.9))
            .truncate()
            .px_3()
            .py_1()
            .rounded_full()
            .bg(cx.theme().primary)
            .text_color(cx.theme().primary_foreground)
            .text_size(chrome_rems(12.))
            .child(says);
        let area = div()
            .absolute()
            .inset_0()
            .flex()
            .items_end()
            .justify_center()
            .pb(chrome_rems(12.))
            .when(is_whole, |area| {
                area.border_2().border_color(cx.theme().primary)
            });
        Some(area.child(hint).into_any_element())
    }

    /// Entries dropped onto a terminal of their machine: their paths go to its
    /// line, for the user to finish.
    pub(in crate::workspace) fn takes_entry_paths(&self, key: &PaneKey, drag: &EntryDrag) -> bool {
        self.is_same_machine(drag.key.source_id(), key.source_id()) && !drag.entries().is_empty()
    }

    pub(in crate::workspace) fn drop_entry_paths(
        &mut self,
        key: &PaneKey,
        drag: &EntryDrag,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = self
            .panes
            .get(key)
            .filter(|_| self.takes_entry_paths(key, drag))
        else {
            return;
        };
        let paths: Vec<_> = drag
            .entries()
            .iter()
            .map(|it| quote_path(&it.path))
            .collect();
        view.terminal.update(cx, |terminal, cx| {
            terminal.paste_text(&paths.join(" "));
            cx.notify();
        });
        self.use_pane(key, window, cx);
    }
}

/// Open a folder once the pointer has rested on it during a drag.
fn open_after_rest(key: &PaneKey, directory: &str, cx: &mut Context<Workspace>) -> Task<()> {
    let (key, directory) = (key.clone(), directory.to_owned());
    cx.spawn(async move |this, cx| {
        cx.background_executor().timer(OPENS).await;
        let _ = this.update(cx, |this, cx| {
            let folder = this
                .viewers
                .get_mut(&key)
                .and_then(|it| it.folder.as_mut())
                .filter(|folder| {
                    let over = folder.hover.now.as_ref();
                    over.is_some_and(|over| over.directory == directory)
                });
            if let Some(folder) = folder.filter(|_| cx.has_active_drag()) {
                // A drop still goes into this one until the pointer moves.
                folder.hover.last = None;
                folder.navigate(directory);
                this.sync_viewers(cx);
                cx.notify();
            }
        });
    })
}

#[cfg(test)]
mod tests {
    use super::{Dragged, EntryDrag};
    use splitty_client_core::workspace::WindowWorkspace;
    use std::cell::OnceCell;
    use uuid::Uuid;

    #[test]
    fn a_folder_takes_only_what_is_not_there_and_not_itself() {
        let entry = |path: &str, is_folder| Dragged {
            path: path.into(),
            is_folder,
            size: 0,
        };
        let model = WindowWorkspace::new(Uuid::new_v4());
        let drag = EntryDrag {
            key: model.local_source().pane_key("p1"),
            name: String::new(),
            entries: OnceCell::from(vec![
                entry("/w/a", false),
                entry("/w/src", true),
                entry("/w/sub/b", false),
            ]),
        };
        for (directory, expected) in [
            ("/w", vec!["/w/sub/b"]),
            ("/w/docs", vec!["/w/a", "/w/src", "/w/sub/b"]),
            ("/w/src", vec!["/w/a", "/w/sub/b"]),
            ("/w/src/deep", vec!["/w/a", "/w/sub/b"]),
            ("/w/srcs", vec!["/w/a", "/w/src", "/w/sub/b"]),
            ("/", vec!["/w/a", "/w/src", "/w/sub/b"]),
        ] {
            assert_eq!(drag.moving(directory), expected, "{directory}");
        }
        for (directory, expected) in [
            ("/w/src", true),
            ("/w/src/deep", true),
            ("/w/srcs", false),
            ("/w/a", false),
            ("/w", false),
        ] {
            assert_eq!(drag.holds(directory), expected, "{directory}");
        }
    }
}
