//! Pictures of a window, drawn once more by its own renderer. Nothing of the
//! system and of other windows can be in them.
use std::cell::RefCell;

/// What a window shows.
pub struct Picture {
    pub width: u32,
    pub height: u32,
    /// Rows of RGBA from the top. The colors are multiplied with the opacity.
    pub pixels: Vec<u8>,
}

type Answer = Box<dyn FnOnce(anyhow::Result<Picture>)>;

thread_local! {
    /// Who wants one, by the raw handle of the window.
    static ASKED: RefCell<Vec<(usize, Answer)>> = const { RefCell::new(Vec::new()) };
}

/// Hand the next frame of the window with this raw handle to `answer` as well.
/// Windows are drawn on the main thread, so this belongs there. A window that
/// draws no frame gives no answer.
pub fn take_picture(window: usize, answer: impl FnOnce(anyhow::Result<Picture>) + 'static) {
    ASKED.with_borrow_mut(|asked| asked.push((window, Box::new(answer))));
}

/// Give this window's frame to whoever has asked for it.
pub(crate) fn answer(
    window: usize,
    read: impl FnOnce() -> anyhow::Result<(u32, u32, Vec<u8>)>,
) {
    let mut its: Vec<_> =
        ASKED.with_borrow_mut(|asked| asked.extract_if(.., |(other, _)| *other == window).collect());
    // Whoever has asked more than once wants the last one.
    let Some((_, answer)) = its.pop() else {
        return;
    };
    answer(read().map(|(width, height, pixels)| Picture {
        width,
        height,
        pixels,
    }));
}
