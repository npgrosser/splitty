//! Several pictures in one viewer pane (`viewer-panes`, Leafing Through
//! Pictures): which one is in view, and those at hand. The pane reads one file at a
//! time, the one in view before the next one.
#[cfg(all(test, feature = "ui-test-support"))]
mod tests;

use super::*;
use std::{cell::Cell, rc::Rc};

/// The one in view, those on both sides of it, and two more.
const KEPT: usize = 5;

struct Kept {
    at: usize,
    version: String,
    image: Arc<Image>,
}

/// The files of a pane, one for most panes and none for a text.
#[derive(Default)]
pub(super) struct Pictures {
    files: Vec<String>,
    /// The one in view.
    pub at: usize,
    /// The user went to the one before it last.
    is_going_back: bool,
    /// The one that is being read, or was last.
    pub asked: usize,
    /// It could not be read ahead. It is asked for again when it is in view.
    missed: Option<usize>,
    /// The one used last comes first. Each has a claim on its decoded pixels.
    kept: Vec<Kept>,
    /// The image that could not be decoded last.
    pub broken: Rc<Cell<Option<u64>>>,
}

impl Pictures {
    pub fn are(&self, source: &ViewerSource) -> bool {
        self.files.iter().map(String::as_str).eq(source.files())
    }

    /// The place of the one in view, where there are several.
    pub fn place(&self) -> Option<(usize, usize)> {
        (self.files.len() > 1).then_some((self.at, self.files.len()))
    }

    /// The name of the file in view.
    pub fn name(&self) -> Option<String> {
        let path = std::path::Path::new(self.files.get(self.at)?);
        Some(path.file_name()?.to_string_lossy().into_owned())
    }

    fn beside(&self, forward: bool) -> usize {
        let count = self.files.len().max(1);
        (self.at + if forward { 1 } else { count - 1 }) % count
    }

    fn next(&self) -> usize {
        self.beside(!self.is_going_back)
    }

    fn position(&self, at: usize) -> Option<usize> {
        self.kept.iter().position(|kept| kept.at == at)
    }

    /// The one to read while nothing else is wanted.
    pub fn ahead(&self) -> Option<usize> {
        let next = self.next();
        let is_missing = self.position(next).is_none() && self.missed != Some(next);
        (self.place().is_some() && is_missing).then_some(next)
    }

    /// The next one, to decode it before it is in view.
    pub fn coming(&self) -> Option<Arc<Image>> {
        let next = self.position(self.next())?;
        self.place().map(|_| self.kept[next].image.clone())
    }

    /// Whether what is being read is not in view.
    pub fn reads_ahead(&self) -> bool {
        self.asked != self.at
    }

    /// Reading ahead takes too long to go on with it.
    pub fn miss(&mut self) {
        self.missed = Some(self.asked).filter(|asked| *asked != self.at);
    }

    pub fn keep(&mut self, at: usize, version: String, image: Arc<Image>, cx: &mut App) {
        image.claim_asset(cx);
        self.release(at, cx);
        // Behind the one in view, which is not to go first.
        let place = usize::from(at != self.at).min(self.kept.len());
        self.kept.insert(place, Kept { at, version, image });
        for kept in self.kept.drain(KEPT.min(self.kept.len())..) {
            kept.image.release_asset(cx);
        }
    }

    pub fn release(&mut self, at: usize, cx: &mut App) {
        if let Some(position) = self.position(at) {
            self.kept.remove(position).image.release_asset(cx);
        }
    }

    pub fn forget(&mut self, cx: &mut App) {
        for kept in self.kept.drain(..) {
            kept.image.release_asset(cx);
        }
    }

    /// What was read before anybody has seen it.
    pub fn arrives(&mut self, at: usize, content: ViewerContent, cx: &mut App) {
        if at != self.asked {
            // It was asked for before the pane had these files.
            return;
        }
        let name = self.files.get(at).map(String::as_str).unwrap_or_default();
        if let ViewerContent::Document { version, bytes } = content {
            if let Kind::Image(format) = classify(name, true, false, &bytes) {
                let image = Arc::new(Image::from_bytes(format, bytes.to_vec()));
                return self.keep(at, version, image, cx);
            }
        }
        self.missed = Some(at);
    }
}

impl ViewerPane {
    /// The record names these files now.
    pub(super) fn follow_files(&mut self, files: Vec<String>, cx: &mut App) {
        self.original = None;
        self.folder_rejected = false;
        let were_several = self.pictures.place().is_some();
        self.pictures.forget(cx);
        self.pictures = Pictures {
            files,
            ..Default::default()
        };
        self.version = None;
        if were_several || self.pictures.place().is_some() {
            self.shown = None;
            self.failure = None;
            self.reading = false;
            self.last_read = None;
        }
    }

    /// Goes to the picture beside the one in view.
    fn turn(&mut self, forward: bool, now: Instant) {
        let pictures = &mut self.pictures;
        pictures.at = pictures.beside(forward);
        pictures.is_going_back = !forward;
        pictures.missed = None;
        self.name = pictures.files.get(pictures.at).cloned();
        self.failure = None;
        self.version = None;
        self.shown = None;
        if let Some(position) = pictures.position(pictures.at) {
            let kept = pictures.kept.remove(position);
            self.version = Some(kept.version.clone());
            self.shown = Some(Shown::Image(kept.image.clone()));
            pictures.kept.insert(0, kept);
        }
        // It may be on its way already.
        self.reading &= pictures.asked == pictures.at;
        self.last_read = self.reading.then_some(now);
    }
}

impl Workspace {
    /// The decoded pictures belong to the application, not to its window.
    pub(in crate::workspace) fn forget_pictures(&mut self, cx: &mut App) {
        for entry in self.viewers.values_mut() {
            entry.pictures.forget(cx);
        }
    }

    /// Shows the picture before or after the one in view of a pane, if it has
    /// several.
    pub(super) fn turn_viewer(
        &mut self,
        key: &PaneKey,
        forward: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let entry = self.viewers.get_mut(key);
        let Some(entry) = entry.filter(|entry| entry.pictures.place().is_some()) else {
            return false;
        };
        entry.turn(forward, cx.background_executor().now());
        self.sync_viewers(cx);
        cx.notify();
        true
    }

    /// The Left and Right keys lead through the pictures of the focused pane.
    pub(in crate::workspace) fn turn_viewer_by_key(
        &mut self,
        key: &Keystroke,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let forward = match key.key.as_str() {
            "left" => false,
            "right" => true,
            _ => return false,
        };
        if key.modifiers.modified() || !self.focus.is_focused(window) {
            return false;
        }
        let model = self.selected_model();
        let pane = model.and_then(|model| Some(model.pane_key(model.focused_pane()?)));
        pane.is_some_and(|pane| self.turn_viewer(&pane, forward, cx))
    }

    /// The place among a pane's pictures, with the ways to those beside it.
    pub(super) fn render_picture_place(
        &self,
        key: &PaneKey,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        let (at, count) = self.viewers.get(key)?.pictures.place()?;
        let button = |name: &'static str, label: &'static str, icon: IconName, forward: bool| {
            let key = key.clone();
            Button::new(SharedString::from(format!("{name}-{key}")))
                .focus_ring(focus_visible(cx))
                .accessibility_label(label)
                .tooltip(label)
                .child(Icon::new(icon).size(chrome_rems(13.)))
                .ghost()
                .compact()
                .xsmall()
                .debug_selector(move || name.to_owned())
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.turn_viewer(&key, forward, cx);
                    // The click has taken the keyboard from whoever had it.
                    this.focus_current(window, cx);
                }))
        };
        let place = format!("{} / {count}", at + 1);
        Some(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(chrome_rems(2.))
                .child(button(
                    "viewer-previous",
                    "Previous picture",
                    IconName::ChevronLeft,
                    false,
                ))
                .child(
                    div()
                        .debug_selector(move || format!("viewer-place-{}-of-{count}", at + 1))
                        .min_w(chrome_rems(38.))
                        .text_center()
                        .child(place),
                )
                .child(button(
                    "viewer-next",
                    "Next picture",
                    IconName::ChevronRight,
                    true,
                )),
        )
    }
}
