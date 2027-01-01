//! Service-owned local screens, projected without a second layout tree.
mod arrivals;
mod catalog;
mod group_move;
pub use group_move::GroupDrag;
mod identity;
mod maximize;
pub use maximize::MaximizeTarget;
mod minimize;
mod recent;
pub use minimize::MinimizedEntry;
mod ports;
pub use ports::{ObservedPort, PortObservation};
mod sizes;
pub use sizes::SizeChange;
mod program_status;
pub use program_status::{
    BlockedKind, ProgramState, ProgramStatus, ProgramStatusSeen, MAX_STATUS_SESSIONS,
    STATUS_TEXT_CHARS,
};
mod window;
use crate::{
    connection::{invalid, MAX_ATTACHMENTS},
    Client, ScreenIds,
};
pub use catalog::creation::{
    RemoteScreenCreateRequest, RemoteScreenCreateStatus, RemoteScreenCreation,
};
pub use catalog::floating::{FloatingActionOutcome, FloatingActionResult, FloatingTarget};
pub(crate) use catalog::refresh::WorkspaceRefresh;
pub use catalog::templates::{
    PendingTemplateProjection, TemplateApplyChoice, TemplateApplyOutcome, TemplateApplyPlan,
    TemplateApplyResult, TemplateApplyTarget, TemplateLaunchError, TemplateProfileFallback,
};
pub use catalog::transfer::{
    GroupActionTarget, PaneActionTarget, ScreenTransferOutcome, ScreenTransferResult,
    ScreenTransferTarget,
};
pub use catalog::{SourceKind, SourceWorkspace};
pub use identity::{LayoutKey, PaneKey, ScreenKey, SourceId, SourceToken, TerminalToken};
use serde::Deserialize;
use serde_json::Value;
pub use splitty_core::mux::diff;
pub use splitty_core::mux::jobs::JobState;
pub use splitty_core::mux::{
    viewer_media_type, viewer_path_is_valid, CloseAssessment, CloseLoss, CloseScope, SessionStatus,
    ViewerSource, ViewerState,
};
pub use splitty_core::mux::{
    Axis, Direction, FloatBounds, FloatingEntry, LayoutNode, ScreenInfo, ScreenState,
};
use splitty_core::protocol::message_type::MessageType;
pub use splitty_core::protocol::session::DepartedDevice;
use splitty_core::{
    ids::{NodeId, PaneId, SessionId},
    mux::{self, ScreenOp},
};
use std::{
    collections::{HashMap, HashSet},
    io,
    sync::Arc,
    time::{Duration, Instant},
};
use uuid::Uuid;
pub(crate) use window::daemon_version_from_ready;
#[cfg(test)]
pub(crate) use window::tests::remote_terminal_fixture;
pub use window::{
    CatalogState, HostActionTarget, HostDiagnostic, HostPresentation, HostUpdateOffer,
    HostUpdatePlan, HostUpdateState, OpenedScreen, OpenedScreenState, Silence, SourceEdit,
    SourceStatus, WindowId, WindowRoute, WindowWorkspace,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionRoute {
    pub pane_id: String,
    pub session_id: String,
}

#[derive(Clone, Debug, Default)]
pub struct WorkspaceDelta {
    pub snapshot_changed: bool,
    pub added: Vec<SessionRoute>,
    pub removed: Vec<SessionRoute>,
    pub placement: Option<PlacementOutcome>,
    pub transfer: Option<ScreenTransferResult>,
    pub floating: Option<FloatingActionResult>,
    pub template: Option<TemplateApplyResult>,
    pub reconciliation_error: Option<String>,
    pub coherent_refresh: bool,
}

/// An exact tab intent has reached its ordered verification point.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlacementOutcome {
    Confirmed,
    Rejected(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabStep {
    Previous,
    Next,
}

/// A native close request names the exact scope the user chose.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CloseTarget {
    Pane { screen: String, pane: String },
    Screen { screen: String },
    Window,
}

/// Canonical membership captured when a close decision was shown.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum CloseIdentity {
    Catalog,
    Reconciliation,
    Template(String),
    Screen(String),
    Pane {
        screen: String,
        pane: String,
        session: Option<String>,
    },
    Session {
        screen: String,
        session: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CloseAffected {
    pub identity: CloseIdentity,
    /// The client's own view of this part is still pending (a creation, a
    /// Screen or a reconciliation it has not seen settle).
    pub unresolved: bool,
}

/// What the server says a close ends (`mux-protocol`, Close Assessment). The
/// client keeps no rule of its own about busy, starting, scratchpad or
/// annotation impact.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CloseImpact {
    /// Not asked yet.
    Pending,
    /// The service does not assess closes, or its answer failed: the window
    /// asks a generic question.
    Unknown,
    Assessed(mux::CloseAssessment),
}

impl CloseImpact {
    /// The part of an assessment that concerns `target`; an assessment of
    /// several panes is split this way into one per pane.
    pub fn for_target(&self, target: &CloseTarget) -> Self {
        let Self::Assessed(assessment) = self else {
            return self.clone();
        };
        let mut part = mux::CloseAssessment::default();
        for entry in &assessment.entries {
            let keep = match target {
                CloseTarget::Pane { screen, pane } => {
                    entry.screen_id.as_str() == screen
                        && entry.pane_id.as_ref().is_some_and(|id| id.as_str() == pane)
                }
                CloseTarget::Screen { screen } => entry.screen_id.as_str() == screen,
                CloseTarget::Window => true,
            };
            if keep {
                part.running += u32::from(entry.running);
                part.starting += u32::from(entry.starting);
                part.scratchpads += u32::from(entry.scratchpad);
                part.annotations = part.annotations.saturating_add(entry.annotations);
                part.entries.push(entry.clone());
            }
        }
        part.confirm = !part.entries.is_empty();
        Self::Assessed(part)
    }

    pub fn assessment(&self) -> Option<&mux::CloseAssessment> {
        match self {
            Self::Assessed(assessment) => Some(assessment),
            _ => None,
        }
    }
}

/// The scope a server assesses for `target` (`mux.assess_close`).
pub fn close_scope(target: &CloseTarget) -> mux::CloseScope {
    match target {
        CloseTarget::Pane { screen, pane } => mux::CloseScope::Panes {
            screen_id: screen.as_str().into(),
            pane_ids: vec![pane.as_str().into()],
        },
        CloseTarget::Screen { screen } => mux::CloseScope::Screens {
            screen_ids: vec![screen.as_str().into()],
        },
        CloseTarget::Window => mux::CloseScope::Workspace,
    }
}

/// The scope of closing several tabs of one Screen at once.
pub fn tabs_close_scope<'a>(
    screen: &str,
    panes: impl IntoIterator<Item = &'a str>,
) -> mux::CloseScope {
    mux::CloseScope::Panes {
        screen_id: screen.into(),
        pane_ids: panes.into_iter().map(Into::into).collect(),
    }
}

/// A bounded, UI-free close decision. Identities and connection generation
/// bind its eventual approval; the server's impact and the client's
/// unresolved parts describe the prompt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClosePlan {
    source_id: Option<SourceId>,
    pub request_id: u64,
    pub connection_id: Option<Uuid>,
    pub target: CloseTarget,
    pub affected: Vec<CloseAffected>,
    pub unresolved_count: usize,
    pub impact: CloseImpact,
}

impl ClosePlan {
    pub fn source_token(&self) -> Option<SourceToken> {
        Some(SourceToken::new(self.source_id?, self.connection_id?))
    }
    /// Asks when the server says something ends, when it gave no answer, or
    /// while a part of the client's own view is unresolved.
    pub fn needs_confirmation(&self) -> bool {
        self.unresolved_count != 0
            || self
                .impact
                .assessment()
                .is_none_or(|assessment| assessment.confirm)
    }
    /// Terminals whose program runs, as the server reported them.
    pub fn running_count(&self) -> usize {
        self.impact
            .assessment()
            .map_or(0, |assessment| assessment.running as usize)
    }
    /// The plan with the server's answer for its target.
    pub fn with_impact(mut self, impact: &CloseImpact) -> Self {
        self.impact = impact.for_target(&self.target);
        self
    }

    /// Before discovery, the only meaningful target is the owned window.
    pub fn startup_window(request_id: u64) -> Self {
        Self {
            source_id: None,
            request_id,
            connection_id: None,
            target: CloseTarget::Window,
            affected: vec![CloseAffected {
                identity: CloseIdentity::Catalog,
                unresolved: true,
            }],
            unresolved_count: 1,
            impact: CloseImpact::Unknown,
        }
    }
}

/// A drag capability is meaningful only within its captured connection and snapshot.
#[derive(Clone, Debug)]
pub struct PaneDrag {
    source_id: SourceId,
    connection_id: Uuid,
    screen_id: String,
    revision: u64,
    pane: String,
    session: String,
    source_slot: String,
    snapshot: Arc<ScreenState>,
}

impl PaneDrag {
    pub fn source_token(&self) -> SourceToken {
        SourceToken::new(self.source_id, self.connection_id)
    }
    pub fn pane_id(&self) -> &str {
        &self.pane
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MovePlacement {
    Tab,
    Left,
    Right,
    Above,
    Below,
}
impl MovePlacement {
    fn direction(self) -> Option<Direction> {
        match self {
            Self::Tab => None,
            Self::Left => Some(Direction::Left),
            Self::Right => Some(Direction::Right),
            Self::Above => Some(Direction::Above),
            Self::Below => Some(Direction::Below),
        }
    }
}

#[derive(Clone)]
struct PendingMove {
    drag: PaneDrag,
    target: String,
    placement: MovePlacement,
    /// The pane gets the focus with the answer, unless the user has gone on.
    focus: bool,
}

#[derive(Clone)]
struct SentTabSelection {
    pane_id: String,
    snapshot_revision: u64,
}

/// How long an unconfirmed layout change outlives its last submission.
const PREVIEW_TIMEOUT: Duration = Duration::from_secs(5);

/// Layout changes of this window that the service has not confirmed yet. The
/// screen shows them at once; `server` keeps the last authoritative state.
#[derive(Clone)]
struct LayoutPreview {
    server: Arc<ScreenState>,
    /// A pane or tab move, with the root layout it was made on. It holds
    /// while the service still reports that layout's structure.
    arranged: Option<(ScreenOp, LayoutNode)>,
    /// The latest submitted sizes of each split, until a snapshot has them.
    resizes: Vec<(NodeId, Vec<f64>)>,
    touched: Instant,
}

/// The snapshot supplies layout and session identity. Only focus and selected
/// tabs belong to this window; pending IDs prevent another screen's spawn
/// notification from becoming a local session route.
#[derive(Clone)]
pub struct ScreenModel {
    source_id: SourceId,
    ids: ScreenIds,
    connection_id: Uuid,
    snapshot: Option<Arc<ScreenState>>,
    preview: Option<LayoutPreview>,
    focused_pane: Option<String>,
    maximized_slot: Option<String>,
    minimized: minimize::Minimized,
    pending_focus: Option<String>,
    pending_move: Option<PendingMove>,
    selected_tabs: HashMap<String, String>,
    /// The tabs that this window has shown, the last one at the end (see
    /// `recent`).
    recent_tabs: Vec<String>,
    /// The window shows the focused pane alone (`WindowWorkspace::set_compact`).
    compact: bool,
    /// The tabs chosen while the window was compact, by slot. They stay this
    /// window's own: the service is not told, also not with a later choice.
    compact_tabs: HashMap<String, String>,
    tab_selection_supported: bool,
    sent_tab_selections: HashMap<String, SentTabSelection>,
    pending_panes: HashSet<String>,
    pending_recreation: Option<String>,
    pane_sessions: HashMap<String, String>,
    session_panes: HashMap<String, String>,
    ready_sessions: HashMap<String, Option<u32>>,
    resync_pending: bool,
    /// Only the session metadata of this Screen (a program's title, working
    /// directory or foreground process) changed on a host: one read of this
    /// Screen settles it unless that read shows more (see `catalog/refresh`).
    metadata_pending: bool,
    review_waits: ReviewWaits,
    /// Documents that the last state has brought (see `arrivals`).
    arrived: Vec<String>,
    /// Documents behind the tab that this window shows, until they were in
    /// front.
    waiting: HashSet<String>,
}

/// Per viewer pane, the process that waits for its review: the wait's ID and
/// the waiting pane's title. A snapshot carries it; the typed record never
/// reads it back.
type ReviewWaits = HashMap<String, (String, String)>;

fn review_waits(screen: &Value) -> ReviewWaits {
    screen["panes"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(pane, value)| {
            let wait = &value["viewer"]["reviewWait"];
            let id = wait["id"]
                .as_str()
                .filter(|id| !id.is_empty() && id.len() <= 256)?;
            let title: String = wait["title"]
                .as_str()
                .unwrap_or_default()
                .chars()
                .filter(|c| !c.is_control())
                .take(256)
                .collect();
            Some((pane.clone(), (id.to_owned(), title)))
        })
        .collect()
}

impl ScreenModel {
    pub fn new(ids: ScreenIds, connection_id: Uuid) -> Self {
        let focused_pane = Some(ids.pane_id.clone());
        let pending_panes = HashSet::from([ids.pane_id.clone()]);
        Self {
            source_id: SourceId::initial(connection_id),
            ids,
            connection_id,
            snapshot: None,
            preview: None,
            focused_pane,
            maximized_slot: None,
            minimized: minimize::Minimized::default(),
            pending_focus: None,
            pending_move: None,
            selected_tabs: HashMap::new(),
            recent_tabs: Vec::new(),
            compact: false,
            compact_tabs: HashMap::new(),
            tab_selection_supported: false,
            sent_tab_selections: HashMap::new(),
            pending_panes,
            pending_recreation: None,
            pane_sessions: HashMap::new(),
            session_panes: HashMap::new(),
            ready_sessions: HashMap::new(),
            resync_pending: false,
            metadata_pending: false,
            review_waits: HashMap::new(),
            arrived: Vec::new(),
            waiting: HashSet::new(),
        }
    }

    pub fn screen_id(&self) -> &str {
        &self.ids.screen_id
    }

    pub fn snapshot(&self) -> Option<&ScreenState> {
        self.snapshot.as_deref()
    }

    /// The last state the service reported, without this window's
    /// unconfirmed layout changes.
    pub fn server_snapshot(&self) -> Option<&ScreenState> {
        self.preview
            .as_ref()
            .map(|preview| &*preview.server)
            .or(self.snapshot.as_deref())
    }

    /// Show a submitted layout change before the service confirms it.
    fn preview(&mut self, op: &ScreenOp) {
        let Some(shown) = self.snapshot.clone() else {
            return;
        };
        let Ok((mut next, _)) = mux::reduce_screen((*shown).clone(), op.clone()) else {
            return;
        };
        // Revisions count the service's changes only.
        next.revision = shown.revision;
        let preview = self.preview.get_or_insert_with(|| LayoutPreview {
            server: shown,
            arranged: None,
            resizes: Vec::new(),
            touched: Instant::now(),
        });
        preview.touched = Instant::now();
        match op {
            ScreenOp::ResizeSplit { node_id, sizes } => {
                preview.resizes.retain(|(node, _)| node != node_id);
                preview.resizes.push((node_id.clone(), sizes.clone()));
            }
            _ => preview.arranged = Some((op.clone(), preview.server.root.clone())),
        }
        self.replace_snapshot(Arc::new(next));
    }

    /// Lay the still unconfirmed changes over a state the service reported.
    fn rebase_preview(&mut self, server: Arc<ScreenState>) -> Arc<ScreenState> {
        let Some(preview) = &mut self.preview else {
            return server;
        };
        let expired = preview.touched.elapsed() > PREVIEW_TIMEOUT;
        let mut shown = (*server).clone();
        if let Some((op, base)) = preview.arranged.take() {
            // The shown root is kept as it is, so the nodes the move made
            // keep their IDs until the service names its own.
            if let Some(current) = self
                .snapshot
                .as_ref()
                .filter(|_| !expired && same_structure(&base, &server.root))
            {
                shown.root = current.root.clone();
                preview.arranged = Some((op, base));
            }
        }
        preview.resizes.retain(|(node, sizes)| {
            !expired
                && matches!(shown.root.find_node(node),
                    Some(LayoutNode::Split { sizes: current, .. })
                        if current.len() == sizes.len()
                            && current.iter().zip(sizes).any(|(a, b)| (a - b).abs() > 1e-9))
        });
        for (node, sizes) in &preview.resizes {
            if let Some(LayoutNode::Split { sizes: current, .. }) = shown.root.find_node_mut(node) {
                current.clone_from(sizes);
            }
        }
        if preview.arranged.is_none() && preview.resizes.is_empty() {
            self.preview = None;
            return server;
        }
        preview.server = server;
        Arc::new(shown)
    }

    /// Return to the service's layout, as after a rejected change.
    pub fn drop_preview(&mut self) -> bool {
        let Some(preview) = self.preview.take() else {
            return false;
        };
        self.replace_snapshot(preview.server);
        true
    }

    pub fn focused_pane(&self) -> Option<&str> {
        self.focused_pane.as_deref()
    }

    /// A window-local projection of the authoritative layout: the maximized
    /// slot, borrowed from the current snapshot, else the tiled layout without
    /// the groups put aside.
    pub fn presentation_root(&self) -> Option<&LayoutNode> {
        let screen = self.snapshot()?;
        let alone = if self.compact {
            self.focused_slot_id()
        } else {
            self.maximized_slot_id()
        };
        Some(
            alone
                .and_then(|id| self.open_group(id))
                .filter(|node| matches!(node, LayoutNode::Slot { pane_ids, .. } if !pane_ids.is_empty()))
                .unwrap_or(self.minimized.open(screen).root),
        )
    }

    pub fn focused_slot_id(&self) -> Option<&str> {
        find_slot(self.snapshot()?, self.focused_pane()?).map(|slot| slot.id().as_str())
    }
    /// The place of `pane` among all tabs of its group, from 1, which names a
    /// tab without a title. It counts the tabs that are put aside.
    pub fn tab_number(&self, pane: &str) -> Option<usize> {
        let LayoutNode::Slot { pane_ids, .. } = find_slot(self.snapshot()?, pane)? else {
            return None;
        };
        let index = pane_ids.iter().position(|id| id.as_str() == pane)?;
        Some(index + 1)
    }
    /// The slot that holds `pane`, in the layout or a floating group.
    pub fn slot_for(&self, pane: &str) -> Option<&str> {
        find_slot(self.snapshot()?, pane).map(|slot| slot.id().as_str())
    }
    /// The tab this window shows in slot `slot` and all of the slot's tabs,
    /// while the slot is displayed.
    pub fn displayed_tabs(&self, slot: &str) -> Option<(&str, Vec<&str>)> {
        let node = self.open_group(slot)?;
        let LayoutNode::Slot { pane_ids, .. } = node else {
            return None;
        };
        let selected = self.selected_pane(node)?;
        self.is_displayed_pane(selected)
            .then(|| (selected, pane_ids.iter().map(PaneId::as_str).collect()))
    }
    pub fn presented_floats(&self) -> &[FloatingEntry] {
        if self.compact || self.maximized_slot.is_some() {
            &[]
        } else {
            self.open().map_or(&[], |open| open.floating)
        }
    }
    pub fn floating(&self, id: &str) -> Option<&FloatingEntry> {
        self.snapshot()?
            .floating
            .iter()
            .find(|entry| entry.id.as_str() == id)
    }
    pub fn floating_for_pane(&self, pane: &str) -> Option<&FloatingEntry> {
        self.snapshot()?
            .floating
            .iter()
            .find(|entry| entry.root.find_slot(&PaneId::from(pane)).is_some())
    }
    pub fn displayed_panes(&self) -> Vec<String> {
        let mut panes = Vec::new();
        if let Some(root) = self.presentation_root() {
            collect_visible(root, &self.selected_tabs, &mut panes);
        }
        for entry in self.presented_floats() {
            collect_visible(&entry.root, &self.selected_tabs, &mut panes);
        }
        panes
    }
    pub fn is_displayed_pane(&self, pane: &str) -> bool {
        self.presentation_root()
            .into_iter()
            .chain(self.presented_floats().iter().map(|entry| &entry.root))
            .filter_map(|root| root.find_slot(&PaneId::from(pane)))
            .any(|slot| self.selected_pane(slot) == Some(pane))
    }

    /// The process waiting for the review of viewer pane `pane_id`: the wait's
    /// ID and the waiting pane's title.
    pub fn review_wait(&self, pane_id: &str) -> Option<(&str, &str)> {
        self.review_waits
            .get(pane_id)
            .map(|(id, title)| (id.as_str(), title.as_str()))
    }

    /// What a tab stands for while it is dragged or acted on: its terminal's
    /// session, or for a viewer pane, which has none, the pane itself.
    pub fn identity_for(&self, pane_id: &str) -> Option<String> {
        if let Some(session) = self.session_for(pane_id) {
            return Some(session.to_owned());
        }
        self.snapshot()?
            .panes
            .values()
            .any(|pane| pane.id.as_str() == pane_id && pane.viewer.is_some())
            .then(|| format!("viewer:{pane_id}"))
    }

    pub fn session_for(&self, pane_id: &str) -> Option<&str> {
        self.pane_sessions.get(pane_id).map(String::as_str)
    }

    pub fn pane_for(&self, session_id: &str) -> Option<&str> {
        self.session_panes.get(session_id).map(String::as_str)
    }

    pub fn session_ready(&self, session_id: &str) -> bool {
        self.ready_sessions.contains_key(session_id)
    }

    pub fn observe_attached(&mut self, connection_id: Uuid, session_id: &str) -> bool {
        self.attach_with_pid(connection_id, session_id, None)
    }

    fn attach_with_pid(&mut self, connection_id: Uuid, session_id: &str, pid: Option<u32>) -> bool {
        if connection_id != self.connection_id
            || !self.session_panes.contains_key(session_id)
            || self.session_ready(session_id)
        {
            return false;
        }
        self.ready_sessions
            .insert(session_id.to_owned(), pid.filter(|p| *p != 0));
        true
    }

    /// Return this window's active tab for a canonical slot node.
    /// The terminal that the user works with: the one with the focus, or behind
    /// a focused document the one of its group, else the one it came from.
    pub fn terminal_in_use(&self) -> Option<&str> {
        let (screen, focused) = (self.snapshot()?, self.focused_pane()?);
        let viewer = screen.panes.get(&PaneId::from(focused))?.viewer.as_ref();
        let origin = viewer.and_then(|viewer| viewer.origin_pane_id.as_ref());
        let origin = origin.map(PaneId::as_str);
        find_slot(screen, focused)
            .and_then(|slot| self.slot_terminal(slot))
            .or(origin.filter(|pane| self.session_for(pane).is_some()))
    }

    /// The terminal of a group that its menu acts on: the one in front, or the
    /// one behind a document, before others the one it was opened from.
    pub fn slot_terminal<'a>(&'a self, slot: &'a LayoutNode) -> Option<&'a str> {
        let LayoutNode::Slot { pane_ids, .. } = slot else {
            return None;
        };
        let shown = self.selected_pane(slot)?;
        let pane = self.snapshot()?.panes.get(&PaneId::from(shown))?;
        let origin = pane
            .viewer
            .as_ref()
            .and_then(|it| it.origin_pane_id.as_ref());
        let origin = origin.filter(|origin| pane_ids.contains(origin));
        let behind = origin.into_iter().chain(pane_ids).map(PaneId::as_str);
        std::iter::once(shown)
            .chain(behind.filter(|_| pane.viewer.is_some()))
            .find(|pane| self.session_for(pane).is_some())
    }

    pub fn selected_pane<'a>(&'a self, slot: &'a LayoutNode) -> Option<&'a str> {
        let LayoutNode::Slot {
            id,
            pane_ids,
            active_pane_id,
        } = slot
        else {
            return None;
        };
        self.selected_tabs
            .get(id.as_str())
            .filter(|selected| {
                pane_ids
                    .iter()
                    .any(|pane| pane.as_str() == selected.as_str())
            })
            .map(String::as_str)
            .or_else(|| {
                active_pane_id
                    .as_ref()
                    .filter(|active| pane_ids.contains(active))
                    .map(PaneId::as_str)
            })
            .or_else(|| pane_ids.first().map(PaneId::as_str))
    }

    /// Selection changes immediately in this window. Sync persists it on a
    /// capable server without changing another window's visible tab.
    pub fn select_tab(&mut self, pane_id: &str) -> bool {
        self.pending_move = None;
        let Some(snapshot) = self.snapshot.as_ref() else {
            return false;
        };
        let Some(LayoutNode::Slot { id, .. }) = find_slot(snapshot, pane_id) else {
            return false;
        };
        if self
            .maximized_slot
            .as_deref()
            .is_some_and(|maximized| maximized != id.as_str())
        {
            self.maximized_slot = None;
        }
        let slot = id.to_string();
        self.bring_back(&slot, pane_id);
        let changed = self.selected_tabs.get(&slot).map(String::as_str) != Some(pane_id);
        if self.compact {
            self.compact_tabs.insert(slot.clone(), pane_id.to_owned());
        } else if changed {
            self.compact_tabs.remove(&slot);
        }
        self.show_tab(slot, pane_id.to_owned());
        self.focused_pane = Some(pane_id.to_owned());
        self.waiting.remove(pane_id);
        changed
    }

    fn follow_choices(&mut self, last: &Self) {
        let tabs = last.selected_tabs.values();
        for pane in tabs.chain(&last.focused_pane) {
            self.select_tab(pane);
        }
        // Not with what the service had in front.
        self.recent_tabs.clone_from(&last.recent_tabs);
        self.maximized_slot.clone_from(&last.maximized_slot);
        self.keep_minimized(last);
        self.note_missed(last);
    }

    pub fn focus_pane(&mut self, pane_id: &str) -> bool {
        if self
            .snapshot
            .as_ref()
            .is_none_or(|screen| find_slot(screen, pane_id).is_none())
        {
            return false;
        }
        let changed = self.focused_pane.as_deref() != Some(pane_id);
        self.select_tab(pane_id);
        changed
    }

    pub fn set_tab_selection_supported(&mut self, supported: bool) {
        self.tab_selection_supported = supported;
        if !supported {
            self.sent_tab_selections.clear();
        }
    }

    /// Persist local choice only after a user selection. Snapshot state and
    /// successful sends both count as the server's last known active tab.
    pub fn sync_selected_tabs(&mut self, client: &Client) -> io::Result<()> {
        if !self.tab_selection_supported {
            return Ok(());
        }
        if client.connection_id() != self.connection_id {
            return Err(invalid("workspace connection changed"));
        }
        let revision = self
            .snapshot()
            .ok_or_else(|| invalid("screen snapshot not loaded"))?
            .revision;
        for (slot_id, pane_id) in self.selections_to_sync() {
            client.submit_screen_op(
                self.screen_id(),
                &ScreenOp::SelectTab {
                    pane_id: PaneId::from(pane_id.as_str()),
                },
            )?;
            self.resync_pending = true;
            self.sent_tab_selections.insert(
                slot_id,
                SentTabSelection {
                    pane_id,
                    snapshot_revision: revision,
                },
            );
        }
        Ok(())
    }

    /// A new client identity revokes all old input/output routes immediately.
    pub fn reset_connection(&mut self, connection_id: Uuid) -> WorkspaceDelta {
        let old = std::mem::take(&mut self.pane_sessions);
        self.session_panes.clear();
        self.ready_sessions.clear();
        self.pending_panes.clear();
        self.pending_focus = None;
        self.pending_recreation = None;
        self.pending_move = None;
        self.sent_tab_selections.clear();
        self.maximized_slot = None;
        self.snapshot = None;
        self.preview = None;
        self.connection_id = connection_id;
        WorkspaceDelta {
            snapshot_changed: true,
            removed: routes(&old),
            ..WorkspaceDelta::default()
        }
    }

    /// Accept only snapshots of this screen and connection generation. Existing
    /// pending spawn routes survive an earlier snapshot until confirmed or failed.
    pub fn apply_snapshot(
        &mut self,
        connection_id: Uuid,
        event: &Value,
    ) -> io::Result<WorkspaceDelta> {
        if connection_id != self.connection_id {
            return Ok(WorkspaceDelta::default());
        }
        if !MessageType::MuxScreenSnapshot.is(event) {
            return Err(invalid("expected screen snapshot"));
        }
        let screen = ScreenState::deserialize(&event["screen"]).map_err(io::Error::other)?;
        let delta = self.apply_screen(Arc::new(screen))?;
        if delta.snapshot_changed {
            self.review_waits = review_waits(&event["screen"]);
        }
        Ok(delta)
    }
    fn apply_screen(&mut self, screen: Arc<ScreenState>) -> io::Result<WorkspaceDelta> {
        if screen.id.as_str() != self.ids.screen_id.as_str() {
            return Ok(WorkspaceDelta::default());
        }
        let recreated = self
            .pending_recreation
            .as_ref()
            .is_some_and(|pane_id| screen.panes.contains_key(&PaneId::from(pane_id.as_str())));
        if self
            .snapshot
            .as_ref()
            .is_some_and(|previous| screen.revision < previous.revision)
            && !recreated
        {
            return Ok(WorkspaceDelta::default());
        }
        if recreated {
            self.pending_recreation = None;
        }
        self.reconcile_sent_tab_selections(&screen);
        self.note_arrivals(&screen);
        let server = screen.clone();
        let screen = self.rebase_preview(screen);
        let old = std::mem::take(&mut self.pane_sessions);
        let mut next = HashMap::new();
        for pane_id in screen.panes_in_layout_order() {
            if let Some(session_id) = screen
                .panes
                .get(&pane_id)
                .and_then(|pane| pane.session_id.as_ref())
            {
                if screen.sessions.contains_key(session_id) {
                    next.insert(pane_id.to_string(), session_id.to_string());
                }
            }
        }
        // A pane can appear before its session ID. Keep its admission slot
        // until a route is confirmed or a spawn failure rejects it.
        self.pending_panes
            .retain(|pane_id| !next.contains_key(pane_id));
        for pane_id in &self.pending_panes {
            if let Some(session_id) = old.get(pane_id) {
                next.insert(pane_id.clone(), session_id.clone());
            }
        }
        self.install_routes(next);
        self.replace_snapshot(screen);
        if let Some(pane_id) = self
            .pending_focus
            .as_ref()
            .filter(|pane_id| {
                self.snapshot
                    .as_ref()
                    .is_some_and(|screen| find_slot(screen, pane_id).is_some())
            })
            .cloned()
        {
            // Unless it has been put aside since.
            if !self.is_minimized_tab(&pane_id) {
                self.select_tab(&pane_id);
            }
            self.pending_focus = None;
        }
        self.confirm_move();
        // A move the service arranged differently is settled as well.
        if self
            .preview
            .as_ref()
            .is_none_or(|preview| preview.arranged.is_none())
            && self.pending_move.as_ref().is_some_and(|pending| {
                server.revision > pending.drag.revision
                    && !same_structure(&pending.drag.snapshot.root, &server.root)
            })
        {
            self.pending_move = None;
        }
        let mut delta = route_delta(&old, &self.pane_sessions);
        delta.snapshot_changed = true;
        Ok(delta)
    }

    /// Spawn events omit screen ID. Match only the intended or already known
    /// pane, and never replace a different session stated by the snapshot.
    pub fn observe_spawn(
        &mut self,
        connection_id: Uuid,
        pane_id: &str,
        session_id: &str,
    ) -> WorkspaceDelta {
        if connection_id != self.connection_id
            || (!self.pending_panes.contains(pane_id)
                && self
                    .snapshot
                    .as_ref()
                    .is_none_or(|screen| !screen.panes.contains_key(&PaneId::from(pane_id))))
        {
            return WorkspaceDelta::default();
        }
        if let Some(expected) = self
            .snapshot
            .as_ref()
            .and_then(|screen| screen.panes.get(&PaneId::from(pane_id)))
            .and_then(|pane| pane.session_id.as_ref())
        {
            if expected.as_str() != session_id {
                return WorkspaceDelta::default();
            }
        }
        let old = self.pane_sessions.clone();
        let mut next = old.clone();
        next.insert(pane_id.to_owned(), session_id.to_owned());
        self.install_routes(next);
        route_delta(&old, &self.pane_sessions)
    }

    pub fn observe_spawn_failure(&mut self, connection_id: Uuid, pane_id: &str) -> WorkspaceDelta {
        if connection_id != self.connection_id || !self.pending_panes.remove(pane_id) {
            return WorkspaceDelta::default();
        }
        if self.pending_focus.as_deref() == Some(pane_id) {
            self.pending_focus = None;
        }
        let old = self.pane_sessions.clone();
        let mut next = old.clone();
        if self
            .snapshot
            .as_ref()
            .is_none_or(|screen| !screen.panes.contains_key(&PaneId::from(pane_id)))
        {
            next.remove(pane_id);
        }
        self.install_routes(next);
        route_delta(&old, &self.pane_sessions)
    }

    pub fn capture_drag(&self, pane: &str) -> Option<PaneDrag> {
        let screen = self.snapshot()?;
        let slot = screen.root.find_slot(&PaneId::from(pane))?;
        Some(PaneDrag {
            source_id: self.source_id,
            connection_id: self.connection_id,
            screen_id: self.screen_id().to_owned(),
            revision: screen.revision,
            pane: pane.to_owned(),
            session: self.identity_for(pane)?,
            source_slot: slot.id().to_string(),
            snapshot: self.snapshot.as_ref()?.clone(),
        })
    }

    /// No optimistic layout is installed. None is an intentional same-slot no-op.
    fn move_op(
        &self,
        drag: &PaneDrag,
        target: &str,
        placement: MovePlacement,
    ) -> io::Result<Option<ScreenOp>> {
        if self.pending_move.is_some() {
            return Err(invalid(
                "A pane move is awaiting its authoritative snapshot",
            ));
        }
        let screen = self
            .snapshot()
            .ok_or_else(|| invalid("screen snapshot not loaded"))?;
        if drag.source_id != self.source_id
            || drag.connection_id != self.connection_id
            || drag.screen_id != self.screen_id()
            || !same_layout(&drag.snapshot.root, &screen.root)
            || self.identity_for(&drag.pane).as_deref() != Some(drag.session.as_str())
        {
            return Err(invalid("Pane drag is stale; drag the tab again"));
        }
        let source = screen
            .root
            .find_slot(&PaneId::from(drag.pane.as_str()))
            .ok_or_else(|| invalid("dragged pane is no longer in the layout"))?;
        if source.id().as_str() != drag.source_slot {
            return Err(invalid("dragged pane changed slots"));
        }
        // An edge of the whole layout targets its root split, as the web
        // client's root drop zones do.
        let root_edge = placement != MovePlacement::Tab
            && screen.root.id().as_str() == target
            && matches!(screen.root, LayoutNode::Split { .. });
        if !root_edge
            && !matches!(
                screen.root.find_node(&NodeId::from(target)),
                Some(LayoutNode::Slot { .. })
            )
        {
            return Err(invalid("drop destination is no longer a slot"));
        }
        let LayoutNode::Slot { pane_ids, .. } = source else {
            unreachable!()
        };
        if source.id().as_str() == target
            && (placement == MovePlacement::Tab || pane_ids.len() == 1)
        {
            return Ok(None);
        }
        // Removing the source's only pane collapses a two-child root into the
        // remaining child before the service places the pane, so that child,
        // the new root, is the node to place it beside.
        let target = match &screen.root {
            LayoutNode::Split { children, .. }
                if root_edge
                    && pane_ids.len() == 1
                    && children.len() == 2
                    && children.iter().any(|child| child.id() == source.id()) =>
            {
                children
                    .iter()
                    .find(|child| child.id() != source.id())
                    .map_or(target, |child| child.id().as_str())
            }
            _ => target,
        };
        let source_resulting_sizes = if pane_ids.len() == 1 {
            screen
                .root
                .find_parent_info(source.id())
                .and_then(|parent| {
                    let LayoutNode::Split { sizes, .. } = screen.root.find_node(&parent.id)? else {
                        return None;
                    };
                    let mut remaining: Vec<_> = sizes
                        .iter()
                        .enumerate()
                        .filter_map(|(i, size)| (i != parent.index).then_some(*size))
                        .collect();
                    let total: f64 = remaining.iter().sum();
                    let equal = 1. / remaining.len().max(1) as f64;
                    for size in &mut remaining {
                        *size = if total > 0. { *size / total } else { equal };
                    }
                    Some(remaining)
                })
        } else {
            None
        };
        if let Some(sizes) = &source_resulting_sizes {
            if sizes.is_empty()
                || sizes.iter().any(|size| !size.is_finite() || *size < 0.)
                || (sizes.iter().sum::<f64>() - 1.).abs() > 0.01
            {
                return Err(invalid("source split has invalid proportions"));
            }
        }
        Ok(Some(ScreenOp::MovePane {
            pane_id: PaneId::from(drag.pane.as_str()),
            target_slot_id: (placement == MovePlacement::Tab).then(|| NodeId::from(target)),
            target_split_id: (placement != MovePlacement::Tab).then(|| NodeId::from(target)),
            direction: placement.direction(),
            source_resulting_sizes,
            resulting_sizes: None,
        }))
    }

    pub fn check_move(
        &self,
        drag: &PaneDrag,
        target: &str,
        placement: MovePlacement,
    ) -> io::Result<bool> {
        self.move_op(drag, target, placement).map(|op| op.is_some())
    }

    pub fn can_move(&self, drag: &PaneDrag, target: &str, placement: MovePlacement) -> bool {
        self.check_move(drag, target, placement).unwrap_or(false)
    }

    pub fn move_pane(
        &mut self,
        client: &Client,
        drag: PaneDrag,
        target: String,
        placement: MovePlacement,
    ) -> io::Result<bool> {
        let Some(op) = self.move_op(&drag, &target, placement)? else {
            return Ok(false);
        };
        // Confirmation looks for the pane beside the node the op names.
        let target = match &op {
            ScreenOp::MovePane {
                target_slot_id,
                target_split_id,
                ..
            } => target_split_id
                .as_ref()
                .or(target_slot_id.as_ref())
                .map_or(target, ToString::to_string),
            _ => target,
        };
        self.send_op(client, &op)?;
        self.maximized_slot = None;
        self.preview(&op);
        self.select_tab(&drag.pane);
        self.pending_move = Some(PendingMove {
            drag,
            target,
            placement,
            focus: true,
        });
        Ok(true)
    }

    pub fn reject_move(&mut self, connection: Uuid) {
        if connection == self.connection_id {
            self.pending_move = None;
            self.drop_preview();
        }
    }

    fn confirm_move(&mut self) {
        let Some(pending) = self.pending_move.as_ref() else {
            return;
        };
        let Some(screen) = self.server_snapshot() else {
            return;
        };
        if screen.revision <= pending.drag.revision {
            return;
        }
        if self.identity_for(&pending.drag.pane).as_deref() != Some(pending.drag.session.as_str()) {
            self.pending_move = None;
            return;
        }
        let Some(moved) = screen
            .root
            .find_slot(&PaneId::from(pending.drag.pane.as_str()))
        else {
            return;
        };
        let confirmed = if pending.placement == MovePlacement::Tab {
            moved.id().as_str() == pending.target
        } else {
            let moved_parent = screen.root.find_parent_info(moved.id());
            let target_parent = screen
                .root
                .find_parent_info(&NodeId::from(pending.target.as_str()));
            moved_parent.zip(target_parent).is_some_and(|(a, b)| {
                let before = matches!(pending.placement, MovePlacement::Left | MovePlacement::Above);
                let axis = if matches!(pending.placement, MovePlacement::Left | MovePlacement::Right) { Axis::Horizontal } else { Axis::Vertical };
                a.id == b.id && a.index == usize::from(!before) && b.index == usize::from(before)
                    && matches!(screen.root.find_node(&a.id), Some(LayoutNode::Split { axis: actual, children, .. }) if *actual == axis && children.len() == 2)
            })
        };
        if confirmed {
            let pane = pending.focus.then(|| pending.drag.pane.clone());
            self.pending_move = None;
            if let Some(pane) = pane {
                self.select_tab(&pane);
            }
        }
    }

    /// Leave the focus to the user when a move on its way is confirmed.
    fn cancel_move_focus(&mut self) {
        if let Some(pending) = &mut self.pending_move {
            pending.focus = false;
        }
    }

    pub fn split(&mut self, client: &Client, pane_id: &str, axis: Axis) -> io::Result<String> {
        self.split_at(client, pane_id, axis, None)
    }

    pub(super) fn split_at(
        &mut self,
        client: &Client,
        pane_id: &str,
        axis: Axis,
        cwd: Option<String>,
    ) -> io::Result<String> {
        if !self
            .snapshot()
            .is_some_and(|screen| screen.root.find_slot(&PaneId::from(pane_id)).is_some())
        {
            return Err(invalid("Splitting floating groups is not supported"));
        }
        self.admit_new_pane()?;
        let new_pane_id = Uuid::new_v4().to_string();
        let op = ScreenOp::SplitPane {
            pane_id: PaneId::from(pane_id),
            axis,
            new_pane_index: None,
            new_pane_id: Some(PaneId::from(new_pane_id.clone())),
            resulting_sizes: None,
            // Without a chosen folder the service decides. It has the
            // authoritative source CWD; a local snapshot may lag behind its
            // process metadata when this op is admitted.
            cwd,
            shell_profile_id: None,
        };
        self.pending_panes.insert(new_pane_id.clone());
        if let Err(error) = self.send_op(client, &op) {
            self.pending_panes.remove(&new_pane_id);
            return Err(error);
        }
        self.maximized_slot = None;
        self.pending_focus = Some(new_pane_id.clone());
        Ok(new_pane_id)
    }

    pub fn new_tab(&mut self, client: &Client, pane_id: &str) -> io::Result<String> {
        self.new_tab_with_profile(client, pane_id, None, None)
    }

    pub(super) fn new_tab_with_profile(
        &mut self,
        client: &Client,
        pane_id: &str,
        program: Option<&crate::shell_profiles::TabProgram>,
        cwd: Option<String>,
    ) -> io::Result<String> {
        use crate::shell_profiles::TabProgram;
        self.admit_new_pane()?;
        let (new_pane_id, op) = match program {
            Some(TabProgram::Agent { launch, new_pane }) => {
                let session = self
                    .session_for(pane_id)
                    .ok_or_else(|| invalid("agent launch source has gone"))?;
                let id = new_pane.to_string();
                let op = ScreenOp::NewAgentTab {
                    pane_id: pane_id.into(),
                    source_session_id: session.into(),
                    new_pane_id: id.clone().into(),
                    launch: *launch,
                };
                (id, op)
            }
            shell => {
                let shell_profile_id = if let Some(TabProgram::Shell(id)) = shell {
                    if id.is_empty() || id.len() > crate::shell_profiles::MAX_PROFILE_ID_BYTES {
                        return Err(invalid("shell profile identifier exceeds native limit"));
                    }
                    Some(id.clone())
                } else {
                    None
                };
                let id = Uuid::new_v4().to_string();
                let op = ScreenOp::NewTab {
                    pane_id: pane_id.into(),
                    new_pane_id: Some(id.clone().into()),
                    cwd,
                    shell_profile_id,
                };
                (id, op)
            }
        };
        self.pending_panes.insert(new_pane_id.clone());
        if let Err(error) = self.send_op(client, &op) {
            self.pending_panes.remove(&new_pane_id);
            return Err(error);
        }
        self.pending_focus = Some(new_pane_id.clone());
        Ok(new_pane_id)
    }

    /// Refill the last pane's empty screen under its existing ID and name.
    pub fn new_terminal(&mut self, client: &Client) -> io::Result<String> {
        self.admit_new_pane()?;
        if client.connection_id() != self.connection_id {
            return Err(invalid("workspace connection changed"));
        }
        if self
            .snapshot()
            .is_none_or(|screen| !screen.panes.is_empty())
        {
            return Err(invalid("screen is not empty"));
        }
        let pane_id = Uuid::new_v4().to_string();
        self.pending_panes.insert(pane_id.clone());
        if let Err(error) = client.submit_recreate_screen(self.screen_id(), &pane_id) {
            self.pending_panes.remove(&pane_id);
            return Err(error);
        }
        self.resync_pending = true;
        self.pending_focus = Some(pane_id.clone());
        self.pending_recreation = Some(pane_id.clone());
        Ok(pane_id)
    }

    pub fn close_pane(&mut self, client: &Client, pane_id: &str) -> io::Result<()> {
        self.send_op(
            client,
            &ScreenOp::ClosePane {
                pane_id: PaneId::from(pane_id),
                resulting_sizes: None,
            },
        )
    }

    pub fn resize_split(
        &mut self,
        client: &Client,
        node_id: &str,
        sizes: Vec<f64>,
    ) -> io::Result<()> {
        // A split of an unconfirmed move has no ID the service knows.
        if self
            .server_snapshot()
            .is_none_or(|screen| screen.root.find_node(&NodeId::from(node_id)).is_none())
        {
            return Err(invalid("split is not confirmed yet"));
        }
        let op = ScreenOp::ResizeSplit {
            node_id: NodeId::from(node_id),
            sizes: self.with_hidden_sizes(node_id, sizes),
        };
        self.send_op(client, &op)?;
        self.preview(&op);
        Ok(())
    }

    pub fn set_scratchpad(
        &mut self,
        client: &Client,
        session_id: &str,
        text: String,
        if_version: Option<u64>,
    ) -> io::Result<()> {
        self.send_op(
            client,
            &ScreenOp::SetScratchpad {
                session_id: SessionId::from(session_id),
                text,
                if_version,
            },
        )
    }

    fn send_op(&mut self, client: &Client, op: &ScreenOp) -> io::Result<()> {
        if client.connection_id() != self.connection_id {
            return Err(invalid("workspace connection changed"));
        }
        let screen = self
            .snapshot()
            .ok_or_else(|| invalid("screen snapshot not loaded"))?;
        mux::validate_screen_op(screen, op).map_err(io::Error::other)?;
        client.submit_screen_op(&self.ids.screen_id, op)?;
        self.resync_pending = true;
        Ok(())
    }

    fn flush_resync(&mut self, client: &Client) -> io::Result<()> {
        if self.resync_pending || self.metadata_pending {
            client.resync(self.screen_id())?;
            self.resync_pending = false;
            self.metadata_pending = false;
        }
        Ok(())
    }

    fn selections_to_sync(&self) -> Vec<(String, String)> {
        if !self.tab_selection_supported {
            return Vec::new();
        }
        let Some(screen) = self.snapshot() else {
            return Vec::new();
        };
        let mut selections = Vec::new();
        collect_selection_ops(
            &screen.root,
            &self.selected_tabs,
            &self.sent_tab_selections,
            &mut selections,
        );
        for floating in &screen.floating {
            collect_selection_ops(
                &floating.root,
                &self.selected_tabs,
                &self.sent_tab_selections,
                &mut selections,
            );
        }
        selections.retain(|(slot, pane)| self.compact_tabs.get(slot) != Some(pane));
        selections
    }

    fn reconcile_sent_tab_selections(&mut self, screen: &ScreenState) {
        self.sent_tab_selections.retain(|slot_id, sent| {
            let node_id = NodeId::from(slot_id.as_str());
            let node = std::iter::once(&screen.root)
                .chain(screen.floating.iter().map(|entry| &entry.root))
                .find_map(|root| root.find_node(&node_id));
            let Some(LayoutNode::Slot {
                pane_ids,
                active_pane_id,
                ..
            }) = node
            else {
                return false;
            };
            pane_ids.iter().any(|pane| pane.as_str() == sent.pane_id)
                && active_pane_id
                    .as_ref()
                    .is_none_or(|active| active.as_str() != sent.pane_id)
                && screen.revision <= sent.snapshot_revision
        });
    }

    fn admit_new_pane(&self) -> io::Result<()> {
        let pending_without_route = self
            .pending_panes
            .iter()
            .filter(|pane_id| !self.pane_sessions.contains_key(*pane_id))
            .count();
        if self.session_panes.len() + pending_without_route >= MAX_ATTACHMENTS {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "native workspace attachment limit reached",
            ));
        }
        Ok(())
    }

    fn install_routes(&mut self, routes: HashMap<String, String>) {
        self.session_panes = routes
            .iter()
            .map(|(pane, session)| (session.clone(), pane.clone()))
            .collect();
        self.pane_sessions = routes;
        self.ready_sessions
            .retain(|session, _| self.session_panes.contains_key(session));
    }

    fn reconcile_selection(&mut self) {
        self.reconcile_selection_since(None);
    }

    /// `last` is the state that the present one has replaced.
    fn reconcile_selection_since(&mut self, last: Option<&ScreenState>) {
        let Some(screen) = self.snapshot.clone() else {
            return;
        };
        let focused_slot = self.focused_pane.as_ref().and_then(|focused| {
            let mut tabs = self.selected_tabs.iter();
            let (slot, _) = tabs.find(|(_, shown)| *shown == focused)?;
            Some(slot.clone())
        });
        if let Some(last) = last {
            self.go_back(&screen, last);
        }
        let mut valid_slots = HashSet::new();
        reconcile_node(&screen.root, &mut self.selected_tabs, &mut valid_slots);
        for floating in &screen.floating {
            reconcile_node(&floating.root, &mut self.selected_tabs, &mut valid_slots);
        }
        self.selected_tabs
            .retain(|slot_id, _| valid_slots.contains(slot_id));
        self.compact_tabs
            .retain(|slot_id, _| valid_slots.contains(slot_id));
        if let Some(back) = self.minimized.follow(&screen) {
            if let Some(slot) = find_slot(&screen, back.as_str()) {
                self.selected_tabs
                    .insert(slot.id().to_string(), back.to_string());
            }
        }
        let open = self.minimized.open(&screen);
        // A group in sight shows one of its tabs that are.
        for group in open.groups() {
            reconcile_node(group, &mut self.selected_tabs, &mut valid_slots);
        }
        self.waiting.retain(|pane| {
            screen.panes.contains_key(&PaneId::from(pane.as_str()))
                && !self.selected_tabs.values().any(|shown| shown == pane)
        });
        // A view ends with its group, and once it hides nothing any more.
        if self
            .maximized_slot
            .as_ref()
            .is_some_and(|slot| !open.has_beside(slot))
        {
            self.maximized_slot = None;
        }
        let mut visible = Vec::new();
        let root = self
            .maximized_slot
            .as_ref()
            .and_then(|id| {
                let mut groups = open.groups().into_iter();
                groups.find(|group| group.id().as_str() == id)
            })
            .unwrap_or(open.root);
        collect_visible(root, &self.selected_tabs, &mut visible);
        if self.maximized_slot.is_none() {
            for floating in open.floating {
                collect_visible(&floating.root, &self.selected_tabs, &mut visible);
            }
        }
        if self
            .focused_pane
            .as_ref()
            .is_none_or(|pane| !visible.contains(pane))
        {
            // The keyboard stays in the group whose pane has gone.
            let shown = focused_slot.and_then(|slot| self.selected_tabs.get(&slot));
            self.focused_pane = shown
                .filter(|pane| visible.contains(pane))
                .cloned()
                .or_else(|| visible.into_iter().next());
        }
    }
}

// Compare only the canonical layout, allowing titles/activity and tab focus to
// advance without making an otherwise valid drag of a running shell stale.
fn same_layout(a: &LayoutNode, b: &LayoutNode) -> bool {
    same_structure(a, b) && same_sizes(a, b)
}

fn same_sizes(a: &LayoutNode, b: &LayoutNode) -> bool {
    match (a, b) {
        (
            LayoutNode::Split {
                sizes: az,
                children: ac,
                ..
            },
            LayoutNode::Split {
                sizes: bz,
                children: bc,
                ..
            },
        ) => az == bz && ac.iter().zip(bc).all(|(a, b)| same_sizes(a, b)),
        _ => true,
    }
}

/// The same nodes and tabs in the same places, whatever the split sizes.
fn same_structure(a: &LayoutNode, b: &LayoutNode) -> bool {
    match (a, b) {
        (
            LayoutNode::Slot {
                id: a,
                pane_ids: ap,
                ..
            },
            LayoutNode::Slot {
                id: b,
                pane_ids: bp,
                ..
            },
        ) => a == b && ap == bp,
        (
            LayoutNode::Split {
                id: a,
                axis: aa,
                children: ac,
                ..
            },
            LayoutNode::Split {
                id: b,
                axis: ba,
                children: bc,
                ..
            },
        ) => {
            a == b
                && aa == ba
                && ac.len() == bc.len()
                && ac.iter().zip(bc).all(|(a, b)| same_structure(a, b))
        }
        _ => false,
    }
}

fn find_node<'a>(screen: &'a ScreenState, id: &str) -> Option<&'a LayoutNode> {
    std::iter::once(&screen.root)
        .chain(screen.floating.iter().map(|entry| &entry.root))
        .find_map(|root| root.find_node(&NodeId::from(id)))
}
fn find_slot<'a>(screen: &'a ScreenState, pane_id: &str) -> Option<&'a LayoutNode> {
    let pane_id = PaneId::from(pane_id);
    std::iter::once(&screen.root)
        .chain(screen.floating.iter().map(|entry| &entry.root))
        .find_map(|root| root.find_slot(&pane_id))
}

fn collect_selection_ops(
    node: &LayoutNode,
    selected: &HashMap<String, String>,
    sent: &HashMap<String, SentTabSelection>,
    result: &mut Vec<(String, String)>,
) {
    match node {
        LayoutNode::Slot {
            id,
            pane_ids,
            active_pane_id,
        } if pane_ids.len() >= 2 => {
            let chosen = selected
                .get(id.as_str())
                .filter(|pane| pane_ids.iter().any(|id| id.as_str() == pane.as_str()))
                .map(String::as_str)
                .or_else(|| {
                    active_pane_id
                        .as_ref()
                        .filter(|pane| pane_ids.contains(pane))
                        .map(PaneId::as_str)
                })
                .or_else(|| pane_ids.first().map(PaneId::as_str));
            let known = sent
                .get(id.as_str())
                .map(|selection| selection.pane_id.as_str())
                .or_else(|| active_pane_id.as_ref().map(PaneId::as_str));
            if let Some(chosen) = chosen.filter(|chosen| Some(*chosen) != known) {
                result.push((id.to_string(), chosen.to_owned()));
            }
        }
        LayoutNode::Split { children, .. } => {
            for child in children {
                collect_selection_ops(child, selected, sent, result);
            }
        }
        LayoutNode::Slot { .. } => {}
    }
}

fn collect_visible(
    node: &LayoutNode,
    selected: &HashMap<String, String>,
    visible: &mut Vec<String>,
) {
    match node {
        LayoutNode::Slot {
            id,
            pane_ids,
            active_pane_id,
        } => {
            let chosen = selected
                .get(id.as_str())
                .filter(|pane| pane_ids.iter().any(|id| id.as_str() == pane.as_str()))
                .map(String::as_str)
                .or_else(|| {
                    active_pane_id
                        .as_ref()
                        .filter(|pane| pane_ids.contains(pane))
                        .map(PaneId::as_str)
                })
                .or_else(|| pane_ids.first().map(PaneId::as_str));
            if let Some(pane) = chosen {
                visible.push(pane.to_owned());
            }
        }
        LayoutNode::Split { children, .. } => {
            for child in children {
                collect_visible(child, selected, visible);
            }
        }
    }
}

fn reconcile_node(
    node: &LayoutNode,
    selected: &mut HashMap<String, String>,
    valid_slots: &mut HashSet<String>,
) {
    match node {
        LayoutNode::Slot {
            id,
            pane_ids,
            active_pane_id,
        } => {
            valid_slots.insert(id.to_string());
            if selected
                .get(id.as_str())
                .is_none_or(|pane| !pane_ids.iter().any(|id| id.as_str() == pane))
            {
                if let Some(pane) = active_pane_id
                    .as_ref()
                    .filter(|pane| pane_ids.contains(pane))
                    .or_else(|| pane_ids.first())
                {
                    selected.insert(id.to_string(), pane.to_string());
                } else {
                    selected.remove(id.as_str());
                }
            }
        }
        LayoutNode::Split { children, .. } => {
            for child in children {
                reconcile_node(child, selected, valid_slots);
            }
        }
    }
}

fn routes(map: &HashMap<String, String>) -> Vec<SessionRoute> {
    map.iter()
        .map(|(pane_id, session_id)| SessionRoute {
            pane_id: pane_id.clone(),
            session_id: session_id.clone(),
        })
        .collect()
}

fn route_delta(old: &HashMap<String, String>, next: &HashMap<String, String>) -> WorkspaceDelta {
    WorkspaceDelta {
        added: routes(next)
            .into_iter()
            .filter(|route| old.get(&route.pane_id) != Some(&route.session_id))
            .collect(),
        removed: routes(old)
            .into_iter()
            .filter(|route| next.get(&route.pane_id) != Some(&route.session_id))
            .collect(),
        ..WorkspaceDelta::default()
    }
}

#[cfg(all(test, not(target_os = "windows")))]
mod tests {
    use super::*;
    use crate::{EmbeddedService, Event};
    use std::time::Duration;

    fn drag_workspace() -> ScreenModel {
        let mut model = ScreenModel::new(
            ScreenIds {
                screen_id: "screen".into(),
                pane_id: "a".into(),
            },
            Uuid::new_v4(),
        );
        let event = serde_json::json!({"type":"mux.screen_snapshot", "screen": {
            "id":"screen", "revision":1,
            "root":{"type":"split","id":"root","axis":"horizontal","sizes":[0.2,0.3,0.5],"children":[
                {"type":"slot","id":"slot-a","paneIds":["a"]},
                {"type":"slot","id":"slot-b","paneIds":["b"]},
                {"type":"slot","id":"slot-c","paneIds":["c"]}]},
            "panes":{"a":{"id":"a","sessionId":"sa"},"b":{"id":"b","sessionId":"sb"},"c":{"id":"c","sessionId":"sc"}},
            "sessions":{"sa":{"id":"sa","status":"running"},"sb":{"id":"sb","status":"running"},"sc":{"id":"sc","status":"running"}}
        }});
        model.apply_snapshot(model.connection_id, &event).unwrap();
        model
    }

    fn apply_screen(model: &mut ScreenModel, screen: ScreenState) -> WorkspaceDelta {
        model
            .apply_snapshot(
                model.connection_id,
                &serde_json::json!({"type":"mux.screen_snapshot","screen":screen}),
            )
            .unwrap()
    }

    fn sizes(model: &ScreenModel) -> Vec<f64> {
        match &model.snapshot().unwrap().root {
            LayoutNode::Split { sizes, .. } => sizes.clone(),
            _ => panic!("root split"),
        }
    }

    #[test]
    fn unconfirmed_resize_survives_older_snapshots_until_the_service_has_it() {
        let mut model = drag_workspace();
        let server = model.snapshot().unwrap().clone();
        let resize = |sizes: [f64; 3]| ScreenOp::ResizeSplit {
            node_id: NodeId::from("root"),
            sizes: sizes.to_vec(),
        };
        model.preview(&resize([0.3, 0.2, 0.5]));
        model.preview(&resize([0.4, 0.1, 0.5]));
        assert_eq!(sizes(&model), [0.4, 0.1, 0.5]);
        assert!(same_layout(
            &model.server_snapshot().unwrap().root,
            &server.root
        ));
        // The service answers the first resize while the second is under way.
        let (mut first, _) = mux::reduce_screen(server.clone(), resize([0.3, 0.2, 0.5])).unwrap();
        first.revision = 2;
        apply_screen(&mut model, first.clone());
        assert_eq!(sizes(&model), [0.4, 0.1, 0.5]);
        let (mut second, _) = mux::reduce_screen(first, resize([0.4, 0.1, 0.5])).unwrap();
        second.revision = 3;
        apply_screen(&mut model, second);
        assert_eq!(sizes(&model), [0.4, 0.1, 0.5]);
        assert!(model.preview.is_none());
    }

    #[test]
    fn unconfirmed_move_shows_at_once_and_yields_to_the_service() {
        let mut model = drag_workspace();
        let server = model.snapshot().unwrap().clone();
        let op = ScreenOp::MovePane {
            pane_id: PaneId::from("c"),
            target_slot_id: Some(NodeId::from("slot-a")),
            target_split_id: None,
            direction: None,
            source_resulting_sizes: Some(vec![0.4, 0.6]),
            resulting_sizes: None,
        };
        let tabs = |model: &ScreenModel| match model
            .snapshot()
            .unwrap()
            .root
            .find_node(&NodeId::from("slot-a"))
        {
            Some(LayoutNode::Slot { pane_ids, .. }) => pane_ids.len(),
            _ => 0,
        };
        model.preview(&op);
        assert_eq!(tabs(&model), 2);
        assert_eq!(model.snapshot().unwrap().revision, server.revision);
        // An unrelated change of the service keeps the move on screen.
        let mut titled = server.clone();
        titled.revision = 2;
        apply_screen(&mut model, titled);
        assert_eq!(tabs(&model), 2);
        // Rejected: the service's layout is back.
        assert!(model.drop_preview());
        assert_eq!(tabs(&model), 1);
        // Confirmed: the service's own layout replaces the preview.
        model.preview(&op);
        let (mut moved, _) = mux::reduce_screen(server, op).unwrap();
        moved.revision = 3;
        apply_screen(&mut model, moved.clone());
        assert!(model.preview.is_none());
        assert!(same_layout(&model.snapshot().unwrap().root, &moved.root));
    }

    #[test]
    fn pane_drag_rejects_changed_structure_or_route_but_allows_metadata() {
        let mut model = drag_workspace();
        let drag = model.capture_drag("c").unwrap();
        assert!(model.can_move(&drag, "slot-a", MovePlacement::Tab));
        let mut metadata = model.snapshot().unwrap().clone();
        metadata.revision += 1;
        metadata.panes.get_mut(&PaneId::from("c")).unwrap().title = Some("busy shell".into());
        apply_screen(&mut model, metadata);
        assert!(model.can_move(&drag, "slot-a", MovePlacement::Tab));
        assert!(model.check_move(&drag, "gone", MovePlacement::Tab).is_err());
        model.pane_sessions.insert("c".into(), "replacement".into());
        assert!(!model.can_move(&drag, "slot-a", MovePlacement::Tab));
        model.pane_sessions.insert("c".into(), "sc".into());
        let mut resized = model.snapshot().unwrap().clone();
        resized.revision += 1;
        if let LayoutNode::Split { sizes, .. } = &mut resized.root {
            *sizes = vec![0.3, 0.2, 0.5];
        }
        apply_screen(&mut model, resized);
        assert!(!model.can_move(&drag, "slot-a", MovePlacement::Tab));
        let fresh = model.capture_drag("c").unwrap();
        let same_screen = model.snapshot().unwrap().clone();
        model.reset_connection(Uuid::new_v4());
        apply_screen(&mut model, same_screen);
        assert!(!model.can_move(&fresh, "slot-a", MovePlacement::Tab));
    }

    #[test]
    fn layout_edge_moves_place_the_pane_beside_the_whole_layout() {
        // Three groups side by side: the bottom edge spans all of them.
        let model = drag_workspace();
        let drag = model.capture_drag("c").unwrap();
        assert!(model.move_op(&drag, "root", MovePlacement::Tab).is_err());
        let op = model
            .move_op(&drag, "root", MovePlacement::Below)
            .unwrap()
            .unwrap();
        assert!(matches!(
            &op,
            ScreenOp::MovePane { target_split_id: Some(target), target_slot_id: None, .. }
                if target.as_str() == "root"
        ));
        let (moved, _) = mux::reduce_screen(model.snapshot().unwrap().clone(), op).unwrap();
        let LayoutNode::Split { axis, children, .. } = &moved.root else {
            panic!("the layout gains a root split");
        };
        assert_eq!(*axis, Axis::Vertical);
        assert!(matches!(&children[0], LayoutNode::Split { children: row, .. } if row.len() == 2));
        assert!(
            matches!(&children[1], LayoutNode::Slot { pane_ids, .. } if pane_ids[0].as_str() == "c")
        );

        // Two groups: removing the dragged one makes the other the root, so the
        // pane is placed beside that group and the move is confirmed there.
        let mut model = ScreenModel::new(
            ScreenIds {
                screen_id: "screen".into(),
                pane_id: "a".into(),
            },
            Uuid::new_v4(),
        );
        let event = serde_json::json!({"type":"mux.screen_snapshot", "screen": {
            "id":"screen", "revision":1,
            "root":{"type":"split","id":"root","axis":"horizontal","sizes":[0.5,0.5],"children":[
                {"type":"slot","id":"slot-a","paneIds":["a"]},
                {"type":"slot","id":"slot-c","paneIds":["c"]}]},
            "panes":{"a":{"id":"a","sessionId":"sa"},"c":{"id":"c","sessionId":"sc"}},
            "sessions":{"sa":{"id":"sa","status":"running"},"sc":{"id":"sc","status":"running"}}
        }});
        model.apply_snapshot(model.connection_id, &event).unwrap();
        let drag = model.capture_drag("c").unwrap();
        let op = model
            .move_op(&drag, "root", MovePlacement::Below)
            .unwrap()
            .unwrap();
        assert!(matches!(
            &op,
            ScreenOp::MovePane { target_split_id: Some(target), .. } if target.as_str() == "slot-a"
        ));
        let (mut moved, _) = mux::reduce_screen(model.snapshot().unwrap().clone(), op).unwrap();
        assert!(
            matches!(&moved.root, LayoutNode::Split { axis: Axis::Vertical, children, .. } if children.len() == 2)
        );
        model.pending_move = Some(PendingMove {
            drag,
            target: "slot-a".into(),
            placement: MovePlacement::Below,
            focus: true,
        });
        moved.revision += 1;
        apply_screen(&mut model, moved);
        assert!(model.pending_move.is_none());
        assert_eq!(model.focused_pane(), Some("c"));
    }

    #[test]
    fn pane_move_keeps_proportions_and_selects_only_confirmed_placement() {
        let mut model = drag_workspace();
        let drag = model.capture_drag("c").unwrap();
        assert!(model
            .move_op(&drag, "slot-c", MovePlacement::Tab)
            .unwrap()
            .is_none());
        assert!(model
            .move_op(&drag, "slot-c", MovePlacement::Left)
            .unwrap()
            .is_none());
        let op = model
            .move_op(&drag, "slot-a", MovePlacement::Tab)
            .unwrap()
            .unwrap();
        match &op {
            ScreenOp::MovePane {
                source_resulting_sizes: Some(sizes),
                ..
            } => assert_eq!(sizes, &vec![0.4, 0.6]),
            _ => panic!("source proportions are required"),
        }
        model.pending_move = Some(PendingMove {
            drag,
            target: "slot-a".into(),
            placement: MovePlacement::Tab,
            focus: true,
        });
        let mut earlier = model.snapshot().unwrap().clone();
        earlier.revision += 1; // An unrelated metadata snapshot is not a move acknowledgement.
        apply_screen(&mut model, earlier);
        assert!(model.pending_move.is_some());
        assert_eq!(model.focused_pane(), Some("a"));
        let (next, effects) = mux::reduce_screen(model.snapshot().unwrap().clone(), op).unwrap();
        assert!(effects.is_empty());
        let delta = apply_screen(&mut model, next);
        assert!(delta.added.is_empty() && delta.removed.is_empty());
        assert_eq!(model.focused_pane(), Some("c"));
        assert_eq!(model.session_for("c"), Some("sc"));
        assert!(model.pending_move.is_none());
        let same_slot = model.capture_drag("c").unwrap();
        assert!(model.can_move(&same_slot, "slot-a", MovePlacement::Below));
        model.pending_move = Some(PendingMove {
            drag: same_slot,
            target: "slot-a".into(),
            placement: MovePlacement::Below,
            focus: true,
        });
        model.reject_move(Uuid::new_v4());
        assert!(model.pending_move.is_some());
        model.reject_move(model.connection_id);
        assert!(model.pending_move.is_none());
    }

    #[test]
    fn all_four_edges_confirm_without_session_effects_and_user_focus_cancels_deferred_focus() {
        for placement in [
            MovePlacement::Left,
            MovePlacement::Right,
            MovePlacement::Above,
            MovePlacement::Below,
        ] {
            let mut model = drag_workspace();
            let drag = model.capture_drag("c").unwrap();
            let op = model.move_op(&drag, "slot-a", placement).unwrap().unwrap();
            model.pending_move = Some(PendingMove {
                drag: drag.clone(),
                target: "slot-a".into(),
                placement,
                focus: true,
            });
            let (next, effects) =
                mux::reduce_screen(model.snapshot().unwrap().clone(), op).unwrap();
            assert!(effects.is_empty());
            apply_screen(&mut model, next);
            assert_eq!(model.focused_pane(), Some("c"));
            assert!(model.pending_move.is_none());
            model.pending_move = Some(PendingMove {
                drag,
                target: "slot-a".into(),
                placement,
                focus: true,
            });
            // It still keeps the next move waiting for its answer.
            let waits = |model: &ScreenModel| {
                let pending = model.pending_move.as_ref();
                pending.is_some_and(|pending| !pending.focus)
            };
            let mut maximized = model.clone();
            assert!(maximized.toggle_maximize_focused() && waits(&maximized));
            let mut minimized = model.clone();
            let slot = minimized.focused_slot_id().unwrap().to_owned();
            assert!(minimized.minimize(&slot, "c") && waits(&minimized));
            let mut confirmed = minimized.snapshot().unwrap().clone();
            confirmed.revision += 1;
            apply_screen(&mut minimized, confirmed);
            assert!(minimized.pending_move.is_none() && minimized.is_minimized(&slot));
            model.select_tab("b");
            assert!(model.pending_move.is_none());
        }
    }

    #[test]
    fn pending_spawns_count_toward_attachment_capacity_without_double_counting_routes() {
        let connection_id = Uuid::new_v4();
        let mut workspace = ScreenModel::new(
            ScreenIds {
                screen_id: "screen".into(),
                pane_id: "first".into(),
            },
            connection_id,
        );
        let mut routes = HashMap::from([("first".into(), "session-first".into())]);
        for index in 1..MAX_ATTACHMENTS - 1 {
            routes.insert(format!("pane-{index}"), format!("session-{index}"));
        }
        workspace.install_routes(routes);
        assert!(
            workspace.admit_new_pane().is_ok(),
            "first pending pane already has a route"
        );
        workspace.pending_panes.insert("not-yet-spawned".into());
        assert_eq!(
            workspace.admit_new_pane().unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );
        workspace.observe_spawn_failure(connection_id, "not-yet-spawned");
        assert!(
            workspace.admit_new_pane().is_ok(),
            "a rejected spawn releases its slot"
        );
    }

    #[test]
    fn earlier_snapshot_keeps_pending_focus_until_new_pane_is_confirmed() {
        let connection_id = Uuid::new_v4();
        let mut workspace = ScreenModel::new(
            ScreenIds {
                screen_id: "screen".into(),
                pane_id: "first".into(),
            },
            connection_id,
        );
        workspace.pending_focus = Some("next".into());
        let first = serde_json::json!({
            "type":"mux.screen_snapshot",
            "screen":{"id":"screen","revision":1,"root":{"type":"slot","id":"root","paneIds":["first"]},
                "panes":{"first":{"id":"first"}},"sessions":{}}
        });
        workspace.apply_snapshot(connection_id, &first).unwrap();
        assert_eq!(workspace.pending_focus.as_deref(), Some("next"));
        assert_eq!(workspace.focused_pane(), Some("first"));
        let confirmed = serde_json::json!({
            "type":"mux.screen_snapshot",
            "screen":{"id":"screen","revision":2,"root":{"type":"slot","id":"root","paneIds":["first","next"]},
                "panes":{"first":{"id":"first"},"next":{"id":"next"}},"sessions":{}}
        });
        workspace.apply_snapshot(connection_id, &confirmed).unwrap();
        assert_eq!(workspace.focused_pane(), Some("next"));
        assert!(workspace.pending_focus.is_none());
        assert_eq!(
            workspace.selected_pane(&workspace.snapshot().unwrap().root),
            Some("next")
        );
    }

    #[test]
    fn a_new_tab_leaves_its_group_aside_where_it_was_put_since() {
        let mut model = drag_workspace();
        model.pending_focus = Some("new".into());
        assert!(model.minimize("slot-a", "a"));
        let mut next = serde_json::json!({"type":"mux.screen_snapshot",
            "screen":model.snapshot().unwrap()});
        next["screen"]["revision"] = 2.into();
        next["screen"]["root"]["children"][0]["paneIds"] = serde_json::json!(["a", "new"]);
        next["screen"]["panes"]["new"] = serde_json::json!({"id":"new"});
        model.apply_snapshot(model.connection_id, &next).unwrap();
        assert!(model.is_minimized("slot-a") && model.pending_focus.is_none());
        assert_eq!(model.focused_pane(), Some("b"));
    }

    #[test]
    fn closing_focused_split_falls_back_to_visible_selected_tab() {
        let connection_id = Uuid::new_v4();
        let mut workspace = ScreenModel::new(
            ScreenIds {
                screen_id: "screen".into(),
                pane_id: "a".into(),
            },
            connection_id,
        );
        let before = serde_json::json!({
            "type":"mux.screen_snapshot",
            "screen":{"id":"screen","revision":1,
                "root":{"type":"split","id":"split","axis":"horizontal","sizes":[0.5,0.5],"children":[
                    {"type":"slot","id":"left","paneIds":["a","b"]},
                    {"type":"slot","id":"right","paneIds":["c"]}
                ]},
                "panes":{"a":{"id":"a"},"b":{"id":"b"},"c":{"id":"c"}},"sessions":{}}
        });
        workspace.apply_snapshot(connection_id, &before).unwrap();
        assert!(workspace.select_tab("b"));
        assert!(workspace.focus_pane("c"));
        let after = serde_json::json!({
            "type":"mux.screen_snapshot",
            "screen":{"id":"screen","revision":2,
                "root":{"type":"slot","id":"left","paneIds":["a","b"]},
                "panes":{"a":{"id":"a"},"b":{"id":"b"}},"sessions":{}}
        });
        workspace.apply_snapshot(connection_id, &after).unwrap();
        assert_eq!(workspace.focused_pane(), Some("b"));
        assert_eq!(
            workspace.selected_pane(&workspace.snapshot().unwrap().root),
            Some("b")
        );
    }

    #[test]
    fn tab_sync_requires_capability_and_skips_already_known_selection() {
        let connection_id = Uuid::new_v4();
        let mut workspace = ScreenModel::new(
            ScreenIds {
                screen_id: "screen".into(),
                pane_id: "a".into(),
            },
            connection_id,
        );
        let snapshot = serde_json::json!({
            "type":"mux.screen_snapshot",
            "screen":{"id":"screen","revision":1,
                "root":{"type":"slot","id":"root","paneIds":["a","b"],"activePaneId":"a"},
                "panes":{"a":{"id":"a"},"b":{"id":"b"}},"sessions":{}}
        });
        workspace.apply_snapshot(connection_id, &snapshot).unwrap();
        workspace.select_tab("b");
        assert!(workspace.selections_to_sync().is_empty());
        workspace.set_tab_selection_supported(true);
        assert_eq!(
            workspace.selections_to_sync(),
            vec![("root".into(), "b".into())]
        );
        workspace.sent_tab_selections.insert(
            "root".into(),
            SentTabSelection {
                pane_id: "b".into(),
                snapshot_revision: 1,
            },
        );
        assert!(workspace.selections_to_sync().is_empty());
        workspace.select_tab("a");
        assert_eq!(
            workspace.selections_to_sync(),
            vec![("root".into(), "a".into())]
        );
        workspace.set_tab_selection_supported(false);
        assert!(workspace.selections_to_sync().is_empty());
        assert!(workspace.sent_tab_selections.is_empty());
    }

    async fn next(client: &mut Client, workspace: &mut ScreenModel) -> Event {
        workspace.flush_resync(client).expect("screen resync");
        let event = tokio::time::timeout(Duration::from_secs(10), client.next_event())
            .await
            .expect("native event before timeout")
            .expect("valid native event")
            .expect("open native stream");
        if let Some(value) = event.json() {
            let delta = match value["type"].as_str() {
                Some("mux.screen_snapshot") => workspace
                    .apply_snapshot(event.connection_id, value)
                    .expect("typed snapshot"),
                Some("mux.pane_spawned") => workspace.observe_spawn(
                    event.connection_id,
                    value["paneId"].as_str().expect("pane ID"),
                    value["sessionId"].as_str().expect("session ID"),
                ),
                Some("mux.op_failed") => {
                    if let Some(pane_id) = value["paneId"].as_str() {
                        workspace.observe_spawn_failure(event.connection_id, pane_id)
                    } else {
                        WorkspaceDelta::default()
                    }
                }
                Some("attached") => {
                    workspace.observe_attached(
                        event.connection_id,
                        value["sessionId"].as_str().expect("attached session"),
                    );
                    WorkspaceDelta::default()
                }
                _ => WorkspaceDelta::default(),
            };
            for route in delta.added {
                client.attach(&route.session_id).expect("attach route");
            }
        }
        event
    }

    async fn until(
        client: &mut Client,
        workspace: &mut ScreenModel,
        mut done: impl FnMut(&ScreenModel) -> bool,
    ) {
        tokio::time::timeout(Duration::from_secs(10), async {
            while !done(workspace) {
                next(client, workspace).await;
            }
        })
        .await
        .expect("workspace update before timeout");
    }

    #[tokio::test]
    async fn real_service_inherits_current_cwd_after_client_snapshot_lags() {
        fn source_cwd<'a>(model: &'a ScreenModel, pane: &str) -> Option<&'a str> {
            model.snapshot().and_then(|screen| {
                screen
                    .panes
                    .get(&PaneId::from(pane))
                    .and_then(|pane| pane.cwd.as_deref())
            })
        }
        if !splitty_core::pty::testing::pty_available() {
            return;
        }
        let (runtime, path) = crate::appearance::local::tests::fixture();
        *runtime.state.shell_profiles.write().unwrap() = serde_json::from_value(
            serde_json::json!({"defaultProfileId":"test-sh", "profiles":[{
                "id":"test-sh", "name":"Test shell", "command":"/bin/sh", "args":[],
                "enabled":true, "available":true, "target":"local", "source":"custom"
            }]}),
        )
        .unwrap();
        let store = runtime.state.mux_store.clone();
        let service = EmbeddedService::from_runtime(runtime);
        let cwd_a = path.join("cwd-a");
        let cwd_b = path.join("cwd-b");
        std::fs::create_dir_all(&cwd_a).unwrap();
        std::fs::create_dir_all(&cwd_b).unwrap();
        let a = cwd_a.to_string_lossy().into_owned();
        let b = cwd_b.to_string_lossy().into_owned();

        let mut client = service.connect().await.unwrap();
        loop {
            let event = tokio::time::timeout(Duration::from_secs(10), client.next_event())
                .await
                .unwrap()
                .unwrap()
                .unwrap();
            if event
                .json()
                .is_some_and(|json| json["type"] == "mux.welcome")
            {
                break;
            }
        }
        client.activity(true).unwrap();
        let ids = client.create_screen("CWD inheritance").unwrap();
        let source_pane = ids.pane_id.clone();
        let screen_id = splitty_core::ids::ScreenId::from(ids.screen_id.as_str());
        let mut workspace = ScreenModel::new(ids, client.connection_id());
        until(&mut client, &mut workspace, |model| {
            model.session_for(&source_pane).is_some()
        })
        .await;
        let source_session =
            splitty_core::ids::SessionId::from(workspace.session_for(&source_pane).unwrap());
        let set_cwd = |cwd: &str| {
            store
                .dispatch(mux::Op::UpdateSessionMetadata {
                    title_process: None,
                    session_id: source_session.clone(),
                    display_title: "test shell".into(),
                    cwd: cwd.into(),
                    shell_cwd: Some(cwd.into()),
                    busy: false,
                    exited: false,
                    exit_code: None,
                    close: false,
                })
                .unwrap();
        };
        set_cwd(&a);
        client.resync(workspace.screen_id()).unwrap();
        until(&mut client, &mut workspace, |model| {
            source_cwd(model, &source_pane) == Some(a.as_str())
        })
        .await;
        set_cwd(&b);
        assert_eq!(source_cwd(&workspace, &source_pane), Some(a.as_str()));
        assert_eq!(
            store
                .get_screen(&screen_id)
                .unwrap()
                .sessions
                .get(&source_session)
                .unwrap()
                .cwd
                .as_deref(),
            Some(b.as_str())
        );

        // Admit both operations before consuming a newer screen snapshot.
        let split_pane = workspace
            .split(&client, &source_pane, Axis::Horizontal)
            .unwrap();
        let tab_pane = workspace.new_tab(&client, &source_pane).unwrap();
        assert_eq!(source_cwd(&workspace, &source_pane), Some(a.as_str()));
        until(&mut client, &mut workspace, |model| {
            model.session_for(&split_pane).is_some() && model.session_for(&tab_pane).is_some()
        })
        .await;
        let screen = store.get_screen(&screen_id).unwrap();
        for pane in [&split_pane, &tab_pane] {
            let session = screen.panes[&PaneId::from(pane.as_str())]
                .session_id
                .as_ref()
                .unwrap();
            assert_eq!(screen.sessions[session].cwd.as_deref(), Some(b.as_str()));
            assert_eq!(
                screen.sessions[session].shell_profile_id.as_deref(),
                Some("test-sh")
            );
        }

        drop(client);
        service.close().await.unwrap();
        std::fs::remove_dir_all(path).unwrap();
    }

    #[tokio::test]
    async fn real_service_keeps_distinct_session_routes_through_split_tab_resize_and_close() {
        if !splitty_core::pty::testing::pty_available() {
            return;
        }
        let service = EmbeddedService::isolated();
        let mut client = service.connect().await.expect("embedded connection");
        loop {
            let event = tokio::time::timeout(Duration::from_secs(10), client.next_event())
                .await
                .expect("welcome timeout")
                .expect("welcome read")
                .expect("open stream");
            if event
                .json()
                .is_some_and(|value| value["type"] == "mux.welcome")
            {
                break;
            }
        }
        client.activity(true).expect("take activity");
        let ids = client
            .create_screen("Native workspace test")
            .expect("screen");
        let first_pane = ids.pane_id.clone();
        let mut workspace = ScreenModel::new(ids, client.connection_id());
        until(&mut client, &mut workspace, |workspace| {
            workspace.snapshot().is_some() && workspace.session_for(&first_pane).is_some()
        })
        .await;
        let first_session = workspace.session_for(&first_pane).unwrap().to_owned();
        let second_pane = workspace
            .split(&client, &first_pane, Axis::Horizontal)
            .expect("split operation");
        until(&mut client, &mut workspace, |workspace| {
            workspace.snapshot().is_some_and(|screen| {
                screen
                    .panes
                    .contains_key(&PaneId::from(second_pane.as_str()))
            }) && workspace.session_for(&second_pane).is_some()
        })
        .await;
        let second_session = workspace.session_for(&second_pane).unwrap().to_owned();
        assert_ne!(first_session, second_session);
        assert_eq!(
            workspace.session_for(&first_pane),
            Some(first_session.as_str())
        );
        let split_id = workspace.snapshot().unwrap().root.id().to_string();
        let third_pane = workspace.new_tab(&client, &second_pane).expect("new tab");
        until(&mut client, &mut workspace, |workspace| {
            workspace.snapshot().is_some_and(|screen| {
                screen
                    .panes
                    .contains_key(&PaneId::from(third_pane.as_str()))
            }) && workspace.session_for(&third_pane).is_some()
        })
        .await;
        let third_session = workspace.session_for(&third_pane).unwrap().to_owned();
        assert_ne!(third_session, second_session);
        assert_eq!(workspace.focused_pane(), Some(third_pane.as_str()));
        let slot = workspace
            .snapshot()
            .unwrap()
            .root
            .find_slot(&PaneId::from(second_pane.as_str()))
            .unwrap();
        assert_eq!(workspace.selected_pane(slot), Some(third_pane.as_str()));
        assert!(workspace.select_tab(&second_pane));
        let slot = workspace
            .snapshot()
            .unwrap()
            .root
            .find_slot(&PaneId::from(second_pane.as_str()))
            .unwrap();
        assert_eq!(workspace.selected_pane(slot), Some(second_pane.as_str()));
        workspace.set_tab_selection_supported(true);
        workspace
            .sync_selected_tabs(&client)
            .expect("persist selected tab");
        until(&mut client, &mut workspace, |workspace| {
            workspace
                .snapshot()
                .and_then(|screen| screen.root.find_slot(&PaneId::from(second_pane.as_str())))
                .is_some_and(|slot| {
                    matches!(slot, LayoutNode::Slot { active_pane_id: Some(active), .. } if active.as_str() == second_pane)
                })
        })
        .await;
        assert_eq!(workspace.focused_pane(), Some(second_pane.as_str()));

        workspace
            .resize_split(&client, &split_id, vec![0.3, 0.7])
            .expect("resize operation");
        until(&mut client, &mut workspace, |workspace| {
            matches!(&workspace.snapshot().unwrap().root, LayoutNode::Split { sizes, .. } if sizes == &vec![0.3, 0.7])
        })
        .await;
        assert_eq!(workspace.focused_pane(), Some(second_pane.as_str()));
        // Two steps go beyond each other before the service has the first.
        let wider = SizeChange::Group {
            slot: workspace.focused_slot_id().unwrap().to_owned(),
            axis: Axis::Horizontal,
            share: 0.1,
        };
        for _ in 0..2 {
            workspace.change_sizes(&client, &wider).unwrap();
        }
        until(&mut client, &mut workspace, |workspace| {
            matches!(&workspace.server_snapshot().unwrap().root, LayoutNode::Split { sizes, .. } if (sizes[1] - 0.9).abs() < 1e-9)
        })
        .await;
        client
            .resync(workspace.screen_id())
            .expect("repeat snapshot");
        let repeated = loop {
            let event = next(&mut client, &mut workspace).await;
            if event
                .json()
                .is_some_and(|value| value["type"] == "mux.screen_snapshot")
            {
                break event;
            }
        };
        let delta = workspace
            .apply_snapshot(repeated.connection_id, repeated.json().unwrap())
            .expect("repeat typed snapshot");
        assert!(delta.added.is_empty() && delta.removed.is_empty());

        until(&mut client, &mut workspace, |workspace| {
            [&first_session, &second_session, &third_session]
                .iter()
                .all(|session| workspace.session_ready(session))
        })
        .await;
        for (session, marker) in [
            (&first_session, "ROUTE_FIRST"),
            (&second_session, "ROUTE_SECOND"),
            (&third_session, "ROUTE_THIRD"),
        ] {
            client
                .input(session, &format!("printf '{marker}\\n'\n"))
                .expect("session input");
        }
        let mut output = HashMap::<String, Vec<u8>>::new();
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let event = next(&mut client, &mut workspace).await;
                if let Some(chunk) = event.output() {
                    if let Some(pane) = workspace.pane_for(chunk.session_id) {
                        output
                            .entry(pane.to_owned())
                            .or_default()
                            .extend_from_slice(chunk.bytes);
                    }
                }
                if [
                    (&first_pane, b"ROUTE_FIRST".as_slice()),
                    (&second_pane, b"ROUTE_SECOND".as_slice()),
                    (&third_pane, b"ROUTE_THIRD".as_slice()),
                ]
                .iter()
                .all(|(pane, marker)| {
                    output.get(*pane).is_some_and(|bytes| {
                        bytes.windows(marker.len()).any(|part| part == *marker)
                    })
                }) {
                    break;
                }
            }
        })
        .await
        .expect("distinct output markers");
        assert_eq!(
            workspace.pane_for(&first_session),
            Some(first_pane.as_str())
        );
        assert_eq!(
            workspace.pane_for(&second_session),
            Some(second_pane.as_str())
        );
        assert_eq!(
            workspace.pane_for(&third_session),
            Some(third_pane.as_str())
        );

        // Moving a real terminal changes only its layout: attachment, shell and
        // pane-to-session route remain stable through stack and edge placement.
        let moved = workspace
            .split(&client, &second_pane, Axis::Horizontal)
            .expect("extra real terminal");
        until(&mut client, &mut workspace, |w| {
            w.session_for(&moved).is_some()
                && w.snapshot().is_some_and(|screen| {
                    screen
                        .root
                        .find_slot(&PaneId::from(moved.as_str()))
                        .is_some()
                })
        })
        .await;
        let moved_session = workspace.session_for(&moved).unwrap().to_owned();
        let root = workspace.snapshot().unwrap().root.id().to_string();
        workspace
            .resize_split(&client, &root, vec![0.2, 0.3, 0.5])
            .unwrap();
        until(&mut client, &mut workspace, |w| matches!(&w.snapshot().unwrap().root,LayoutNode::Split{sizes,..} if sizes == &vec![0.2,0.3,0.5])).await;
        let target = workspace
            .snapshot()
            .unwrap()
            .root
            .find_slot(&PaneId::from(first_pane.as_str()))
            .unwrap()
            .id()
            .to_string();
        let drag = workspace.capture_drag(&moved).unwrap();
        workspace
            .move_pane(&client, drag, target.clone(), MovePlacement::Tab)
            .expect("move into existing stack");
        until(&mut client, &mut workspace, |w| w.pending_move.is_none()).await;
        assert_eq!(workspace.focused_pane(), Some(moved.as_str()));
        assert!(
            matches!(&workspace.snapshot().unwrap().root,LayoutNode::Split{sizes,..} if sizes == &vec![0.4,0.6])
        );
        for placement in [MovePlacement::Above, MovePlacement::Tab] {
            let drag = workspace.capture_drag(&moved).unwrap();
            workspace
                .move_pane(&client, drag, target.clone(), placement)
                .expect("move own tab at edge and return");
            until(&mut client, &mut workspace, |w| w.pending_move.is_none()).await;
            assert_eq!(workspace.session_for(&moved), Some(moved_session.as_str()));
            assert_eq!(workspace.focused_pane(), Some(moved.as_str()));
        }
        until(&mut client, &mut workspace, |w| {
            w.session_ready(&moved_session)
        })
        .await;
        client
            .input(&moved_session, "printf 'MOVED_TERMINAL_ALIVE\\n'\n")
            .unwrap();
        let mut moved_output = Vec::new();
        tokio::time::timeout(Duration::from_secs(10), async {
            while !moved_output
                .windows(b"MOVED_TERMINAL_ALIVE".len())
                .any(|part| part == b"MOVED_TERMINAL_ALIVE")
            {
                let event = next(&mut client, &mut workspace).await;
                if let Some(chunk) = event
                    .output()
                    .filter(|chunk| chunk.session_id == moved_session)
                {
                    moved_output.extend_from_slice(chunk.bytes);
                }
            }
        })
        .await
        .expect("moved session continues receiving input");
        workspace.close_pane(&client, &moved).unwrap();
        until(&mut client, &mut workspace, |w| {
            w.session_for(&moved).is_none()
        })
        .await;

        workspace
            .close_pane(&client, &third_pane)
            .expect("close tab");
        until(&mut client, &mut workspace, |workspace| {
            workspace.snapshot().is_some_and(|screen| {
                !screen
                    .panes
                    .contains_key(&PaneId::from(third_pane.as_str()))
            })
        })
        .await;
        assert_eq!(workspace.pane_for(&third_session), None);
        assert_eq!(
            workspace.session_for(&first_pane),
            Some(first_session.as_str())
        );
        assert_eq!(
            workspace.session_for(&second_pane),
            Some(second_session.as_str())
        );
        workspace
            .close_pane(&client, &second_pane)
            .expect("close split pane");
        until(&mut client, &mut workspace, |workspace| {
            workspace.snapshot().is_some_and(|screen| {
                !screen
                    .panes
                    .contains_key(&PaneId::from(second_pane.as_str()))
            })
        })
        .await;
        workspace
            .close_pane(&client, &first_pane)
            .expect("close final pane");
        // The service removes a Screen with its last pane (workspace-model,
        // Closing a Pane): its catalog no longer lists it.
        let old_screen_id = workspace.screen_id().to_owned();
        client.request_workspace().expect("catalog request");
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let event = next(&mut client, &mut workspace).await;
                if let Some(catalog) = event
                    .json()
                    .filter(|value| value["type"] == "mux.workspace_snapshot")
                {
                    let listed = catalog["screens"]
                        .as_array()
                        .expect("screens")
                        .iter()
                        .any(|screen| screen["id"] == old_screen_id.as_str());
                    assert!(!listed, "the emptied Screen left the catalog");
                    break;
                }
            }
        })
        .await
        .expect("catalog before timeout");
        // A service of an earlier version keeps the Screen without panes and
        // reports it so; a new terminal then fills it under the same ID.
        let mut emptied = serde_json::to_value(workspace.snapshot().expect("snapshot")).unwrap();
        emptied["revision"] = (emptied["revision"].as_u64().unwrap() + 1).into();
        emptied["panes"] = serde_json::json!({});
        emptied["sessions"] = serde_json::json!({});
        emptied["root"] = serde_json::json!({"type": "slot", "id": "root", "paneIds": []});
        workspace
            .apply_snapshot(
                client.connection_id(),
                &serde_json::json!({"type": "mux.screen_snapshot", "screen": emptied}),
            )
            .expect("empty snapshot");
        assert!(workspace.snapshot().unwrap().panes.is_empty());
        let restored_pane = workspace
            .new_terminal(&client)
            .expect("refill empty screen");
        until(&mut client, &mut workspace, |workspace| {
            workspace.snapshot().is_some_and(|screen| {
                screen
                    .panes
                    .contains_key(&PaneId::from(restored_pane.as_str()))
            }) && workspace.session_for(&restored_pane).is_some()
        })
        .await;
        assert_eq!(workspace.screen_id(), old_screen_id);
        assert_eq!(workspace.focused_pane(), Some(restored_pane.as_str()));
        let old_connection = client.connection_id();
        let revoked = workspace.reset_connection(Uuid::new_v4());
        assert_eq!(revoked.removed.len(), 1);
        assert_eq!(workspace.pane_for(&first_session), None);
        assert!(workspace
            .observe_spawn(old_connection, &first_pane, &first_session)
            .added
            .is_empty());
        client.finish().await.expect("finish connection");
        service.close().await.expect("close owned service");
    }
}
