//! When the tab that a group shows leaves it, the window goes back to the one
//! that it showed before (`workspace-model`, Active Pane of a Stack).
use super::*;

impl ScreenModel {
    /// Have group `slot` show tab `pane`.
    pub(super) fn show_tab(&mut self, slot: String, pane: String) {
        // The service may have chosen the one in front.
        if let Some(before) = self.selected_tabs.get(&slot) {
            self.recent_tabs.retain(|recent| recent != before);
            self.recent_tabs.push(before.clone());
        }
        self.recent_tabs.retain(|recent| *recent != pane);
        self.recent_tabs.push(pane.clone());
        self.selected_tabs.insert(slot, pane);
    }

    /// Take over the next state of the Screen.
    pub(super) fn replace_snapshot(&mut self, next: Arc<ScreenState>) {
        let last = self.snapshot.replace(next);
        self.reconcile_selection_since(last.as_deref());
        if let Some(screen) = &self.snapshot {
            self.recent_tabs
                .retain(|pane| screen.panes.contains_key(&PaneId::from(pane.as_str())));
        }
    }

    /// Each group whose tab in front has left it since `last` shows the
    /// document that this one was opened from, or its terminal, or else the
    /// tab shown before. Without any the service's choice applies.
    pub(super) fn go_back(&mut self, screen: &ScreenState, last: &ScreenState) {
        for (slot, gone) in self.selected_tabs.clone() {
            let Some(LayoutNode::Slot { pane_ids, .. }) = find_node(screen, &slot) else {
                continue;
            };
            let in_sight = |pane: &str| {
                pane_ids.iter().any(|id| id.as_str() == pane) && !self.minimized.holds_tab(pane)
            };
            if pane_ids.iter().any(|id| id.as_str() == gone) {
                continue;
            }
            let gone = last.panes.get(&PaneId::from(gone.as_str()));
            let document = gone.and_then(|pane| pane.viewer.as_ref());
            let opened_from = document.into_iter().flat_map(|it| it.opened_from());
            let recent = self.recent_tabs.iter().rev().map(String::as_str);
            let mut before = opened_from.map(PaneId::as_str).chain(recent);
            let back = before.find(|pane| in_sight(pane)).map(str::to_owned);
            drop(before);
            if let Some(back) = back {
                self.show_tab(slot, back);
            }
        }
    }
}
