//! Retained local Settings presentation. The worker remains the only write owner.

use std::{collections::BTreeMap, sync::Arc};

use crate::appearance::ThemeCatalog;
use gpui_kit::base::Selectable as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    form::{Field, Form},
    select::{SearchableVec, Select, SelectEvent, SelectState},
    switch::Switch,
    ActiveTheme as _, Disableable, Sizable,
};
use gpui_kit::{prelude::*, *};
use splitty_client_core::appearance::{AppearanceSnapshot, ColorScheme};
use splitty_client_core::local_service::{
    NotificationSettingsRead, SettingsReconciled, SettingsWriteOutcome, SettingsWriteResult,
};
use splitty_client_core::settings::{SettingsDomain, SettingsEdit, SettingsField, SettingsValue};
use std::rc::Rc;
use uuid::Uuid;

use super::keyboard::KeyboardPage;
use super::voice::{AssistantPage, VoicePage};
use super::Workspace;
use crate::updates::Updates;

const APPEARANCE: &[SettingsField] = &[
    SettingsField::InterfaceStyle,
    SettingsField::WindowDecoration,
    SettingsField::TitleBarStyle,
    SettingsField::WindowButtons,
    SettingsField::ThemeMode,
    SettingsField::Theme,
    SettingsField::ThemeDark,
    SettingsField::ThemeLight,
    SettingsField::WindowBackdrop,
    SettingsField::BackgroundOpacity,
    SettingsField::BackgroundImage,
    SettingsField::BackgroundBlur,
    SettingsField::FontSize,
    SettingsField::FontFamily,
    SettingsField::Zoom,
    SettingsField::ZoomScope,
];
const TERMINAL: &[SettingsField] = &[
    SettingsField::TerminalTheme,
    SettingsField::TerminalThemeDark,
    SettingsField::TerminalThemeLight,
    SettingsField::TerminalFontFamily,
    SettingsField::TerminalFontSize,
    SettingsField::CloseOnExit,
    SettingsField::ScrollToBottom,
];
const WORKSPACE: &[SettingsField] = &[
    SettingsField::DrawerPinned,
    SettingsField::DrawerWidth,
    SettingsField::TabsCloseButton,
    SettingsField::TabsShowSplit,
    SettingsField::TabsShowFloat,
    SettingsField::TabsShowMaximize,
    SettingsField::TabsLocked,
    SettingsField::RunHtml,
    SettingsField::EditorFile,
    SettingsField::EditorFolder,
];
const AGENTS: &[SettingsField] = &[
    SettingsField::AgentsEnabled,
    SettingsField::AgentsOpenInChat,
    SettingsField::AgentsShowLimits,
    SettingsField::AgentsShowSubagentResults,
    SettingsField::AgentsShowChatEvents,
];
const REMOTE: &[SettingsField] = &[
    SettingsField::ReachOpenScreens,
    SettingsField::AutoForwardPorts,
];
const NOTIFICATIONS: &[SettingsField] = &[
    SettingsField::NotificationEnabled,
    SettingsField::NotificationToasts,
    SettingsField::NotificationDesktop,
    SettingsField::NotificationProcessFinished,
    SettingsField::NotificationProcessExited,
    SettingsField::NotificationProcessCrashed,
    SettingsField::NotificationProgramStatus,
];

/// A field that names an installed font family, empty for its default.
fn is_font_family(field: SettingsField) -> bool {
    matches!(
        field,
        SettingsField::FontFamily | SettingsField::TerminalFontFamily
    )
}

fn is_switch(field: SettingsField) -> bool {
    matches!(
        field,
        SettingsField::DrawerPinned
            | SettingsField::ScrollToBottom
            | SettingsField::AutoForwardPorts
            | SettingsField::ReachOpenScreens
            | SettingsField::TabsShowSplit
            | SettingsField::TabsShowFloat
            | SettingsField::TabsShowMaximize
            | SettingsField::TabsLocked
            | SettingsField::AgentsEnabled
            | SettingsField::AgentsOpenInChat
            | SettingsField::AgentsShowLimits
            | SettingsField::AgentsShowSubagentResults
            | SettingsField::AgentsShowChatEvents
            | SettingsField::RunHtml
    ) || field.domain() == SettingsDomain::Notifications
}

/// A field that says something about the web engine only.
fn needs_engine(field: SettingsField) -> bool {
    field == SettingsField::RunHtml
}

fn is_file_picker(field: SettingsField) -> bool {
    field == SettingsField::BackgroundImage
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Section {
    Appearance,
    Terminal,
    Workspace,
    Agents,
    Remote,
    Notifications,
    /// The keys of the window's commands: the application's own bindings
    /// file, not a setting of the service.
    Keyboard,
    Voice,
    Assistant,
    /// Windows only, and only while several WSL distributions are installed.
    Wsl,
    /// Read-only: what this build and its local backend are.
    About,
}

impl Section {
    const ALL: [Self; 9] = [
        Self::Appearance,
        Self::Terminal,
        Self::Workspace,
        Self::Agents,
        Self::Remote,
        Self::Notifications,
        Self::Keyboard,
        Self::Voice,
        Self::Assistant,
    ];

    fn id(self) -> &'static str {
        match self {
            Self::Appearance => "appearance",
            Self::Terminal => "terminal",
            Self::Workspace => "workspace",
            Self::Agents => "agents",
            Self::Remote => "remote",
            Self::Notifications => "notifications",
            Self::Keyboard => "keyboard",
            Self::Voice => "voice",
            Self::Assistant => "assistant",
            Self::Wsl => "wsl",
            Self::About => "about",
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::Appearance => "Appearance",
            Self::Terminal => "Terminal",
            Self::Workspace => "Workspace",
            Self::Agents => "Agents",
            Self::Remote => "Remote",
            Self::Notifications => "Notifications",
            Self::Keyboard => "Keyboard",
            Self::Voice => "Voice",
            Self::Assistant => "Assistant",
            Self::Wsl => "WSL",
            Self::About => "About",
        }
    }

    fn fields(self) -> &'static [SettingsField] {
        match self {
            Self::Appearance => APPEARANCE,
            Self::Terminal => TERMINAL,
            Self::Workspace => WORKSPACE,
            Self::Agents => AGENTS,
            Self::Remote => REMOTE,
            Self::Notifications => NOTIFICATIONS,
            Self::Keyboard | Self::Voice | Self::Assistant | Self::Wsl | Self::About => &[],
        }
    }

    /// The fields that say something on a system with or without a web engine.
    fn fields_with(self, has_engine: bool) -> impl Iterator<Item = SettingsField> {
        let fields = self.fields().iter().copied();
        fields.filter(move |field| has_engine || !needs_engine(*field))
    }

    fn description(self) -> &'static str {
        match self {
            Self::Appearance => "Interface colors, type and display scale",
            Self::Terminal => "Terminal colors, font and exit behavior",
            Self::Workspace => "Drawer placement and size",
            Self::Agents => "Claude Code, Codex and others in your terminals",
            Self::Remote => "Hosts and their ports",
            Self::Notifications => "Activity from other terminals",
            Self::Keyboard => "The keys of the window's commands",
            Self::Voice => "Dictation",
            Self::Assistant => "An AI that works for you (experimental)",
            Self::Wsl => "The distribution local terminals run in",
            Self::About => "This build and what runs beside it",
        }
    }
}

/// The commit this build was made from, where the build was told one
/// (`SPLITTY_COMMIT`, set by the release and packaging builds).
fn build_commit() -> Option<&'static str> {
    known_commit(option_env!("SPLITTY_COMMIT"))
}

/// A commit worth showing: absent, empty or non-hexadecimal text is no commit.
fn known_commit(commit: Option<&'static str>) -> Option<&'static str> {
    let commit = commit?.trim();
    (commit.len() >= 7 && commit.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .then(|| commit.get(..commit.len().min(12)))
        .flatten()
}

/// A version as another process names it, as bounded plain text.
fn shown_version(version: Option<&str>) -> Option<String> {
    version.map(|version| super::hosts::display(version).chars().take(64).collect())
}

/// The rows of the About section: a row is there only when its value is known.
fn about_rows(
    commit: Option<&str>,
    backend_version: Option<&str>,
    daemon_version: Option<&str>,
) -> Vec<(&'static str, &'static str, String)> {
    let mut rows = vec![("version", "Version", env!("CARGO_PKG_VERSION").to_owned())];
    if let Some(commit) = commit {
        rows.push(("commit", "Commit", commit.to_owned()));
    }
    if let Some(version) = backend_version {
        rows.push(("backend", "Local backend", version.to_owned()));
    }
    if let Some(version) = daemon_version {
        rows.push(("daemon", "Background daemon", version.to_owned()));
    }
    rows
}

/// The choice of the WSL distribution for local terminals. It is application
/// state on the Windows side, not a setting of the service, and applies at the
/// next start.
#[derive(Default)]
struct WslChoice {
    /// Installed distributions a user works in; the section shows with two or more.
    distros: Vec<String>,
    /// The distribution chosen for the next start.
    chosen: Option<String>,
    /// The distribution being checked before it is remembered.
    checking: Option<String>,
    error: Option<String>,
}

impl WslChoice {
    fn offered(&self) -> bool {
        self.distros.len() > 1
    }

    fn note(&self, running: Option<&str>) -> String {
        match (&self.checking, &self.error, &self.chosen) {
            (Some(distro), _, _) => format!("Checking '{distro}'…"),
            (None, Some(error), _) => error.clone(),
            (None, None, Some(chosen)) if running != Some(chosen.as_str()) => {
                format!("Local terminals run in '{chosen}' when Splitty starts next.")
            }
            _ => {
                "A change applies when Splitty starts next; running terminals stay where they are."
                    .to_owned()
            }
        }
    }
}

#[derive(Clone, Debug)]
enum WriteState {
    Pending {
        request_id: Uuid,
        value: SettingsValue,
    },
    /// Saved, but the snapshots so far are from before.
    Confirmed {
        generation: u64,
        value: SettingsValue,
    },
    Rejected {
        reason: String,
    },
    Uncertain {
        request_id: Uuid,
        reason: String,
        settled: Settled,
    },
}

/// Whether the service has been asked since its answer to a change was lost.
/// Until a window has what it said then, the change may have been made.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Settled {
    No,
    /// With the settings of this generation, which are still to come.
    With(u64),
    Yes,
}

impl WriteState {
    /// The window has the settings of a generation.
    fn settle(&mut self, now: u64) {
        if let Self::Uncertain { settled, .. } = self {
            if matches!(settled, Settled::With(generation) if now >= *generation) {
                *settled = Settled::Yes;
            }
        }
    }

    fn is_uncertain(&self) -> bool {
        matches!(self, Self::Uncertain { settled, .. } if *settled != Settled::Yes)
    }
}

/// Events carry the fixed local owner shown by the editor. The workspace
/// checks that owner again before routing an intent to its worker.
pub(super) enum SettingsEvent {
    Update {
        connection_id: Uuid,
        request_id: Uuid,
        edit: SettingsEdit,
    },
    Close,
}

pub(super) struct SettingsView {
    owner: Option<Uuid>,
    snapshot: Option<Arc<AppearanceSnapshot>>,
    notification: Option<NotificationSettingsRead>,
    notification_generation: u64,
    notification_error: Option<String>,
    backdrop_image_error: Option<String>,
    section: Section,
    focus: FocusHandle,
    scroll: ScrollHandle,
    themes: Rc<ThemeCatalog>,
    available_fonts: Vec<String>,
    selects: BTreeMap<SettingsField, Entity<SelectState<SearchableVec<String>>>>,
    choices: BTreeMap<SettingsField, Vec<(String, SettingsValue)>>,
    writes: BTreeMap<SettingsField, WriteState>,
    wsl: WslChoice,
    /// The version the window's local backend reported, ready to show.
    backend_version: Option<String>,
    /// The same for the daemon of this computer.
    daemon_version: Option<String>,
    /// Why the choice about the check for releases was not kept.
    update_error: Option<String>,
    pub(super) keyboard: KeyboardPage,
    voice: Entity<VoicePage>,
    assistant: Entity<AssistantPage>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<SettingsEvent> for SettingsView {}

impl SettingsView {
    pub(super) fn new(
        themes: Rc<ThemeCatalog>,
        mut available_fonts: Vec<String>,
        workspace: WeakEntity<Workspace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        available_fonts.sort_unstable();
        available_fonts.dedup();
        available_fonts.retain(|name| {
            !name.is_empty() && name.len() <= 256 && !name.chars().any(char::is_control)
        });
        let mut selects = BTreeMap::new();
        let mut subscriptions = Vec::new();
        for field in SettingsField::ALL {
            if is_switch(field) || is_file_picker(field) {
                continue;
            }
            let select = cx.new(|cx| {
                SelectState::new(SearchableVec::new(Vec::<String>::new()), None, window, cx)
                    .searchable(field.is_theme() || is_font_family(field))
            });
            subscriptions.push(cx.subscribe_in(
                &select,
                window,
                move |this, _, event: &SelectEvent<SearchableVec<String>>, window, cx| {
                    let SelectEvent::Confirm(Some(label)) = event else {
                        return;
                    };
                    let label = label.clone();
                    let owner = this.owner;
                    // Select emits while updating its own state. Defer the
                    // controlled-value restoration until its borrow ends.
                    cx.defer_in(window, move |this, window, cx| {
                        if this.owner != owner {
                            return;
                        }
                        let Some(value) = this
                            .choices
                            .get(&field)
                            .and_then(|choices| {
                                choices.iter().find(|(candidate, _)| candidate == &label)
                            })
                            .map(|(_, value)| value.clone())
                        else {
                            return;
                        };
                        this.request(field, value, cx);
                        this.restore_select(field, window, cx);
                    });
                },
            ));
            selects.insert(field, select);
        }
        let wsl = WslChoice {
            chosen: crate::startup::wsl_distro().map(str::to_owned),
            ..WslChoice::default()
        };
        if wsl.chosen.is_some() {
            Self::list_wsl_distributions(cx);
        }
        let (keyboard, search_changes) = KeyboardPage::new(workspace.clone(), window, cx);
        subscriptions.push(search_changes);
        Self {
            themes,
            owner: None,
            snapshot: None,
            notification: None,
            notification_generation: 0,
            notification_error: None,
            backdrop_image_error: None,
            section: Section::Appearance,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            available_fonts,
            selects,
            choices: BTreeMap::new(),
            writes: BTreeMap::new(),
            wsl,
            backend_version: None,
            daemon_version: None,
            update_error: None,
            keyboard,
            voice: cx.new(|cx| VoicePage::new(window, cx)),
            assistant: cx.new(|cx| AssistantPage::new(workspace, window, cx)),
            _subscriptions: subscriptions,
        }
    }

    /// Lists the distributions the WSL section offers, off the UI thread.
    fn list_wsl_distributions(cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let distros = cx
                .background_executor()
                .spawn(async { crate::startup::wsl_distributions() })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.wsl.distros = distros;
                cx.notify();
            });
        })
        .detach();
    }

    /// The local backend's WSL distribution became known after the window
    /// opened, as it does when the start prepared it.
    pub(super) fn local_distribution_known(&mut self, cx: &mut Context<Self>) {
        if self.wsl.chosen.is_some() {
            return;
        }
        if let Some(distro) = crate::startup::wsl_distro() {
            self.wsl.chosen = Some(distro.to_owned());
            Self::list_wsl_distributions(cx);
            cx.notify();
        }
    }

    /// The version of the local backend the window is connected to, or none
    /// while it has not been read.
    pub(super) fn set_backend_version(&mut self, version: Option<&str>, cx: &mut Context<Self>) {
        let version = shown_version(version);
        if self.backend_version != version {
            self.backend_version = version;
            cx.notify();
        }
    }

    /// The version of the daemon that runs on this computer, or none.
    pub(super) fn set_daemon_version(&mut self, version: Option<&str>, cx: &mut Context<Self>) {
        let version = shown_version(version);
        if self.daemon_version != version {
            self.daemon_version = version;
            cx.notify();
        }
    }

    fn render_about(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut form = Form::new();
        let (backend, daemon) = (&self.backend_version, &self.daemon_version);
        for (id, label, value) in about_rows(build_commit(), backend.as_deref(), daemon.as_deref())
        {
            form = form.child(
                Field::new().label(label).child(
                    div()
                        .when(cfg!(all(test, feature = "ui-test-support")), |view| {
                            view.debug_selector(|| format!("settings-about-{id}"))
                        })
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .child(value),
                ),
            );
        }
        form.children(self.render_update_check(cx))
    }

    /// Only a build that has the check has a switch for it.
    fn render_update_check(&self, cx: &mut Context<Self>) -> Option<Field> {
        let switch = Switch::new("settings-update-check")
            .accessibility_label("Check for updates")
            .checked(Updates::checks(cx)?)
            .on_change(cx.listener(|this, on: &bool, _, cx| {
                let changed = Updates::set_checks(*on, cx);
                this.update_error = changed.err().map(|error| format!("Not saved: {error}"));
                cx.notify();
            }));
        let note =
            "Asks GitHub about once a day whether a newer release is out. Nothing is installed.";
        Some(
            Field::new()
                .label("Check for updates")
                .description(self.update_error.clone().unwrap_or_else(|| note.into()))
                .child(
                    div()
                        .debug_selector(|| "settings-update-check".into())
                        .child(switch),
                ),
        )
    }

    /// Checks the distribution off the UI thread and remembers it for the
    /// next start; a refusal keeps the earlier choice.
    fn choose_wsl_distribution(&mut self, distro: String, cx: &mut Context<Self>) {
        if self.wsl.checking.is_some() || self.wsl.chosen.as_deref() == Some(distro.as_str()) {
            return;
        }
        self.wsl.checking = Some(distro.clone());
        self.wsl.error = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let checked = distro.clone();
            let result = cx
                .background_executor()
                .spawn(async move { crate::startup::select_wsl_distribution(&checked) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.wsl.checking = None;
                match result {
                    Ok(()) => this.wsl.chosen = Some(distro),
                    Err(error) => this.wsl.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn render_wsl(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut choices = div().flex().flex_wrap().gap_2();
        for (index, distro) in self.wsl.distros.iter().enumerate() {
            let name = distro.clone();
            choices = choices.child(
                Button::new(("settings-wsl-distro", index))
                    .label(distro.clone())
                    .selected(self.wsl.chosen.as_deref() == Some(distro.as_str()))
                    .disabled(self.wsl.checking.is_some())
                    .outline()
                    .small()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.choose_wsl_distribution(name.clone(), cx);
                    })),
            );
        }
        div().flex().flex_col().gap_3().child(choices).child(
            div()
                .text_sm()
                .text_color(if self.wsl.error.is_some() && self.wsl.checking.is_none() {
                    cx.theme().danger
                } else {
                    cx.theme().muted_foreground
                })
                .child(self.wsl.note(crate::startup::wsl_distro())),
        )
    }

    pub(super) fn set_snapshot(
        &mut self,
        snapshot: Arc<AppearanceSnapshot>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .owner
            .is_some_and(|owner| owner != snapshot.connection_id())
        {
            return;
        }
        self.owner = Some(snapshot.connection_id());
        super::html_off::learn(&snapshot, cx);
        if self.snapshot.as_ref().is_some_and(|previous| {
            previous.connection_id() == snapshot.connection_id()
                && previous.generation() >= snapshot.generation()
        }) {
            return;
        }
        if self
            .snapshot
            .as_ref()
            .is_some_and(|previous| previous.connection_id() != snapshot.connection_id())
        {
            self.writes.clear();
        }
        self.writes.retain(|field, state| {
            if field.domain() != SettingsDomain::Appearance {
                return true;
            }
            state.settle(snapshot.generation());
            match state {
                WriteState::Pending { .. } => true,
                WriteState::Confirmed { generation, .. } => snapshot.generation() < *generation,
                WriteState::Rejected { .. } | WriteState::Uncertain { .. } => true,
            }
        });
        self.snapshot = Some(snapshot);
        for field in SettingsField::ALL {
            if is_switch(field) || is_file_picker(field) {
                continue;
            }
            let choices = self.options(field);
            let labels: Vec<String> = choices.iter().map(|(label, _)| label.clone()).collect();
            self.choices.insert(field, choices);
            if let Some(select) = self.selects.get(&field) {
                select.update(cx, |select, cx| {
                    select.set_items(SearchableVec::new(labels), window, cx)
                });
                self.restore_select(field, window, cx);
            }
        }
        cx.notify();
    }

    pub(super) fn set_notification_read(
        &mut self,
        read: NotificationSettingsRead,
        cx: &mut Context<Self>,
    ) {
        if self
            .owner
            .is_some_and(|owner| owner != read.connection_id())
            || read.generation() <= self.notification_generation
        {
            return;
        }
        self.owner = Some(read.connection_id());
        self.notification_generation = read.generation();
        match read.result() {
            Ok(_) => {
                self.writes.retain(|field, state| {
                    if field.domain() == SettingsDomain::Notifications {
                        state.settle(read.generation());
                    }
                    field.domain() != SettingsDomain::Notifications
                        || !matches!(state, WriteState::Confirmed { generation, .. } if read.generation() >= *generation)
                });
                self.notification_error = None;
                self.notification = Some(read);
            }
            Err(error) => self.notification_error = Some(error.to_owned()),
        }
        cx.notify();
    }

    fn generation(&self, domain: SettingsDomain) -> Option<u64> {
        match domain {
            SettingsDomain::Appearance => {
                self.snapshot.as_ref().map(|snapshot| snapshot.generation())
            }
            SettingsDomain::Notifications => self
                .notification
                .as_ref()
                .map(|snapshot| snapshot.generation()),
        }
    }

    fn value(&self, field: SettingsField) -> Option<SettingsValue> {
        match field.domain() {
            SettingsDomain::Appearance => self.snapshot.as_ref()?.value(field),
            SettingsDomain::Notifications => self.notification.as_ref()?.value(field),
        }
    }

    fn default_value(&self, field: SettingsField) -> Option<SettingsValue> {
        match field.domain() {
            SettingsDomain::Appearance => self.snapshot.as_ref()?.metadata()?.default_value(field),
            SettingsDomain::Notifications => self.notification.as_ref()?.default_value(field),
        }
    }

    fn request_captured(
        &mut self,
        owner: Option<Uuid>,
        field: SettingsField,
        value: SettingsValue,
        cx: &mut Context<Self>,
    ) {
        if owner.is_some() && self.owner == owner {
            self.request(field, value, cx);
        }
    }

    /// Record or clear the last error from loading the custom background image.
    pub(super) fn set_backdrop_image_error(
        &mut self,
        error: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.backdrop_image_error != error {
            self.backdrop_image_error = error;
            cx.notify();
        }
    }

    fn effective_value(&self, field: SettingsField) -> Option<SettingsValue> {
        match self.writes.get(&field) {
            Some(WriteState::Pending { value, .. } | WriteState::Confirmed { value, .. }) => {
                Some(value.clone())
            }
            _ => self.value(field),
        }
    }

    /// The hosts to reconnect at start: what a pending change asks for, else
    /// what the service holds.
    pub(super) fn reconnect_hosts(&self) -> Vec<String> {
        match self.effective_value(SettingsField::ReconnectHosts) {
            Some(SettingsValue::List(hosts)) => hosts,
            _ => Vec::new(),
        }
    }

    /// Ask for another list of hosts to reconnect; false when nothing was sent.
    pub(super) fn set_reconnect_hosts(
        &mut self,
        hosts: Vec<String>,
        cx: &mut Context<Self>,
    ) -> bool {
        let value = SettingsValue::List(hosts);
        self.request(SettingsField::ReconnectHosts, value.clone(), cx);
        matches!(
            self.writes.get(&SettingsField::ReconnectHosts),
            Some(WriteState::Pending { value: sent, .. }) if *sent == value
        )
    }

    /// Whether trusted HTML files run by themselves, once the service has said so. Any
    /// window may have turned that off since.
    pub(super) fn runs_html(&self, cx: &App) -> Option<bool> {
        match self.effective_value(SettingsField::RunHtml)? {
            SettingsValue::Bool(runs) => Some(runs && !super::html_off::holds(cx)),
            _ => None,
        }
    }

    /// The service has saved what was changed, and the snapshot that has it is
    /// still to come.
    #[cfg(all(test, feature = "ui-test-support"))]
    pub(super) fn ui_test_saved(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pending = self.writes.iter().find_map(|(field, state)| match state {
            WriteState::Pending { request_id, .. } => Some((*field, *request_id)),
            _ => None,
        });
        let (field, id) = pending.expect("a change is on its way");
        let next = self.snapshot.as_ref().unwrap().generation() + 1;
        let (owner, saved) = (self.owner.unwrap(), SettingsWriteOutcome::Confirmed);
        let result = SettingsWriteResult::ui_test_fixture(owner, id, field, next, saved);
        self.apply_write_result(&result, window, cx);
        assert!(matches!(self.writes[&field], WriteState::Confirmed { .. }));
    }

    /// The user has turned that off, and the service has saved it or its answer
    /// is lost.
    #[cfg(all(test, feature = "ui-test-support"))]
    pub(super) fn ui_test_stops_html(
        &mut self,
        is_saved: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let off = SettingsValue::Bool(false);
        self.request(SettingsField::RunHtml, off, cx);
        if is_saved {
            return self.ui_test_saved(window, cx);
        }
        let Some(WriteState::Pending { request_id, .. }) = self.writes.get(&SettingsField::RunHtml)
        else {
            panic!("a change is on its way");
        };
        let reason = "the connection ended".into();
        let result = SettingsWriteResult::ui_test_fixture(
            self.owner.unwrap(),
            *request_id,
            SettingsField::RunHtml,
            self.snapshot.as_ref().unwrap().generation() + 1,
            SettingsWriteOutcome::Uncertain { reason },
        );
        self.apply_write_result(&result, window, cx);
    }

    /// The user turns that on or off.
    #[cfg(all(test, feature = "ui-test-support"))]
    pub(super) fn ui_test_run_html(&mut self, runs: bool, cx: &mut Context<Self>) {
        self.request(SettingsField::RunHtml, SettingsValue::Bool(runs), cx);
    }

    #[cfg(all(test, feature = "ui-test-support"))]
    pub(super) fn ui_test_generation(&self) -> Option<u64> {
        self.generation(SettingsDomain::Appearance)
    }

    /// The service has been asked again after that. What it said comes next.
    #[cfg(all(test, feature = "ui-test-support"))]
    pub(super) fn ui_test_reconciled(&mut self, cx: &mut Context<Self>) {
        let uncertain = self.writes.iter().find_map(|(field, state)| match state {
            WriteState::Uncertain { request_id, .. } => Some((*field, *request_id)),
            _ => None,
        });
        let next = self.snapshot.as_ref().unwrap().generation() + 1;
        let asked = vec![uncertain.expect("an answer is lost")];
        let domain = SettingsDomain::Appearance;
        let owner = self.owner.unwrap();
        let settled = SettingsReconciled::ui_test_fixture(owner, next, domain, asked);
        self.apply_reconciled(&settled, cx);
    }

    fn reset_captured(
        &mut self,
        owner: Option<Uuid>,
        field: SettingsField,
        expected: SettingsValue,
        cx: &mut Context<Self>,
    ) {
        if self.default_value(field).as_ref() == Some(&expected) {
            self.request_captured(owner, field, expected, cx);
        }
    }

    fn notification_notice(&self) -> Option<String> {
        if let Some(error) = &self.notification_error {
            return Some(format!("Couldn’t refresh notifications: {error}"));
        }
        let snapshot = self.notification.as_ref()?;
        if let Some(error) = snapshot.metadata_error() {
            return Some(format!("Reset defaults unavailable: {error}"));
        }
        NOTIFICATIONS
            .iter()
            .any(|field| snapshot.default_value(*field).is_none())
            .then(|| "Some reset defaults are unavailable".into())
    }

    pub(super) fn set_owner(
        &mut self,
        connection: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.owner == Some(connection) {
            return;
        }
        self.clear(window, cx);
        self.owner = Some(connection);
    }

    pub(super) fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.owner = None;
        self.snapshot = None;
        self.notification = None;
        self.notification_generation = 0;
        self.notification_error = None;
        self.backdrop_image_error = None;
        self.writes.clear();
        self.choices.clear();
        for select in self.selects.values() {
            select.update(cx, |select, cx| {
                select.set_items(SearchableVec::new(Vec::<String>::new()), window, cx);
                select.set_selected_index(None, window, cx);
            });
        }
        cx.notify();
    }

    pub(super) fn apply_write_result(
        &mut self,
        result: &SettingsWriteResult,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        super::html_off::answer(result, cx);
        if self.owner != Some(result.connection_id()) {
            return;
        }
        let field = result.field();
        let value = match self.writes.get(&field) {
            Some(WriteState::Pending { request_id, value })
                if *request_id == result.request_id() =>
            {
                value.clone()
            }
            _ => return,
        };
        let state = match result.outcome() {
            SettingsWriteOutcome::Confirmed => {
                if self
                    .generation(field.domain())
                    .is_some_and(|generation| generation >= result.generation())
                {
                    self.writes.remove(&field);
                    cx.notify();
                    return;
                }
                WriteState::Confirmed {
                    generation: result.generation(),
                    value,
                }
            }
            SettingsWriteOutcome::Rejected { reason } => WriteState::Rejected {
                reason: reason.clone(),
            },
            SettingsWriteOutcome::Uncertain { reason } => WriteState::Uncertain {
                request_id: result.request_id(),
                reason: reason.clone(),
                settled: Settled::No,
            },
        };
        self.writes.insert(field, state);
        cx.notify();
    }

    pub(super) fn apply_reconciled(
        &mut self,
        reconciliation: &SettingsReconciled,
        cx: &mut Context<Self>,
    ) {
        if self.owner != Some(reconciliation.connection_id()) {
            return;
        }
        for (field, request_id) in reconciliation.requests() {
            if field.domain() != reconciliation.domain() {
                continue;
            }
            let now = self.generation(field.domain());
            let Some(state) = self.writes.get_mut(field) else {
                continue;
            };
            if let WriteState::Uncertain {
                request_id: pending,
                settled,
                ..
            } = state
            {
                if pending == request_id {
                    *settled = Settled::With(reconciliation.generation());
                    state.settle(now.unwrap_or(0));
                }
            }
        }
        cx.notify();
    }

    pub(super) fn reject_update(
        &mut self,
        request_id: Uuid,
        reason: impl Into<String>,
        cx: &mut Context<Self>,
    ) {
        super::html_off::never_sent(request_id, cx);
        if let Some((field, _)) = self.writes.iter().find(|(_, state)| {
            matches!(state, WriteState::Pending { request_id: pending, .. }
                if *pending == request_id)
        }) {
            let field = *field;
            self.writes.insert(
                field,
                WriteState::Rejected {
                    reason: reason.into(),
                },
            );
            cx.notify();
        }
    }

    /// Focus the page; a row left waiting for a key stops waiting.
    pub(super) fn focus(&mut self, window: &mut Window, cx: &mut App) {
        self.keyboard.cancel_recording();
        self.focus.focus(window, cx);
    }

    /// Show the Keyboard section with its search field focused.
    pub(super) fn show_keyboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.section != Section::Keyboard {
            self.section = Section::Keyboard;
            self.scroll.set_offset(point(px(0.), px(0.)));
        }
        self.keyboard.cancel_recording();
        self.keyboard.focus_search(window, cx);
        cx.notify();
    }

    /// Show the Voice section, ready for a key.
    pub(super) fn show_voice(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.keyboard.cancel_recording();
        self.section = Section::Voice;
        self.scroll.set_offset(point(px(0.), px(0.)));
        self.voice.update(cx, |page, cx| {
            page.open(window, cx);
            page.focus_key(window, cx);
        });
        cx.notify();
    }

    /// Show the Assistant section, ready for a key.
    pub(super) fn show_assistant(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.keyboard.cancel_recording();
        self.section = Section::Assistant;
        self.scroll.set_offset(point(px(0.), px(0.)));
        self.assistant.update(cx, |page, cx| {
            page.open(cx);
            page.focus_key(window, cx);
        });
        cx.notify();
    }

    fn restore_select(&self, field: SettingsField, window: &mut Window, cx: &mut Context<Self>) {
        let Some(snapshot) = &self.snapshot else {
            return;
        };
        let Some(value) = snapshot.value(field) else {
            return;
        };
        let label = self
            .choices
            .get(&field)
            .and_then(|choices| choices.iter().find(|(_, candidate)| candidate == &value))
            .map(|(label, _)| label.clone());
        if let Some(select) = self.selects.get(&field) {
            select.update(cx, |select, cx| {
                if let Some(label) = label {
                    select.set_selected_value(&label, window, cx);
                } else {
                    select.set_selected_index(None, window, cx);
                }
            });
        }
    }

    fn options(&self, field: SettingsField) -> Vec<(String, SettingsValue)> {
        let Some(snapshot) = &self.snapshot else {
            return Vec::new();
        };
        if field.is_theme() {
            return self.theme_options(field, snapshot);
        }
        let values: Option<Vec<SettingsValue>> = match field {
            SettingsField::Theme
            | SettingsField::ThemeDark
            | SettingsField::ThemeLight
            | SettingsField::TerminalTheme
            | SettingsField::TerminalThemeDark
            | SettingsField::TerminalThemeLight => None,
            SettingsField::FontFamily | SettingsField::TerminalFontFamily => {
                let mut fonts = self
                    .available_fonts
                    .iter()
                    .take(4096)
                    .cloned()
                    .collect::<Vec<_>>();
                if let Some(SettingsValue::Text(current)) = snapshot.value(field) {
                    if !current.is_empty()
                        && self.available_fonts.binary_search(&current).is_ok()
                        && !fonts.contains(&current)
                    {
                        fonts.push(current);
                        fonts.sort_unstable();
                    }
                }
                let choices = std::iter::once(SettingsValue::Text(String::new()))
                    .chain(fonts.into_iter().map(SettingsValue::Text))
                    .collect();
                Some(choices)
            }
            SettingsField::DrawerPinned
            | SettingsField::ScrollToBottom
            | SettingsField::ReconnectHosts
            | SettingsField::RunHtml
            | SettingsField::AutoForwardPorts
            | SettingsField::ReachOpenScreens
            | SettingsField::TabsShowSplit
            | SettingsField::TabsShowFloat
            | SettingsField::TabsShowMaximize
            | SettingsField::TabsLocked
            | SettingsField::AgentsEnabled
            | SettingsField::AgentsOpenInChat
            | SettingsField::AgentsShowLimits
            | SettingsField::AgentsShowSubagentResults
            | SettingsField::AgentsShowChatEvents
            | SettingsField::BackgroundImage
            | SettingsField::NotificationEnabled
            | SettingsField::NotificationToasts
            | SettingsField::NotificationDesktop
            | SettingsField::NotificationProcessFinished
            | SettingsField::NotificationProcessExited
            | SettingsField::NotificationProcessCrashed
            | SettingsField::NotificationProgramStatus => None,
            SettingsField::WindowBackdrop => snapshot.choices(field).map(|choices| {
                let current = match snapshot.value(field) {
                    Some(SettingsValue::Text(current)) => current,
                    _ => String::new(),
                };
                choices
                    .iter()
                    .filter(|choice| {
                        if choice.as_str() == current {
                            return true;
                        }
                        if choice.as_str() == "mica-alt" {
                            return false;
                        }
                        if choice.as_str() == "mica" && !cfg!(target_os = "windows") {
                            return false;
                        }
                        true
                    })
                    .cloned()
                    .map(SettingsValue::Text)
                    .collect()
            }),
            SettingsField::BackgroundOpacity => snapshot.limits(field).and_then(|limits| {
                if limits.values().is_empty() {
                    return None;
                }
                let mut ordered = limits.values().to_vec();
                ordered.sort_by(|a, b| match (*a == 0., *b == 0.) {
                    (true, false) => std::cmp::Ordering::Less,
                    (false, true) => std::cmp::Ordering::Greater,
                    _ => b.total_cmp(a),
                });
                Some(ordered.into_iter().map(SettingsValue::Number).collect())
            }),
            SettingsField::InterfaceStyle
            | SettingsField::WindowDecoration
            | SettingsField::WindowButtons
            | SettingsField::TitleBarStyle
            | SettingsField::ThemeMode
            | SettingsField::BackgroundBlur
            | SettingsField::ZoomScope
            | SettingsField::CloseOnExit
            | SettingsField::EditorFile
            | SettingsField::EditorFolder
            | SettingsField::TabsCloseButton => snapshot
                .choices(field)
                .map(|choices| choices.iter().cloned().map(SettingsValue::Text).collect()),
            SettingsField::FontSize
            | SettingsField::TerminalFontSize
            | SettingsField::Zoom
            | SettingsField::DrawerWidth => snapshot.limits(field).and_then(|limits| {
                if !limits.values().is_empty() {
                    return Some(
                        limits
                            .values()
                            .iter()
                            .copied()
                            .map(SettingsValue::Number)
                            .collect(),
                    );
                }
                let (min, max, step) = (limits.min()?, limits.max()?, limits.step()?);
                if !min.is_finite()
                    || !max.is_finite()
                    || !step.is_finite()
                    || step <= 0.
                    || max < min
                    || (max - min) / step > 100.
                {
                    return None;
                }
                let count = ((max - min) / step).round() as usize;
                Some(
                    (0..=count)
                        .map(|index| {
                            SettingsValue::Number(
                                ((min + step * index as f64) * 1000.).round() / 1000.,
                            )
                        })
                        .collect(),
                )
            }),
        };
        values
            .unwrap_or_default()
            .into_iter()
            .filter(|value| SettingsEdit::new(field, value.clone()).is_ok())
            .map(|value| (display_value(field, &value), value))
            .collect()
    }

    /// The catalog's themes or palettes for a field, labelled by name and
    /// stored by identifier. A field for one mode offers that mode's entries
    /// and the stored one. A terminal field also offers `default` where the
    /// service knows the field.
    fn theme_options(
        &self,
        field: SettingsField,
        snapshot: &AppearanceSnapshot,
    ) -> Vec<(String, SettingsValue)> {
        let current = match snapshot.value(field) {
            Some(SettingsValue::Text(current)) => current,
            _ => String::new(),
        };
        let scheme = match field {
            SettingsField::ThemeDark | SettingsField::TerminalThemeDark => Some(ColorScheme::Dark),
            SettingsField::ThemeLight | SettingsField::TerminalThemeLight => {
                Some(ColorScheme::Light)
            }
            _ => None,
        };
        let offered = |id: &str, entry: ColorScheme| {
            scheme.is_none_or(|scheme| scheme == entry) || id == current
        };
        let mut entries: Vec<(String, String)> = if field.is_terminal_theme() {
            self.themes
                .palettes()
                .iter()
                .filter(|palette| {
                    let scheme = if palette.is_dark() {
                        ColorScheme::Dark
                    } else {
                        ColorScheme::Light
                    };
                    offered(&palette.id, scheme)
                })
                .map(|palette| (palette.name.clone(), palette.id.clone()))
                .collect()
        } else {
            self.themes
                .ui_themes()
                .iter()
                .filter(|theme| offered(&theme.id, theme.scheme))
                .map(|theme| (theme.name.clone(), theme.id.clone()))
                .collect()
        };
        entries.sort_by_cached_key(|(name, _)| name.to_lowercase());
        let mut labels = std::collections::HashSet::new();
        let default = (field.is_terminal_theme()
            && snapshot
                .metadata()
                .is_some_and(|metadata| metadata.default_value(field).is_some()))
        .then(|| "default".to_owned());
        default
            .into_iter()
            .map(|id| (display_value(field, &SettingsValue::Text(id.clone())), id))
            .chain(entries)
            .map(|(name, id)| {
                // The select tells entries apart by label.
                let label = if labels.insert(name.clone()) {
                    name
                } else {
                    format!("{name} ({id})")
                };
                (label, SettingsValue::Text(id))
            })
            .filter(|(_, value)| SettingsEdit::new(field, value.clone()).is_ok())
            .collect()
    }

    /// Take a reloaded catalog and offer its themes.
    pub(super) fn set_themes(
        &mut self,
        themes: Rc<ThemeCatalog>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.themes = themes;
        for field in SettingsField::ALL {
            if !field.is_theme() {
                continue;
            }
            let choices = self.options(field);
            let labels: Vec<String> = choices.iter().map(|(label, _)| label.clone()).collect();
            self.choices.insert(field, choices);
            if let Some(select) = self.selects.get(&field) {
                select.update(cx, |select, cx| {
                    select.set_items(SearchableVec::new(labels), window, cx)
                });
                self.restore_select(field, window, cx);
            }
        }
        cx.notify();
    }

    fn request(&mut self, field: SettingsField, value: SettingsValue, cx: &mut Context<Self>) {
        if !self.enabled(field) {
            return;
        }
        let Some(connection_id) = self.owner else {
            return;
        };
        if self.value(field).as_ref() == Some(&value) {
            return;
        }
        let Ok(edit) = SettingsEdit::new(field, value.clone()) else {
            return;
        };
        let request_id = Uuid::new_v4();
        if matches!(
            field,
            SettingsField::BackgroundImage | SettingsField::WindowBackdrop
        ) {
            self.backdrop_image_error = None;
        }
        if field == SettingsField::RunHtml && value == SettingsValue::Bool(false) {
            super::html_off::ask(connection_id, request_id, cx);
        }
        self.writes
            .insert(field, WriteState::Pending { request_id, value });
        cx.emit(SettingsEvent::Update {
            connection_id,
            request_id,
            edit,
        });
        cx.notify();
    }

    /// The value of a setting, as its control names it.
    pub(super) fn named(&self, field: SettingsField) -> Option<String> {
        self.value(field).map(|value| display_value(field, &value))
    }

    /// Change a setting to the value of this name. The error tells which ones
    /// there are.
    pub(super) fn set_by_name(
        &mut self,
        field: SettingsField,
        wanted: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let plain = |text: &str| -> String {
            let letters = text.chars().filter(|c| !c.is_whitespace() && *c != '%');
            letters.flat_map(char::to_lowercase).collect()
        };
        let choices = match is_switch(field) {
            true => [true, false]
                .map(SettingsValue::Bool)
                .map(|value| (display_value(field, &value), value))
                .into(),
            false => self.options(field),
        };
        let is_it = |(name, value): &&(String, SettingsValue)| {
            let id = match value {
                SettingsValue::Text(id) => id.clone(),
                SettingsValue::Number(number) => number.to_string(),
                SettingsValue::Bool(is_on) => is_on.to_string(),
                SettingsValue::List(_) => String::new(),
            };
            [name, &id].iter().any(|it| plain(it) == plain(wanted))
        };
        let Some((_, value)) = choices.iter().find(is_it) else {
            if choices.is_empty() {
                return Err("It cannot be changed now".into());
            }
            let names: Vec<_> = choices.iter().map(|(name, _)| name.as_str()).collect();
            return Err(format!("Possible are: {}", names.join(", ")));
        };
        if self.value(field).as_ref() == Some(value) {
            return Ok(());
        }
        if !self.enabled(field) {
            return Err("It cannot be changed now".into());
        }
        self.request(field, value.clone(), cx);
        Ok(())
    }

    fn enabled(&self, field: SettingsField) -> bool {
        let is_open = |state: &WriteState| {
            matches!(
                state,
                WriteState::Pending { .. } | WriteState::Confirmed { .. }
            ) || state.is_uncertain()
        };
        if self.writes.get(&field).is_some_and(is_open) {
            return false;
        }
        if field.domain() == SettingsDomain::Notifications {
            return self.value(field).is_some();
        }
        // A server without metadata takes the fields every server knows,
        // within the fallback limits.
        self.snapshot.as_ref().is_some_and(|snapshot| {
            snapshot
                .metadata()
                .map_or(!field.needs_metadata(), |metadata| {
                    !field.needs_metadata() || metadata.default_value(field).is_some()
                })
        }) && (is_switch(field)
            || is_file_picker(field)
            || field == SettingsField::ReconnectHosts
            || self
                .choices
                .get(&field)
                .is_some_and(|choices| !choices.is_empty()))
    }

    fn status(&self, field: SettingsField) -> Option<String> {
        match self.writes.get(&field) {
            Some(WriteState::Pending { value, .. }) => {
                Some(format!("Applying {}…", display_value(field, value)))
            }
            Some(WriteState::Confirmed { .. }) => Some("Checking saved value…".into()),
            Some(WriteState::Rejected { reason, .. }) => Some(format!("Couldn’t save: {reason}")),
            Some(WriteState::Uncertain { reason, .. }) => {
                Some(format!("Save status unknown: {reason}"))
            }
            None => {
                if field.domain() == SettingsDomain::Notifications {
                    return None;
                }
                let snapshot = self.snapshot.as_ref()?;
                if let Some(error) = snapshot.metadata_error() {
                    return Some(format!(
                        "The server named no settings limits, so built-in ones apply: {error}"
                    ));
                }
                if field == SettingsField::BackgroundImage {
                    if let Some(error) = &self.backdrop_image_error {
                        return Some(error.clone());
                    }
                    let image_backdrop = self.effective_value(SettingsField::WindowBackdrop)
                        == Some(SettingsValue::Text("image".into()));
                    let empty_path = !matches!(
                        self.effective_value(SettingsField::BackgroundImage),
                        Some(SettingsValue::Text(path)) if !path.trim().is_empty()
                    );
                    if image_backdrop && empty_path {
                        return Some("Choose a PNG, JPEG or WebP file".into());
                    }
                    return None;
                }
                if field == SettingsField::WindowBackdrop {
                    let translucent_backdrop = matches!(
                        self.effective_value(SettingsField::WindowBackdrop),
                        Some(SettingsValue::Text(ref mode))
                            if matches!(
                                mode.as_str(),
                                "blurred" | "mica" | "mica-alt" | "transparent" | "image"
                            )
                    );
                    if translucent_backdrop
                        && self.effective_value(SettingsField::BackgroundOpacity)
                            == Some(SettingsValue::Number(100.))
                    {
                        return Some(
                            "Background opacity is 100%; lower it to reveal the backdrop".into(),
                        );
                    }
                }
                // Files of the themes directory that could not be loaded.
                let problems = self.themes.problems();
                if field == SettingsField::Theme && !problems.is_empty() {
                    let shown = problems.iter().take(3).cloned().collect::<Vec<_>>();
                    let more = problems.len() - shown.len();
                    Some(format!(
                        "Not loaded from the themes directory: {}{}",
                        shown.join("; "),
                        if more > 0 {
                            format!("; and {more} more")
                        } else {
                            String::new()
                        }
                    ))
                } else {
                    None
                }
            }
        }
    }

    fn render_field(&self, field: SettingsField, cx: &mut Context<Self>) -> Field {
        let owner = self.owner;
        let current = self.effective_value(field);
        let default = self.default_value(field);
        let uses_system = self.effective_value(SettingsField::InterfaceStyle)
            == Some(SettingsValue::Text("system".into()));
        let theme_owned = matches!(
            field,
            SettingsField::ThemeMode
                | SettingsField::Theme
                | SettingsField::ThemeDark
                | SettingsField::ThemeLight
                | SettingsField::WindowBackdrop
                | SettingsField::BackgroundOpacity
                | SettingsField::BackgroundImage
                | SettingsField::BackgroundBlur
                | SettingsField::FontSize
                | SettingsField::FontFamily
        );
        let system_owned = uses_system && theme_owned;
        let enabled = self.enabled(field) && !system_owned;
        let disabled_reason = if system_owned {
            Some("Managed by System interface style; your theme selection is kept")
        } else if current.is_none() {
            Some("Connecting to local settings")
        } else if self.writes.contains_key(&field) {
            None
        } else if !enabled {
            Some("Choices unavailable")
        } else {
            None
        };
        let control: AnyElement = if is_switch(field) {
            let checked = matches!(current.as_ref(), Some(SettingsValue::Bool(true)));
            let weak = cx.entity().downgrade();
            Switch::new(field.path())
                .accessibility_label(field_label(field))
                .checked(checked)
                .disabled(!enabled)
                .on_change(move |next, _, cx| {
                    let next = *next;
                    let _ = weak.update(cx, |this, cx| {
                        this.request_captured(owner, field, SettingsValue::Bool(next), cx);
                    });
                })
                .into_any_element()
        } else if is_file_picker(field) {
            let effective = self.effective_value(field);
            let is_empty = !matches!(
                effective.as_ref(),
                Some(SettingsValue::Text(path)) if !path.trim().is_empty()
            );
            let label = effective
                .as_ref()
                .map(|value| display_value(field, value))
                .unwrap_or_else(|| "None".into());
            let picker_bg = cx.theme().field.unwrap_or(cx.theme().background);
            div()
                .flex()
                .items_center()
                .gap_2()
                .w_full()
                .min_w_0()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .px_2()
                        .py_1()
                        .rounded(cx.theme().radius)
                        .border_1()
                        .border_color(cx.theme().input)
                        .bg(picker_bg)
                        .text_sm()
                        .text_color(if is_empty {
                            cx.theme().muted_foreground
                        } else {
                            cx.theme().foreground
                        })
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .child(label),
                )
                .child(
                    Button::new("settings-choose-background-image")
                        .label("Choose…")
                        .accessibility_label("Choose background image")
                        .when(cfg!(all(test, feature = "ui-test-support")), |button| {
                            button.debug_selector(|| "settings-choose-background-image".into())
                        })
                        .outline()
                        .small()
                        .flex_none()
                        .disabled(!enabled)
                        .on_click(cx.listener(move |_, _, _, cx| {
                            let receiver = cx.prompt_for_paths(PathPromptOptions {
                                files: true,
                                directories: false,
                                multiple: false,
                                prompt: Some("Choose background image".into()),
                            });
                            let captured_owner = owner;
                            cx.spawn(async move |this, cx| match receiver.await {
                                Ok(Ok(Some(paths))) => {
                                    let Some(path) = paths.into_iter().next() else {
                                        return;
                                    };
                                    let Some(path) = path.to_str().map(str::to_owned) else {
                                        let _ = this.update(cx, |this, cx| {
                                            this.set_backdrop_image_error(
                                                Some("Image path is not valid UTF-8.".into()),
                                                cx,
                                            );
                                        });
                                        return;
                                    };
                                    let _ = this.update(cx, |this, cx| {
                                        if SettingsEdit::new(
                                            SettingsField::BackgroundImage,
                                            SettingsValue::Text(path.clone()),
                                        )
                                        .is_err()
                                        {
                                            this.set_backdrop_image_error(
                                                Some(
                                                    "Image path is too long or contains unsupported characters."
                                                        .into(),
                                                ),
                                                cx,
                                            );
                                            return;
                                        }
                                        this.backdrop_image_error = None;
                                        this.request_captured(
                                            captured_owner,
                                            SettingsField::BackgroundImage,
                                            SettingsValue::Text(path),
                                            cx,
                                        );
                                    });
                                }
                                Ok(Ok(None)) | Err(_) => {}
                                Ok(Err(error)) => {
                                    let _ = this.update(cx, |this, cx| {
                                        this.set_backdrop_image_error(
                                            Some(format!("Could not open file picker: {error}")),
                                            cx,
                                        );
                                    });
                                }
                            })
                            .detach();
                        })),
                )
                .into_any_element()
        } else {
            let select = self.selects.get(&field).expect("known select field");
            Select::new(select)
                .id(field.path())
                .accessibility_label(field_label(field))
                .placeholder(
                    current
                        .as_ref()
                        .map(|value| display_value(field, value))
                        .unwrap_or_else(|| "Loading…".into()),
                )
                .menu_max_h(rems(18.))
                .disabled(!enabled)
                .w_full()
                .into_any_element()
        };
        let weak = cx.entity().downgrade();
        let can_reset = enabled
            && default.as_ref().is_some_and(|default| {
                Some(default) != current.as_ref()
                    && (is_switch(field)
                        || is_file_picker(field)
                        || self.choices.get(&field).is_some_and(|choices| {
                            choices.iter().any(|(_, value)| value == default)
                        }))
            });
        let reset = Button::new(SharedString::from(format!(
            "settings-reset-{}",
            field.path()
        )))
        .label("Reset")
        .accessibility_label(format!("Reset {}", field_label(field)))
        .when(cfg!(all(test, feature = "ui-test-support")), |button| {
            button.debug_selector(|| format!("settings-reset-{}", field.path()))
        })
        .ghost()
        .small()
        .disabled(!can_reset)
        .on_click(move |_, _, cx| {
            if let Some(default) = default.clone() {
                let _ = weak.update(cx, |this, cx| {
                    this.reset_captured(owner, field, default, cx)
                });
            }
        });
        let mut field_view = Field::new()
            .label(field_label(field))
            .description(field_description(field))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .w_full()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .when(cfg!(all(test, feature = "ui-test-support")), |control| {
                                control
                                    .debug_selector(|| format!("settings-control-{}", field.path()))
                            })
                            .child(control),
                    )
                    .child(reset),
            );
        if let Some(status) = self.status(field) {
            let status_color = if field == SettingsField::BackgroundImage
                && !self.writes.contains_key(&field)
                && self.backdrop_image_error.is_some()
            {
                cx.theme().danger
            } else {
                cx.theme().muted_foreground
            };
            field_view = field_view.child(div().text_sm().text_color(status_color).child(status));
        } else if let Some(reason) = disabled_reason {
            field_view = field_view.child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(reason),
            );
        }
        field_view
    }
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The compact layout's header leads back from here.
        let closes = !crate::device::compact(window, cx);
        let mut nav = div().flex().gap_1().flex_wrap();
        // Its only setting forwards ports without being asked.
        let remote = !crate::device::remote_only(cx);
        let sections = Section::ALL
            .into_iter()
            .filter(|section| {
                let needs_desktop = [Section::Remote, Section::Voice, Section::Assistant];
                remote || !needs_desktop.contains(section)
            })
            .chain(self.wsl.offered().then_some(Section::Wsl))
            .chain([Section::About]);
        for section in sections {
            let selected = self.section == section;
            nav = nav.child(
                Button::new(SharedString::from(format!("settings-nav-{}", section.id())))
                    .label(section.title())
                    .when(cfg!(all(test, feature = "ui-test-support")), |button| {
                        button.debug_selector(|| format!("settings-nav-{}", section.id()))
                    })
                    .selected(selected)
                    .ghost()
                    .xsmall()
                    .h(rems(24. / 16.))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if this.section != section {
                            this.section = section;
                            this.keyboard.cancel_recording();
                            this.scroll.set_offset(point(px(0.), px(0.)));
                            match section {
                                Section::Voice => {
                                    this.voice.update(cx, |page, cx| page.open(window, cx))
                                }
                                Section::Assistant => {
                                    this.assistant.update(cx, |page, cx| page.open(cx))
                                }
                                _ => {}
                            }
                            cx.notify();
                        }
                    })),
            );
        }
        let notification_notice = (self.section == Section::Notifications)
            .then(|| self.notification_notice())
            .flatten();
        let image_backdrop = self.effective_value(SettingsField::WindowBackdrop)
            == Some(SettingsValue::Text("image".into()));
        let has_image = matches!(
            self.effective_value(SettingsField::BackgroundImage),
            Some(SettingsValue::Text(path)) if !path.trim().is_empty()
        );
        let mut form = Form::new();
        let has_engine = crate::web_view::WebView::is_available();
        for field in self.section.fields_with(has_engine) {
            if !crate::device::offers(field, cx) {
                continue;
            }
            if field == SettingsField::BackgroundImage && !image_backdrop && !has_image {
                continue;
            }
            if field == SettingsField::BackgroundBlur && !image_backdrop {
                continue;
            }
            form = form.child(self.render_field(field, cx));
        }
        div()
            .id("settings-view")
            .when(cfg!(all(test, feature = "ui-test-support")), |view| {
                view.debug_selector(|| "settings-view".into())
            })
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .size_full()
            .min_w_0()
            .min_h_0()
            .when(cx.theme().sidebar.a >= 1., |view| {
                view.bg(cx.theme().sidebar)
            })
            .text_color(cx.theme().foreground)
            .child(
                div()
                    .when(cfg!(all(test, feature = "ui-test-support")), |view| {
                        view.debug_selector(|| "settings-nav".into())
                    })
                    .w_full()
                    .border_b_1()
                    .py_2()
                    .flex_none()
                    .border_color(cx.theme().sidebar_border)
                    .text_color(cx.theme().sidebar_foreground)
                    .px_3()
                    .child(nav),
            )
            .child(
                div()
                    .id("settings-content")
                    .when(cfg!(all(test, feature = "ui-test-support")), |view| {
                        view.debug_selector(|| "settings-content".into())
                    })
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .child(
                        div()
                            .w_full()
                            .px_4()
                            .py_4()
                            .flex()
                            .flex_col()
                            .gap_5()
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_start()
                                    .justify_between()
                                    .gap_3()
                                    .when(cfg!(all(test, feature = "ui-test-support")), |view| {
                                        view.debug_selector(|| "settings-header".into())
                                    })
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .min_w_0()
                                            .gap_1()
                                            .child(
                                                div()
                                                    .text_size(rems(15. / 16.))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child(self.section.title()),
                                            )
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .text_color(cx.theme().muted_foreground)
                                                    .child(self.section.description()),
                                            ),
                                    )
                                    .when(closes, |header| {
                                        header.child(
                                            Button::new("settings-close")
                                                .when(
                                                    cfg!(all(test, feature = "ui-test-support")),
                                                    |button| {
                                                        button.debug_selector(|| {
                                                            "settings-close".into()
                                                        })
                                                    },
                                                )
                                                .label("Close")
                                                .ghost()
                                                .small()
                                                .flex_none()
                                                .on_click(cx.listener(|_, _, _, cx| {
                                                    cx.emit(SettingsEvent::Close)
                                                })),
                                        )
                                    }),
                            )
                            .when_some(notification_notice, |view, notice| {
                                view.child(
                                    div()
                                        .text_sm()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(notice),
                                )
                            })
                            .child(form)
                            .when(self.section == Section::Wsl, |view| {
                                view.child(self.render_wsl(cx))
                            })
                            .when(self.section == Section::Keyboard, |view| {
                                view.child(self.keyboard.render(cx))
                            })
                            .when(self.section == Section::Voice, |view| {
                                view.child(self.voice.clone())
                            })
                            .when(self.section == Section::Assistant, |view| {
                                view.child(self.assistant.clone())
                            })
                            .when(self.section == Section::About, |view| {
                                view.child(self.render_about(cx))
                            }),
                    ),
            )
    }
}

fn field_label(field: SettingsField) -> &'static str {
    match field {
        SettingsField::InterfaceStyle => "Interface style",
        SettingsField::WindowDecoration => "Window decoration",
        SettingsField::WindowButtons => "Window buttons",
        SettingsField::TitleBarStyle => "Title bar colors",
        SettingsField::ThemeMode => "Theme mode",
        SettingsField::Theme => "Theme",
        SettingsField::ThemeDark => "Dark theme",
        SettingsField::ThemeLight => "Light theme",
        SettingsField::WindowBackdrop => "Window backdrop",
        SettingsField::BackgroundOpacity => "Background opacity",
        SettingsField::BackgroundImage => "Background image",
        SettingsField::BackgroundBlur => "Image blur",
        SettingsField::FontSize => "Interface font size",
        SettingsField::FontFamily => "Interface font",
        SettingsField::Zoom => "Display zoom",
        SettingsField::ZoomScope => "Zoom applies to",
        SettingsField::TerminalTheme => "Terminal colors",
        SettingsField::TerminalThemeDark => "Terminal colors, dark",
        SettingsField::TerminalThemeLight => "Terminal colors, light",
        SettingsField::TerminalFontFamily => "Terminal font",
        SettingsField::TerminalFontSize => "Terminal font size",
        SettingsField::CloseOnExit => "Close on exit",
        SettingsField::ScrollToBottom => "Scroll to bottom",
        SettingsField::DrawerPinned => "Show drawer",
        SettingsField::DrawerWidth => "Drawer width",
        SettingsField::ReconnectHosts => "Hosts reconnected at start",
        SettingsField::AutoForwardPorts => "Forward new ports",
        SettingsField::ReachOpenScreens => "Access from other devices",
        SettingsField::TabsShowSplit => "Split buttons",
        SettingsField::TabsShowFloat => "Float button",
        SettingsField::TabsShowMaximize => "Minimize and maximize buttons",
        SettingsField::TabsCloseButton => "Tab close button",
        SettingsField::TabsLocked => "Lock tabs",
        SettingsField::AgentsEnabled => "Agent integration",
        SettingsField::AgentsOpenInChat => "Open agents in chat",
        SettingsField::AgentsShowLimits => "Usage limits",
        SettingsField::AgentsShowSubagentResults => "Subagent results",
        SettingsField::AgentsShowChatEvents => "Chat events",
        SettingsField::RunHtml => "Auto-run trusted HTML files",

        SettingsField::EditorFile => "Editor for files",
        SettingsField::EditorFolder => "Editor for folders",
        SettingsField::NotificationEnabled => "Enable notifications",
        SettingsField::NotificationToasts => "Notices in the window",
        SettingsField::NotificationDesktop => "System notifications",
        SettingsField::NotificationProcessFinished => "Process finished",
        SettingsField::NotificationProcessExited => "Process exited",
        SettingsField::NotificationProcessCrashed => "Process crashed",
        SettingsField::NotificationProgramStatus => "Program status",
    }
}

fn field_description(field: SettingsField) -> &'static str {
    match field {
        SettingsField::InterfaceStyle => {
            "System colors, typography and spacing, or your selected theme"
        }
        SettingsField::WindowDecoration => {
            if cfg!(target_os = "linux") {
                "Desktop frame and controls, or Splitty's compact frame"
            } else {
                "System or Splitty frame. Restart Splitty to apply a change"
            }
        }
        SettingsField::WindowButtons => {
            "Desktop layout or minimize, maximize and close; native OS frames keep their controls"
        }
        SettingsField::TitleBarStyle => {
            if cfg!(target_os = "linux") {
                "Color the title bar independently of its style"
            } else {
                "System or interface colors. Restart Splitty to apply a change"
            }
        }
        SettingsField::ThemeMode => "Follow the system or use one theme",
        SettingsField::Theme => "Used when theme mode is fixed",
        SettingsField::ThemeDark => "Used when the system is dark",
        SettingsField::ThemeLight => "Used when the system is light",
        SettingsField::WindowBackdrop => {
            "OS translucency or a local background image behind translucent surfaces"
        }
        SettingsField::BackgroundOpacity => "How opaque the window surfaces are when translucent",
        SettingsField::BackgroundImage => "Local PNG, JPEG or WebP image shown behind the window",
        SettingsField::BackgroundBlur => "Softens the background image for readable terminal text",
        SettingsField::FontSize => "Controls the interface, not terminal text",
        SettingsField::FontFamily => "Choose an installed font or the theme default",
        SettingsField::Zoom => "Scales the interface or terminals according to scope",
        SettingsField::ZoomScope => "Choose which part of this window scales",
        SettingsField::TerminalTheme => "One palette, or one for each mode of the interface theme",
        SettingsField::TerminalThemeDark => "Used with a dark interface theme",
        SettingsField::TerminalThemeLight => "Used with a light interface theme",
        SettingsField::TerminalFontFamily => {
            "An installed font; Default is the theme's terminal font or the bundled one"
        }
        SettingsField::TerminalFontSize => "Terminal text before display zoom",
        SettingsField::CloseOnExit => "When a terminal session ends",
        SettingsField::ScrollToBottom => {
            "Show a control that returns to the newest output while scrolled up"
        }
        SettingsField::DrawerPinned => "Keep the Screen drawer visible",
        SettingsField::DrawerWidth => "Width of the Screen drawer",
        SettingsField::ReconnectHosts => "Chosen per host under Hosts",
        SettingsField::AutoForwardPorts => "When a program on a host starts listening",
        SettingsField::ReachOpenScreens => {
            "A Splitty connected to this computer over SSH sees and uses the Screens open here"
        }
        SettingsField::TabsShowSplit => "Show the split buttons in each group's tab bar",
        SettingsField::TabsShowFloat => "Show the float button in each group's tab bar",
        SettingsField::TabsShowMaximize => {
            "Show the buttons that minimize and maximize a group in its tab bar"
        }
        SettingsField::TabsCloseButton => "On every tab or only the selected one",
        SettingsField::TabsLocked => "Tabs keep their place; no drag and drop",
        SettingsField::AgentsEnabled => "Find coding agents in terminals and offer their chat",
        SettingsField::AgentsOpenInChat => "Show the chat when an agent starts in a terminal",
        SettingsField::AgentsShowLimits => "Show in the chat how much of the subscription is used",
        SettingsField::AgentsShowSubagentResults => "Show a line in the chat when a subagent finishes, fails or stops",
        SettingsField::AgentsShowChatEvents => "Show background results, interrupted or failed turns, context compaction and reviews",
        SettingsField::RunHtml => {
            "Show them with their scripts, cut off from network and files. Off: rendered, until you run one"
        }
        SettingsField::EditorFile => "Opens a file a terminal asks for, after you confirm",
        SettingsField::EditorFolder => "Opens a folder a terminal asks for, after you confirm",
        SettingsField::NotificationEnabled => "Show activity from other terminals in the drawer",
        SettingsField::NotificationToasts => {
            "Show a notice in the corner with a way to the terminal"
        }
        SettingsField::NotificationDesktop => {
            "Notify through the system while this window is in the background"
        }
        SettingsField::NotificationProcessFinished => "When a process finishes",
        SettingsField::NotificationProcessExited => "When a terminal session ends normally",
        SettingsField::NotificationProcessCrashed => "When a terminal session ends with an error",
        SettingsField::NotificationProgramStatus => {
            "When a program waits for you, is done or failed"
        }
    }
}

fn display_value(field: SettingsField, value: &SettingsValue) -> String {
    match value {
        SettingsValue::Bool(true) => "On".into(),
        SettingsValue::Bool(false) => "Off".into(),
        SettingsValue::List(items) => items.join(", "),
        SettingsValue::Text(text) if field == SettingsField::FontFamily && text.is_empty() => {
            "Theme default".into()
        }
        SettingsValue::Text(text)
            if field == SettingsField::TerminalFontFamily && text.is_empty() =>
        {
            "Default".into()
        }
        SettingsValue::Text(text) if field == SettingsField::TerminalTheme && text == "default" => {
            "By interface mode".into()
        }
        SettingsValue::Text(text) if field.is_terminal_theme() && text == "default" => {
            "Follow interface theme".into()
        }
        SettingsValue::Text(text) if field == SettingsField::BackgroundImage => {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                "None".into()
            } else {
                let name = std::path::Path::new(trimmed)
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or(trimmed);
                super::hosts::display(name)
            }
        }
        SettingsValue::Text(text) => match (field, text.as_str()) {
            (SettingsField::InterfaceStyle, "system") => "System".into(),
            (SettingsField::InterfaceStyle, "theme") => "Splitty theme".into(),
            (SettingsField::WindowDecoration, "system") => "System".into(),
            (SettingsField::WindowDecoration, "splitty") => "Splitty".into(),
            (SettingsField::WindowButtons, "system") => "System layout".into(),
            (SettingsField::WindowButtons, "all") => "All three".into(),
            (SettingsField::TitleBarStyle, "system") => "System".into(),
            (SettingsField::TitleBarStyle, "theme") => "Match app theme".into(),
            (SettingsField::ThemeMode, "auto") => "Follow system".into(),
            (SettingsField::ThemeMode, "fixed") => "Fixed".into(),
            (SettingsField::WindowBackdrop, "theme") => "Theme default".into(),
            (SettingsField::WindowBackdrop, "opaque") => "Opaque".into(),
            (SettingsField::WindowBackdrop, "blurred") => "Frosted (behind window)".into(),
            (SettingsField::WindowBackdrop, "mica") => "Wallpaper (Mica)".into(),
            (SettingsField::WindowBackdrop, "mica-alt") => "Wallpaper (Mica Alt)".into(),
            (SettingsField::WindowBackdrop, "transparent") => "Transparent".into(),
            (SettingsField::WindowBackdrop, "image") => "Image".into(),
            (SettingsField::BackgroundBlur, "none") => "Off".into(),
            (SettingsField::BackgroundBlur, "low") => "Subtle".into(),
            (SettingsField::BackgroundBlur, "medium") => "Medium".into(),
            (SettingsField::BackgroundBlur, "high") => "Strong".into(),
            (SettingsField::ZoomScope, "window") => "Whole window".into(),
            (SettingsField::ZoomScope, "terminals") => "Terminals".into(),
            (SettingsField::EditorFile | SettingsField::EditorFolder, "vscode") => "VS Code".into(),
            (SettingsField::EditorFile | SettingsField::EditorFolder, "zed") => "Zed".into(),
            (SettingsField::TabsCloseButton, "always") => "Every tab".into(),
            (SettingsField::TabsCloseButton, "active") => "Selected tab".into(),
            (SettingsField::CloseOnExit, "always") => "Always".into(),
            (SettingsField::CloseOnExit, "never") => "Never".into(),
            (SettingsField::CloseOnExit, "graceful") => "When successful".into(),
            _ => text.clone(),
        },
        SettingsValue::Number(number) if field == SettingsField::BackgroundOpacity => {
            if *number == 0. {
                "Theme default".into()
            } else if *number == 100. {
                "100% (Opaque)".into()
            } else {
                format!("{number:.0}%")
            }
        }
        SettingsValue::Number(number) if field == SettingsField::FontSize && *number == 0. => {
            "Theme default".into()
        }
        SettingsValue::Number(number)
            if matches!(
                field,
                SettingsField::FontSize | SettingsField::TerminalFontSize
            ) =>
        {
            format!("{number:.0} px")
        }
        SettingsValue::Number(number) if field == SettingsField::DrawerWidth => {
            format!("{number:.0} px")
        }
        SettingsValue::Number(number) if field == SettingsField::Zoom => {
            format!("{:.0}%", number * 100.)
        }
        SettingsValue::Number(number) => number.to_string(),
    }
}

#[cfg(test)]
mod about_tests {
    use super::{about_rows, known_commit};

    // Level: unit.
    #[test]
    fn about_rows_name_only_what_the_build_and_the_backend_reported() {
        let version = env!("CARGO_PKG_VERSION");
        assert_eq!(
            about_rows(None, None, None),
            [("version", "Version", version.to_owned())]
        );
        assert_eq!(
            about_rows(Some("0123abcd4567"), Some("0.3.2"), Some("0.3.1")),
            [
                ("version", "Version", version.to_owned()),
                ("commit", "Commit", "0123abcd4567".to_owned()),
                ("backend", "Local backend", "0.3.2".to_owned()),
                ("daemon", "Background daemon", "0.3.1".to_owned()),
            ]
        );
    }

    // Level: unit.
    #[test]
    fn a_commit_is_shown_shortened_and_only_when_the_build_knows_one() {
        assert_eq!(known_commit(None), None);
        assert_eq!(known_commit(Some("")), None);
        assert_eq!(known_commit(Some("unknown")), None);
        assert_eq!(known_commit(Some("abc")), None);
        assert_eq!(known_commit(Some("0123abc")), Some("0123abc"));
        assert_eq!(
            known_commit(Some("0123456789abcdef0123456789abcdef01234567\n")),
            Some("0123456789ab")
        );
    }
}

#[cfg(test)]
mod engine_tests {
    use super::{Section, SettingsField};

    /// settings, HTML Files That Run By Themselves (A system without an
    /// engine).
    #[test]
    fn a_system_without_an_engine_offers_nothing_for_it() {
        let (section, field) = (Section::Workspace, SettingsField::RunHtml);
        assert!(section.fields_with(true).any(|shown| shown == field));
        let left = section.fields_with(false).collect::<Vec<_>>();
        assert!(!left.contains(&field) && !left.is_empty());
    }
}

#[cfg(test)]
mod wsl_tests {
    use super::WslChoice;

    #[test]
    fn the_wsl_section_shows_with_several_distributions_and_says_what_applies_next() {
        let mut choice = WslChoice {
            distros: vec!["Ubuntu".into()],
            chosen: Some("Ubuntu".into()),
            ..WslChoice::default()
        };
        assert!(!choice.offered());
        choice.distros.push("Debian".into());
        assert!(choice.offered());
        assert!(choice.note(Some("Ubuntu")).starts_with("A change applies"));

        choice.checking = Some("Debian".into());
        assert_eq!(choice.note(Some("Ubuntu")), "Checking 'Debian'…");
        choice.checking = None;
        choice.error = Some("'Debian' cannot be used: its default user is root.".into());
        assert!(choice.note(Some("Ubuntu")).contains("default user is root"));
        choice.error = None;
        choice.chosen = Some("Debian".into());
        assert_eq!(
            choice.note(Some("Ubuntu")),
            "Local terminals run in 'Debian' when Splitty starts next."
        );
    }
}

#[cfg(all(test, feature = "ui-test-support"))]
mod tests {
    use super::{SettingsView, WriteState};
    use crate::appearance::ThemeCatalog;
    use crate::updates::Updates;
    use gpui_kit::{Entity, TestAppContext};
    use splitty_client_core::appearance::test_support::{settings_snapshot, Availability};
    use splitty_client_core::appearance::AppearanceSnapshot;
    use splitty_client_core::local_service::{
        SettingsReconciled, SettingsWriteOutcome, SettingsWriteResult,
    };
    use splitty_client_core::settings::{SettingsDomain, SettingsField, SettingsValue};
    use std::rc::Rc;
    use std::sync::Arc;
    use uuid::Uuid;

    fn show(
        view: &Entity<SettingsView>,
        window: &mut gpui_kit::VisualTestContext,
        snapshot: Arc<AppearanceSnapshot>,
    ) {
        window.update(|window, cx| {
            view.update(cx, |view, cx| view.set_snapshot(snapshot, window, cx));
            window.draw(cx).clear(cx);
        });
    }

    // Level: in-process (view test in a test window).
    #[test]
    fn about_shows_the_app_version_and_the_backend_version_once_it_is_known() {
        let mut cx = TestAppContext::single();
        cx.update(gpui_kit::init);
        let (view, window) = cx.add_window_view(|window, cx| {
            SettingsView::new(
                Rc::new(ThemeCatalog::load(None)),
                Vec::new(),
                gpui_kit::WeakEntity::new_invalid(),
                window,
                cx,
            )
        });
        let draw = |window: &mut gpui_kit::VisualTestContext| {
            window.update(|window, cx| window.draw(cx).clear(cx));
        };
        draw(window);
        assert!(window.debug_bounds("settings-nav-about").is_some());
        assert!(window.debug_bounds("settings-about-version").is_none());
        window.update(|_, cx| {
            view.update(cx, |view, cx| {
                view.section = super::Section::About;
                cx.notify();
            });
        });
        draw(window);
        assert!(window.debug_bounds("settings-about-version").is_some());
        assert!(window.debug_bounds("settings-about-daemon").is_none());
        window.update(|_, cx| {
            view.update(cx, |view, cx| view.set_daemon_version(Some("0.3.1"), cx));
        });
        draw(window);
        assert!(window.debug_bounds("settings-about-daemon").is_some());
        assert_eq!(
            window.debug_bounds("settings-about-commit").is_some(),
            super::build_commit().is_some(),
            "a commit row needs a commit of the build"
        );
        assert!(window.debug_bounds("settings-about-backend").is_none());
        window.update(|_, cx| {
            view.update(cx, |view, cx| {
                view.set_backend_version(Some("0.3.2\u{1b}[31m\u{202e}"), cx);
                assert_eq!(
                    view.backend_version.as_deref(),
                    Some("0.3.2\u{fffd}[31m\u{fffd}"),
                    "backend text is shown as plain text"
                );
                view.set_backend_version(Some("0.3.2"), cx);
            });
        });
        draw(window);
        assert!(window.debug_bounds("settings-about-backend").is_some());
        let switch = "settings-update-check";
        assert!(
            window.debug_bounds(switch).is_none(),
            "no build of a release"
        );
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("updates.json");
        window.update(|_, cx| Updates::ui_test_found(path, "999.0.0", cx));
        draw(window);
        let row = window.debug_bounds(switch).expect("the switch");
        let at = gpui_kit::point(row.left() + gpui_kit::px(10.), row.center().y);
        window.simulate_click(at, gpui_kit::Modifiers::default());
        window.update(|_, cx| {
            assert_eq!(Updates::checks(cx), Some(false));
            assert_eq!(Updates::news(cx), None, "what was found goes with it");
        });
        window.update(|_, cx| {
            view.update(cx, |view, cx| view.set_backend_version(None, cx));
        });
        draw(window);
        assert!(window.debug_bounds("settings-about-backend").is_none());
    }

    // Level: in-process (the workspace view with a fixture model).
    #[test]
    fn the_window_hands_its_backend_version_to_the_settings() {
        use splitty_client_core::workspace::WindowWorkspace;
        crate::workspace::chrome::view_tests::with_view(|window, view| {
            let mut model = WindowWorkspace::new(Uuid::new_v4());
            model.ui_test_local_screen_fixture("Work").unwrap();
            window.update(|window, cx| {
                view.update(cx, |workspace, cx| {
                    workspace.reconcile(model.clone(), window, cx);
                    assert_eq!(workspace.settings.read(cx).backend_version, None);
                });
            });
            // The ordinary update fixture records the backend's version 0.2.4.
            model
                .ui_test_host_update_fixture("about.example.test", false)
                .unwrap();
            window.update(|window, cx| {
                view.update(cx, |workspace, cx| {
                    workspace.reconcile(model, window, cx);
                    assert_eq!(
                        workspace.settings.read(cx).backend_version.as_deref(),
                        Some("0.2.4")
                    );
                });
            });
        });
    }

    #[test]
    fn missing_metadata_keeps_confirmed_values_and_the_catalog_offers_themes_by_name() {
        let mut cx = TestAppContext::single();
        cx.update(gpui_kit::init);
        let (view, window) = cx.add_window_view(|window, cx| {
            SettingsView::new(
                Rc::new(ThemeCatalog::load(None)),
                vec!["Test Mono".into()],
                gpui_kit::WeakEntity::new_invalid(),
                window,
                cx,
            )
        });
        let owner = Uuid::new_v4();
        window.update(|window, cx| {
            view.update(cx, |view, cx| view.set_owner(owner, window, cx));
        });
        show(
            &view,
            window,
            settings_snapshot(owner, 1, Availability::MissingMetadata),
        );
        window.update(|_, cx| {
            let state = view.read(cx);
            assert_eq!(
                state.snapshot.as_ref().unwrap().value(SettingsField::Theme),
                Some(SettingsValue::Text("splitty-glass".into()))
            );
            // settings, Older server without metadata: the fields every
            // server knows stay editable within the fallback limits; the
            // ones it may not know are not.
            for field in SettingsField::ALL {
                if field.domain() == SettingsDomain::Appearance {
                    assert_eq!(state.enabled(field), !field.needs_metadata(), "{field:?}");
                }
            }
            let sizes: Vec<_> = state.choices[&SettingsField::FontSize]
                .iter()
                .map(|(_, value)| value.clone())
                .collect();
            assert_eq!(sizes.first(), Some(&SettingsValue::Number(0.0)));
            assert_eq!(sizes.get(1), Some(&SettingsValue::Number(8.0)));
            assert_eq!(sizes.last(), Some(&SettingsValue::Number(24.0)));
            // display-zoom, Zoom Settings: the zoom choices are the levels,
            // also without metadata.
            let levels = |state: &SettingsView| -> Vec<SettingsValue> {
                state.choices[&SettingsField::Zoom]
                    .iter()
                    .map(|(_, value)| value.clone())
                    .collect()
            };
            let listed: Vec<_> = splitty_client_core::zoom::ZoomSteps::default()
                .levels()
                .iter()
                .copied()
                .map(SettingsValue::Number)
                .collect();
            assert_eq!(levels(state), listed);
            assert!(state
                .status(SettingsField::Theme)
                .unwrap()
                .contains("Metadata unavailable"));
            let selected = state.selects[&SettingsField::Theme].read(cx);
            assert_eq!(
                selected.selected_value().map(String::as_str),
                Some("Splitty Glass")
            );
        });
        show(
            &view,
            window,
            settings_snapshot(owner, 2, Availability::Full),
        );
        window.update(|_, cx| {
            let state = view.read(cx);
            assert!(state.enabled(SettingsField::Theme));
            assert!(state.enabled(SettingsField::TerminalTheme));
            assert!(state.enabled(SettingsField::Zoom));
            // The server's metadata lists the same levels; the editor offers
            // them, not a grid of its own.
            let zoom: Vec<_> = state.choices[&SettingsField::Zoom]
                .iter()
                .map(|(label, _)| label.as_str())
                .collect();
            assert_eq!(zoom.len(), 13);
            assert_eq!(&zoom[..3], ["50%", "67%", "75%"]);
            assert!(state.enabled(SettingsField::DrawerPinned));
            assert_eq!(
                state.reconnect_hosts(),
                Vec::<String>::new(),
                "no host is reconnected at start unless chosen"
            );
            assert_eq!(state.status(SettingsField::Theme), None);
            let choice = |field: SettingsField, label: &str| {
                state.choices[&field]
                    .iter()
                    .find(|(candidate, _)| candidate == label)
                    .map(|(_, value)| value.clone())
            };
            let text = |id: &str| Some(SettingsValue::Text(id.into()));
            // Themes are offered by name and stored by identifier.
            assert_eq!(
                choice(SettingsField::Theme, "Catppuccin Mocha"),
                text("catppuccin-mocha")
            );
            assert_eq!(
                choice(SettingsField::Theme, "Splitty Glass Light"),
                text("splitty-glass-light")
            );
            // A field for one mode offers that mode's entries.
            assert_eq!(
                choice(SettingsField::ThemeLight, "Splitty Glass Light"),
                text("splitty-glass-light")
            );
            assert_eq!(choice(SettingsField::ThemeLight, "Catppuccin Mocha"), None);
            assert_eq!(
                choice(SettingsField::TerminalThemeDark, "Catppuccin Mocha"),
                text("catppuccin-mocha")
            );
            assert_eq!(
                choice(SettingsField::TerminalThemeDark, "Catppuccin Latte"),
                None
            );
            // Terminal fields start with `default`.
            assert_eq!(
                state.choices[&SettingsField::TerminalTheme][0],
                (
                    "By interface mode".into(),
                    SettingsValue::Text("default".into())
                )
            );
            assert_eq!(
                state.choices[&SettingsField::TerminalThemeLight][0],
                (
                    "Follow interface theme".into(),
                    SettingsValue::Text("default".into())
                )
            );
            let labels: std::collections::HashSet<_> = state.choices[&SettingsField::TerminalTheme]
                .iter()
                .map(|(label, _)| label)
                .collect();
            assert_eq!(
                labels.len(),
                state.choices[&SettingsField::TerminalTheme].len()
            );
        });
    }

    /// settings, Experimental Native Settings Editor, Supported controls and
    /// reset: the terminal font rows offer the default and the installed
    /// families, the server's sizes, and reset to its defaults; settings,
    /// Native Terminal Font Choice, Older local service: without metadata
    /// they are not edited.
    #[test]
    fn the_terminal_page_offers_the_installed_fonts_and_the_servers_sizes() {
        use splitty_client_core::appearance::test_support::settings_snapshot_with_terminal;
        let mut cx = TestAppContext::single();
        cx.update(gpui_kit::init);
        let (view, window) = cx.add_window_view(|window, cx| {
            SettingsView::new(
                Rc::new(ThemeCatalog::load(None)),
                vec!["Test Mono".into(), "Other Sans".into()],
                gpui_kit::WeakEntity::new_invalid(),
                window,
                cx,
            )
        });
        let owner = Uuid::new_v4();
        window.update(|window, cx| {
            view.update(cx, |view, cx| {
                view.set_owner(owner, window, cx);
                view.section = super::Section::Terminal;
            });
        });
        let family = SettingsField::TerminalFontFamily;
        let size = SettingsField::TerminalFontSize;
        show(
            &view,
            window,
            settings_snapshot(owner, 1, Availability::MissingMetadata),
        );
        window.update(|_, cx| {
            let state = view.read(cx);
            assert!(!state.enabled(family) && !state.enabled(size));
            assert_eq!(state.value(size), Some(SettingsValue::Number(14.)));
        });
        show(
            &view,
            window,
            settings_snapshot_with_terminal(
                owner,
                2,
                serde_json::json!({"fontFamily": "Test Mono", "fontSize": 16}),
                serde_json::json!({}),
            ),
        );
        assert!(window
            .debug_bounds("settings-control-terminal.fontFamily")
            .is_some());
        assert!(window
            .debug_bounds("settings-control-terminal.fontSize")
            .is_some());
        window.update(|_, cx| {
            let state = view.read(cx);
            assert!(state.enabled(family) && state.enabled(size));
            assert_eq!(
                state.choices[&family],
                vec![
                    ("Default".to_owned(), SettingsValue::Text(String::new())),
                    (
                        "Other Sans".to_owned(),
                        SettingsValue::Text("Other Sans".into())
                    ),
                    (
                        "Test Mono".to_owned(),
                        SettingsValue::Text("Test Mono".into())
                    ),
                ]
            );
            let sizes = &state.choices[&size];
            assert_eq!(sizes.len(), 25);
            assert_eq!(sizes[0], ("8 px".to_owned(), SettingsValue::Number(8.)));
            assert_eq!(sizes[24], ("32 px".to_owned(), SettingsValue::Number(32.)));
            assert_eq!(
                state.default_value(family),
                Some(SettingsValue::Text(String::new()))
            );
            assert_eq!(state.default_value(size), Some(SettingsValue::Number(14.)));
            assert_eq!(
                state.selects[&family]
                    .read(cx)
                    .selected_value()
                    .map(String::as_str),
                Some("Test Mono")
            );
            assert_eq!(
                state.selects[&size]
                    .read(cx)
                    .selected_value()
                    .map(String::as_str),
                Some("16 px")
            );
        });
        // A choice and a reset send the edit of their field.
        let edits = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let recorded = edits.clone();
        let _recorder = window.update(|_, cx| {
            cx.subscribe(&view, move |_, event: &super::SettingsEvent, _| {
                if let super::SettingsEvent::Update { edit, .. } = event {
                    recorded
                        .borrow_mut()
                        .push((edit.field(), edit.value().clone()));
                }
            })
        });
        window.update(|_, cx| {
            view.update(cx, |view, cx| {
                view.request(size, SettingsValue::Number(20.), cx);
                view.reset_captured(Some(owner), family, SettingsValue::Text(String::new()), cx);
            });
        });
        assert_eq!(
            *edits.borrow(),
            vec![
                (size, SettingsValue::Number(20.)),
                (family, SettingsValue::Text(String::new())),
            ]
        );
    }

    #[test]
    fn rejected_and_uncertain_results_keep_confirmed_value_and_ignore_stale_identity() {
        let mut cx = TestAppContext::single();
        cx.update(gpui_kit::init);
        let (view, window) = cx.add_window_view(|window, cx| {
            SettingsView::new(
                Rc::new(ThemeCatalog::load(None)),
                Vec::new(),
                gpui_kit::WeakEntity::new_invalid(),
                window,
                cx,
            )
        });
        let owner = Uuid::new_v4();
        window.update(|window, cx| {
            view.update(cx, |view, cx| view.set_owner(owner, window, cx));
        });
        show(
            &view,
            window,
            settings_snapshot(owner, 1, Availability::Full),
        );
        let field = SettingsField::ThemeMode;
        let value = SettingsValue::Text("auto".into());
        let request = window.update(|_, cx| {
            view.update(cx, |view, cx| view.request(field, value.clone(), cx));
            match view.read(cx).writes.get(&field).unwrap() {
                WriteState::Pending { request_id, .. } => *request_id,
                _ => panic!("expected pending write"),
            }
        });
        let result = |connection, request_id, outcome| {
            SettingsWriteResult::ui_test_fixture(connection, request_id, field, 2, outcome)
        };
        window.update(|window, cx| {
            view.update(cx, |view, cx| {
                view.apply_write_result(
                    &result(
                        owner,
                        Uuid::new_v4(),
                        SettingsWriteOutcome::Rejected {
                            reason: "old request".into(),
                        },
                    ),
                    window,
                    cx,
                )
            });
            view.update(cx, |view, cx| {
                view.apply_write_result(
                    &result(
                        Uuid::new_v4(),
                        request,
                        SettingsWriteOutcome::Rejected {
                            reason: "old owner".into(),
                        },
                    ),
                    window,
                    cx,
                )
            });
            assert!(matches!(
                view.read(cx).writes.get(&field),
                Some(WriteState::Pending { .. })
            ));
            view.update(cx, |view, cx| {
                view.apply_write_result(
                    &result(
                        owner,
                        request,
                        SettingsWriteOutcome::Rejected {
                            reason: "Service rejected value".into(),
                        },
                    ),
                    window,
                    cx,
                )
            });
            window.draw(cx).clear(cx);
            let state = view.read(cx);
            assert!(state.enabled(field));
            assert!(state
                .status(field)
                .unwrap()
                .contains("Service rejected value"));
            assert_eq!(
                state.snapshot.as_ref().unwrap().value(field),
                Some(SettingsValue::Text("fixed".into()))
            );
        });
        let uncertain_request = window.update(|_, cx| {
            view.update(cx, |view, cx| view.request(field, value, cx));
            match view.read(cx).writes.get(&field).unwrap() {
                WriteState::Pending { request_id, .. } => *request_id,
                _ => panic!("expected second pending write"),
            }
        });
        window.update(|window, cx| {
            view.update(cx, |view, cx| {
                view.apply_write_result(
                    &result(
                        owner,
                        uncertain_request,
                        SettingsWriteOutcome::Uncertain {
                            reason: "Reply lost".into(),
                        },
                    ),
                    window,
                    cx,
                )
            });
            window.draw(cx).clear(cx);
            let state = view.read(cx);
            assert!(!state.enabled(field));
            assert!(state.status(field).unwrap().contains("Reply lost"));
            assert_eq!(
                state.snapshot.as_ref().unwrap().value(field),
                Some(SettingsValue::Text("fixed".into()))
            );
        });
        let wrong = SettingsReconciled::ui_test_fixture(
            owner,
            2,
            SettingsDomain::Appearance,
            vec![(field, request)],
        );
        window.update(|_, cx| view.update(cx, |view, cx| view.apply_reconciled(&wrong, cx)));
        window.update(|_, cx| assert!(!view.read(cx).enabled(field)));
        let correct = SettingsReconciled::ui_test_fixture(
            owner,
            2,
            SettingsDomain::Appearance,
            vec![(field, uncertain_request)],
        );
        window.update(|_, cx| view.update(cx, |view, cx| view.apply_reconciled(&correct, cx)));
        // The settings themselves come after that.
        window.update(|_, cx| assert!(!view.read(cx).enabled(field)));
        show(
            &view,
            window,
            settings_snapshot(owner, 2, Availability::Full),
        );
        window.update(|_, cx| {
            assert!(view.read(cx).enabled(field));
            assert!(view.read(cx).status(field).unwrap().contains("Reply lost"));
        });
    }

    /// Whoever says what they want knows the names on this page.
    #[test]
    fn a_setting_is_changed_by_the_name_of_its_value() {
        let mut cx = TestAppContext::single();
        cx.update(gpui_kit::init);
        let (view, window) = cx.add_window_view(|window, cx| {
            SettingsView::new(
                Rc::new(ThemeCatalog::load(None)),
                Vec::new(),
                gpui_kit::WeakEntity::new_invalid(),
                window,
                cx,
            )
        });
        let owner = Uuid::new_v4();
        let set = |window: &mut gpui_kit::VisualTestContext, field, wanted: &str| {
            window.update(|_, cx| view.update(cx, |view, cx| view.set_by_name(field, wanted, cx)))
        };
        let early = set(window, SettingsField::ThemeMode, "Fixed");
        assert_eq!(early, Err("It cannot be changed now".into()));
        window.update(|window, cx| {
            view.update(cx, |view, cx| view.set_owner(owner, window, cx));
        });
        show(
            &view,
            window,
            settings_snapshot(owner, 1, Availability::Full),
        );
        let error = set(window, SettingsField::WindowBackdrop, "glass").unwrap_err();
        assert!(error.contains("Opaque, "), "{error}");
        for (field, wanted, value) in [
            (
                SettingsField::WindowBackdrop,
                "OPAQUE",
                SettingsValue::Text("opaque".into()),
            ),
            (
                SettingsField::BackgroundOpacity,
                "50 %",
                SettingsValue::Number(50.),
            ),
        ] {
            assert_eq!(set(window, field, wanted), Ok(()));
            window.update(|_, cx| {
                let write = view.read(cx).writes.get(&field);
                assert!(
                    matches!(write, Some(WriteState::Pending { value: now, .. }) if *now == value),
                    "{field:?}"
                );
            });
        }
    }

    #[test]
    fn backdrop_settings_hide_image_controls_until_image_backdrop_is_selected() {
        use splitty_client_core::appearance::test_support::settings_snapshot_with_terminal;
        let mut cx = TestAppContext::single();
        cx.update(gpui_kit::init);
        let (view, window) = cx.add_window_view(|window, cx| {
            SettingsView::new(
                Rc::new(ThemeCatalog::load(None)),
                Vec::new(),
                gpui_kit::WeakEntity::new_invalid(),
                window,
                cx,
            )
        });
        let owner = Uuid::new_v4();
        window.update(|window, cx| {
            view.update(cx, |view, cx| view.set_owner(owner, window, cx));
        });
        show(
            &view,
            window,
            settings_snapshot(owner, 1, Availability::Full),
        );
        assert!(window
            .debug_bounds("settings-control-appearance.windowBackdrop")
            .is_some());
        assert!(window
            .debug_bounds("settings-control-appearance.backgroundOpacity")
            .is_some());
        assert!(window
            .debug_bounds("settings-control-appearance.backgroundImage")
            .is_none());
        assert!(window
            .debug_bounds("settings-control-appearance.backgroundBlur")
            .is_none());
        window.update(|_, cx| {
            let state = view.read(cx);
            assert!(state.enabled(SettingsField::WindowBackdrop));
            assert!(state.enabled(SettingsField::BackgroundOpacity));
            assert!(state.enabled(SettingsField::BackgroundImage));
            assert!(state.enabled(SettingsField::BackgroundBlur));
            let opacities: Vec<&str> = state.choices[&SettingsField::BackgroundOpacity]
                .iter()
                .map(|(label, _)| label.as_str())
                .collect();
            assert_eq!(opacities[0], "Theme default");
            assert_eq!(opacities[1], "100% (Opaque)");
            assert_eq!(opacities.last().copied(), Some("50%"));
        });

        // Selecting Image reveals the file picker and blur selector immediately.
        window.update(|window, cx| {
            view.update(cx, |view, cx| {
                view.request(
                    SettingsField::WindowBackdrop,
                    SettingsValue::Text("image".into()),
                    cx,
                );
            });
            window.draw(cx).clear(cx);
        });
        assert!(window
            .debug_bounds("settings-control-appearance.backgroundImage")
            .is_some());
        assert!(window
            .debug_bounds("settings-choose-background-image")
            .is_some());
        assert!(window
            .debug_bounds("settings-control-appearance.backgroundBlur")
            .is_some());
        window.update(|_, cx| {
            assert_eq!(
                view.read(cx)
                    .status(SettingsField::BackgroundImage)
                    .as_deref(),
                Some("Choose a PNG, JPEG or WebP file")
            );
        });

        // Loading an image snapshot keeps the image row visible and displays its file name.
        show(
            &view,
            window,
            settings_snapshot_with_terminal(
                owner,
                2,
                serde_json::json!({}),
                serde_json::json!({
                    "windowBackdrop": "image",
                    "backgroundImage": "/tmp/custom-wallpaper.webp",
                    "backgroundBlur": "high"
                }),
            ),
        );
        window.update(|_, cx| {
            let state = view.read(cx);
            assert_eq!(state.status(SettingsField::BackgroundImage), None);
            assert_eq!(
                super::display_value(
                    SettingsField::BackgroundImage,
                    &SettingsValue::Text("/tmp/custom-wallpaper.webp".into())
                ),
                "custom-wallpaper.webp"
            );
        });
        window.update(|_, cx| {
            view.update(cx, |view, cx| {
                view.set_backdrop_image_error(
                    Some("Background image file could not be opened.".into()),
                    cx,
                );
            });
            assert_eq!(
                view.read(cx)
                    .status(SettingsField::BackgroundImage)
                    .as_deref(),
                Some("Background image file could not be opened.")
            );
        });
    }
}

#[cfg(all(test, feature = "ui-test-support"))]
mod appearance_choice_tests;
#[cfg(all(test, feature = "ui-test-support"))]
mod keyboard_tests;
#[cfg(all(test, feature = "ui-test-support"))]
mod notification_tests;
