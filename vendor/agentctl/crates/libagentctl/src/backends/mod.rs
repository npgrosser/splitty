//! Native backend adapters and an opt-in in-memory test backend.
#[cfg(any(
    feature = "claude",
    feature = "codex",
    feature = "opencode",
    feature = "agy"
))]
mod activity;
#[cfg(all(feature = "agy", unix))]
pub mod agy;
#[cfg(all(feature = "claude", unix))]
pub mod claude;
#[cfg(all(feature = "codex", unix))]
pub mod codex;
#[cfg(any(test, feature = "test-util"))]
pub mod fake;
#[cfg(all(unix, any(feature = "claude", feature = "codex", feature = "agy")))]
mod limits;
#[cfg(all(feature = "opencode", unix))]
pub mod opencode;
#[cfg(any(
    feature = "claude",
    feature = "codex",
    feature = "opencode",
    feature = "agy"
))]
mod util;
#[cfg(all(unix, any(feature = "claude", feature = "codex")))]
pub(crate) use util::{decode as decode_cursor, encode as encode_cursor};
