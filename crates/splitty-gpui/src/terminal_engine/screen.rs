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
}

impl Engine {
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
