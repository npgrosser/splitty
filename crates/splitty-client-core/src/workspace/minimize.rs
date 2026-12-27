//! Tab groups that a window has put aside (`workspace-model`, Native Minimized
//! Groups). They leave the layout in sight until somebody goes to them. The
//! service's layout keeps them where they are, so they come back to their
//! place, and their programs run on.
use super::*;

/// A group that is put aside.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Aside {
    slot: String,
    /// Its tabs in the last state. `arrange_panes` renames every group, and
    /// one with the same tabs is still the same.
    tabs: Vec<PaneId>,
}

/// The groups put aside, and the layout without them.
#[derive(Clone, Debug, Default)]
pub(super) struct Minimized {
    /// The one put aside first leads.
    groups: Vec<Aside>,
    /// What is left of the layout, while anything is put aside.
    left: Option<(LayoutNode, Vec<FloatingEntry>)>,
}

/// The tiled layout and the floating groups that are not put aside.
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

    fn holds(&self, slot: &str) -> bool {
        self.groups.iter().any(|group| group.slot == slot)
    }

    /// Go along with a new state of the Screen, or with a change of the
    /// groups. Where nothing would be left in the tiled layout, or in sight at
    /// all, the group put aside last comes back.
    pub(super) fn follow(&mut self, screen: &ScreenState) {
        if self.groups.is_empty() {
            self.left = None;
            return;
        }
        let tiled = groups_of(&screen.root);
        let all = Open {
            root: &screen.root,
            floating: &screen.floating,
        }
        .groups();
        self.groups.retain_mut(|aside| {
            let same = all
                .iter()
                .find(|group| group.id().as_str() == aside.slot)
                .or_else(|| all.iter().find(|group| tabs_of(group) == aside.tabs));
            if let Some(group) = same {
                aside.slot = group.id().to_string();
                aside.tabs = tabs_of(group).to_vec();
            }
            same.is_some()
        });
        for groups in [&tiled, &all] {
            let is_gone = |group: &&LayoutNode| self.holds(group.id().as_str());
            if groups.is_empty() || !groups.iter().all(is_gone) {
                continue;
            }
            let last = self.groups.iter().rposition(|aside| {
                let mut ids = groups.iter().map(|group| group.id().as_str());
                ids.any(|id| id == aside.slot)
            });
            if let Some(last) = last {
                self.groups.remove(last);
            }
        }
        self.left = (!self.groups.is_empty()).then(|| {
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
    }

    /// `node` without the groups put aside. What is left of a split keeps its
    /// ID and its share.
    fn without(&self, node: &LayoutNode) -> Option<LayoutNode> {
        match node {
            LayoutNode::Slot { id, .. } => (!self.holds(id.as_str())).then(|| node.clone()),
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

    /// The groups with tabs that are not put aside, tiled ones first.
    pub fn open_groups(&self) -> Vec<&LayoutNode> {
        self.open().map(Open::groups).unwrap_or_default()
    }

    /// The groups put aside, the first one first.
    pub fn minimized_groups(&self) -> Vec<&LayoutNode> {
        let Some(screen) = self.snapshot() else {
            return Vec::new();
        };
        let groups = self.minimized.groups.iter();
        groups
            .filter_map(|aside| find_node(screen, &aside.slot))
            .collect()
    }

    pub fn is_minimized(&self, slot: &str) -> bool {
        self.minimized.holds(slot)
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
        let tabs = tabs_of(groups[index]).to_vec();
        if !tabs.iter().any(|tab| tab.as_str() == pane) {
            return false;
        }
        if self.focused_slot_id() == Some(slot) {
            let next = groups.get(index + 1).or(groups[..index].last());
            let next = next.and_then(|group| self.selected_pane(group));
            self.focused_pane = next.map(str::to_owned);
        }
        self.maximized_slot = None;
        self.cancel_move_focus();
        self.minimized.groups.push(Aside {
            slot: slot.to_owned(),
            tabs,
        });
        self.reconcile_selection();
        true
    }

    /// Have group `slot` back in its place.
    pub(super) fn bring_back(&mut self, slot: &str) {
        if self.minimized.holds(slot) {
            self.minimized.groups.retain(|group| group.slot != slot);
            if let Some(screen) = &self.snapshot {
                self.minimized.follow(screen);
            }
        }
    }

    /// Put the same groups aside as `last`, this Screen on a connection before.
    pub(super) fn keep_minimized(&mut self, last: &Self) {
        self.minimized.groups.clone_from(&last.minimized.groups);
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
