//! Pictures of a window, drawn once more by its own renderer. Nothing of the
//! system and of other windows can be in them.
use std::{cell::RefCell, collections::BTreeMap};

/// What a window shows.
pub struct Picture {
    pub width: u32,
    pub height: u32,
    /// Rows of RGBA from the top. The colors are multiplied with the opacity.
    pub pixels: Vec<u8>,
}

/// Reads the frame back. That waits for the graphics card, so it is left to
/// whoever has asked.
pub type Read<'a> = &'a mut dyn FnMut() -> anyhow::Result<Picture>;
type Answer = Box<dyn FnOnce(Read<'_>)>;

thread_local! {
    /// Who wants one, by the raw handle of the window.
    static ASKED: RefCell<BTreeMap<usize, Answer>> = const { RefCell::new(BTreeMap::new()) };
}

/// Offer the next frame of the window with this raw handle to `answer`, and no
/// more to whoever has asked for one before. Windows are drawn on the main
/// thread, so this belongs there. A window that draws no frame gives no answer.
pub fn take_picture(window: usize, answer: impl FnOnce(Read<'_>) + 'static) {
    ASKED.with_borrow_mut(|asked| asked.insert(window, Box::new(answer)));
}

/// Offer this window's frame to whoever has asked for it.
pub(crate) fn answer(
    window: usize,
    mut read: impl FnMut() -> anyhow::Result<(u32, u32, Vec<u8>)>,
) {
    let Some(answer) = ASKED.with_borrow_mut(|asked| asked.remove(&window)) else {
        return;
    };
    answer(&mut || {
        let (width, height, pixels) = read()?;
        Ok(Picture {
            width,
            height,
            pixels,
        })
    });
}
