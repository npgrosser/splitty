//! What a branch is compared with: how a pane says it, and the ways to compare
//! with something else. A review begins elsewhere by changing its record, which
//! all windows then show. The marks of a folder belong to the pane in this
//! window.
use super::*;
use crate::workspace::palette::{PaletteCommand, PaletteEntry, PaletteList};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu, PopupMenuItem};
use splitty_client_core::document::changes::Fork;
use splitty_client_core::native_workspace::{CheckoutQuestion, Choices, Worktree};
use splitty_client_core::workspace::diff::{Heading, Standing, LAST_COMMIT};

/// What the user has a pane compare with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::workspace) enum Start {
    /// The commit at which the branch left this one, or the nearest main branch.
    Branch(Option<String>),
    /// The branch in this folder instead, in a pane of its own.
    Worktree(String),
}

/// What a list of branches was asked for. They mean something only there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::workspace) struct Asked {
    key: PaneKey,
    /// The connection that was asked.
    source: SourceToken,
    directory: String,
    shows: Shows,
}

/// The branches and worktrees to choose from, for a pane.
pub(in crate::workspace) struct Starts {
    asked: Asked,
    /// The branch that is checked out, where the pane knows it. It is nothing to
    /// compare with.
    branch: Option<String>,
    found: Option<Result<Choices, String>>,
    _answer: Task<()>,
}

impl Starts {
    pub(in crate::workspace) fn asks_for(&self) -> &'static str {
        "Type the name of a branch or a folder…"
    }

    /// What the list says while it is empty.
    pub(in crate::workspace) fn says(&self) -> &'static str {
        match &self.found {
            None => "Reading the branches…",
            Some(Ok(_)) => "No branch has this name",
            Some(Err(code)) => no_branches(code),
        }
    }

    /// The branches, each with the worktree that has it right below: that shows
    /// something else under the same name. Worktrees without one of these
    /// branches come last.
    pub(in crate::workspace) fn entries(&self) -> Vec<PaletteEntry> {
        let Some(Ok(found)) = &self.found else {
            return Vec::new();
        };
        let start = |start| PaletteCommand::Start(self.asked.clone(), start);
        let branch = |name: &String| PaletteEntry {
            label: name.clone(),
            detail: None,
            shortcut: None,
            command: start(Start::Branch(Some(name.clone()))),
        };
        let worktree = |worktree: &Worktree| PaletteEntry {
            label: worktree
                .branch
                .clone()
                .unwrap_or_else(|| "No branch".into()),
            detail: Some(super::super::hosts::display(&worktree.path)),
            shortcut: Some("Worktree".into()),
            command: start(Start::Worktree(worktree.path.clone())),
        };
        let mut entries = Vec::new();
        for name in &found.branches {
            entries.extend((self.branch.as_ref() != Some(name)).then(|| branch(name)));
            let its = found.worktrees.iter();
            let its = its.filter(|worktree| worktree.branch.as_ref() == Some(name));
            entries.extend(its.map(worktree));
        }
        let is_listed = |name: &String| found.branches.contains(name);
        let others = found.worktrees.iter();
        let others = others.filter(|worktree| !worktree.branch.as_ref().is_some_and(is_listed));
        entries.extend(others.map(worktree));
        entries
    }
}

/// Why there is no list of branches.
pub(in crate::workspace) fn no_branches(code: &str) -> &'static str {
    match code {
        "not_a_repository" => "This folder is in no Git repository",
        _ => "Git could not read the branches",
    }
}

/// What shows it when a pane compares with something else.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shows {
    /// The review itself.
    Review,
    /// The marks of the explorer.
    Marks,
    /// A review that opens: the pane compares nothing yet.
    Another,
}

/// What a pane compares, or would compare.
struct Compared {
    screen: String,
    source: SourceToken,
    directory: String,
    /// What the changes of the branch begin with, as its comparison names it.
    /// None for a comparison of something else.
    base: Option<Option<String>>,
    /// What the changes in view say about that.
    standing: Option<Standing>,
    shows: Shows,
}

fn commits(count: u32) -> String {
    match count {
        1 => "1 commit".into(),
        _ => format!("{count} commits"),
    }
}

fn changed_files(count: usize, is_partial: bool) -> String {
    let files = match count {
        0 if is_partial => return "Some changes may be missing".into(),
        0 => return "No changed files".into(),
        1 => "1 changed file".into(),
        _ => format!("{count} changed files"),
    };
    match is_partial {
        true => format!("At least {files}"),
        false => files,
    }
}

fn unreadable(folders: usize) -> Option<String> {
    match folders {
        0 => None,
        1 => Some("1 folder cannot be read".into()),
        more => Some(format!("{more} folders cannot be read")),
    }
}

/// What a comparison begins with. Until it has been read only its `base` says
/// so.
fn start_name(base: Option<&str>, standing: Option<&Standing>) -> String {
    let since = match (standing, base) {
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

/// The branch that is checked out, with its sign.
fn branch_label(standing: &Standing) -> [AnyElement; 2] {
    let name = standing.branch.as_deref().unwrap_or("No branch");
    let sign = Icon::new(IconName::GitBranch).flex_none();
    let name = div()
        .debug_selector(|| "comparison-branch".into())
        .min_w_0()
        .truncate()
        .child(name.to_owned());
    [
        sign.size(chrome_rems(12.)).into_any_element(),
        name.into_any_element(),
    ]
}

/// How far both branches have gone since, and what is missing in the list.
pub(super) fn facts(heading: &Heading, left_out: usize) -> Vec<String> {
    let since = heading.standing.since.as_ref();
    let ahead = since.filter(|since| since.ahead > 0);
    let behind = since.filter(|since| since.behind > 0);
    let left_out = match left_out {
        0 => None,
        1 => Some("1 file is not shown".to_owned()),
        more => Some(format!("{more} files are not shown")),
    };
    let unlisted = match heading.unlisted {
        0 => None,
        1 => Some("1 more file is not listed".to_owned()),
        more => Some(format!("{more} more files are not listed")),
    };
    (ahead.map(|since| commits(since.ahead)).into_iter())
        .chain(behind.map(|since| format!("{} has {} more", since.name, commits(since.behind))))
        .chain(left_out)
        .chain(unlisted)
        .chain(unreadable(heading.unreadable))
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
    /// Asks the service of a source about a checkout. The channel of the
    /// question closes where it does not answer any.
    pub(in crate::workspace) fn ask_checkout(
        &mut self,
        source: SourceToken,
        question: CheckoutQuestion,
    ) {
        let model = self.model.as_ref();
        if model.is_some_and(|model| model.compares_branches(source.source_id())) {
            let command = WorkerCommand::new(source, Command::AskCheckout(question));
            let _ = self.commands.try_send(command);
        }
    }

    pub(in crate::workspace) fn compares_branches(&self, key: &PaneKey) -> bool {
        let model = self.model.as_ref();
        model.is_some_and(|model| model.compares_branches(key.source_id()))
    }

    fn compared(&self, key: &PaneKey) -> Option<Compared> {
        let (screen, source, record) = self.viewer_record(key)?;
        let entry = self.viewers.get(key);
        let (directory, base, standing, shows) = match record.source.comparison() {
            Some(comparison) => {
                let view = entry.and_then(|entry| entry.diff.as_ref());
                let standing = view.map(|view| view.heading.standing.clone());
                let base = comparison.branch.then(|| comparison.base.clone());
                let standing = standing.filter(|_| comparison.branch);
                (comparison.directory.clone(), base, standing, Shows::Review)
            }
            None => {
                let entry = entry?;
                let folder = entry.folder.as_ref()?;
                let base = match &entry.start {
                    Some(fork) => fork.base.clone(),
                    None => Some(LAST_COMMIT.to_owned()),
                };
                let directory = folder.directory().to_owned();
                // After a failure only the choice says what was compared.
                let standing = entry.standing.clone();
                let standing = standing.filter(|_| folder.changed.error.is_none());
                (directory, Some(base), standing, Shows::Marks)
            }
        };
        Some(Compared {
            screen,
            source,
            directory,
            base,
            standing,
            shows,
        })
    }

    /// The same for a pane that compares nothing yet: a review of its folder.
    fn comparable(&self, key: &PaneKey, cx: &App) -> Option<Compared> {
        let another = || {
            let model = self.model_for_source(key.source_id())?;
            let source = self.execution_token(key.source_id())?;
            Some(Compared {
                screen: model.screen_for(key.pane_id())?.to_owned(),
                source,
                directory: self.folder_of(key, cx)?,
                base: None,
                standing: None,
                shows: Shows::Another,
            })
        };
        self.compared(key).or_else(another)
    }

    /// The branch that a review shows, and what it compares with. `name` is the
    /// pane's title, for a comparison of something else.
    pub(super) fn comparison_label(
        &self,
        key: &PaneKey,
        name: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let compared = self.compared(key);
        let standing = compared.as_ref().and_then(|it| it.standing.as_ref());
        let label = div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(chrome_rems(4.))
            .when(standing.is_some(), |label| {
                label.text_color(rgb(self.appearance.secondary))
            });
        let label = match standing {
            Some(standing) => label.children(branch_label(standing)),
            None => label.child(
                div()
                    .min_w_0()
                    .truncate()
                    .child(super::super::hosts::display(name)),
            ),
        };
        let start =
            compared.and_then(|compared| self.start_button(key, compared, Anchor::TopLeft, cx));
        label.children(start).into_any_element()
    }

    /// The last line of an explorer in a repository: the branch there, what the
    /// marks compare with, and the way to the review.
    pub(super) fn checkout_line(
        &self,
        key: &PaneKey,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let entry = self.viewers.get(key)?;
        let changed = &entry.folder.as_ref()?.changed;
        // Outside a repository there is nothing to say.
        let is_known = entry.standing.is_some() || changed.error.is_some();
        let compared = self
            .compared(key)
            .filter(|_| is_known && self.compares_branches(key))?;
        let says = match changed.error {
            Some(error) => Some(error.to_owned()),
            None => (changed.count()).map(|count| changed_files(count, changed.is_partial())),
        };
        let colors = &self.appearance;
        let branch = compared.standing.as_ref().map(branch_label);
        let review = key.clone();
        let line = div()
            .debug_selector(|| "folder-checkout".into())
            .flex()
            .flex_none()
            .w_full()
            .min_w_0()
            .items_center()
            .h(chrome_rems(28.))
            .gap_1()
            .px_2()
            .overflow_hidden()
            .bg(colors.surface_bg())
            .text_size(chrome_rems(11.))
            .text_color(rgb(colors.secondary))
            .edged_subtle(colors, Relief::Etched, Sides::TOP)
            .children(branch.into_iter().flatten())
            .children(self.start_button(key, compared, Anchor::BottomLeft, cx))
            .child(div().flex_1().min_w_0().truncate().children(says))
            .child(
                Button::new(SharedString::from(format!("folder-review-{key}")))
                    .debug_selector(|| "folder-review".into())
                    .flex_none()
                    .xsmall()
                    .ghost()
                    .label("Review")
                    .tooltip("Review what this branch has changed")
                    .on_click(cx.listener(move |this, _, _, cx| this.review_of(&review, cx))),
            );
        Some(line.into_any_element())
    }

    /// Opens the review of the branch in a folder pane, from where its marks
    /// begin if that is another branch.
    pub(in crate::workspace) fn review_of(&mut self, key: &PaneKey, cx: &mut Context<Self>) {
        let Some(compared) = self.compared(key) else {
            return;
        };
        let base = compared.base.flatten();
        let review = Command::OpenDiff {
            screen: compared.screen,
            pane: key.pane_id().to_owned(),
            directory: compared.directory,
            base: base.filter(|base| base != LAST_COMMIT),
        };
        self.presence.wrote();
        self.send_captured(compared.source, review, cx);
    }

    /// Says what the comparison begins with, and leads to other beginnings.
    fn start_button(
        &self,
        key: &PaneKey,
        compared: Compared,
        anchor: Anchor,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let can_change = self.compares_branches(key);
        if !can_change && compared.base.is_none() {
            return None;
        }
        // A process waits for the verdict on what it has shown.
        let is_awaited = self.viewer_wait(key).is_some();
        let standing = compared.standing.as_ref();
        let label = match &compared.base {
            Some(base) => start_name(base.as_deref(), standing),
            None => "Compare".into(),
        };
        let button = Button::new(SharedString::from(format!("comparison-start-{key}")))
            .debug_selector(|| "comparison-start".into())
            .flex_none()
            .xsmall()
            .ghost()
            .label(label);
        let details = standing.map(start_details);
        if !can_change || is_awaited {
            let reason = match is_awaited {
                true => "A review of this comparison is awaited".to_owned(),
                false => details.unwrap_or_default(),
            };
            return Some(button.disabled(true).tooltip(reason).into_any_element());
        }
        let others = standing.map(|standing| standing.others.clone());
        let menu = StartMenu {
            owner: cx.weak_entity(),
            key: key.clone(),
            others: others.unwrap_or_default(),
            current: compared.base,
        };
        Some(
            button
                .dropdown_caret(true)
                .when_some(details, |button, details| button.tooltip(details))
                .dropdown_menu_with_anchor(anchor, move |list, _, _| menu.build(list))
                .into_any_element(),
        )
    }

    /// Has a pane compare with what was chosen in the list. Branches and folders
    /// of an earlier connection or of another repository can be others.
    pub(in crate::workspace) fn start_chosen(
        &mut self,
        asked: &Asked,
        start: Start,
        cx: &mut Context<Self>,
    ) {
        let compared = self.comparable(&asked.key, cx);
        let why = match &compared {
            Some(now) if now.source != asked.source => "The connection has changed",
            // A shell can have gone elsewhere since. What it was in then counts.
            Some(now) if now.shows == Shows::Another && asked.shows == Shows::Another => "",
            Some(now) if (now.shows, &now.directory) == (asked.shows, &asked.directory) => "",
            Some(_) => "The folder has changed",
            None => "The connection has changed",
        };
        match compared.filter(|_| why.is_empty()) {
            Some(mut compared) => {
                compared.directory = asked.directory.clone();
                self.start_from(&asked.key, compared, start, cx);
            }
            None => {
                self.status = format!("{why}; open the list again");
                cx.notify();
            }
        }
    }

    /// Has a pane compare with something else.
    fn start_at(&mut self, key: &PaneKey, start: Start, cx: &mut Context<Self>) {
        if let Some(compared) = self.comparable(key, cx) {
            self.start_from(key, compared, start, cx);
        }
    }

    fn start_from(
        &mut self,
        key: &PaneKey,
        compared: Compared,
        start: Start,
        cx: &mut Context<Self>,
    ) {
        let (screen, pane) = (compared.screen, key.pane_id().to_owned());
        let (directory, base) = match (start, compared.shows) {
            (Start::Branch(base), Shows::Review) => {
                let set = Command::SetComparison { screen, pane, base };
                self.presence.wrote();
                return self.send_captured(compared.source, set, cx);
            }
            (Start::Branch(base), Shows::Marks) => return self.mark_since(key, base, cx),
            (Start::Branch(base), Shows::Another) => (compared.directory, base),
            (Start::Worktree(directory), _) => (directory, None),
        };
        let command = Command::OpenDiff {
            screen,
            pane,
            directory,
            base,
        };
        self.presence.wrote();
        self.send_captured(compared.source, command, cx);
    }

    /// Has the marks of a folder, and of the file open in it, begin elsewhere.
    fn mark_since(&mut self, key: &PaneKey, base: Option<String>, cx: &mut Context<Self>) {
        if let Some(entry) = self.viewers.get_mut(key) {
            let is_fork = base.as_deref() != Some(LAST_COMMIT);
            entry.start = is_fork.then_some(Fork { base });
            if let Some(folder) = &mut entry.folder {
                folder.changed.want();
            }
        }
        self.sync_viewers(cx);
        cx.notify();
    }

    /// Has the focused pane compare with what the user chooses. The error is for
    /// the user.
    pub(in crate::workspace) fn compare_focused(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let model = self.selected_model();
        let key = model.and_then(|model| Some(model.pane_key(model.focused_pane()?)));
        let key = key.ok_or("Open a terminal or a folder first")?;
        if !self.compares_branches(&key) {
            return Err("The Splitty on that computer is too old for this");
        }
        if self.viewer_wait(&key).is_some() {
            return Err("A review of this comparison is awaited");
        }
        if self.comparable(&key, cx).is_none() {
            return Err("The working directory is not known");
        }
        self.pick_start(&key, window, cx);
        Ok(())
    }

    /// Lists the branches and the other worktrees of the repository that a pane
    /// is in.
    fn pick_start(&mut self, key: &PaneKey, window: &mut Window, cx: &mut Context<Self>) {
        let Some(compared) = self.comparable(key, cx) else {
            return;
        };
        let (reply, mut answer) = mpsc::channel(1);
        let question = CheckoutQuestion::Choices {
            directory: compared.directory.clone(),
            reply,
        };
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
            asked: Asked {
                key: key.clone(),
                source: compared.source,
                directory: compared.directory,
                shows: compared.shows,
            },
            branch: compared.standing.and_then(|standing| standing.branch),
            found: None,
            _answer: waiting,
        };
        self.ask_checkout(compared.source, question);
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
        let compared = self.compared(key);
        let of_branch = compared.is_some_and(|compared| compared.base.is_some());
        let standing = &heading.standing;
        let missing = unreadable(heading.unreadable);
        let says = match &standing.since {
            _ if missing.is_some() => "No changes were found".into(),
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
            .children(missing.map(|missing| {
                div()
                    .debug_selector(|| "comparison-unreadable".into())
                    .child(missing)
            }))
            .children(others)
            .into_any_element()
    }

    /// What is not committed can be shown where the branch cannot be compared.
    pub(super) fn instead_of_branch(
        &self,
        key: &PaneKey,
        cx: &mut Context<Self>,
    ) -> Option<Button> {
        let base = self
            .compared(key)
            .filter(|it| it.shows == Shows::Review)?
            .base?;
        let is_of_other = base.as_deref() != Some(LAST_COMMIT);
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
        let label = label.into();
        let text = div().text_size(chrome_rems(12.)).child(label.clone());
        Button::new(id)
            .small()
            .outline()
            .accessibility_label(label)
            .child(text)
    }
}

#[cfg(test)]
mod tests {
    use super::{changed_files, facts, start_details, start_name, Heading, Standing};
    use splitty_client_core::workspace::diff::Since;

    #[test]
    fn a_comparison_says_what_it_begins_with() {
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
            assert_eq!(start_name(base, None), says);
        }
        let begun = standing(1, 0);
        assert_eq!(start_name(None, Some(&begun)), "since main");
        // On the main branch itself.
        let whole = start_name(None, Some(&Standing::default()));
        assert_eq!(whole, "since the last commit");
        assert_eq!(
            start_details(&begun),
            "1 commit and what is not committed, since this branch left main at 01234567"
        );

        for (count, is_partial, says) in [
            (0, false, "No changed files"),
            (1, false, "1 changed file"),
            (12, false, "12 changed files"),
            (0, true, "Some changes may be missing"),
            (1, true, "At least 1 changed file"),
            (2048, true, "At least 2048 changed files"),
        ] {
            assert_eq!(changed_files(count, is_partial), says);
        }

        let facts = |ahead, behind, left_out, unlisted, unreadable| {
            let heading = Heading {
                standing: standing(ahead, behind),
                unlisted,
                unreadable,
            };
            facts(&heading, left_out)
        };
        assert_eq!(facts(1, 0, 0, 0, 0), ["1 commit"]);
        assert_eq!(
            facts(0, 2, 3, 1, 1),
            [
                "main has 2 commits more",
                "3 files are not shown",
                "1 more file is not listed",
                "1 folder cannot be read"
            ]
        );
    }
}
