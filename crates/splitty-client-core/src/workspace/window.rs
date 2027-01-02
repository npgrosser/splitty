//! The window owns source membership, global selection and aggregate admission.
//! Source collections retain their canonical Screens; there is no window mux tree.
use super::*;
use splitty_remote::ssh::{desktop_of, machine_of, SshTarget, OWN_MACHINE};
use splitty_transport::{
    budget::{Budget, ConnectionBudget},
    wire::Purpose,
};

mod devices;
mod diagnostic;
mod host;
mod host_update;
mod views;
pub use host::{CatalogState, HostActionTarget, HostDiagnostic, HostPresentation, Silence};
pub(crate) use host_update::daemon_version_from_ready;
pub use host_update::{HostUpdateOffer, HostUpdatePlan, HostUpdateState};
pub use views::WindowId;

pub const MAX_REMOTE_SOURCES: usize = 8;
pub const MAX_PENDING_REMOTE_OPENS: usize = 4;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SourceStatus {
    Connecting,
    Reconnecting,
    Ready,
    Offline,
    Closing,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OpenedScreenState {
    Loading,
    Ready,
    Missing,
    /// Its host's connection is being opened again; the picture is the last one.
    Reconnecting,
    Offline,
}

/// A reference in grouped window order; its identity is never its list position.
pub struct OpenedScreen<'a> {
    key: ScreenKey,
    name: Option<&'a str>,
    state: OpenedScreenState,
}
impl OpenedScreen<'_> {
    pub fn key(&self) -> &ScreenKey {
        &self.key
    }
    pub fn name(&self) -> Option<&str> {
        self.name
    }
    pub fn state(&self) -> OpenedScreenState {
        self.state
    }
}

/// One source's exact retained route, including hidden, attaching and offline
/// terminals. is_ready is execution readiness, not permission to retain a view.
pub struct WindowRoute {
    screen: ScreenKey,
    terminal: TerminalToken,
    generation: u64,
    ready: bool,
}
impl WindowRoute {
    pub fn screen(&self) -> &ScreenKey {
        &self.screen
    }
    pub fn terminal(&self) -> &TerminalToken {
        &self.terminal
    }
    pub fn generation(&self) -> u64 {
        self.generation
    }
    pub fn is_ready(&self) -> bool {
        self.ready
    }
}

#[derive(Clone)]
struct RemoteSource {
    id: SourceId,
    presentation: HostPresentation,
    workspace: Option<SourceWorkspace>,
    /// What the windows show of a host whose connection was lost, until the new
    /// one shows its Screens again. Only `workspace` counts for a command.
    last: Option<Box<SourceWorkspace>>,
    opening: bool,
    open_order: Option<u64>,
}

/// The actual local collection plus explicitly admitted host sources. Setup may
/// reserve a source before it has a Client; it never invents a connection UUID.
#[derive(Clone)]
pub struct WindowWorkspace {
    local: SourceWorkspace,
    remotes: Vec<RemoteSource>,
    selected: Option<ScreenKey>,
    compact: bool,
    host_order: Vec<String>,
    next_open_order: u64,
    backend_version: Option<Arc<splitty_transport::budget::Charged<String>>>,
    backend_version_failed: bool,
    service_silent: bool,
    /// Who uses the Screens of this app from elsewhere.
    devices: Arc<devices::Devices>,
    /// Why the service of this computer has ended, once it has.
    service_end: Option<Arc<str>>,
    /// The hosts that are for the next application to open then.
    hosts_left: Option<Arc<[String]>>,
    staged: Arc<Budget>,
    /// The windows of the client; `selected` is that of the one in view.
    windows: views::Windows,
}
impl WindowWorkspace {
    pub fn new(connection: Uuid) -> Self {
        let local = SourceWorkspace::new(connection);
        Self {
            selected: None,
            compact: false,
            staged: local.staged.clone(),
            local,
            remotes: Vec::new(),
            host_order: Vec::new(),
            next_open_order: 0,
            backend_version: None,
            backend_version_failed: false,
            service_silent: false,
            devices: Arc::default(),
            service_end: None,
            hosts_left: None,
            windows: views::Windows::default(),
        }
    }
    pub fn accepts_host_update_plan(&self, plan: &HostUpdatePlan) -> bool {
        plan.owner() == self.lifecycle_token()
            && self.host(plan.target().source_id()).is_some_and(|host| {
                host.is_update_available()
                    && host.update_offer().is_some_and(|offer| {
                        plan.matches(host.action_target(), offer, self.backend_version())
                    })
            })
    }
    /// A compact window shows the focused pane of its Screen alone, whatever
    /// the layout. Going to another pane then changes nothing at the service:
    /// no other window sees another tab in front. For a client with a single
    /// window.
    pub fn set_compact(&mut self, compact: bool) {
        self.compact = compact;
        self.local.set_compact(compact);
        for source in &mut self.remotes {
            if let Some(workspace) = &mut source.workspace {
                workspace.set_compact(compact);
            }
        }
    }
    pub fn is_compact(&self) -> bool {
        self.compact
    }
    pub fn backend_version(&self) -> Option<&str> {
        self.backend_version.as_deref().map(|value| value.as_str())
    }
    /// The running private service, only when it predates the app. A version
    /// comparison is informational and never grants a capability.
    pub fn older_backend(&self, app: &str) -> Option<&str> {
        self.backend_version().filter(|version| {
            self.service_end().is_none() && splitty_remote::tunnel::older(version, app)
        })
    }
    pub fn backend_version_failed(&self) -> bool {
        self.backend_version_failed
    }
    pub(crate) fn set_backend_version(
        &mut self,
        owner: Uuid,
        result: io::Result<Arc<splitty_transport::budget::Charged<String>>>,
    ) -> bool {
        if owner != self.lifecycle_token().connection_id() {
            return false;
        }
        match result {
            Ok(value) => {
                self.backend_version = Some(value);
                self.backend_version_failed = false;
            }
            Err(_) => {
                self.backend_version = None;
                self.backend_version_failed = true;
            }
        }
        true
    }
    pub fn local_source(&self) -> &SourceWorkspace {
        &self.local
    }
    /// Who does not answer where Screens of this source are shown.
    pub fn silence(&self, id: SourceId) -> Option<Silence> {
        if self.service_silent {
            return Some(Silence::Service);
        }
        let host = self.host(id)?;
        (host.silent && host.status == SourceStatus::Ready).then_some(Silence::Host)
    }
    pub(crate) fn set_service_silent(&mut self, silent: bool) -> bool {
        std::mem::replace(&mut self.service_silent, silent) != silent
    }
    /// Why the service of this computer has ended. None while it runs.
    pub fn service_end(&self) -> Option<&Arc<str>> {
        self.service_end.as_ref()
    }
    /// The service of this computer has ended. The connections to the hosts
    /// lead through it, so nothing is reached any more. What the windows show
    /// stays, and the user can go through it.
    ///
    /// `lost` are the hosts that had not come back from an earlier end.
    pub(crate) fn end_service(&mut self, reason: &str, mut lost: Vec<String>) {
        lost.extend(self.open_hosts().map(str::to_owned));
        self.hosts_left = Some(lost.into());
        self.service_end = Some(reason.into());
        self.service_silent = false;
        self.devices = Arc::default();
        for source in &mut self.remotes {
            source.opening = false;
            source.presentation.status = SourceStatus::Offline;
            source.presentation.retry_available = false;
            source.presentation.progress = None;
        }
        let hosts = self.remotes.iter_mut();
        let hosts = hosts.flat_map(|h| h.workspace.iter_mut().chain(h.last.as_deref_mut()));
        for workspace in std::iter::once(&mut self.local).chain(hosts) {
            workspace.ready = false;
            workspace.remote_creation_lost();
            workspace.clear_port_observation();
            workspace.clear_program_status();
        }
    }
    pub(crate) fn validate_remote_creation_owner(
        &self,
        target: &HostActionTarget,
        source: SourceToken,
    ) -> io::Result<()> {
        self.check_owner(target.local_owner())?;
        if self
            .host(target.source_id())
            .is_none_or(|host| host.action_target() != target)
            || source.source_id() != target.source_id()
            || self.execution_token(target.source_id()) != Some(source)
        {
            return Err(invalid(
                "Screen creation belongs to an unavailable host connection",
            ));
        }
        Ok(())
    }
    /// Validate a ready host, including one without any opened Screens.
    pub fn validate_remote_screen_creation(
        &self,
        target: &HostActionTarget,
        source: SourceToken,
    ) -> io::Result<()> {
        // What is begun from afar belongs to the daemon there, which outlasts
        // the app that is open beside it.
        if target.is_desktop() {
            return Err(invalid("A new Screen belongs to the host itself"));
        }
        self.validate_remote_creation_owner(target, source)?;
        if self
            .host(target.source_id())
            .is_none_or(|host| host.catalog_state() != CatalogState::Ready)
        {
            return Err(invalid("Host catalog is not ready for Screen creation"));
        }
        let model = self
            .source(target.source_id())
            .ok_or_else(|| invalid("Remote source is gone"))?;
        model.remote_creation_available()?;
        let screens: usize = std::iter::once(&self.local)
            .chain(
                self.remotes
                    .iter()
                    .filter_map(|entry| entry.workspace.as_ref()),
            )
            .map(SourceWorkspace::screen_count)
            .sum();
        let panes: usize = std::iter::once(&self.local)
            .chain(
                self.remotes
                    .iter()
                    .filter_map(|entry| entry.workspace.as_ref()),
            )
            .map(SourceWorkspace::admission_count)
            .sum();
        if screens >= catalog::MAX_LOCAL_SCREENS || panes >= MAX_ATTACHMENTS {
            return Err(busy("Window Screen or pane capacity exhausted"));
        }
        Ok(())
    }
    /// Capture one deliberate action; availability checks alone do not allocate intent.
    pub fn prepare_remote_screen_creation(
        &self,
        target: &HostActionTarget,
        source: SourceToken,
    ) -> io::Result<RemoteScreenCreateRequest> {
        self.validate_remote_screen_creation(target, source)?;
        Ok(RemoteScreenCreateRequest::new(target.clone(), source))
    }
    /// Consume revocable navigation only at the final selection boundary, with no await.
    pub(crate) fn follow_remote_creation(
        &mut self,
        request: &RemoteScreenCreateRequest,
    ) -> io::Result<bool> {
        if self.check_owner(request.target().local_owner()).is_err()
            || self.execution_token(request.target().source_id()) != Some(request.source())
            || self
                .host(request.target().source_id())
                .is_none_or(|host| host.action_target() != request.target())
        {
            return Ok(false);
        }
        let Some(key) = self
            .source(request.target().source_id())
            .and_then(|source| source.consume_remote_creation_follow(request))
        else {
            return Ok(false);
        };
        self.select(self.lifecycle_token(), &key)?;
        Ok(true)
    }
    pub(crate) fn cancel_remote_creation_follow(&self) {
        for source in std::iter::once(&self.local).chain(
            self.remotes
                .iter()
                .filter_map(|entry| entry.workspace.as_ref()),
        ) {
            source.cancel_remote_creation_follow();
        }
    }
    /// Whether the machine of a source can do what `capability` names. An
    /// operation of its own reaches a host only where the local service, which
    /// passes it on, knows it as well.
    pub fn offers(&self, id: SourceId, capability: &str) -> bool {
        self.source(id).is_some_and(|source| {
            source.has_announced(capability) && self.passes_on(id, capability)
        })
    }

    /// Whether files of a source can be saved from here.
    pub fn saves_files(&self, id: SourceId) -> bool {
        let source = self.source(id);
        source.is_some_and(SourceWorkspace::writes_supported)
            && self.passes_on(id, splitty_core::protocol::capability::VIEWER_WRITE)
    }

    /// Whether the machine of a source compares from where a branch began, and
    /// answers questions about a checkout.
    pub fn compares_branches(&self, id: SourceId) -> bool {
        self.offers(id, splitty_core::protocol::capability::BRANCH_CHANGES)
    }

    /// Whether what `capability` brings gets through to the machine of a source.
    pub(crate) fn passes_on(&self, id: SourceId, capability: &str) -> bool {
        let local = self.local_source();
        id == local.source_token().source_id()
            || !splitty_core::protocol::capability::OPERATIONS.contains(&capability)
            || local.has_announced(capability)
    }

    pub fn source(&self, id: SourceId) -> Option<&SourceWorkspace> {
        if id == self.local.source_id() {
            Some(&self.local)
        } else {
            self.remotes
                .iter()
                .find(|source| source.id == id)?
                .workspace
                .as_ref()
        }
    }
    pub fn source_status(&self, id: SourceId) -> Option<SourceStatus> {
        if id == self.local.source_id() {
            Some(if self.local.ready {
                SourceStatus::Ready
            } else {
                SourceStatus::Offline
            })
        } else {
            self.remotes
                .iter()
                .find(|source| source.id == id)
                .map(|source| source.presentation.status)
        }
    }
    pub fn source_target(&self, id: SourceId) -> Option<&str> {
        self.remotes
            .iter()
            .find(|source| source.id == id)
            .map(|source| source.presentation.action.target.as_str())
    }
    /// Whether `localhost` in its Screens is this computer: its own service, or
    /// the daemon that runs beside it.
    pub fn is_on_this_computer(&self, id: SourceId) -> bool {
        id == self.local.source_id() || self.source_target(id) == Some(OWN_MACHINE)
    }
    /// The machine of a Screen, for which its forwards are kept. None for the
    /// Screens of this app.
    pub fn machine(&self, id: SourceId) -> Option<&str> {
        self.source_target(id).map(machine_of)
    }
    /// How SSH reaches the machine of a Screen, if it is another one.
    pub fn ssh_target(&self, id: SourceId) -> Option<&str> {
        self.machine(id).filter(|machine| *machine != OWN_MACHINE)
    }
    pub fn hosts(&self) -> impl Iterator<Item = &HostPresentation> {
        self.remotes.iter().map(|source| &source.presentation)
    }
    /// The hosts that were open when the service of this computer ended, or
    /// had not come back from before that. None while it runs.
    pub fn hosts_left(&self) -> Option<&[String]> {
        self.hosts_left.as_deref()
    }
    /// The hosts that have Screens in a window. A desktop app that is open on a
    /// host is none: another start of this app does not come back to it.
    pub(crate) fn open_hosts(&self) -> impl Iterator<Item = &str> {
        let is_open = |id| {
            self.source(id)
                .is_some_and(|host| !host.screens().is_empty())
        };
        let actions = self.hosts().map(HostPresentation::action_target);
        actions
            .filter(move |action| !action.is_desktop() && is_open(action.source_id()))
            .map(HostActionTarget::target)
    }
    pub fn host(&self, id: SourceId) -> Option<&HostPresentation> {
        self.remotes
            .iter()
            .find(|source| source.id == id)
            .map(|source| &source.presentation)
    }
    pub(crate) fn host_mut(&mut self, action: &HostActionTarget) -> Option<&mut HostPresentation> {
        if action.local_owner() != self.lifecycle_token() {
            return None;
        }
        let entry = self
            .remotes
            .iter_mut()
            .find(|entry| entry.id == action.source_id())?;
        (entry.presentation.action_target() == action).then_some(&mut entry.presentation)
    }
    /// Resolve an exact directory target, including setup before a Client exists.
    pub fn source_for_target(&self, target: &str) -> Option<SourceId> {
        self.remotes
            .iter()
            .find(|source| source.presentation.action.target == target)
            .map(|source| source.id)
    }
    /// Window lifecycle/navigation authority stays local while a remote is shown.
    pub fn lifecycle_token(&self) -> SourceToken {
        self.local.source_token()
    }
    pub fn execution_token(&self, id: SourceId) -> Option<SourceToken> {
        (self.source_status(id) == Some(SourceStatus::Ready))
            .then(|| {
                self.source(id)
                    .filter(|source| source.is_ready())
                    .map(SourceWorkspace::source_token)
            })
            .flatten()
    }
    pub fn shown_key(&self) -> Option<ScreenKey> {
        self.selected.clone()
    }
    pub fn shown(&self) -> Option<&ScreenModel> {
        let key = self.selected.as_ref()?;
        self.source(key.source_id())?.screen(key.screen_id())
    }
    /// Every Screen the client has open, whichever window holds it.
    pub fn all_opened(&self) -> Vec<OpenedScreen<'_>> {
        let mut sources = vec![&self.local];
        let mut remote: Vec<_> = self.remotes.iter().enumerate().collect();
        // A desktop app that is open on a host comes right after that host,
        // and the one of them that was opened first has the place for both.
        remote.sort_by_key(|(position, entry)| {
            let machine = entry.presentation.action.machine();
            let here = self.remotes.iter();
            let here = here.filter(|other| other.presentation.action.machine() == machine);
            (
                self.host_order
                    .iter()
                    .position(|target| target == machine)
                    .unwrap_or(usize::MAX),
                here.filter_map(|other| other.open_order)
                    .min()
                    .unwrap_or(u64::MAX),
                entry.presentation.action.is_desktop(),
                entry.open_order.unwrap_or(u64::MAX),
                *position,
            )
        });
        let returning: Vec<SourceId> = self
            .remotes
            .iter()
            .filter(|source| {
                matches!(
                    source.presentation.status,
                    SourceStatus::Connecting | SourceStatus::Reconnecting
                )
            })
            .map(|source| source.id)
            .collect();
        let returning = &returning;
        sources.extend(
            remote
                .into_iter()
                .filter_map(|(_, source)| source.workspace.as_ref()),
        );
        sources
            .into_iter()
            .flat_map(|source| {
                source.screens().iter().map(move |info| {
                    let state = if !source.is_ready() {
                        if returning.contains(&source.source_token().source_id()) {
                            OpenedScreenState::Reconnecting
                        } else {
                            OpenedScreenState::Offline
                        }
                    } else if source.is_missing(info.id.as_str()) {
                        OpenedScreenState::Missing
                    } else if source
                        .screen(info.id.as_str())
                        .is_some_and(|screen| screen.snapshot().is_some())
                    {
                        OpenedScreenState::Ready
                    } else {
                        OpenedScreenState::Loading
                    };
                    OpenedScreen {
                        key: source.screen_key(info.id.as_str()),
                        name: info.name.as_deref(),
                        state,
                    }
                })
            })
            .collect()
    }
    pub fn routes(&self) -> Vec<WindowRoute> {
        std::iter::once(&self.local)
            .chain(
                self.remotes
                    .iter()
                    .filter_map(|entry| entry.workspace.as_ref()),
            )
            .flat_map(|source| {
                source.routes().into_iter().filter_map(|route| {
                    Some(WindowRoute {
                        screen: source.screen_key(source.screen_for(&route.pane_id)?),
                        terminal: source.terminal_token(&route.pane_id)?,
                        generation: source.route_generation(),
                        ready: self.execution_token(source.source_id()).is_some()
                            && source.session_ready(&route.session_id),
                    })
                })
            })
            .collect()
    }
    /// Current ready connection delivery, including replay before Attached.
    /// Hidden routes resolve by source and session, never by global selection.
    pub fn route_for_session(&self, owner: SourceToken, session: &str) -> Option<WindowRoute> {
        if self.execution_token(owner.source_id()) != Some(owner) {
            return None;
        }
        let source = self.source(owner.source_id())?;
        let pane = source.pane_for(session)?;
        Some(WindowRoute {
            screen: source.screen_key(source.screen_for(pane)?),
            terminal: source.terminal_token(pane)?,
            generation: source.route_generation(),
            ready: source.session_ready(session),
        })
    }
    /// Exact retained binding, including early replay and offline presentation.
    /// This does not authorize input or an event from an inactive connection.
    pub fn contains_terminal_binding(&self, route: &TerminalToken) -> bool {
        self.source(route.source_token().source_id())
            .is_some_and(|source| source.contains_terminal_binding(route))
    }
    /// The same terminal on a later connection of its host.
    pub fn successor(&self, route: &TerminalToken) -> Option<TerminalToken> {
        let source = self.source(route.source_token().source_id())?;
        let next = source.terminal_token(route.pane_id())?;
        (next != *route && next.session_id() == route.session_id()).then_some(next)
    }
    /// Validate a displayed retained terminal for local presentation intent. This
    /// deliberately grants no input, transport, or structural command authority.
    pub fn validate_terminal_focus(
        &self,
        screen: &ScreenKey,
        route: &TerminalToken,
    ) -> io::Result<()> {
        let source = self
            .pictured(screen.source_id())
            .ok_or_else(|| invalid("Terminal source is gone"))?;
        if self
            .source_status(screen.source_id())
            .is_none_or(|status| status == SourceStatus::Closing)
            || self.shown_key().as_ref() != Some(screen)
            || source.source_token() != route.source_token()
            || !source.contains_terminal_binding(route)
            || source.screen_for(route.pane_id()) != Some(screen.screen_id())
            || !source
                .displayed_panes()
                .iter()
                .any(|pane| pane == route.pane_id())
        {
            return Err(invalid(
                "Terminal no longer belongs to the displayed source and Screen",
            ));
        }
        Ok(())
    }
    /// Pure window presentation state, including retained offline terminals.
    pub fn focus_terminal(
        &mut self,
        screen: &ScreenKey,
        route: &TerminalToken,
    ) -> io::Result<bool> {
        self.validate_terminal_focus(screen, route)?;
        Ok(self
            .pictured_mut(screen.source_id())
            .expect("validated source")
            .focus_pane(route.pane_id()))
    }
    /// Another tab of the shown Screen while its host is away. That is this
    /// window's own choice, which goes along to the next connection. None for a
    /// host that is there and learns of the choice.
    pub(crate) fn select_tab_while_away(
        &mut self,
        owner: SourceToken,
        screen: &ScreenKey,
        pane: &str,
    ) -> Option<bool> {
        let id = owner.source_id();
        let shows = self.pictured(id).is_some_and(|s| s.source_token() == owner);
        if !shows || self.execution_token(id) == Some(owner) {
            return None;
        }
        if self.shown_key().as_ref() != Some(screen) {
            return Some(false);
        }
        self.pictured_mut(id).map(|source| source.select_tab(pane))
    }
    /// What the windows show of a source.
    fn pictured(&self, id: SourceId) -> Option<&SourceWorkspace> {
        let remote = self.remotes.iter().find(|source| source.id == id);
        let last = remote.and_then(|source| source.last.as_deref());
        last.or_else(|| self.source(id))
    }
    fn pictured_mut(&mut self, id: SourceId) -> Option<&mut SourceWorkspace> {
        let keeps = |source: &RemoteSource| source.id == id && source.last.is_some();
        let Some(at) = self.remotes.iter().position(keeps) else {
            return self.source_mut_raw(id);
        };
        let source = &mut self.remotes[at];
        let last = source.last.as_deref_mut()?;
        if let Some(workspace) = &source.workspace {
            last.follow_references(workspace);
        }
        Some(last)
    }
    /// Execution additionally requires a ready source and completed attachment.
    pub fn accepts_terminal(&self, route: &TerminalToken) -> bool {
        self.execution_token(route.source_token().source_id()) == Some(route.source_token())
            && self
                .source(route.source_token().source_id())
                .is_some_and(|source| {
                    source.accepts_terminal(route) && source.session_ready(route.session_id())
                })
    }
    fn check_owner(&self, owner: SourceToken) -> io::Result<()> {
        if owner != self.lifecycle_token() || !self.local.is_ready() {
            return Err(invalid("window owner changed"));
        }
        Ok(())
    }
    pub fn set_host_order(&mut self, owner: SourceToken, order: &[String]) -> io::Result<()> {
        self.check_owner(owner)?;
        if order.len() > 256 {
            return Err(invalid("host order exceeds limit"));
        }
        for target in order {
            validate_target(target)?;
        }
        let mut seen = HashSet::new();
        self.host_order = order
            .iter()
            .filter(|target| seen.insert(target.as_str()))
            .cloned()
            .collect();
        Ok(())
    }
    /// Reserve before starting setup. The runtime additionally validates current
    /// known-directory membership and owns the attempt's cancellation context.
    pub fn admit_remote(&mut self, owner: SourceToken, target: &str) -> io::Result<SourceId> {
        self.check_owner(owner)?;
        validate_address(target)?;
        if let Some(source) = self
            .remotes
            .iter()
            .find(|source| source.presentation.action.target == target)
        {
            return if source.presentation.status == SourceStatus::Closing {
                Err(busy("host cleanup is pending"))
            } else {
                Ok(source.id)
            };
        }
        if self.remotes.len() >= MAX_REMOTE_SOURCES
            || self.remotes.iter().filter(|source| source.opening).count()
                >= MAX_PENDING_REMOTE_OPENS
        {
            return Err(busy("window host capacity exhausted"));
        }
        let id = SourceId::initial(Uuid::new_v4());
        self.remotes.push(RemoteSource {
            id,
            presentation: HostPresentation {
                action: HostActionTarget {
                    local_owner: owner,
                    target: target.to_owned(),
                    source: id,
                    attempt: 1,
                },
                status: SourceStatus::Connecting,
                progress: None,
                diagnostic: None,
                catalog: CatalogState::Unrequested,
                catalog_error: None,
                browsing: true,
                retry_available: false,
                update_offer: None,
                update_state: HostUpdateState::Idle,
                daemon_version: None,
                silent: false,
                desktops: None,
            },
            workspace: None,
            last: None,
            opening: true,
            open_order: None,
        });
        Ok(id)
    }
    /// Put the group of a host after all others that have a place, unless it
    /// has one. The user's own arrangement comes before that.
    pub(crate) fn take_place(&mut self, id: SourceId) {
        let mut remotes = self.remotes.iter_mut();
        if let Some(host) = remotes.find(|host| host.id == id && host.open_order.is_none()) {
            host.open_order = Some(self.next_open_order);
            self.next_open_order += 1;
        }
    }
    /// Whether a host is on its way in or out, which may leave room for another
    /// one.
    pub(crate) fn has_moving_host(&self) -> bool {
        let is_closing = |host: &HostPresentation| host.status == SourceStatus::Closing;
        let mut remotes = self.remotes.iter();
        remotes.any(|source| source.opening || is_closing(&source.presentation))
    }
    /// Bind only the Client that the fixed-target adapter actually negotiated.
    pub fn bind_remote(&mut self, id: SourceId, client: &Client) -> io::Result<()> {
        let target = self
            .source_target(id)
            .ok_or_else(|| invalid("host source is gone"))?;
        if !matches!(&client.ready().purpose, Purpose::Host { target: assigned } if assigned == target)
        {
            return Err(invalid("host transport assignment changed"));
        }
        self.bind_remote_parts(id, client.connection_id(), client.sender().context().budget)
    }
    pub(super) fn bind_remote_parts(
        &mut self,
        id: SourceId,
        connection: Uuid,
        budget: ConnectionBudget,
    ) -> io::Result<()> {
        let source = self
            .remotes
            .iter_mut()
            .find(|source| source.id == id)
            .ok_or_else(|| invalid("host source is gone"))?;
        if !matches!(
            source.presentation.status,
            SourceStatus::Connecting | SourceStatus::Reconnecting
        ) {
            return Err(invalid("host has no admitted opening"));
        }
        let mut workspace = match source.workspace.take() {
            Some(mut workspace) => {
                // One that never got as far has nothing newer to show.
                if source.last.is_none() && workspace.shows_a_screen() {
                    source.last = Some(Box::new(workspace.clone()));
                }
                workspace.reset_connection(connection);
                workspace.replace_catalog_budget(budget);
                workspace
            }
            None => SourceWorkspace::remote(
                id,
                connection,
                source.presentation.action.target.clone(),
                budget,
            ),
        };
        workspace.staged = self.staged.clone();
        workspace.set_compact(self.compact);
        workspace.ready = false;
        workspace.clear_port_observation();
        source.workspace = Some(workspace);
        Ok(())
    }
    /// Called after the runtime validates the remote readiness/welcome prelude.
    /// Transport negotiation alone never grants command authority.
    pub fn confirm_ready(&mut self, owner: SourceToken) -> io::Result<()> {
        let source = self
            .remotes
            .iter_mut()
            .find(|source| source.id == owner.source_id())
            .ok_or_else(|| invalid("host source is gone"))?;
        let workspace = source
            .workspace
            .as_mut()
            .ok_or_else(|| invalid("host transport is not bound"))?;
        if !matches!(
            source.presentation.status,
            SourceStatus::Connecting | SourceStatus::Reconnecting
        ) || workspace.source_token() != owner
        {
            return Err(invalid("host readiness is stale"));
        }
        workspace.ready = true;
        source.presentation.silent = false;
        source.presentation.desktops = None;
        source.presentation.status = SourceStatus::Ready;
        source.presentation.progress = None;
        source.presentation.diagnostic = None;
        source.presentation.catalog = CatalogState::Unrequested;
        source.presentation.catalog_error = None;
        source.presentation.retry_available = false;
        source.opening = false;
        Ok(())
    }
    /// Whether the windows still show what this host had before its connection
    /// was lost.
    pub(crate) fn shows_last(&self, id: SourceId) -> bool {
        let source = self.remotes.iter().find(|source| source.id == id);
        source.is_some_and(|source| source.last.is_some())
    }
    /// Every opened Screen of this host is there again. The windows show the new
    /// connection from now on. `written` are the panes that somebody writes in.
    pub(crate) fn show_current(&mut self, id: SourceId, written: &[PaneKey]) -> bool {
        let Some(source) = self.remotes.iter_mut().find(|source| source.id == id) else {
            return false;
        };
        let Some(last) = source.last.take() else {
            return false;
        };
        if let Some(workspace) = &mut source.workspace {
            workspace.follow_choices(&last);
            workspace.show_arrivals(written);
        }
        true
    }
    /// The model as windows show it. A host that is reached again keeps its
    /// last picture, which accepts no command, until the new one is complete.
    pub(crate) fn presented(&self) -> Self {
        let mut shown = self.clone();
        let has_service = self.service_end.is_none();
        for source in &mut shown.remotes {
            // Whether a lost host is opened again shows once its connection
            // is cleaned up. Until then it does not count as given up.
            let state = &mut source.presentation;
            let ends = state.status == SourceStatus::Offline && !state.retry_available;
            let ends = ends && has_service;
            let picture = source.workspace.as_ref().filter(|w| w.shows_a_screen());
            if ends && state.update_state == HostUpdateState::Idle && picture.is_some() {
                state.status = SourceStatus::Reconnecting;
            }
            let Some(mut last) = source.last.take() else {
                continue;
            };
            if let Some(workspace) = &source.workspace {
                last.follow_references(workspace);
            }
            source.workspace = Some(*last);
            // Where the Screens cannot be read, the host says why and offers
            // to read them again.
            let state = &mut source.presentation;
            if state.status == SourceStatus::Ready && state.catalog != CatalogState::Failed {
                state.status = SourceStatus::Reconnecting;
            }
        }
        shown
    }
    /// Release failed setup admission only after its retained future and owned
    /// cleanup have finished. A Closing entry remains reserved until finish_close.
    pub fn finish_attempt(&mut self, id: SourceId) -> io::Result<()> {
        let source = self.attempt_finished(id)?;
        source.presentation.retry_available = true;
        // Nobody tells any more what its programs do.
        let last = source.last.as_deref_mut();
        for workspace in source.workspace.iter_mut().chain(last) {
            workspace.clear_program_status();
        }
        Ok(())
    }
    fn attempt_finished(&mut self, id: SourceId) -> io::Result<&mut RemoteSource> {
        let source = self
            .remotes
            .iter_mut()
            .find(|source| source.id == id)
            .ok_or_else(|| invalid("host source is gone"))?;
        if source.presentation.status != SourceStatus::Offline {
            return Err(invalid("host setup has not failed"));
        }
        source.opening = false;
        Ok(source)
    }
    /// Revoke execution while retaining the last observed presentation.
    pub fn disconnect(&mut self, id: SourceId) -> io::Result<()> {
        let source = self
            .remotes
            .iter_mut()
            .find(|source| source.id == id)
            .ok_or_else(|| invalid("host source is gone"))?;
        if source.presentation.status == SourceStatus::Closing {
            return Err(invalid("host cleanup has already started"));
        }
        source.presentation.status = SourceStatus::Offline;
        source.presentation.retry_available = false;
        if let Some(workspace) = &mut source.workspace {
            workspace.ready = false;
            workspace.remote_creation_lost();
            workspace.clear_port_observation();
        }
        Ok(())
    }
    /// Cleanup must have settled before the runtime admits a replacement open.
    pub fn retry(&mut self, id: SourceId) -> io::Result<()> {
        self.begin_attempt(id, false)
    }
    /// A recovery wait owns demand, but no preparation slot. Only the runtime
    /// calls this after observing cleanup of the preceding attempt.
    pub(crate) fn wait_recovery(&mut self, id: SourceId) -> io::Result<()> {
        let source = self.attempt_finished(id)?;
        source.presentation.status = SourceStatus::Reconnecting;
        source.presentation.retry_available = false;
        Ok(())
    }
    pub(crate) fn recover(&mut self, id: SourceId) -> io::Result<()> {
        self.begin_attempt(id, true)
    }
    fn begin_attempt(&mut self, id: SourceId, recovery: bool) -> io::Result<()> {
        if self.remotes.iter().filter(|source| source.opening).count() >= MAX_PENDING_REMOTE_OPENS {
            return Err(busy("window opening capacity exhausted"));
        }
        let source = self
            .remotes
            .iter_mut()
            .find(|source| source.id == id)
            .ok_or_else(|| invalid("host source is gone"))?;
        let eligible = if recovery {
            source.presentation.status == SourceStatus::Reconnecting
        } else {
            source.presentation.can_retry()
        };
        if !eligible || source.opening {
            return Err(invalid("host is not awaiting retry or cleanup is pending"));
        }
        let attempt = source
            .presentation
            .action
            .attempt
            .checked_add(1)
            .ok_or_else(|| invalid("host attempt sequence exhausted"))?;
        source.presentation.action.attempt = attempt;
        source.presentation.status = if recovery {
            SourceStatus::Reconnecting
        } else {
            SourceStatus::Connecting
        };
        source.presentation.retry_available = false;
        source.presentation.update_offer = None;
        source.presentation.update_state = HostUpdateState::Idle;
        source.presentation.daemon_version = None;
        source.opening = true;
        Ok(())
    }
    pub fn begin_close(&mut self, id: SourceId) -> io::Result<()> {
        let source = self
            .remotes
            .iter_mut()
            .find(|source| source.id == id)
            .ok_or_else(|| invalid("host source is gone"))?;
        source.presentation.status = SourceStatus::Closing;
        if let Some(workspace) = &mut source.workspace {
            workspace.ready = false;
            workspace.remote_creation_lost();
            workspace.clear_port_observation();
            workspace.clear_program_status();
        }
        Ok(())
    }
    /// The runtime calls this only after it has observed owned cleanup. Closing
    /// entries retain their model and source reservations until this boundary.
    pub fn finish_close(&mut self, id: SourceId) -> io::Result<()> {
        let index = self
            .remotes
            .iter()
            .position(|source| source.id == id)
            .ok_or_else(|| invalid("host source is gone"))?;
        if self.remotes[index].presentation.status != SourceStatus::Closing {
            return Err(invalid("host cleanup was not started"));
        }
        let previous = self
            .opened()
            .into_iter()
            .map(|entry| entry.key)
            .collect::<Vec<_>>();
        let shown = self.shown_key();
        self.remotes.remove(index);
        self.restore_selection(&previous, shown);
        Ok(())
    }
    pub fn select(&mut self, owner: SourceToken, key: &ScreenKey) -> io::Result<()> {
        // To look at another picture takes no service.
        if self.service_end.is_none() || owner != self.lifecycle_token() {
            self.check_owner(owner)?;
        }
        self.show_held(key)
    }
    /// Open the listed Screens of one host that its catalog still has, in
    /// their order, and show the first of them. Returns whether the window
    /// gained a reference.
    pub fn open_listed(&mut self, owner: SourceToken, keys: &[ScreenKey]) -> io::Result<bool> {
        let source = keys
            .first()
            .map(ScreenKey::source_id)
            .ok_or_else(|| invalid("no Screens to open"))?;
        if keys.iter().any(|key| key.source_id() != source) {
            return Err(invalid("Screens belong to several hosts"));
        }
        let count = |window: &Self| {
            window
                .source(source)
                .map_or(0, |model| model.screens().len())
        };
        let before = count(self);
        let mut first = None;
        let mut failure = None;
        for key in keys {
            match self.open_existing(owner, key) {
                Ok(()) => {
                    first.get_or_insert(key);
                }
                Err(error) => failure = Some(error),
            }
        }
        let Some(first) = first else {
            return Err(failure.expect("a listed Screen failed"));
        };
        self.open_existing(owner, first)?;
        Ok(count(self) != before)
    }
    /// Remove the window's references to every Screen of one source. The
    /// Screens keep running where they are.
    pub fn detach_all(&mut self, owner: SourceToken, id: SourceId) -> io::Result<()> {
        self.check_owner(owner)?;
        let keys: Vec<ScreenKey> = self
            .source(id)
            .map(|model| {
                model
                    .screens()
                    .iter()
                    .map(|screen| model.screen_key(screen.id.as_str()))
                    .collect()
            })
            .unwrap_or_default();
        for key in &keys {
            self.detach(owner, key)?;
        }
        Ok(())
    }

    pub fn can_move_screen(&self, screen: &ScreenKey) -> bool {
        self.source_status(screen.source_id()) != Some(SourceStatus::Closing)
            && self
                .source(screen.source_id())
                .is_some_and(|source| source.can_move_screen(screen.screen_id()))
    }

    /// A captured relative placement may survive a remote reconnect, but never
    /// a replaced local owner, disposed source, or removed reference/anchor.
    pub fn validate_screen_move(
        &self,
        owner: SourceToken,
        screen: &ScreenKey,
        before: Option<&ScreenKey>,
    ) -> io::Result<bool> {
        self.check_owner(owner)?;
        if !self.can_move_screen(screen)
            || before.is_some_and(|key| key.source_id() != screen.source_id())
        {
            return Err(invalid(
                "Screen placement is unavailable or crosses source groups",
            ));
        }
        let source = self
            .source(screen.source_id())
            .ok_or_else(|| invalid("Screen source is gone"))?;
        let (from, to) =
            source.screen_move_positions(screen.screen_id(), before.map(ScreenKey::screen_id))?;
        Ok(from != to)
    }

    pub(crate) fn move_opened_screen(
        &mut self,
        owner: SourceToken,
        screen: &ScreenKey,
        before: Option<&ScreenKey>,
    ) -> io::Result<bool> {
        if !self.validate_screen_move(owner, screen, before)? {
            return Ok(false);
        }
        self.source_mut_raw(screen.source_id())
            .ok_or_else(|| invalid("Screen source is gone"))?
            .move_opened_screen(screen.screen_id(), before.map(ScreenKey::screen_id))
    }
    pub fn cycle(&mut self, owner: SourceToken, step: TabStep) -> io::Result<bool> {
        self.check_owner(owner)?;
        let Some(current) = self.shown_key() else {
            return Ok(false);
        };
        let opened = self.opened();
        let Some(index) = opened.iter().position(|entry| entry.key == current) else {
            return Ok(false);
        };
        let next = match step {
            TabStep::Previous => index.saturating_sub(1),
            TabStep::Next => (index + 1).min(opened.len() - 1),
        };
        if index == next {
            return Ok(false);
        }
        let key = opened[next].key.clone();
        self.select(owner, &key)?;
        Ok(true)
    }
    pub fn open_existing(&mut self, owner: SourceToken, key: &ScreenKey) -> io::Result<()> {
        if self.execution_token(key.source_id()) != Some(owner) {
            return Err(invalid("remote connection changed"));
        }
        if self.held_elsewhere(key).is_some() {
            return Err(invalid("Screen is shown in another window"));
        }
        let already_open = self.source(key.source_id()).is_some_and(|source| {
            source
                .screens()
                .iter()
                .any(|entry| entry.id.as_str() == key.screen_id())
        });
        if !already_open
            && self
                .host(key.source_id())
                .is_none_or(|host| host.catalog_state() != CatalogState::Ready)
        {
            return Err(invalid(
                "remote catalog is not ready for opening another Screen",
            ));
        }
        self.source_mut_raw(key.source_id())
            .ok_or_else(|| invalid("remote source is gone"))?
            .open_existing(key.screen_id())?;
        if let Some(previous) = self.selected.as_ref().map(ScreenKey::source_id) {
            if let Some(source) = self.source_mut_raw(previous) {
                source.cancel_navigation_follow();
            }
        }
        self.take_place(key.source_id());
        self.hold(key);
        self.selected = Some(key.clone());
        Ok(())
    }
    pub fn detach(&mut self, owner: SourceToken, key: &ScreenKey) -> io::Result<WorkspaceDelta> {
        self.check_owner(owner)?;
        let previous = self
            .opened()
            .into_iter()
            .map(|entry| entry.key)
            .collect::<Vec<_>>();
        let shown = self.shown_key();
        let delta = self
            .source_mut_raw(key.source_id())
            .ok_or_else(|| invalid("remote source is gone"))?
            .detach_reference(key.screen_id())?;
        self.restore_selection(&previous, shown);
        Ok(delta)
    }
    fn restore_selection(&mut self, previous: &[ScreenKey], shown: Option<ScreenKey>) {
        let current: Vec<_> = self.opened().into_iter().map(|entry| entry.key).collect();
        let next = shown
            .as_ref()
            .filter(|key| current.contains(key))
            .cloned()
            .or_else(|| {
                let index = previous
                    .iter()
                    .position(|key| Some(key) == shown.as_ref())?;
                previous[index..]
                    .iter()
                    .chain(previous[..index].iter().rev())
                    .find(|key| current.contains(key))
                    .cloned()
            })
            .or_else(|| current.first().cloned());
        if let Some(key) = next {
            let source = self.source_mut_raw(key.source_id()).expect("opened source");
            if source.shown_screen_id() != Some(key.screen_id()) {
                source
                    .select_opened(key.screen_id())
                    .expect("opened Screen");
            }
            self.selected = Some(key);
        } else {
            self.selected = None;
        }
    }
    /// Borrowing one source recalculates its allowance from every other source,
    /// including offline/closing retained models. Mutation cannot overlap another
    /// mutable source borrow; common operations reserve before their send closure.
    pub fn source_mut(&mut self, id: SourceId) -> Option<SourceEdit<'_>> {
        let source_shown = self.source(id)?.shown_screen_id().map(str::to_owned);
        let followed = self
            .source(id)?
            .selection_follow_target()
            .map(str::to_owned);
        let previous = self.opened().into_iter().map(|entry| entry.key).collect();
        let shown = self.shown_key();
        self.source_mut_raw(id)?; // Recalculate admission before exposing mutation.
        Some(SourceEdit {
            window: self,
            id,
            previous,
            shown,
            source_shown,
            followed,
        })
    }
    fn source_mut_raw(&mut self, id: SourceId) -> Option<&mut SourceWorkspace> {
        let (mut screens, mut panes) = (0, 0);
        for source in std::iter::once(&self.local).chain(
            self.remotes
                .iter()
                .filter_map(|entry| entry.workspace.as_ref()),
        ) {
            if source.source_id() != id {
                screens += source.screen_count();
                panes += source.admission_count();
            }
        }
        let source = if id == self.local.source_id() {
            Some(&mut self.local)
        } else {
            self.remotes
                .iter_mut()
                .find(|source| source.id == id)?
                .workspace
                .as_mut()
        }?;
        source.limits = catalog::SourceLimits {
            screens: catalog::MAX_LOCAL_SCREENS.saturating_sub(screens),
            panes: MAX_ATTACHMENTS.saturating_sub(panes),
        };
        Some(source)
    }
}
/// One mutable borrow of the common collection. On release, the window
/// reconciles its single global selection and the source's remembered choice.
/// No Screen or layout data is copied into this guard.
pub struct SourceEdit<'a> {
    window: &'a mut WindowWorkspace,
    id: SourceId,
    previous: Vec<ScreenKey>,
    shown: Option<ScreenKey>,
    source_shown: Option<String>,
    followed: Option<String>,
}
impl std::ops::Deref for SourceEdit<'_> {
    type Target = SourceWorkspace;
    fn deref(&self) -> &Self::Target {
        self.window.source(self.id).expect("borrowed source")
    }
}
impl std::ops::DerefMut for SourceEdit<'_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.window
            .source_mut_raw(self.id)
            .expect("borrowed source")
    }
}
impl Drop for SourceEdit<'_> {
    fn drop(&mut self) {
        let source = self.window.source(self.id).expect("borrowed source");
        let changed = source.shown_screen_id() != self.source_shown.as_deref();
        let still_open = self.shown.as_ref().is_some_and(|key| {
            key.source_id() == self.id
                && source
                    .screens()
                    .iter()
                    .any(|entry| entry.id.as_str() == key.screen_id())
        });
        let followed = changed
            && self
                .shown
                .as_ref()
                .is_some_and(|key| key.source_id() == self.id)
            && self
                .followed
                .as_deref()
                .is_some_and(|target| Some(target) == source.shown_screen_id());
        let next = if (still_open && changed) || followed || self.shown.is_none() {
            source.shown_screen_id().map(|id| source.screen_key(id))
        } else {
            None
        };
        self.window
            .restore_selection(&self.previous, next.or_else(|| self.shown.clone()));
        self.window.note_source_edit(self.id);
    }
}
fn validate_target(target: &str) -> io::Result<()> {
    exact(SshTarget::parse(target), target)
}
/// That of a host, or of a desktop app that is open on one.
fn validate_address(target: &str) -> io::Result<()> {
    exact(SshTarget::address(target), target)
}
fn exact(
    parsed: Result<SshTarget, splitty_remote::ssh::TargetError>,
    target: &str,
) -> io::Result<()> {
    if parsed.map_err(io::Error::other)?.as_str() != target {
        return Err(invalid("host target must retain its exact server identity"));
    }
    Ok(())
}
fn busy(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::WouldBlock, message)
}

#[cfg(any(test, feature = "ui-test-support"))]
mod test_support;
#[cfg(test)]
pub(crate) mod tests;
