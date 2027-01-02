//! A file at a time, with the same source coordinates in both presentations.
//! The source view still owns Find and character selection.
use super::*;
use splitty_client_core::workspace::diff::{File as PatchFile, Numbers, Patch, Side};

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

pub(super) struct View {
    pub(super) patch: Arc<Patch>,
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
        let patch = if text.is_empty() {
            Patch::default()
        } else {
            Patch::parse(text)?
        };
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
        for (index, line) in text.lines().enumerate() {
            if let Some(at) = patch.file_at(index) {
                let width = line.chars().map(|ch| if ch == '\t' { 4 } else { 1 }).sum();
                columns[at] = columns[at].max(width);
            }
        }
        Some(Self {
            columns,
            file,
            split,
            visible: Arc::new(visible),
            side: Side::New,
            listing: patch.files.len() > 1 && previous.is_none_or(|p| p.listing),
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

    /// Leaves out the headers that name the file, where it is known anyway.
    pub(super) fn leave_out_names(&mut self, text: &str) {
        const NAMES: [&str; 4] = ["diff --git ", "index ", "--- ", "+++ "];
        self.left_out = text
            .lines()
            .take_while(|line| !line.starts_with("@@"))
            .enumerate()
            .filter(|(_, line)| NAMES.iter().any(|name| line.starts_with(name)))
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
        let Some(file) = view.patch.files.get(view.file) else {
            return div()
                .p_4()
                .text_color(cx.theme().muted_foreground)
                .child("No changes to show")
                .into_any_element();
        };
        let count = view.patch.files.len();
        let files = key.clone();
        let mode = key.clone();
        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .px_2()
            .py_1()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                Button::new(SharedString::from(format!("diff-files-{key}")))
                    .xsmall()
                    .ghost()
                    .label(if count == 1 {
                        "1 file".into()
                    } else {
                        format!("{count} files")
                    })
                    .disabled(count < 2)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(view) =
                            this.viewers.get_mut(&files).and_then(|e| e.diff.as_mut())
                        {
                            view.listing = !view.listing;
                            cx.notify();
                        }
                    })),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(file.name().to_owned()),
            )
            .child(
                div()
                    .text_color(cx.theme().success)
                    .child(format!("+{}", file.added)),
            )
            .child(
                div()
                    .text_color(cx.theme().danger)
                    .child(format!("−{}", file.removed)),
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
                        if let Some(entry) = this.viewers.get_mut(&mode) {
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
            );
        let mut stack = div()
            .size_full()
            .flex()
            .flex_col()
            .min_w_0()
            .min_h_0()
            .text_size(chrome_rems(SOURCE_TEXT))
            .text_color(cx.theme().foreground)
            .when(!changes, |stack| stack.child(header));
        if view.listing {
            let owner = cx.entity().downgrade();
            let pane = key.clone();
            let patch = view.patch.clone();
            let active = view.file;
            let list = uniform_list(
                SharedString::from(format!("diff-paths-{key}")),
                count,
                move |range, _, cx| {
                    let Some(owner) = owner.upgrade() else {
                        return vec![];
                    };
                    owner.update(cx, |_, cx| {
                        range
                            .map(|at| {
                                let f = &patch.files[at];
                                let key = pane.clone();
                                let name = if f.old != f.new
                                    && f.old != "/dev/null"
                                    && f.new != "/dev/null"
                                {
                                    format!("{} → {}", f.old, f.new)
                                } else {
                                    f.name().to_owned()
                                };
                                div()
                                    .h(chrome_rems(24.))
                                    .flex()
                                    .items_center()
                                    .px_2()
                                    .gap_2()
                                    .when(active == at, |row| {
                                        row.bg(cx.theme().primary.opacity(0.13))
                                    })
                                    .child(
                                        div().flex_1().min_w_0().overflow_hidden().child(
                                            Button::new(SharedString::from(format!(
                                                "file-{key}-{}",
                                                f.first
                                            )))
                                            .xsmall()
                                            .ghost()
                                            .label(name.clone())
                                            .tooltip(name)
                                            .debug_selector(move || format!("diff-file-{at}"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if let Some(entry) = this.viewers.get_mut(&key) {
                                                    if let Some(view) = entry.diff.as_mut() {
                                                        view.select(at);
                                                        entry.lines = None;
                                                        cx.notify();
                                                    }
                                                }
                                            })),
                                        ),
                                    )
                                    .child(
                                        div()
                                            .text_color(cx.theme().success)
                                            .child(format!("+{}", f.added)),
                                    )
                                    .child(
                                        div()
                                            .text_color(cx.theme().danger)
                                            .child(format!("−{}", f.removed)),
                                    )
                            })
                            .collect::<Vec<_>>()
                    })
                },
            )
            .h(chrome_rems(24. * count.min(5) as f32))
            .w_full();
            stack = stack.child(list);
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
        stack
            .child(div().flex_1().min_h_0().child(autoscroll::surface(
                SharedString::from(format!("diff-scroll-{key}")),
                &view.scroll,
                list,
            )))
            .into_any_element()
    }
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
