//! Explicit local-owner outbound forwarding, independently of Screen lifetime.
mod api;
mod runtime;
#[cfg(feature = "ui-test-support")]
mod test_support;
use crate::{
    external_links::WebUrl,
    pages::Way,
    workspace::{SourceToken, TerminalToken, WindowWorkspace},
};
pub(crate) use runtime::{PortsClient, PortsEvent};
pub use splitty_core::ids::ForwardId;
// The local hub's replies (`native_api::forwards`), as this module reads them.
use splitty_core::native_api::forwards::{
    ForwardInfo as ActiveForward, ForwardPreferences as Preferences, ForwardState as ActiveState,
    SavedForward,
};
use splitty_remote::ssh::{machine_of, SshTarget, OWN_MACHINE};
use splitty_transport::budget::{Charged, Lease};
use std::{
    collections::BTreeMap,
    io,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MappingKey {
    target: String,
    remote: u16,
}
impl MappingKey {
    pub fn new(target: &str, remote: u16) -> io::Result<Self> {
        let target = SshTarget::parse(target).map_err(|_| invalid("Invalid SSH target"))?;
        if remote == 0 {
            return Err(invalid("Remote port must be between 1 and 65535"));
        }
        Ok(Self {
            target: target.as_str().into(),
            remote,
        })
    }
    pub fn target(&self) -> &str {
        &self.target
    }
    pub fn remote(&self) -> u16 {
        self.remote
    }
}
fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}
fn validate_local(local: Option<u16>) -> io::Result<()> {
    if local == Some(0) {
        Err(invalid("Local port must be between 1 and 65535"))
    } else {
        Ok(())
    }
}
fn validate_label(label: Option<&str>) -> io::Result<()> {
    if label.is_some_and(|value| value.chars().count() > 200 || value.chars().any(char::is_control))
    {
        Err(invalid(
            "Label must be at most 200 characters without control characters",
        ))
    } else {
        Ok(())
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ForwardAction {
    Start,
    Open,
    Stop,
    Save,
    Forget,
}
#[derive(Clone, Debug)]
pub struct ForwardRequest {
    key: MappingKey,
    action: ForwardAction,
    local: Option<u16>,
    bind: Option<std::net::IpAddr>,
    auto_local: Option<bool>,
    remember: bool,
    restore: Option<bool>,
    label: Option<String>,
    link: Option<Link>,
}
/// The address of the host that is to open, and the terminal that must still
/// be there then, if it came from one.
#[derive(Clone, Debug)]
struct Link {
    terminal: Option<TerminalToken>,
    url: WebUrl,
}
impl ForwardRequest {
    pub fn start(
        key: MappingKey,
        local: Option<u16>,
        remember: bool,
        label: Option<String>,
    ) -> io::Result<Self> {
        validate_local(local)?;
        validate_label(label.as_deref())?;
        Ok(Self {
            key,
            action: ForwardAction::Start,
            local,
            bind: None,
            auto_local: None,
            remember,
            restore: None,
            label,
            link: None,
        })
    }
    pub fn open(
        key: MappingKey,
        local: Option<u16>,
        remember: bool,
        label: Option<String>,
    ) -> io::Result<Self> {
        let mut request = Self::start(key, local, remember, label)?;
        request.action = ForwardAction::Open;
        Ok(request)
    }
    /// What to open in place of a forward where the port is one of this
    /// computer. The service forwards none of those.
    pub fn address_here(&self) -> Option<WebUrl> {
        if self.key.target != OWN_MACHINE {
            return None;
        }
        match &self.link {
            Some(link) => Some(link.url.clone()),
            None => WebUrl::parse(&format!("http://localhost:{}/", self.key.remote)),
        }
    }
    pub fn open_link(
        key: MappingKey,
        terminal: Option<TerminalToken>,
        url: WebUrl,
    ) -> io::Result<Self> {
        let parsed =
            url::Url::parse(url.as_str()).map_err(|_| invalid("Invalid development URL"))?;
        if !url.is_loopback_or_unspecified() || parsed.port_or_known_default() != Some(key.remote) {
            return Err(invalid("Development URL does not match the remote port"));
        }
        let mut request = Self::open(key, None, false, None)?;
        request.link = Some(Link { terminal, url });
        Ok(request)
    }
    pub fn save(key: MappingKey, local: Option<u16>, label: Option<String>) -> io::Result<Self> {
        let mut request = Self::start(key, local, false, label)?;
        request.action = ForwardAction::Save;
        Ok(request)
    }
    /// Saving restoration is independent of starting or stopping a tunnel.
    pub fn with_auto_local(mut self, enabled: bool) -> Self {
        self.auto_local = Some(enabled);
        self
    }
    pub fn with_bind(mut self, bind: std::net::IpAddr) -> io::Result<Self> {
        if !splitty_core::native_api::forwards::valid_bind(bind) {
            return Err(invalid("Invalid bind address"));
        }
        self.bind = Some(bind);
        Ok(self)
    }
    pub fn with_restore(mut self, enabled: bool) -> Self {
        self.restore = Some(enabled);
        self
    }
    pub fn stop(key: MappingKey) -> Self {
        Self {
            key,
            action: ForwardAction::Stop,
            local: None,
            bind: None,
            auto_local: None,
            remember: false,
            restore: None,
            label: None,
            link: None,
        }
    }
    pub fn forget(key: MappingKey) -> Self {
        let mut request = Self::stop(key);
        request.action = ForwardAction::Forget;
        request
    }
    pub fn key(&self) -> &MappingKey {
        &self.key
    }
    pub fn action(&self) -> ForwardAction {
        self.action
    }
    pub fn local(&self) -> Option<u16> {
        self.local
    }
    pub fn remember(&self) -> bool {
        self.remember
    }
    /// The terminal whose link is to open.
    fn terminal(&self) -> Option<&TerminalToken> {
        self.link.as_ref()?.terminal.as_ref()
    }
    pub(crate) fn valid_origin(&self, window: &WindowWorkspace) -> bool {
        self.terminal().is_none_or(|terminal| {
            window.accepts_terminal(terminal)
                && window.machine(terminal.source_token().source_id()) == Some(self.key.target())
        })
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ForwardOutcome {
    Pending,
    Succeeded,
    Partial,
    Failed,
    Uncertain,
    Rejected,
}
/// A single deliberate browser continuation. Copies share revocation and consumption.
#[derive(Clone, Debug)]
pub struct ForwardOpen {
    _allocation: Option<Arc<Lease>>,
    url: WebUrl,
    terminal: Option<TerminalToken>,
    active: Arc<AtomicBool>,
}
impl ForwardOpen {
    pub fn url(&self) -> &WebUrl {
        &self.url
    }
    pub fn terminal(&self) -> Option<&TerminalToken> {
        self.terminal.as_ref()
    }
    pub fn is_active(&self) -> bool {
        self.active.load(Ordering::Acquire)
    }
    pub fn revoke(&self) {
        self.active.store(false, Ordering::Release);
    }
    pub fn consume(&self) -> bool {
        self.active.swap(false, Ordering::AcqRel)
    }
}
#[derive(Clone, Debug)]
pub struct ForwardResult {
    _allocation: Option<Arc<Lease>>,
    owner: SourceToken,
    request_id: Uuid,
    key: MappingKey,
    action: ForwardAction,
    outcome: ForwardOutcome,
    reason: Option<String>,
    forward: Option<ForwardId>,
    open: Option<ForwardOpen>,
}
impl ForwardResult {
    pub(crate) fn new(
        owner: SourceToken,
        request_id: Uuid,
        request: &ForwardRequest,
        outcome: ForwardOutcome,
        reason: Option<String>,
    ) -> Self {
        Self {
            _allocation: None,
            owner,
            request_id,
            key: request.key.clone(),
            action: request.action,
            outcome,
            reason,
            forward: None,
            open: None,
        }
    }
    /// The forward that the request has opened, or has found there.
    pub fn forward(&self) -> Option<&ForwardId> {
        self.forward.as_ref()
    }
    pub fn owner(&self) -> SourceToken {
        self.owner
    }
    pub fn request_id(&self) -> Uuid {
        self.request_id
    }
    pub fn key(&self) -> &MappingKey {
        &self.key
    }
    pub fn action(&self) -> ForwardAction {
        self.action
    }
    pub fn outcome(&self) -> ForwardOutcome {
        self.outcome
    }
    pub fn reason(&self) -> Option<&str> {
        self.reason.as_deref()
    }
    pub fn eligible_open(&self) -> Option<&ForwardOpen> {
        self.open.as_ref().filter(|open| open.is_active())
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ForwardState {
    Detected,
    Saved,
    Paused,
    Failed,
    Up,
    Rebuilding,
}
/// Independent last-good service resources. Discovery is joined only at presentation time.
#[derive(Clone, Debug)]
pub struct ForwardSnapshot {
    owner: SourceToken,
    generation: u64,
    available: bool,
    loading: bool,
    active: Option<Arc<Charged<Vec<ActiveForward>>>>,
    saved: Option<Arc<Charged<Preferences>>>,
    active_error: Option<String>,
    saved_error: Option<String>,
    /// The service has ended, and every forward with it.
    has_ended: bool,
}
/// The name of a forward. A service that gives none has only the ports to tell
/// it by, which another forward can have as well.
fn id_of(active: &ActiveForward) -> ForwardId {
    let ports = || {
        let (target, remote) = (&active.target, active.remote);
        format!("{target}:{remote} at {}:{}", active.bind, active.local).into()
    };
    active.id.clone().unwrap_or_else(ports)
}
fn way_of(active: &ActiveForward) -> Way {
    Way::new(active.remote, active.bind, active.local, id_of(active))
}
impl ForwardSnapshot {
    pub(crate) fn new(owner: SourceToken, available: bool) -> Self {
        Self {
            owner,
            generation: 0,
            available,
            loading: false,
            active: None,
            saved: None,
            active_error: None,
            saved_error: None,
            has_ended: false,
        }
    }
    /// The last list, once the service has ended.
    pub(crate) fn ended(owner: SourceToken) -> Self {
        Self {
            generation: u64::MAX,
            has_ended: true,
            ..Self::new(owner, false)
        }
    }
    pub fn owner(&self) -> SourceToken {
        self.owner
    }
    pub fn generation(&self) -> u64 {
        self.generation
    }
    pub fn is_available(&self) -> bool {
        self.available
    }
    pub fn is_loading(&self) -> bool {
        self.loading
    }
    fn forward(&self, key: &MappingKey) -> Option<&ActiveForward> {
        let mut active = self.active.iter().flat_map(|active| active.iter());
        active.find(|active| active.target == key.target && active.remote == key.remote)
    }
    /// Every forward the service holds, with its local port, also one that is
    /// built anew at present.
    pub fn held(&self) -> impl Iterator<Item = (MappingKey, u16)> + '_ {
        let active = self.active.iter().flat_map(|active| active.iter());
        active.map(|active| {
            let (target, remote) = (active.target.clone(), active.remote);
            (MappingKey { target, remote }, active.local)
        })
    }
    /// The forward of a port of a host, though it may be down at present.
    pub fn id(&self, key: &MappingKey) -> Option<ForwardId> {
        self.forward(key).map(id_of)
    }
    /// The way to a port of a host, while its forward is up.
    pub fn way(&self, key: &MappingKey) -> Option<Way> {
        self.forward(key)
            .filter(|active| active.state == ActiveState::Up)
            .map(way_of)
    }
    /// Whether the forward of a way to `host` is still there, also while it is
    /// built anew. As long as the service has not told of its forwards, each of
    /// them counts as there.
    pub fn keeps(&self, host: &str, way: &Way) -> bool {
        let is_way = |active: &ActiveForward| active.target == host && way_of(active) == *way;
        let active = self.active.as_ref();
        !self.has_ended && active.is_none_or(|active| active.iter().any(is_way))
    }
    pub fn active_error(&self) -> Option<&str> {
        self.active_error.as_deref()
    }
    pub fn saved_error(&self) -> Option<&str> {
        self.saved_error.as_deref()
    }
    pub fn rows(&self, window: &WindowWorkspace) -> Vec<ForwardRow> {
        let mut rows = BTreeMap::<MappingKey, ForwardRow>::new();
        for host in window.hosts() {
            let Some(source) = window.source(host.action_target().source_id()) else {
                continue;
            };
            // Those of a desktop app that is open on a host are the host's.
            let Some(target) = source.target().map(machine_of) else {
                continue;
            };
            // The host itself tells later changes, so its names come first.
            let beside = window.source_for_target(target);
            let beside = beside.filter(|_| source.target() != Some(target));
            let beside = beside.and_then(|id| window.source(id)?.port_catalog());
            if let Some(catalog) = source.port_catalog().filter(|_| beside.is_none()) {
                for saved in catalog.ports() {
                    let Ok(key) = MappingKey::new(target, saved.port) else {
                        continue;
                    };
                    let row = rows
                        .entry(key.clone())
                        .or_insert_with(|| ForwardRow::new(key));
                    row.label = Some(saved.name.clone());
                    row.catalog_saved = true;
                    row.state = ForwardState::Saved;
                }
            }
            for observed in source
                .port_observation()
                .into_iter()
                .flat_map(|o| o.ports())
            {
                let Ok(key) = MappingKey::new(target, observed.port()) else {
                    continue;
                };
                let row = rows
                    .entry(key.clone())
                    .or_insert_with(|| ForwardRow::new(key));
                row.process = Some(observed.process().into());
            }
        }
        if let Some(saved) = &self.saved {
            for saved in &saved.forwards {
                let key = MappingKey {
                    target: saved.target.clone(),
                    remote: saved.remote,
                };
                let row = rows
                    .entry(key.clone())
                    .or_insert_with(|| ForwardRow::new(key));
                row.local = Some(saved.local);
                row.bind = saved.bind;
                row.auto_local = saved.auto_local;
                if !row.catalog_saved {
                    row.label = Some(saved.label.clone());
                }
                row.saved = true;
                row.restore = saved.enabled;
                row.state = if !saved.enabled {
                    ForwardState::Paused
                } else if saved.last_error.is_some() {
                    ForwardState::Failed
                } else {
                    ForwardState::Saved
                };
                row.error = saved.last_error.as_ref().map(|error| error.message.clone());
            }
        }
        if let Some(active) = &self.active {
            for active in active.iter() {
                let key = MappingKey {
                    target: active.target.clone(),
                    remote: active.remote,
                };
                let row = rows
                    .entry(key.clone())
                    .or_insert_with(|| ForwardRow::new(key));
                row.local = Some(active.local);
                row.bind = active.bind;
                row.state = if active.state == ActiveState::Up {
                    ForwardState::Up
                } else {
                    ForwardState::Rebuilding
                };
                row.error = None;
            }
        }
        let mut rows: Vec<_> = rows.into_values().collect();
        rows.sort_by(|a, b| {
            (a.key.target(), a.sort_group(), a.key.remote()).cmp(&(
                b.key.target(),
                b.sort_group(),
                b.key.remote(),
            ))
        });
        rows
    }
}
#[derive(Clone, Debug)]
pub struct ForwardRow {
    auto_local: bool,
    bind: std::net::IpAddr,
    key: MappingKey,
    local: Option<u16>,
    label: Option<String>,
    process: Option<String>,
    saved: bool,
    catalog_saved: bool,
    restore: bool,
    state: ForwardState,
    error: Option<String>,
}
impl ForwardRow {
    fn new(key: MappingKey) -> Self {
        Self {
            key,
            auto_local: false,
            bind: splitty_core::native_api::forwards::default_bind(),
            local: None,
            label: None,
            process: None,
            saved: false,
            catalog_saved: false,
            restore: false,
            state: ForwardState::Detected,
            error: None,
        }
    }
    pub fn key(&self) -> &MappingKey {
        &self.key
    }
    pub fn local(&self) -> Option<u16> {
        self.local
    }
    pub fn auto_local(&self) -> bool {
        self.auto_local
    }
    pub fn bind(&self) -> std::net::IpAddr {
        self.bind
    }
    pub fn address(&self) -> Option<String> {
        self.local.map(|port| {
            format!(
                "{}:{port}",
                splitty_core::native_api::forwards::browser_host(self.bind)
            )
        })
    }
    pub fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }
    pub fn process(&self) -> Option<&str> {
        self.process.as_deref()
    }
    pub fn is_catalog_saved(&self) -> bool {
        self.catalog_saved
    }
    pub fn sort_group(&self) -> u8 {
        if matches!(self.state, ForwardState::Up | ForwardState::Rebuilding) {
            0
        } else if self.catalog_saved || self.saved {
            1
        } else {
            2
        }
    }
    pub fn group_label(&self) -> &'static str {
        match self.sort_group() {
            0 => "Forwarded on this computer",
            1 => "Saved ports",
            _ => "Detected ports",
        }
    }
    pub fn is_saved(&self) -> bool {
        self.saved
    }
    pub fn restores_on_connect(&self) -> bool {
        self.restore
    }
    pub fn state(&self) -> ForwardState {
        self.state
    }
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }
}
#[cfg(any(test, feature = "ui-test-support"))]
fn rewritten_url(request: &ForwardRequest, local: u16) -> Option<WebUrl> {
    rewritten_url_at(
        request,
        local,
        splitty_core::native_api::forwards::default_bind(),
    )
}
fn rewritten_url_at(
    request: &ForwardRequest,
    local: u16,
    bind: std::net::IpAddr,
) -> Option<WebUrl> {
    let mut parsed = match &request.link {
        Some(link) => url::Url::parse(link.url.as_str()).ok()?,
        None => url::Url::parse("http://localhost").ok()?,
    };
    parsed.set_username("").ok()?;
    parsed.set_password(None).ok()?;
    parsed
        .set_host(Some(&splitty_core::native_api::forwards::browser_host(
            bind,
        )))
        .ok()?;
    parsed.set_port(Some(local)).ok()?;
    WebUrl::parse(parsed.as_str())
}
#[cfg(test)]
mod tests;
