//! Dragging within a document.
//!
//! The engine would hand what the user drags to the whole system, files that
//! the document has made included. Here the window carries it instead, and only
//! the document can take it. The engine takes no other drop either: in visual
//! hosting it hears of one from the window alone.
use super::*;
use ::windows::Win32::{
    Foundation::POINT,
    System::{
        Com::{CoCreateInstance, IDataObject, CLSCTX_INPROC_SERVER},
        Ole::DROPEFFECT,
    },
    UI::{
        Shell::{CLSID_DragDropHelper, IDropTargetHelper},
        WindowsAndMessaging::GetCursorPos,
    },
};

/// Something that the user drags. The drag ends when this is dropped.
pub(super) struct Drag {
    target: ICoreWebView2CompositionController5,
    window: HWND,
    content: IDataObject,
    /// What may become of it, as the system's `DROPEFFECT` flags.
    allowed: u32,
    /// Tells the engine that the drag has ended.
    end: ICoreWebView2Deferral,
    /// Shows the picture that the engine has made of it.
    picture: Option<IDropTargetHelper>,
    /// Whether it is over the document.
    is_inside: Cell<bool>,
    is_welcome: Cell<bool>,
}

impl Drag {
    pub(super) fn begin(
        target: ICoreWebView2CompositionController5,
        window: HWND,
        args: &ICoreWebView2DragStartingEventArgs,
    ) -> WinResult<Self> {
        let mut allowed = 0;
        // SAFETY: called on the window's thread, as all of this.
        unsafe {
            args.AllowedDropEffects(&mut allowed)?;
            Ok(Self {
                target,
                window,
                content: args.Data()?,
                allowed,
                end: args.GetDeferral()?,
                picture: CoCreateInstance(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER).ok(),
                is_inside: Cell::new(false),
                is_welcome: Cell::new(false),
            })
        }
    }

    /// Whether the document would take it where it is.
    pub(super) fn is_welcome(&self) -> bool {
        self.is_welcome.get()
    }

    /// Goes with the pointer, which reaches the document or is elsewhere.
    pub(super) fn follow(&self, input: &ViewMouse, is_inside: bool) {
        if !is_inside {
            return self.leave();
        }
        let ViewMouse { keys, position, .. } = *input;
        let mut effect = self.allowed;
        let was_inside = self.is_inside.replace(true);
        unsafe {
            let known = if was_inside {
                self.target.DragOver(keys, position, &mut effect)
            } else {
                self.target
                    .DragEnter(&self.content, keys, position, &mut effect)
            };
            self.is_welcome.set(known.is_ok() && effect != 0);
            if let (Some(picture), Some(pointer)) = (&self.picture, pointer()) {
                let _ = if was_inside {
                    picture.DragOver(&pointer, DROPEFFECT(effect))
                } else {
                    picture.DragEnter(self.window, &self.content, &pointer, DROPEFFECT(effect))
                };
            }
        }
    }

    /// Lets go over the document, which decides itself whether to take it.
    pub(super) fn let_go(&self, input: &ViewMouse) {
        self.is_inside.set(false);
        let mut effect = self.allowed;
        unsafe {
            if let (Some(picture), Some(pointer)) = (&self.picture, pointer()) {
                let _ = picture.Drop(&self.content, &pointer, DROPEFFECT(effect));
            }
            let _ = self
                .target
                .Drop(&self.content, input.keys, input.position, &mut effect);
        }
    }

    fn leave(&self) {
        self.is_welcome.set(false);
        if self.is_inside.take() {
            unsafe {
                if let Some(picture) = &self.picture {
                    let _ = picture.DragLeave();
                }
                let _ = self.target.DragLeave();
            }
        }
    }
}

impl Drop for Drag {
    fn drop(&mut self) {
        self.leave();
        let _ = unsafe { self.end.Complete() };
    }
}

/// Where the pointer is on the screen.
fn pointer() -> Option<POINT> {
    let mut position = POINT::default();
    unsafe { GetCursorPos(&mut position) }.ok()?;
    Some(position)
}
