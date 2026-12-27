//! The outline that runs from the old to the new place of a group when it is
//! maximized or minimized and when it comes back. The layout changes at once,
//! which resizes each terminal once; the outline shows what has happened.
use super::*;
use gpui_kit::base::{Interpolate as _, MotionStatus, TransitionState};

const DURATION: Duration = Duration::from_millis(180);
/// The outline arrives after this part of the time and fades in the rest.
const ARRIVES: f32 = 0.75;

pub(super) struct GroupMotion {
    from: Bounds<Pixels>,
    to: Place,
    timeline: TransitionState<f32>,
    progress: f32,
}

/// Where a window shows a group.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Place {
    /// Alone, in the whole layout area.
    Area,
    Layout(LayoutKey),
    Shelf(LayoutKey),
}

impl GroupMotion {
    fn sample(&mut self, target: f32, window: &mut Window, cx: &mut App) -> MotionStatus {
        let policy = Transition::new(DURATION).easing(Easing::Linear);
        let sample = self.timeline.sample(target, policy, window, cx);
        self.progress = sample.value;
        sample.status
    }

    /// How far a view that begins has come, for what fades in with it.
    pub(super) fn begins(&self) -> Option<f32> {
        (self.to == Place::Area).then_some(self.progress)
    }
}

impl Workspace {
    fn bounds_of(&self, place: &Place) -> Option<Bounds<Pixels>> {
        match place {
            Place::Area => self.float_viewport,
            Place::Layout(slot) => self.slot_bounds.get(slot).copied(),
            Place::Shelf(slot) => self.shelf_bounds.get(slot).copied(),
        }
    }

    /// Begin the outline's way for the group that has another place in `next`,
    /// if that shows the same Screen.
    pub(super) fn prepare_group_motion(
        &mut self,
        next: &WindowWorkspace,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let shown = self.current_screen_key();
        if shown != next.shown_key() {
            self.group_motion = None;
            self.shelf_bounds.clear();
            return;
        }
        let Some(screen) = shown else {
            return;
        };
        let new = next
            .source(screen.source_id())
            .and_then(SourceWorkspace::shown);
        let old = self.selected_model().and_then(SourceWorkspace::shown);
        let (Some(old), Some(new)) = (old, new) else {
            return;
        };
        let place = |model: &ScreenModel, slot: &str| {
            if model.is_minimized(slot) {
                Place::Shelf(screen.layout_key(slot))
            } else if model.maximized_slot_id() == Some(slot) {
                Place::Area
            } else {
                Place::Layout(screen.layout_key(slot))
            }
        };
        let special = |model: &ScreenModel| {
            let maximized = model.maximized_slot_id().map(str::to_owned);
            let minimized = model.minimized_groups().into_iter();
            maximized
                .into_iter()
                .chain(minimized.map(|group| group.id().to_string()))
                .collect::<Vec<_>>()
        };
        let moved = special(new)
            .into_iter()
            .chain(special(old))
            .map(|slot| (place(old, &slot), place(new, &slot)))
            .find(|(from, to)| from != to);
        let aside: Vec<_> = new
            .minimized_groups()
            .into_iter()
            .map(|group| screen.layout_key(group.id().as_str()))
            .collect();
        let motion = moved.and_then(|(from, to)| Some((self.bounds_of(&from)?, to)));
        self.shelf_bounds.retain(|slot, _| aside.contains(slot));
        if let Some((from, to)) = motion {
            let mut motion = GroupMotion {
                from,
                to,
                timeline: TransitionState::default(),
                progress: 0.,
            };
            motion.sample(0., window, cx);
            self.group_motion = Some(motion);
        }
    }

    pub(super) fn sample_group_motion(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(motion) = self.group_motion.as_mut() {
            let status = motion.sample(1., window, cx);
            if matches!(status, MotionStatus::Finished | MotionStatus::Idle) {
                self.group_motion = None;
            }
        }
    }

    /// The outline, for the layer that begins where the layout area does.
    pub(super) fn render_group_motion(&self) -> Option<AnyElement> {
        let motion = self.group_motion.as_ref()?;
        let area = self.float_viewport?;
        let to = self.bounds_of(&motion.to)?;
        let way = Easing::EaseOut.sample((motion.progress / ARRIVES).min(1.));
        let place = motion.from.interpolate(&to, way);
        let faded = ((motion.progress - ARRIVES) / (1. - ARRIVES)).max(0.);
        let accent = rgb(self.appearance.accent);
        Some(
            div()
                .when(cfg!(all(test, feature = "ui-test-support")), |outline| {
                    outline.debug_selector(|| "group-motion".into())
                })
                .absolute()
                .left(place.left() - area.left())
                .top(place.top() - area.top())
                .w(place.size.width)
                .h(place.size.height)
                .bg(accent.alpha(0.14))
                .border_1()
                .border_color(accent.alpha(0.6))
                .opacity(1. - faded)
                .into_any_element(),
        )
    }
}
