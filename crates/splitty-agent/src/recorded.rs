//! What a history has of a text that the agent still writes. The host leaves it
//! out of the text, and the desktop puts the records in its place.

/// What the `recorded` texts lack of `text`, and which of them have a part of
/// it. The text can begin with any of them: another message can have the same
/// words. The best place leaves the least. With `cut` the beginning of the text
/// is missing.
pub fn settle<'a>(text: &'a str, recorded: &[&str], cut: bool) -> (&'a str, Vec<usize>) {
    let from = |start: usize| {
        let (mut left, mut parts) = (text, Vec::new());
        for (index, block) in recorded.iter().enumerate().skip(start) {
            if let Some(rest) = after(left, block, cut && index == start) {
                left = rest;
                parts.push(index);
            }
        }
        (left, parts)
    };
    let places = (0..recorded.len()).map(from);
    places
        .min_by_key(|(left, _)| left.len())
        .unwrap_or((text, Vec::new()))
}

/// What follows a recorded text in the text of a message. None if they do not
/// belong together. A text without its beginning starts at one of the lines,
/// as Claude Code hands over whole lines.
fn after<'a>(left: &'a str, recorded: &str, cut: bool) -> Option<&'a str> {
    let (known, recorded) = (left.trim(), recorded.trim());
    if recorded.is_empty() || known.is_empty() {
        return None;
    }
    let lines = recorded.match_indices('\n').map(|(end, _)| end + 1);
    let mut starts = std::iter::once(0).chain(lines.filter(|_| cut));
    starts.find_map(|start| {
        let recorded = recorded[start..].trim_start();
        let rest = left.trim_start().strip_prefix(recorded);
        // The record can be ahead of the pieces.
        rest.or_else(|| recorded.starts_with(known).then_some(""))
    })
}
