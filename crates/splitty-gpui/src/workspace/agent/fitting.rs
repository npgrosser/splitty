//! A bar that has fewer words where it has less room.
use gpui_kit::{
    relative, AnyElement, App, Bounds, Div, Element, ElementId, GlobalElementId,
    InspectorElementId, IntoElement, LayoutId, Pixels, Style, Styled, Window,
};

/// Several forms of one bar, the longest first. On display is the first one
/// that needs no more than the width of its place.
pub(super) struct Fitting(Vec<AnyElement>);

impl Fitting {
    /// Form 0 is the shortest. It has to do with any width.
    pub(super) fn new(longest: u8, mut form: impl FnMut(u8) -> Div) -> Self {
        let forms = (0..=longest).rev().map(|words| match words {
            0 => form(words).w_full().into_any_element(),
            // Out of the flow it is as wide as all of its parts.
            _ => form(words).absolute().min_w_full().into_any_element(),
        });
        Self(forms.collect())
    }
}

impl Element for Fitting {
    type RequestLayoutState = Vec<LayoutId>;
    type PrepaintState = usize;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Vec<LayoutId>) {
        let forms = self.0.iter_mut();
        let forms: Vec<_> = forms.map(|form| form.request_layout(window, cx)).collect();
        let mut style = Style {
            flex_shrink: 0.,
            ..Style::default()
        };
        style.size.width = relative(1.).into();
        (window.request_layout(style, forms.clone(), cx), forms)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        place: Bounds<Pixels>,
        forms: &mut Vec<LayoutId>,
        window: &mut Window,
        cx: &mut App,
    ) -> usize {
        let mut fits = |form: &LayoutId| window.layout_bounds(*form).size.width <= place.size.width;
        let shown = forms.iter().position(&mut fits).unwrap_or(forms.len() - 1);
        self.0[shown].prepaint(window, cx);
        shown
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Vec<LayoutId>,
        shown: &mut usize,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.0[*shown].paint(window, cx);
    }
}
