//! A view outlasts the connection that it was made for. While its host is
//! away it shows its last picture, and on the next connection it goes on from
//! there. What is typed in between reaches nobody.
use super::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Link {
    #[default]
    Live,
    /// The connection is lost.
    Lost,
    /// On another connection, whose state of this terminal has not arrived yet.
    Rejoining,
}

/// A key or a paste met a terminal whose host is away.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Refused;

impl EventEmitter<Refused> for Terminal {}

impl Terminal {
    /// The connection to the host is lost.
    pub(crate) fn lose(&mut self, cx: &mut Context<Self>) {
        self.link = Link::Lost;
        self.losses += 1;
        // The rest of it never arrives.
        self.snapshot = None;
        self.composition.clear();
        cx.notify();
    }

    /// The same terminal on another connection of its host. The window may not
    /// have heard of the loss before.
    pub(crate) fn rejoin(
        &mut self,
        commands: impl Fn(Command) -> std::result::Result<(), String> + 'static,
        cx: &mut Context<Self>,
    ) {
        self.lose(cx);
        self.link = Link::Rejoining;
        self.command_error = None;
        self.replace_commands(commands);
        self.invalidate_size_report(cx);
    }

    /// Tells its connections apart. None while there is none.
    pub(crate) fn connection(&self) -> Option<u64> {
        (self.link != Link::Lost).then_some(self.losses)
    }

    /// Whether the shown picture is the last one of a lost connection.
    pub(crate) fn is_away(&self) -> bool {
        self.link != Link::Live
    }

    /// Tell that a key or a paste goes nowhere, instead of losing it silently.
    pub(super) fn refuses_input(&mut self, cx: &mut Context<Self>) -> bool {
        if self.is_away() {
            cx.emit(Refused);
        }
        self.is_away()
    }

    /// Whether an old picture is dimmed. The window says so, since it knows
    /// for how long the host has been away.
    pub(crate) fn dims(&self) -> bool {
        self.dims
    }

    pub(crate) fn set_dims(&mut self, dims: bool, cx: &mut Context<Self>) {
        self.dims = dims;
        if self.is_away() {
            cx.notify();
        }
    }

    /// Whether its host does not answer, although the connection is there.
    pub(crate) fn is_silent(&self) -> bool {
        self.silent
    }

    pub(crate) fn set_silent(&mut self, silent: bool) {
        self.silent = silent;
    }

    /// Everything that precedes live output is there. A terminal that got
    /// nothing has not put out anything yet.
    pub(crate) fn attached(&mut self, cx: &mut Context<Self>) {
        self.start_over(cx);
    }

    /// A host that sends its history as plain output repeats all of it, so the
    /// last picture ends with its first bytes.
    pub(super) fn start_over(&mut self, cx: &mut Context<Self>) {
        if self.link != Link::Rejoining || self.snapshot.is_some() {
            return;
        }
        self.link = Link::Live;
        self.replacement = None;
        let (width, height) = self.metrics.pixel_cell(self.display_scale);
        let size = self.size;
        match Engine::new(size.cols, size.rows).and_then(|mut engine| {
            engine.apply_colors(self.colors)?;
            engine.resize(size.cols, size.rows, width, height)?;
            engine.set_clipboard_writes(self.clipboard_writes);
            Ok(engine)
        }) {
            Ok(engine) => self.engine = Some(engine),
            Err(error) => self.status = format!("Terminal engine: {error:#}"),
        }
        self.search_reset(cx);
        self.redraw(cx);
    }
}
