//! What a branch is compared with: how a pane says it, and the ways to compare
//! with something else. A comparison pane starts at another place by changing
//! its record, which all windows then show.
use super::*;
use crate::workspace::palette::{PaletteCommand, PaletteEntry, PaletteList};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu, PopupMenuItem};
use splitty_client_core::native_workspace::{CheckoutQuestion, Choices};
use splitty_client_core::workspace::diff::{Comparison, Heading, Standing, LAST_COMMIT};

/// What the user has a pane compare with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::workspace) enum Start {
    /// The commit at which the branch left this one, or the nearest main branch.
    Branch(Option<String>),
    /// The branch in this folder instead, in a pane of its own.
    Worktree(String),
}

/// The branches and worktrees to choose from, for a pane.
pub(in crate::workspace) struct Starts {
    key: PaneKey,
    /// The branch that is checked out. It is nothing to compare with.
    branch: Option<String>,
    found: Option<Result<Choices, String>>,
    _answer: Task<()>,
}

impl Starts {
    /// What the list says while it is empty.
    pub(in crate::workspace) fn says(&self) -> &'static str {
        match &self.found {
            None => "Reading the branches…",
            Some(Ok(_)) => "No branch has this name",
            Some(Err(_)) => "Git could not read the branches",
        }
    }

    pub(in crate::workspace) fn entries(&self) -> Vec<PaletteEntry> {
        let Some(Ok(found)) = &self.found else {
            return Vec::new();
        };
        let start = |start| PaletteCommand::Start(self.key.clone(), start);
        let worktrees = found.worktrees.iter().map(|worktree| PaletteEntry {
            label: worktree
                .branch
                .clone()
                .unwrap_or_else(|| "No branch".into()),
            detail: Some(super::super::hosts::display(&worktree.path)),
            shortcut: Some("Worktree".into()),
            command: start(Start::Worktree(worktree.path.clone())),
        });
        let others = found.branches.iter();
        let others = others.filter(|name| self.branch.as_ref() != Some(name));
        let branches = others.map(|name| PaletteEntry {
            label: name.clone(),
            detail: None,
            shortcut: None,
            command: start(Start::Branch(Some(name.clone()))),
        });
        worktrees.chain(branches).collect()
    }
}

fn commits(count: u32) -> String {
    match count {
        1 => "1 commit".into(),
        _ => format!("{count} commits"),
    }
}

/// What a comparison begins with. Until it has been read only its record says
/// so.
fn start_name(comparison: &Comparison, standing: Option<&Standing>) -> String {
    let since = match (standing, comparison.base.as_deref()) {
        (Some(standing), _) => standing.since.as_ref().map(|since| since.name.as_str()),
        (None, Some(LAST_COMMIT)) => None,
        (None, Some(base)) => Some(base),
        (None, None) => return "whole branch".into(),
    };
    match since {
        Some(name) => format!("since {name}"),
        None => "since the last commit".into(),
    }
}

/// The same in full.
fn start_details(standing: &Standing) -> String {
    let Some(since) = &standing.since else {
        return "Everything that is not committed".into();
    };
    let id = since.commit.get(..8).unwrap_or(&since.commit);
    let begun = format!("since this branch left {} at {id}", since.name);
    match since.ahead {
        0 => format!("What is not committed, {begun}"),
        ahead => format!("{} and what is not committed, {begun}", commits(ahead)),
    }
}

/// How far both branches have gone since, and what has no room in the list.
pub(super) fn facts(heading: &Heading) -> Vec<String> {
    let since = heading.standing.since.as_ref();
    let ahead = since.filter(|since| since.ahead > 0);
    let behind = since.filter(|since| since.behind > 0);
    let unlisted = match heading.unlisted {
        0 => None,
        1 => Some("1 more file is not listed".to_owned()),
        more => Some(format!("{more} more files are not listed")),
    };
    (ahead.map(|since| commits(since.ahead)).into_iter())
        .chain(behind.map(|since| format!("{} has {} more", since.name, commits(since.behind))))
        .chain(unlisted)
        .collect()
}

/// The ways to compare a pane with something else.
struct StartMenu {
    owner: WeakEntity<Workspace>,
    key: PaneKey,
    /// The one that counts, if it is one of a branch.
    current: Option<Option<String>>,
    others: Vec<String>,
}

impl StartMenu {
    fn build(&self, menu: PopupMenu) -> PopupMenu {
        let named = self.current.as_ref().and_then(|base| base.as_ref());
        let named = named.filter(|name| *name != LAST_COMMIT && !self.others.contains(name));
        let entry = |label: String, base: Option<String>| {
            let (owner, key) = (self.owner.clone(), self.key.clone());
            PopupMenuItem::new(label)
                .checked(self.current.as_ref() == Some(&base))
                .on_click(move |_, _, cx| {
                    let start = Start::Branch(base.clone());
                    let _ = owner.update(cx, |this, cx| this.start_at(&key, start, cx));
                })
        };
        let (owner, key) = (self.owner.clone(), self.key.clone());
        let pick =
            PopupMenuItem::new("Other Branch or Worktree…").on_click(move |_, window, cx| {
                let _ = owner.update(cx, |this, cx| this.pick_start(&key, window, cx));
            });
        let menu = menu.item(entry("Whole Branch".into(), None));
        let others = self.others.iter().chain(named);
        others
            .fold(menu, |menu, name| {
                menu.item(entry(format!("Since {name}"), Some(name.clone())))
            })
            .item(entry(
                "Since the Last Commit".into(),
                Some(LAST_COMMIT.into()),
            ))
            .separator()
            .item(pick)
    }
}

impl Workspace {
    fn compares_branches(&self, key: &PaneKey) -> bool {
        let model = self.model.as_ref();
        model.is_some_and(|model| model.compares_branches(key.source_id()))
    }

    /// The branch that a comparison pane shows, and what it compares with.
    /// `name` is the pane's title, for a comparison of something else.
    pub(super) fn comparison_label(
        &self,
        key: &PaneKey,
        comparison: &Comparison,
        name: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let view = self.viewers.get(key).and_then(|entry| entry.diff.as_ref());
        let standing = view.map(|view| &view.heading.standing);
        let standing = standing.filter(|_| comparison.branch);
        let branch = standing.and_then(|standing| standing.branch.as_deref());
        let text = match standing {
            Some(_) => branch.unwrap_or("No branch").to_owned(),
            None => super::super::hosts::display(name),
        };
        div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(chrome_rems(4.))
            .when(standing.is_some(), |label| {
                label.child(
                    Icon::new(IconName::GitBranch)
                        .flex_none()
                        .size(chrome_rems(12.)),
                )
            })
            .child(
                div()
                    .id(SharedString::from(format!("comparison-branch-{key}")))
                    .debug_selector(|| "comparison-branch".into())
                    .min_w_0()
                    .truncate()
                    .child(text),
            )
            .children(self.start_button(key, comparison, standing, cx))
            .into_any_element()
    }

    /// Says what the comparison begins with, and leads to other beginnings.
    fn start_button(
        &self,
        key: &PaneKey,
        comparison: &Comparison,
        standing: Option<&Standing>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let can_change = self.compares_branches(key);
        if !can_change && !comparison.branch {
            return None;
        }
        // A process waits for the verdict on what it has shown.
        let is_awaited = self.viewer_wait(key).is_some();
        let label = match comparison.branch {
            true => start_name(comparison, standing),
            false => "Compare".into(),
        };
        let button = Button::new(SharedString::from(format!("comparison-start-{key}")))
            .debug_selector(|| "comparison-start".into())
            .flex_none()
            .xsmall()
            .ghost()
            .label(label);
        if !can_change || is_awaited {
            let reason = match is_awaited {
                true => "A review of this comparison is awaited".to_owned(),
                false => standing.map(start_details).unwrap_or_default(),
            };
            return Some(button.disabled(true).tooltip(reason).into_any_element());
        }
        let menu = StartMenu {
            owner: cx.weak_entity(),
            key: key.clone(),
            current: comparison.branch.then(|| comparison.base.clone()),
            others: standing.map_or_else(Vec::new, |standing| standing.others.clone()),
        };
        let details = standing.map(start_details);
        Some(
            button
                .dropdown_caret(true)
                .when_some(details, |button, details| button.tooltip(details))
                .dropdown_menu(move |list, _, _| menu.build(list))
                .into_any_element(),
        )
    }

    /// Has a pane compare with something else.
    pub(in crate::workspace) fn start_at(
        &mut self,
        key: &PaneKey,
        start: Start,
        cx: &mut Context<Self>,
    ) {
        let Some((screen, source, _)) = self.viewer_record(key) else {
            return;
        };
        let pane = key.pane_id().to_owned();
        let command = match start {
            Start::Branch(base) => Command::SetComparison { screen, pane, base },
            Start::Worktree(directory) => Command::OpenDiff {
                screen,
                pane,
                directory,
                base: None,
            },
        };
        self.presence.wrote();
        self.send_captured(source, command, cx);
    }

    /// Lists the branches and the other worktrees of a pane's repository.
    fn pick_start(&mut self, key: &PaneKey, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, source, record)) = self.viewer_record(key) else {
            return;
        };
        let Some(comparison) = record.source.comparison() else {
            return;
        };
        let (reply, mut answer) = mpsc::channel(1);
        let question = CheckoutQuestion::Choices {
            directory: comparison.directory.clone(),
            reply,
        };
        let view = self.viewers.get(key).and_then(|entry| entry.diff.as_ref());
        let branch = view.and_then(|view| view.heading.standing.branch.clone());
        let waiting = cx.spawn(async move |this, cx| {
            let found = answer.recv().await;
            let found = found.unwrap_or_else(|| Err("not_sent".into()));
            let _ = this.update(cx, |this, cx| {
                if let Some(PaletteList::Starts(starts)) = this.palette_list() {
                    starts.found = Some(found);
                    cx.notify();
                }
            });
        });
        let starts = Starts {
            key: key.clone(),
            branch,
            found: None,
            _answer: waiting,
        };
        self.send_captured(source, Command::AskCheckout(question), cx);
        self.open_palette(PaletteList::Starts(starts), window, cx);
    }

    /// A comparison without a changed file, and what else there is to compare
    /// with.
    pub(super) fn render_unchanged(
        &self,
        key: &PaneKey,
        heading: &Heading,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let record = self.viewer_record(key).map(|(_, _, record)| record);
        let comparison = record.as_ref().and_then(|it| it.source.comparison());
        let of_branch = comparison.is_some_and(|comparison| comparison.branch);
        let standing = &heading.standing;
        let says = match &standing.since {
            _ if !of_branch => "No changes to show".into(),
            None => "Nothing has changed since the last commit".into(),
            Some(since) if since.ahead == 0 => {
                format!("{} has everything on this branch already", since.name)
            }
            Some(since) => format!("Nothing has changed since this branch left {}", since.name),
        };
        let others = (of_branch && self.viewer_wait(key).is_none() && self.compares_branches(key))
            .then_some(&standing.others);
        let others = others.into_iter().flatten().enumerate().map(|(at, name)| {
            let (key, start) = (key.clone(), Start::Branch(Some(name.clone())));
            self.start_choice(("comparison-other", at), format!("Compare with {name}"))
                .debug_selector(move || format!("comparison-other-{at}"))
                .on_click(cx.listener(move |this, _, _, cx| this.start_at(&key, start.clone(), cx)))
        });
        div()
            .debug_selector(|| "comparison-unchanged".into())
            .flex()
            .flex_col()
            .items_start()
            .gap_2()
            .p_4()
            .text_color(cx.theme().muted_foreground)
            .child(says)
            .children(others)
            .into_any_element()
    }

    /// What is not committed can be shown where the branch cannot be compared.
    pub(super) fn instead_of_branch(
        &self,
        key: &PaneKey,
        comparison: &Comparison,
        cx: &mut Context<Self>,
    ) -> Option<Button> {
        let is_of_other = comparison.branch && comparison.base.as_deref() != Some(LAST_COMMIT);
        let can_change = self.compares_branches(key) && self.viewer_wait(key).is_none();
        (is_of_other && can_change).then(|| {
            let key = key.clone();
            self.start_choice("comparison-instead", "Show what is not committed")
                .debug_selector(|| "comparison-instead".into())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.start_at(&key, Start::Branch(Some(LAST_COMMIT.into())), cx)
                }))
        })
    }

    fn start_choice(&self, id: impl Into<ElementId>, label: impl Into<SharedString>) -> Button {
        Button::new(id).small().outline().label(label.into())
    }
}

#[cfg(test)]
mod tests {
    use super::{facts, start_details, start_name, Comparison, Heading, Standing};
    use splitty_client_core::workspace::diff::Since;

    #[test]
    fn a_comparison_says_what_it_begins_with() {
        let of = |base: Option<&str>| Comparison {
            directory: "/w".into(),
            base: base.map(Into::into),
            branch: true,
            ..Default::default()
        };
        let standing = |ahead, behind| Standing {
            branch: Some("fix".into()),
            since: Some(Since {
                name: "main".into(),
                commit: "0123456789abcdef0123456789abcdef01234567".into(),
                ahead,
                behind,
            }),
            others: Vec::new(),
        };
        // Before the first read there is only the record.
        for (base, says) in [
            (None, "whole branch"),
            (Some("develop"), "since develop"),
            (Some("HEAD"), "since the last commit"),
        ] {
            assert_eq!(start_name(&of(base), None), says);
        }
        let begun = standing(1, 0);
        assert_eq!(start_name(&of(None), Some(&begun)), "since main");
        // On the main branch itself.
        let whole = start_name(&of(None), Some(&Standing::default()));
        assert_eq!(whole, "since the last commit");
        assert_eq!(
            start_details(&begun),
            "1 commit and what is not committed, since this branch left main at 01234567"
        );

        let facts = |ahead, behind, unlisted| {
            facts(&Heading {
                standing: standing(ahead, behind),
                unlisted,
            })
        };
        assert_eq!(facts(1, 0, 0), ["1 commit"]);
        assert_eq!(
            facts(0, 2, 1),
            ["main has 2 commits more", "1 more file is not listed"]
        );
    }
}
