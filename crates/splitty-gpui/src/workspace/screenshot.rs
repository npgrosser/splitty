//! Screenshots: what this window draws, as a picture for the clipboard or a
//! file. Its own renderer draws the next frame once more for that.
//! Nothing of other programs can be in it, and the system is not asked.
use super::picture::{take, Take, Taken};
use super::*;
use futures::FutureExt as _;
use std::io::Cursor;
use time::{macros::format_description, OffsetDateTime};
use tokio::sync::oneshot;

/// A window that is not drawn gives no picture, such as a minimized one.
const DRAWS: Duration = Duration::from_secs(2);
const NOT_DRAWN: &str = "The window is not drawn now, so there is no picture of it";
const NOT_SHOWN: &str = "This pane is not in view, so there is no picture of it";
const GONE: &str = "The window is gone";
const NO_FRAMES: &str = "Splitty cannot take screenshots on this system yet";
const NO_COPIES: &str =
    "On this system Splitty can only save a screenshot as a file, not copy it to the clipboard";

/// Why this system cannot do what a command asks for.
pub(super) fn lacks(command: KeyCommand) -> Option<&'static str> {
    let copies = match command {
        KeyCommand::CopyWindowScreenshot | KeyCommand::CopyPaneScreenshot => true,
        KeyCommand::SaveWindowScreenshot | KeyCommand::SavePaneScreenshot => false,
        _ => return None,
    };
    if !cfg!(any(windows, target_os = "linux")) {
        return Some(NO_FRAMES);
    }
    (copies && !Take::Copy.works()).then_some(NO_COPIES)
}

/// What a file is called at first, with the time so that none replaces another.
fn name() -> String {
    let now = splitty_client_core::agent::local_time(OffsetDateTime::now_utc());
    let form = format_description!("[year]-[month]-[day]-[hour][minute][second]");
    format!("splitty-{}", now.format(form).unwrap_or_default())
}

/// Rows of RGBA from the top. The colors are multiplied with the opacity.
struct Frame {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}

impl Frame {
    /// A part of it as PNG. Behind it is this color, since what the window lets
    /// through is not part of it.
    fn cut(&self, part: Bounds<f32>, behind: u32) -> Option<Vec<u8>> {
        let within = |at: f32, most: u32| (at.round().max(0.) as u32).min(most);
        let left = within(part.left(), self.width);
        let top = within(part.top(), self.height);
        let width = within(part.right(), self.width).checked_sub(left)?;
        let height = within(part.bottom(), self.height).checked_sub(top)?;
        let [_, behind @ ..] = behind.to_be_bytes();
        let picture = image::RgbImage::from_fn(width, height, |x, y| {
            let at = ((top + y) as usize * self.width as usize + (left + x) as usize) * 4;
            let its = &self.pixels[at..at + 4];
            let open = u32::from(255 - its[3]);
            let color = |i: usize| its[i].saturating_add((u32::from(behind[i]) * open / 255) as u8);
            image::Rgb([color(0), color(1), color(2)])
        });
        let mut png = Cursor::new(Vec::new());
        let written = picture.write_to(&mut png, image::ImageFormat::Png);
        written.is_ok().then(|| png.into_inner())
    }
}

/// The frame that this window draws next, with all that has changed by then.
fn next_frame(window: &mut Window, cx: &mut App) -> oneshot::Receiver<Result<Frame, SharedString>> {
    let (answer, frame) = oneshot::channel();
    #[cfg(test)]
    if let Some(tests::Draws(width, height, after)) = cx.try_global() {
        let drawn = tests::colored(*width, *height);
        let after = cx.background_executor().timer(*after);
        let draws = async move {
            after.await;
            let _ = answer.send(Ok(drawn));
        };
        cx.background_spawn(draws).detach();
        return frame;
    }
    let _ = cx;
    window.on_next_frame(move |window, _| {
        window.refresh();
        ask(window, answer);
    });
    frame
}

#[cfg(any(windows, target_os = "linux"))]
fn ask(window: &Window, answer: oneshot::Sender<Result<Frame, SharedString>>) {
    #[cfg(target_os = "linux")]
    use gpui_platform_linux::take_picture;
    #[cfg(windows)]
    use gpui_platform_windows::take_picture;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let handle = HasWindowHandle::window_handle(window).map(|handle| handle.as_raw());
    let its = match handle {
        Ok(RawWindowHandle::Win32(handle)) => handle.hwnd.get() as usize,
        Ok(RawWindowHandle::Xcb(handle)) => handle.window.get() as usize,
        Ok(RawWindowHandle::Wayland(handle)) => handle.surface.as_ptr() as usize,
        _ => return,
    };
    take_picture(its, move |picture| {
        let frame = picture.map(|picture| Frame {
            width: picture.width,
            height: picture.height,
            pixels: picture.pixels,
        });
        let _ = answer.send(frame.map_err(|error| error.to_string().into()));
    });
}

#[cfg(not(any(windows, target_os = "linux")))]
fn ask(_: &Window, answer: oneshot::Sender<Result<Frame, SharedString>>) {
    let _ = answer.send(Err(NO_FRAMES.into()));
}

impl Workspace {
    /// The next frame as PNG: this pane, or the whole window.
    pub(super) fn screenshot(
        &mut self,
        of: Option<PaneKey>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<Result<Vec<u8>, SharedString>> {
        self.forget_screenshot(cx);
        cx.notify();
        let frame = next_frame(window, cx);
        let late = cx.background_executor().timer(DRAWS);
        cx.spawn_in(window, async move |this, cx| {
            let frame = tokio::select! {
                frame = frame => frame.ok(),
                () = late => None,
            };
            let place = this.update_in(cx, |this, window, cx| {
                cx.notify();
                (
                    this.place_in_frame(of.as_ref(), window),
                    this.appearance.surface,
                )
            });
            let (place, behind) = place.map_err(|_| GONE)?;
            let (frame, place) = (frame.ok_or(NOT_DRAWN)??, place.ok_or(NOT_SHOWN)?);
            let png = cx.background_spawn(async move { frame.cut(place, behind) });
            png.await.ok_or_else(|| NOT_SHOWN.into())
        })
    }

    /// In pixels of the screen. None for a pane that is not in view.
    fn place_in_frame(&self, of: Option<&PaneKey>, window: &Window) -> Option<Bounds<f32>> {
        let place = match of {
            None => {
                // Around it is its shadow, where the application draws that.
                let shadow = window.client_inset().unwrap_or_default();
                let tiling = match window.window_decorations() {
                    Decorations::Server => Tiling::tiled(),
                    Decorations::Client { tiling } => tiling,
                };
                let side = |is_tiled: bool| if is_tiled { px(0.) } else { shadow };
                let room = window.viewport_size();
                let (left, top) = (side(tiling.left), side(tiling.top));
                Bounds::from_corners(
                    point(left, top),
                    point(
                        room.width - side(tiling.right),
                        room.height - side(tiling.bottom),
                    ),
                )
            }
            Some(pane) => {
                let model = self.selected_model()?;
                let its = model.pane_key(pane.pane_id());
                let is_shown = self.destination == Destination::Screens
                    && self.template_dialog.is_none()
                    && its == *pane
                    && model
                        .displayed_panes()
                        .iter()
                        .any(|it| it == pane.pane_id());
                let slot = model.slot_for(pane.pane_id()).filter(|_| is_shown)?;
                let slot = self.current_layout_key(slot)?;
                slot_body(*self.slot_bounds.get(&slot)?, self.tab_header_height())?
            }
        };
        let scale = window.scale_factor();
        Some(place.map(|side| f32::from(side) * scale))
    }

    /// Carry out one of the commands for screenshots. It ends once the picture
    /// is where it belongs, or the user has left the dialog. None for any other
    /// command.
    pub(super) fn take_screenshot(
        &mut self,
        command: KeyCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Task<Result<(String, bool), SharedString>>> {
        let (is_pane, what) = match command {
            KeyCommand::CopyWindowScreenshot => (false, Take::Copy),
            KeyCommand::SaveWindowScreenshot => (false, Take::Save),
            KeyCommand::CopyPaneScreenshot => (true, Take::Copy),
            KeyCommand::SavePaneScreenshot => (true, Take::Save),
            _ => return None,
        };
        let focused = self.selected_model().and_then(|model| {
            let pane = model.focused_pane()?;
            Some(model.pane_key(pane))
        });
        let picture = match (lacks(command), focused) {
            (Some(why), _) => Task::ready(Err(why.into())),
            (None, None) if is_pane => Task::ready(Err("No pane has the focus".into())),
            (None, focused) => self.screenshot(focused.filter(|_| is_pane), window, cx),
        };
        Some(cx.spawn(async move |this, cx| {
            let taken = match picture.await {
                Ok(png) => {
                    let file = Task::ready(Some(Arc::new(png))).shared();
                    cx.update(|cx| take(name(), file, what, cx)).await
                }
                Err(why) => Some(Taken::Failed(why.into())),
            };
            let told = match &taken {
                Some(Taken::Copied) => Ok(("The screenshot is in the clipboard".into(), true)),
                Some(Taken::Saved(to)) => {
                    Ok((format!("The screenshot is in {}", to.display()), true))
                }
                Some(Taken::Failed(why)) => Err(why.clone().into()),
                None => Ok(("The user has left the dialog".into(), false)),
            };
            if let Some(taken) = taken {
                let _ = this.update(cx, |this, cx| this.note_screenshot(taken, cx));
            }
            told
        }))
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::Frame;
    use gpui_kit::{point, size, Bounds, Global};
    use std::time::Duration;

    /// A window in a test draws nothing. With this it has a frame of this width
    /// and height after such a while, red on the left and nothing on the right.
    pub struct Draws(pub u32, pub u32, pub Duration);
    impl Global for Draws {}

    pub(super) fn colored(width: u32, height: u32) -> Frame {
        let color = |x: u32| {
            if x < width / 2 {
                [200, 0, 0, 255]
            } else {
                [0; 4]
            }
        };
        let rows = (0..height).flat_map(|_| (0..width).flat_map(color));
        Frame {
            width,
            height,
            pixels: rows.collect(),
        }
    }

    #[test]
    fn a_part_of_a_frame_has_the_color_of_the_window_behind_it() {
        let frame = colored(10, 4);
        let part = |x: f32, y: f32, width: f32, height: f32| {
            let png = frame.cut(Bounds::new(point(x, y), size(width, height)), 0x102030)?;
            Some(image::load_from_memory(&png).unwrap().to_rgb8())
        };
        let picture = part(4., 1., 2., 2.).unwrap();
        assert_eq!(picture.dimensions(), (2, 2));
        assert_eq!(picture.get_pixel(0, 0).0, [200, 0, 0]);
        assert_eq!(picture.get_pixel(1, 1).0, [0x10, 0x20, 0x30]);
        // What reaches over the edge is not there.
        assert_eq!(part(8., 0., 9., 9.).unwrap().dimensions(), (2, 4));
        assert!(part(20., 0., 5., 5.).is_none());
    }
}
