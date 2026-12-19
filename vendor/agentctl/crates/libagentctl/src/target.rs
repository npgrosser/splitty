//! Exact selector resolution shared by every library and CLI operation.
use crate::{Error, Result};
use agentctl_protocol::*;

/// Resolve an exact UUID, exact name, background ID or unique UUID prefix.
/// Matching is case-sensitive and never uses cwd or fuzzy name matching.
pub fn resolve(selector: &str, sessions: &[Session]) -> Result<Session> {
    let (backend, value) = match selector.split_once(':') {
        Some((b, v)) => (Some(b), v),
        None => (None, selector),
    };
    if value.is_empty() || backend.is_some_and(|b| !valid_backend(b)) {
        return Err(Error::invalid("session", "Invalid session selector"));
    }
    let candidates: Vec<_> = sessions
        .iter()
        .filter(|s| backend.is_none_or(|b| s.backend == b))
        .collect();
    let prefix = value.len() >= 8 && value.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-');
    for priority in 0..4 {
        let found: Vec<_> = candidates
            .iter()
            .filter(|s| match priority {
                0 => s.id == value,
                1 => s.name.as_deref() == Some(value),
                2 => {
                    s.ext
                        .get("background_id")
                        .and_then(serde_json::Value::as_str)
                        == Some(value)
                }
                _ => prefix && uuid::Uuid::parse_str(&s.id).is_ok() && s.id.starts_with(value),
            })
            .collect();
        match found.as_slice() {
            [] => {}
            [one] => return Ok((***one).clone()),
            _ => {
                return Err(Error::new(
                    ErrorCode::TargetAmbiguous,
                    "Selector matches multiple sessions",
                )
                .detail(
                    "candidates",
                    serde_json::to_value(found).unwrap_or_default(),
                ));
            }
        }
    }
    Err(Error::new(
        ErrorCode::TargetNotFound,
        "No session matches the exact selector",
    ))
}
