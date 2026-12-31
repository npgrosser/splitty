//! Text selection in virtualized source rows. Only the rows on screen have
//! shaped text. Keep the two endpoints in display coordinates and copy from
//! the source, including blank lines and tabs that were expanded for display.
use super::*;
use std::ops::Range;

// Row and UTF-8 byte in the displayed line.
type Position = (usize, usize);

#[derive(Default)]
pub(super) struct Selection {
    anchor: Position,
    end: Position,
    pub(super) dragging: bool,
}

impl Selection {
    fn ordered(&self) -> (Position, Position) {
        (self.anchor.min(self.end), self.anchor.max(self.end))
    }

    fn highlight(&self, row: usize, len: usize) -> Option<Range<usize>> {
        let ((first, start), (last, end)) = self.ordered();
        if !(first..=last).contains(&row) {
            return None;
        }
        let start = if row == first { start } else { 0 };
        let end = if row == last { end.min(len) } else { len };
        (start < end).then_some(start..end)
    }

    fn copy(&self, text: &str) -> Option<String> {
        if self.anchor == self.end {
            return None;
        }
        let (start, end) = self.ordered();
        let offset = |(row, col): Position| {
            let mut base = 0;
            for (index, line) in text.split_inclusive('\n').enumerate() {
                if index == row {
                    let line = line.strip_suffix('\n').unwrap_or(line);
                    let mut display = 0;
                    for (byte, ch) in line.char_indices() {
                        let width = if ch == '\t' { 4 } else { ch.len_utf8() };
                        if col < display + width {
                            return base + byte + usize::from(ch == '\t' && col >= display + 2);
                        }
                        display += width;
                    }
                    return base + line.len();
                }
                base += line.len();
            }
            text.len()
        };
        let range = offset(start)..offset(end);
        (!range.is_empty()).then(|| text[range].to_owned())
    }
}

impl Workspace {
    pub(super) fn source_clipboard(
        &mut self,
        key: &PaneKey,
        all: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let finding = self.find_strip_open(key);
        let Some(entry) = self.viewers.get_mut(key) else {
            return false;
        };
        let shown = match entry.shown {
            _ if entry.shows_changes() && !finding => false,
            Some(Shown::Text(_)) => true,
            Some(Shown::Markdown { .. }) => entry.show_source || finding,
            _ => false,
        };
        if !shown || entry.failure.is_some() || entry.running.is_some() && !entry.covers_running() {
            return false;
        }
        let Some(text) = entry.text.as_deref() else {
            return false;
        };
        if all {
            entry.selection = Selection {
                end: (usize::MAX, 0),
                ..Default::default()
            };
            cx.notify();
        } else if let Some(selected) = entry.selection.copy(text) {
            cx.write_to_clipboard(ClipboardItem::new_string(selected));
        }
        true
    }

    pub(super) fn selectable_line(
        &self,
        key: &PaneKey,
        row: usize,
        line: SharedString,
        highlights: impl IntoIterator<Item = (Range<usize>, HighlightStyle)>,
        cx: &mut Context<Self>,
    ) -> Div {
        let selected = self
            .viewers
            .get(key)
            .and_then(|entry| entry.selection.highlight(row, line.len()));
        let mut styled = StyledText::new(line);
        styled = if let Some(range) = selected {
            let selection = HighlightStyle {
                background_color: Some(cx.theme().selection),
                ..Default::default()
            };
            styled.with_highlights(combine_highlights(highlights, [(range, selection)]))
        } else {
            styled.with_highlights(highlights)
        };
        let layout = styled.layout().clone();
        let index = move |point| (row, layout.index_for_position(point).unwrap_or_else(|i| i));
        let press = index.clone();
        let down = key.clone();
        let drag = key.clone();
        div()
            .flex_none()
            .flex_grow(1.)
            .cursor_text()
            .debug_selector(move || format!("source-text-{row}"))
            .child(styled)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    if let Some(entry) = this.viewers.get_mut(&down) {
                        let pos = press(event.position);
                        entry.selection = Selection {
                            anchor: pos,
                            end: pos,
                            dragging: true,
                        };
                        this.use_pane(&down, window, cx);
                        this.focus.focus(window, cx);
                        cx.notify();
                    }
                }),
            )
            .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                if event.pressed_button == Some(MouseButton::Left) {
                    if let Some(entry) =
                        this.viewers.get_mut(&drag).filter(|e| e.selection.dragging)
                    {
                        let end = index(event.position);
                        if end != entry.selection.end {
                            entry.selection.end = end;
                            cx.notify();
                        }
                    }
                }
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::Selection;
    #[test]
    fn backwards_selection_maps_display_columns_to_source_bytes() {
        let selection = Selection {
            anchor: (2, 6),
            end: (0, 5),
            dragging: false,
        };
        assert_eq!(
            selection.copy("A\té\n\nx\tyz").as_deref(),
            Some("é\n\nx\ty")
        );
        assert_eq!(selection.highlight(0, 7), Some(5..7));
        assert_eq!(selection.highlight(2, 7), Some(0..6));
    }
}
