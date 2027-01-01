//! Who uses the Screens of this app from another device: a mark at each Screen,
//! a line once somebody was here, and a word before the app ends under them.
use super::hosts::display;
use super::*;
use splitty_client_core::agent::local_time;
use splitty_client_core::workspace::DepartedDevice;

/// The visit that the user has put away, for all windows.
struct PutAway(DepartedDevice);
impl Global for PutAway {}

/// The names as one phrase.
fn together(names: &[&str]) -> String {
    let names: Vec<_> = names.iter().map(|name| display(name)).collect();
    match names.split_last() {
        Some((last, [])) => last.clone(),
        Some((last, others)) => format!("{} and {last}", others.join(", ")),
        None => String::new(),
    }
}

/// When a device left, on the clock of this computer.
fn left_at(left: &DepartedDevice) -> Option<String> {
    let seconds = i64::try_from(left.until / 1000).ok()?;
    let at = time::OffsetDateTime::from_unix_timestamp(seconds).ok()?;
    let (at, now) = (local_time(at), local_time(time::OffsetDateTime::now_utc()));
    let clock = agent::clock(at);
    Some(match at.date() == now.date() {
        true => clock,
        false => format!("{} {clock}", at.date()),
    })
}

impl Workspace {
    /// What the end of the app means for the devices that use it.
    pub(super) fn devices_lose(&self) -> Option<String> {
        let devices = self.model.as_ref()?.devices_at_work();
        let use_them = match devices.len() {
            0 => return None,
            1 => "is using",
            _ => "are using",
        };
        Some(format!(
            "{} {use_them} Screens of this app and will lose them.",
            together(&devices)
        ))
    }

    /// Which devices have a Screen open. It stands where the state of a host's
    /// Screen stands.
    pub(super) fn render_device_mark(&self, key: &ScreenKey, color: Hsla) -> Option<Stateful<Div>> {
        let model = self.model.as_ref()?;
        let devices = model.devices_on(key);
        let first = devices.first()?;
        let label = match devices.len() {
            1 => display(first),
            count => format!("{} +{}", display(first), count - 1),
        };
        let told = format!("Open on {} as well", together(&devices));
        let selector = format!("drawer-devices-{key}-{label}");
        let mut mark = div();
        // All that is missing in the row is taken from here, down to the icon.
        mark.style().flex_shrink = Some(1e6);
        Some(
            mark.id(SharedString::from(format!("drawer-devices-{key}")))
                .debug_selector(move || selector.clone())
                .min_w(chrome_rems(12.))
                .max_w(chrome_rems(96.))
                .overflow_hidden()
                .flex()
                .items_center()
                .gap_1()
                .text_size(chrome_rems(drawer::NOTE_TEXT))
                .font_weight(FontWeight::MEDIUM)
                .text_color(color)
                .child(
                    Icon::new(IconName::MonitorSmartphone)
                        .flex_none()
                        .size(chrome_rems(12.)),
                )
                .child(div().min_w_0().truncate().child(label))
                .tooltip(move |window, cx| {
                    gpui_kit::component::tooltip::Tooltip::new(told.clone()).build(window, cx)
                }),
        )
    }

    /// The device that was here last, until the user has seen it.
    pub(super) fn visit(&self, cx: &App) -> Option<&DepartedDevice> {
        let left = self.model.as_ref()?.departed_device();
        left.filter(|left| {
            cx.try_global::<PutAway>()
                .is_none_or(|seen| seen.0 != **left)
        })
    }

    /// Says so in the line of notices.
    pub(super) fn render_visit(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let left = self.visit(cx)?.clone();
        let name = display(&left.name);
        let said = match left_at(&left) {
            Some(at) => format!("{name} used Screens of this app until {at}"),
            None => format!("{name} used Screens of this app"),
        };
        let put_away = Button::new("put-away-visit")
            .debug_selector(|| "put-away-visit".into())
            .focus_ring(focus_visible(cx))
            .ghost()
            .xsmall()
            .icon(Icon::new(IconName::X))
            .accessibility_label(format!("Put away: {said}"))
            .on_click(cx.listener(move |_, _, _, cx| {
                cx.set_global(PutAway(left.clone()));
                cx.refresh_windows();
            }));
        let note = div()
            .id("device-visit")
            .debug_selector(|| "device-visit".into())
            .min_w_0()
            .flex()
            .items_center()
            .gap_2()
            .text_color(rgb(self.appearance.secondary))
            .child(
                Icon::new(IconName::MonitorSmartphone)
                    .flex_none()
                    .size(chrome_rems(13.)),
            )
            .child(div().min_w_0().truncate().child(said))
            .child(put_away);
        Some(note.into_any_element())
    }
}

#[cfg(all(test, feature = "ui-test-support"))]
mod tests;
