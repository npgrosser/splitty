//! Systems whose windows cannot show a web engine's view.
use super::*;
use std::future::{ready, Ready};

pub(super) const AVAILABLE: bool = false;

/// None exists here.
pub(super) enum Page {}

pub(super) fn open(
    _: &Window,
    _: Arc<str>,
    _: Look,
    _: Reports,
) -> Ready<Result<Page, SharedString>> {
    ready(Err("This system shows no running documents.".into()))
}

impl Page {
    pub(super) fn attach(&self, _: &mut Window, _: &mut App) -> Result<NativeView, SharedString> {
        match *self {}
    }

    pub(super) fn load(&self, _: &Arc<str>) {
        match *self {}
    }

    pub(super) fn set_look(&self, _: Look) {
        match *self {}
    }

    #[cfg(test)]
    pub(super) fn title(&self) -> String {
        match *self {}
    }
}
