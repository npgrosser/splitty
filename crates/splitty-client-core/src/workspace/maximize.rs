//! The tab group that a window shows alone of a Screen (`client-connections`,
//! Native Local Group Maximization). It names a group of the service's layout
//! and changes nothing there. What it hides keeps its place, its size and its
//! output.
use super::{minimize::Open, *};

/// The group a gesture asks to see alone, as the window showed it then.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MaximizeTarget {
    pub slot: String,
    /// A tab of the group.
    pub pane: String,
}

impl ScreenModel {
    pub fn maximized_slot_id(&self) -> Option<&str> {
        self.maximized_slot.as_deref()
    }

    /// Whether seeing group `slot` alone would hide anything.
    pub fn can_maximize(&self, slot: &str) -> bool {
        self.open().is_some_and(|open| open.has_beside(slot))
    }

    /// Apply an intent captured at the gesture, ignoring a slot whose pane
    /// changed before the worker received it. What would hide nothing is no
    /// view of its own.
    pub fn set_maximized(&mut self, target: Option<&MaximizeTarget>) -> bool {
        let Some(MaximizeTarget { slot, pane }) = target else {
            return self.maximized_slot.take().is_some();
        };
        let valid = self.snapshot().is_some_and(|screen| {
            matches!(find_node(screen, slot),
                Some(LayoutNode::Slot { pane_ids, .. })
                    if pane_ids.iter().any(|id| id.as_str() == pane))
        });
        if !valid || !self.can_maximize(slot) || self.maximized_slot_id() == Some(slot) {
            return false;
        }
        self.maximized_slot = Some(slot.clone());
        self.cancel_move_focus();
        if !self.is_displayed_pane(self.focused_pane().unwrap_or("")) {
            self.focused_pane = self.displayed_panes().into_iter().next();
        }
        true
    }

    #[cfg(test)]
    pub(crate) fn toggle_maximize_focused(&mut self) -> bool {
        if self.maximized_slot.is_some() {
            return self.set_maximized(None);
        }
        let focused = self.focused_slot_id().zip(self.focused_pane());
        let target = focused.map(|(slot, pane)| MaximizeTarget {
            slot: slot.to_owned(),
            pane: pane.to_owned(),
        });
        target.is_some_and(|target| self.set_maximized(Some(&target)))
    }
}

impl Open<'_> {
    /// Whether the layout holds group `slot` and something beside it: another
    /// group, or the tiled layout behind a floating one, be it empty.
    pub(super) fn has_beside(self, slot: &str) -> bool {
        let groups = self.groups();
        groups.iter().any(|group| group.id().as_str() == slot)
            && (groups.len() > 1 || self.root.find_node(&NodeId::from(slot)).is_none())
    }
}
