//! The colors of the source view for text that is being edited. A line that is
//! typed in is colored at once by itself, and all of the text again once the
//! user pauses, since a line can open a comment for those below it.
use super::super::syntax::{highlight, LineSpans};
use super::*;
use gpui_kit::component::input::{
    FoldRange, HighlightStyleResolver, InputEdit, InputHighlighter, InputHighlighterFactory, Rope,
    RopeExt as _,
};
use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

/// So long nobody has typed when all of it is colored again.
const PAUSES: Duration = Duration::from_millis(250);

struct Colors {
    /// The path of the file, which tells its language.
    name: SharedString,
    ansi: [u32; 16],
    muted: u32,
    text: Rope,
    lines: Rc<RefCell<Vec<LineSpans>>>,
    all: Option<gpui::Task<()>>,
}

pub(super) fn factory(ansi: [u32; 16], muted: u32) -> InputHighlighterFactory {
    Rc::new(move |name| {
        Some(Box::new(Colors {
            name: name.to_owned().into(),
            ansi,
            muted,
            text: Rope::default(),
            lines: Rc::default(),
            all: None,
        }))
    })
}

fn rows(text: &Rope, rows: Range<usize>) -> Vec<SharedString> {
    rows.map(|row| text.slice_line(row).to_string().into())
        .collect()
}

impl InputHighlighter for Colors {
    fn language(&self) -> SharedString {
        self.name.clone()
    }

    fn update(
        &mut self,
        edit: Option<InputEdit>,
        text: &Rope,
        _: bool,
        _: &mut Window,
        cx: &mut Context<EditorState>,
    ) {
        self.text = text.clone();
        let count = text.lines_len();
        if let Some(edit) = edit {
            let first = edit.start_position.row;
            let (old, new) = (edit.old_end_position.row, edit.new_end_position.row);
            let mut lines = self.lines.borrow_mut();
            if old < lines.len() && new < count {
                let changed = rows(text, first..new + 1);
                let colored = highlight(&self.name, &changed);
                let colored = colored.unwrap_or_else(|| vec![Vec::new(); changed.len()]);
                lines.splice(first..old + 1, colored);
            }
        }
        self.lines.borrow_mut().resize(count, Vec::new());
        let (name, lines, text) = (self.name.clone(), self.lines.clone(), text.clone());
        let pause = if edit.is_some() {
            PAUSES
        } else {
            Duration::ZERO
        };
        self.all = Some(cx.spawn(async move |field, cx| {
            cx.background_executor().timer(pause).await;
            let colored = cx
                .background_executor()
                .spawn(async move { highlight(&name, &rows(&text, 0..text.lines_len())) })
                .await;
            let Some(mut colored) = colored else {
                return;
            };
            colored.resize(count, Vec::new());
            *lines.borrow_mut() = colored;
            let _ = field.update(cx, |_, cx| cx.notify());
        }));
    }

    fn styles(
        &self,
        range: &Range<usize>,
        _: &dyn HighlightStyleResolver,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        let mut styles = Vec::new();
        let mut at = range.start;
        let lines = self.lines.borrow();
        let first = self.text.offset_to_point(range.start).row;
        for row in first..self.text.lines_len() {
            let start = self.text.line_start_offset(row);
            if start >= range.end {
                break;
            }
            let end = self.text.line_end_offset(row).min(range.end);
            for (span, token) in lines.get(row).into_iter().flatten() {
                let from = (start + span.start).max(at);
                let to = (start + span.end).min(end);
                // Colors of an older text can end within a letter.
                if from >= to
                    || !self.text.is_char_boundary(from)
                    || !self.text.is_char_boundary(to)
                {
                    continue;
                }
                if at < from {
                    styles.push((at..from, HighlightStyle::default()));
                }
                let color = token.ansi().map_or(self.muted, |index| self.ansi[index]);
                let style = HighlightStyle {
                    color: Some(rgb(color).into()),
                    ..Default::default()
                };
                styles.push((from..to, style));
                at = to;
            }
        }
        if at < range.end {
            styles.push((at..range.end, HighlightStyle::default()));
        }
        styles
    }

    fn fold_ranges(&self, _: &Rope) -> Vec<FoldRange> {
        Vec::new()
    }
}
