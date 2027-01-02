//! Conversation-scoped activity. OS parentage and the native delegation
//! graph are independent, and neither implies that a turn is still running.
use super::amount::in_words;
use super::*;
use crate::workspace::commands::FolderAction;
use crate::workspace::viewer::line_counts;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu, PopupMenuItem};
use std::collections::{BTreeMap, BTreeSet};

fn current(s: &Session) -> bool {
    s.state.stale != Some(true)
        && s.state.source != Some(StateSource::Cached)
        && s.state.status != Status::Offline
}

/// What a subagent does at present, in the order of the list.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Work {
    Waiting,
    Running,
    /// Its agent does not say, or said it a while ago.
    Unknown,
    /// It has answered, failed or was stopped.
    Over,
}

fn work(s: &Session, child: &Session) -> Work {
    let known = current(s) && current(child);
    match child.state.status {
        Status::Idle | Status::Offline | Status::Failed if !waiting(child) => Work::Over,
        _ if known && waiting(child) => Work::Waiting,
        _ if known && working(child) => Work::Running,
        _ => Work::Unknown,
    }
}

fn number(s: &Session, agents: &[(&Session, &Session)], kind: Work) -> usize {
    agents.iter().filter(|(_, a)| work(s, a) == kind).count()
}

fn children<'a>(s: &'a Session, sessions: &'a [Session]) -> Vec<(&'a Session, &'a Session)> {
    let mut by_parent = BTreeMap::<_, Vec<_>>::new();
    for child in sessions {
        if let Some(parent) = worker::starter(child) {
            if child.backend == s.backend {
                by_parent.entry(parent).or_default().push(child);
            }
        }
    }
    let mut result = Vec::new();
    let mut pending = vec![s];
    let mut seen = BTreeSet::from([&s.address]);
    while let Some(parent) = pending.pop() {
        for child in by_parent.remove(&parent.address).unwrap_or_default() {
            if seen.insert(&child.address) {
                result.push((parent, child));
                pending.push(child);
            }
        }
    }
    result.sort_by_cached_key(|(_, child)| {
        let started = child.started_at.as_deref();
        let started = started.and_then(|at| OffsetDateTime::parse(at, &Rfc3339).ok());
        (work(s, child), started)
    });
    result
}

pub(super) fn name(s: &Session) -> &str {
    s.agent_name
        .as_deref()
        .or(s.name.as_deref())
        .or(s.agent_role.as_deref())
        .unwrap_or(&s.id)
}

fn tokens(n: u64) -> String {
    match n {
        0..1_000 => n.to_string(),
        1_000..999_500 => format!("{}k", (n + 500) / 1_000),
        _ => format!("{:.1}M", n as f64 / 1_000_000.),
    }
}

fn settings(s: &Session, info: &worker::SessionContext) -> String {
    let mut fields = Vec::new();
    if let Some(model) = &info.model {
        fields.push(model.clone());
    }
    if let Some(effort) = &info.effort {
        fields.push(format!("Effort {effort}"));
    }
    if let Some(mode) = &info.permissions {
        fields.push(format!("{} {mode}", provider::get(&s.backend).permissions));
    }
    if let Some(mode) = &info.sandbox {
        fields.push(format!("Sandbox {mode}"));
    }
    fields.join("  ·  ")
}

/// How full the context of the model was at its last call. Not every agent
/// records the size of its window, and a guess would be a wrong share.
fn fill(info: &worker::SessionContext) -> Option<(String, Option<f32>)> {
    let used = info.input_tokens?;
    let Some(window) = info.window.filter(|w| *w > 0) else {
        return Some((format!("{} context", tokens(used)), None));
    };
    let share = (used as f64 / window as f64).min(1.) as f32;
    let percent = (share * 100.).round();
    let text = format!("{percent}% of {} context", tokens(window));
    Some((text, Some(share)))
}

/// One of three: usual, high from three quarters on, critical from nine tenths.
pub(super) fn shade<T>(share: f32, [usual, high, critical]: [T; 3]) -> T {
    match share {
        0.9.. => critical,
        0.75.. => high,
        _ => usual,
    }
}

pub(super) fn share_bar(share: f32, cx: &App) -> Div {
    let theme = cx.theme();
    let color = shade(share, [theme.info, theme.warning, theme.danger]);
    let filled = div().h_full().w(relative(share.min(1.)));
    div()
        .flex_none()
        .w(chrome_rems(48.))
        .h(chrome_rems(5.))
        .rounded_full()
        .overflow_hidden()
        .bg(theme.muted_foreground.opacity(0.25))
        .child(filled.rounded_full().bg(color))
}

fn fill_view(info: &worker::SessionContext, cx: &App) -> Option<Div> {
    let (text, share) = fill(info)?;
    let bar = |share| share_bar(share, cx).debug_selector(|| "agent-context".into());
    let view = row().flex_none().gap_1p5().children(share.map(bar));
    Some(view.child(caption(cx).flex_none().child(text)))
}

/// What the folder of an agent is good for. Another conversation can come on
/// display below the open menu, so an entry asks for the folder when chosen.
fn folder_menu(menu: PopupMenu, panel: &WeakEntity<Panel>, splits: bool) -> PopupMenu {
    let entry = |label: &'static str, action: Option<FolderAction>| {
        let panel = panel.clone();
        PopupMenuItem::new(label).on_click(move |_, _, cx| {
            let _ = panel.update(cx, |panel, cx| panel.use_folder(action, cx));
        })
    };
    menu.when(splits, |menu| {
        menu.item(entry("Open Terminal Beside", Some(FolderAction::Split)))
    })
    .item(entry("Open Terminal in New Tab", Some(FolderAction::Tab)))
    .item(entry("Review Changes", Some(FolderAction::Review)))
    .separator()
    .item(entry("Copy Path", None))
}

fn section(label: impl Into<SharedString>, cx: &App) -> Div {
    caption(cx)
        .pt_1()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(cx.theme().foreground)
        .child(label.into())
}

fn process_line(p: &worker::ChildProcess, cx: &App) -> Div {
    let time = OffsetDateTime::from_unix_timestamp(p.started)
        .ok()
        .map(worker::local_time)
        .and_then(|d| {
            d.format(format_description!("[hour]:[minute]:[second]"))
                .ok()
        })
        .unwrap_or_default();
    row()
        .gap_2()
        .flex_wrap()
        .child(
            caption(cx)
                .text_color(cx.theme().foreground)
                .child(format!("{}  ·  PID {}", p.command, p.pid)),
        )
        .child(caption(cx).child(format!(
            "Parent {}  ·  Started {time}  ·  {} MiB  ·  CPU {}s",
            p.parent, p.memory_mib, p.cpu_seconds
        )))
}

/// How often the output on display is read again.
const REREAD: Duration = Duration::from_secs(1);

/// A background shell whose output the user reads.
pub(in crate::workspace::agent) struct OpenShell {
    id: String,
    title: String,
    /// None before the first answer.
    output: Option<worker::ShellOutput>,
    /// The host has nothing of it, at least not any more.
    gone: bool,
    scroll: ScrollHandle,
    _read: Task<()>,
}

/// The turn of the agent is over and only shells that it started go on.
pub(in crate::workspace::agent) fn rests(frame: &Frame, s: &Session) -> bool {
    frame.foreground_finished
        && !frame.waiting_for_background
        && (frame.processes.as_ref()).is_some_and(|p| !p.shells.is_empty())
        && !children_work(frame, s)
}

fn children_work(frame: &Frame, s: &Session) -> bool {
    children(s, &frame.sessions)
        .iter()
        .any(|(_, child)| current(child) && (working(child) || waiting(child)))
}

impl Panel {
    fn toggle_shell(&mut self, id: &str, title: &str, cx: &mut Context<Self>) {
        cx.notify();
        if self.shell.take().is_some_and(|open| open.id == id) {
            return;
        }
        let shell = id.to_owned();
        let read = cx.spawn(async move |panel, cx| loop {
            let (answer, output) = tokio::sync::oneshot::channel();
            let Ok(asked) = panel.update(cx, |panel, _| {
                let request = Request::Shell(shell.clone(), answer);
                panel.details && panel.requests.try_send(request).is_ok()
            }) else {
                return;
            };
            let output = if asked { output.await.ok() } else { None };
            let ended = panel.update(cx, |panel, cx| {
                let shells = panel.frame.processes.as_ref().map(|p| &p.shells);
                let runs = shells.is_some_and(|shells| shells.contains_key(&shell));
                let Some(open) = panel.shell.as_mut().filter(|_| asked) else {
                    return false;
                };
                let output = output.flatten();
                let ended = output.is_none() && !runs;
                let gone = output.is_none();
                if open.gone == gone && (gone || open.output == output) {
                    return ended;
                }
                open.gone = gone;
                // What a shell has printed stays when it ends.
                if let Some(output) = output {
                    if at_chat_end(&open.scroll) {
                        open.scroll.scroll_to_bottom();
                    }
                    open.output = Some(output);
                }
                cx.notify();
                ended
            });
            // Nothing comes from a shell that is gone.
            if !matches!(ended, Ok(false)) {
                return;
            }
            cx.background_executor().timer(REREAD).await;
        });
        let scroll = ScrollHandle::new();
        scroll.scroll_to_bottom();
        self.shell = Some(OpenShell {
            id: id.to_owned(),
            title: title.to_owned(),
            output: None,
            gone: false,
            scroll,
            _read: read,
        });
    }

    /// The line of a shell. It opens the output where the host can read it.
    fn shell_line(&self, id: &str, title: &str, runs: bool, cx: &mut Context<Self>) -> Div {
        let open = self.shell.as_ref().filter(|open| open.id == id);
        let opens = self.frame.shell_output || open.is_some();
        let label = match title.is_empty() {
            true => format!("Shell {id}"),
            false => title.to_owned(),
        };
        let toggle = (id.to_owned(), title.to_owned());
        let muted = cx.theme().muted_foreground;
        let line = row()
            .id(SharedString::from(format!("shell-{id}")))
            .debug_selector(|| "agent-shell".into())
            .gap_2()
            .px_1()
            .rounded_md()
            .when(opens, |line| {
                line.cursor_pointer()
                    .hover(|line| line.bg(cx.theme().muted))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_shell(&toggle.0, &toggle.1, cx)
                    }))
            })
            .child(
                Icon::new(IconName::Terminal)
                    .size(chrome_rems(14.))
                    .text_color(muted),
            )
            .child(div().text_sm().flex_1().min_w_0().truncate().child(label))
            .child(caption(cx).child(if runs { "Running" } else { "Ended" }))
            .when(opens, |line| {
                line.child(
                    Icon::new(match open {
                        Some(_) => IconName::ChevronDown,
                        None => IconName::ChevronRight,
                    })
                    .size(chrome_rems(14.)),
                )
            });
        column()
            .child(line)
            .children(open.map(|open| self.shell_output(open, cx)))
    }

    fn shell_output(&self, open: &OpenShell, cx: &mut Context<Self>) -> Div {
        let text = open.output.as_ref().map_or("", |o| o.text.trim_end());
        let note = match &open.output {
            None if open.gone => Some("The output is not available"),
            None => Some("Reading…"),
            Some(_) if text.is_empty() => Some("Nothing printed yet"),
            Some(output) if output.cut => Some("Only the end of the output"),
            Some(_) => None,
        };
        let copied = text.to_owned();
        let head = row()
            .gap_2()
            .child(div().flex_1())
            .children(note.map(|note| caption(cx).child(note)))
            .when(!text.is_empty(), |head| {
                head.child(
                    icon_button("copy-shell", IconName::Copy, "Copy the output")
                        .xsmall()
                        .on_click(move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(copied.clone()))
                        }),
                )
            });
        let lines = text.lines().map(|line| {
            // An empty line has the height of the others.
            let line = if line.is_empty() { " " } else { line };
            div().child(SharedString::from(line.to_owned()))
        });
        column()
            .pl_5()
            .pb_1()
            .child(head)
            .when(!text.is_empty(), |area| {
                area.child(
                    column()
                        .id("shell-output")
                        .debug_selector(|| "agent-shell-output".into())
                        .max_h(chrome_rems(220.))
                        .overflow_y_scroll()
                        .track_scroll(&open.scroll)
                        .rounded_md()
                        .bg(cx.theme().muted)
                        .px_2()
                        .py_1()
                        .font_family(crate::terminal::terminal_family(cx))
                        .text_size(chrome_rems(11.5))
                        .line_height(chrome_rems(16.))
                        .children(lines),
                )
            })
    }
}

fn processes(
    panel: &Panel,
    mut area: Div,
    tree: &worker::ProcessSnapshot,
    cx: &mut Context<Panel>,
) -> Div {
    let ended = panel.shell.as_ref();
    let ended = ended.filter(|open| !tree.shells.contains_key(&open.id));
    if !tree.shells.is_empty() || ended.is_some() {
        area = area.child(section("Shells", cx));
    }
    area = area.children(ended.map(|open| panel.shell_line(&open.id, &open.title, false, cx)));
    for (id, title) in &tree.shells {
        area = area.child(panel.shell_line(id, title, true, cx));
        for p in tree
            .children
            .iter()
            .filter(|p| p.shell.as_ref() == Some(id))
        {
            area = area.child(process_line(p, cx));
        }
    }
    let mut rest = tree
        .children
        .iter()
        .filter(|p| p.shell.is_none())
        .peekable();
    if rest.peek().is_some() {
        area = area.child(section(
            if tree.shells.is_empty() {
                "Child processes"
            } else {
                "Other child processes"
            },
            cx,
        ));
        for p in rest {
            area = area.child(process_line(p, cx));
        }
    } else if tree.children.is_empty() {
        area = area.child(caption(cx).child("No child processes observed"));
    }
    if tree.truncated {
        area = area.child(caption(cx).child("Showing the first 128 processes"));
    }
    area
}

fn observed_command(t: &Activity) -> bool {
    matches!(
        (t.session.backend(), t.name.as_str()),
        ("codex", "Command") | ("opencode", "bash" | "shell") | ("agy", "run_command" | "bash")
    )
}

fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Turn {
    Active,
    WaitingForWork,
    Background,
    Quiet,
}

fn turn(frame: &Frame, s: &Session, active: bool) -> Turn {
    if !active {
        return Turn::Quiet;
    }
    if frame.waiting_for_background {
        return Turn::WaitingForWork;
    }
    if frame.foreground_finished && children_work(frame, s) {
        return Turn::Background;
    }
    Turn::Active
}

/// A name for a small label, cut at the end of a word where there is one.
pub(super) fn shortened(text: &str, max: usize) -> String {
    let start = excerpt(text, max);
    if start.len() == text.len() {
        return text.to_owned();
    }
    let word = start.rfind(' ').filter(|at| *at * 2 > start.len());
    let start = match text[start.len()..].starts_with(' ') {
        true => start,
        false => word.map_or(start, |at| &start[..at]),
    };
    format!("{}…", start.trim_end())
}

impl Panel {
    fn active_in(&self, s: &Session) -> bool {
        if worker::is_subagent(s) {
            return current(s) && working(s);
        }
        self.active()
    }

    /// The history the user had picked before opening subagents.
    pub(in crate::workspace::agent) fn picked(&self) -> Option<Address> {
        let shown = self.frame.target.as_ref().filter(|t| !t.automatic())?;
        let mut address = &shown.address;
        for _ in 0..16 {
            match self.opened_from.get(address) {
                Some(from) => address = from.as_ref()?,
                None => break,
            }
        }
        Some(address.clone())
    }

    /// Match native IDs only within this conversation. Claude addresses a
    /// child by its local ID, Codex by its thread ID.
    pub(super) fn subagent_by_id(&self, id: &str) -> Option<&Session> {
        let sessions = &self.frame.sessions;
        let current = self.frame.address()?;
        let root = worker::root_of(sessions, current);
        let mut matches = sessions.iter().filter(|s| {
            let own = match s.address.backend() {
                "claude" => s.id.rsplit_once("/subagent/").map(|(_, own)| own),
                "codex" => Some(s.id.as_str()),
                _ => None,
            };
            own == Some(id)
                && s.address.backend() == current.backend()
                && worker::is_subagent(s)
                && worker::root_of(sessions, &s.address) == root
        });
        let agent = matches.next()?;
        matches.next().is_none().then_some(agent)
    }

    /// Show the history of a subagent in place of the conversation.
    pub(super) fn open_subagent(&mut self, address: Address, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        let from = self.frame.target.as_ref().filter(|t| !t.automatic());
        let from = from.map(|t| t.address.clone());
        // One on the way back keeps its place, or the way back is a circle.
        let mut before = from.as_ref();
        while let Some(shown) = before.filter(|shown| **shown != address) {
            before = self.opened_from.get(shown).and_then(Option::as_ref);
        }
        if before.is_none() {
            self.opened_from.insert(address.clone(), from);
        }
        self.choose(Some(address), cx);
    }

    /// Subagents at work, one click away.
    fn subagent_chips(&self, s: &Session, cx: &mut Context<Self>) -> Vec<Button> {
        let agents = children(s, &self.frame.sessions);
        let busy = agents
            .into_iter()
            .map(|(_, a)| a)
            .filter(|a| a.can_read && work(s, a) < Work::Unknown);
        busy.take(if self.compact { 1 } else { 3 })
            .map(|a| {
                let address = a.address.clone();
                Button::new(SharedString::from(format!("subagent-chip-{address}")))
                    .xsmall()
                    .outline()
                    .icon(Icon::new(IconName::GitFork))
                    .label(shortened(name(a), if self.compact { 18 } else { 28 }))
                    .tooltip(format!("{}: {}", status(a), excerpt(name(a), 160)))
                    .debug_selector(|| "agent-subagent-chip".into())
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.open_subagent(address.clone(), cx)),
                    )
            })
            .collect()
    }

    /// What the record says, and before the first answer what the terminal of
    /// this conversation has said.
    pub(in crate::workspace) fn known_context(&self) -> Option<worker::SessionContext> {
        let mut known = self.frame.context.clone();
        // One that was resumed has its own from before.
        let is_answer = |e: &Entry| e.role == Some(ConversationRole::Assistant);
        let is_new = self.frame.ready && !self.frame.entries.iter().any(is_answer);
        let target = self.frame.target.as_ref();
        let own = is_new && target.is_none_or(|t| t.automatic());
        let setup = self
            .live
            .setup()
            .filter(|_| own && self.cli() == Some("claude"));
        if let Some(setup) = setup {
            let known = known.get_or_insert_default();
            let model = known.model.get_or_insert_with(|| setup.model.clone());
            if *model == setup.model && known.effort.is_none() {
                known.effort.clone_from(&setup.effort);
            }
        }
        known
    }

    /// In place of the composer: a subagent takes no messages from the user.
    pub(super) fn subagent_bar(&self, s: &Session, cx: &mut Context<Self>) -> Div {
        let context = self.frame.context.as_ref();
        let settings = context.map(|info| settings(s, info));
        let settings = settings.filter(|text| !text.is_empty()).map(|text| {
            caption(cx)
                .debug_selector(|| "agent-subagent-settings".into())
                .max_w_full()
                .truncate()
                .child(text)
        });
        centered(
            // A narrow pane gives the settings a line of their own.
            row()
                .debug_selector(|| "agent-subagent-bar".into())
                .flex_wrap()
                .gap_x_2()
                .gap_y_1()
                .py_3()
                .child(
                    Button::new("subagent-back")
                        .small()
                        .icon(Icon::new(IconName::ArrowLeft))
                        .label("Back")
                        .tooltip("Back to the conversation that started this subagent")
                        .debug_selector(|| "agent-subagent-back".into())
                        .on_click(cx.listener(|this, _, _, cx| {
                            // A second click can come before the first is answered.
                            if let Some(shown) = this.subagent() {
                                let back = this.opened_from.get(&shown.address);
                                this.choose(back.cloned().flatten(), cx);
                            }
                        })),
                )
                .child(
                    caption(cx)
                        .flex_1()
                        .min_w(chrome_rems(120.))
                        .truncate()
                        .child(format!("Subagent  ·  {}", excerpt(name(s), 120))),
                )
                .children(self.subagent_chips(s, cx))
                .children(settings)
                .children(context.and_then(|info| fill_view(info, cx))),
        )
    }

    /// One or two words for the bar. The line above the composer says more.
    pub(super) fn turn_word(&self, s: &Session) -> &'static str {
        match turn(&self.frame, s, self.active_in(s)) {
            Turn::Background => "Tasks running",
            Turn::WaitingForWork | Turn::Active => "Working",
            Turn::Quiet => "Ready",
        }
    }

    pub(super) fn turn_label(&self, s: &Session) -> &'static str {
        match turn(&self.frame, s, self.active_in(s)) {
            Turn::Background => "Replied · Tasks it started are still running",
            Turn::WaitingForWork => "Waiting for tasks it started",
            Turn::Active => "Working",
            Turn::Quiet => "Ready",
        }
    }

    /// Whether one of these steps runs. A step without a result further up was
    /// interrupted.
    pub(super) fn steps_run(&self, steps: &[&Activity]) -> bool {
        let last = self.frame.tools.last().map(|t| &t.id);
        self.stage() == Stage::Chat
            && !(self.searching || self.prompts)
            && steps.last().map(|t| &t.id) == last
            && steps.iter().any(|t| t.status == ActivityStatus::Started)
            && self
                .session()
                .is_some_and(|s| turn(&self.frame, &s, self.active_in(&s)) == Turn::Active)
    }

    pub(super) fn turn_indication(&self, s: &Session, cx: &App) -> Option<Div> {
        let line = row().gap_2().items_center();
        let accent = agent_color(&s.backend, cx);
        let active = self.active_in(s);
        // The terminal speaks for the conversation, not for its subagents.
        let status = self
            .live
            .status
            .as_ref()
            .filter(|_| !worker::is_subagent(s));
        let doing = status
            .and_then(|status| status.message())
            .map(|text| excerpt(text, 160).to_owned());
        Some(match turn(&self.frame, s, active) {
            Turn::Quiet => return None,
            Turn::Active => line
                .debug_selector(|| "agent-working".into())
                .child(crate::workspace::working::Turning {
                    size: px(14.),
                    color: accent,
                })
                .child(crate::workspace::working::RingAt {
                    place: self.running.clone(),
                    clip: self.scroll.clone(),
                    color: cx.theme().muted_foreground,
                })
                .child(
                    caption(cx)
                        .min_w_0()
                        .truncate()
                        .child(doing.unwrap_or_else(|| "Working…".to_owned())),
                ),
            Turn::WaitingForWork | Turn::Background => line
                .debug_selector(|| "agent-background".into())
                .child(
                    Icon::new(IconName::Clock)
                        .size(chrome_rems(14.))
                        .text_color(accent),
                )
                .child(caption(cx).child(self.turn_label(s))),
        })
    }

    /// The agent goes on until a goal is met or cleared.
    fn has_goal(&self, s: &Session) -> bool {
        self.frame.active_goal == Some(true) && current(s)
    }

    /// The folder of the conversation on display, if it is plain text that is
    /// safe to paste. A chat that has just come back can still show an earlier
    /// conversation, whose folder is no answer.
    pub(in crate::workspace) fn folder(&self) -> Option<String> {
        if self.restoring.is_some() || self.awaited.is_some() {
            return None;
        }
        let folder = self.session()?.cwd.clone()?;
        (!folder.is_empty() && !folder.chars().any(char::is_control)).then_some(folder)
    }

    /// Without an action the path goes to the clipboard.
    fn use_folder(&mut self, action: Option<FolderAction>, cx: &mut Context<Self>) {
        let Some(folder) = self.folder() else {
            self.problem = Some("The folder of the agent is not known now".into());
            return cx.notify();
        };
        let Some(action) = action else {
            return cx.write_to_clipboard(ClipboardItem::new_string(folder));
        };
        let route = self.route.clone();
        let _ = self.owner.update(cx, |workspace, cx| {
            workspace.act_in_folder(&route, folder, action, cx)
        });
    }

    /// Where the agent works, by the branch there. It stays in a narrow chat too:
    /// who talks to several agents tells them apart by it. A click leads there.
    fn checkout_view(&self, checkout: &worker::Checkout, cx: &mut Context<Self>) -> Div {
        let folder = self.folder();
        let place = folder.as_deref().map(|folder| format!(" in {folder}"));
        let amount = self.amount();
        let place = match amount {
            Some(amount) => format!("{}: {}", place.unwrap_or_default(), in_words(amount)),
            None => place.unwrap_or_default(),
        };
        let theme = cx.theme();
        let (added, removed) = amount.map_or((0, 0), |it| (it.added, it.removed));
        let counts = line_counts(added, removed, theme.success, theme.danger);
        let (icon, tip) = match checkout.detached {
            true => (IconName::Folder, format!("No branch is checked out{place}")),
            false => (
                IconName::GitBranch,
                format!("Branch {}{place}", checkout.name),
            ),
        };
        let button = Button::new("agent-checkout")
            .ghost()
            .xsmall()
            .debug_selector(|| "agent-checkout".into())
            .min_w_0()
            .max_w_full()
            .tooltip(tip)
            .child(
                row()
                    .min_w_0()
                    .gap_1()
                    .child(
                        Icon::new(icon)
                            .flex_none()
                            .size(chrome_rems(12.))
                            .text_color(cx.theme().muted_foreground),
                    )
                    .child(
                        caption(cx)
                            .min_w_0()
                            .truncate()
                            .child(checkout.name.clone()),
                    )
                    .children(amount.map(|_| {
                        caption(cx)
                            .debug_selector(|| "agent-branch-amount".into())
                            .flex()
                            .flex_none()
                            .gap_1()
                            .children(counts)
                    }))
                    .when(folder.is_some(), |row| {
                        row.child(
                            Icon::new(IconName::ChevronUp)
                                .flex_none()
                                .size(chrome_rems(12.))
                                .text_color(cx.theme().muted_foreground),
                        )
                    }),
            );
        let width = if amount.is_some() { 290. } else { 220. };
        let place = div().min_w_0().max_w(chrome_rems(width));
        if folder.is_none() {
            return place.child(button);
        }
        let (owner, route, panel) = (self.owner.clone(), self.route.clone(), cx.weak_entity());
        place.child(
            button.dropdown_menu_with_anchor(Anchor::BottomLeft, move |menu, _, cx| {
                let owner = owner.upgrade();
                let splits = owner.is_some_and(|owner| owner.read(cx).splits(&route));
                folder_menu(menu, &panel, splits)
            }),
        )
    }

    fn goal_toggle(&self, s: &Session, cx: &mut Context<Self>) -> Option<Button> {
        let toggle = Button::new("goal")
            .ghost()
            .xsmall()
            .debug_selector(|| "agent-goal".into())
            .icon(Icon::new(if self.goal_open {
                IconName::ChevronDown
            } else {
                IconName::ChevronRight
            }))
            .label("Goal active")
            .tooltip("The agent goes on until its goal is met. Click to read it")
            .on_click(cx.listener(|this, _, _, cx| {
                this.goal_open = !this.goal_open;
                cx.notify();
            }));
        self.has_goal(s).then_some(toggle)
    }

    pub(super) fn goal_text(&self, s: &Session, cx: &App) -> Option<impl IntoElement> {
        let text = self.frame.goal.as_deref();
        let text = text.unwrap_or("The host does not report the text of this goal.");
        (self.goal_open && self.has_goal(s)).then(|| {
            div()
                .id("agent-goal-text")
                .debug_selector(|| "agent-goal-text".into())
                .max_h(chrome_rems(120.))
                .overflow_y_scroll()
                .px_3()
                .py_2()
                .rounded_md()
                .bg(cx.theme().muted.opacity(0.4))
                .text_sm()
                .child(text.to_owned())
                .child(caption(cx).pt_1().child("/goal clear ends it"))
        })
    }

    fn todos(&self, s: &Session) -> Option<&[Todo]> {
        let todos = self.frame.todos.as_slice();
        (!todos.is_empty() && current(s)).then_some(todos)
    }

    fn todo_toggle(&self, s: &Session, cx: &mut Context<Self>) -> Option<Button> {
        let todos = self.todos(s)?;
        let beyond = self.frame.todos_beyond;
        let done = todos.iter().filter(|todo| todo.done).count() + beyond;
        let icon = if self.todos_open {
            IconName::ChevronDown
        } else {
            IconName::ChevronRight
        };
        let toggle = Button::new("todos")
            .ghost()
            .xsmall()
            .debug_selector(|| "agent-todos".into())
            .icon(Icon::new(icon))
            .label(format!("Tasks {done}/{}", todos.len() + beyond))
            .tooltip("The task list that the agent keeps. Click to read it")
            .on_click(cx.listener(|this, _, _, cx| {
                this.todos_open = !this.todos_open;
                cx.notify();
            }));
        Some(toggle)
    }

    pub(super) fn todo_list(&self, s: &Session, cx: &App) -> Option<impl IntoElement> {
        let todos = self.todos(s).filter(|_| self.todos_open)?;
        let count = |is: fn(&Todo) -> bool| todos.iter().filter(|todo| is(todo)).count();
        let counts = [
            (count(|t| t.started), "in progress"),
            (count(|t| !t.started && !t.done), "open"),
            (count(|t| t.done) + self.frame.todos_beyond, "done"),
        ];
        let counts = counts.iter().filter(|(count, _)| *count > 0);
        let counts = counts.map(|(count, state)| format!("{count} {state}"));
        let counts = counts.collect::<Vec<_>>().join(" · ");
        let rows = todos.iter().map(|todo| {
            let muted = cx.theme().muted_foreground;
            let (icon, sign, text) = match (todo.started, todo.done) {
                (true, _) => (IconName::ArrowRight, cx.theme().info, cx.theme().foreground),
                (_, true) => (IconName::Check, muted, muted),
                _ => (IconName::Circle, muted, cx.theme().foreground),
            };
            row()
                .gap_2()
                .child(
                    Icon::new(icon)
                        .size(chrome_rems(12.))
                        .flex_none()
                        .text_color(sign),
                )
                .child(div().min_w_0().text_color(text).child(todo.subject.clone()))
        });
        Some(
            div()
                .id("agent-todo-list")
                .debug_selector(|| "agent-todo-list".into())
                .max_h(chrome_rems(180.))
                .overflow_y_scroll()
                .px_3()
                .py_2()
                .rounded_md()
                .bg(cx.theme().muted.opacity(0.4))
                .text_sm()
                .child(caption(cx).pb_1().child(counts))
                .children(rows),
        )
    }

    fn toggle_activity(&mut self, cx: &mut Context<Self>) {
        self.settings.open = false;
        self.details = !self.details;
        self.finished = false;
        self.shell = None;
        let _ = self.requests.try_send(Request::Details(self.details));
        cx.notify();
    }

    /// How many subagents need the user and how many work. The line says
    /// nothing about those that are over.
    fn subagents_at_work(
        &self,
        s: &Session,
        agents: &[(&Session, &Session)],
        cx: &mut Context<Self>,
    ) -> Vec<Stateful<Div>> {
        let accent = agent_color(&s.backend, cx);
        let label = |n: usize, word: &str| format!("{} {word}", count(n, "subagent", "subagents"));
        let needing = number(s, agents, Work::Waiting);
        let working = number(s, agents, Work::Running);
        let needing = (needing > 0).then(|| {
            let color = cx.theme().warning;
            let dot = div().size(chrome_rems(7.)).rounded_full().bg(color);
            let word = if needing == 1 {
                "needs you"
            } else {
                "need you"
            };
            let text = label(needing, word);
            (
                "agent-subagents-waiting",
                color,
                text,
                dot.into_any_element(),
            )
        });
        let working = (working > 0).then(|| {
            let size = px(12.);
            let sign = crate::workspace::working::Turning {
                size,
                color: accent,
            };
            let text = label(working, "working");
            (
                "agent-subagents-working",
                accent,
                text,
                sign.into_any_element(),
            )
        });
        needing
            .into_iter()
            .chain(working)
            .map(|(id, color, text, sign)| {
                caption(cx)
                    .id(id)
                    .debug_selector(move || id.into())
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_1p5()
                    .px_2()
                    .rounded_full()
                    .cursor_pointer()
                    .bg(color.opacity(0.15))
                    .hover(move |badge| badge.bg(color.opacity(0.25)))
                    .text_color(cx.theme().foreground)
                    .child(sign)
                    .child(text)
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_activity(cx)))
            })
            .collect()
    }

    /// One subagent of the list. It opens its history if that can be read.
    fn subagent_line(
        &self,
        s: &Session,
        (parent, child): (&Session, &Session),
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let mut label = excerpt(name(child), 90).to_owned();
        if let Some(role) = child.agent_role.as_deref().filter(|v| *v != name(child)) {
            label.push_str(&format!(" · {}", excerpt(role, 40)));
        }
        if let Some(model) = child.ext.get("model").and_then(|v| v.as_str()) {
            label.push_str(&format!(" · {}", excerpt(model, 50)));
        }
        if let Some(effort) = child.ext.get("effort").and_then(|v| v.as_str()) {
            label.push_str(&format!(" · Effort {}", excerpt(effort, 20)));
        }
        if parent.address != s.address {
            label.push_str(&format!(" · via {}", excerpt(name(parent), 45)));
        }
        let work = work(s, child);
        let state = match work {
            // They stand below their number, which says it.
            Work::Over if child.state.status != Status::Failed => None,
            Work::Unknown if child.state.status == Status::Unknown => {
                Some("Activity unknown".to_owned())
            }
            Work::Unknown => Some("Last known · stale".to_owned()),
            _ => Some(status(child)),
        };
        let size = chrome_rems(14.);
        let sign = if work == Work::Running {
            let color = agent_color(&s.backend, cx);
            let size = px(14.);
            crate::workspace::working::Turning { size, color }.into_any_element()
        } else {
            let color = match work {
                Work::Waiting => cx.theme().warning,
                _ => cx.theme().muted_foreground,
            };
            let icon = Icon::new(IconName::GitFork).size(size);
            icon.text_color(color).into_any_element()
        };
        let address = child.address.clone();
        let opens = child.can_read;
        row()
            .id(SharedString::from(format!("subagent-{address}")))
            .debug_selector(move || match work {
                Work::Over => "agent-finished-subagent".into(),
                _ => "agent-subagent".into(),
            })
            .gap_2()
            .px_1()
            .rounded_md()
            .when(opens, |line| {
                line.cursor_pointer()
                    .hover(|line| line.bg(cx.theme().muted))
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.open_subagent(address.clone(), cx)),
                    )
            })
            .child(sign)
            .child(
                div()
                    .text_sm()
                    .flex_1()
                    .min_w_0()
                    .when(work == Work::Over, |label| {
                        label.text_color(cx.theme().muted_foreground)
                    })
                    .child(label),
            )
            .children(state.map(|state| caption(cx).child(state)))
            .when(opens, |line| {
                line.child(Icon::new(IconName::ChevronRight).size(size))
            })
    }

    /// Those at work, and those that are over behind one line.
    fn subagent_list(
        &self,
        mut area: Div,
        s: &Session,
        agents: &[(&Session, &Session)],
        cx: &mut Context<Self>,
    ) -> Div {
        const SHOWN: usize = 100;
        if agents.is_empty() {
            return area;
        }
        area = area.child(section("Subagents", cx));
        let over = agents.partition_point(|(_, a)| work(s, a) < Work::Over);
        let (at_work, over) = agents.split_at(over);
        for agent in at_work.iter().take(SHOWN) {
            area = area.child(self.subagent_line(s, *agent, cx));
        }
        if !over.is_empty() {
            let fold = Button::new("finished-subagents")
                .ghost()
                .xsmall()
                .debug_selector(|| "agent-finished-subagents".into())
                .icon(Icon::new(if self.finished {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronRight
                }))
                .label(format!("{} finished", over.len()))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.finished = !this.finished;
                    cx.notify();
                }));
            area = area.child(row().child(fold));
        }
        let over = if self.finished { over } else { &[] };
        for agent in over.iter().rev().take(SHOWN) {
            area = area.child(self.subagent_line(s, *agent, cx));
        }
        if at_work.len().max(over.len()) > SHOWN {
            area = area.child(caption(cx).child("Showing 100 of them"));
        }
        area
    }

    pub(super) fn activity(&self, s: &Session, cx: &mut Context<Self>) -> Div {
        let agents = children(s, &self.frame.sessions);
        let mut summary = Vec::new();
        let tree =
            self.frame.processes.as_ref().filter(|_| {
                current(s) && self.frame.target.as_ref().is_some_and(|t| t.automatic())
            });
        let native = self
            .frame
            .tools
            .iter()
            .rev()
            .filter(|t| t.session == s.address && observed_command(t))
            .collect::<Vec<_>>();
        let running = native
            .iter()
            .filter(|t| t.status == ActivityStatus::Started)
            .count();
        // Other processes, such as MCP servers, run all the time.
        if let Some(tree) = tree.filter(|tree| !tree.shells.is_empty()) {
            summary.push(count(tree.shells.len(), "shell", "shells"));
        }
        if current(s) && running > 0 {
            summary.push(format!("{running} commands in progress"));
        }
        let unknown = number(s, &agents, Work::Unknown);
        if unknown > 0 {
            summary.push(count(unknown, "subagent", "subagents"));
        }
        let mut known = self.known_context();
        let mode = known.as_mut().and_then(|ctx| {
            let mode = provider::get(&s.backend).mode(ctx.effort.as_deref())?;
            ctx.effort = None;
            (current(s) && self.is_live() && !self.checks() && !self.is_silent(cx)).then_some(mode)
        });
        let info = known.as_ref().map(|ctx| settings(s, ctx));
        let info = info.filter(|text| !text.is_empty());
        let context = self.frame.context.as_ref();
        // The open list names them as well.
        let chips = (!self.details).then(|| self.subagent_chips(s, cx));
        let toggle = Button::new("activity")
            .ghost()
            .xsmall()
            .debug_selector(|| "agent-activity".into())
            .icon(Icon::new(if self.details {
                IconName::ChevronDown
            } else {
                IconName::ChevronRight
            }))
            .label("Activity")
            .tooltip("Processes, subagents and session details")
            .on_click(cx.listener(|this, _, _, cx| this.toggle_activity(cx)));
        let summary = summary.join("  ·  ");
        let room_for_settings = !self.compact || summary.is_empty();
        let checkout = self.frame.checkout.as_ref();
        // A narrow pane gives the chips lines of their own. Where the agent
        // works stands apart from its model, which has the other end.
        let mut bar = row()
            .flex_wrap()
            .gap_x_2()
            .gap_y_1()
            .child(toggle)
            .children(checkout.map(|c| self.checkout_view(c, cx)))
            .children(self.subagents_at_work(s, &agents, cx))
            .children(self.goal_toggle(s, cx))
            .children(mode.map(|label| {
                caption(cx)
                    .flex_none()
                    .debug_selector(|| "agent-session-mode".into())
                    .text_color(cx.theme().foreground)
                    .child(label)
            }))
            .children(self.todo_toggle(s, cx))
            .children(chips.into_iter().flatten());
        if !summary.is_empty() {
            bar = bar.child(
                caption(cx)
                    .min_w_0()
                    .truncate()
                    .text_color(cx.theme().foreground)
                    .child(summary),
            );
        }
        bar = bar.child(div().flex_1());
        if let Some(text) = info.as_ref().filter(|_| room_for_settings && !self.details) {
            bar = bar.child(
                caption(cx)
                    .debug_selector(|| "agent-settings".into())
                    .min_w_0()
                    .truncate()
                    .child(text.clone()),
            );
        }
        bar = bar.children(context.and_then(|info| fill_view(info, cx)));
        bar = bar.children(self.limits_toggle(cx));
        if !self.details {
            return bar;
        }
        let mut body = column().gap_1().px_2().pb_2();
        if !current(s) {
            body = body.child(
                caption(cx)
                    .text_color(cx.theme().warning)
                    .child("Live activity unavailable · last observations only"),
            );
        }
        body = self.subagent_list(body, s, &agents, cx);
        if let Some(tree) = tree {
            body = processes(self, body, tree, cx);
        } else {
            body = body.child(caption(cx).child("No verified process tree for this session"));
        }
        if !native.is_empty() {
            body = body.child(section("Recent commands", cx));
            for t in native.iter().take(12) {
                body = body.child(caption(cx).child(format!(
                    "{} · {}",
                    t.status,
                    self.tool_summary(t)
                )));
            }
        }
        if let Some(text) = info {
            body = body
                .child(section("Last observed settings and context", cx))
                .child(caption(cx).child(text));
        }
        if let Some(usage) = &self.frame.usage {
            body = body.child(caption(cx).child(usage.clone()));
        }
        body = body.children(self.limits_details(true, cx));
        let inspector = column().gap_1().child(bar).child(
            div()
                .id("session-details")
                .max_h(chrome_rems(if self.shell.is_some() { 340. } else { 185. }))
                .overflow_y_scroll()
                .child(body),
        );
        let commands = provider::get(&s.backend).shortcuts;
        if self.stage() == Stage::Chat && !commands.is_empty() {
            let mut actions = row().flex_wrap().gap_1();
            for &cmd in commands {
                actions = actions.child(
                    Button::new(cmd)
                        .xsmall()
                        .outline()
                        .label(cmd)
                        .debug_selector(move || format!("agent-native-{cmd}"))
                        .tooltip(format!("Run {cmd}"))
                        .disabled(self.locked())
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.run(cmd.to_owned(), window, cx)
                        })),
                );
            }
            return inspector.child(actions);
        }
        inspector
    }
}

#[cfg(test)]
mod tests {
    use super::{
        children, number, settings, status, work, worker, Address, Session, StateSource, Status,
        Work,
    };
    use agentctl_protocol::SessionState;

    #[test]
    fn nested_agents_include_only_the_selected_branch_and_separate_stale_evidence() {
        let session = |id, status, parent: Option<&Session>| {
            let mut s = Session::new(
                Address::new("claude", id).unwrap(),
                SessionState::new(status),
            );
            s.parent = parent.map(|p| p.address.clone());
            s
        };
        let mut root = session("root", Status::Busy, None);
        let done = session("done", Status::Idle, Some(&root));
        let mut stale = session("lost", Status::Busy, Some(&root));
        stale.state.stale = Some(true);
        let mut busy = session("writer", Status::Busy, Some(&done));
        busy.state.source = Some(StateSource::Transcript);
        let awaiting = session("waiting", Status::Waiting, Some(&busy));
        let other = session("different", Status::Busy, None);
        let unrelated = session("not-selected", Status::Busy, Some(&other));
        let mut second = session("second", Status::Busy, Some(&root));
        second.started_at = Some("2026-01-01T00:00:00Z".into());
        let mut third = session("third", Status::Busy, Some(&root));
        third.started_at = Some("2026-01-01T00:00:00.5Z".into());
        // Also tolerate a cycle coming from a provider.
        root.parent = Some(awaiting.address.clone());
        let rows = [
            root.clone(),
            third,
            second,
            done,
            stale,
            busy,
            awaiting,
            other,
            unrelated,
        ];
        let found = children(&root, &rows);
        assert_eq!(
            found.iter().map(|(_, s)| s.id.as_str()).collect::<Vec<_>>(),
            ["waiting", "writer", "second", "third", "lost", "done"]
        );
        assert_eq!(found[0].0.id, "writer");
        let kinds = [Work::Waiting, Work::Running, Work::Unknown, Work::Over];
        assert_eq!(kinds.map(|kind| number(&root, &found, kind)), [1, 3, 1, 1]);
        assert_eq!(status(found[1].1), "Working");
        // Nobody can say who works while the listing is an old one.
        let mut old = root.clone();
        old.state.stale = Some(true);
        assert_eq!(kinds.map(|kind| number(&old, &found, kind)), [0, 0, 5, 1]);
        // Its process has ended, and with it what ran inside.
        let mut over = found[1].1.clone();
        for status in [Status::Offline, Status::Failed, Status::Idle] {
            over.state.status = status;
            assert_eq!(work(&root, &over), Work::Over);
        }
        let ctx = worker::SessionContext {
            model: Some("Demo".into()),
            effort: Some("high".into()),
            permissions: Some("plan".into()),
            input_tokens: Some(100),
            ..Default::default()
        };
        assert_eq!(settings(&root, &ctx), "Demo  ·  Effort high  ·  Mode plan");
        assert_eq!(super::fill(&ctx), Some(("100 context".into(), None)));
        let ctx = worker::SessionContext {
            window: Some(400),
            ..ctx
        };
        assert_eq!(
            super::fill(&ctx),
            Some(("25% of 400 context".into(), Some(0.25)))
        );
        assert_eq!(
            [999, 203_930, 999_499, 999_500].map(super::tokens),
            ["999", "204k", "999k", "1.0M"]
        );
    }
}

#[cfg(test)]
mod turn_tests {
    use super::{working, Address, Frame, Session, StateSource, Status, Turn};
    use agentctl_protocol::SessionState;

    fn turn(frame: &Frame, s: &Session) -> Turn {
        super::turn(frame, s, working(s))
    }

    #[test]
    fn a_long_name_ends_after_a_word() {
        use super::shortened;
        assert_eq!(shortened("Review the parser", 28), "Review the parser");
        let long = "Fresh reader answers questions about the text";
        assert_eq!(shortened(long, 28), "Fresh reader answers…");
        assert_eq!(shortened(long, 20), "Fresh reader answers…");
        assert_eq!(
            shortened("a_name_without_any_blank_in_it", 10),
            "a_name_wit…"
        );
        assert_eq!(shortened("a very_long_second_word", 10), "a very_lon…");
    }

    #[test]
    fn idle_turns_stay_ready_with_live_children_and_waits_need_evidence() {
        let mut parent = Session::new(
            Address::new("claude", "parent").unwrap(),
            SessionState::new(Status::Idle),
        );
        let mut child = Session::new(
            Address::new("claude", "child").unwrap(),
            SessionState::new(Status::Busy),
        );
        child.parent = Some(parent.address.clone());
        let mut f = Frame {
            sessions: vec![child],
            ..Default::default()
        };
        assert_eq!(turn(&f, &parent), Turn::Quiet);
        parent.state.status = Status::Busy;
        assert_eq!(turn(&f, &parent), Turn::Active);
        f.foreground_finished = true;
        assert_eq!(turn(&f, &parent), Turn::Background);
        assert!(!super::rests(&f, &parent));
        // A server that it left running is nothing that the agent does.
        f.sessions[0].state.status = Status::Idle;
        assert!(!super::rests(&f, &parent));
        let shells = [("task1".to_owned(), String::new())].into();
        f.processes = Some(super::worker::ProcessSnapshot {
            shells,
            ..Default::default()
        });
        assert!(super::rests(&f, &parent));
        f.sessions[0].state.status = Status::Busy;
        assert!(!super::rests(&f, &parent));
        f.sessions[0].state.stale = Some(true);
        assert_eq!(turn(&f, &parent), Turn::Active);
        f.waiting_for_background = true;
        assert_eq!(turn(&f, &parent), Turn::WaitingForWork);
        parent.state.status = Status::Waiting;
        assert_eq!(turn(&f, &parent), Turn::Quiet);
        parent.state.status = Status::Busy;
        parent.state.source = Some(StateSource::Cached);
        assert_eq!(turn(&f, &parent), Turn::Quiet);
    }
}
