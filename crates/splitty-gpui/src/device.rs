//! What the application runs on, where that changes what it offers.
use gpui_kit::{px, App, Global, Pixels, SharedString, Size, Window};
use splitty_client_core::settings::SettingsField;

/// A device without terminals of its own and with one window, such as a tablet.
/// Its workspace shows Screens of hosts only: it offers no local Screen, no
/// other window and no automatic forward, and asks SSH questions in place.
#[derive(Clone)]
pub struct RemoteOnly {
    /// The public half of the key that hosts have to accept, for the user to
    /// copy. `None` while the device has no key.
    pub device_key: Option<SharedString>,
}
impl Global for RemoteOnly {}

pub(crate) fn remote_only(cx: &App) -> bool {
    cx.has_global::<RemoteOnly>()
}

/// The public half of the device's key, where it has one.
pub(crate) fn key(cx: &App) -> Option<SharedString> {
    cx.try_global::<RemoteOnly>()?.device_key.clone()
}

/// The smallest window of such a device that shows the panes side by side. The
/// height keeps phones in landscape out.
const DESKTOP: Size<Pixels> = Size {
    width: px(840.),
    height: px(480.),
};

/// Whether the window shows one pane at a time. A software keyboard covers the
/// window without making it smaller, so it does not count.
pub(crate) fn compact(window: &Window, cx: &App) -> bool {
    let size = window.viewport_size();
    remote_only(cx) && (size.width < DESKTOP.width || size.height < DESKTOP.height)
}

/// Below this height the page beside the software keyboard belongs to its
/// content alone, as on a phone in landscape.
const ROOM_FOR_HEADER: Pixels = px(240.);

/// Whether the software keyboard leaves too little of the window for a header.
pub(crate) fn cramped(window: &Window) -> bool {
    let insets = window.insets();
    leaves_little(
        window.viewport_size().height - insets.safe_area.top,
        insets.ime.bottom,
    )
}

fn leaves_little(height: Pixels, keyboard: Pixels) -> bool {
    keyboard > px(0.) && height - keyboard < ROOM_FOR_HEADER
}

/// Whether a setting changes anything here. Such a device draws no window
/// frame, has nothing behind its window and opens no editor.
pub(crate) fn offers(field: SettingsField, cx: &App) -> bool {
    !remote_only(cx)
        || !matches!(
            field,
            SettingsField::WindowDecoration
                | SettingsField::TitleBarStyle
                | SettingsField::WindowButtons
                | SettingsField::WindowBackdrop
                | SettingsField::BackgroundOpacity
                | SettingsField::EditorFile
                | SettingsField::EditorFolder
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_keyboard_on_a_low_window_takes_the_headers_place() {
        assert!(leaves_little(px(387.), px(261.)), "a phone in landscape");
        assert!(!leaves_little(px(387.), px(0.)), "without its keyboard");
        assert!(!leaves_little(px(867.), px(336.)), "a phone in portrait");
        assert!(!leaves_little(px(776.), px(320.)), "a tablet in landscape");
    }
}
