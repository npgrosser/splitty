//! How a maximized view looks. The tab bar of the group in sight is dyed in
//! the accent color, and one button before its tabs shows which part of the
//! Screen that is, says what is missing and brings it back.
use super::*;
use crate::appearance::mix;
use gpui_kit::component::button::ButtonCustomVariant;
use splitty_client_core::{notifications::Severity, workspace::ProgramState};

/// How much of the accent color the bar takes, in a flat and in a bevel theme.
const DYE: f32 = 0.12;
const BEVEL_DYE: f32 = 0.18;
/// The bar widths below which the button's label is short, and then gone.
const LONG_LABEL: f32 = 640.;
const LABEL: f32 = 400.;

/// A tab bar of the theme's height, dyed where its group is `maximized`.
pub(in crate::workspace) fn tab_bar(appearance: &NativeAppearance, maximized: bool) -> Div {
    let bar = div()
        .relative()
        .flex()
        .items_center()
        .flex_none()
        .h(chrome_rems(appearance.tab_height));
    let border = appearance.tab_bar_border_rgba();
    if !maximized {
        return bar
            .bg(appearance.raised_bg())
            .when_some(border, |bar, color| bar.border_b_1().border_color(color));
    }
    if appearance.bevel.is_some() {
        // The buttons on it keep their gray.
        return bar.bg(rgb(mix(appearance.raised, appearance.accent, BEVEL_DYE)));
    }
    let line = rgb(mix(appearance.raised, appearance.accent, 0.55));
    let dye = div()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .bg(rgb(appearance.accent).alpha(DYE));
    bar.bg(appearance.raised_bg()).child(dye).map(|bar| {
        if border.is_some() {
            bar.border_b_1().border_color(line)
        } else {
            // Inside the bar, which stays as high as it is.
            bar.child(
                div()
                    .absolute()
                    .bottom_0()
                    .left_0()
                    .w_full()
                    .h(px(1.))
                    .bg(line),
            )
        }
    })
}

/// The text of the tabs that are not selected in a dyed bar.
pub(in crate::workspace) fn dyed_tab_text(appearance: &NativeAppearance) -> Rgba {
    rgb(mix(appearance.secondary, appearance.text, 0.4))
}

/// What the button of a maximized view shows.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::workspace) struct Rest {
    picture: Vec<(Part, Area)>,
    /// How many groups the whole layout has.
    groups: usize,
    /// A pane out of sight waits for the user: the title of its tab.
    waiting: Option<String>,
}

/// A rectangle of the picture in whole pixels: left, top, width, height.
type Area = [i32; 4];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    Shown,
    Hidden,
    /// The edge that sets a floating group off from what is behind it.
    Edge,
}

impl Part {
    fn of(shown: bool) -> Self {
        if shown {
            Self::Shown
        } else {
            Self::Hidden
        }
    }
}

/// The size of the picture, and the least a group has in it.
const PICTURE: (i32, i32) = (22, 14);
const SMALLEST: i32 = 3;

impl Rest {
    /// For the bar of group `slot`; none while that is not maximized.
    pub(in crate::workspace) fn of(
        model: &ScreenModel,
        slot: &str,
        waiting: Option<String>,
    ) -> Option<Self> {
        if model.maximized_slot_id() != Some(slot) {
            return None;
        }
        let groups = model.open_groups().len();
        let mut picture = Vec::new();
        let area = [0, 0, PICTURE.0, PICTURE.1];
        tile(model.open_root()?, area, slot, &mut picture);
        let floats = groups > picture.len();
        let tiled = picture.iter().any(|(part, _)| *part == Part::Shown);
        if picture
            .iter()
            .any(|(_, [_, _, width, height])| *width < SMALLEST || *height < SMALLEST)
        {
            // Too many groups for a true picture.
            picture = vec![
                (Part::of(tiled), [0, 0, 12, 14]),
                (Part::Hidden, [13, 0, 9, 6]),
                (Part::Hidden, [13, 7, 9, 7]),
            ];
        }
        if floats {
            picture.push((Part::Edge, [5, 3, 12, 8]));
            picture.push((Part::of(!tiled), [6, 4, 10, 6]));
        }
        Some(Self {
            picture,
            groups,
            waiting,
        })
    }

    /// The label in a bar of this width at zoom 1.
    fn label(&self, width: f32) -> Option<String> {
        let all = match self.groups {
            // A floating group over an empty layout.
            0 | 1 => return (width >= LABEL).then(|| "Show layout".into()),
            2 => "Show both".to_owned(),
            _ if width < LONG_LABEL => "Show all".to_owned(),
            count => format!("Show all {count}"),
        };
        match width {
            width if width < LABEL => None,
            width if width < LONG_LABEL => Some(all),
            _ => Some(format!("{all} groups")),
        }
    }

    /// `key` is the user's binding of the command.
    fn tooltip(&self, key: Option<&str>) -> String {
        let waits = self.waiting.as_ref().map(|title| {
            let title = if title.is_empty() {
                "A terminal"
            } else {
                title
            };
            format!("{title} is waiting. ")
        });
        let key = key.map_or_else(String::new, |key| format!("{key}, "));
        format!(
            "{}Back to the layout ({key}or double-click the tab bar)",
            waits.unwrap_or_default()
        )
    }

    /// The picture, the label and the mark, for a bar of this width at zoom 1.
    fn face(&self, appearance: &NativeAppearance, width: f32, cx: &App) -> Div {
        let hidden = Hsla::from(rgb(appearance.text)).opacity(0.35);
        let picture = self
            .picture
            .iter()
            .map(|(part, [left, top, width, height])| {
                div()
                    .absolute()
                    .left(chrome_rems(*left as f32))
                    .top(chrome_rems(*top as f32))
                    .w(chrome_rems(*width as f32))
                    .h(chrome_rems(*height as f32))
                    .rounded(chrome_rems(appearance.corner(1.)))
                    .bg(match part {
                        Part::Shown => rgb(appearance.accent).into(),
                        Part::Hidden => hidden,
                        Part::Edge => rgb(appearance.surface).into(),
                    })
            });
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(chrome_rems(8.))
            .whitespace_nowrap()
            .text_size(chrome_rems(appearance.tab_font_size))
            .font_weight(FontWeight::MEDIUM)
            .child(
                div()
                    .relative()
                    .flex_none()
                    .w(chrome_rems(PICTURE.0 as f32))
                    .h(chrome_rems(PICTURE.1 as f32))
                    .children(picture),
            )
            .children(self.label(width))
            .when(self.waiting.is_some(), |face| {
                let color = unread::severity_color(Severity::Warning, cx);
                face.child(
                    div()
                        .flex_none()
                        .size(chrome_rems(drawer::PANE_BADGE))
                        .rounded_full()
                        .bg(color)
                        .when(cfg!(all(test, feature = "ui-test-support")), |mark| {
                            mark.debug_selector(|| "group-restore-waiting".into())
                        }),
                )
            })
    }

    /// The button drawn only, as the bar of a Screen that slides out has it.
    pub(in crate::workspace) fn passive(
        &self,
        appearance: &NativeAppearance,
        width: Option<Pixels>,
        cx: &App,
    ) -> Div {
        framed(appearance, div().flex().items_center())
            .edged_or(appearance, Relief::Raised, Sides::ALL, |button| button)
            .child(self.face(appearance, at_zoom_1(appearance, width), cx))
    }
}

/// The button's place, size and colors at rest.
fn framed<E: Styled>(appearance: &NativeAppearance, button: E) -> E {
    let button = button
        .flex_none()
        .h(chrome_rems((appearance.tab_height - 8.).min(24.)))
        .mx(chrome_rems(8.))
        .pl(chrome_rems(7.))
        .pr(chrome_rems(9.))
        .rounded(chrome_rems(appearance.corner(6.)))
        .text_color(rgb(appearance.text));
    if appearance.bevel.is_some() {
        return button.bg(rgb(appearance.raised));
    }
    button
        .bg(rgb(appearance.surface))
        .border_1()
        .border_color(rgb(appearance.accent).alpha(0.55))
}

/// Whether the program in `pane` waits for the user.
pub(in crate::workspace) fn waits_for_user(source: &SourceWorkspace, pane: &str) -> bool {
    let status = source.pane_program_status(pane);
    status.is_some_and(|status| status.state() == ProgramState::Blocked)
}

/// A bar that has not been measured counts as a wide one.
fn at_zoom_1(appearance: &NativeAppearance, width: Option<Pixels>) -> f32 {
    width.map_or(f32::MAX, |width| {
        f32::from(width) / appearance.zoom.window_scale()
    })
}

/// The places of the groups of `node` in `area`, a pixel apart. In sight is
/// group `slot`.
fn tile(node: &LayoutNode, area: Area, slot: &str, out: &mut Vec<(Part, Area)>) {
    let [left, top, width, height] = area;
    match node {
        LayoutNode::Slot { id, pane_ids, .. } => {
            if !pane_ids.is_empty() {
                out.push((Part::of(id.as_str() == slot), area));
            }
        }
        LayoutNode::Split {
            axis,
            children,
            sizes,
            ..
        } => {
            let across = *axis == Axis::Horizontal;
            let length = if across { width } else { height };
            let last = children.len().saturating_sub(1);
            let sizes: Vec<f64> = (0..=last)
                .map(|index| {
                    let size = sizes.get(index).copied();
                    size.filter(|size| size.is_finite() && *size > 0.)
                        .unwrap_or(1.)
                })
                .collect();
            let room = f64::from(length) - last as f64;
            let sum: f64 = sizes.iter().sum();
            let mut at = 0;
            for (index, child) in children.iter().enumerate() {
                let part = if index == last {
                    length - at
                } else {
                    (room * sizes[index] / sum).round() as i32
                };
                let area = if across {
                    [left + at, top, part, height]
                } else {
                    [left, top + at, width, part]
                };
                tile(child, area, slot, out);
                at += part + 1;
            }
        }
    }
}

impl Workspace {
    /// What the button of a maximized group says, on the Screen in sight.
    fn rest(&self, slot: &str) -> Option<Rest> {
        let source = self.selected_model()?;
        Rest::of(source.shown()?, slot, self.waits_out_of_sight())
    }

    /// The title of a pane that waits for the user where a maximized view
    /// hides it.
    pub(in crate::workspace) fn waits_out_of_sight(&self) -> Option<String> {
        let source = self.selected_model()?;
        source.maximized_slot_id()?;
        let screen = source.snapshot()?;
        let waiting = screen.panes_in_layout_order().find(|pane| {
            waits_for_user(source, pane.as_str()) && !source.is_displayed_pane(pane.as_str())
        })?;
        let title = screen.panes.get(&waiting)?.title.clone();
        Some(title.unwrap_or_default())
    }

    /// The button before the tabs of a maximized group; none in other bars.
    pub(in crate::workspace) fn render_restore(
        &self,
        slot: &LayoutKey,
        selected: Option<&str>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let rest = self.rest(slot.node_id())?;
        let (_, disabled) = self.group_target(slot.node_id(), selected);
        let appearance = &self.appearance;
        // The view fills the layout area, whose width is known at once.
        let width = self.float_viewport.map(|area| area.size.width);
        let face = rest.face(appearance, at_zoom_1(appearance, width), cx);
        let key = crate::keys::label(KeyCommand::MaximizePane, cx);
        let fill = |amount| -> Hsla {
            if appearance.bevel.is_some() {
                rgb(appearance.raised).into()
            } else {
                rgb(mix(appearance.surface, appearance.accent, amount)).into()
            }
        };
        let colors = ButtonCustomVariant::new(cx)
            .color(rgb(appearance.accent).into())
            .foreground(rgb(appearance.text).into())
            .hover(fill(0.18))
            .active(fill(0.28));
        let bar = slot.clone();
        let button = Button::new(SharedString::from(format!(
            "group-restore-{}",
            slot.node_id()
        )))
        .debug_selector(|| "group-restore-button".into())
        .accessibility_label("Restore layout")
        .tooltip(rest.tooltip(key.as_deref()))
        .custom(colors)
        .focus_ring(focus_visible(cx))
        .disabled(disabled)
        .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
            this.click_restore(&bar, event.click_count(), window, cx);
        }));
        let button = framed(appearance, button)
            .when(disabled, |button| button.opacity(0.5))
            .child(face);
        let begins = self.group_motion.as_ref().and_then(GroupMotion::begins);
        Some(match begins {
            Some(progress) => {
                let fades = div().flex_none().opacity(progress);
                fades.child(button).into_any_element()
            }
            None => button.into_any_element(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{tile, Area, Part, Rest};
    use splitty_client_core::workspace::LayoutNode;

    fn layout(value: serde_json::Value) -> LayoutNode {
        serde_json::from_value(value).unwrap()
    }

    fn group(id: &str) -> serde_json::Value {
        serde_json::json!({"type":"slot","id":id,"paneIds":[format!("p-{id}")]})
    }

    fn tiles(root: &LayoutNode, slot: &str) -> Vec<(Part, Area)> {
        let mut out = Vec::new();
        tile(root, [0, 0, 22, 14], slot, &mut out);
        out
    }

    #[test]
    fn the_picture_has_the_places_of_the_layout_in_whole_pixels() {
        let root = layout(serde_json::json!({
            "type":"split","id":"root","axis":"horizontal","sizes":[0.55,0.45],"children":[
                group("a"),
                {"type":"split","id":"right","axis":"vertical","sizes":[0.5,0.5],
                    "children":[group("b"), group("c")]}
            ]
        }));
        assert_eq!(
            tiles(&root, "b"),
            [
                (Part::Hidden, [0, 0, 12, 14]),
                (Part::Shown, [13, 0, 9, 7]),
                (Part::Hidden, [13, 8, 9, 6]),
            ]
        );
        // One group fills it, and an empty one is nothing.
        let whole = [(Part::Shown, [0, 0, 22, 14])];
        assert_eq!(tiles(&layout(group("a")), "a"), whole);
        let empty = layout(serde_json::json!({"type":"slot","id":"a","paneIds":[]}));
        assert_eq!(tiles(&empty, "a"), []);
    }

    #[test]
    fn the_label_says_what_is_missing_and_gives_way_in_a_narrow_bar() {
        let label = |groups, width| {
            let rest = Rest {
                picture: Vec::new(),
                groups,
                waiting: None,
            };
            rest.label(width).unwrap_or_default()
        };
        assert_eq!(label(3, 640.), "Show all 3 groups");
        assert_eq!(label(3, 639.), "Show all");
        assert_eq!(label(3, 400.), "Show all");
        assert_eq!(label(3, 399.), "");
        assert_eq!(label(2, 900.), "Show both groups");
        assert_eq!(label(2, 500.), "Show both");
        assert_eq!(label(1, 900.), "Show layout");
    }

    #[test]
    fn the_tooltip_names_the_key_and_who_waits() {
        let mut rest = Rest {
            picture: Vec::new(),
            groups: 3,
            waiting: None,
        };
        assert_eq!(
            rest.tooltip(Some("Alt+M")),
            "Back to the layout (Alt+M, or double-click the tab bar)"
        );
        rest.waiting = Some("agent: docs".into());
        assert_eq!(
            rest.tooltip(None),
            "agent: docs is waiting. Back to the layout (or double-click the tab bar)"
        );
    }
}
