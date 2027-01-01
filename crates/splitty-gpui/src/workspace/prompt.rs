//! The confirmation dialog in the window's theme. GPUI's own prompt is the
//! system's or a plain white fallback; this one replaces both.
use super::*;
use gpui::{PromptButton, PromptHandle, PromptResponse, RenderablePromptHandle};

const WIDTH: f32 = 380.;
const PADDING: f32 = 18.;
const TITLE_TEXT: f32 = 13.5;
const DETAIL_TEXT: f32 = 12.;
const BUTTON_HEIGHT: f32 = 28.;
const BUTTON_TEXT: f32 = 12.;

/// The colors the next prompt is drawn in: those of the window that asks.
struct PromptTheme(NativeAppearance);
impl Global for PromptTheme {}

/// The embedder shows something of its own in place of the workspace.
struct Covered;
impl Global for Covered {}

/// Hides what lies above every view of the window, or shows it again.
pub(crate) fn cover(covered: bool, window: &mut Window, cx: &mut App) {
    gpui_kit::component::set_layers_hidden(covered, window, cx);
    if covered {
        cx.set_global(Covered);
    } else if cx.has_global::<Covered>() {
        cx.remove_global::<Covered>();
    }
    window.refresh();
}

/// Draw confirmations in the theme from now on.
pub(super) fn install(cx: &mut App) {
    cx.set_prompt_builder(build);
}

pub(super) fn set_theme(appearance: &NativeAppearance, cx: &mut App) {
    cx.set_global(PromptTheme(appearance.clone()));
}

fn build(
    level: PromptLevel,
    message: &str,
    detail: Option<&str>,
    actions: &[PromptButton],
    handle: PromptHandle,
    window: &mut Window,
    cx: &mut App,
) -> RenderablePromptHandle {
    let appearance = cx
        .try_global::<PromptTheme>()
        .map(|theme| theme.0.clone())
        .unwrap_or_else(|| NativeAppearance::fallback(".SystemUIFont"));
    let view = cx.new(|cx| ThemedPrompt {
        danger: !matches!(level, PromptLevel::Info),
        message: message.to_owned().into(),
        detail: detail.map(|detail| detail.to_owned().into()),
        actions: actions
            .iter()
            .map(|action| action.label().clone())
            .collect(),
        appearance,
        focus: cx.focus_handle(),
    });
    handle.with_view(view, window, cx)
}

struct ThemedPrompt {
    /// The last answer goes through with something that cannot be undone.
    danger: bool,
    message: SharedString,
    detail: Option<SharedString>,
    actions: Vec<SharedString>,
    appearance: NativeAppearance,
    focus: FocusHandle,
}

impl EventEmitter<PromptResponse> for ThemedPrompt {}
impl Focusable for ThemedPrompt {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for ThemedPrompt {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // GPUI draws it above the view that covers the workspace.
        if cx.has_global::<Covered>() {
            return div().into_any_element();
        }
        let colors = &self.appearance;
        let last = self.actions.len().saturating_sub(1);
        let hover: Hsla = rgba(colors.hover_overlay).into();
        let confirm = if self.danger {
            colors.danger
        } else {
            colors.accent
        };
        let confirm_hover: Hsla = if self.danger {
            rgba(colors.danger_hover).into()
        } else {
            hover
        };
        let buttons = self.actions.iter().enumerate().map(|(index, label)| {
            let primary = index == last && last > 0;
            div()
                .id(("prompt-answer", index))
                .debug_selector(move || format!("prompt-answer-{index}"))
                .flex_none()
                .h(chrome_rems(BUTTON_HEIGHT))
                .px(chrome_rems(12.))
                .flex()
                .items_center()
                .rounded(chrome_rems(colors.corner(5.)))
                .edged_sides_color(
                    colors,
                    Relief::Raised,
                    Sides::ALL,
                    if primary {
                        rgb(confirm)
                    } else {
                        colors.subtle_border_rgba()
                    },
                )
                .text_size(chrome_rems(BUTTON_TEXT))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(if primary { confirm } else { colors.secondary }))
                .cursor_pointer()
                .hover(move |button| button.bg(if primary { confirm_hover } else { hover }))
                .child(label.clone())
                .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    cx.emit(PromptResponse(index));
                }))
        });
        let panel = div()
            .w(chrome_rems(WIDTH))
            .max_w(relative(0.9))
            .flex()
            .flex_col()
            .gap(chrome_rems(6.))
            .p(chrome_rems(PADDING))
            .bg(colors.popover_bg())
            .edged(colors, Relief::Frame)
            .rounded(chrome_rems(colors.radius))
            .shadow(vec![BoxShadow {
                color: rgba(colors.shadow).into(),
                offset: point(px(0.), px(12.)),
                blur_radius: px(32.),
                spread_radius: px(0.),
                inset: false,
            }])
            .occlude()
            .child(
                div()
                    .text_size(chrome_rems(TITLE_TEXT))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(colors.text))
                    .child(self.message.clone()),
            )
            .children(self.detail.clone().map(|detail| {
                div()
                    .text_size(chrome_rems(DETAIL_TEXT))
                    .line_height(relative(1.45))
                    .text_color(rgb(colors.secondary))
                    .child(detail)
            }))
            .child(
                div()
                    .mt(chrome_rems(12.))
                    .flex()
                    .flex_wrap()
                    .justify_end()
                    .gap(chrome_rems(8.))
                    .children(buttons),
            );
        div()
            .id("prompt-backdrop")
            .track_focus(&self.focus)
            .size_full()
            .absolute()
            .top_0()
            .left_0()
            .flex()
            .items_center()
            .justify_center()
            .cursor_default()
            .font_family(SharedString::from(colors.font_family.clone()))
            .bg(rgba(0x00000080))
            .occlude()
            // Escape keeps things as they are; Enter gives the last answer.
            .on_key_down(cx.listener(move |_, event: &KeyDownEvent, _, cx| {
                let answer = match event.keystroke.key.as_str() {
                    "escape" => 0,
                    "enter" => last,
                    _ => return,
                };
                cx.stop_propagation();
                cx.emit(PromptResponse(answer));
            }))
            .child(panel)
            .into_any_element()
    }
}

#[cfg(all(test, feature = "ui-test-support"))]
mod tests {
    // GPUI's glob would replace Rust's `#[test]`.
    use super::{cover, install};
    use gpui_kit::{
        component::WindowExt as _, div, px, AppContext as _, InteractiveElement as _, Modifiers,
        ParentElement as _, PromptLevel, Styled as _, TestAppContext,
    };

    /// mobile-client, Lock Of The Mobile App: both lie outside the view that the
    /// lock replaces.
    #[test]
    fn a_covered_window_neither_shows_nor_answers_dialogs_and_confirmations() {
        let mut app = TestAppContext::single();
        app.update(gpui_kit::init);
        app.update(install);
        let (_, window) = app.add_window_view(|window, cx| {
            let view = cx.new(|_| gpui_kit::Empty);
            gpui_kit::base::Root::new(view, window, cx)
        });
        let mut answer = window.update(|window, cx| {
            window.open_dialog(cx, |dialog, _, _| {
                dialog.child(div().debug_selector(|| "form".into()).size(px(40.)))
            });
            window.prompt(PromptLevel::Info, "Close?", None, &["Cancel", "Close"], cx)
        });
        window.run_until_parked();
        let confirm = window.debug_bounds("prompt-answer-1").expect("the prompt");
        assert!(window.debug_bounds("form").is_some());

        window.update(|window, cx| cover(true, window, cx));
        window.run_until_parked();
        assert!(window.debug_bounds("form").is_none());
        assert!(window.debug_bounds("prompt-answer-1").is_none());
        window.simulate_click(confirm.center(), Modifiers::default());
        window.run_until_parked();
        assert_eq!(answer.try_recv(), Ok(None), "still open");

        window.update(|window, cx| cover(false, window, cx));
        window.run_until_parked();
        assert!(window.debug_bounds("form").is_some());
        window.simulate_click(confirm.center(), Modifiers::default());
        window.run_until_parked();
        assert_eq!(answer.try_recv(), Ok(Some(1)));
    }
}
