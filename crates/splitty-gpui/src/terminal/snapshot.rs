//! A checkpoint spans multiple bounded worker updates. Keep the shown
//! terminal live until the replacement is complete, including its parser.
use super::*;

pub(super) struct Staged {
    engine: Engine,
    size: Size,
    pixel_cell: (u32, u32),
    initial: bool,
    /// The shown terminal lacks output that this one has.
    skipped: bool,
}

impl Terminal {
    fn stage(&mut self, size: Size, initial: bool, skipped: bool) -> Result<Box<Staged>> {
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
            skipped,
        }))
    }

    /// Whether `current` has everything that the program has drawn. The shown
    /// terminal follows live output unless it had to leave some out, or has
    /// just been attached.
    pub(crate) fn has_all_output(&self) -> bool {
        let stage = self.snapshot.as_ref();
        let lacks = stage.is_some_and(|stage| stage.skipped || stage.initial);
        self.current().is_some() && !lacks && !self.is_away()
    }

    /// Even a complete stream can end halfway through a synchronized
    /// update. Only a finished frame can decide who gets a key.
    pub(crate) fn up_to_date(&self) -> bool {
        self.has_all_output() && self.current().and_then(Engine::pending_update).is_none()
    }

    pub(crate) fn begin_snapshot(&mut self, cols: u16, rows: u16, initial: bool, skipped: bool) {
        // One that still waits to be shown leaves its reason behind. The first
        // one of another connection replaces the last picture.
        let rejoins = self.is_away();
        let initial = initial && !rejoins;
        let skipped = skipped || rejoins || self.replacement.is_some();
        // The end of a command can be in what was left out.
        self.follower.take_if(|_| skipped);
        self.snapshot = match self.stage(Size { cols, rows }, initial, skipped) {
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
        if let Some(stage) = self.snapshot.take() {
            self.is_cleared = false;
            self.link = connection::Link::Live;
            self.replacement = Some(stage);
            self.settle_replacement(window, cx);
            // Whoever reads `current` learns it, shown or not.
            cx.notify();
        }
    }

    /// The terminal as its program knows it. A replacement that waits is ahead
    /// of the shown one, which lacks output.
    pub(super) fn current(&self) -> Option<&Engine> {
        let waiting = self.replacement.as_ref().map(|stage| &stage.engine);
        waiting.or(self.engine.as_ref())
    }

    pub(super) fn current_mut(&mut self) -> Option<&mut Engine> {
        let waiting = self.replacement.as_mut().map(|stage| &mut stage.engine);
        waiting.or(self.engine.as_mut())
    }

    /// A replacement that waits follows the live output, and answers it in
    /// place of the shown terminal. `false` without one.
    pub(super) fn feed_replacement(
        &mut self,
        bytes: &[u8],
        replay: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(stage) = self.replacement.as_mut() else {
            return false;
        };
        stage.engine.set_clipboard_writes(self.clipboard_writes);
        let result = stage.engine.feed(bytes, replay);
        let copied = stage.engine.take_clipboard_write();
        self.apply_effects(result, copied, cx);
        true
    }

    pub(super) fn resize_replacement(&mut self, size: Size, pixel_cell: (u32, u32)) {
        if let Some(stage) = self.replacement.as_mut() {
            let (width, height) = pixel_cell;
            match stage.engine.resize(size.cols, size.rows, width, height) {
                Ok(_) => (stage.size, stage.pixel_cell) = (size, pixel_cell),
                Err(error) => self.status = format!("Terminal snapshot: {error:#}"),
            }
        }
    }

    /// Show a complete replacement, unless the user is doing something with
    /// what is shown. Then it is dropped, since the shown terminal has all
    /// live output through the exact same stream boundary. Where that is not
    /// so, it waits until the user is done.
    pub(super) fn settle_replacement(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(stage) = self.replacement.take() else {
            return;
        };
        if !stage.initial
            && (self.pointer.any_application_pressed()
                || self.pointer.any_local_pressed()
                || self.scrollbar_grab.is_some()
                || self.search.as_ref().is_some_and(|search| search.open)
                || self.scrollback().is_some_and(|scroll| scroll.behind() > 0)
                || self.has_selection())
        {
            if stage.skipped {
                self.replacement = Some(stage);
                self.watch_held_frame(cx);
            }
            return;
        }
        self.show_replacement(stage, window, cx);
    }

    pub(super) fn show_replacement(
        &mut self,
        mut stage: Box<Staged>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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
