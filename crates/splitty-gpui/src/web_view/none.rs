//! Systems whose windows cannot show a web engine's view.
use super::*;
use std::future::{ready, Ready};

pub(super) const AVAILABLE: bool = false;

/// None exists here.
pub(super) enum Shown {}

pub(super) fn open(
    _: &Window,
    _: Content,
    _: Look,
    _: Reports,
) -> Ready<Result<Shown, SharedString>> {
    ready(Err(
        "This system shows neither running documents nor web pages.".into(),
    ))
}

impl Shown {
    pub(super) fn attach(&self, _: &mut Window, _: &mut App) -> Result<NativeView, SharedString> {
        match *self {}
    }

    pub(super) fn load(&self, _: &Content) {
        match *self {}
    }

    pub(super) fn find(&self, _: &str, _: Option<bool>) -> bool {
        AVAILABLE
    }

    pub(super) fn go(&self, _: Go) {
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
