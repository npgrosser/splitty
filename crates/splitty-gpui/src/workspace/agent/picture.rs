//! The chat holds small previews, so the picture itself comes from the agent's
//! host while the preview is on display.
use super::*;
use crate::workspace::picture::{natural, Shows, Viewer};
use gpui_kit::{RenderImage, Size};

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

impl Panel {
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
            Source::Draft(key) => self.draft_file(&key).map(|bytes| Task::ready(Some(bytes))),
            Source::History(entry, key) => {
                let (answer, picture) = tokio::sync::oneshot::channel();
                let request = Request::Picture(entry, key, answer);
                (self.frame.pictures && self.requests.try_send(request).is_ok())
                    .then(|| cx.background_spawn(async move { picture.await.ok()??.bytes() }))
            }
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
                let reduced = loading && size.width.max(size.height) > 100.;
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
                    if let Some(full) = full {
                        // At its known size the preview already had its place.
                        if !sized {
                            viewer.view.replace(natural(&full, window));
                        }
                        viewer.image = full;
                        viewer.own = true;
                    }
                    cx.notify();
                });
            })
        });
        let mut viewer = Viewer::new(image, natural_size, window);
        viewer.note = Some(if loading {
            "Loading…"
        } else {
            "Preview only"
        });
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
    pub(in crate::workspace) fn picture_state(&self) -> Option<(f32, Option<&'static str>)> {
        self.viewer.as_ref().map(|v| (v.view.scale(), v.note))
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
