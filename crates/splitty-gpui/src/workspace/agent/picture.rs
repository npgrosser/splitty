//! The chat holds small previews, so the picture itself comes from the agent's
//! host while the preview is on display.
use super::*;
use crate::workspace::picture::{natural, Shows, Viewer, FADE};
use futures::{future::Shared, FutureExt as _};
use gpui_kit::{RenderImage, Size};
use std::collections::VecDeque;

/// Where the full size of a picture comes from.
#[derive(Clone)]
pub(super) enum Source {
    /// Entry and key of a thumbnail in the history.
    History(String, String),
    /// Key of a picture in the draft.
    Draft(String),
    /// A message on its way. Nothing larger than its preview is left.
    Preview,
}

type File = Shared<Task<Option<Arc<Vec<u8>>>>>;

/// Pictures that were opened, and those on their way. The files are small
/// next to what they decode to.
#[derive(Default)]
pub(super) struct Files {
    files: VecDeque<(String, File)>,
    /// The pointer rests on a thumbnail.
    rest: Option<Task<()>>,
}

const KEPT: usize = 24 * 1024 * 1024;
const REST: Duration = Duration::from_millis(150);
const AHEAD: usize = 2;

impl Files {
    /// Drops what did not arrive, and the oldest ones beyond the limit.
    fn trim(&mut self) {
        let mut room = KEPT;
        self.files.retain(|(_, file)| match file.peek() {
            Some(None) => false,
            Some(Some(bytes)) => match room.checked_sub(bytes.len()) {
                Some(rest) => {
                    room = rest;
                    true
                }
                None => false,
            },
            None => true,
        });
    }
}

impl Panel {
    /// The file of a picture in the history, from the last time or from the
    /// agent's host.
    fn picture_file(&mut self, entry: String, key: String, cx: &mut Context<Self>) -> Option<File> {
        self.picture_files.trim();
        let digest = key.split('-').next()?.to_owned();
        let files = &mut self.picture_files.files;
        if let Some(at) = files.iter().position(|(known, _)| *known == digest) {
            let found = files.remove(at)?;
            let file = found.1.clone();
            files.push_front(found);
            return Some(file);
        }
        let (answer, picture) = tokio::sync::oneshot::channel();
        let request = Request::Picture(entry, key, answer);
        if !self.frame.pictures || self.requests.try_send(request).is_err() {
            return None;
        }
        let file = cx
            .background_spawn(async move { picture.await.ok()??.bytes().map(Arc::new) })
            .shared();
        // It arrives, or is known to be lost, also when nobody waits any more.
        let arrival = file.clone();
        cx.spawn(async move |panel, cx| {
            arrival.await;
            let _ = panel.update(cx, |panel, _| panel.picture_files.trim());
        })
        .detach();
        self.picture_files.files.push_front((digest, file.clone()));
        Some(file)
    }

    /// A pointer that rests on a thumbnail is about to open it.
    pub(super) fn expect_picture(&mut self, source: &Source, rests: bool, cx: &mut Context<Self>) {
        self.picture_files.rest = None;
        let Source::History(entry, key) = source else {
            return;
        };
        if rests {
            let (entry, key) = (entry.clone(), key.clone());
            self.picture_files.rest = Some(cx.spawn(async move |panel, cx| {
                cx.background_executor().timer(REST).await;
                let _ = panel.update(cx, |panel, cx| {
                    let files = &panel.picture_files.files;
                    let coming = files.iter().filter(|(_, file)| file.peek().is_none());
                    // Guesses do not queue up in front of a click.
                    if coming.count() < AHEAD {
                        panel.picture_file(entry, key, cx);
                    }
                });
            }));
        }
    }

    pub(super) fn open_picture(
        &mut self,
        image: Arc<RenderImage>,
        full: Option<(u32, u32)>,
        source: Source,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_picture(window, cx);
        let bytes = match source {
            Source::Preview => None,
            Source::Draft(key) => self
                .draft_file(&key)
                .map(|bytes| Task::ready(Some(Arc::new(bytes))).shared()),
            Source::History(entry, key) => self.picture_file(entry, key, cx),
        };
        let loading = bytes.is_some();
        let sized = full.is_some();
        let natural_size = match full {
            Some((width, height)) => {
                let side = |side: u32| (side as f32 / window.scale_factor()).max(0.1);
                Size {
                    width: side(width),
                    height: side(height),
                }
            }
            // An older host does not tell the size. Whatever was made smaller
            // for the history fills the window.
            None => {
                let size = natural(&image, window);
                let pixels = image.size(0);
                let reduced = loading && pixels.width.0.max(pixels.height.0) > 100;
                size.map(|side| if reduced { side * 8. } else { side })
            }
        };
        let load = bytes.map(|bytes| {
            cx.spawn_in(window, async move |panel, cx| {
                let full = cx
                    .background_spawn(async move { media::full(&bytes.await?) })
                    .await;
                let _ = panel.update_in(cx, |panel, window, cx| {
                    let Some(viewer) = &mut panel.viewer else {
                        return;
                    };
                    viewer.note = full.is_none().then_some("Preview only");
                    viewer.loading = false;
                    if let Some(full) = full {
                        // At its known size the preview already had its place.
                        if !sized {
                            viewer.view.replace(natural(&full, window));
                        }
                        viewer.sharpen(full);
                    }
                    cx.notify();
                });
                cx.background_executor().timer(FADE).await;
                let _ = panel.update(cx, |panel, cx| {
                    if let Some(viewer) = &mut panel.viewer {
                        viewer.settle();
                        cx.notify();
                    }
                });
            })
        });
        let mut viewer = Viewer::new(image, natural_size, window);
        viewer.loading = loading;
        viewer.note = (!loading).then_some("Preview only");
        self.viewer = Some(viewer);
        self.picture_load = load;
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// The picture covers the window, so it does not stay when the keyboard
    /// goes to another part of it.
    pub(super) fn leave_picture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if window.is_window_active() && !self.has_focus(window, cx) {
            self.close_picture(window, cx);
        }
    }

    #[cfg(all(test, feature = "ui-test-support"))]
    pub(in crate::workspace) fn forget_pictures(&mut self) {
        self.picture_files = Files::default();
    }

    #[cfg(all(test, feature = "ui-test-support"))]
    pub(in crate::workspace) fn picture_state(&self) -> Option<(f32, Option<&'static str>)> {
        let note = |v: &Viewer| if v.loading { Some("Loading") } else { v.note };
        self.viewer.as_ref().map(|v| (v.view.scale(), note(v)))
    }
}

impl Shows for Panel {
    fn viewer(&mut self) -> Option<&mut Viewer> {
        self.viewer.as_mut()
    }

    fn close_picture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(viewer) = self.viewer.take() else {
            return;
        };
        self.picture_load = None;
        if viewer.own {
            cx.drop_image(viewer.image, Some(window));
        }
        // Words that were being written keep the keyboard, also when the agent
        // has asked something meanwhile.
        if self.has_focus(window, cx) && !self.draft.read(cx).value().is_empty() {
            self.focus_draft(window, cx);
        }
        self.refocus = true;
        cx.notify();
    }
}
