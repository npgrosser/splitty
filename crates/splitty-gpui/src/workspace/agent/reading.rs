//! The place of whoever reads further up in a chat.
//!
//! A host tells the last records of a conversation only. With each new one the
//! first leaves, and all the text below it would move up. So the beginning of
//! what is shown stays as it is until the reader is back at the end.
use super::*;
use agentctl_protocol::Activity;

/// The messages that are shown at most. The first ones leave again after that.
const KEPT: usize = 600;

/// Begins `next` with what `shown` begins with, where the two overlap.
pub(super) fn keep(shown: &Frame, next: &mut Arc<Frame>) {
    let Some(first) = next.entries.first() else {
        return;
    };
    let id = |e: &Entry| e.id.clone();
    let Some(gone) = shown.entries.iter().position(|e| e.id == first.id) else {
        // It can also reach further back than before.
        let begins = shown.entries.first().map(id);
        let before = next.entries.iter().position(|e| Some(id(e)) == begins);
        if let Some(before) = before {
            Arc::make_mut(next).entries.drain(..before);
        }
        return;
    };
    let from = (gone + next.entries.len()).saturating_sub(KEPT).min(gone);
    let tools = |tools: &[Activity]| {
        let ids = tools.iter().map(|tool| tool.id.clone());
        ids.collect::<HashSet<_>>()
    };
    let told = tools(&next.tools);
    let steps = shown.tools.iter().take_while(|t| !told.contains(&t.id));
    let steps: Vec<_> = steps.cloned().collect();
    if from == gone && steps.is_empty() {
        return;
    }
    let next = Arc::make_mut(next);
    next.entries
        .splice(0..0, shown.entries[from..gone].iter().cloned());
    for step in &steps {
        if let Some(input) = shown.tool_inputs.get(&step.id) {
            let inputs = &mut next.tool_inputs;
            inputs.entry(step.id.clone()).or_insert(input.clone());
        }
    }
    next.tools.splice(0..0, steps);
    // The host tells the last pictures only, too.
    let pictures = shown.thumbnails.iter().filter(|old| {
        next.entries.iter().any(|e| e.id == old.entry)
            && next.thumbnails.iter().all(|t| t.entry != old.entry)
    });
    let pictures: Vec<_> = pictures.cloned().collect();
    next.thumbnails.splice(0..0, pictures);
}

#[cfg(test)]
mod tests {
    use super::{keep, KEPT};
    use agentctl_protocol::{Activity, ActivityKind, ActivityStatus, Address};
    use splitty_client_core::agent::Frame;
    use std::sync::Arc;

    fn frame(entries: std::ops::Range<usize>, tools: std::ops::Range<usize>) -> Arc<Frame> {
        let address = Address::new("claude", "one").unwrap();
        let entry = |n| {
            serde_json::from_value(serde_json::json!({
                "id": format!("m{n}"), "session": address.to_string(), "text": "Text",
                "author": {"kind": "assistant", "verified": false}, "timestamp": "2099-01-01T12:00:00Z",
            }))
            .unwrap()
        };
        let tool = |n| {
            let (kind, done) = (ActivityKind::ToolCall, ActivityStatus::Completed);
            Activity::new(format!("t{n}"), address.clone(), kind, done, "Bash")
        };
        Arc::new(Frame {
            entries: entries.map(entry).collect(),
            tools: tools.map(tool).collect(),
            ..Frame::default()
        })
    }

    fn names(frame: &Frame) -> (Vec<&str>, Vec<&str>) {
        (
            frame.entries.iter().map(|e| &*e.id).collect(),
            frame.tools.iter().map(|t| &*t.id).collect(),
        )
    }

    #[test]
    fn a_chat_keeps_its_beginning_while_the_page_of_the_host_moves() {
        let after = |shown: &Arc<Frame>, mut next: Arc<Frame>| {
            keep(shown, &mut next);
            next
        };
        let shown = frame(0..4, 0..4);
        let next = after(&shown, frame(2..6, 3..6));
        assert_eq!(names(&next), names(&frame(0..6, 0..6)));
        // Again, and with a page of tools alone.
        let next = after(&next, frame(5..7, 9..12));
        let (entries, tools) = names(&next);
        assert_eq!(entries, names(&frame(0..7, 0..0)).0);
        assert_eq!(tools.len(), 6 + 3);
        // A page that reaches further back waits for the end.
        let next = after(&frame(3..6, 0..0), frame(0..7, 0..0));
        assert_eq!(names(&next), names(&frame(3..7, 0..0)));
        // Nothing says what is between the two.
        let next = after(&shown, frame(8..12, 8..12));
        assert_eq!(names(&next), names(&frame(8..12, 8..12)));
        assert!(after(&shown, frame(0..0, 0..0)).entries.is_empty());
        let next = after(&frame(0..KEPT, 0..0), frame(KEPT - 1..KEPT + 9, 0..0));
        assert_eq!(next.entries.len(), KEPT);
        assert_eq!(next.entries[0].id, "m9");
    }
}
