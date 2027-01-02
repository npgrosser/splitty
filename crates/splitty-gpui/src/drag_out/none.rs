//! Systems that take only files of this computer.
use super::Promised;
use gpui_kit::{App, ExternalDragPayload, Pixels, Point, Window};
use std::sync::Arc;

pub(super) fn hand_over(
    _: Arc<Promised>,
    _: &mut Window,
    _: &mut App,
) -> Result<Option<ExternalDragPayload>, String> {
    Err("This system takes only files of this computer.".to_owned())
}

/// A window does not learn here what lies in front of it.
pub(super) fn is_covered(_: Point<Pixels>, _: &Window) -> bool {
    false
}
