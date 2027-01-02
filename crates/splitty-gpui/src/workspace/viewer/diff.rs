//! A file at a time, with the same source coordinates in both presentations.
//! The source view still owns Find and character selection.
use super::notes::NOTES_WIDTH;
use super::*;
use gpui_kit::component::{checkbox::Checkbox, tooltip::Tooltip};
use splitty_client_core::workspace::diff::{File as PatchFile, Heading, Numbers, Patch, Side};
use std::hash::{DefaultHasher, Hash as _, Hasher as _};

/// The changes that the user has ticked off, by their digests.
pub(super) type Seen = HashSet<u64>;

/// From this width of a pane on, the files are beside the patch.
const BESIDE: f32 = 680.;
const FILES_WIDTH: f32 = 250.;
const FILE_ROW: f32 = 24.;
/// So many files show above the patch at once.
const FILES_ABOVE: usize = 5;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Row {
    Full(usize),
    Pair(Option<usize>, Option<usize>),
}

fn rows(file: &PatchFile, split: bool) -> Vec<Row> {
    let mut rows = Vec::new();
    let mut i = 0;
    while i < file.rows.len() {
        let n = file.rows[i];
        if !split || n == Numbers::default() {
            rows.push(Row::Full(i));
            i += 1;
        } else if n.old != 0 && n.new != 0 {
            rows.push(Row::Pair(Some(i), Some(i)));
            i += 1;
        } else {
            // Pair adjacent deletion and insertion runs, leaving gaps on the
            // shorter side. Hunk headers and context are alignment boundaries.
            let start = i;
            while file.rows.get(i).is_some_and(|n| n.old != 0 && n.new == 0) {
                i += 1;
            }
            let middle = i;
            while file.rows.get(i).is_some_and(|n| n.old == 0 && n.new != 0) {
                i += 1;
            }
            for at in 0..(middle - start).max(i - middle) {
                rows.push(Row::Pair(
                    (start + at < middle).then_some(start + at),
                    (middle + at < i).then_some(middle + at),
                ));
            }
        }
    }
    rows
}

/// What the changes of a file are, wherever in it they are and whatever commit
/// they begin with. None for one whose changes are not in the patch.
fn digest(file: &PatchFile, lines: &[&str]) -> Option<u64> {
    let lines = lines.get(file.first..file.first + file.rows.len())?;
    if file.left_out
        || lines
            .first()
            .is_some_and(|line| line.starts_with("Untracked: "))
    {
        return None;
    }
    // Of a picture there is only the ID of its content.
    let has_lines = lines.iter().any(|line| line.starts_with("@@"));
    let mut hash = DefaultHasher::new();
    for line in lines {
        match line {
            line if line.starts_with("@@") => "@@".hash(&mut hash),
            line if has_lines && line.starts_with("index ") => {}
            line => line.hash(&mut hash),
        }
    }
    Some(hash.finish())
}

pub(super) struct View {
    pub(super) patch: Arc<Patch>,
    /// What a comparison says about itself.
    pub(super) heading: Heading,
    digests: Arc<Vec<Option<u64>>>,
    pub(super) side: Side,
    file: usize,
    pub(super) split: bool,
    listing: bool,
    visible: Arc<Vec<Row>>,
    columns: Vec<usize>,
    scroll: UniformListScrollHandle,
    /// Rows of the only file that are not shown.
    left_out: Vec<usize>,
}

impl View {
    pub(super) fn parse(text: &str, previous: Option<&Self>) -> Option<Self> {
        let (heading, is_all) = Heading::read(text);
        let patch = if is_all {
            Patch::default()
        } else {
            Patch::parse(text)?
        };
        let lines: Vec<_> = text.lines().collect();
        let files = patch.files.iter();
        let digests = files.map(|file| digest(file, &lines)).collect();
        let split = previous.is_some_and(|p| p.split);
        let name = previous
            .and_then(|p| p.patch.files.get(p.file))
            .map(PatchFile::name);
        let file = patch
            .files
            .iter()
            .position(|f| Some(f.name()) == name)
            .unwrap_or_default();
        let visible = patch
            .files
            .get(file)
            .map(|f| rows(f, split))
            .unwrap_or_default();
        // Use the same width for both sides, including rows with an empty
        // cell. The list can then scroll long lines horizontally.
        let mut columns = vec![0; patch.files.len()];
        for (index, line) in lines.iter().enumerate() {
            if let Some(at) = patch.file_at(index) {
                let width = line.chars().map(|ch| if ch == '\t' { 4 } else { 1 }).sum();
                columns[at] = columns[at].max(width);
            }
        }
        Some(Self {
            heading,
            digests: Arc::new(digests),
            columns,
            file,
            split,
            visible: Arc::new(visible),
            side: Side::New,
            // A single file has no list that anybody could have closed.
            listing: patch.files.len() > 1
                && previous.is_none_or(|p| p.listing || p.patch.files.len() < 2),
            left_out: Vec::new(),
            patch: Arc::new(patch),
            scroll: previous
                .filter(|p| p.file == file)
                .map(|p| p.scroll.clone())
                .unwrap_or_default(),
        })
    }

    fn select(&mut self, file: usize) {
        self.file = file;
        self.lay_out();
        self.scroll = UniformListScrollHandle::new();
    }

    fn lay_out(&mut self) {
        let Some(file) = self.patch.files.get(self.file) else {
            return;
        };
        let mut rows = rows(file, self.split);
        rows.retain(|row| !matches!(row, Row::Full(at) if self.left_out.contains(at)));
        self.visible = Arc::new(rows);
    }

    /// Leaves out the headers that name the file, where it is known anyway. One
    /// that has become of another kind has two.
    pub(super) fn leave_out_names(&mut self, text: &str) {
        const NAMES: [&str; 4] = ["diff --git ", "index ", "--- ", "+++ "];
        let file = self.patch.files.get(self.file);
        let rows = file.into_iter().flat_map(|file| {
            let lines = text.lines().skip(file.first);
            file.rows.iter().zip(lines).enumerate()
        });
        self.left_out = rows
            .filter(|(_, (numbers, line))| {
                **numbers == Numbers::default() && NAMES.iter().any(|name| line.starts_with(name))
            })
            .map(|(at, _)| at)
            .collect();
        self.lay_out();
    }

    pub(super) fn set_split(&mut self, split: bool) {
        if self.split != split {
            self.split = split;
            self.select(self.file);
        }
    }

    /// The files whose changes are among those that the user has seen.
    pub(super) fn seen<'a>(&'a self, seen: &'a Seen) -> impl Iterator<Item = usize> + 'a {
        let digests = self.digests.iter().enumerate();
        digests.filter_map(|(at, digest)| seen.contains(digest.as_ref()?).then_some(at))
    }

    /// The added and the removed lines.
    pub(super) fn counts(&self) -> (usize, usize) {
        let files = &self.patch.files;
        files.iter().fold((0, 0), |(added, removed), file| {
            (added + file.added, removed + file.removed)
        })
    }

    /// Shows a line of the new version, if it is in the patch.
    pub(super) fn reveal_new(&mut self, line: u32) -> bool {
        let found = self.patch.files.iter().find_map(|file| {
            let row = file.rows.iter().position(|n| n.new == line)?;
            Some(file.first + row)
        });
        if let Some(index) = found.filter(|_| line > 0) {
            self.reveal(index);
            return true;
        }
        false
    }

    /// Shows a line of the patch. Whether the view has it.
    pub(super) fn reveal(&mut self, index: usize) -> bool {
        let Some(file) = self.patch.file_at(index) else {
            return false;
        };
        if self.file != file {
            self.select(file);
        }
        let at = index - self.patch.files[file].first;
        let row = self.visible.iter().position(|r| match *r {
            Row::Full(i) => i == at,
            Row::Pair(a, b) => a == Some(at) || b == Some(at),
        });
        if let Some(row) = row {
            self.scroll.scroll_to_item(row, ScrollStrategy::Center);
        }
        row.is_some()
    }
}

impl Workspace {
    fn choose_diff_line(
        &mut self,
        key: &PaneKey,
        index: usize,
        side: Side,
        extend: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(entry) = self.viewers.get_mut(key) else {
            return;
        };
        let Some(diff) = entry.diff.as_mut() else {
            // The comments are on the file itself. The changes only lead to
            // its lines.
            let line = entry.changes.patch().and_then(|patch| {
                let file = patch.view.patch.files.first()?;
                let numbers = file.rows.get(index.checked_sub(file.first)?)?;
                usize::try_from(numbers.new).ok()?.checked_sub(1)
            });
            let leads = entry.folder.is_none() && entry.has_changed_lines();
            if let Some(line) = line.filter(|_| leads) {
                let open = !entry.notes_open;
                self.viewer_choose_line(key, line, extend, cx);
                if open {
                    self.toggle_viewer_notes(key, window, cx);
                }
            }
            return;
        };
        if let Some((a, b)) = entry.lines {
            let from = u32::try_from(a.min(index) + 1).unwrap_or_default();
            let to = u32::try_from(b.max(index) + 1).unwrap_or_default();
            if side != diff.side || (extend && diff.patch.location(from, to, side).is_none()) {
                entry.lines = None;
            }
        }
        diff.side = side;
        let open = !entry.notes_open;
        self.viewer_choose_line(key, index, extend, cx);
        if open {
            self.toggle_viewer_notes(key, window, cx);
        }
    }

    /// The patch that is the pane's document, or `changes` of its document.
    /// The numbers of the latter lead to the lines of the document.
    pub(super) fn render_diff(
        &self,
        key: &PaneKey,
        entry: &ViewerPane,
        view: &View,
        lines: &Arc<Vec<SharedString>>,
        changes: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if view.patch.files.is_empty() {
            return self.render_unchanged(key, &view.heading, cx);
        }
        let family = crate::terminal::terminal_family(cx);
        let owner = cx.entity().downgrade();
        let pane = key.clone();
        let patch = view.patch.clone();
        let active = view.file;
        let visible = view.visible.clone();
        let lines = lines.clone();
        let selected = entry.lines;
        let side = view.side;
        let marked = self.viewer_marked_lines(key);
        // Changes of an earlier version stay in view until the next ones come,
        // but their numbers are no lines of the document any more.
        let is_current = !changes || entry.has_changed_lines();
        let commented = is_current && (!changes || entry.folder.is_none());
        let width = (if view.split { 2. } else { 1. })
            * (view.columns[active] as f32 * SOURCE_TEXT * 0.63 + 12.)
            + 108.;
        let list = uniform_list(
            SharedString::from(format!("diff-rows-{key}")),
            visible.len(),
            move |range, _, cx| {
                let Some(owner) = owner.upgrade() else {
                    return vec![];
                };
                let file = &patch.files[active];
                owner.update(cx, |_, cx| {
                    let theme = cx.theme();
                    let muted = theme.muted_foreground;
                    let hover = theme.primary.opacity(0.18);
                    let cell = |at: Option<usize>, column: Option<Side>| {
                        let mut cell = div()
                            .h_full()
                            .flex()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .overflow_hidden()
                            .when(column == Some(Side::New), |d| {
                                d.border_l_1().border_color(theme.border)
                            });
                        let Some(at) = at else {
                            return cell;
                        };
                        let n = file.rows[at];
                        let index = file.first + at;
                        let line = lines[index].clone();
                        if n == Numbers::default() {
                            return cell
                                .px_2()
                                .text_color(muted)
                                .bg(theme.muted.opacity(0.55))
                                .child(line);
                        }
                        let color = match (n.old, n.new) {
                            (0, _) => Some(theme.success),
                            (_, 0) => Some(theme.danger),
                            _ => None,
                        };
                        // The line that comments on this row are on, from 1.
                        let number = if changes {
                            n.new
                        } else {
                            u32::try_from(index + 1).unwrap_or_default()
                        };
                        let place = (number as usize).checked_sub(1);
                        let side = if changes { Side::New } else { side };
                        let chosen = selected
                            .zip(place.filter(|_| is_current))
                            .is_some_and(|((a, b), at)| (a..=b).contains(&at))
                            && column.is_none_or(|c| c == side);
                        let mark =
                            is_current && marked.iter().any(|(a, b)| (*a..=*b).contains(&number));
                        let leads = commented && place.is_some();
                        if chosen {
                            cell = cell.bg(theme.primary.opacity(0.24));
                        } else if let Some(color) = color {
                            cell = cell.bg(color.opacity(0.11));
                        }
                        for s in [Side::Old, Side::New] {
                            if column.is_some_and(|c| s != c) {
                                continue;
                            }
                            let value = n.on(s);
                            let key = pane.clone();
                            cell = cell.child(
                                div()
                                    .flex_none()
                                    .w(chrome_rems(54.))
                                    .pr_2()
                                    .text_right()
                                    .text_color(if mark { theme.warning } else { muted })
                                    .when(value > 0, |slot| {
                                        slot.child(
                                            div()
                                                .id(SharedString::from(format!(
                                                    "diff-{key}-{s:?}-{index}"
                                                )))
                                                .debug_selector(move || {
                                                    format!("diff-{s:?}-{index}")
                                                })
                                                .child(value.to_string())
                                                .when(leads, |number| {
                                                    number
                                                        .hover(move |style| style.bg(hover))
                                                        .on_click(cx.listener(
                                                            move |this,
                                                                  event: &ClickEvent,
                                                                  window,
                                                                  cx| {
                                                                this.choose_diff_line(
                                                                    &key,
                                                                    index,
                                                                    s,
                                                                    event.modifiers().shift,
                                                                    window,
                                                                    cx,
                                                                )
                                                            },
                                                        ))
                                                }),
                                        )
                                    }),
                            );
                        }
                        cell.child(
                            div()
                                .text_color(color.unwrap_or(theme.foreground))
                                .child(line),
                        )
                    };
                    range
                        .map(|at| {
                            let row = div()
                                .flex()
                                .w_full()
                                .min_w(chrome_rems(width))
                                .h(chrome_rems(SOURCE_LINE))
                                .whitespace_nowrap()
                                .font_family(family.clone())
                                .text_size(chrome_rems(SOURCE_TEXT));
                            match visible[at] {
                                Row::Full(index) => row.child(cell(Some(index), None)),
                                Row::Pair(a, b) => row
                                    .child(cell(a, Some(Side::Old)))
                                    .child(cell(b, Some(Side::New))),
                            }
                        })
                        .collect::<Vec<_>>()
                })
            },
        )
        .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
        .track_scroll(&view.scroll)
        .size_full();
        let patch = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .when(!changes, |patch| {
                patch.child(self.diff_file_line(key, entry, view, cx))
            })
            .child(div().flex_1().min_h_0().child(autoscroll::surface(
                SharedString::from(format!("diff-scroll-{key}")),
                &view.scroll,
                list,
            )));
        let notes = if entry.notes_open { NOTES_WIDTH } else { 0. };
        let beside = view.listing && self.width_of(key) - notes >= BESIDE;
        let stack = div()
            .size_full()
            .flex()
            .min_w_0()
            .min_h_0()
            .text_size(chrome_rems(SOURCE_TEXT))
            .text_color(cx.theme().foreground)
            .when(!beside, |stack| stack.flex_col());
        let files = (!changes).then(|| self.diff_files(key, entry, view, beside, cx));
        stack.children(files).child(patch).into_any_element()
    }

    /// The width of a pane, whatever the zoom of the window.
    fn width_of(&self, key: &PaneKey) -> f32 {
        let model = self.selected_model();
        let slot = model.and_then(|model| model.slot_for(key.pane_id()));
        let slot = slot.and_then(|slot| self.current_layout_key(slot));
        let bounds = slot.and_then(|slot| self.slot_bounds.get(&slot));
        let scale = self.appearance.zoom.window_scale();
        bounds.map_or(600., |bounds| f32::from(bounds.size.width) / scale)
    }

    /// The file in view: its name, its changes and whether the user has seen
    /// them.
    fn diff_file_line(
        &self,
        key: &PaneKey,
        entry: &ViewerPane,
        view: &View,
        cx: &mut Context<Self>,
    ) -> Div {
        let file = &view.patch.files[view.file];
        let theme = cx.theme();
        let (added, removed) = (theme.success, theme.danger);
        let line = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .px_2()
            .py_1()
            .border_b_1()
            .border_color(theme.border);
        let layout = key.clone();
        line.child(div().flex_1().min_w_0().truncate().child(whole_name(file)))
            .children(line_counts(file.added, file.removed, added, removed))
            .children(
                self.tick(key, entry, view, view.file, cx)
                    .map(|tick| tick.label("Seen")),
            )
            .child(
                Button::new(SharedString::from(format!("diff-layout-{key}")))
                    .xsmall()
                    .ghost()
                    .debug_selector(|| "diff-layout".into())
                    .label(if view.split {
                        "Unified"
                    } else {
                        "Side by side"
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(entry) = this.viewers.get_mut(&layout) {
                            if let Some(view) = entry.diff.as_mut() {
                                view.split = !view.split;
                                view.select(view.file);
                                if let Some((first, _)) = entry.lines {
                                    view.reveal(first);
                                }
                                cx.notify();
                            }
                        }
                    })),
            )
    }

    /// Ticks a file off as seen, or takes that back.
    fn tick(
        &self,
        key: &PaneKey,
        entry: &ViewerPane,
        view: &View,
        file: usize,
        cx: &mut Context<Self>,
    ) -> Option<Checkbox> {
        let digest = view.digests[file]?;
        let key = key.clone();
        Some(
            Checkbox::new(SharedString::from(format!("diff-seen-{key}-{file}")))
                .xsmall()
                .checked(entry.seen.contains(&digest))
                .accessibility_label("Seen")
                .on_click(cx.listener(move |this, seen: &bool, _, cx| {
                    if let Some(entry) = this.viewers.get_mut(&key) {
                        match seen {
                            true => entry.seen.insert(digest),
                            false => entry.seen.remove(&digest),
                        };
                        cx.notify();
                    }
                })),
        )
    }

    /// How much has changed, and the list of the files.
    fn diff_files(
        &self,
        key: &PaneKey,
        entry: &ViewerPane,
        view: &View,
        beside: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let count = view.patch.files.len();
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let (added, removed) = view.counts();
        let amount = match (view.seen(&entry.seen).count(), count) {
            (0, 1) => "1 file".into(),
            (0, _) => format!("{count} files"),
            (seen, _) => format!("{seen} of {count} files seen"),
        };
        let left_out = (view.patch.files.iter()).filter(|file| file.left_out);
        let facts = super::checkout::facts(&view.heading, left_out.count());
        let files = key.clone();
        let summary = div()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap_x_2()
            .px_2()
            .py_1()
            .border_b_1()
            .border_color(theme.border)
            .child(
                Button::new(SharedString::from(format!("diff-files-{key}")))
                    .debug_selector(|| "diff-files".into())
                    .xsmall()
                    .ghost()
                    .label(amount)
                    .disabled(count < 2)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let entry = this.viewers.get_mut(&files);
                        if let Some(view) = entry.and_then(|entry| entry.diff.as_mut()) {
                            view.listing = !view.listing;
                            cx.notify();
                        }
                    })),
            )
            .children(line_counts(added, removed, theme.success, theme.danger))
            .children((!facts.is_empty()).then(|| {
                let last = facts.len() - 1;
                let facts = facts.into_iter().enumerate().map(move |(at, fact)| {
                    let end = if at < last { " ·" } else { "" };
                    div().max_w_full().truncate().child(fact + end)
                });
                div()
                    .debug_selector(|| "diff-facts".into())
                    .flex()
                    .flex_wrap()
                    .max_w_full()
                    .gap_x_1()
                    .text_color(muted)
                    .children(facts)
            }));
        let stack = div().flex().flex_col().flex_none().child(summary);
        if !view.listing {
            return stack;
        }
        let list = self.diff_file_list(key, view, cx);
        match beside {
            true => stack
                .w(chrome_rems(FILES_WIDTH))
                .h_full()
                .border_r_1()
                .border_color(cx.theme().border)
                .child(div().flex_1().min_h_0().child(list.size_full())),
            false => {
                let height = FILE_ROW * count.min(FILES_ABOVE) as f32;
                stack
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(list.h(chrome_rems(height)).w_full())
            }
        }
    }

    fn diff_file_list(&self, key: &PaneKey, view: &View, cx: &mut Context<Self>) -> UniformList {
        let owner = cx.entity().downgrade();
        let pane = key.clone();
        uniform_list(
            SharedString::from(format!("diff-paths-{key}")),
            view.patch.files.len(),
            move |range, _, cx| {
                let Some(owner) = owner.upgrade() else {
                    return vec![];
                };
                owner.update(cx, |this, cx| {
                    let Some(entry) = this.viewers.get(&pane) else {
                        return vec![];
                    };
                    let Some(view) = &entry.diff else {
                        return vec![];
                    };
                    let range = range.start..range.end.min(view.patch.files.len());
                    range
                        .map(|at| this.diff_file_row(&pane, entry, view, at, cx))
                        .collect()
                })
            },
        )
    }

    fn diff_file_row(
        &self,
        key: &PaneKey,
        entry: &ViewerPane,
        view: &View,
        at: usize,
        cx: &mut Context<Self>,
    ) -> Div {
        let file = &view.patch.files[at];
        let is_seen = view.digests[at].is_some_and(|digest| entry.seen.contains(&digest));
        let tick = self.tick(key, entry, view, at, cx);
        let theme = cx.theme();
        let (folder, name) = match file.name().trim_end_matches('/').rsplit_once('/') {
            Some((folder, name)) => (Some(folder.to_owned()), name.to_owned()),
            None => (None, file.name().to_owned()),
        };
        let pane = key.clone();
        div()
            .h(chrome_rems(FILE_ROW))
            .w_full()
            .flex()
            .items_center()
            .px_2()
            .gap_1()
            .when(view.file == at, |row| row.bg(theme.primary.opacity(0.13)))
            .child(
                div()
                    .flex_none()
                    .w(chrome_rems(16.))
                    .debug_selector(move || format!("diff-seen-{at}"))
                    .children(tick),
            )
            .child(
                div()
                    .id(SharedString::from(format!("file-{key}-{}", file.first)))
                    .debug_selector(move || format!("diff-file-{at}"))
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .when(is_seen, |row| row.opacity(0.55))
                    .child(div().flex_initial().min_w_0().truncate().child(name))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(theme.muted_foreground)
                            .children(folder),
                    )
                    .children(line_counts(
                        file.added,
                        file.removed,
                        theme.success,
                        theme.danger,
                    ))
                    .when(file.left_out, |row| {
                        row.child(
                            div()
                                .debug_selector(move || format!("diff-left-out-{at}"))
                                .flex_none()
                                .text_color(theme.warning)
                                .child("not shown"),
                        )
                    })
                    .tooltip({
                        let name = whole_name(file);
                        move |window, cx| Tooltip::new(name.clone()).build(window, cx)
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(entry) = this.viewers.get_mut(&pane) {
                            if let Some(view) = entry.diff.as_mut() {
                                view.select(at);
                                entry.lines = None;
                                cx.notify();
                            }
                        }
                    })),
            )
    }
}

/// The name of a file, and the one that it had before.
fn whole_name(file: &PatchFile) -> String {
    let is_moved = file.old != file.new && file.old != "/dev/null" && file.new != "/dev/null";
    match is_moved {
        true => format!("{} → {}", file.old, file.new),
        false => file.name().to_owned(),
    }
}

/// The numbers of added and removed lines, each if there are any.
pub(in crate::workspace) fn line_counts(
    added: usize,
    removed: usize,
    success: Hsla,
    danger: Hsla,
) -> impl Iterator<Item = Div> {
    [("+", added, success), ("−", removed, danger)]
        .into_iter()
        .filter(|(_, count, _)| *count > 0)
        .map(|(sign, count, color)| {
            div()
                .flex_none()
                .text_color(color)
                .child(format!("{sign}{count}"))
        })
}

#[cfg(test)]
mod tests {
    use super::{rows, Row, View};
    #[cfg(feature = "ui-test-support")]
    use super::{ViewerContent, ViewerUpdate};
    #[test]
    fn only_adjacent_edits_align() {
        let view = View::parse(
            "--- a/a\n+++ b/a\n@@ -1,4 +1,4 @@\n same\n-x\n-y\n+z\n next\n+after",
            None,
        )
        .unwrap();
        assert_eq!(
            &rows(&view.patch.files[0], true)[3..],
            &[
                Row::Pair(Some(3), Some(3)),
                Row::Pair(Some(4), Some(6)),
                Row::Pair(Some(5), None),
                Row::Pair(Some(7), Some(7)),
                Row::Pair(None, Some(8))
            ]
        );
    }

    /// Of a link that has become a file both are in view, and no name.
    #[test]
    fn the_changes_of_a_single_file_are_shown_without_its_names() {
        let text = "* Unmerged path x\n\
             diff --git a/x b/x\ndeleted file mode 120000\nindex 1..0\n--- a/x\n\
             +++ /dev/null\n@@ -1 +0,0 @@\n-index \n\\ No newline at end of file\n\
             diff --git a/x b/x\nnew file mode 100644\nindex 0..2\n--- /dev/null\n\
             +++ b/x\n@@ -0,0 +1 @@\n+one\n";
        let mut view = View::parse(text, None).unwrap();
        view.leave_out_names(text);
        let lines: Vec<_> = text.lines().skip(view.patch.files[0].first).collect();
        let shown: Vec<_> = (view.visible.iter())
            .map(|row| match row {
                Row::Full(at) => lines[*at],
                Row::Pair(..) => panic!("{row:?}"),
            })
            .collect();
        assert_eq!(
            shown,
            [
                "deleted file mode 120000",
                "@@ -1 +0,0 @@",
                "-index ",
                "\\ No newline at end of file",
                "new file mode 100644",
                "@@ -0,0 +1 @@",
                "+one"
            ]
        );
    }

    /// viewer-panes, Ticking Off Files: what has no lines in the patch.
    #[test]
    fn a_picture_is_known_by_its_content_and_a_mere_name_by_nothing() {
        let digests = |patch: &str| View::parse(patch, None).unwrap().digests.to_vec();
        let picture = |id: u32| {
            digests(&format!(
                "diff --git a/p.png b/p.png\nindex 1..{id} 100644\n\
                 Binary files a/p.png and b/p.png differ\n"
            ))
        };
        assert!(picture(2)[0].is_some());
        assert_eq!(picture(2), picture(2));
        assert_ne!(picture(2), picture(3));
        let names = "Untracked: new\nUntracked: large\nNot shown: this file cannot be read\n";
        assert_eq!(digests(names), [None, None]);
    }

    #[cfg(feature = "ui-test-support")]
    #[test]
    fn patch_files_open_with_two_views_and_side_aware_comments() {
        use crate::workspace::{
            chrome::view_tests::{click, with_view},
            command_tests::{model, no_floats, setup, side_by_side},
        };
        for path in ["/w/review.patch", "/w/review.DIFF"] {
            with_view(|window, view| {
                let mut model = model(side_by_side(), no_floats(), &["p0", "p1"], "p0");
                let source = model.local_source().source_token();
                model.ui_test_reviews(source.source_id());
                let event = serde_json::json!({"type":"mux.screen_snapshot","screen":{
                    "id":"work","revision":3,"root":side_by_side(),"floating":no_floats(),
                    "panes":{"p0":{"id":"p0","sessionId":"s0"},
                    "p1":{"id":"p1","role":"viewer","viewer":{"source":{"kind":"file","path":path},"originPaneId":"p0","revision":1}}},
                    "sessions":{"s0":{"id":"s0","status":"running"}}
                }});
                model
                    .source_mut(source.source_id())
                    .unwrap()
                    .apply_snapshot(source.connection_id(), &event)
                    .unwrap();
                let _commands = setup(window, &view, model);
                window.update(|_,cx|view.update(cx,|v,cx| {
                    v.sync_viewers(cx);
                    v.viewer_update(ViewerUpdate {source,pane:"p1".into(),picture:0,content:ViewerContent::Document {
                        version:"1".into(),bytes:b"--- a/x\n+++ b/x\n@@ -1 +1 @@\n-a\n+b\n--- a/y\n+++ b/y\n@@ -14 +9 @@\n-old\n+new\n".to_vec().into()
                    }},cx);
                }));
                for _ in 0..3 {
                    window.update(|w, cx| w.draw(cx).clear(cx));
                    window.run_until_parked();
                }
                click(window, "diff-file-1");
                click(window, "diff-layout");
                click(window, "diff-Old-8");
                window.update(|_, cx| {
                    let v = view.read(cx);
                    let key = v.selected_model().unwrap().pane_key("p1");
                    let entry = &v.viewers[&key];
                    assert!(entry.diff.as_ref().unwrap().split && entry.notes_open);
                    let target = v.viewer_selection(&key, cx).expect("selection");
                    assert_eq!(target.diff.unwrap().label(0), "y:14 (old)");
                });
            });
        }
    }
}
