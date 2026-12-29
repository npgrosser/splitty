//! The active screen as text, wherever the view is scrolled to. A copy that
//! leaves the render state and the selection alone.
use super::*;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Screen {
    /// One entry per row, without trailing blanks.
    pub rows: Vec<String>,
    /// Column and row of the cursor, also of a hidden one.
    pub cursor: (u16, u16),
    pub cursor_visible: bool,
    /// The CLI can show a suggested message in faint text at the cursor.
    pub cursor_faint: bool,
}

impl Engine {
    /// Reads of the same active grid can share the formatter's result. The
    /// cache belongs to this engine, including during snapshot replacement.
    pub(crate) fn active_text(&mut self) -> Result<Rc<Screen>> {
        if let Some(text) = &self.active_text {
            return Ok(text.clone());
        }
        let text = Rc::new(self.screen()?);
        self.active_text = Some(text.clone());
        Ok(text)
    }

    pub fn screen(&mut self) -> Result<Screen> {
        let mut screen = Screen::default();
        // SAFETY: each output exactly matches its terminal data key.
        unsafe {
            for (key, value) in [
                (ffi::DATA_CURSOR_X, &mut screen.cursor.0),
                (ffi::DATA_CURSOR_Y, &mut screen.cursor.1),
            ] {
                check(ffi::ghostty_terminal_get(
                    self.terminal,
                    key,
                    ptr::from_mut(value).cast(),
                ))?;
            }
            check(ffi::ghostty_terminal_get(
                self.terminal,
                ffi::DATA_CURSOR_VISIBLE,
                ptr::from_mut(&mut screen.cursor_visible).cast(),
            ))?;
        }
        let cell = self.active_cell(screen.cursor.0, u32::from(screen.cursor.1))?;
        // SAFETY: the cell belongs to this unchanged terminal. The style
        // is the same fixed-size output type as for a rendered cell.
        unsafe {
            let mut style: ffi::Style = mem::zeroed();
            check(ffi::ghostty_grid_ref_style(&cell, &mut style))?;
            screen.cursor_faint = style.flags & STYLE_FAINT != 0;
        }
        let mut formatter = Owned::new(ffi::ghostty_formatter_free);
        // SAFETY: the references stay valid because nothing changes the
        // terminal before the formatter is freed on return.
        unsafe {
            let selection = ffi::Selection {
                start: self.active_cell(0, 0)?,
                end: self.active_cell(self.cols - 1, u32::from(self.height) - 1)?,
                rectangle: false,
            };
            check(ffi::ghostty_formatter_terminal_new(
                ptr::null(),
                &mut formatter.raw,
                self.terminal,
            ))?;
            check(ffi::ghostty_formatter_set(
                formatter.raw,
                ffi::FORMAT_SELECTION,
                ptr::from_ref(&selection).cast(),
            ))?;
        }
        let bytes = output_buffer(MAX_COPY, |buffer, len, written| {
            // SAFETY: the formatter borrows the unchanged live terminal above.
            unsafe { ffi::ghostty_formatter_format_buf(formatter.raw, buffer, len, written) }
        })?;
        let text = String::from_utf8(bytes).context("Terminal screen is not UTF-8")?;
        screen.rows = text.lines().map(|row| row.trim_end().to_owned()).collect();
        screen.rows.resize(self.height.into(), String::new());
        Ok(screen)
    }

    fn active_cell(&self, x: u16, y: u32) -> Result<ffi::GridRef> {
        let point = ffi::Point {
            tag: 0,
            value: ffi::PointValue {
                coordinate: ffi::Coordinate { x, y },
            },
        };
        // SAFETY: zero is the documented invalid reference. The call fills it.
        unsafe {
            let mut reference: ffi::GridRef = mem::zeroed();
            check(ffi::ghostty_terminal_grid_ref(
                self.terminal,
                point,
                &mut reference,
            ))?;
            Ok(reference)
        }
    }
}
