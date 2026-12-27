//! The chat holds small previews, so the picture itself comes from the agent's
//! host while the preview is on display.
use super::*;
use crate::workspace::picture::{natural, take, File, Shows, Take, Taken, Viewer, FADE};
use futures::FutureExt as _;
use gpui_kit::Size;
use std::collections::VecDeque;

/// Where the full size of a picture comes from.
#[derive(Clone, PartialEq)]
pub(super) enum Source {
    /// Entry and key of a thumbnail in the history.
    History(String, String),
    /// Key of a picture in the draft.
    Draft(String),
    /// A message on its way. Nothing larger than its preview is left.
    Preview,
}

impl Source {
    /// A name for the file, without its extension. A history knows none.
    fn name(&self) -> String {
        let key = match self {
            Source::History(_, key) | Source::Draft(key) => digest(key),
            Source::Preview => "",
        };
        let own: String = key.chars().filter(char::is_ascii_alphanumeric).collect();
        format!("picture-{}", own.get(..8).unwrap_or(&own))
    }
}

/// A picture as the chat shows it.
#[derive(Clone)]
pub(super) struct Shown {
    pub preview: media::Preview,
    pub source: Source,
    /// How many of the same picture come before it in the same message.
    nth: usize,
}

/// The picture itself. Its preview is another one as soon as the history has
/// room for less of each.
fn digest(key: &str) -> &str {
    key.split_once('-').map_or(key, |(digest, _)| digest)
}

impl Shown {
    pub fn new(preview: media::Preview, source: Source) -> Self {
        Self {
            preview,
            source,
            nth: 0,
        }
    }

    /// The same as this one, with its place after all that are on display.
    pub fn after(mut self, all: &[Shown]) -> Self {
        self.nth = all.iter().filter(|shown| shown.alike(&self)).count();
        self
    }

    fn alike(&self, other: &Shown) -> bool {
        match (&self.source, &other.source) {
            (Source::History(entry, key), Source::History(other, twin)) => {
                entry == other && digest(key) == digest(twin)
            }
            (source, other_source) => {
                source == other_source && self.preview.key == other.preview.key
            }
        }
    }
}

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
        let digest = digest(&key).to_owned();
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

    fn source_file(&mut self, source: Source, cx: &mut Context<Self>) -> Option<File> {
        match source {
            Source::Preview => None,
            Source::Draft(key) => self
                .draft_file(&key)
                .map(|bytes| Task::ready(Some(Arc::new(bytes))).shared()),
            Source::History(entry, key) => self.picture_file(entry, key, cx),
        }
    }

    /// The picture itself can be had, not only its preview.
    pub(super) fn has_source(&self, source: &Source) -> bool {
        match source {
            Source::Preview => false,
            Source::Draft(_) => true,
            Source::History(..) => self.frame.pictures,
        }
    }

    /// Saves or copies a picture of the chat without opening it.
    pub(super) fn take_shown(&mut self, source: &Source, what: Take, cx: &mut Context<Self>) {
        let Some(file) = self.source_file(source.clone(), cx) else {
            let reason = "The host does not send this picture now".to_owned();
            return self.picture_taken(Taken::Failed(reason), cx);
        };
        let work = take(source.name(), file, what, cx);
        cx.spawn(async move |panel, cx| {
            if let Some(taken) = work.await {
                let _ = panel.update(cx, |panel, cx| panel.picture_taken(taken, cx));
            }
        })
        .detach();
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

    /// The pictures to leaf through from the open one, and its place in them:
    /// those of the draft, or those that the chat has on display.
    fn beside_picture(&self) -> Option<(usize, Vec<Shown>)> {
        let open = self.open_picture.as_ref()?;
        let all = match open.source {
            Source::Draft(_) => {
                let photos = self.draft_images().into_iter();
                let shown = photos.map(|(_, photo)| {
                    let source = Source::Draft(photo.preview.key.clone());
                    Shown::new(photo.preview.clone(), source)
                });
                shown.collect()
            }
            _ => self.shown_pictures.borrow().clone(),
        };
        let same = |shown: &Shown| shown.nth == open.nth && shown.alike(open);
        let at = all.iter().position(same)?;
        Some((at, all))
    }

    pub(super) fn open_picture(
        &mut self,
        shown: Shown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_picture(window, cx);
        self.open_picture = Some(shown.clone());
        let (image, full, source) = (shown.preview.image, shown.preview.full, shown.source);
        let bytes = self.source_file(source, cx);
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

    /// The entry of the open picture and which of its equals it is.
    #[cfg(all(test, feature = "ui-test-support"))]
    pub(in crate::workspace) fn picture_on_display(&self) -> Option<(String, usize)> {
        let open = self.open_picture.as_ref()?;
        match &open.source {
            Source::History(entry, _) => Some((entry.clone(), open.nth)),
            _ => None,
        }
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

    fn picture_place(&self, _: &App) -> Option<(usize, usize)> {
        self.beside_picture().map(|(at, all)| (at, all.len()))
    }

    fn picture_source(&mut self, cx: &mut Context<Self>) -> Option<(String, File)> {
        let source = self.open_picture.as_ref()?.source.clone();
        Some((source.name(), self.source_file(source, cx)?))
    }

    fn has_picture_source(&self) -> bool {
        let open = self.open_picture.as_ref();
        open.is_some_and(|open| self.has_source(&open.source))
    }

    fn picture_taken(&mut self, taken: Taken, cx: &mut Context<Self>) {
        let _ = self.owner.update(cx, |workspace, cx| {
            workspace.note_taken_picture(taken, cx);
        });
    }

    fn turn_picture(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some((at, mut all)) = self.beside_picture().filter(|(_, all)| all.len() > 1) else {
            return;
        };
        let step = if forward { 1 } else { all.len() - 1 };
        let beside = |at: usize| (at + step) % all.len();
        let (next, after) = (beside(at), beside(beside(at)));
        // Whoever leafs through them goes on in the same direction.
        let after = all[after].source.clone();
        self.open_picture(all.swap_remove(next), window, cx);
        if let Source::History(entry, key) = after {
            self.picture_file(entry, key, cx);
        }
    }

    fn close_picture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_picture = None;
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
