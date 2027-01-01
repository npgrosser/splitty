//! A Drawer whose Screens do not all fit: the wheel scrolls its list, a hint at
//! each end says what lies beyond it, and a Screen that is selected comes into
//! sight.
use super::*;

/// The list's own padding at its end. While no more than that is beyond an
/// end, nothing is hidden there.
const SLACK: f32 = LIST_PADDING_BOTTOM + CARD_PADDING_BOTTOM;
/// How near to an end rows begin to fade out where the list goes on, and how
/// far it goes on once they fade in full.
const FADE_HEIGHT: f32 = 44.;
const FADE_DISTANCE: f32 = 24.;
/// A hint: a pill like the one of a host's ports, this far from the end.
const HINT_HEIGHT: f32 = 22.;
const HINT_MARGIN: f32 = 6.;
const HINT_PADDING_X: f32 = 8.;
const HINT_GAP: f32 = 4.;
const HINT_ICON: f32 = 12.;
const HINT_TEXT: f32 = 10.5;
/// What a hint takes of its end.
const HINT_ROOM: f32 = HINT_HEIGHT + 2. * HINT_MARGIN;

/// What a Screen has to say, the most urgent last.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Notice {
    Unread(Severity),
    /// A program on it waits for the user.
    Blocked,
}

/// A Screen of the list and the most urgent thing it has to say.
pub(super) type ScreenNotice = (ScreenKey, Option<Notice>);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum End {
    Above,
    Below,
}

impl End {
    const BOTH: [Self; 2] = [Self::Above, Self::Below];

    fn name(self) -> &'static str {
        match self {
            Self::Above => "above",
            Self::Below => "below",
        }
    }
}

/// What lies beyond an end of the list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Beyond {
    /// How many Screens have their title there.
    screens: usize,
    /// The most urgent of what they have to say.
    notice: Option<Notice>,
}

/// A Screen to bring into sight.
struct Reveal {
    screen: ScreenKey,
    /// Leave the list as it is while the Screen's title is in sight.
    only_when_gone: bool,
}

/// Where the Drawer's list stands, next to its `ScrollHandle`.
#[derive(Default)]
pub(in crate::workspace) struct ListPosition {
    /// Done once the list is laid out: a new Screen has no place before.
    reveal: RefCell<Option<Reveal>>,
    /// Where the list is moving to.
    glide: Cell<Option<f32>>,
    /// The Screen that the pointer is selecting by a click on its card.
    clicked: RefCell<Option<ScreenKey>>,
    /// What lay above and below in the last layout.
    beyond: Cell<[Beyond; 2]>,
}

/// The list as it was laid out last, in window pixels.
#[derive(Clone, Copy, Debug)]
struct Viewport {
    top: f32,
    bottom: f32,
    /// Zero at the start of the list, `-limit` at its end.
    offset: f32,
    limit: f32,
    /// One Drawer metric at the current zoom.
    unit: f32,
}

impl Viewport {
    fn of(scroll: &ScrollHandle, window: &Window) -> Self {
        let bounds = scroll.bounds();
        Self {
            top: f32::from(bounds.top()),
            bottom: f32::from(bounds.bottom()),
            offset: f32::from(scroll.offset().y),
            limit: f32::from(scroll.max_offset().y),
            unit: f32::from(chrome_rems(1.).to_pixels(window.rem_size())),
        }
    }

    /// How far the list goes on beyond `end`.
    fn rest(&self, end: End) -> f32 {
        let rest = match end {
            End::Above => -self.offset,
            End::Below => self.limit + self.offset,
        };
        (rest - SLACK * self.unit).max(0.)
    }

    /// Whether the list goes on beyond the Drawer, wherever it stands.
    fn overflows(&self) -> bool {
        self.limit > SLACK * self.unit
    }

    /// The middle of a Screen's title row.
    fn title(&self, slot: RowSlot) -> f32 {
        slot.top + self.offset + (CARD_PADDING_TOP + ROW_HEIGHT / 2.) * self.unit
    }

    fn shows(&self, slot: RowSlot) -> bool {
        (self.top..=self.bottom).contains(&self.title(slot))
    }

    /// Whether a Screen's title is beyond `end`: past the middle of the hint.
    fn is_beyond(&self, end: End, slot: RowSlot) -> bool {
        let hint = HINT_ROOM / 2. * self.unit;
        match end {
            End::Above => self.title(slot) < self.top + hint,
            End::Below => self.title(slot) > self.bottom - hint,
        }
    }

    fn beyond(&self, notices: &[ScreenNotice], slots: &HashMap<ScreenKey, RowSlot>) -> [Beyond; 2] {
        End::BOTH.map(|end| {
            if self.rest(end) == 0. {
                return Beyond::default();
            }
            let there = notices.iter().filter(|(screen, _)| {
                slots
                    .get(screen)
                    .is_some_and(|slot| self.is_beyond(end, *slot))
            });
            Beyond {
                screens: there.clone().count(),
                notice: there.filter_map(|(_, notice)| *notice).max(),
            }
        })
    }

    /// The offset nearest to the current one that has `slot` in sight, clear
    /// of the hints. The top of a card counts that is taller than the list.
    fn revealing(&self, slot: RowSlot) -> f32 {
        let room = HINT_ROOM * self.unit;
        let at_top = self.top + room - slot.top;
        // Above the first Screen is no hint, but its host: show that too.
        let at_top = if at_top > -room { 0. } else { at_top };
        let at_bottom = self.bottom - room - slot.height - slot.top;
        self.within(self.offset.min(at_bottom).max(at_top))
    }

    fn within(&self, offset: f32) -> f32 {
        offset.clamp(-self.limit, 0.)
    }

    /// The opacity of a row from `top` to `bottom`. What is in sight of it
    /// counts, so that the last of a tall card goes as softly as a row.
    fn opacity(&self, top: f32, bottom: f32) -> f32 {
        let middle = (top.max(self.top) + bottom.min(self.bottom)) / 2.;
        let [above, below] = End::BOTH.map(|end| {
            let way = match end {
                End::Above => middle - self.top,
                End::Below => self.bottom - middle,
            };
            let faded = (1. - way / (FADE_HEIGHT * self.unit)).clamp(0., 1.);
            1. - faded * (self.rest(end) / (FADE_DISTANCE * self.unit)).min(1.)
        });
        above * below
    }
}

/// A row of the list that fades out toward an end where the list goes on, as
/// its place in the layout has it. A gradient over the rows would show where
/// the Drawer's background is see-through.
pub(in crate::workspace) struct FadingRow {
    row: Div,
    list: ScrollHandle,
}

impl FadingRow {
    pub(in crate::workspace) fn new(row: impl IntoElement, list: &ScrollHandle) -> Self {
        Self {
            row: div().child(row),
            list: list.clone(),
        }
    }

    /// What lies behind the rows of its parent, all over it.
    pub(super) fn behind(ground: impl IntoElement, list: &ScrollHandle) -> Self {
        Self {
            row: div().absolute().inset_0().child(ground),
            list: list.clone(),
        }
    }
}

impl Element for FadingRow {
    type RequestLayoutState = <Div as Element>::RequestLayoutState;
    type PrepaintState = <Div as Element>::PrepaintState;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        self.row.request_layout(id, inspector_id, window, cx)
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let opacity = Viewport::of(&self.list, window)
            .opacity(f32::from(bounds.top()), f32::from(bounds.bottom()));
        self.row.style().opacity = (opacity < 1.).then_some(opacity);
        self.row
            .prepaint(id, inspector_id, bounds, layout, window, cx)
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.row
            .paint(id, inspector_id, bounds, layout, prepaint, window, cx);
    }
}

/// A wheel turned with Shift held, as it is turned: platforms report it as
/// sideways motion.
fn upright(event: &ScrollEvent) -> ScrollEvent {
    let mut event = event.clone();
    if std::mem::take(&mut event.modifiers.shift) {
        event.delta = match event.delta {
            ScrollDelta::Lines(delta) if delta.x.abs() > delta.y.abs() => {
                ScrollDelta::Lines(point(delta.y, delta.x))
            }
            ScrollDelta::Pixels(delta) if delta.x.abs() > delta.y.abs() => {
                ScrollDelta::Pixels(point(delta.y, delta.x))
            }
            delta => delta,
        };
    }
    event
}

impl Workspace {
    fn drawer_viewport(&self, window: &Window) -> Viewport {
        Viewport::of(&self.drawer_scroll, window)
    }

    /// Wheel input anywhere over the Drawer. A list that goes on beyond the
    /// Drawer scrolls. With Shift, or while all Screens are in sight, the
    /// wheel selects the neighboring one.
    pub(super) fn drawer_wheel(
        &mut self,
        owner: Option<SourceToken>,
        event: &ScrollEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !event.modifiers.shift && self.drawer_viewport(window).overflows() {
            self.browse_drawer(event, window, cx);
            return;
        }
        let event = upright(event);
        if let Some(source) = owner {
            self.chrome_wheel(source, WheelTarget::Screens, &event, window, cx);
        } else if WheelNavigation::vertical(&event) {
            cx.stop_propagation();
        }
    }

    /// Scroll the list. That selects nothing and leaves an editor, a drag and
    /// an open page alone. An open menu keeps the row it belongs to in place.
    fn browse_drawer(&mut self, event: &ScrollEvent, window: &Window, cx: &mut Context<Self>) {
        let browses = self
            .wheel_navigation
            .browse(event, cx.background_executor().now());
        if !WheelNavigation::vertical(event) {
            return;
        }
        cx.stop_propagation();
        if !browses || GlobalState::is_in_deferred_context(cx) {
            return;
        }
        let view = self.drawer_viewport(window);
        // A line of the wheel is a title row of the list. A wheel set to turn
        // whole pages reports more lines than any list has.
        let line = px(ROW_HEIGHT * view.unit);
        let page = view.bottom - view.top;
        let way = f32::from(event.delta.pixel_delta(line).y).clamp(-page, page);
        self.stop_drawer();
        self.stand_drawer_at(view.within(view.offset + way));
        // A dragged Screen or host stays at the pointer, over other rows now.
        self.track_drawer_drags(event.position);
        cx.notify();
    }

    fn stand_drawer_at(&self, offset: f32) {
        self.drawer_scroll.set_offset(point(px(0.), px(offset)));
    }

    /// Forget where the list was sent before. Returns where it was moving to.
    fn stop_drawer(&self) -> Option<f32> {
        self.drawer_list.clicked.take();
        self.drawer_list.reveal.take();
        self.drawer_list.glide.take()
    }

    /// Scroll by what is in sight, so that what a hint covered comes next.
    fn page_drawer(&mut self, end: End, window: &Window, cx: &mut Context<Self>) {
        let view = self.drawer_viewport(window);
        let page = view.bottom - view.top - 2. * HINT_ROOM * view.unit;
        let page = page.max(ROW_HEIGHT * view.unit);
        let from = self.stop_drawer().unwrap_or(view.offset);
        let to = match end {
            End::Above => from + page,
            End::Below => from - page,
        };
        self.drawer_list.glide.set(Some(view.within(to)));
        cx.notify();
    }

    /// Bring a Screen's card into sight, whatever the list was on its way to.
    pub(in crate::workspace) fn reveal_in_drawer(&self, screen: ScreenKey) {
        self.stop_drawer();
        self.drawer_list.reveal.replace(Some(Reveal {
            screen,
            only_when_gone: false,
        }));
    }

    /// Select the Screen of a card that was clicked. Enter on a row that has
    /// the keyboard focus is a click too, but not one with the pointer.
    pub(super) fn click_screen(
        &mut self,
        screen: ScreenKey,
        event: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !event.is_keyboard() && self.current_screen_key().as_ref() != Some(&screen) {
            self.drawer_list.clicked.replace(Some(screen.clone()));
        }
        self.switch_screen_key(screen, window, cx);
    }

    /// After `screen` was `selected`, or other Screens came, went or moved.
    /// A selected Screen comes into sight, but a clicked card stays under the
    /// pointer: a second click may follow. When others change, the Screen
    /// stays in sight, and who has scrolled away from it is not taken back.
    pub(in crate::workspace) fn follow_selected_screen(
        &self,
        screen: &ScreenKey,
        selected: bool,
        window: &Window,
    ) {
        if selected {
            if self.drawer_list.clicked.take().as_ref() == Some(screen) {
                self.stop_drawer();
            } else {
                self.reveal_in_drawer(screen.clone());
            }
            return;
        }
        let view = self.drawer_viewport(window);
        let slots = self.drawer_row_slots.borrow();
        let mut reveal = self.drawer_list.reveal.borrow_mut();
        // One that was selected just before is still to come into sight.
        let waits = reveal.as_ref().is_some_and(|next| next.screen == *screen);
        if !waits && slots.get(screen).is_some_and(|slot| view.shows(*slot)) {
            *reveal = Some(Reveal {
                screen: screen.clone(),
                only_when_gone: true,
            });
        }
    }

    /// The Drawer's `list` with the hints at its ends.
    pub(super) fn render_drawer_list(
        &self,
        list: Stateful<Div>,
        notices: Vec<ScreenNotice>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        self.glide_drawer(window, cx);
        let hints = End::BOTH.map(|end| self.render_drawer_hint(end, window, cx));
        div()
            .relative()
            .flex_shrink_1()
            .min_h_0()
            .flex()
            .flex_col()
            .on_children_prepainted(self.drawer_laid_out(notices, cx))
            .child(list)
            .children(hints.into_iter().flatten())
    }

    /// Move the list on to where a hint or a selection sends it, in the time
    /// its rows take to fold. Under a drag only the wheel moves it.
    fn glide_drawer(&self, window: &mut Window, cx: &mut Context<Self>) {
        if cx.has_active_drag() {
            self.drawer_list.glide.take();
        }
        let target = self.drawer_list.glide.get();
        let offset = transition(
            "drawer-list-offset",
            target.unwrap_or_else(|| f32::from(self.drawer_scroll.offset().y)),
            if target.is_some() {
                pane_list_transition()
            } else {
                Transition::new(Duration::ZERO)
            },
            window,
            cx,
        );
        if target.is_some() {
            self.stand_drawer_at(offset);
            if target == Some(offset) {
                self.drawer_list.glide.take();
            }
        }
    }

    /// Once the list has its layout, bring the Screen into sight that is to
    /// be, and note what lies beyond the ends. Both show in the next frame.
    fn drawer_laid_out(
        &self,
        notices: Vec<ScreenNotice>,
        cx: &mut Context<Self>,
    ) -> impl Fn(Vec<Bounds<Pixels>>, &mut Window, &mut App) + 'static {
        let list = self.drawer_list.clone();
        let scroll = self.drawer_scroll.clone();
        let slots = self.drawer_row_slots.clone();
        let weak = cx.entity().downgrade();
        move |_, window, cx| {
            let view = Viewport::of(&scroll, window);
            let slots = slots.borrow();
            let mut changed = false;
            let reveal = list.reveal.borrow();
            let place = reveal.as_ref().filter(|_| !cx.has_active_drag());
            let place = place.and_then(|reveal| {
                let slot = *slots.get(&reveal.screen)?;
                Some((slot, reveal.only_when_gone))
            });
            drop(reveal);
            if let Some((slot, only_when_gone)) = place {
                list.reveal.take();
                let offset = view.revealing(slot);
                if offset != view.offset && !(only_when_gone && view.shows(slot)) {
                    list.glide.set(Some(offset));
                    changed = true;
                }
            }
            let beyond = view.beyond(&notices, &slots);
            changed |= list.beyond.replace(beyond) != beyond;
            if changed {
                let weak = weak.clone();
                cx.defer(move |cx| {
                    let _ = weak.update(cx, |_, cx| cx.notify());
                });
            }
        }
    }

    /// How many more Screens there are beyond `end`, and the sign of the most
    /// urgent thing among them.
    fn render_drawer_hint(
        &self,
        end: End,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let beyond = self.drawer_list.beyond.get()[end as usize];
        let screens = beyond.screens;
        if screens == 0 {
            return None;
        }
        let name = end.name();
        let noun = if screens == 1 { "Screen" } else { "Screens" };
        let (news, tooltip) = match beyond.notice {
            Some(Notice::Blocked) => (
                ", a program is waiting for you",
                "A program is waiting for you",
            ),
            notice => (
                notice.map_or("", |_| ", something is new"),
                "The wheel scrolls, with Shift it switches Screens",
            ),
        };
        let dot = beyond.notice.map(|notice| {
            super::super::unread::severity_color(
                match notice {
                    Notice::Blocked => Severity::Warning,
                    Notice::Unread(severity) => severity,
                },
                cx,
            )
        });
        let button = drawer_control(
            SharedString::from(format!("drawer-more-{name}")),
            rgb(self.appearance.secondary).into(),
            HINT_HEIGHT / 2.,
            &self.appearance,
            window,
            cx,
        )
        .debug_selector(move || format!("drawer-more-{name}"))
        .accessibility_label(format!("{screens} more {noun} {name}{news}"))
        .tooltip(tooltip)
        .child(
            div()
                .flex()
                .items_center()
                .gap(chrome_rems(HINT_GAP))
                .text_size(chrome_rems(HINT_TEXT))
                .font_weight(FontWeight::MEDIUM)
                .child(
                    Icon::new(match end {
                        End::Above => IconName::ChevronUp,
                        End::Below => IconName::ChevronDown,
                    })
                    .size(chrome_rems(HINT_ICON)),
                )
                .child(format!("{screens} more"))
                .children(dot.map(|color| {
                    div()
                        .flex_none()
                        .size(chrome_rems(PANE_BADGE))
                        .rounded_full()
                        .bg(color)
                })),
        )
        .xsmall()
        .h_full()
        .px(chrome_rems(HINT_PADDING_X))
        .on_click(cx.listener(move |this, _, window, cx| {
            cx.stop_propagation();
            this.page_drawer(end, window, cx);
        }));
        // The button's own hover color is see-through. Under it, the pill
        // covers the rows, and a click does not reach them.
        let pill = div()
            .h(chrome_rems(HINT_HEIGHT))
            .rounded(chrome_rems(HINT_HEIGHT / 2.))
            .bg(self.appearance.popover_bg())
            .edged(&self.appearance, Relief::Raised)
            .block_mouse_except_scroll()
            .child(button);
        let place = div()
            .absolute()
            .left_0()
            .right_0()
            .flex()
            .justify_center()
            .child(pill);
        let margin = chrome_rems(HINT_MARGIN);
        Some(match end {
            End::Above => place.top(margin).into_any_element(),
            End::Below => place.bottom(margin).into_any_element(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{
        upright, End, RowSlot, Viewport, WheelNavigation, FADE_DISTANCE, FADE_HEIGHT, HINT_ROOM,
        SLACK,
    };
    use gpui_kit::{point, px, Modifiers, ScrollDelta, ScrollEvent};

    fn view(offset: f32) -> Viewport {
        Viewport {
            top: 100.,
            bottom: 600.,
            offset,
            limit: 1000.,
            unit: 1.,
        }
    }

    fn slot(top: f32, height: f32) -> RowSlot {
        RowSlot { top, height }
    }

    #[test]
    fn a_list_goes_on_where_more_than_its_padding_is_hidden() {
        let fits = Viewport {
            limit: SLACK,
            ..view(0.)
        };
        assert!(!fits.overflows());
        assert_eq!(End::BOTH.map(|end| fits.rest(end)), [0., 0.]);
        let longer = Viewport {
            limit: SLACK + 1.,
            ..view(0.)
        };
        assert!(longer.overflows());
        assert_eq!(End::BOTH.map(|end| longer.rest(end)), [0., 1.]);
        assert_eq!(
            End::BOTH.map(|end| view(-1000.).rest(end)),
            [1000. - SLACK, 0.]
        );
    }

    #[test]
    fn a_revealed_card_is_clear_of_the_hints() {
        // In sight already: the list stays.
        assert_eq!(view(-300.).revealing(slot(600., 80.)), -300.);
        // Above and below: just clear of the hint there.
        assert_eq!(view(-300.).revealing(slot(350., 80.)), -250. + HINT_ROOM);
        assert_eq!(view(-300.).revealing(slot(850., 80.)), -330. - HINT_ROOM);
        // No hint at the very ends, so no room for one.
        assert_eq!(view(-300.).revealing(slot(102., 80.)), 0.);
        assert_eq!(view(-300.).revealing(slot(1510., 80.)), -1000.);
        // Nor above a first card that stands below the name of its host.
        assert_eq!(view(-300.).revealing(slot(137., 80.)), 0.);
        // Of a card taller than the list the title counts.
        let tall = slot(700., 900.);
        let offset = view(0.).revealing(tall);
        assert_eq!(offset, -600. + HINT_ROOM);
        assert!(view(offset).shows(tall));
    }

    #[test]
    fn rows_fade_only_toward_an_end_where_the_list_goes_on() {
        let row = |view: Viewport, middle: f32| view.opacity(middle - 10., middle + 10.);
        let start = view(0.);
        assert_eq!(row(start, start.top + 10.), 1., "nothing above the start");
        assert_eq!(row(start, start.bottom - FADE_HEIGHT), 1.);
        assert_eq!(row(start, start.bottom - FADE_HEIGHT / 2.), 0.5);
        let inside = view(-500.);
        assert_eq!(row(inside, inside.top + FADE_HEIGHT / 2.), 0.5);
        assert_eq!(row(inside, 350.), 1.);
        // Of a card, what is in sight counts.
        assert_eq!(inside.opacity(0., inside.top + FADE_HEIGHT), 0.5);
        assert_eq!(inside.opacity(0., inside.top), 0.);
        assert_eq!(inside.opacity(0., 1000.), 1.);
        // The fade comes with the way the list has gone.
        let begun = view(-SLACK - FADE_DISTANCE / 2.);
        assert_eq!(begun.opacity(0., begun.top), 0.5);
        let end = view(-1000.);
        assert_eq!(row(end, end.bottom - 10.), 1.);
    }

    #[test]
    fn shift_turns_sideways_motion_upright() {
        let event = |shift, delta| ScrollEvent {
            delta,
            modifiers: Modifiers {
                shift,
                ..Default::default()
            },
            ..Default::default()
        };
        let sideways = ScrollDelta::Lines(point(-3., 0.));
        let turned = upright(&event(true, sideways));
        assert!(matches!(turned.delta, ScrollDelta::Lines(delta) if delta == point(0., -3.)));
        assert!(WheelNavigation::vertical(&turned));
        let upright_already = ScrollDelta::Pixels(point(px(1.), px(20.)));
        let kept = upright(&event(true, upright_already));
        assert!(
            matches!(kept.delta, ScrollDelta::Pixels(delta) if delta == point(px(1.), px(20.)))
        );
        assert!(WheelNavigation::vertical(&kept));
        assert!(!WheelNavigation::vertical(&upright(&event(
            false, sideways
        ))));
    }
}

#[cfg(all(test, feature = "ui-test-support"))]
mod view_tests;
