//! File explorer, shell profiles and agent launchers for one captured tab.
use super::*;
use gpui_kit::Modifiers;
use splitty_client_core::hub::machine_of;
use splitty_client_core::shell_profiles::{AgentCli, AgentLaunch, TabProgram};

#[derive(Clone, Debug, PartialEq, Eq)]
enum Choice {
    Files,
    Shell(String),
    Agent(AgentCli),
}

fn available(snapshot: &ShellProfilesSnapshot, agents: bool) -> Vec<Choice> {
    snapshot
        .state()
        .profiles
        .iter()
        .filter(|p| p.enabled && p.available)
        .map(|p| Choice::Shell(p.id.clone()))
        .chain(snapshot.agents().filter(|_| agents).map(Choice::Agent))
        .collect()
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Confirmation {
    cli: AgentCli,
    nonce: Uuid,
}

/// Shared accents for the tab picker, the pane header and chat avatars.
pub(super) fn agent_color(backend: &str, cx: &App) -> Hsla {
    let (dark, light) = match backend {
        "claude" => (0xe88761, 0xba4b20),
        "codex" => (0x78b5ff, 0x1767be),
        "agy" => (0xb99aff, 0x7541cc),
        _ => return cx.theme().info,
    };
    rgb(if cx.theme().mode.is_dark() {
        dark
    } else {
        light
    })
    .into()
}

fn agent_name(cli: AgentCli) -> &'static str {
    match cli {
        AgentCli::Claude => "Claude Code",
        AgentCli::Codex => "Codex",
        AgentCli::Agy => "Antigravity",
    }
}

struct ProfileSource {
    owner: SourceToken,
    route: Option<TerminalToken>,
    files: bool,
    slot: LayoutKey,
    /// What the group showed when the menu was opened: the terminal, or a
    /// document in front of it.
    shown: String,
}

#[cfg(all(test, feature = "ui-test-support"))]
mod view_tests {
    use super::{Destination, Workspace};
    use gpui_kit::{
        px, size, AppContext, Entity, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent,
        TestAppContext, VisualTestContext,
    };
    use splitty_client_core::{native_workspace::Worker, workspace::WindowWorkspace};
    use std::{
        cell::RefCell,
        rc::Rc,
        sync::{atomic::AtomicBool, Arc},
    };
    use uuid::Uuid;

    fn with_view(run: impl FnOnce(&mut VisualTestContext, Entity<Workspace>)) {
        let mut app = TestAppContext::single();
        app.update(gpui_kit::init);
        let content = Rc::new(RefCell::new(None));
        let (_, window) = app.add_window_view({
            let content = content.clone();
            move |window, cx| {
                let view = cx.new(|cx| {
                    let (workspace, worker) = Workspace::new_with_worker(
                        false,
                        Arc::new(AtomicBool::new(false)),
                        window,
                        cx,
                        |_, _, _| Worker::ui_test_fixture(),
                    );
                    worker.shutdown().unwrap();
                    workspace
                });
                *content.borrow_mut() = Some(view.clone());
                gpui_kit::base::Root::new(view, window, cx)
            }
        });
        run(window, content.borrow_mut().take().unwrap());
    }

    fn click(window: &mut VisualTestContext, position: gpui_kit::Point<gpui_kit::Pixels>) {
        window.simulate_event(MouseDownEvent {
            button: MouseButton::Left,
            position,
            click_count: 1,
            modifiers: Modifiers::default(),
            first_mouse: false,
        });
        window.simulate_event(MouseUpEvent {
            button: MouseButton::Left,
            position,
            click_count: 1,
            modifiers: Modifiers::default(),
        });
    }

    #[test]
    fn picker_follows_its_group_arrow_and_stays_inside_window() {
        with_view(|window, view| {
            let connection = Uuid::new_v4();
            let mut model = WindowWorkspace::new(connection);
            model.ui_test_local_screen_fixture("Work").unwrap();
            let owner = model.lifecycle_token();
            model.ui_test_reviews(owner.source_id());
            model
                .source_mut(owner.source_id())
                .unwrap()
                .apply_snapshot(
                    connection,
                    &serde_json::json!({"type":"mux.screen_snapshot","screen":{
                        "id":"work","revision":2,
                        "root":{"type":"split","id":"split","axis":"horizontal",
                            "sizes":[1,1],"children":[
                                {"type":"slot","id":"left","paneIds":["p0"],"activePaneId":"p0"},
                                {"type":"slot","id":"right","paneIds":["p1"],"activePaneId":"p1"}
                            ]},
                        "panes":{"p0":{"id":"p0","sessionId":"s0"},
                                 "p1":{"id":"p1","sessionId":"s1"}},
                        "sessions":{"s0":{"id":"s0","status":"running","cwd":"/work/project"},
                                    "s1":{"id":"s1","status":"running"}}
                    }}),
                )
                .unwrap();
            model
                .source_mut(owner.source_id())
                .unwrap()
                .observe_spawn(connection, "p0", "s0");
            model
                .source_mut(owner.source_id())
                .unwrap()
                .observe_spawn(connection, "p1", "s1");
            window.update(|window, cx| {
                view.update(cx, |workspace, cx| {
                    workspace.model = Some(model);
                    workspace.destination = Destination::Screens;
                    cx.notify();
                });
                window.draw(cx).clear(cx);
            });
            window.simulate_resize(size(px(900.), px(500.)));
            window.update(|window, cx| window.draw(cx).clear(cx));
            let left_arrow = window.debug_bounds("shell-profile-trigger-left").unwrap();
            click(window, left_arrow.center());
            let open_focus = window.update(|window, cx| window.focused(cx));
            window.update(|_, cx| assert!(view.read(cx).profile_picker.is_some()));
            window.update(|window, cx| window.draw(cx).clear(cx));
            let left_menu = window.debug_bounds("shell-profile-picker").unwrap();
            assert!(window.debug_bounds("file-explorer").is_some());
            window.update(|_, cx| {
                let workspace = view.read(cx);
                let picker = workspace.profile_picker.as_ref().unwrap();
                assert_eq!(
                    workspace.explorer_path(&picker.source).as_deref(),
                    Some("/work/project")
                );
            });
            let left_delta = (f32::from(left_menu.left()) - f32::from(left_arrow.left())).abs();
            assert!(left_delta <= 1., "left arrow/menu delta: {left_delta}");
            assert!(left_menu.top() >= left_arrow.bottom());

            window.simulate_keystrokes("escape");
            let after_focus = window.update(|window, cx| window.focused(cx));
            assert!(
                after_focus.is_some(),
                "Escape must return focus to the arrow"
            );
            assert_ne!(after_focus, open_focus, "the popup must release focus");
            window.update(|_, cx| assert!(view.read(cx).profile_picker.is_none()));
            window.simulate_keystrokes("enter");
            window.update(|_, cx| assert!(view.read(cx).profile_picker.is_some()));
            window.simulate_keystrokes("escape");
            window.update(|_, cx| assert!(view.read(cx).profile_picker.is_none()));
            // The one-shot bypass has a separate, click-only confirmation.
            click(window, left_arrow.center());
            window.update(|window, cx| {
                view.update(cx, |workspace, cx| {
                    workspace.profile_picker.as_mut().unwrap().confirmation =
                        Some(super::Confirmation {
                            cli: super::AgentCli::Codex,
                            nonce: Uuid::new_v4(),
                        });
                    cx.notify();
                });
                window.draw(cx).clear(cx);
            });
            assert!(window.debug_bounds("agent-confirmation").is_some());
            window.simulate_keystrokes("enter down enter");
            window.update(|_, cx| {
                assert!(view
                    .read(cx)
                    .profile_picker
                    .as_ref()
                    .unwrap()
                    .confirmation
                    .is_some())
            });
            window.simulate_keystrokes("escape");
            window.update(|_, cx| assert!(view.read(cx).profile_picker.is_none()));
            click(window, left_arrow.center());
            window.update(|_, cx| {
                assert!(view
                    .read(cx)
                    .profile_picker
                    .as_ref()
                    .unwrap()
                    .confirmation
                    .is_none())
            });
            window.simulate_keystrokes("escape");
            // A document in front of the terminal leaves it the menu.
            window.update(|window, cx| {
                view.update(cx, |workspace, cx| {
                    let model = workspace.model.as_mut().unwrap();
                    let mut source = model.source_mut(owner.source_id()).unwrap();
                    let event = serde_json::json!({"type":"mux.screen_snapshot","screen":{
                        "id":"work","revision":3,
                        "root":{"type":"split","id":"split","axis":"horizontal",
                            "sizes":[1,1],"children":[
                                {"type":"slot","id":"left","paneIds":["p0","v0"]},
                                {"type":"slot","id":"right","paneIds":["p1"],"activePaneId":"p1"}
                            ]},
                        "panes":{"p0":{"id":"p0","sessionId":"s0"},
                                 "p1":{"id":"p1","sessionId":"s1"},
                                 "v0":{"id":"v0","role":"viewer","viewer":{
                                    "source":{"kind":"file","path":"/plan.md"},
                                    "originPaneId":"p0","revision":1}}},
                        "sessions":{"s0":{"id":"s0","status":"running"},
                                    "s1":{"id":"s1","status":"running"}}
                    }});
                    source.apply_snapshot(connection, &event).unwrap();
                    source.select_tab("v0");
                    cx.notify();
                });
                window.draw(cx).clear(cx);
            });
            let arrow = window.debug_bounds("shell-profile-trigger-left").unwrap();
            click(window, arrow.center());
            window.update(|_, cx| {
                let picker = view.read(cx).profile_picker.as_ref().unwrap();
                assert_eq!(picker.source.route.as_ref().unwrap().pane_id(), "p0");
            });
            window.simulate_keystrokes("escape");
            window.update(|_, cx| assert!(view.read(cx).profile_picker.is_none()));
            window.simulate_resize(size(px(520.), px(380.)));
            window.update(|window, cx| window.draw(cx).clear(cx));
            let right_arrow = window.debug_bounds("shell-profile-trigger-right").unwrap();
            click(window, right_arrow.center());
            window.update(|_, cx| assert!(view.read(cx).profile_picker.is_some()));
            window.update(|window, cx| window.draw(cx).clear(cx));
            let right_menu = window.debug_bounds("shell-profile-picker").unwrap();
            assert!(right_arrow.left() > px(250.));
            assert!(right_menu.right() <= px(512.));
            assert!(right_menu.left() <= right_arrow.left());
            assert!(right_menu.top() >= right_arrow.bottom());
        });
    }
}

pub(super) struct ProfilePicker {
    source: ProfileSource,
    selected: Option<Choice>,
    confirmation: Option<Confirmation>,
    scroll: ScrollHandle,
    /// Opened by a key from the terminal, which takes the focus back when
    /// the picker closes.
    pub(super) from_key: bool,
}

impl ProfilePicker {
    fn include_files(&self, choices: &mut Vec<Choice>) {
        if self.source.route.is_none() {
            choices.clear();
        }
        if self.source.files {
            choices.insert(0, Choice::Files);
        }
    }

    pub(super) fn valid_for(&self, model: &SourceWorkspace) -> bool {
        let source = &self.source;
        if model.source_token() != source.owner
            || (model.target().is_some()
                && model.remote_agent_launchers().is_empty()
                && !model.folders_supported())
            || model.shown_screen_id() != Some(source.slot.screen().screen_id())
            || model.screen_key(source.slot.screen().screen_id()) != *source.slot.screen()
        {
            return false;
        }
        let Some(screen) = model.shown() else {
            return false;
        };
        let Some(slot @ LayoutNode::Slot { .. }) =
            presented_slot_by_id(model, source.slot.node_id())
        else {
            return false;
        };
        source_matches_slot(screen, source, slot)
    }
}

fn source_matches_slot(screen: &ScreenModel, source: &ProfileSource, slot: &LayoutNode) -> bool {
    screen.selected_pane(slot) == Some(&source.shown)
        && source.route.as_ref().is_none_or(|route| {
            screen.slot_terminal(slot) == Some(route.pane_id())
                && screen.session_for(route.pane_id()) == Some(route.session_id())
        })
}

impl Workspace {
    pub(super) fn apply_profiles(
        &mut self,
        snapshot: Arc<ShellProfilesSnapshot>,
        cx: &mut Context<Self>,
    ) {
        if !self
            .local_model()
            .is_some_and(|model| model.connection_id() == snapshot.connection_id())
            || snapshot.generation() <= self.profiles_generation
        {
            return;
        }
        if let Some(picker) = self
            .profile_picker
            .as_mut()
            .filter(|picker| picker.source.owner.connection_id() == snapshot.connection_id())
        {
            let mut choices = available(&snapshot, self.tab_prefs.agents);
            picker.include_files(&mut choices);
            if !picker
                .selected
                .as_ref()
                .is_some_and(|id| choices.contains(id))
            {
                picker.selected = choices.first().cloned();
            }
            if picker
                .confirmation
                .is_some_and(|c| !choices.contains(&Choice::Agent(c.cli)))
            {
                picker.confirmation = None;
            }
        }
        self.profiles_generation = snapshot.generation();
        self.profiles = Some(snapshot);
        self.profiles_error = None;
        cx.notify();
    }

    pub(super) fn profile_error(
        &mut self,
        connection: &str,
        reason: String,
        cx: &mut Context<Self>,
    ) {
        if self
            .local_model()
            .is_some_and(|model| model.connection_id().to_string() == connection)
        {
            self.profiles_error = Some(reason);
            cx.notify();
        }
    }

    pub(super) fn close_profile_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.profile_picker.take().is_some() {
            self.focus_current(window, cx);
            cx.notify();
        }
    }

    pub(super) fn profile_picker_open_for(&self, slot: &str) -> bool {
        self.profile_picker
            .as_ref()
            .is_some_and(|picker| picker.source.slot.node_id() == slot)
    }

    /// Close the picker of `slot` for `target`; whether its trigger may take
    /// the focus back. A picker opened by a key returns it to the terminal.
    pub(super) fn dismiss_profile_picker(
        &mut self,
        slot: &str,
        target: &PaneActionTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.profile_picker.as_ref().is_some_and(|picker| {
            picker.source.slot.node_id() == slot
                && picker.source.slot.screen().screen_id() == target.screen_id.as_str()
                && picker.source.owner == target.source_token()
                && picker.source.shown == target.pane_id.as_str()
                && picker.source.route.as_ref().is_none_or(|route| {
                    picker.source.shown != route.pane_id()
                        || route.session_id() == target.session_id.as_str()
                })
        }) {
            let from_key = self
                .profile_picker
                .take()
                .is_some_and(|picker| picker.from_key);
            cx.notify();
            if from_key {
                self.focus_current(window, cx);
            }
            return !from_key;
        }
        false
    }

    pub(super) fn toggle_profile_picker(
        &mut self,
        slot: &str,
        pane: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.tab_context_menu = None;
        if self
            .profile_picker
            .as_ref()
            .is_some_and(|picker| picker.source.slot.node_id() == slot)
        {
            self.close_profile_picker(window, cx);
            return;
        }
        let Some(model) = self.selected_model() else {
            return;
        };
        let remote = self.is_remote_selected();
        if remote
            && !model.folders_supported()
            && (!self.tab_prefs.agents || model.remote_agent_launchers().is_empty())
        {
            return;
        }
        let Some(screen) = model.shown_screen_id() else {
            return;
        };
        let Some(source_slot @ LayoutNode::Slot { .. }) = presented_slot_by_id(model, slot) else {
            return;
        };
        let shown = model.shown();
        if shown.and_then(|shown| shown.selected_pane(source_slot)) != Some(pane) {
            return;
        }
        let terminal = shown.and_then(|shown| shown.slot_terminal(source_slot));
        let route = terminal.and_then(|terminal| model.terminal_token(terminal));
        let files = model.folders_supported();
        if route.is_none() && !files {
            self.status = if self.is_viewer_pane(pane) {
                "This group has no terminal that a new one could start from".into()
            } else {
                "Shell profile source is still starting".into()
            };
            cx.notify();
            return;
        };
        let selected = if route.is_none()
            || (remote && !self.tab_prefs.agents)
            || (files && self.is_viewer_pane(pane))
        {
            None
        } else if remote {
            model
                .remote_agent_launchers()
                .first()
                .copied()
                .map(Choice::Agent)
        } else {
            self.profiles.as_ref().and_then(|snapshot| {
                let state = snapshot.state();
                state
                    .profiles
                    .iter()
                    .find(|profile| {
                        profile.id == state.default_profile_id
                            && profile.enabled
                            && profile.available
                    })
                    .or_else(|| {
                        state
                            .profiles
                            .iter()
                            .find(|profile| profile.enabled && profile.available)
                    })
                    .map(|profile| Choice::Shell(profile.id.clone()))
            })
        };
        self.profile_picker = Some(ProfilePicker {
            selected: selected.or_else(|| files.then_some(Choice::Files)),
            source: ProfileSource {
                owner: model.source_token(),
                files,
                route,
                slot: model.screen_key(screen).layout_key(slot),
                shown: pane.to_owned(),
            },
            confirmation: None,
            scroll: ScrollHandle::new(),
            from_key: false,
        });
        cx.notify();
    }

    fn move_profile_choice(&mut self, down: bool, cx: &mut Context<Self>) {
        let Some(model) = self.selected_model() else {
            return;
        };
        let snapshot = self
            .profiles
            .as_ref()
            .filter(|_| !self.is_remote_selected());
        let mut choices = match snapshot {
            Some(snapshot) => available(snapshot, self.tab_prefs.agents),
            None if !self.tab_prefs.agents => Vec::new(),
            None => model
                .remote_agent_launchers()
                .iter()
                .copied()
                .map(Choice::Agent)
                .collect(),
        };
        let Some(picker) = self.profile_picker.as_mut() else {
            return;
        };
        picker.include_files(&mut choices);
        if choices.is_empty() {
            return;
        }
        let current = choices
            .iter()
            .position(|choice| Some(choice) == picker.selected.as_ref());
        let index = match (current, down) {
            (Some(i), true) => (i + 1).min(choices.len() - 1),
            (Some(i), false) => i.saturating_sub(1),
            (None, true) => 0,
            (None, false) => choices.len() - 1,
        };
        let choice = &choices[index];
        picker.selected = Some(choice.clone());
        if *choice == Choice::Files {
            picker.scroll.scroll_to_item(0);
            cx.notify();
            return;
        }
        let offset = usize::from(picker.source.files);
        let Some(snapshot) = snapshot else {
            picker.scroll.scroll_to_item(1 + offset + index);
            cx.notify();
            return;
        };
        let mut shells = snapshot.state().profiles.iter().filter(|p| p.enabled);
        let row = match choice {
            Choice::Files => None,
            Choice::Shell(id) => shells.position(|p| p.id == *id),
            Choice::Agent(cli) => snapshot
                .agents()
                .position(|a| a == *cli)
                .map(|i| shells.count().max(1) + 2 + i),
        };
        if let Some(row) = row {
            picker.scroll.scroll_to_item(row + 2 * offset);
        }
        cx.notify();
    }

    pub(super) fn profile_key(
        &mut self,
        key: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .profile_picker
            .as_ref()
            .is_some_and(|p| p.confirmation.is_some())
            && key.key != "escape"
        {
            // Enter (including key repeat) must never approve a bypass.
            cx.stop_propagation();
            return;
        }
        match key.key.to_ascii_lowercase().as_str() {
            // The anchored popover owns Escape so it can restore focus to its trigger.
            "escape" => return,
            "up" => self.move_profile_choice(false, cx),
            "down" => self.move_profile_choice(true, cx),
            "enter" | "return" => {
                if let Some(id) = self
                    .profile_picker
                    .as_ref()
                    .and_then(|picker| picker.selected.clone())
                {
                    match id {
                        Choice::Files => self.choose_files(window, cx),
                        Choice::Shell(id) => self.choose_profile(&id, window, cx),
                        Choice::Agent(cli) => self.choose_agent(cli, None, window, cx),
                    }
                }
            }
            _ => {}
        }
        // The picker owns every key while open, including unrecognized ones.
        cx.stop_propagation();
    }

    // A shell may have reported a new cwd while the menu was open.
    // Keep the captured pane and session, but look up their path at activation.
    fn explorer_path(&self, source: &ProfileSource) -> Option<String> {
        let model = self.selected_model()?;
        if !source.files || !model.folders_supported() || model.source_token() != source.owner {
            return None;
        }
        let directory = self
            .viewer_directory(&model.pane_key(&source.shown))
            .or_else(|| transfer::pane_cwd(model, &source.shown))
            .or_else(|| transfer::pane_cwd(model, source.route.as_ref()?.pane_id()))
            .filter(|path| splitty_client_core::workspace::viewer_path_is_valid(path))
            .unwrap_or_else(|| "/".into());
        Some(directory)
    }

    fn choose_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(picker) = &self.profile_picker else {
            return;
        };
        let Some(path) = self.explorer_path(&picker.source) else {
            return;
        };
        let source = picker.source.owner;
        if picker.confirmation.is_some()
            || self.destination != Destination::Screens
            || self.execution_token(source.source_id()) != Some(source)
            || !self
                .selected_model()
                .is_some_and(|model| picker.valid_for(model))
        {
            self.close_profile_picker(window, cx);
            return;
        }
        let command = Command::OpenFile {
            tab: FileTab::Last,
            screen: picker.source.slot.screen().screen_id().to_owned(),
            pane: picker.source.shown.clone(),
            path,
        };
        self.close_profile_picker(window, cx);
        self.presence.wrote();
        self.send_captured(source, command, cx);
    }

    pub(super) fn choose_profile(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(picker) = self.profile_picker.as_ref() else {
            return;
        };
        if picker.confirmation.is_some() {
            return;
        }
        let Some(model) = self.local_model() else {
            return;
        };
        if !picker.valid_for(model) {
            self.status = "Shell profile target changed; open the picker again".into();
            self.close_profile_picker(window, cx);
            return;
        }
        if !self.profiles.as_ref().is_some_and(|snapshot| {
            snapshot.connection_id() == model.connection_id()
                && snapshot
                    .state()
                    .profiles
                    .iter()
                    .any(|profile| profile.id == id && profile.enabled && profile.available)
        }) {
            self.status = "Shell profile is no longer available".into();
            cx.notify();
            return;
        }
        let Some(route) = &picker.source.route else {
            return;
        };
        let command = Command::ProfileTab {
            connection: picker.source.owner.connection_id(),
            screen: picker.source.slot.screen().screen_id().to_owned(),
            pane: route.pane_id().to_owned(),
            session: route.session_id().to_owned(),
            program: TabProgram::Shell(id.to_owned()),
        };
        self.send_captured(picker.source.owner, command, cx);
        self.close_profile_picker(window, cx);
    }

    fn choose_agent(
        &mut self,
        cli: AgentCli,
        confirmed: Option<Confirmation>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(picker) = self.profile_picker.as_ref() else {
            return;
        };
        if picker.confirmation != confirmed || confirmed.is_some_and(|c| c.cli != cli) {
            return;
        }
        let Some(route) = &picker.source.route else {
            return;
        };
        let source = route.source_token();
        let available = self.selected_model().is_some_and(|model| {
            picker.valid_for(model)
                && self.tab_prefs.agents
                && if self.is_remote_selected() {
                    confirmed.is_none() && model.remote_agent_launchers().contains(&cli)
                } else {
                    self.profiles.as_ref().is_some_and(|s| {
                        s.connection_id() == source.connection_id() && s.agents().any(|a| a == cli)
                    })
                }
        });
        if self.destination != Destination::Screens
            || self.execution_token(source.source_id()) != Some(source)
            || !available
        {
            self.status = "Agent or terminal changed. Reopen the tab menu.".into();
            self.close_profile_picker(window, cx);
            return;
        }
        let new_pane = Uuid::new_v4();
        let launch = AgentLaunch {
            cli,
            expert: confirmed.is_some(),
        };
        let screen = picker.source.slot.screen().screen_id().to_owned();
        let command = Command::ProfileTab {
            connection: source.connection_id(),
            screen: screen.clone(),
            pane: route.pane_id().to_owned(),
            session: route.session_id().to_owned(),
            program: TabProgram::Agent { launch, new_pane },
        };
        self.close_profile_picker(window, cx);
        match self.commands.try_send(WorkerCommand::new(source, command)) {
            Ok(()) => self.expect_agent_tab(source, screen, new_pane, launch),
            Err(error) => {
                self.status = format!("Action not sent: {error}");
                cx.notify();
            }
        }
    }

    fn confirm_agent(&self, confirm: Confirmation, cx: &mut Context<Self>) -> AnyElement {
        let colors = &self.appearance;
        let cli = confirm.cli;
        let message = if cli == AgentCli::Codex {
            "Codex can run commands without approval or sandbox protection. Only use this in an isolated environment."
        } else {
            "This skips permission prompts. The agent can run commands and modify files without asking. Only use this in an isolated environment."
        };
        menu_style::panel(colors)
            .id("agent-confirmation")
            .debug_selector(|| "agent-confirmation".into())
            .w(chrome_rems(306.))
            .p_3()
            .flex()
            .flex_col()
            .gap_3()
            .on_any_mouse_down(|_, _, cx| cx.stop_propagation())
            .on_mouse_move(|_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .text_color(rgb(colors.danger))
                    .child(format!("Start {} in YOLO mode?", agent_name(cli))),
            )
            .child(div().whitespace_normal().text_sm().child(message))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("cancel-agent")
                            .label("Cancel")
                            .small()
                            .on_click(cx.listener(|this, _, window, cx| {
                                cx.stop_propagation();
                                this.close_profile_picker(window, cx);
                            })),
                    )
                    .child(
                        Button::new("confirm-agent")
                            .label("Start once")
                            .danger()
                            .small()
                            .debug_selector(|| "confirm-agent".into())
                            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                                cx.stop_propagation();
                                if event.click_count() == 1
                                    && event.modifiers() == Modifiers::default()
                                {
                                    this.choose_agent(cli, Some(confirm), window, cx);
                                }
                            })),
                    ),
            )
            .into_any_element()
    }

    pub(super) fn profile_picker_content(
        &self,
        slot: &str,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let picker = self.profile_picker.as_ref()?;
        if picker.source.slot.node_id() != slot {
            return None;
        }
        if let Some(confirm) = picker.confirmation {
            return Some(self.confirm_agent(confirm, cx));
        }
        let colors = &self.appearance;
        let mut entries = div()
            .id("shell-profile-list")
            .flex()
            .flex_col()
            .max_h(px((360. * self.appearance.zoom.window_scale())
                .min(f32::from(window.viewport_size().height) * 0.55)))
            .overflow_y_scroll()
            .track_scroll(&picker.scroll);
        let mut count = 0;
        // The default profile is the one the new-tab key opens.
        let new_tab_key = crate::keys::label(KeyCommand::NewTab, cx);
        let remote = self.is_remote_selected();
        let terminal = picker.source.route.is_some();
        if picker.source.files {
            entries = entries.child(
                menu_style::item(colors, picker.selected == Some(Choice::Files), false)
                    .id("file-explorer")
                    .debug_selector(|| "file-explorer".into())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                Icon::new(IconName::FolderOpen)
                                    .small()
                                    .text_color(rgb(colors.accent)),
                            )
                            .child("File explorer"),
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        cx.stop_propagation();
                        this.choose_files(window, cx);
                    })),
            );
            if terminal
                && (!remote || self.tab_prefs.agents && self.selected_model()?.offers_agents())
            {
                entries = entries.child(menu_style::separator(colors));
            }
        }
        if let Some(snapshot) = self.profiles.as_ref().filter(|_| !remote && terminal) {
            for (index, profile) in snapshot
                .state()
                .profiles
                .iter()
                .filter(|profile| profile.enabled)
                .enumerate()
            {
                count += 1;
                let id = profile.id.clone();
                let available = profile.available;
                let selected =
                    matches!(&picker.selected, Some(Choice::Shell(value)) if value == &id);
                let default = profile.id == snapshot.state().default_profile_id;
                let badge = match (default, profile.experimental) {
                    (true, true) => Some("Default · Experimental"),
                    (true, false) => Some("Default"),
                    (false, true) => Some("Experimental"),
                    (false, false) => None,
                };
                let detail = (!available).then(|| {
                    profile
                        .reason
                        .as_deref()
                        .filter(|reason| !reason.is_empty())
                        .unwrap_or("Unavailable")
                        .to_owned()
                });
                let label = div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .child(format!(
                        "{}  {}",
                        profile_glyph(&profile.command),
                        profile.name
                    ))
                    .when_some(detail, |label, reason| {
                        label.child(menu_style::detail(colors, reason, selected).mt(px(2.)))
                    });
                let meta = div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(chrome_rems(6.))
                    .when_some(badge, |meta, badge| {
                        meta.child(menu_style::badge(colors, badge, selected))
                    })
                    .when_some(new_tab_key.clone().filter(|_| default), |meta, key| {
                        meta.child(menu_style::detail(colors, key, selected))
                    });
                let row = if available {
                    menu_style::item(colors, selected, false)
                        .id(SharedString::from(format!("shell-profile-option-{index}")))
                        .child(label)
                        .child(meta)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.choose_profile(&id, window, cx);
                        }))
                        .into_any_element()
                } else {
                    menu_style::disabled_item(colors)
                        .id(SharedString::from(format!("shell-profile-option-{index}")))
                        .child(label)
                        .child(meta)
                        .into_any_element()
                };
                entries = entries.child(row);
            }
        }
        if count == 0 && !remote && terminal {
            entries = entries.child(menu_style::disabled_item(colors).child(
                if self.profiles.is_some() {
                    "No enabled shell profiles"
                } else {
                    "Loading shell profiles…"
                },
            ));
        }
        let agents = if !terminal || !self.tab_prefs.agents {
            Vec::new()
        } else if remote {
            self.selected_model()?.remote_agent_launchers().to_vec()
        } else {
            self.profiles.iter().flat_map(|s| s.agents()).collect()
        };
        for (index, cli) in agents.into_iter().enumerate() {
            if index == 0 {
                if remote {
                    entries = entries.child(menu_style::caption(
                        colors,
                        format!(
                            "SSH · {}",
                            self.host_title(machine_of(self.selected_model()?.target()?))
                        ),
                    ));
                } else {
                    entries = entries
                        .child(menu_style::separator(colors))
                        .child(menu_style::caption(colors, "Agents"));
                }
            }
            let selected = picker.selected == Some(Choice::Agent(cli));
            entries = entries.child(
                menu_style::item(colors, selected, false)
                    .id(SharedString::from(format!("launch-{}", cli.id())))
                    .debug_selector(move || format!("launch-{}", cli.id()))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                Icon::new(IconName::Sparkles)
                                    .small()
                                    .text_color(agent_color(cli.id(), cx)),
                            )
                            .child(agent_name(cli)),
                    )
                    .child(menu_style::detail(colors, "Chat", selected))
                    .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                        cx.stop_propagation();
                        let mods = event.modifiers();
                        if mods.alt && mods.shift {
                            if remote {
                                return;
                            }
                            if let Some(picker) = &mut this.profile_picker {
                                picker.confirmation = Some(Confirmation {
                                    cli,
                                    nonce: Uuid::new_v4(),
                                });
                                cx.notify();
                            }
                        } else {
                            this.choose_agent(cli, None, window, cx);
                        }
                    })),
            );
        }
        let menu = menu_style::panel(colors)
            .id("shell-profile-picker")
            .debug_selector(|| "shell-profile-picker".into())
            .max_w(px((f32::from(window.viewport_size().width) - 16.).max(0.)))
            .on_any_mouse_down(|_, _, cx| cx.stop_propagation())
            .on_mouse_move(|_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .when_some(
                self.profiles_error.as_ref().filter(|_| !remote),
                |menu, reason| {
                    menu.child(menu_style::caption(colors, format!("Profiles: {reason}")))
                },
            )
            .child(entries);
        Some(menu.into_any_element())
    }
}

/// The web client's text glyph for a profile's shell, shown before its name.
fn profile_glyph(command: &str) -> &'static str {
    let executable = command
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    if executable.contains("powershell") || executable.starts_with("pwsh") {
        "❯_"
    } else if executable == "fish" {
        "><>"
    } else if executable == "zsh" {
        "%"
    } else if executable == "bash" {
        "$"
    } else {
        ">_"
    }
}

#[cfg(test)]
mod tests {
    use super::{profile_glyph, source_matches_slot, ProfileSource};
    use crate::workspace::presented_slot_in;
    #[cfg(not(target_os = "windows"))]
    use splitty_client_core::EmbeddedService;
    use splitty_client_core::{
        workspace::{ScreenModel, SourceWorkspace},
        ScreenIds,
    };

    #[test]
    fn profile_glyphs_follow_the_shell_executable() {
        assert_eq!(profile_glyph("/bin/zsh"), "%");
        assert_eq!(profile_glyph("/usr/local/bin/fish"), "><>");
        assert_eq!(profile_glyph("bash"), "$");
        assert_eq!(
            profile_glyph("C:\\Program Files\\PowerShell\\7\\pwsh.exe"),
            "❯_"
        );
        assert_eq!(profile_glyph("/bin/sh"), ">_");
    }

    #[cfg(not(target_os = "windows"))]
    #[tokio::test]
    async fn captured_profile_source_resolves_float_and_rejects_replaced_session() {
        let service = EmbeddedService::isolated();
        let mut client = service.connect().await.unwrap();
        let connection = client.connection_id();
        let mut workspace = SourceWorkspace::new(connection);
        workspace.set_catalog_supported(true);
        workspace.mark_catalog_dirty();
        workspace.flush_catalog(&client).unwrap();
        loop {
            let event = client.next_event().await.unwrap().unwrap();
            if event
                .json()
                .is_some_and(|json| json["type"] == "mux.workspace_snapshot")
            {
                workspace
                    .apply_catalog(connection, event.json().unwrap())
                    .unwrap();
                break;
            }
        }
        let ids = workspace.create_screen(&client, "screen").unwrap();
        workspace.observe_spawn(connection, &ids.pane_id, "sf");
        let route = workspace.terminal_token(&ids.pane_id).unwrap();
        let mut screen = ScreenModel::new(
            ScreenIds {
                screen_id: "screen".into(),
                pane_id: ids.pane_id.clone(),
            },
            connection,
        );
        let snapshot = serde_json::json!({
            "type":"mux.screen_snapshot",
            "screen":{"id":"screen","revision":1,
                "root":{"type":"slot","id":"tile-slot","paneIds":["tiled"]},
                "floating":[{"id":"float","root":{"type":"slot","id":"float-slot","paneIds":[ids.pane_id]},
                    "bounds":{"x":0.25,"y":0.25,"w":0.5,"h":0.5}}],
                "panes":{"tiled":{"id":"tiled"},ids.pane_id.clone():{"id":ids.pane_id,"sessionId":"sf"}},
                "sessions":{"sf":{"id":"sf","status":"running"}}}
        });
        screen.apply_snapshot(connection, &snapshot).unwrap();
        let source = ProfileSource {
            owner: route.source_token(),
            route: Some(route),
            files: false,
            slot: workspace.screen_key("screen").layout_key("float-slot"),
            shown: ids.pane_id.clone(),
        };
        let slot = presented_slot_in(
            screen.presentation_root(),
            screen.presented_floats(),
            source.slot.node_id(),
        )
        .unwrap();
        assert!(source_matches_slot(&screen, &source, slot));
        let mut replaced = snapshot.clone();
        replaced["screen"]["revision"] = serde_json::json!(2);
        replaced["screen"]["panes"][source.route.as_ref().unwrap().pane_id()]["sessionId"] =
            serde_json::json!("replaced");
        replaced["screen"]["sessions"] =
            serde_json::json!({"replaced":{"id":"replaced","status":"running"}});
        screen.apply_snapshot(connection, &replaced).unwrap();
        let replaced_slot = presented_slot_in(
            screen.presentation_root(),
            screen.presented_floats(),
            source.slot.node_id(),
        )
        .unwrap();
        assert!(!source_matches_slot(&screen, &source, replaced_slot));
        client.finish().await.unwrap();
        service.close().await.unwrap();
    }
}
