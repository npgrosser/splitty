//! Drags out of a window on Windows. What the window does of it, for paths as
//! well, is in `gpui_platform_windows`.
mod promise;

use super::Promised;
use ::windows::Win32::{
    Foundation::{HWND, POINT},
    Graphics::Gdi::ClientToScreen,
    System::Com::IDataObject,
    UI::WindowsAndMessaging::{GetAncestor, WindowFromPoint, GA_ROOT},
};
use gpui_kit::{App, ExternalDragPayload, FileDragPaths, Pixels, Point, Window};
use gpui_platform_windows::{offer_drag, DragOffer};
use promise::Drag;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::sync::Arc;

struct Offer {
    drag: Arc<Drag>,
    data: IDataObject,
}

impl DragOffer for Offer {
    fn data(&self) -> &IDataObject {
        &self.data
    }

    fn let_go(&self) {
        self.drag.let_go();
    }

    fn ended(&self, was_taken: bool) {
        self.drag.carried(was_taken);
    }
}

pub(super) fn hand_over(
    promised: Arc<Promised>,
    window: &mut Window,
    _: &mut App,
) -> Result<Option<ExternalDragPayload>, String> {
    let window = handle(window).ok_or("The window has no handle for a drag.")?;
    let drag = Arc::new(Drag::new(promised));
    let data = promise::data_object(drag.clone())
        .map_err(|error| format!("Windows does not take the drag: {error}"))?;
    offer_drag(window, Offer { drag, data });
    // Without paths the window asks for what was offered.
    Ok(Some(ExternalDragPayload::Files(FileDragPaths::default())))
}

pub(super) fn is_covered(at: Point<Pixels>, window: &Window) -> bool {
    let Some(handle) = handle(window) else {
        return false;
    };
    let scale = window.scale_factor();
    let mut at = POINT {
        x: (at.x.as_f32() * scale) as i32,
        y: (at.y.as_f32() * scale) as i32,
    };
    // SAFETY: these only look at windows, by handles that can be stale.
    unsafe {
        ClientToScreen(handle, &mut at).as_bool()
            && GetAncestor(WindowFromPoint(at), GA_ROOT) != handle
    }
}

fn handle(window: &Window) -> Option<HWND> {
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(HWND(handle.hwnd.get() as _)),
        _ => None,
    }
}
