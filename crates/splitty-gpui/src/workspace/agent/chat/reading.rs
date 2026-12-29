//! Keeps the passage that is read in its place while the text around it is laid
//! out anew, for another width or after messages were left out. Whoever reads
//! the end follows that instead.
use super::*;
use gpui_kit::base::text::SourceHit;
use gpui_kit::{GlobalElementId, InspectorElementId, LayoutId};

/// The message in the middle of the view, and a line of it.
#[derive(Clone)]
struct Reading {
    row: String,
    /// The line as a place in the source of the message, where it has one.
    place: Option<SourceHit>,
    /// The share of the message above the line, as it was laid out last. Text
    /// and code take a new width differently, so this changes with it.
    share: f32,
    /// At the same width more lines can arrive below the passage in a
    /// growing answer. Keep its distance from the top of the row then.
    within: Pixels,
    /// From the upper edge of the view to the line.
    top: Pixels,
    /// The scroll position that it was at.
    offset: Point<Pixels>,
}

/// What the history knows from one frame to the next.
#[derive(Default)]
pub(in crate::workspace::agent) struct Position {
    /// Lasts while frames follow at once: a passage that is kept from the
    /// beginning on is still there when a divider returns.
    kept: RefCell<Option<Reading>>,
    /// The scroll position of the last frame. Texts know where they are in that
    /// one, and somebody can have scrolled since.
    drawn: Cell<Point<Pixels>>,
}

/// What the history needs to find the message again.
pub(super) struct Keeps {
    reading: Reading,
    /// Whether messages are or were left out, so that heights can change also
    /// in a view of the same width.
    partial: bool,
    layout: Rc<Cell<Option<LayoutId>>>,
}

impl Keeps {
    /// `row` as it is, unless it is the message to find again.
    pub(super) fn mark(&self, id: &str, row: Div) -> AnyElement {
        if self.reading.row != id {
            return row.into_any_element();
        }
        Marked {
            child: row.into_any_element(),
            layout: self.layout.clone(),
        }
        .into_any_element()
    }
}

impl Panel {
    /// `goes_on` while frames follow at once.
    pub(super) fn keeps(&self, goes_on: bool, cx: &App) -> Option<Keeps> {
        let kept = self.position.kept.take().filter(|_| goes_on);
        if at_chat_end(&self.scroll) {
            return None;
        }
        let (view, offset) = (self.scroll.bounds(), self.scroll.offset());
        let rows = self.rows.borrow();
        let bounds = |at: usize| {
            let bounds = self.scroll.bounds_for_item(at)?;
            let bounds = bounds + point(px(0.), offset.y);
            (bounds.size.height > Pixels::ZERO).then_some(bounds)
        };
        let scrolled = point(px(0.), offset.y - self.position.drawn.get().y);
        let texts = self.texts.borrow();
        let text = |row: &str| Some(texts.get(row)?.state.read(cx));
        let line_at = |row: &str, place: &SourceHit| {
            let caret = text(row)?.bounds_for_source_offset(place.offset(), place.affinity());
            Some(caret?.top() + scrolled.y)
        };
        let kept = kept.filter(|kept| kept.offset == offset).and_then(|kept| {
            let at = rows.iter().position(|row| *row == kept.row)?;
            let row = bounds(at)?;
            // Where the last frame has put the line, whose width is about the
            // same, or is it.
            let line = kept.place.as_ref();
            let line = line.and_then(|place| line_at(&kept.row, place));
            let within = line.map_or(kept.within, |line| line - row.top());
            Some(Reading {
                share: within / row.size.height,
                within,
                ..kept
            })
        });
        let middle = view.center().y;
        let reading = kept.or_else(|| {
            let mut rows = rows.iter().enumerate();
            let (row, bounds) = rows.find_map(|(at, row)| {
                if row.is_empty() {
                    return None;
                }
                let bounds = bounds(at)?;
                (bounds.bottom() > middle).then_some((row, bounds))
            })?;
            let at = point(bounds.center().x, middle) - scrolled;
            let place = text(row).and_then(|text| text.source_offset_for_point(at));
            let line = place.as_ref().and_then(|place| line_at(row, place));
            let line = line.unwrap_or(middle).max(bounds.top());
            Some(Reading {
                row: row.clone(),
                place,
                share: (line - bounds.top()) / bounds.size.height,
                within: line - bounds.top(),
                top: line - view.top(),
                offset,
            })
        })?;
        Some(Keeps {
            reading,
            partial: goes_on,
            layout: Rc::default(),
        })
    }
}

/// Tells its layout, so that its place is known before anything is placed.
struct Marked {
    child: AnyElement,
    layout: Rc<Cell<Option<LayoutId>>>,
}

/// The list of messages, scrolled so that what is read stays where it is.
pub(super) struct Kept {
    pub(super) list: AnyElement,
    pub(super) scroll: ScrollHandle,
    pub(super) keeps: Option<Keeps>,
    /// None in a list that is no history.
    pub(super) position: Option<Rc<Position>>,
}

impl Kept {
    /// The scroll position at which the line is where it was.
    fn wanted(&mut self, view: Bounds<Pixels>, window: &mut Window) -> Option<Point<Pixels>> {
        let same_width = self.scroll.bounds().size.width == view.size.width;
        let keeps = self.keeps.as_mut();
        let keeps = keeps.filter(|keeps| keeps.partial || !same_width)?;
        if keeps.reading.offset != self.scroll.offset() {
            // Scrolled since, by the pointer or by the autoscroll.
            return None;
        }
        let row = window.layout_bounds(keeps.layout.get()?);
        if !same_width {
            // Even without a source hit (for instance over a tool), the
            // next frame at this width must use the new distance.
            keeps.reading.within = row.size.height * keeps.reading.share;
        }
        let line = row.top() + keeps.reading.within;
        let y = view.top() + keeps.reading.top - line;
        Some(point(self.scroll.offset().x, y.round()))
    }
}

macro_rules! passes_on {
    ($element:ty, $child:ident, $laid_out:expr, $prepaint:expr) => {
        impl Element for $element {
            type RequestLayoutState = ();
            type PrepaintState = ();

            fn id(&self) -> Option<ElementId> {
                None
            }

            fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
                None
            }

            fn request_layout(
                &mut self,
                _: Option<&GlobalElementId>,
                _: Option<&InspectorElementId>,
                window: &mut Window,
                cx: &mut App,
            ) -> (LayoutId, ()) {
                let layout = self.$child.request_layout(window, cx);
                $laid_out(self, layout);
                (layout, ())
            }

            fn prepaint(
                &mut self,
                _: Option<&GlobalElementId>,
                _: Option<&InspectorElementId>,
                bounds: Bounds<Pixels>,
                _: &mut (),
                window: &mut Window,
                cx: &mut App,
            ) {
                $prepaint(self, bounds, window, cx);
            }

            fn paint(
                &mut self,
                _: Option<&GlobalElementId>,
                _: Option<&InspectorElementId>,
                _: Bounds<Pixels>,
                _: &mut (),
                _: &mut (),
                window: &mut Window,
                cx: &mut App,
            ) {
                self.$child.paint(window, cx);
            }
        }
    };
}

passes_on!(
    Marked,
    child,
    |this: &mut Marked, layout| this.layout.set(Some(layout)),
    |this: &mut Marked, _, window: &mut Window, cx: &mut App| {
        this.child.prepaint(window, cx);
    }
);

passes_on!(
    Kept,
    list,
    |_: &mut Kept, _| {},
    |this: &mut Kept, view, window: &mut Window, cx: &mut App| {
        let wanted = this.wanted(view, window);
        if let Some(wanted) = wanted {
            this.scroll.set_offset(wanted);
        }
        this.list.prepaint(window, cx);
        let offset = this.scroll.offset();
        let Some(position) = &this.position else {
            return;
        };
        position.drawn.set(offset);
        // Another one at the ends of the history or after a jump.
        if let Some(keeps) = this.keeps.take().filter(|_| wanted == Some(offset)) {
            position.kept.replace(Some(Reading {
                offset,
                ..keeps.reading
            }));
        }
    }
);
