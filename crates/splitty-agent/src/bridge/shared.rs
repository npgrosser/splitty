//! A frame holds the whole view and changes several times a second while an
//! agent works. Most of it are pictures and outputs that stay the same. The
//! desktop reports what it has of the last frame, the host leaves that out, and
//! the desktop puts it back. Each side works alone with an older other one.
use super::*;

/// A shorter detail is not worth its name.
#[cfg(target_os = "linux")]
const SHORT: usize = 256;

/// Names the details of tools, and takes out what the desktop has. Returns the
/// names of what is missing now.
#[cfg(target_os = "linux")]
pub(super) fn leave_out(frame: &mut Arc<Frame>, held: &BTreeSet<String>) -> Vec<String> {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let long = |tool: &Activity| tool.detail.as_ref().is_some_and(|d| d.len() >= SHORT);
    let known = |t: &Thumbnail| t.file.is_some() && held.contains(&t.key);
    let mut left_out = Vec::new();
    if !frame.tools.iter().any(long) && !frame.thumbnails.iter().any(|t| known(t)) {
        return left_out;
    }
    // Never modify the frame of the host.
    let frame = Arc::make_mut(frame);
    for thumbnail in frame.thumbnails.iter_mut().filter(|t| known(t)) {
        left_out.push(thumbnail.key.clone());
        Arc::make_mut(thumbnail).file = None;
    }
    let mut seen = HashMap::new();
    for tool in &frame.tools {
        *seen.entry(tool.id.clone()).or_insert(0) += 1;
    }
    // The desktop finds the detail by the id of its tool.
    let alone = |tool: &Activity| seen.get(&tool.id) == Some(&1);
    for tool in frame.tools.iter_mut().filter(|t| long(t) && alone(t)) {
        // Only this host compares the names, so they need no fixed form.
        let mut name = DefaultHasher::new();
        (&tool.id, &tool.detail).hash(&mut name);
        let name = format!("{:016x}", name.finish());
        if held.contains(&name) {
            left_out.push(name.clone());
            tool.detail = None;
        }
        frame.tool_keys.insert(tool.id.clone(), name);
    }
    left_out
}

/// Puts back what the host has left out, from the frame before.
pub(super) fn fill_in(frame: &mut Arc<Frame>, last: &Frame) {
    let empty = |t: &Thumbnail| t.file.is_none() && t.pixels.is_empty();
    let named = !frame.tool_keys.is_empty();
    if !named && !frame.thumbnails.iter().any(|t| empty(t)) {
        return;
    }
    let frame = Arc::make_mut(frame);
    for thumbnail in frame.thumbnails.iter_mut().filter(|t| empty(t)) {
        let mut old = last.thumbnails.iter();
        if let Some(old) = old.find(|old| old.key == thumbnail.key) {
            Arc::make_mut(thumbnail).file.clone_from(&old.file);
        }
    }
    for tool in frame.tools.iter_mut().filter(|tool| tool.detail.is_none()) {
        let name = frame.tool_keys.get(&tool.id);
        if name.is_some() && name == last.tool_keys.get(&tool.id) {
            let mut old = last.tools.iter();
            let old = old.find(|old| old.id == tool.id);
            tool.detail = old.and_then(|old| old.detail.clone());
        }
    }
}

/// What the host can leave out of the next frame.
pub(super) fn holds(frame: &Frame) -> BTreeSet<String> {
    let thumbnails = frame.thumbnails.iter().filter(|t| t.file.is_some());
    let tools = frame.tools.iter().filter(|tool| tool.detail.is_some());
    let tools = tools.filter_map(|tool| frame.tool_keys.get(&tool.id));
    let names = thumbnails.map(|t| &t.key).chain(tools);
    names.cloned().collect()
}
