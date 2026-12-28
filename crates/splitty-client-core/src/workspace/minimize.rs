//! Tab groups and single tabs that a window has put aside (`workspace-model`,
//! Native Minimized Groups). They leave the layout in sight until somebody
//! goes to them. The service's layout keeps them where they are, so they come
//! back to their place, and their programs run on.
use super::*;

/// Something that is put aside.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Aside {
    /// A whole group, with the tabs that it gets meanwhile.
    Group {
        slot: String,
        /// Its tabs in the last state. `arrange_panes` renames every group,
        /// and one with the same tabs is still the same.
        tabs: Vec<PaneId>,
    },
    /// A tab alone, whichever group it is in.
    Tab(PaneId),
}

impl Aside {
    /// Whether it is `group` or one of its tabs.
    fn is_of(&self, group: &LayoutNode) -> bool {
        match self {
            Self::Group { slot, .. } => group.id().as_str() == slot,
            Self::Tab(pane) => tabs_of(group).contains(pane),
        }
    }

    fn tab(&self) -> Option<&PaneId> {
        match self {
            Self::Group { .. } => None,
            Self::Tab(pane) => Some(pane),
        }
    }
}

/// Something put aside, for the place where it waits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MinimizedEntry<'a> {
    /// Its group.
    pub slot: &'a str,
    /// The tab that is put aside without its group.
    pub tab: Option<&'a str>,
    /// The tabs that wait here.
    pub tabs: Vec<&'a PaneId>,
    /// The one of them that is shown when it comes back.
    pub shown: &'a str,
}

impl<'a> MinimizedEntry<'a> {
    /// What names it: the tab, or the group.
    pub fn id(&self) -> &'a str {
        self.tab.unwrap_or(self.slot)
    }
}

/// What is put aside, and the layout without it.
#[derive(Clone, Debug, Default)]
pub(super) struct Minimized {
    /// What was put aside first leads.
    entries: Vec<Aside>,
    /// What is left of the layout, while anything is put aside.
    left: Option<(LayoutNode, Vec<FloatingEntry>)>,
}

/// The tiled layout and the floating groups without what is put aside.
#[derive(Clone, Copy)]
pub(super) struct Open<'a> {
    pub(super) root: &'a LayoutNode,
    pub(super) floating: &'a [FloatingEntry],
}

impl<'a> Open<'a> {
    /// The groups with tabs, tiled ones first.
    pub(super) fn groups(self) -> Vec<&'a LayoutNode> {
        let mut out = Vec::new();
        collect_groups(self.root, &mut out);
        for entry in self.floating {
            collect_groups(&entry.root, &mut out);
        }
        out
    }
}

impl Minimized {
    pub(super) fn open<'a>(&'a self, screen: &'a ScreenState) -> Open<'a> {
        match &self.left {
            Some((root, floating)) => Open { root, floating },
            None => Open {
                root: &screen.root,
                floating: &screen.floating,
            },
        }
    }

    /// Whether group `slot` is put aside as a whole.
    fn holds(&self, slot: &str) -> bool {
        let mut entries = self.entries.iter();
        entries.any(|aside| matches!(aside, Aside::Group { slot: id, .. } if id == slot))
    }

    /// Whether `pane` is put aside without its group.
    pub(super) fn holds_tab(&self, pane: &str) -> bool {
        let mut entries = self.entries.iter();
        entries.any(|aside| matches!(aside, Aside::Tab(id) if id.as_str() == pane))
    }

    /// Whether anything of `group` is in sight.
    fn shows(&self, group: &LayoutNode) -> bool {
        let mut tabs = tabs_of(group).iter();
        !self.holds(group.id().as_str()) && tabs.any(|tab| !self.holds_tab(tab.as_str()))
    }

    /// Go along with a new state of the Screen, or with a change of what is
    /// put aside. Where nothing would be left in the tiled layout, or in sight
    /// at all, what was put aside last comes back. Returns the tab to show with
    /// it, if that was put aside alone.
    pub(super) fn follow(&mut self, screen: &ScreenState) -> Option<PaneId> {
        if self.entries.is_empty() {
            self.left = None;
            return None;
        }
        let mut back = None;
        let tiled = groups_of(&screen.root);
        let all = Open {
            root: &screen.root,
            floating: &screen.floating,
        }
        .groups();
        self.entries.retain_mut(|aside| match aside {
            Aside::Group { slot, tabs } => {
                let same = all
                    .iter()
                    .find(|group| group.id().as_str() == slot)
                    .or_else(|| all.iter().find(|group| tabs_of(group) == tabs));
                if let Some(group) = same {
                    *slot = group.id().to_string();
                    *tabs = tabs_of(group).to_vec();
                }
                same.is_some()
            }
            Aside::Tab(pane) => all.iter().any(|group| tabs_of(group).contains(pane)),
        });
        // A group whose tabs all wait alone has nothing to wait for itself.
        let alone: Vec<_> = self
            .entries
            .iter()
            .filter_map(Aside::tab)
            .cloned()
            .collect();
        self.entries.retain(|aside| match aside {
            Aside::Group { tabs, .. } => tabs.iter().any(|tab| !alone.contains(tab)),
            Aside::Tab(_) => true,
        });
        for groups in [&tiled, &all] {
            if groups.is_empty() || groups.iter().any(|group| self.shows(group)) {
                continue;
            }
            let last = self.entries.iter().rev().find_map(|aside| {
                let group = groups.iter().find(|group| aside.is_of(group))?;
                Some((aside.tab().cloned(), group.id().to_string()))
            });
            // A tab can have come into a group that is put aside itself.
            if let Some((tab, group)) = last {
                self.release(&group, tab.as_ref().map(PaneId::as_str));
                back = tab.or(back);
            }
        }
        self.left = (!self.entries.is_empty()).then(|| {
            let root = self.without(&screen.root);
            // Only an empty layout has nothing left (see above).
            let root = root.unwrap_or_else(|| screen.root.clone());
            let floating = screen.floating.iter().filter_map(|entry| {
                Some(FloatingEntry {
                    root: self.without(&entry.root)?,
                    ..entry.clone()
                })
            });
            (root, floating.collect())
        });
        back
    }

    /// Put group `slot` aside no longer, nor its tab `pane` alone.
    fn release(&mut self, slot: &str, pane: Option<&str>) {
        self.entries.retain(|aside| match aside {
            Aside::Group { slot: id, .. } => id != slot,
            Aside::Tab(id) => Some(id.as_str()) != pane,
        });
    }

    /// `node` without what is put aside. What is left of a group or a split
    /// keeps its ID and its share.
    fn without(&self, node: &LayoutNode) -> Option<LayoutNode> {
        match node {
            LayoutNode::Slot { id, .. } if self.holds(id.as_str()) => None,
            LayoutNode::Slot {
                id,
                pane_ids,
                active_pane_id,
            } => {
                let is_here = |pane: &&PaneId| !self.holds_tab(pane.as_str());
                let left: Vec<_> = pane_ids.iter().filter(is_here).cloned().collect();
                if left.len() == pane_ids.len() {
                    return Some(node.clone());
                }
                (!left.is_empty()).then(|| LayoutNode::Slot {
                    id: id.clone(),
                    active_pane_id: active_pane_id.clone().filter(|pane| left.contains(pane)),
                    pane_ids: left,
                })
            }
            LayoutNode::Split {
                id,
                axis,
                children,
                sizes,
            } => {
                let left = children.iter().enumerate().filter_map(|(index, child)| {
                    let share = sizes.get(index).copied().unwrap_or(1.);
                    Some((self.without(child)?, share))
                });
                let (children, sizes): (Vec<_>, Vec<_>) = left.unzip();
                (!children.is_empty()).then(|| LayoutNode::Split {
                    id: id.clone(),
                    axis: axis.clone(),
                    children,
                    sizes,
                })
            }
        }
    }
}

impl ScreenModel {
    pub(super) fn open(&self) -> Option<Open<'_>> {
        Some(self.minimized.open(self.snapshot()?))
    }

    /// The tiled layout without the groups put aside, also while one of its
    /// groups is maximized.
    pub fn open_root(&self) -> Option<&LayoutNode> {
        Some(self.open()?.root)
    }

    /// The groups that have tabs in sight, with these, tiled ones first.
    pub fn open_groups(&self) -> Vec<&LayoutNode> {
        self.open().map(Open::groups).unwrap_or_default()
    }

    /// Group `slot` with its tabs in sight.
    pub(super) fn open_group(&self, slot: &str) -> Option<&LayoutNode> {
        let mut groups = self.open_groups().into_iter();
        groups.find(|group| group.id().as_str() == slot)
    }

    /// What is put aside, the first one first.
    pub fn minimized(&self) -> Vec<MinimizedEntry<'_>> {
        let Some(screen) = self.snapshot() else {
            return Vec::new();
        };
        let entries = self.minimized.entries.iter();
        let entries = entries.filter_map(|aside| match aside {
            Aside::Tab(pane) => Some(MinimizedEntry {
                slot: find_slot(screen, pane.as_str())?.id().as_str(),
                tab: Some(pane.as_str()),
                tabs: vec![pane],
                shown: pane.as_str(),
            }),
            Aside::Group { slot, .. } => {
                let group = find_node(screen, slot)?;
                let is_here = |tab: &&PaneId| !self.minimized.holds_tab(tab.as_str());
                let tabs: Vec<_> = tabs_of(group).iter().filter(is_here).collect();
                let chosen = self.selected_pane(group);
                let chosen = chosen.filter(|pane| tabs.iter().any(|tab| tab.as_str() == *pane));
                Some(MinimizedEntry {
                    slot,
                    tab: None,
                    shown: chosen.or(tabs.first().map(|tab| tab.as_str()))?,
                    tabs,
                })
            }
        });
        entries.collect()
    }

    /// Whether group `slot` is put aside as a whole.
    pub fn is_minimized(&self, slot: &str) -> bool {
        self.minimized.holds(slot)
    }

    /// Whether `pane` is put aside without its group.
    pub fn is_minimized_alone(&self, pane: &str) -> bool {
        self.minimized.holds_tab(pane)
    }

    /// Whether `pane` is put aside, alone or with its group.
    pub fn is_minimized_tab(&self, pane: &str) -> bool {
        self.minimized.holds_tab(pane)
            || self
                .slot_for(pane)
                .is_some_and(|slot| self.is_minimized(slot))
    }

    /// Whether group `slot` can be put aside: something stays in sight, and in
    /// the tiled layout if the group is part of it.
    pub fn can_minimize(&self, slot: &str) -> bool {
        let Some(open) = self.open() else {
            return false;
        };
        let is_other = |group: &&LayoutNode| group.id().as_str() != slot;
        let tiled = groups_of(open.root);
        if tiled.iter().all(is_other) {
            let groups = open.groups();
            return groups.iter().any(is_other) && !groups.iter().all(is_other);
        }
        tiled.iter().any(is_other)
    }

    /// Put group `slot` aside, in which the gesture saw tab `pane`. The
    /// keyboard goes on to the group after it.
    pub fn minimize(&mut self, slot: &str, pane: &str) -> bool {
        let Some(open) = self.open().filter(|_| self.can_minimize(slot)) else {
            return false;
        };
        let at = |groups: &[&LayoutNode]| {
            let mut ids = groups.iter().map(|group| group.id().as_str());
            ids.position(|id| id == slot)
        };
        let mut groups = groups_of(open.root);
        if at(&groups).is_none() {
            groups = open.groups();
        }
        let Some(index) = at(&groups) else {
            return false;
        };
        if !tabs_of(groups[index])
            .iter()
            .any(|tab| tab.as_str() == pane)
        {
            return false;
        }
        // With those that are put aside already.
        let tabs = self.snapshot().and_then(|screen| find_node(screen, slot));
        let tabs = tabs.map(tabs_of).unwrap_or_default().to_vec();
        if self.focused_slot_id() == Some(slot) {
            let next = groups.get(index + 1).or(groups[..index].last());
            let next = next.and_then(|group| self.selected_pane(group));
            self.focused_pane = next.map(str::to_owned);
        }
        self.maximized_slot = None;
        self.cancel_move_focus();
        self.minimized.entries.push(Aside::Group {
            slot: slot.to_owned(),
            tabs,
        });
        self.reconcile_selection();
        true
    }

    /// Whether tab `pane` of group `slot` can be put aside: another one of the
    /// group stays in sight, or the group can go.
    pub fn can_minimize_tab(&self, slot: &str, pane: &str) -> bool {
        let tabs = self.open_group(slot).map(tabs_of).unwrap_or_default();
        tabs.iter().any(|tab| tab.as_str() == pane) && (tabs.len() > 1 || self.can_minimize(slot))
    }

    /// Put tab `pane` of group `slot` aside. The group shows the tab after it,
    /// and is put aside itself with the last one in sight.
    pub fn minimize_tab(&mut self, slot: &str, pane: &str) -> bool {
        if !self.can_minimize_tab(slot, pane) {
            return false;
        }
        let tabs = self.open_group(slot).map(tabs_of).unwrap_or_default();
        let Some(index) = tabs.iter().position(|tab| tab.as_str() == pane) else {
            return false;
        };
        let Some(next) = tabs.get(index + 1).or(tabs[..index].last()) else {
            return self.minimize(slot, pane);
        };
        let next = next.to_string();
        if self.focused_pane() == Some(pane) {
            self.focused_pane = Some(next.clone());
        }
        if self.selected_tabs.get(slot).is_some_and(|tab| tab == pane) {
            self.waiting.remove(&next);
            self.selected_tabs.insert(slot.to_owned(), next);
        }
        self.maximized_slot = None;
        self.cancel_move_focus();
        self.minimized.entries.push(Aside::Tab(pane.into()));
        self.reconcile_selection();
        true
    }

    /// Have tab `pane` of group `slot` back in its place, with the group.
    pub(super) fn bring_back(&mut self, slot: &str, pane: &str) {
        let holds = self.minimized.holds(slot) || self.minimized.holds_tab(pane);
        if holds {
            self.minimized.release(slot, Some(pane));
            if let Some(screen) = &self.snapshot {
                self.minimized.follow(screen);
            }
        }
    }

    /// Put the same aside as `last`, this Screen on a connection before.
    pub(super) fn keep_minimized(&mut self, last: &Self) {
        self.minimized.entries.clone_from(&last.minimized.entries);
        self.reconcile_selection();
    }

    /// The sizes for all children of split `node` when `sizes` are those of
    /// the children in sight. What is put aside keeps its share.
    pub(super) fn with_hidden_sizes(&self, node: &str, sizes: Vec<f64>) -> Vec<f64> {
        let split = self.snapshot().and_then(|screen| find_node(screen, node));
        let Some(LayoutNode::Split {
            children,
            sizes: all,
            ..
        }) = split
        else {
            return sizes;
        };
        let is_open: Vec<bool> = children
            .iter()
            .map(|child| self.minimized.without(child).is_some())
            .collect();
        let shown = is_open.iter().filter(|open| **open).count();
        if shown == children.len() || shown != sizes.len() {
            return sizes;
        }
        let mut sizes = sizes.into_iter();
        let share = |index: usize| all.get(index).copied().unwrap_or(1.);
        is_open
            .into_iter()
            .enumerate()
            .map(|(index, open)| {
                let given = open.then(|| sizes.next()).flatten();
                given.unwrap_or_else(|| share(index))
            })
            .collect()
    }
}

fn tabs_of(group: &LayoutNode) -> &[PaneId] {
    match group {
        LayoutNode::Slot { pane_ids, .. } => pane_ids,
        LayoutNode::Split { .. } => &[],
    }
}

fn groups_of(node: &LayoutNode) -> Vec<&LayoutNode> {
    let mut out = Vec::new();
    collect_groups(node, &mut out);
    out
}

fn collect_groups<'a>(node: &'a LayoutNode, out: &mut Vec<&'a LayoutNode>) {
    match node {
        LayoutNode::Slot { pane_ids, .. } if pane_ids.is_empty() => {}
        LayoutNode::Slot { .. } => out.push(node),
        LayoutNode::Split { children, .. } => {
            for child in children {
                collect_groups(child, out);
            }
        }
    }
}
