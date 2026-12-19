//! A checkpoint spans multiple bounded worker updates. Keep the shown
//! terminal live until the replacement is complete, including its parser.
use super::*;

pub(super) struct Staged {
    engine: Engine,
    size: Size,
    pixel_cell: (u32, u32),
    initial: bool,
}

impl Terminal {
    fn stage(&mut self, size: Size, initial: bool) -> Result<Box<Staged>> {
        let pixel_cell = self.metrics.pixel_cell(self.display_scale);
        let engine = match Engine::new(size.cols, size.rows).and_then(|mut engine| {
            engine.apply_colors(self.colors)?;
            engine.resize(size.cols, size.rows, pixel_cell.0, pixel_cell.1)?;
            Ok(engine)
        }) {
            Ok(engine) => engine,
            // A fresh attachment already has an empty emulator. Borrow it
            // for the initial replay if we cannot allocate a second one.
            Err(error) if initial => {
                self.resize_before_layout(size);
                self.engine.take().ok_or(error)?
            }
            Err(error) => return Err(error),
        };
        Ok(Box::new(Staged {
            engine,
            size,
            pixel_cell,
            initial,
        }))
    }

    pub(crate) fn begin_snapshot(&mut self, cols: u16, rows: u16, initial: bool) {
        self.snapshot = match self.stage(Size { cols, rows }, initial) {
            Ok(stage) => Some(stage),
            Err(error) => {
                self.status = format!("Terminal snapshot: {error:#}");
                None
            }
        };
    }

    pub(crate) fn snapshot_chunk(&mut self, bytes: &[u8]) {
        // A stale transfer or failed reconstruction must never feed
        // checkpoint bytes into the already running terminal.
        if let Some(stage) = self.snapshot.as_mut() {
            self.bytes += bytes.len();
            if let Err(error) = stage.engine.feed(bytes, true) {
                self.status = format!("Terminal snapshot: {error:#}");
                // Engine::feed writes the full slice before reporting a
                // render/effects error. Keep the only available initial
                // content, but prefer an existing live emulator.
                if !stage.initial {
                    self.snapshot = None;
                }
            }
        }
    }

    pub(crate) fn finish_snapshot(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mut stage) = self.snapshot.take() else {
            return;
        };
        // Recheck at commit: the user may have started interacting
        // while the snapshot was in flight. The old emulator has all
        // live output through the exact same stream boundary.
        if !stage.initial
            && (self.pointer.any_application_pressed()
                || self.pointer.any_local_pressed()
                || self.scrollbar_grab.is_some()
                || self.search.as_ref().is_some_and(|search| search.open)
                || self.scrollback().is_some_and(|scroll| scroll.behind() > 0)
                || self.has_selection())
        {
            return;
        }
        if let Err(error) = stage.engine.apply_colors(self.colors) {
            self.status = format!("Terminal snapshot colors: {error:#}");
            if !stage.initial {
                return;
            }
        }
        stage.engine.set_clipboard_writes(self.clipboard_writes);
        self.engine = Some(stage.engine);
        self.size = stage.size;
        self.pty.get_or_insert(PtyGrid {
            cols: stage.size.cols,
            rows: stage.size.rows,
            takeover: false,
        });
        // An unnecessary resize would terminate a restored
        // synchronized update before the next live bytes arrived.
        self.resized_pixel_cell = Some(stage.pixel_cell);
        self.grid_shift = 0;
        self.links.output_changed();
        self.invalidate_presentation();
        for (_, (_, texture)) in self.image_cache.drain() {
            let _ = window.drop_image(texture);
        }
        self.held_frame_release = None;
        self.watch_held_frame(cx);
        self.search_reset(cx);
        self.redraw(cx);
    }
}
