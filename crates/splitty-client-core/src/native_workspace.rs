//! Own the local service and route workspace intents on one ordered connection.
mod capability_gate;
mod editor_uri;
mod editors;
mod ended;
mod files;
mod handoff;
mod host_catalog;
mod outbox;
mod presence;
mod remembered;
mod remote;
mod shares;
mod source;
mod ssh_prompts;
mod viewers;
pub use crate::connection::{SnapshotPart, MAX_PTY_COLS, MAX_PTY_ROWS};
use crate::{
    appearance::{AppearanceSnapshot, ColorScheme, DrawerVisibilityResult},
    hub::{
        HostDirectorySnapshot, HostDirectoryState, HostManagementAction, HostManagementOutcome,
        HostManagementRequest, HostManagementResult, HubClient, HubEvent, HubUpdate,
    },
    ports::{
        ForwardOutcome, ForwardRequest, ForwardResult, ForwardSnapshot, PortsClient, PortsEvent,
    },
    shell_profiles::ShellProfilesSnapshot,
    templates::{TemplateApiRequest, TemplateApiResult},
    workspace::{
        Axis, CloseImpact, ClosePlan, CloseTarget, FloatBounds, FloatingActionOutcome,
        FloatingActionResult, FloatingTarget, GroupActionTarget, GroupDrag, HostActionTarget,
        HostUpdatePlan, MaximizeTarget, MovePlacement, PaneActionTarget, PaneDrag,
        PlacementOutcome, ScreenKey, ScreenTransferOutcome, ScreenTransferResult,
        ScreenTransferTarget, SizeChange, SourceToken, SourceWorkspace, TabStep,
        TemplateApplyChoice, TemplateApplyOutcome, TemplateApplyPlan, TemplateApplyResult,
        TerminalToken, WindowId, WindowWorkspace, WorkspaceRefresh,
    },
    zoom::{ZoomAction, ZoomResult},
    Event,
};
pub use editor_uri::{local_editor_uri, remote_editor_uri, HandoffEditor};
pub use editors::{
    preferred_editor, AppEditor, EditorOutcome, EditorRequest, EditorSettings, EditorUpdate,
    PathKind,
};
pub use files::{
    download_dir, download_name, file_route, quote_path, wsl_file, FileRoute, FileUpdate,
    StoreItem, WslFile,
};
pub use handoff::{HandoffAction, HandoffState};
use outbox::{publish, publish_model, publish_routed, publish_to, Outbox};
pub use presence::{
    PtySize, SizePolicy, WindowPresence, WindowPresenceCell, WindowPresences, ACTIVITY_INTERVAL,
};
use splitty_core::protocol::capability;
use splitty_core::protocol::message_type::MessageType;
pub use ssh_prompts::SshPrompt;
use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread,
};
use tokio::sync::mpsc;
pub use viewers::{
    AnnotationOp, ChangesData, FolderData, ReviewAnswered, ViewerAnchors, ViewerContent,
    ViewerReviewed, ViewerUpdate,
};

/// One immutable intent captured on its assigned source connection.
pub struct Command {
    /// The window that sent it.
    window: WindowId,
    source: Option<SourceToken>,
    kind: CommandKind,
}
impl Command {
    pub fn new(source: SourceToken, kind: CommandKind) -> Self {
        Self {
            window: WindowId::FIRST,
            source: Some(source),
            kind,
        }
    }
    /// Startup close is channel-owned until the first workspace is discovered.
    pub fn close(plan: ClosePlan, confirmed: bool) -> Self {
        Self {
            window: WindowId::FIRST,
            source: plan.source_token(),
            kind: CommandKind::RequestClose { plan, confirmed },
        }
    }
    /// The same command, as window `window` sends it.
    pub fn in_window(mut self, window: WindowId) -> Self {
        self.window = window;
        self
    }
    pub fn window(&self) -> WindowId {
        self.window
    }
    pub fn source_token(&self) -> Option<SourceToken> {
        self.source
    }
    pub fn kind(&self) -> &CommandKind {
        &self.kind
    }
    fn validate_source(&self, current: SourceToken) -> std::io::Result<()> {
        let startup = self.source.is_none()
            && matches!(&self.kind, CommandKind::RequestClose { plan, .. }
                if plan.source_token().is_none() && plan.target == CloseTarget::Window);
        if !startup && self.source != Some(current) {
            return Err(crate::connection::invalid(
                "Command belongs to another source connection",
            ));
        }
        let captured = match &self.kind {
            CommandKind::Input { route, .. }
            | CommandKind::ResizePane { route, .. }
            | CommandKind::TakeOverSize { route }
            | CommandKind::Focus { route, .. } => Some(route.source_token()),
            CommandKind::RequestClose { plan, .. } => plan.source_token(),
            CommandKind::ApplyTemplate { plan, .. } => Some(plan.source_token()),
            CommandKind::FloatPane { source, .. } | CommandKind::TransferPane { source, .. } => {
                Some(source.source_token())
            }
            CommandKind::DockFloat { target, .. } | CommandKind::MoveFloat { target, .. } => {
                Some(target.source_token())
            }
            CommandKind::PlaceTab { drag, .. } | CommandKind::MovePane { drag, .. } => {
                Some(drag.source_token())
            }
            CommandKind::MoveGroup { drag, .. } => Some(drag.source_token()),
            CommandKind::TransferGroup { source, .. } => Some(source.source_token()),
            _ => self.source,
        };
        if captured != self.source {
            return Err(crate::connection::invalid(
                "Captured target belongs to another source connection",
            ));
        }
        Ok(())
    }
}

/// What a new window holds when it opens.
pub enum WindowStart {
    /// Nothing; it offers to create a Screen.
    Empty,
    /// One new local Screen.
    NewScreen,
    /// A Screen another window holds, which moves to the new window.
    Screen(ScreenKey),
    /// Several Screens, as a whole group of a window; the first is shown.
    Screens(Vec<ScreenKey>),
}

pub enum CommandKind {
    /// Add window `window`, which the application opened, to the client, also
    /// when the window that asked for it closed meanwhile. Nothing reaches a
    /// server but the creation of its first Screen, where it starts with one.
    OpenWindow {
        window: WindowId,
        presence: WindowPresenceCell,
        start: WindowStart,
    },
    /// Remove the sending window. Its Screens go to the window that was
    /// active last among the others, which keeps the Screen it shows; no
    /// server hears of it. The last window closes with the application.
    CloseWindow,
    /// Hand an opened Screen to window `target` and show it there. No
    /// server hears of it but through the sizes its panes have there.
    MoveScreenToWindow {
        screen: ScreenKey,
        target: WindowId,
    },
    /// Hand several opened Screens to window `target` in one step, as the
    /// whole group of a host or the local one; the first is shown there.
    MoveScreensToWindow {
        screens: Vec<ScreenKey>,
        target: WindowId,
    },
    RequestHostUpdate {
        request_id: uuid::Uuid,
        target: HostActionTarget,
    },
    ConfirmHostUpdate {
        plan: Arc<HostUpdatePlan>,
    },
    DismissHostUpdate {
        request_id: uuid::Uuid,
    },
    RefreshBackendVersion,
    Handoff(HandoffAction),
    ManageForward {
        request_id: uuid::Uuid,
        request: ForwardRequest,
    },
    RefreshForwards,
    ManagePortCatalog {
        request_id: uuid::Uuid,
        port: u16,
        name: Option<String>,
    },
    /// Share a local port with a host, or stop, remember or forget a share.
    ManageShare {
        request: crate::hub::ShareRequest,
    },
    RefreshShares,
    /// Answer an SSH question of the local service; `None` cancels it.
    AnswerSshPrompt {
        id: String,
        answer: Option<String>,
    },
    /// Show a text, as a terminal's selection, in a viewer pane to the right
    /// of the terminal it came from.
    OpenTextViewer {
        screen: String,
        pane: String,
        title: String,
        text: String,
        cwd: Option<String>,
    },
    /// Show the web page at an address of the pane's machine, or elsewhere, in
    /// a pane beside or in front of this one.
    OpenPage {
        screen: String,
        pane: String,
        address: crate::external_links::WebUrl,
    },
    /// Review the working tree of this terminal on its own service.
    OpenDiff {
        screen: String,
        pane: String,
        directory: String,
    },
    /// Show a file of the pane's machine, by its absolute path, in a pane in
    /// front of this one or beside its other documents.
    OpenFile {
        new_tab: bool,
        screen: String,
        pane: String,
        path: String,
    },
    /// Change the annotations of a viewer pane.
    Annotate {
        screen: String,
        pane: String,
        op: AnnotationOp,
    },
    /// Answer the process that waits for a review of a viewer pane.
    AnswerReview {
        screen: String,
        pane: String,
        wait_id: String,
        verdict: crate::annotations::Verdict,
        review: Option<String>,
    },
    /// Read the document of a viewer pane, of several pictures the one at this
    /// place, unless it still is `if_version`.
    ReadViewer {
        browse: Option<crate::document::FolderRead>,
        html_assets: Option<crate::document::HtmlAssets>,
        media: Option<Box<crate::document::MediaPosition>>,
        pane: String,
        picture: usize,
        if_version: Option<String>,
    },
    /// Ask what the pane's file or folder changed since the last commit,
    /// unless the answer still is `if_version`.
    ReadChanges {
        pane: String,
        read: crate::document::ChangesRead,
        if_version: Option<String>,
    },
    /// Write what the user has saved. The answer is a `ViewerWritten`.
    WriteViewer(crate::document::ViewerWrite),
    /// Ask the pane's server for the anchors of its annotations.
    AnchorViewer {
        pane: String,
    },
    /// Ask the pane's server for its review, answered under `token`; with a
    /// verdict, as the answer to a waiting process.
    ReviewViewer {
        pane: String,
        token: u64,
        verdict: Option<crate::annotations::Verdict>,
        changed_during_wait: bool,
    },
    CancelForwardOpen {
        request_id: uuid::Uuid,
    },
    ManageHost {
        request_id: uuid::Uuid,
        request: HostManagementRequest,
    },
    WithdrawHostConnect {
        request_id: uuid::Uuid,
    },
    ReleaseHostBrowsing,

    ConnectHost {
        target: String,
    },
    RetryHost {
        target: HostActionTarget,
    },
    CancelHost {
        target: HostActionTarget,
    },
    ReleaseHostBrowse {
        target: HostActionTarget,
    },
    /// Take a host out of the window. Its Screens keep running and stay
    /// remembered for the next connection.
    CloseHost {
        target: HostActionTarget,
    },
    CreateRemoteScreen {
        request: crate::workspace::RemoteScreenCreateRequest,
    },
    OpenRemoteScreen {
        screen: ScreenKey,
    },
    /// Open the listed Screens that their host still has, and show the first.
    OpenRemoteScreens {
        screens: Vec<ScreenKey>,
    },
    DetachRemoteScreen {
        screen: ScreenKey,
    },
    RefreshHostDirectory {
        connection: uuid::Uuid,
    },
    TemplateApi {
        connection: uuid::Uuid,
        request_id: uuid::Uuid,
        request: TemplateApiRequest,
    },
    ApplyTemplate {
        plan: Arc<TemplateApplyPlan>,
        choice: TemplateApplyChoice,
        replace_confirmed: bool,
    },
    /// Ask this source's service what closing `scope` ends; the answer is
    /// [`Update::CloseAssessed`] with the same request ID.
    AssessClose {
        request_id: u64,
        scope: splitty_core::mux::CloseScope,
    },
    /// Read a Screen of this source as a template draft. The draft belongs
    /// to `owner`, the local connection that keeps templates.
    ExtractTemplate {
        owner: uuid::Uuid,
        request_id: uuid::Uuid,
        screen: String,
        name: String,
        root: String,
    },
    FloatPane {
        request_id: uuid::Uuid,
        source: PaneActionTarget,
    },
    DockFloat {
        request_id: uuid::Uuid,
        target: FloatingTarget,
    },
    MoveFloat {
        request_id: uuid::Uuid,
        target: FloatingTarget,
        bounds: FloatBounds,
    },
    TransferPane {
        request_id: uuid::Uuid,
        source: PaneActionTarget,
        target: ScreenTransferTarget,
    },
    /// A whole tab group to another Screen of its server
    /// (`tab-group-transfer-v1`); answered like `TransferPane`.
    TransferGroup {
        request_id: uuid::Uuid,
        source: GroupActionTarget,
        target: ScreenTransferTarget,
    },
    Zoom {
        connection: uuid::Uuid,
        request_id: uuid::Uuid,
        action: ZoomAction,
    },
    SetColorScheme {
        connection: uuid::Uuid,
        scheme: ColorScheme,
    },
    UpdateSettings {
        connection: uuid::Uuid,
        request_id: uuid::Uuid,
        edit: crate::settings::SettingsEdit,
    },
    SetDrawerVisibility {
        connection: uuid::Uuid,
        request_id: uuid::Uuid,
        pinned: bool,
    },
    /// A new local Screen, named by its service when the name is `None`.
    CreateScreen(Option<String>),
    SwitchScreen(ScreenKey),
    MoveScreen {
        screen: ScreenKey,
        before: Option<ScreenKey>,
    },
    CycleScreen {
        step: TabStep,
    },
    RenameScreen {
        screen: String,
        connection: uuid::Uuid,
        name: String,
    },
    /// Save a scratchpad; with `if_version` only while the service still has
    /// that version (`session-scratchpad`, Concurrent Edits).
    SetScratchpad {
        screen: String,
        connection: uuid::Uuid,
        session: String,
        text: String,
        if_version: Option<u64>,
    },
    Split {
        screen: ScreenKey,
        pane: String,
        axis: Axis,
    },
    Tab {
        screen: ScreenKey,
        pane: String,
    },
    TabInFolder {
        screen: ScreenKey,
        pane: String,
        directory: String,
    },
    ProfileTab {
        connection: uuid::Uuid,
        screen: String,
        pane: String,
        session: String,
        program: crate::shell_profiles::TabProgram,
    },
    NewTerminal {
        screen: String,
        connection: uuid::Uuid,
    },
    /// Show the focused pane alone, or the layout again
    /// (`WindowWorkspace::set_compact`).
    SetCompact(bool),
    /// Put a group of the shown Screen aside, or one of its tabs. Going to one
    /// of the tabs brings it back.
    Minimize {
        screen: String,
        connection: uuid::Uuid,
        slot: String,
        /// A tab of the group when it was asked for.
        pane: String,
        /// Only this tab, and not its group.
        alone: bool,
    },
    /// Show a group of the shown Screen alone, or everything again.
    SetMaximized {
        screen: String,
        connection: uuid::Uuid,
        target: Option<MaximizeTarget>,
    },
    PlaceTab {
        drag: PaneDrag,
        target: String,
        before: Option<String>,
    },
    CycleTab {
        connection: uuid::Uuid,
        screen: String,
        slot: String,
        step: TabStep,
    },
    CycleTabInSlot {
        connection: uuid::Uuid,
        screen: String,
        slot: String,
        step: TabStep,
    },
    MovePane {
        drag: PaneDrag,
        target: String,
        placement: MovePlacement,
    },
    /// Move a whole tab group of the root layout beside `target` or, with
    /// `MovePlacement::Tab`, into group `target` before tab `before`.
    MoveGroup {
        drag: GroupDrag,
        target: String,
        placement: MovePlacement,
        before: Option<String>,
    },
    RequestClose {
        plan: ClosePlan,
        confirmed: bool,
    },
    ResizeSplit {
        screen: ScreenKey,
        node: String,
        sizes: Vec<f64>,
    },
    /// From the sizes that the Screen has once this is carried out.
    ChangeSizes {
        screen: ScreenKey,
        change: SizeChange,
    },
    Select {
        screen: ScreenKey,
        pane: String,
    },
    Focus {
        screen: ScreenKey,
        route: TerminalToken,
    },
    Input {
        route: TerminalToken,
        bytes: Vec<u8>,
    },
    /// Store pasted images and files on this source's server.
    /// `directory` names an existing absolute directory of the pane's server
    /// for the files; without it they go to temporary storage.
    StoreFiles {
        directory: Option<String>,
        request_id: uuid::Uuid,
        items: Vec<StoreItem>,
        /// Dropped files go only to a server that can cancel an upload.
        dropped: bool,
    },
    /// Stop a store request; files already stored stay.
    CancelFileStore {
        request_id: uuid::Uuid,
    },
    /// Save or decline a file a pane's process offered.
    AnswerFileOffer {
        offer_id: String,
        save: bool,
    },
    /// Tell the service what became of an editor request.
    AnswerEditorRequest {
        request_id: String,
        outcome: EditorOutcome,
    },
    ResizePane {
        route: TerminalToken,
        screen: ScreenKey,
        route_generation: u64,
        cols: u16,
        rows: u16,
    },
    Visible {
        screen: Option<ScreenKey>,
        route_generation: u64,
        panes: Vec<String>,
    },
    /// Make the PTY of the route's session, and every other one of its
    /// server, follow this window's sizes (`activity` with `takeover`).
    TakeOverSize {
        route: TerminalToken,
    },
}
pub enum Update {
    Handoff(HandoffState),
    HandoffNotice(String),
    /// An update for a window other than the first. The worker writes one
    /// ordered stream for all windows; an update outside this variant is the
    /// first window's.
    ForWindow {
        window: WindowId,
        update: Box<Update>,
    },
    /// The worker removed the window after [`CommandKind::CloseWindow`]; what
    /// it held is in another window's next model. Or it refused the window of a
    /// [`CommandKind::OpenWindow`], which held nothing.
    WindowClosed {
        window: WindowId,
    },
    /// A Screen this window asked to show is held by window `window`.
    ScreenElsewhere {
        screen: ScreenKey,
        window: WindowId,
    },
    RemoteScreenCreateRejected {
        owner: SourceToken,
        source: SourceToken,
        request_id: uuid::Uuid,
        reason: String,
    },
    HostUpdatePrepared(Arc<HostUpdatePlan>),
    HostUpdateRejected {
        owner: SourceToken,
        request_id: uuid::Uuid,
        reason: String,
    },
    Forwards(Arc<ForwardSnapshot>),
    Forward(ForwardResult),
    PortCatalogResult {
        source: SourceToken,
        request_id: uuid::Uuid,
        error: Option<String>,
    },
    HostManagement(HostManagementResult),
    HostDirectory(HubUpdate),
    RememberedScreens(Arc<crate::hub::RememberedScreens>),
    /// The local ports shared with hosts, as the local service has them.
    Shares(Arc<crate::hub::SharesSnapshot>),
    /// The SSH questions the local service waits on, in full, whenever they
    /// change; empty once they cannot be read any more.
    SshPrompts(Arc<Vec<SshPrompt>>),
    /// Something typed met a connection that has just ended.
    InputRefused {
        source: SourceToken,
    },
    /// The answer to a `ReadViewer`.
    Viewer(ViewerUpdate),
    /// The answer to a `WriteViewer`. None comes where the connection ends
    /// before it: then nobody knows whether the file was written.
    ViewerWritten(crate::document::ViewerWritten),
    /// The answer to an `AnswerReview`.
    ReviewAnswered(ReviewAnswered),
    /// The answer to an `AnchorViewer`.
    ViewerAnchors(ViewerAnchors),
    /// The answer to a `ReviewViewer`.
    ViewerReview(ViewerReviewed),
    /// A pane's process asks to open a path in the user's editor.
    Editor(EditorUpdate),
    /// A host reconnected at start did not come up; its Screens stay remembered.
    HostReconnectFailed {
        target: String,
    },
    TemplateApi(TemplateApiResult),
    TemplateApply(TemplateApplyResult),
    FloatingAction(FloatingActionResult),
    ScreenTransfer(ScreenTransferResult),
    Zoom(ZoomResult),
    SettingsWrite(crate::local_service::SettingsWriteResult),
    SettingsReconciled(crate::local_service::SettingsReconciled),
    NotificationSettings {
        owner: SourceToken,
        read: crate::local_service::NotificationSettingsRead,
    },
    DrawerVisibility(DrawerVisibilityResult),
    ShellProfiles(Arc<ShellProfilesSnapshot>),
    ShellProfilesError {
        connection: uuid::Uuid,
        reason: String,
    },
    Appearance(Arc<AppearanceSnapshot>),
    AppearanceError {
        connection: uuid::Uuid,
        reason: String,
    },
    Files(FileUpdate),
    Workspace(Box<WindowWorkspace>),
    Event {
        source: SourceToken,
        event: Box<Event>,
    },
    Attached {
        source: SourceToken,
        session: String,
    },
    /// A session's PTY size changed, as its server's policy set it. Sent
    /// before the output written at that size.
    PtySize {
        source: SourceToken,
        session: String,
        size: PtySize,
    },
    Status(String),
    /// A command was not sent: the server of its Screen did not announce the
    /// capability it needs (`capability_gate`). Shown as the window's status,
    /// for a host's Screen as well.
    ServerOutdated(String),
    /// The phase the start of the local backend entered; the window shows
    /// it until its workspace arrives.
    Startup(crate::owned_service::StartupPhase),
    /// The local service could not start, with the reason. Where a window shows
    /// its workspace already, that says why the service has ended.
    LocalServiceFailed(String),
    CloseSubmitted {
        request_id: u64,
        source: Option<SourceToken>,
    },
    CloseRejected {
        source: Option<SourceToken>,
        request_id: u64,
        reason: String,
    },
    /// The service's answer to [`CommandKind::AssessClose`].
    CloseAssessed {
        source: SourceToken,
        request_id: u64,
        impact: CloseImpact,
    },
    CloseSettled {
        source: Option<SourceToken>,
        request_id: u64,
    },
    WindowCloseApproved {
        request_id: u64,
        source: Option<SourceToken>,
    },
}

fn validate_command_target(model: &SourceWorkspace, command: &CommandKind) -> std::io::Result<()> {
    match command {
        CommandKind::Split { screen, pane, .. }
        | CommandKind::Tab { screen, pane }
        | CommandKind::TabInFolder { screen, pane, .. }
        | CommandKind::Select { screen, pane } => {
            model.validate_shown_key(screen)?;
            if model.screen_for(pane) != Some(screen.screen_id()) {
                return Err(crate::connection::invalid(
                    "Pane no longer belongs to the captured Screen",
                ));
            }
        }
        // The divider leads its split in this window, so a resize is not
        // bound to a revision: the split and its children decide.
        CommandKind::ResizeSplit { screen, .. } | CommandKind::ChangeSizes { screen, .. } => {
            model.validate_shown_key(screen)?;
        }
        _ => {}
    }
    Ok(())
}

/// What is left of a command whose connection has just ended. What a window
/// sends by itself goes out again on the next one.
fn outdated_command(
    source: Option<SourceToken>,
    command: &CommandKind,
    reason: String,
) -> Option<Update> {
    match command {
        CommandKind::Input { route, .. } => Some(Update::InputRefused {
            source: route.source_token(),
        }),
        CommandKind::ResizePane { .. }
        | CommandKind::TakeOverSize { .. }
        | CommandKind::Visible { .. }
        | CommandKind::Focus { .. }
        | CommandKind::ReadViewer { .. }
        | CommandKind::ReadChanges { .. }
        | CommandKind::AnchorViewer { .. } => None,
        _ => Some(rejected_command(source, command, reason)),
    }
}

fn rejected_command(source: Option<SourceToken>, command: &CommandKind, reason: String) -> Update {
    match command {
        CommandKind::ManagePortCatalog { request_id, .. } if source.is_some() => {
            Update::PortCatalogResult {
                source: source.expect("captured source"),
                request_id: *request_id,
                error: Some(reason),
            }
        }
        CommandKind::CreateRemoteScreen { request } => Update::RemoteScreenCreateRejected {
            owner: request.target().local_owner(),
            source: request.source(),
            request_id: request.request_id(),
            reason,
        },
        CommandKind::RequestHostUpdate { request_id, target } => Update::HostUpdateRejected {
            owner: target.local_owner(),
            request_id: *request_id,
            reason,
        },
        CommandKind::ConfirmHostUpdate { plan } => Update::HostUpdateRejected {
            owner: plan.owner(),
            request_id: plan.request_id(),
            reason,
        },
        CommandKind::ManageForward {
            request_id,
            request,
        } if source.is_some() => Update::Forward(ForwardResult::new(
            source.expect("captured owner"),
            *request_id,
            request,
            ForwardOutcome::Rejected,
            Some(reason),
        )),
        CommandKind::ManageHost {
            request_id,
            request,
        } if source.is_some() => Update::HostManagement(HostManagementResult::new(
            source.expect("captured owner"),
            *request_id,
            request,
            HostManagementOutcome::Rejected,
            Some(reason),
        )),
        CommandKind::RequestClose { plan, .. } => Update::CloseRejected {
            source,
            request_id: plan.request_id,
            reason,
        },
        CommandKind::TemplateApi {
            connection,
            request_id,
            ..
        } => Update::TemplateApi(TemplateApiResult::rejected(
            *connection,
            *request_id,
            reason,
        )),
        CommandKind::ExtractTemplate {
            owner, request_id, ..
        } => Update::TemplateApi(TemplateApiResult::rejected(*owner, *request_id, reason)),
        CommandKind::WriteViewer(write) if source.is_some() => {
            Update::ViewerWritten(crate::document::ViewerWritten {
                source: source.expect("captured owner"),
                pane: write.pane.clone(),
                id: write.id,
                result: Err(crate::document::WriteFailed::not_sent(reason)),
            })
        }
        CommandKind::AssessClose { request_id, .. } if source.is_some() => Update::CloseAssessed {
            source: source.expect("captured owner"),
            request_id: *request_id,
            impact: CloseImpact::Unknown,
        },
        CommandKind::ApplyTemplate { plan, .. } => Update::TemplateApply(TemplateApplyResult {
            connection_id: plan.connection_id(),
            request_id: plan.request_id(),
            outcome: TemplateApplyOutcome::Rejected { reason },
        }),
        CommandKind::FloatPane { request_id, source } => {
            Update::FloatingAction(FloatingActionResult {
                connection_id: source.connection_id,
                request_id: *request_id,
                outcome: FloatingActionOutcome::Rejected(reason),
            })
        }
        CommandKind::DockFloat { request_id, target }
        | CommandKind::MoveFloat {
            request_id, target, ..
        } => Update::FloatingAction(FloatingActionResult {
            connection_id: target.connection_id(),
            request_id: *request_id,
            outcome: FloatingActionOutcome::Rejected(reason),
        }),
        CommandKind::TransferPane {
            request_id, source, ..
        } => Update::ScreenTransfer(ScreenTransferResult {
            connection_id: source.connection_id,
            request_id: *request_id,
            outcome: ScreenTransferOutcome::Rejected(reason),
        }),
        CommandKind::TransferGroup {
            request_id, source, ..
        } => Update::ScreenTransfer(ScreenTransferResult {
            connection_id: source.shown.connection_id,
            request_id: *request_id,
            outcome: ScreenTransferOutcome::Rejected(reason),
        }),
        CommandKind::Zoom {
            connection,
            request_id,
            ..
        } => Update::Zoom(ZoomResult::rejected(*connection, *request_id, reason)),
        CommandKind::UpdateSettings {
            connection,
            request_id,
            edit,
        } => Update::SettingsWrite(crate::local_service::SettingsWriteResult::rejected(
            *connection,
            *request_id,
            edit.field(),
            reason,
        )),
        CommandKind::SetDrawerVisibility {
            connection,
            request_id,
            ..
        } => Update::DrawerVisibility(DrawerVisibilityResult::rejected(
            *connection,
            *request_id,
            reason,
        )),
        CommandKind::SetColorScheme { connection, .. } => Update::AppearanceError {
            connection: *connection,
            reason,
        },
        _ => Update::Status(reason),
    }
}
pub struct Worker {
    pub stop: Arc<AtomicBool>,
    fails: Arc<AtomicBool>,
    pub cleanup_complete: Arc<AtomicBool>,
    /// The service is gone. The windows read it in their models, but only once
    /// the worker has tidied up and they have read what came before.
    pub service_lost: Arc<AtomicBool>,
    /// The worker exited and can be joined, even when cleanup failed. This is
    /// deliberately separate from successful service-cleanup evidence.
    pub finished: Arc<AtomicBool>,
    /// The window's visibility and focus, for the servers' PTY size policy.
    /// The window sets it as soon as the worker starts and on every change.
    pub presence: WindowPresenceCell,
    thread: Option<thread::JoinHandle<anyhow::Result<()>>>,
}

/// What the worker and its windows tell each other at once, beside their queues.
#[derive(Clone, Default)]
struct Signals {
    stop: Arc<AtomicBool>,
    /// It stops because the application fails.
    fails: Arc<AtomicBool>,
    cleanup_complete: Arc<AtomicBool>,
    service_lost: Arc<AtomicBool>,
}

struct Finished(Arc<AtomicBool>);
impl Drop for Finished {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

fn profile_fallback_status(
    model: &SourceWorkspace,
    connection: uuid::Uuid,
    pane: &str,
    session: &str,
    event: &serde_json::Value,
) -> Option<String> {
    // Spawn events have no Screen ID. Report only after the workspace has
    // admitted this exact pane/session route from its own connection.
    if connection != model.connection_id()
        || model.session_for(pane) != Some(session)
        || model.pane_for(session) != Some(pane)
    {
        return None;
    }
    let reason = match event["shellProfileFallbackReason"].as_str()? {
        "missing" => "missing",
        "disabled" => "disabled",
        "unavailable" => "unavailable",
        _ => return None,
    };
    let effective = event["shellProfileId"].as_str()?;
    if effective.len() > crate::shell_profiles::MAX_PROFILE_ID_BYTES {
        return None;
    }
    let effective: String = effective.chars().filter(|ch| !ch.is_control()).collect();
    Some(format!(
        "Shell profile {reason}; started {effective} instead"
    ))
}

fn supports_ssh_prompts(welcome: &serde_json::Value) -> bool {
    capability::offered(welcome, capability::SSH_PROMPTS)
}

/// The local hub writes remembered Screens per host and takes observations
/// without pane counts.
fn supports_host_state(welcome: &serde_json::Value) -> bool {
    capability::offered(welcome, capability::HUB_HOST_STATE)
}

fn supports_host_directory(welcome: &serde_json::Value) -> bool {
    capability::offered(welcome, capability::HUB_HOST_DECISIONS)
}
// Setup and reads stay owned across cancelled select branches. Both streams
// share the embedded service's admission domain, but never consume each other's events.
struct RuntimeLocalService<'a> {
    service: &'a crate::owned_service::OwnedService,
    connection: uuid::Uuid,
    scheme: ColorScheme,
    setup: Option<HubSetup<'a>>,
    closing: Option<HubClosing>,
    retry_at: Option<tokio::time::Instant>,
    reader: Option<crate::local_service::LocalServiceClient>,
    settings_dirty: bool,
}
impl<'a> RuntimeLocalService<'a> {
    const RETRY_INTERVAL: Duration = Duration::from_secs(1);

    fn new(
        service: &'a crate::owned_service::OwnedService,
        connection: uuid::Uuid,
        scheme: ColorScheme,
    ) -> Self {
        Self {
            service,
            connection,
            scheme,
            setup: None,
            reader: None,
            closing: None,
            retry_at: None,
            settings_dirty: false,
        }
    }

    fn enqueue_template(
        &mut self,
        connection: uuid::Uuid,
        request_id: uuid::Uuid,
        request: TemplateApiRequest,
    ) -> std::io::Result<()> {
        if connection != self.connection {
            return Err(std::io::Error::other("Template source changed"));
        }
        self.reader
            .as_mut()
            .ok_or_else(|| {
                std::io::Error::new(
                    std::io::ErrorKind::WouldBlock,
                    "Local service API is not ready",
                )
            })?
            .enqueue_template(connection, request_id, request)
    }
    fn enqueue_zoom(
        &mut self,
        connection: uuid::Uuid,
        request_id: uuid::Uuid,
        action: ZoomAction,
    ) -> std::io::Result<()> {
        if connection != self.connection {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "local settings source changed",
            ));
        }
        self.reader
            .as_mut()
            .ok_or_else(|| {
                std::io::Error::new(
                    std::io::ErrorKind::WouldBlock,
                    "local settings are not ready",
                )
            })?
            .enqueue_zoom(connection, request_id, action)
    }

    fn enqueue_settings(
        &mut self,
        connection: uuid::Uuid,
        request_id: uuid::Uuid,
        edit: crate::settings::SettingsEdit,
    ) -> std::io::Result<()> {
        if connection != self.connection {
            return Err(std::io::Error::other("Local settings source changed"));
        }
        self.reader
            .as_mut()
            .ok_or_else(|| {
                std::io::Error::new(
                    std::io::ErrorKind::WouldBlock,
                    "Local settings are not ready",
                )
            })?
            .enqueue_settings(connection, request_id, edit)
    }

    fn enqueue_drawer_visibility(
        &mut self,
        connection: uuid::Uuid,
        request_id: uuid::Uuid,
        pinned: bool,
    ) -> std::io::Result<()> {
        if connection != self.connection {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "local settings source changed",
            ));
        }
        self.reader
            .as_mut()
            .ok_or_else(|| {
                std::io::Error::new(
                    std::io::ErrorKind::WouldBlock,
                    "local settings are not ready",
                )
            })?
            .enqueue_drawer_visibility(connection, request_id, pinned)
    }

    fn set_scheme(&mut self, connection: uuid::Uuid, scheme: ColorScheme) -> std::io::Result<()> {
        if connection != self.connection || scheme == self.scheme {
            return Ok(());
        }
        self.scheme = scheme;
        match &mut self.reader {
            Some(reader) => reader.set_scheme(connection, scheme),
            None => Ok(()),
        }
    }

    fn refresh_backend_version(&mut self, connection: uuid::Uuid) -> std::io::Result<()> {
        if connection != self.connection {
            return Err(crate::connection::invalid("Backend owner changed"));
        }
        match &mut self.reader {
            Some(reader) => reader.refresh_backend_version(connection),
            None => Ok(()),
        }
    }
    fn settings_changed(&mut self, connection: uuid::Uuid) -> std::io::Result<()> {
        if connection != self.connection {
            return Ok(());
        }
        match &mut self.reader {
            Some(reader) => reader.refresh_settings(connection),
            None => {
                self.settings_dirty = true;
                Ok(())
            }
        }
    }

    async fn next_update(&mut self) -> std::io::Result<crate::local_service::LocalServiceUpdate> {
        loop {
            if let Some(closing) = &mut self.closing {
                let result = closing.await;
                self.closing = None;
                result?;
            }
            if self.setup.is_none() {
                if let Some(at) = self.retry_at {
                    tokio::time::sleep_until(at).await;
                } else if let Some(reader) = &mut self.reader {
                    if let Some(update) = reader.next_on_stream(true).await {
                        return Ok(update);
                    }
                    // Retain the scheduler across reconnects. Only its stream
                    // changes, and shutdown still owns any cleanup in flight.
                    self.closing = Some(Box::pin(reader.take_ended_stream().finish()));
                    self.retry_at = Some(tokio::time::Instant::now() + Self::RETRY_INTERVAL);
                    continue;
                }
                self.setup = Some(Box::pin(self.service.api_stream()));
            }
            let result = self.setup.as_mut().expect("settings setup started").await;
            self.setup = None;
            let stream = match result {
                Ok(stream) => stream,
                Err(error) => {
                    self.retry_at = Some(tokio::time::Instant::now() + Self::RETRY_INTERVAL);
                    return Err(error);
                }
            };
            self.retry_at = None;
            if let Some(reader) = &mut self.reader {
                reader.reconnect(stream)?;
            } else {
                let mut reader = crate::local_service::LocalServiceClient::new(
                    stream,
                    self.connection,
                    self.scheme,
                );
                reader.refresh_backend_version(self.connection)?;
                if self.settings_dirty {
                    reader.refresh_settings(self.connection)?;
                    self.settings_dirty = false;
                }
                self.reader = Some(reader);
            }
        }
    }

    #[cfg(test)]
    async fn finish(self) -> std::io::Result<()> {
        self.finish_with_outcomes().await.map(|_| ())
    }
    async fn finish_with_outcomes(
        mut self,
    ) -> std::io::Result<Vec<crate::local_service::SettingsWriteResult>> {
        if let Some(closing) = self.closing.take() {
            closing.await?;
        }
        // Completing a started, time-bounded handshake lets us await its service
        // cleanup explicitly. Dropping setup would only schedule Drop cleanup.
        if let Some(setup) = self.setup.take() {
            // The connector awaits failed setup cleanup before returning an
            // initialization error. Local settings initialization remains optional
            // when it happens to finish during close, just as during operation.
            if let Ok(stream) = setup.await {
                stream.finish().await?;
            }
        }
        match self.reader {
            Some(reader) => reader.finish_with_outcomes().await,
            None => Ok(Vec::new()),
        }
    }
}

type HubSetup<'a> = std::pin::Pin<
    Box<
        dyn std::future::Future<Output = std::io::Result<crate::api_stream::ApiStream>> + Send + 'a,
    >,
>;
type HubClosing = std::pin::Pin<Box<dyn std::future::Future<Output = std::io::Result<()>> + Send>>;
struct RuntimeHub<'a> {
    service: &'a crate::owned_service::OwnedService,
    connection: uuid::Uuid,
    generation: u64,
    dirty: bool,
    reopen: bool,
    setup: Option<HubSetup<'a>>,
    setup_context: Option<splitty_transport::queue::Context>,
    closing: Option<HubClosing>,
    cleanup_error: Option<std::io::Error>,
    setup_loading_due: bool,
    reader: Option<HubClient>,
    previous: Option<Arc<HostDirectorySnapshot>>,
    admitted: std::collections::VecDeque<uuid::Uuid>,
}
impl<'a> RuntimeHub<'a> {
    fn new(service: &'a crate::owned_service::OwnedService, connection: uuid::Uuid) -> Self {
        Self {
            service,
            connection,
            generation: 1,
            dirty: true,
            reopen: false,
            setup: None,
            setup_context: None,
            closing: None,
            cleanup_error: None,
            setup_loading_due: false,
            reader: None,
            previous: None,
            admitted: std::collections::VecDeque::new(),
        }
    }
    fn refresh(&mut self, owner: uuid::Uuid) -> std::io::Result<()> {
        if owner != self.connection {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "hub directory source changed",
            ));
        }
        if let Some(reader) = &mut self.reader {
            self.previous = reader.last_good().cloned();
            reader.refresh(owner)?;
            self.generation = reader.generation();
        } else {
            self.generation = self
                .generation
                .checked_add(1)
                .ok_or_else(|| std::io::Error::other("hub generation exhausted"))?;
            self.dirty = true;
            self.setup_loading_due = true;
        }
        Ok(())
    }
    fn enqueue(
        &mut self,
        owner: SourceToken,
        id: uuid::Uuid,
        request: HostManagementRequest,
    ) -> std::io::Result<HostManagementResult> {
        if self.admitted.contains(&id) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                "Host request was already admitted",
            ));
        }
        let result = self
            .reader
            .as_mut()
            .ok_or_else(|| {
                std::io::Error::new(
                    std::io::ErrorKind::WouldBlock,
                    "Host metadata service is not ready",
                )
            })?
            .enqueue(owner, id, request)?;
        Ok(result)
    }
    #[cfg(test)]
    async fn next_update(&mut self) -> HubUpdate {
        match self.next_event().await {
            HubEvent::Directory(update) => update,
            HubEvent::Management(_) => panic!("unexpected mutation update"),
        }
    }
    async fn next_event(&mut self) -> HubEvent {
        loop {
            if self.reopen {
                self.reopen = false;
                if let Some(reader) = self.reader.take() {
                    self.previous = reader.last_good().cloned();
                    self.closing = Some(Box::pin(reader.finish()));
                }
            }
            if let Some(closing) = &mut self.closing {
                let result = closing.await;
                self.closing = None;
                if let Err(error) = result {
                    self.dirty = false;
                    let reason = format!("Host directory stream cleanup failed: {error}");
                    self.cleanup_error = Some(error);
                    return HubEvent::Directory(HubUpdate {
                        connection_id: self.connection,
                        generation: self.generation,
                        state: HostDirectoryState::Failed {
                            previous: self.previous.clone(),
                            reason,
                        },
                    });
                }
            }
            if let Some(reader) = &mut self.reader {
                let update = reader.next_event().await;
                self.generation = reader.generation();
                if let HubEvent::Management(result) = &update {
                    if self.admitted.len() == 256 {
                        self.admitted.pop_front();
                    }
                    self.admitted.push_back(result.request_id());
                }
                if reader.take_reopen_due() {
                    self.reopen = true;
                    self.dirty = true;
                }
                if let HubEvent::Directory(HubUpdate {
                    state: HostDirectoryState::Ready(snapshot),
                    ..
                }) = &update
                {
                    self.previous = Some(snapshot.clone());
                }
                return update;
            }
            if self.setup.is_none() {
                if !self.dirty {
                    std::future::pending::<()>().await;
                }
                self.dirty = false;
                let context = splitty_transport::queue::Context::default();
                self.setup = Some(Box::pin(
                    self.service.api_stream_with_context(context.clone()),
                ));
                self.setup_context = Some(context);
            }
            if self.setup_loading_due {
                self.setup_loading_due = false;
                return HubEvent::Directory(HubUpdate {
                    connection_id: self.connection,
                    generation: self.generation,
                    state: HostDirectoryState::Loading {
                        previous: self.previous.clone(),
                    },
                });
            }
            let result = self.setup.as_mut().expect("hub setup retained").await;
            self.setup = None;
            self.setup_context = None;
            match result {
                Ok(client) => {
                    self.reader = Some(HubClient::with_previous(
                        client,
                        self.connection,
                        self.generation,
                        self.previous.clone(),
                    ));
                    self.dirty = false;
                }
                Err(_) if self.dirty => continue,
                Err(_) => {
                    return HubEvent::Directory(HubUpdate {
                        connection_id: self.connection,
                        generation: self.generation,
                        state: HostDirectoryState::Failed {
                            previous: self.previous.clone(),
                            reason: "Host directory API unavailable".into(),
                        },
                    });
                }
            }
        }
    }
    async fn finish(mut self) -> std::io::Result<()> {
        if let Some(context) = self.setup_context.take() {
            context.close();
        }
        if let Some(setup) = self.setup.take() {
            if let Ok(client) = setup.await {
                self.reader = Some(HubClient::with_previous(
                    client,
                    self.connection,
                    self.generation,
                    self.previous.clone(),
                ));
            }
        }
        if let Some(closing) = self.closing.take() {
            if let Err(error) = closing.await {
                self.cleanup_error.get_or_insert(error);
            }
        }
        if let Some(reader) = self.reader.take() {
            if let Err(error) = reader.finish().await {
                self.cleanup_error.get_or_insert(error);
            }
        }
        self.cleanup_error.map_or(Ok(()), Err)
    }
}

struct PendingClose {
    source: Option<SourceToken>,
    request_id: u64,
    target: CloseTarget,
    barrier_generation: u64,
    catalog_barrier_seen: bool,
    failure: Option<String>,
}
impl PendingClose {
    fn is_duplicate(&self, request_id: u64) -> bool {
        self.request_id == request_id
    }
    fn observe_catalog(&mut self, generation: Option<u64>) -> bool {
        if generation.is_some_and(|generation| generation >= self.barrier_generation) {
            self.catalog_barrier_seen = true;
            true
        } else {
            false
        }
    }
    fn observe_failure(&mut self, json: &serde_json::Value) {
        let matching = match &self.target {
            CloseTarget::Pane { screen, .. } => {
                json["op"] == "close_pane" && json["screenId"] == *screen
            }
            CloseTarget::Screen { screen } => {
                json["op"] == "close_screen" && json["screenId"] == *screen
            }
            CloseTarget::Window => false,
        };
        if matching {
            self.failure = Some(format!("Close rejected: {json}"));
        }
    }
    fn settlement(
        &self,
        screen_exists: bool,
        accepted_pane_snapshot: bool,
        pane_exists: bool,
    ) -> Option<Result<(), String>> {
        if !self.catalog_barrier_seen {
            return None;
        }
        if let Some(reason) = &self.failure {
            return Some(Err(reason.clone()));
        }
        match self.target {
            CloseTarget::Screen { .. } => Some(if screen_exists {
                Err("Screen close was not confirmed".into())
            } else {
                Ok(())
            }),
            CloseTarget::Pane { .. } if !screen_exists => Some(Ok(())),
            CloseTarget::Pane { .. } if accepted_pane_snapshot => Some(if pane_exists {
                Err("Pane close was not confirmed".into())
            } else {
                Ok(())
            }),
            _ => None,
        }
    }
}

fn validate_pre_discovery_close(plan: &ClosePlan, confirmed: bool) -> std::io::Result<()> {
    if confirmed && *plan == ClosePlan::startup_window(plan.request_id) {
        Ok(())
    } else {
        Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "workspace changed while confirming close",
        ))
    }
}

async fn finish_owned_run(
    service: crate::owned_service::OwnedService,
    result: anyhow::Result<()>,
    prior_cleanup: anyhow::Result<()>,
    cleanup_complete: &AtomicBool,
    stop: &AtomicBool,
    fails: &AtomicBool,
) -> anyhow::Result<()> {
    // After a failure the windows offer to start again, or the user does it
    // without them. What is still there has to wait for that.
    let asked = stop.load(Ordering::Acquire) || result.is_ok();
    let quits = asked && !fails.load(Ordering::Acquire);
    let cleanup = if quits {
        service.quit().await
    } else {
        service.close().await
    };
    if cleanup.is_ok() && prior_cleanup.is_ok() {
        cleanup_complete.store(true, Ordering::Release);
    }
    prior_cleanup?;
    cleanup?;
    if stop.load(Ordering::Acquire) {
        Ok(())
    } else {
        result
    }
}
impl Worker {
    #[cfg(feature = "ui-test-support")]
    #[doc(hidden)]
    pub fn ui_test_fixture() -> Self {
        Self {
            stop: Arc::new(AtomicBool::new(false)),
            fails: Arc::default(),
            cleanup_complete: Arc::new(AtomicBool::new(true)),
            service_lost: Arc::default(),
            finished: Arc::new(AtomicBool::new(true)),
            presence: WindowPresenceCell::default(),
            thread: None,
        }
    }
    pub fn start(commands: mpsc::Receiver<Command>, updates: mpsc::Sender<Update>) -> Self {
        Self::start_with_scheme(commands, updates, ColorScheme::Dark)
    }

    pub fn start_with_scheme(
        commands: mpsc::Receiver<Command>,
        updates: mpsc::Sender<Update>,
        scheme: ColorScheme,
    ) -> Self {
        Self::start_with_backend(
            commands,
            updates,
            scheme,
            crate::owned_service::LocalBackend::default(),
            Vec::new(),
        )
    }

    /// `hosts` are those that an application had open which starts this one.
    pub fn start_with_backend(
        commands: mpsc::Receiver<Command>,
        updates: mpsc::Sender<Update>,
        scheme: ColorScheme,
        backend: crate::owned_service::LocalBackend,
        hosts: Vec<String>,
    ) -> Self {
        Self::spawn(commands, updates, scheme, Origin::Backend(backend), hosts)
    }

    /// A worker on a service of its own that touches no user configuration.
    #[cfg(test)]
    pub(crate) fn start_isolated(
        commands: mpsc::Receiver<Command>,
        updates: mpsc::Sender<Update>,
    ) -> Self {
        let (scheme, origin) = (ColorScheme::Dark, Origin::Isolated);
        Self::spawn(commands, updates, scheme, origin, Vec::new())
    }

    fn spawn(
        commands: mpsc::Receiver<Command>,
        updates: mpsc::Sender<Update>,
        scheme: ColorScheme,
        origin: Origin,
        hosts: Vec<String>,
    ) -> Self {
        let signals = Signals::default();
        let shared = signals.clone();
        let finished = Arc::new(AtomicBool::new(false));
        let completion = finished.clone();
        let presence = WindowPresenceCell::default();
        let window_presence = presence.clone();
        let thread = thread::spawn(move || {
            // Declared before the runtime: its drop (including cleanup tasks)
            // precedes this completion signal on every return/unwind path.
            let _finished = Finished(completion);
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build();
            let runtime = match runtime {
                Ok(runtime) => runtime,
                Err(error) => {
                    // No owned service existed.
                    shared.cleanup_complete.store(true, Ordering::Release);
                    return Err(error.into());
                }
            };
            runtime.block_on(async {
                let result = run(
                    commands,
                    updates.clone(),
                    shared.clone(),
                    scheme,
                    origin,
                    window_presence,
                    hosts,
                )
                .await;
                if let Err(error) = &result {
                    let failed = Update::LocalServiceFailed(format!("{error:#}"));
                    // Also where the window has yet to read what was before.
                    let _ = outbox::send(&updates, failed, &shared.stop).await;
                }
                result
            })
        });
        let Signals {
            stop,
            fails,
            cleanup_complete,
            service_lost,
        } = signals;
        Self {
            stop,
            fails,
            cleanup_complete,
            service_lost,
            finished,
            presence,
            thread: Some(thread),
        }
    }
    /// Ends the worker of an application that fails. Nobody has asked for that,
    /// so a service that can wait for another start is left to do so.
    pub fn fail(self) -> anyhow::Result<()> {
        self.fails.store(true, Ordering::Release);
        self.shutdown()
    }
    /// Ends the worker of an application that quits.
    pub fn shutdown(mut self) -> anyhow::Result<()> {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            thread
                .join()
                .map_err(|_| anyhow::anyhow!("Local service worker panicked"))??;
        }
        Ok(())
    }
}

/// The service a worker owns.
enum Origin {
    Backend(crate::owned_service::LocalBackend),
    #[cfg(test)]
    Isolated,
}
impl Origin {
    /// The backend to start, or a test service that is running already.
    fn into_backend(
        self,
    ) -> Result<crate::owned_service::LocalBackend, Box<crate::owned_service::OwnedService>> {
        match self {
            Self::Backend(backend) => Ok(backend),
            #[cfg(test)]
            Self::Isolated => Err(Box::new(crate::EmbeddedService::isolated().into())),
        }
    }
}

async fn run(
    commands: mpsc::Receiver<Command>,
    updates: mpsc::Sender<Update>,
    signals: Signals,
    scheme: ColorScheme,
    origin: Origin,
    presence: WindowPresenceCell,
    hosts: Vec<String>,
) -> anyhow::Result<()> {
    let backend = match origin.into_backend() {
        Ok(backend) => backend,
        Err(service) => {
            return run_service_with_presence(
                *service, commands, updates, signals, scheme, presence, hosts,
            )
            .await
        }
    };
    let Signals {
        stop,
        cleanup_complete,
        ..
    } = &signals;
    use crate::owned_service::{LocalBackend, Prepared, StartupPhase};
    // A window closed while the target is prepared: no service exists, so
    // there is nothing left to clean up and the stop is no failure.
    let closing = |error: anyhow::Error| {
        if stop.load(Ordering::Acquire) {
            cleanup_complete.store(true, Ordering::Release);
            Ok(())
        } else {
            Err(error)
        }
    };
    let backend = match backend {
        LocalBackend::Preparing(mut preparation) => loop {
            match preparation.next(stop).await {
                Ok(Prepared::Phase(phase)) => {
                    if let Err(error) = outbox::send(&updates, Update::Startup(phase), stop).await {
                        preparation.cancel().await;
                        return closing(error);
                    }
                }
                Ok(Prepared::Ready(launch)) => break LocalBackend::Wsl(launch),
                Err(error) => return closing(error.into()),
            }
        },
        backend => backend,
    };
    let distro = match &backend {
        LocalBackend::Wsl(launch) => Some(launch.distro().to_owned()),
        _ => None,
    };
    outbox::send(
        &updates,
        Update::Startup(StartupPhase::StartingBackend(distro)),
        stop,
    )
    .await?;
    let service = crate::owned_service::OwnedService::start(backend, stop).await?;
    // Reported without waiting: the service is owned now and must reach
    // `run_service`, which joins it on every path.
    let _ = updates.try_send(Update::Startup(StartupPhase::Connecting));
    run_service_with_presence(service, commands, updates, signals, scheme, presence, hosts).await
}

/// Pending metadata and recent source admissions share one request identity.
/// Only an actual admitted Connect can acquire browse demand.
#[derive(Default)]
struct HostConnects {
    pending: HashMap<uuid::Uuid, SourceToken>,
    started: std::collections::VecDeque<(uuid::Uuid, HostActionTarget)>,
}
impl HostConnects {
    fn insert(&mut self, id: uuid::Uuid, owner: SourceToken) {
        self.pending.insert(id, owner);
    }
    fn complete(&mut self, result: &HostManagementResult) -> bool {
        self.pending.remove(&result.request_id()) == Some(result.owner())
            && result.outcome() == HostManagementOutcome::Applied
    }
    fn apply(
        &mut self,
        result: &mut HostManagementResult,
        window: &mut WindowWorkspace,
        remotes: &mut remote::Remotes<'_>,
    ) -> bool {
        if result.owner() != window.lifecycle_token() || !self.complete(result) {
            return false;
        }
        let already_browsing = window
            .hosts()
            .any(|host| host.action_target().target() == result.target() && host.is_browsing());
        match remotes.connect_explicit(window, result.owner(), result.target()) {
            Ok(()) => {
                if !already_browsing {
                    if let Some(action) = window
                        .hosts()
                        .find(|host| host.action_target().target() == result.target())
                        .map(|host| host.action_target().clone())
                    {
                        self.started(result.request_id(), action);
                    }
                }
                true
            }
            Err(error) => {
                result.connection_failed(error.to_string());
                false
            }
        }
    }
    fn started(&mut self, id: uuid::Uuid, action: HostActionTarget) {
        self.retain_other_targets(action.target());
        if self.started.len() == 16 {
            self.started.pop_front();
        }
        self.started.push_back((id, action));
    }
    fn retain_other_targets(&mut self, target: &str) {
        self.started.retain(|(_, action)| action.target() != target);
    }
    fn withdraw(&mut self, id: uuid::Uuid) -> Option<HostActionTarget> {
        self.pending.remove(&id);
        let index = self
            .started
            .iter()
            .position(|(request, _)| *request == id)?;
        self.started.remove(index).map(|(_, action)| action)
    }
    fn clear(&mut self) {
        self.pending.clear();
        self.started.clear();
    }
}

/// [`run_service_with_presence`] for a window that never reports its presence.
#[cfg(test)]
async fn run_service(
    service: impl Into<crate::owned_service::OwnedService>,
    commands: mpsc::Receiver<Command>,
    updates: mpsc::Sender<Update>,
    stop: Arc<AtomicBool>,
    cleanup_complete: Arc<AtomicBool>,
    scheme: ColorScheme,
) -> anyhow::Result<()> {
    let signals = Signals {
        stop,
        cleanup_complete,
        ..Signals::default()
    };
    let (presence, hosts) = (WindowPresenceCell::default(), Vec::new());
    run_service_with_presence(service, commands, updates, signals, scheme, presence, hosts).await
}

async fn run_service_with_presence(
    service: impl Into<crate::owned_service::OwnedService>,
    mut commands: mpsc::Receiver<Command>,
    updates: mpsc::Sender<Update>,
    signals: Signals,
    scheme: ColorScheme,
    presence: WindowPresenceCell,
    hosts: Vec<String>,
) -> anyhow::Result<()> {
    let Signals {
        stop,
        fails,
        cleanup_complete,
        service_lost,
    } = signals;
    let service = service.into();
    let updates = Outbox::new(updates);
    let client = match service.first_client(&stop).await {
        Ok(client) => client,
        Err(error) => {
            let (failed, clean) = (Err(error.into()), Ok(()));
            return finish_owned_run(service, failed, clean, &cleanup_complete, &stop, &fails)
                .await;
        }
    };
    let mut window = WindowWorkspace::new(client.connection_id());
    // The presence of every window; the first window's cell is the worker's.
    let presences = WindowPresences::from(presence);
    let mut local = source::SourceRuntime::new(client, window.lifecycle_token())
        .with_window_presence(presences.clone())
        .with_first_screen(service.has_terminals());
    // Whether a window was visible at the last turn: once none is any more,
    // every connection is idle.
    let mut seen_visible = presences.any_visible();
    // The windows in the order they were active, the latest first.
    let mut active_order = vec![WindowId::FIRST];
    // The windows whose Hosts page keeps hosts connected to browse them.
    let mut browsing = HashSet::<WindowId>::new();
    let mut settings = None::<RuntimeLocalService<'_>>;
    let mut ports = None::<PortsClient<'_>>;
    let mut hub = None::<RuntimeHub<'_>>;
    let mut remembered = None::<remembered::RuntimeRemembered<'_>>;
    let mut handoff = None::<handoff::Runtime<'_>>;
    let mut host_reports = host_catalog::HostCatalogReports::default();
    let mut shares = None::<shares::RuntimeShares<'_>>;
    let mut prompts = None::<ssh_prompts::RuntimeSshPrompts<'_>>;
    // `remote.reconnectHosts` as first read. Those hosts are reconnected once,
    // and so are the ones that a lost application had open.
    let mut reconnect = None::<Vec<String>>;
    let mut reconnect_settled = false;
    // What an application before this one had open, until it is open here. If
    // the service ends before that, it is for the next one.
    let mut lost = hosts;
    let mut remotes = remote::Remotes::new(&service).with_window_presence(presences.clone());
    let mut known = None::<Arc<HostDirectorySnapshot>>;
    let mut host_connects = HostConnects::default();
    let result = async {
        let mut tick = tokio::time::interval(Duration::from_millis(16));
        enum Next {
            Settings(std::io::Result<crate::local_service::LocalServiceUpdate>),
            Hub(HubEvent),
            Remembered(Arc<crate::hub::RememberedScreens>),
            Handoff(handoff::Report),
            Shares(Arc<crate::hub::SharesSnapshot>),
            SshPrompts(Arc<Vec<SshPrompt>>),
            Ports(PortsEvent),
            Event(std::io::Result<Option<Box<Event>>>),
            Remote(remote::Step),
            Command(Option<Command>),
            Tick,
        }
        loop {
            let next = tokio::select! {
                result = async { match &mut settings { Some(reader)=>reader.next_update().await, None=>std::future::pending().await } } => Next::Settings(result),
                update = async { match &mut hub { Some(reader)=>reader.next_event().await, None=>std::future::pending().await } } => Next::Hub(update),
                list = async { match &mut remembered { Some(reader)=>reader.next_update().await, None=>std::future::pending().await } } => Next::Remembered(list),
                report = async { match &mut handoff { Some(runtime)=>runtime.next(&window).await, None=>std::future::pending().await } } => Next::Handoff(report),
                list = async { match &mut shares { Some(reader)=>reader.next_update().await, None=>std::future::pending().await } } => Next::Shares(list),
                list = async { match &mut prompts { Some(reader)=>reader.next_update().await, None=>std::future::pending().await } } => Next::SshPrompts(list),
                event = async { match &mut ports { Some(ports)=>ports.next_event().await,None=>std::future::pending().await } } => Next::Ports(event),
                event = local.client.next_event() => Next::Event(event.map(|event| event.map(Box::new))),
                remote = remotes.next() => Next::Remote(remote),
                command = commands.recv() => Next::Command(command),
                _ = tick.tick() => Next::Tick,
            };
            if stop.load(Ordering::Acquire) { break; }
            updates.enter(None);
            let visible = presences.any_visible();
            if seen_visible && !visible {
                local.hidden();
                remotes.hidden();
            }
            seen_visible = visible;
            for acting in presences.take_acted() {
                match window.shown_in(acting).map(|key| key.source_id()) {
                    Some(id) if id == local.id() => local.acted(),
                    Some(id) => remotes.acted(id),
                    None => {}
                }
            }
            if let Some(focused) = presences.focused().filter(|focused| window.has_window(*focused)) {
                if active_order.first() != Some(&focused) {
                    active_order.retain(|id| *id != focused);
                    active_order.insert(0, focused);
                    window.set_intake(focused);
                    updates.set_windows(window.window_ids(), focused);
                }
            }
            let owner = window.lifecycle_token();
            match next {
                Next::Remembered(list) => publish(&updates,Update::RememberedScreens(list),&stop).await?,
                Next::Handoff(report) => {
                    publish(&updates,Update::Handoff(report.state),&stop).await?;
                    if let Some((sender,message))=report.notice {
                        publish_to(&updates,sender,Update::HandoffNotice(message),&stop).await?;
                    }
                }
                Next::Shares(list) => publish(&updates,Update::Shares(list),&stop).await?,
                Next::SshPrompts(list) => publish(&updates,Update::SshPrompts(list),&stop).await?,
                Next::Ports(event) => {
                    if let Some(ports)=&ports {ports.revalidate(&window);}
                    let update=match event {PortsEvent::Snapshot(snapshot)=>Update::Forwards(snapshot),PortsEvent::Result(result)=>Update::Forward(*result)};
                    publish(&updates,update,&stop).await?;
                }
                Next::Hub(HubEvent::Management(mut result)) => {
                    if result.owner()==owner {
                        if result.action()==HostManagementAction::Connect && host_connects.apply(&mut result,&mut window,&mut remotes) {
                            publish_model(&updates,&mut window,&stop).await?;
                        }
                        publish(&updates,Update::HostManagement(result),&stop).await?;
                    }
                }
                Next::Hub(HubEvent::Directory(update)) => {
                    if update.connection_id == local.client.connection_id() {
                        let snapshot=match &update.state {HostDirectoryState::Ready(snapshot)=>Some(snapshot.clone()),HostDirectoryState::Loading {previous}|HostDirectoryState::Failed {previous,..}=>previous.clone(),HostDirectoryState::Unavailable=>None};
                        if let Some(snapshot)=snapshot.filter(|snapshot|known.as_ref().is_none_or(|old|snapshot.generation()>=old.generation())) {
                            window.set_host_order(owner,&snapshot.directory().order)?;
                            known=Some(snapshot);
                            publish_model(&updates,&mut window,&stop).await?;
                        }
                        publish(&updates, Update::HostDirectory(update), &stop).await?;
                    }
                }
                Next::Settings(result) => {
                    use crate::local_service::LocalServiceUpdate;
                    let connection = local.client.connection_id();
                    let update = match result {
                        Ok(LocalServiceUpdate::BackendVersion { connection, result }) => {
                            window.set_backend_version(connection, result);
                            publish_model(&updates,&mut window,&stop).await?;
                            continue;
                        },
                        Ok(LocalServiceUpdate::SettingsWrite(result)) => Update::SettingsWrite(result),
                        Ok(LocalServiceUpdate::SettingsReconciled(result)) => Update::SettingsReconciled(result),
                        Ok(LocalServiceUpdate::NotificationSettings(read)) => Update::NotificationSettings {owner:local.owner(),read},
                        Ok(LocalServiceUpdate::Zoom(result)) => Update::Zoom(result),
                        Ok(LocalServiceUpdate::DrawerVisibility(result)) => Update::DrawerVisibility(result),
                        Ok(LocalServiceUpdate::Template(result)) => Update::TemplateApi(result),
                        Ok(LocalServiceUpdate::Appearance(Ok(snapshot))) => {
                            if reconnect.is_none() {
                                reconnect=Some(match snapshot.value(crate::settings::SettingsField::ReconnectHosts) {Some(crate::settings::SettingsValue::List(hosts))=>hosts,_=>Vec::new()});
                            }
                            Update::Appearance(snapshot)
                        },
                        Ok(LocalServiceUpdate::Appearance(Err(error))) => Update::AppearanceError { connection, reason:error.to_string() },
                        Ok(LocalServiceUpdate::ShellProfiles(Ok(snapshot))) => Update::ShellProfiles(snapshot),
                        Ok(LocalServiceUpdate::ShellProfiles(Err(error))) => Update::ShellProfilesError { connection, reason:error.to_string() },
                        Err(error) => {
                            window.set_backend_version(connection, Err(std::io::Error::other("Backend version unavailable")));
                            publish_model(&updates,&mut window,&stop).await?;
                            publish(&updates, Update::ShellProfilesError { connection,reason:error.to_string() }, &stop).await?;
                            Update::AppearanceError { connection,reason:error.to_string() }
                        }
                    };
                    publish(&updates, update, &stop).await?;
                }
                Next::Remote(step) => {
                    let effects=remotes.handle(&mut window,step);
                    publish_source_effects(&mut window,effects,&updates,&stop).await?;
                }
                Next::Tick => {}
                Next::Command(None) => break,
                Next::Command(Some(command)) => {
                    // A window's command acts on what that window shows.
                    let sender = command.window();
                    // The answer to a question of the local service is the
                    // application's, also when the window that showed the
                    // dialog closed meanwhile. So is a window it opened.
                    let of_the_client = matches!(command.kind, CommandKind::AnswerSshPrompt { .. } | CommandKind::OpenWindow { .. });
                    if !window.enter(sender) && !of_the_client {
                        publish_to(&updates,sender,rejected_command(command.source,&command.kind,"Command belongs to a window that is not open".into()),&stop).await?;
                        continue;
                    }
                    updates.enter(Some(sender));
                    updates.asked_by(&command);
                    // Focus is retained presentation intent, not a transport command.
                    // Handle it before live-source admission, without routing to a mux.
                    if let CommandKind::Focus { screen, route } = &command.kind {
                        let result = command.validate_source(route.source_token())
                            .and_then(|()| window.focus_terminal(screen, route));
                        match result {
                            Ok(_) => publish_model(&updates,&mut window,&stop).await?,
                            Err(error) => if let Some(update) = outdated_command(command.source,&command.kind,error.to_string()) { publish(&updates,update,&stop).await?; },
                        }
                        continue;
                    }
                    if let (CommandKind::Select { screen, pane }, Some(owner)) = (&command.kind, command.source) {
                        if let Some(changed) = window.select_tab_while_away(owner, screen, pane) {
                            if changed { publish_model(&updates,&mut window,&stop).await?; }
                            continue;
                        }
                    }
                    if let Err(error) = validate_worker_command_source(&window, &command) {
                        if let Some(update) = outdated_command(command.source,&command.kind,error.to_string()) { publish(&updates,update,&stop).await?; }
                        if let CommandKind::OpenWindow {window:opened,..} = command.kind {
                            publish_to(&updates,opened,Update::WindowClosed {window:opened},&stop).await?;
                        }
                        continue;
                    }
                    if matches!(command.kind,CommandKind::RequestClose { .. })
                        && command.source == Some(owner)
                        && handoff.as_ref().is_some_and(|runtime| runtime.state.pending().is_some()) {
                        publish(&updates,rejected_command(command.source,&command.kind,"Wait for the Screen handoff to finish before closing.".into()),&stop).await?;
                        continue;
                    }
                    let lifecycle=match &command.kind {
                        CommandKind::CancelHost {target}=>Some((target,remotes.cancel(&mut window,target))),
                        CommandKind::ReleaseHostBrowse {target}=>Some((target,remotes.release_browse(&mut window,target))),
                        CommandKind::RetryHost {target}=>{browsing.insert(sender);Some((target,remotes.retry(&mut window,target)))}
                        CommandKind::CloseHost {target}=>{
                            let result=remotes.close(&mut window,target);
                            if result.is_ok() { if let Some(memory)=&mut remembered {memory.keep(target.target());} }
                            Some((target,result))
                        }
                        _=>None,
                    };
                    if let Some((target,result))=lifecycle {
                        let changed = match result { Ok(())=>true, Err(error)=>remotes.reject_action(&mut window,target,&error) };
                        if changed { publish_model(&updates,&mut window,&stop).await?; }
                        continue;
                    }
                    let captured = command.source;
                    match command.kind {
                        CommandKind::OpenWindow {window:opened,presence:cell,start} => {
                            match window.open_window(opened) {
                                Ok(()) => {
                                    presences.insert(opened,cell);
                                    updates.set_windows(window.window_ids(),active_order.first().copied().unwrap_or(WindowId::FIRST));
                                    match start {
                                        WindowStart::Empty => {}
                                        WindowStart::Screen(key) => {
                                            if let Err(error)=move_screen(&mut window,&mut local,&mut remotes,opened,&key) {
                                                publish(&updates,Update::Status(error.to_string()),&stop).await?;
                                            }
                                        }
                                        WindowStart::Screens(keys) => {
                                            if let Err(error)=move_screens(&mut window,&mut local,&mut remotes,opened,&keys) {
                                                publish(&updates,Update::Status(error.to_string()),&stop).await?;
                                            }
                                        }
                                        WindowStart::NewScreen => {
                                            // The new window creates its Screen as any window does.
                                            window.enter(opened);
                                            let created=Command::new(owner,CommandKind::CreateScreen(None)).in_window(opened);
                                            let effects=local.command(&mut window,created)?;
                                            window.enter(sender);
                                            publish_source_effects(&mut window,effects,&updates,&stop).await?;
                                        }
                                    }
                                    publish_model(&updates,&mut window,&stop).await?;
                                }
                                Err(error) => publish(&updates,Update::Status(error.to_string()),&stop).await?,
                            }
                        }
                        CommandKind::CloseWindow => {
                            let heir=active_order.iter().copied().find(|id|*id!=sender&&window.has_window(*id))
                                .or_else(||window.window_ids().into_iter().find(|id|*id!=sender));
                            let closed=heir.ok_or_else(||crate::connection::invalid("The last window closes with the application"))
                                .and_then(|heir|{
                                    // What the window shows stays shown where it goes, until that window measures it.
                                    let shown=window.shown_in(sender);
                                    window.close_window(sender,heir)?;
                                    if let Some(key)=shown.filter(|key|window.shown_in(heir).as_ref()==Some(key)) {
                                        move_visibility(&mut local,&mut remotes,sender,heir,&key);
                                    }
                                    Ok(())
                                });
                            match closed {
                                Ok(()) => {
                                    presences.remove(sender);
                                    active_order.retain(|id|*id!=sender);
                                    local.withdraw_visibility(sender);
                                    remotes.withdraw_visibility(sender);
                                    if browsing.remove(&sender)&&browsing.is_empty() {
                                        host_connects.clear();
                                        remotes.release_all_browse(&mut window);
                                    }
                                    // The window parks what it shows before another window reads that it holds it.
                                    publish_to(&updates,sender,Update::WindowClosed {window:sender},&stop).await?;
                                    updates.enter(None);
                                    updates.set_windows(window.window_ids(),active_order.first().copied().unwrap_or(WindowId::FIRST));
                                    publish_model(&updates,&mut window,&stop).await?;
                                }
                                Err(error) => publish(&updates,Update::Status(error.to_string()),&stop).await?,
                            }
                        }
                        CommandKind::MoveScreenToWindow {screen,target} => {
                            match move_screen(&mut window,&mut local,&mut remotes,target,&screen) {
                                Ok(())=>publish_model(&updates,&mut window,&stop).await?,
                                Err(error)=>publish(&updates,Update::Status(error.to_string()),&stop).await?,
                            }
                        }
                        CommandKind::MoveScreensToWindow {screens,target} => {
                            match move_screens(&mut window,&mut local,&mut remotes,target,&screens) {
                                Ok(())=>publish_model(&updates,&mut window,&stop).await?,
                                Err(error)=>publish(&updates,Update::Status(error.to_string()),&stop).await?,
                            }
                        }
                        CommandKind::RequestHostUpdate {request_id,target} => {
                            let update = match remotes.request_update(&window,request_id,&target) {
                                Ok(plan) => Update::HostUpdatePrepared(plan),
                                Err(error) => Update::HostUpdateRejected {owner, request_id, reason:error.to_string()},
                            };
                            publish(&updates,update,&stop).await?;
                        }
                        CommandKind::ConfirmHostUpdate {plan} => {
                            match remotes.confirm_update(&mut window,&plan) {
                                Ok(()) => publish_model(&updates,&mut window,&stop).await?,
                                Err(error) => publish(&updates,Update::HostUpdateRejected {owner,request_id:plan.request_id(),reason:error.to_string()},&stop).await?,
                            }
                        }
                        CommandKind::DismissHostUpdate {request_id} => remotes.dismiss_update(request_id),
                        CommandKind::Handoff(action) => {
                            let update=match handoff.as_mut() {
                                Some(runtime) if !local.has_pending_close()=>match runtime.submit(&window,action) {
                                    Ok(())=>Update::Handoff(runtime.state.clone()),
                                    Err(error)=>Update::HandoffNotice(error.to_string()),
                                },
                                Some(_)=>Update::HandoffNotice("Wait for the close to finish before changing Screen ownership.".into()),
                                None=>Update::HandoffNotice("Desktop handoff is not available.".into()),
                            };
                            publish(&updates,update,&stop).await?;
                        }
                        CommandKind::RefreshBackendVersion => {
                            if let Some(settings) = &mut settings {
                                if let Err(error) = settings.refresh_backend_version(owner.connection_id()) { publish(&updates,Update::Status(error.to_string()),&stop).await?; }
                            }
                        }
                        CommandKind::ManageForward {request_id,request} => {
                            let result=ports.as_mut().ok_or_else(||std::io::Error::new(std::io::ErrorKind::WouldBlock,"Forwarding service is not ready")).and_then(|ports|ports.enqueue(owner,request_id,request.clone(),&window));
                            let result=match result {Ok(result)=>result,Err(error) if error.kind()==std::io::ErrorKind::AlreadyExists=>continue,Err(error)=>ForwardResult::new(owner,request_id,&request,ForwardOutcome::Rejected,Some(error.to_string()))};
                            publish(&updates,Update::Forward(result),&stop).await?;
                        }
                        CommandKind::RefreshForwards => {if let Some(ports)=&mut ports {ports.refresh();}}
                        CommandKind::RefreshShares => {if let Some(shares)=&mut shares {shares.refresh();}}
                        CommandKind::AnswerSshPrompt {id,answer} => {
                            let result=prompts.as_mut().ok_or_else(||std::io::Error::new(std::io::ErrorKind::WouldBlock,"SSH questions are not available")).and_then(|prompts|prompts.answer(id,answer));
                            if let Err(error)=result {publish(&updates,Update::Status(format!("SSH answer was not sent: {error}")),&stop).await?;}
                        }
                        CommandKind::ManageShare {request} => {
                            let result=shares.as_mut().ok_or_else(||std::io::Error::new(std::io::ErrorKind::WouldBlock,"Sharing is not available")).and_then(|shares|shares.submit(request));
                            match result {
                                Ok(Some(list))=>publish(&updates,Update::Shares(list),&stop).await?,
                                Ok(None)=>{}
                                Err(error)=>publish(&updates,Update::Status(format!("Share was not sent: {error}")),&stop).await?,
                            }
                        }
                        CommandKind::CancelForwardOpen {request_id} => {if let Some(ports)=&mut ports {ports.cancel_open(request_id);}}
                        CommandKind::ManageHost {request_id,request} => {
                            let result=hub.as_mut().ok_or_else(||std::io::Error::new(std::io::ErrorKind::WouldBlock,"Host metadata service is not ready")).and_then(|hub|hub.enqueue(owner,request_id,request.clone()));
                            let result=match result {
                                Ok(result)=>{if request.action()==HostManagementAction::Connect {host_connects.insert(request_id,owner);browsing.insert(sender);} result},
                                Err(error) if error.kind()==std::io::ErrorKind::AlreadyExists=>continue,
                                Err(error)=>HostManagementResult::new(owner,request_id,&request,HostManagementOutcome::Rejected,Some(error.to_string())),
                            };
                            publish(&updates,Update::HostManagement(result),&stop).await?;
                        }
                        CommandKind::WithdrawHostConnect {request_id} => {
                            if let Some(action)=host_connects.withdraw(request_id) { let _=remotes.release_browse(&mut window,&action); }
                            publish_model(&updates,&mut window,&stop).await?;
                        }
                        CommandKind::ReleaseHostBrowsing => {
                            // Another window's Hosts page may still browse.
                            browsing.remove(&sender);
                            if browsing.is_empty() {
                                host_connects.clear();
                                remotes.release_all_browse(&mut window);
                            }
                            publish_model(&updates,&mut window,&stop).await?;
                        }
                        CommandKind::RefreshHostDirectory { connection } => {
                            if let Some(reader)=&mut hub {
                                if let Err(error)=reader.refresh(connection) { publish(&updates,Update::Status(error.to_string()),&stop).await?; }
                            } else if connection==owner.connection_id() { publish(&updates,Update::HostDirectory(HubUpdate::unavailable(connection)),&stop).await?; }
                        }
                        CommandKind::TemplateApi { connection,request_id,request } => {
                            let result = if window.local_source().connection_id()!=connection || !window.local_source().templates_supported() { Err(std::io::Error::other("Template source or capability unavailable")) }
                            // The file name comes from the service (templates, Saved Template Names).
                            else if matches!(request, crate::templates::TemplateApiRequest::Save { .. }) && !window.local_source().template_names_supported() { Err(std::io::Error::other("Update the local service to save templates")) }
                            else { settings.as_mut().ok_or_else(||std::io::Error::new(std::io::ErrorKind::WouldBlock,"Local service API is not ready")).and_then(|settings|settings.enqueue_template(connection,request_id,request)) };
                            if let Err(error)=result { if error.kind()!=std::io::ErrorKind::AlreadyExists { publish(&updates,Update::TemplateApi(TemplateApiResult::rejected(connection,request_id,error.to_string())),&stop).await?; } }
                        }
                        CommandKind::Zoom { connection,request_id,action } => {
                            let result=settings.as_mut().ok_or_else(||std::io::Error::new(std::io::ErrorKind::WouldBlock,"local settings are not ready")).and_then(|settings|settings.enqueue_zoom(connection,request_id,action));
                            if let Err(error)=result { publish(&updates,Update::Zoom(ZoomResult::rejected(connection,request_id,error.to_string())),&stop).await?; }
                        }
                        CommandKind::UpdateSettings { connection,request_id,edit } => {
                            let field = edit.field();
                            let result=settings.as_mut().ok_or_else(||std::io::Error::new(std::io::ErrorKind::WouldBlock,"Local settings are not ready")).and_then(|settings|settings.enqueue_settings(connection,request_id,edit));
                            if let Err(error)=result { if error.kind()!=std::io::ErrorKind::AlreadyExists { publish(&updates,Update::SettingsWrite(crate::local_service::SettingsWriteResult::rejected(connection,request_id,field,error.to_string())),&stop).await?; } }
                        }
                        CommandKind::SetDrawerVisibility { connection,request_id,pinned } => {
                            let result=settings.as_mut().ok_or_else(||std::io::Error::new(std::io::ErrorKind::WouldBlock,"local settings are not ready")).and_then(|settings|settings.enqueue_drawer_visibility(connection,request_id,pinned));
                            if let Err(error)=result { publish(&updates,Update::DrawerVisibility(DrawerVisibilityResult::rejected(connection,request_id,error.to_string())),&stop).await?; }
                        }
                        CommandKind::SetColorScheme { connection,scheme } => {
                            if let Some(reader)=&mut settings { if let Err(error)=reader.set_scheme(connection,scheme) { publish(&updates,Update::AppearanceError { connection,reason:error.to_string() },&stop).await?; } }
                        }
                        CommandKind::SwitchScreen(key) if window.held_elsewhere(&key).is_some() => {
                            let holder=window.held_elsewhere(&key).expect("checked holder");
                            publish(&updates,Update::ScreenElsewhere {screen:key,window:holder},&stop).await?;
                        }
                        CommandKind::SwitchScreen(key) => {
                            match select_window_screen(&mut window,&mut local,&mut remotes,&key) {
                                Ok(())=>publish_model(&updates,&mut window,&stop).await?,
                                Err(error)=>publish(&updates,Update::Status(error.to_string()),&stop).await?,
                            }
                        }
                        CommandKind::SetCompact(compact) => {
                            window.set_compact(compact);
                            publish_model(&updates,&mut window,&stop).await?;
                        }
                        CommandKind::MoveScreen {screen,before} => {
                            match move_window_screen(&mut window,&local,captured.expect("admitted local owner"),&screen,before.as_ref()) {
                                Ok(true)=>publish_model(&updates,&mut window,&stop).await?,
                                Ok(false)=>{},
                                Err(error)=>publish(&updates,Update::Status(error.to_string()),&stop).await?,
                            }
                        }
                        CommandKind::CycleScreen { step } => {
                            if let Some(key)=adjacent_screen(&window,step) {
                                match select_window_screen(&mut window,&mut local,&mut remotes,&key) {
                                    Ok(())=>publish_model(&updates,&mut window,&stop).await?,
                                    Err(error)=>publish(&updates,Update::Status(error.to_string()),&stop).await?,
                                }
                            }
                        }
                        CommandKind::ConnectHost { target } => {
                            browsing.insert(sender);
                            host_connects.retain_other_targets(&target);
                            let result=known.as_deref().ok_or_else(||crate::connection::invalid("Host directory has not been read")).and_then(|known|remotes.connect(&mut window,owner,&target,known));
                            match result {Ok(())=>publish_model(&updates,&mut window,&stop).await?,Err(error)=>publish(&updates,Update::Status(error.to_string()),&stop).await?}
                        }
                        CommandKind::RetryHost { .. } | CommandKind::CancelHost { .. } | CommandKind::ReleaseHostBrowse { .. } | CommandKind::CloseHost { .. } => unreachable!("host lifecycle is dispatched before moving command"),
                        CommandKind::CreateRemoteScreen { request } => {
                            let effects = create_remote_screen(&mut window, &mut local, &mut remotes, &mut host_connects, request, sender);
                            publish_source_effects(&mut window, effects, &updates, &stop).await?;
                        }
                        CommandKind::OpenRemoteScreen { screen } if window.held_elsewhere(&screen).is_some() => {
                            let holder=window.held_elsewhere(&screen).expect("checked holder");
                            publish(&updates,Update::ScreenElsewhere {screen,window:holder},&stop).await?;
                        }
                        CommandKind::OpenRemoteScreen { screen } => {
                            match remotes.open(&mut window,captured.expect("ready source capture"),&screen) {Ok(())=>{local.cancel_created_follow();remotes.cancel_created_follow();publish_model(&updates,&mut window,&stop).await?;},Err(error)=>publish(&updates,Update::Status(error.to_string()),&stop).await?}
                        }
                        CommandKind::OpenRemoteScreens { screens } => {
                            // A Screen another window holds stays there.
                            let screens:Vec<ScreenKey>=screens.into_iter().filter(|key|window.held_elsewhere(key).is_none()).collect();
                            if screens.is_empty() {continue;}
                            match remotes.open_many(&mut window,captured.expect("ready source capture"),&screens) {Ok(())=>{local.cancel_created_follow();remotes.cancel_created_follow();publish_model(&updates,&mut window,&stop).await?;},Err(error)=>publish(&updates,Update::Status(error.to_string()),&stop).await?}
                        }
                        CommandKind::DetachRemoteScreen { screen } => {
                            match remotes.detach(&mut window,owner,&screen) {Ok(())=>publish_model(&updates,&mut window,&stop).await?,Err(error)=>publish(&updates,Update::Status(error.to_string()),&stop).await?}
                        }
                        kind => {
                            let command=Command {window:sender,source:captured,kind};
                            let effects=if captured.is_none_or(|scope|scope.source_id()==local.id()) {local.command(&mut window,command)?} else {remotes.command(&mut window,command)?};
                            if publish_source_effects(&mut window,effects,&updates,&stop).await? {break;}
                        }
                    }
                }
                Next::Event(event) => {
                    let event=event?.ok_or_else(||anyhow::anyhow!("Local connection closed"))?;
                    if event.json().is_none() {
                        // Binary delivery remains charged and never clones navigation state.
                        publish_routed(&updates,&window,local.binary_event(&window,event),&stop).await?;
                    } else {
                        let json=event.json().expect("JSON event");
                        let kind=MessageType::of(json);
                        let welcome=!local.welcomed && kind==MessageType::MuxWelcome;
                        let supports_hub=welcome && supports_host_directory(json);
                        let notifies_prompts=welcome && supports_ssh_prompts(json);
                        let host_state=welcome && supports_host_state(json);
                        if kind==MessageType::SettingsChanged {
                            if let Some(reader)=&mut settings { if let Err(error)=reader.settings_changed(event.connection_id) {publish(&updates,Update::AppearanceError {connection:event.connection_id,reason:error.to_string()},&stop).await?;} }
                        }
                        if kind==MessageType::SshPromptsChanged {
                            if let Some(prompts)=&mut prompts {prompts.changed();}
                        }
                        if kind==MessageType::HubChanged {
                            if let Some(ports)=&mut ports {ports.refresh();}
                            if let Some(reader)=&mut hub {if let Err(error)=reader.refresh(event.connection_id) {publish(&updates,Update::Status(error.to_string()),&stop).await?;} }
                        }
                        let effects=local.event(&mut window,event)?;
                        publish_source_effects(&mut window,effects,&updates,&stop).await?;
                        if welcome {
                            // Owner publication precedes any independently owned API result.
                            if supports_hub {
                                hub=Some(RuntimeHub::new(&service,local.client.connection_id()));
                                publish(&updates,Update::HostDirectory(HubUpdate { connection_id:local.client.connection_id(),generation:1,state:HostDirectoryState::Loading {previous:None} }),&stop).await?;
                            } else {publish(&updates,Update::HostDirectory(HubUpdate::unavailable(local.client.connection_id())),&stop).await?;}
                            ports=Some(PortsClient::new(&service,window.lifecycle_token(),supports_hub));
                            if service.is_handoff() {
                                handoff=Some(handoff::Runtime::new(&service,owner));
                            }
                            if supports_hub {
                                remembered=Some(remembered::RuntimeRemembered::new(&service,host_state));
                            }
                            host_reports=host_catalog::HostCatalogReports::new(host_state);
                            if supports_hub {shares=Some(shares::RuntimeShares::new(&service));}
                            // Only a local hub runs `ssh`, so only one asks.
                            if supports_hub {prompts=Some(ssh_prompts::RuntimeSshPrompts::new(&service,notifies_prompts));}
                            settings=Some(RuntimeLocalService::new(&service,local.client.connection_id(),scheme));
                        }
                    }
                }
            }
            updates.enter(None);
            if let Some(ports)=&ports {ports.revalidate(&window);}
            let mut effects=local.reconcile(&mut window)?;
            effects.changed|=window.set_service_silent(local.client.is_silent());
            publish_source_effects(&mut window,effects,&updates,&stop).await?;
            let effects=remotes.reconcile(&mut window)?;
            publish_source_effects(&mut window,effects,&updates,&stop).await?;
            if let Some(memory)=&mut remembered {memory.sync(&window);}
            if hub.is_some() {
                host_reports.sync(&window,known.as_deref().map(HostDirectorySnapshot::directory),|target,screens|local.client.report_host_screens(target,screens));
            }
            if !reconnect_settled {
                let list=remembered.as_ref().and_then(|memory|memory.known()).cloned();
                if let (Some(chosen),Some(list),Some(known))=(reconnect.as_ref(),list,known.as_ref()) {
                    reconnect_settled=true;
                    let named=std::mem::take(&mut lost);
                    for (target,screens) in list.open_hosts() {
                        // The user may have forgotten a host since it was chosen.
                        let is_known=||known.directory().hosts.iter().any(|host|host.target==target);
                        if named.contains(&target) || list.was_lost(&target) {
                            lost.push(target.clone());
                        } else if !(chosen.contains(&target) && is_known()) {
                            continue;
                        }
                        remotes.restore(target,screens);
                    }
                }
            }
            if let Some(known)=&known {
                let effects=remotes.restore_waiting(&mut window,known);
                publish_source_effects(&mut window,effects,&updates,&stop).await?;
            }
            lost.retain(|target|!window.open_hosts().any(|open|open==target));
        }
        Ok::<(),anyhow::Error>(())
    }.await;
    service_lost.store(result.is_err(), Ordering::Release);
    // The cleanup takes the hosts out of the model.
    let left = (result.is_err() && local.welcomed).then(|| (window.clone(), lost));
    service.end_soon();
    let handoff_cleanup = match handoff.take() {
        Some(runtime) => runtime.finish().await.map_err(anyhow::Error::from),
        None => Ok(()),
    };
    let shares_cleanup = match shares.take() {
        Some(shares) => shares.finish().await.map_err(anyhow::Error::from),
        None => Ok(()),
    };
    let prompts_cleanup = match prompts.take() {
        Some(prompts) => prompts.finish().await.map_err(anyhow::Error::from),
        None => Ok(()),
    };
    let (
        settings_cleanup,
        hub_cleanup,
        client_cleanup,
        remote_cleanup,
        ports_cleanup,
        remembered_cleanup,
    ) = tokio::join!(
        async {
            match settings.take() {
                Some(reader) => match reader.finish_with_outcomes().await {
                    Ok(outcomes) => {
                        // Closing must not wait for a UI that has stopped draining.
                        // Preserve final write uncertainty while a sink is available.
                        for outcome in outcomes {
                            updates.try_send(Update::SettingsWrite(outcome));
                        }
                        Ok(())
                    }
                    Err(error) => Err(anyhow::Error::from(error)),
                },
                None => Ok(()),
            }
        },
        async {
            match hub.take() {
                Some(reader) => reader.finish().await.map_err(anyhow::Error::from),
                None => Ok(()),
            }
        },
        async { local.client.finish().await.map_err(anyhow::Error::from) },
        async {
            remotes
                .finish(&mut window)
                .await
                .map_err(anyhow::Error::from)
        },
        async {
            match ports.take() {
                Some(ports) => ports.finish().await.map_err(anyhow::Error::from),
                None => Ok(()),
            }
        },
        async {
            match remembered.take() {
                Some(memory) => memory.finish().await.map_err(anyhow::Error::from),
                None => Ok(()),
            }
        },
    );
    drop(ports);
    drop(settings);
    drop(hub);
    drop(remembered);
    drop(handoff);
    drop(shares);
    drop(prompts);
    let ended = finish_owned_run(
        service,
        result,
        settings_cleanup
            .and(hub_cleanup)
            .and(client_cleanup)
            .and(remote_cleanup)
            .and(ports_cleanup)
            .and(remembered_cleanup)
            .and(handoff_cleanup)
            .and(shares_cleanup)
            .and(prompts_cleanup),
        &cleanup_complete,
        &stop,
        &fails,
    )
    .await;
    if let (Err(error), Some((left, lost))) = (&ended, left) {
        let reason = format!("{error:#}");
        // It fails only when the application ends.
        let _ = ended::show_what_is_left(left, lost, commands, &updates, &reason, &stop).await;
    }
    ended
}

fn validate_worker_command_source(
    window: &WindowWorkspace,
    command: &Command,
) -> std::io::Result<()> {
    let expected = if local_command(&command.kind) {
        Some(window.lifecycle_token())
    } else {
        command
            .source
            .and_then(|captured| window.execution_token(captured.source_id()))
    }
    .ok_or_else(|| {
        crate::connection::invalid("Command belongs to an unavailable source connection")
    })?;
    command.validate_source(expected)
}

fn local_command(kind: &CommandKind) -> bool {
    matches!(
        kind,
        CommandKind::ConnectHost { .. }
            | CommandKind::CreateRemoteScreen { .. }
            | CommandKind::RequestHostUpdate { .. }
            | CommandKind::ConfirmHostUpdate { .. }
            | CommandKind::DismissHostUpdate { .. }
            | CommandKind::RefreshBackendVersion
            | CommandKind::Handoff(_)
            | CommandKind::ManageForward { .. }
            | CommandKind::RefreshForwards
            | CommandKind::ManageShare { .. }
            | CommandKind::RefreshShares
            | CommandKind::AnswerSshPrompt { .. }
            | CommandKind::CancelForwardOpen { .. }
            | CommandKind::ManageHost { .. }
            | CommandKind::WithdrawHostConnect { .. }
            | CommandKind::ReleaseHostBrowsing
            | CommandKind::RetryHost { .. }
            | CommandKind::CancelHost { .. }
            | CommandKind::ReleaseHostBrowse { .. }
            | CommandKind::CloseHost { .. }
            | CommandKind::DetachRemoteScreen { .. }
            | CommandKind::SwitchScreen(_)
            | CommandKind::SetCompact(_)
            | CommandKind::MoveScreen { .. }
            | CommandKind::CycleScreen { .. }
            | CommandKind::RefreshHostDirectory { .. }
            | CommandKind::TemplateApi { .. }
            | CommandKind::Zoom { .. }
            | CommandKind::SetColorScheme { .. }
            | CommandKind::UpdateSettings { .. }
            | CommandKind::SetDrawerVisibility { .. }
            | CommandKind::CreateScreen(_)
            | CommandKind::ProfileTab {
                program: crate::shell_profiles::TabProgram::Shell(_)
                    | crate::shell_profiles::TabProgram::Agent {
                        launch: crate::shell_profiles::AgentLaunch { expert: true, .. },
                        ..
                    },
                ..
            }
            | CommandKind::OpenWindow { .. }
            | CommandKind::CloseWindow
            | CommandKind::MoveScreenToWindow { .. }
            | CommandKind::MoveScreensToWindow { .. }
    ) || matches!(kind,CommandKind::RequestClose {plan,..} if plan.target==CloseTarget::Window)
}
fn select_window_screen(
    window: &mut WindowWorkspace,
    local: &mut source::SourceRuntime,
    remotes: &mut remote::Remotes<'_>,
    key: &ScreenKey,
) -> std::io::Result<()> {
    if key.source_id() == local.id() {
        window
            .source_mut(local.id())
            .expect("local source")
            .switch_screen(&local.client, key.screen_id())?;
    }
    window.select(window.lifecycle_token(), key)?;
    local.cancel_created_follow();
    remotes.cancel_created_follow();
    local.withdraw_visibility(window.window());
    Ok(())
}

/// Hand an opened Screen to window `target`; its shown panes stay shown.
fn move_screen(
    window: &mut WindowWorkspace,
    local: &mut source::SourceRuntime,
    remotes: &mut remote::Remotes<'_>,
    target: WindowId,
    key: &ScreenKey,
) -> std::io::Result<()> {
    let from = window
        .holder(key)
        .ok_or_else(|| crate::connection::invalid("Screen reference is no longer open"))?;
    window.move_screen_to_window(key, target)?;
    move_visibility(local, remotes, from, target, key);
    Ok(())
}

/// Hand several opened Screens to window `target`. They are moved from the
/// last to the first, so the first one is the Screen the target shows; a
/// Screen that is gone meanwhile is left out.
fn move_screens(
    window: &mut WindowWorkspace,
    local: &mut source::SourceRuntime,
    remotes: &mut remote::Remotes<'_>,
    target: WindowId,
    keys: &[ScreenKey],
) -> std::io::Result<()> {
    let mut moved = false;
    for key in keys.iter().rev() {
        moved |= move_screen(window, local, remotes, target, key).is_ok();
    }
    if moved {
        Ok(())
    } else {
        Err(crate::connection::invalid(
            "None of the Screens is open any more",
        ))
    }
}

fn move_visibility(
    local: &mut source::SourceRuntime,
    remotes: &mut remote::Remotes<'_>,
    from: WindowId,
    to: WindowId,
    key: &ScreenKey,
) {
    if from == to {
        return;
    }
    if key.source_id() == local.id() {
        local.move_visibility(from, to, key.screen_id());
    } else {
        remotes.move_visibility(key.source_id(), from, to, key.screen_id());
    }
}

fn move_window_screen(
    window: &mut WindowWorkspace,
    local: &source::SourceRuntime,
    owner: SourceToken,
    screen: &ScreenKey,
    before: Option<&ScreenKey>,
) -> std::io::Result<bool> {
    if !window.validate_screen_move(owner, screen, before)? {
        return Ok(false);
    }
    if screen.source_id() == local.id() {
        window
            .source_mut(local.id())
            .ok_or_else(|| crate::connection::invalid("Local source is gone"))?
            .move_screen(
                &local.client,
                screen.screen_id(),
                before.map(ScreenKey::screen_id),
            )
    } else {
        window.move_opened_screen(owner, screen, before)
    }
}

fn adjacent_screen(window: &WindowWorkspace, step: TabStep) -> Option<ScreenKey> {
    let current = window.shown_key()?;
    let opened = window.opened();
    let index = opened.iter().position(|entry| entry.key() == &current)?;
    let next = match step {
        TabStep::Previous => index.checked_sub(1)?,
        TabStep::Next => index.checked_add(1)?,
    };
    opened.get(next).map(|entry| entry.key().clone())
}

// One accepted local-owner Screens navigation cannot leave browsing demand
// behind merely because subsequent remote mutation admission is refused.
fn create_remote_screen(
    window: &mut WindowWorkspace,
    local: &mut source::SourceRuntime,
    remotes: &mut remote::Remotes<'_>,
    host_connects: &mut HostConnects,
    request: crate::workspace::RemoteScreenCreateRequest,
    sender: WindowId,
) -> source::SourceEffects {
    host_connects.clear();
    local.cancel_created_follow();
    remotes.cancel_created_follow();
    let token = request.source();
    let command = Command::new(
        token,
        CommandKind::CreateRemoteScreen {
            request: request.clone(),
        },
    )
    .in_window(sender);
    let result = if local.has_pending_close() {
        Err(anyhow::anyhow!("A window close is pending"))
    } else {
        remotes.command(window, command)
    };
    // Admit the new Screen reference before withdrawing the only demand for
    // an empty host. Otherwise release_browse closes the connection we need.
    remotes.release_all_browse(window);
    match result {
        Ok(mut effects) => {
            effects.changed = true;
            effects
        }
        Err(error) => {
            request.cancel_follow();
            source::SourceEffects {
                changed: true,
                updates: vec![rejected_command(
                    Some(token),
                    &CommandKind::CreateRemoteScreen { request },
                    error.to_string(),
                )],
                ..source::SourceEffects::default()
            }
        }
    }
}

async fn publish_source_effects(
    window: &mut WindowWorkspace,
    mut effects: source::SourceEffects,
    updates: &Outbox,
    stop: &AtomicBool,
) -> anyhow::Result<bool> {
    if let Some(request) = effects.follow_remote_creation {
        effects.changed |= window.follow_remote_creation(&request)?;
    }
    if let Some((creator, key)) = effects.select_created {
        // The window that created the Screen shows it, no other.
        let back = window.window();
        if window.enter(creator) {
            let shown = window.select(window.lifecycle_token(), &key);
            if window.single_window() {
                shown?;
            }
        }
        window.enter(back);
        effects.changed = true;
    }
    if effects.changed {
        publish_model(updates, window, stop).await?;
    }
    for update in effects.updates {
        publish_routed(updates, window, update, stop).await?;
    }
    Ok(effects.close_window)
}

#[cfg(all(test, not(target_os = "windows")))]
fn local_projection(window: &WindowWorkspace) -> Box<crate::workspace::SourceWorkspace> {
    let source = window.local_source();
    assert_eq!(window.lifecycle_token(), source.source_token());
    assert_eq!(
        window.shown_key(),
        source.shown_screen_id().map(|id| source.screen_key(id)),
        "local-only worker publishes a coherent global selection"
    );
    assert!(window
        .opened()
        .iter()
        .all(|entry| entry.key().source_id() == source.source_id()));
    Box::new(source.clone())
}

#[cfg(all(test, not(target_os = "windows")))]
mod close_tests {
    use super::*;
    use crate::workspace::SourceWorkspace;
    use serde_json::json;
    use std::time::Duration;

    async fn next_update(updates: &mut mpsc::Receiver<Update>) -> Update {
        tokio::time::timeout(Duration::from_secs(10), updates.recv())
            .await
            .expect("native close update timeout")
            .expect("native close update channel")
    }

    async fn stable_model(updates: &mut mpsc::Receiver<Update>) -> Box<SourceWorkspace> {
        loop {
            if let Update::Workspace(model) = next_update(updates).await {
                let model = local_projection(&model);
                if model.catalog_initialized()
                    && model.screens().len() == 1
                    && !model.has_pending_create()
                    && model.snapshot().is_some()
                    && !model.routes().is_empty()
                {
                    return model;
                }
            }
        }
    }

    async fn output_contains(updates: &mut mpsc::Receiver<Update>, session: &str, marker: &[u8]) {
        let mut output = Vec::new();
        tokio::time::timeout(Duration::from_secs(15), async {
            loop {
                if let Update::Event { event, .. } = next_update(updates).await {
                    if let Some(chunk) = event.output() {
                        if chunk.session_id == session {
                            output.extend_from_slice(chunk.bytes);
                            if output.windows(marker.len()).any(|part| part == marker) {
                                break;
                            }
                        }
                    }
                }
            }
        })
        .await
        .expect("terminal output marker");
    }

    async fn session_kind(client: &mut crate::Client, kind: &str) {
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let event = client.next_event().await.unwrap().expect("live claimant");
                if event.json().is_some_and(|json| json["type"] == kind) {
                    break;
                }
            }
        })
        .await
        .expect("claimant session event");
    }

    async fn next_appearance(
        reader: &mut RuntimeLocalService<'_>,
    ) -> std::io::Result<Arc<AppearanceSnapshot>> {
        loop {
            if let crate::local_service::LocalServiceUpdate::Appearance(result) =
                reader.next_update().await?
            {
                return result;
            }
        }
    }

    #[tokio::test]
    async fn appearance_runtime_rejects_foreign_refresh_and_finishes_started_setup() {
        use std::{future::Future, task::Poll};
        let (runtime, path) = crate::appearance::local::tests::fixture();
        let service = crate::owned_service::OwnedService::from(
            crate::embedded::EmbeddedService::from_runtime(runtime),
        );
        let connection = uuid::Uuid::new_v4();
        let mut appearance = RuntimeLocalService::new(&service, connection, ColorScheme::Light);
        // Start setup, cancel just the receiving branch, then change the local
        // preference. The owned handshake survives and yields only the latest choice.
        let mut read = Box::pin(next_appearance(&mut appearance));
        std::future::poll_fn(|cx| {
            assert!(read.as_mut().poll(cx).is_pending());
            Poll::Ready(())
        })
        .await;
        drop(read);
        appearance
            .set_scheme(connection, ColorScheme::Dark)
            .unwrap();
        appearance
            .set_scheme(uuid::Uuid::new_v4(), ColorScheme::Light)
            .unwrap();
        let snapshot =
            tokio::time::timeout(Duration::from_secs(5), next_appearance(&mut appearance))
                .await
                .unwrap()
                .unwrap();
        assert_eq!(snapshot.connection_id(), connection);
        assert_eq!(snapshot.os_scheme(), ColorScheme::Dark);
        appearance.settings_changed(uuid::Uuid::new_v4()).unwrap();
        assert!(
            tokio::time::timeout(Duration::from_millis(20), next_appearance(&mut appearance))
                .await
                .is_err()
        );
        drop(snapshot);
        // The runtime also joins cleanup after a refresh has started an API
        // request, rather than only covering shutdown during initial setup.
        appearance.settings_changed(connection).unwrap();
        let mut read = Box::pin(next_appearance(&mut appearance));
        std::future::poll_fn(|cx| {
            assert!(read.as_mut().poll(cx).is_pending());
            Poll::Ready(())
        })
        .await;
        drop(read);
        appearance.finish().await.unwrap();

        // Shutdown immediately after beginning a second setup must await that
        // handshake and close the recovered API stream, even without a snapshot.
        let mut appearance = RuntimeLocalService::new(&service, connection, ColorScheme::Light);
        let mut read = Box::pin(next_appearance(&mut appearance));
        std::future::poll_fn(|cx| {
            assert!(read.as_mut().poll(cx).is_pending());
            Poll::Ready(())
        })
        .await;
        drop(read);
        tokio::time::timeout(Duration::from_secs(5), appearance.finish())
            .await
            .unwrap()
            .unwrap();
        service.close().await.unwrap();
        assert!(!path.exists());
    }

    #[tokio::test]
    async fn settings_recover_on_the_same_service_after_idle_eof() {
        let (runtime, _) = crate::appearance::local::tests::fixture();
        let state = runtime.state.clone();
        let service = crate::owned_service::OwnedService::from(
            crate::embedded::EmbeddedService::from_runtime(runtime),
        );
        let owner = uuid::Uuid::new_v4();
        let mut settings = RuntimeLocalService::new(&service, owner, ColorScheme::Dark);
        let first = next_appearance(&mut settings).await.unwrap();
        // Drain the two other initial reads, then end only the server side.
        settings.next_update().await.unwrap();
        settings.next_update().await.unwrap();
        state.config.write().unwrap().appearance.font_family = "restored".into();
        let clients = &state.client_state.clients;
        clients
            .lock()
            .unwrap()
            .values()
            .next()
            .unwrap()
            .sender
            .close();
        let current = tokio::time::timeout(Duration::from_secs(5), next_appearance(&mut settings))
            .await
            .expect("recovery needs no new settings event")
            .unwrap();
        assert_eq!(current.connection_id(), owner);
        assert_eq!(current.os_scheme(), ColorScheme::Dark);
        assert!(current.generation() > first.generation());
        assert_eq!(current.settings().font_family, "restored");
        settings.finish().await.unwrap();
        assert!(clients.lock().unwrap().is_empty());
        service.close().await.unwrap();
    }

    #[tokio::test]
    async fn appearance_setup_failure_during_close_is_not_a_shutdown_failure() {
        use std::{future::Future, task::Poll};
        let (mut runtime, path) = crate::appearance::local::tests::fixture();
        // Fail native identity validation inside the actual embedded handshake.
        Arc::get_mut(&mut runtime.state).unwrap().instance = "invalid".into();
        let service = crate::owned_service::OwnedService::from(
            crate::embedded::EmbeddedService::from_runtime(runtime),
        );
        let mut appearance =
            RuntimeLocalService::new(&service, uuid::Uuid::new_v4(), ColorScheme::Dark);
        let mut read = Box::pin(next_appearance(&mut appearance));
        std::future::poll_fn(|cx| {
            assert!(read.as_mut().poll(cx).is_pending());
            Poll::Ready(())
        })
        .await;
        drop(read);
        tokio::time::timeout(Duration::from_secs(5), appearance.finish())
            .await
            .unwrap()
            .unwrap();
        service.close().await.unwrap();
        assert!(!path.exists());
    }

    #[tokio::test]
    async fn appearance_worker_failure_keeps_output_and_recovers_from_local_service() {
        if !splitty_core::pty::testing::pty_available() {
            return;
        }
        let (runtime, path) = crate::appearance::local::tests::fixture();
        let state = runtime.state.clone();
        state.config.write().unwrap().appearance.font_family = "x".repeat(4097);
        let service = crate::owned_service::OwnedService::from(
            crate::embedded::EmbeddedService::from_runtime(runtime),
        );
        let (commands, receiver) = mpsc::channel(32);
        let (sender, mut updates) = mpsc::channel(64);
        let stop = Arc::new(AtomicBool::new(false));
        let cleanup = Arc::new(AtomicBool::new(false));
        let worker = tokio::spawn(run_service(
            service,
            receiver,
            sender,
            stop.clone(),
            cleanup.clone(),
            ColorScheme::Light,
        ));
        let mut owner = None;
        let mut ready = None;
        let mut failed = false;
        let mut profile_generation = None;
        while ready.is_none() || !failed || profile_generation.is_none() {
            match next_update(&mut updates).await {
                Update::Workspace(model) => {
                    let model = local_projection(&model);
                    owner = Some(model.connection_id());
                    if model.snapshot().is_some() && !model.routes().is_empty() {
                        ready = Some(model);
                    }
                }
                Update::AppearanceError { connection, reason } => {
                    assert_eq!(
                        Some(connection),
                        owner,
                        "Workspace establishes owner before appearance"
                    );
                    assert!(reason.contains("native limit"));
                    failed = true;
                }
                Update::ShellProfiles(snapshot) => {
                    assert_eq!(
                        Some(snapshot.connection_id()),
                        owner,
                        "workspace owner precedes profiles"
                    );
                    profile_generation = Some(snapshot.generation());
                }
                Update::ShellProfilesError { reason, .. } => {
                    panic!("independent profiles failed: {reason}")
                }
                Update::Appearance(_) => panic!("invalid initial settings were published"),
                _ => {}
            }
        }
        let model = ready.unwrap();
        let scope = model.source_token();
        let pane = model.routes()[0].pane_id.clone();
        let session = model.routes()[0].session_id.clone();
        commands
            .send(Command::new(
                scope,
                CommandKind::Input {
                    route: TerminalToken::new(scope, &pane, &session),
                    bytes: b"printf 'APPEARANCE_%s\\n' 'ALIVE'\n".into(),
                },
            ))
            .await
            .unwrap();
        output_contains(&mut updates, &session, b"APPEARANCE_ALIVE").await;
        state.config.write().unwrap().appearance.font_family = "recovered".into();
        state.shell_profiles.write().unwrap().default_profile_id = "refresh-observed".into();
        state.client_state.broadcast_events(
            &[splitty_core::protocol::ServerEvent::settings_changed(
                json!({}),
            )],
            None,
        );
        let mut refreshed_appearance = None;
        let mut refreshed_profiles = false;
        while refreshed_appearance.is_none() || !refreshed_profiles {
            match next_update(&mut updates).await {
                Update::Appearance(snapshot) => refreshed_appearance = Some(snapshot),
                Update::ShellProfiles(snapshot) => {
                    assert_eq!(snapshot.connection_id(), model.connection_id());
                    assert!(snapshot.generation() > profile_generation.unwrap());
                    assert_eq!(snapshot.state().default_profile_id, "refresh-observed");
                    refreshed_profiles = true;
                }
                Update::ShellProfilesError { reason, .. } => {
                    panic!("profile refresh failed: {reason}")
                }
                Update::AppearanceError { reason, .. } => panic!("refresh failed: {reason}"),
                _ => {}
            }
        }
        let snapshot = refreshed_appearance.unwrap();
        assert_eq!(snapshot.connection_id(), model.connection_id());
        assert_eq!(snapshot.settings().font_family, "recovered");
        assert_eq!(snapshot.os_scheme(), ColorScheme::Light);
        drop(snapshot);
        // A foreign scheme intent followed by a valid owner change must never
        // replace this window's local preference with the foreign choice.
        commands
            .send(Command::new(
                scope,
                CommandKind::SetColorScheme {
                    connection: uuid::Uuid::new_v4(),
                    scheme: ColorScheme::Light,
                },
            ))
            .await
            .unwrap();
        commands
            .send(Command::new(
                scope,
                CommandKind::SetColorScheme {
                    connection: model.connection_id(),
                    scheme: ColorScheme::Dark,
                },
            ))
            .await
            .unwrap();
        loop {
            if let Update::Appearance(snapshot) = next_update(&mut updates).await {
                assert_eq!(snapshot.os_scheme(), ColorScheme::Dark);
                break;
            }
        }
        // A later failed refresh reports status without replacing the last
        // successful snapshot or interrupting the established terminal route.
        state.config.write().unwrap().appearance.font_family = "x".repeat(4097);
        state.client_state.broadcast_events(
            &[splitty_core::protocol::ServerEvent::settings_changed(
                json!({}),
            )],
            None,
        );
        loop {
            match next_update(&mut updates).await {
                Update::AppearanceError { connection, .. } => {
                    assert_eq!(connection, model.connection_id());
                    break;
                }
                Update::Appearance(_) => panic!("failed refresh replaced last valid appearance"),
                _ => {}
            }
        }
        commands
            .send(Command::new(
                scope,
                CommandKind::Input {
                    route: TerminalToken::new(scope, &pane, &session),
                    bytes: b"printf 'REFRESH_%s\\n' 'ALIVE'\n".into(),
                },
            ))
            .await
            .unwrap();
        output_contains(&mut updates, &session, b"REFRESH_ALIVE").await;
        stop.store(true, Ordering::Release);
        tokio::time::timeout(Duration::from_secs(10), worker)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert!(cleanup.load(Ordering::Acquire));
        assert!(state.client_state.clients.lock().unwrap().is_empty());
        drop(updates);
        assert!(!path.exists());
    }

    /// Exercise the production binary route. Driving SourceRuntime::event
    /// directly would miss the worker's fast path for live PTY bytes.
    #[tokio::test]
    async fn worker_restores_background_output_without_a_size_change() {
        if !splitty_core::pty::testing::pty_available() {
            return;
        }
        let (commands, receiver) = mpsc::channel(32);
        let (sender, mut updates) = mpsc::channel(64);
        let stop = Arc::new(AtomicBool::new(false));
        let presence = WindowPresenceCell::default();
        let focused = WindowPresence {
            visible: true,
            focused: true,
        };
        presence.set(focused);
        let worker = tokio::spawn(run_service_with_presence(
            crate::EmbeddedService::isolated(),
            receiver,
            sender,
            Signals {
                stop: stop.clone(),
                ..Signals::default()
            },
            ColorScheme::Dark,
            presence.clone(),
            Vec::new(),
        ));
        let model = stable_model(&mut updates).await;
        let source = model.source_token();
        let route = model.routes().remove(0);
        let session = &route.session_id;
        let screen = model.screen_key(model.shown_screen_id().unwrap());
        let token = TerminalToken::new(source, &route.pane_id, session);
        for kind in [
            CommandKind::ResizePane {
                route_generation: model.route_generation(),
                screen: screen.clone(),
                route: token.clone(),
                cols: 93,
                rows: 27,
            },
            CommandKind::Visible {
                route_generation: model.route_generation(),
                screen: Some(screen),
                panes: vec![route.pane_id],
            },
        ] {
            commands.send(Command::new(source, kind)).await.unwrap();
        }
        loop {
            if matches!(next_update(&mut updates).await, Update::PtySize {size, ..}
                if (size.cols, size.rows) == (93, 27))
            {
                break;
            }
        }
        presence.set(WindowPresence {
            visible: true,
            focused: false,
        });
        commands
            .send(Command::new(
                source,
                CommandKind::Input {
                    route: token,
                    bytes: b"printf 'AWAY_%s\\n' \"$(stty size)\"\n".into(),
                },
            ))
            .await
            .unwrap();
        output_contains(&mut updates, session, b"AWAY_27 93").await;
        presence.set(focused);
        let mut bytes = Vec::new();
        tokio::time::timeout(Duration::from_secs(12), async {
            loop {
                match next_update(&mut updates).await {
                    Update::PtySize { .. } => panic!("unexpected resize on return"),
                    Update::Event { event, .. } => {
                        let Some(output) =
                            event.terminal_output().filter(|o| o.session_id == session)
                        else {
                            continue;
                        };
                        match output.snapshot {
                            Some(SnapshotPart::Begin { initial, .. }) => assert!(!initial),
                            Some(SnapshotPart::Chunk) => bytes.extend_from_slice(output.bytes),
                            Some(SnapshotPart::Ready) => break,
                            None => {}
                        }
                    }
                    _ => {}
                }
            }
        })
        .await
        .expect("snapshot after focus return");
        assert!(String::from_utf8_lossy(&bytes).contains("AWAY_27 93"));
        stop.store(true, Ordering::Release);
        worker.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn worker_maximize_filters_stale_visibility_and_size_reports_without_losing_output() {
        if !splitty_core::pty::testing::pty_available() {
            return;
        }
        let (commands, receiver) = mpsc::channel(32);
        let (sender, mut updates) = mpsc::channel(64);
        let service = crate::EmbeddedService::isolated();
        let mut other = service.connect().await.unwrap();
        session_kind(&mut other, "mux.welcome").await;
        // Register the competing client before the worker. Its later size
        // report is not legacy activity, so the worker's own activity below
        // keeps it the most recent active claimant under both Active and
        // Latest policies.
        other.activity(false).unwrap();
        other.request_workspace().unwrap();
        session_kind(&mut other, "mux.workspace_snapshot").await;
        let stop = Arc::new(AtomicBool::new(false));
        let cleanup = Arc::new(AtomicBool::new(false));
        let presence = WindowPresenceCell::default();
        let worker = tokio::spawn(run_service_with_presence(
            service,
            receiver,
            sender,
            Signals {
                stop: stop.clone(),
                cleanup_complete: cleanup.clone(),
                ..Signals::default()
            },
            ColorScheme::Dark,
            presence.clone(),
            Vec::new(),
        ));
        let first = stable_model(&mut updates).await;
        let scope = first.source_token();
        let screen = first.shown_screen_id().unwrap().to_owned();
        let connection = first.connection_id();
        let pane_a = first.routes()[0].pane_id.clone();
        // The user acts in the window, which makes the worker's connection
        // active as well: under the default policy the smaller size decides.
        presence.acted();
        commands
            .send(Command::new(
                scope,
                CommandKind::Split {
                    screen: first.screen_key(&screen),
                    pane: pane_a.clone(),
                    axis: Axis::Horizontal,
                },
            ))
            .await
            .unwrap();
        let split = tokio::time::timeout(Duration::from_secs(15), async {
            loop {
                if let Update::Workspace(model) = next_update(&mut updates).await {
                    let model = local_projection(&model);
                    if model.routes().len() == 2
                        && model
                            .routes()
                            .iter()
                            .all(|route| model.session_ready(&route.session_id))
                    {
                        break model;
                    }
                }
            }
        })
        .await
        .expect("split and attachments");
        let pane_b = split
            .routes()
            .into_iter()
            .find(|route| route.pane_id != pane_a)
            .unwrap();
        let slot_a = split
            .screen(&screen)
            .unwrap()
            .snapshot()
            .unwrap()
            .root
            .find_slot(&splitty_core::ids::PaneId::from(pane_a.as_str()))
            .unwrap()
            .id()
            .to_string();
        assert_eq!(split.displayed_panes().len(), 2);
        commands
            .send(Command::new(
                scope,
                CommandKind::Input {
                    route: TerminalToken::new(scope, &pane_a, &pane_b.session_id),
                    bytes: vec![0, 0x80, 0xff],
                },
            ))
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if let Update::Status(status) = next_update(&mut updates).await {
                    if status.contains("Terminal is not attached") {
                        break;
                    }
                }
            }
        })
        .await
        .expect("raw input with a stale pane/session pair is rejected");
        other.attach(&pane_b.session_id).unwrap();
        session_kind(&mut other, "attached").await;
        other.resize(&pane_b.session_id, 120, 40, true).unwrap();
        // The same ordered stream makes the snapshot a barrier for this size
        // report before the worker publishes its smaller 73x19 claim.
        other.resync(&screen).unwrap();
        session_kind(&mut other, "mux.screen_snapshot").await;
        for (pane, session, cols, rows) in [
            (&pane_a, split.session_for(&pane_a).unwrap(), 91, 29),
            (&pane_b.pane_id, pane_b.session_id.as_str(), 73, 19),
        ] {
            commands
                .send(Command::new(
                    scope,
                    CommandKind::ResizePane {
                        route_generation: 0,
                        screen: first.screen_key(&screen),
                        route: TerminalToken::new(scope, pane, session),
                        cols,
                        rows,
                    },
                ))
                .await
                .unwrap();
        }
        commands
            .send(Command::new(
                scope,
                CommandKind::Visible {
                    route_generation: split.route_generation(),
                    screen: Some(first.screen_key(&screen)),
                    panes: vec![pane_a.clone(), pane_b.pane_id.clone()],
                },
            ))
            .await
            .unwrap();
        commands
            .send(Command::new(
                scope,
                CommandKind::Input {
                    route: TerminalToken::new(scope, &pane_b.pane_id, &pane_b.session_id),
                    bytes: b"printf 'BEFORE_%s\\n' \"$(stty size)\"\n".into(),
                },
            ))
            .await
            .unwrap();
        output_contains(&mut updates, &pane_b.session_id, b"BEFORE_19 73").await;

        commands
            .send(Command::new(
                scope,
                CommandKind::SetMaximized {
                    screen: screen.clone(),
                    connection,
                    target: Some(MaximizeTarget {
                        slot: slot_a.clone(),
                        pane: pane_a.clone(),
                    }),
                },
            ))
            .await
            .unwrap();
        loop {
            if let Update::Workspace(model) = next_update(&mut updates).await {
                let model = local_projection(&model);
                if model.maximized_slot_id() == Some(slot_a.as_str()) {
                    assert_eq!(model.displayed_panes(), vec![pane_a.clone()]);
                    assert_eq!(
                        model.session_for(&pane_b.pane_id),
                        Some(pane_b.session_id.as_str())
                    );
                    break;
                }
            }
        }
        // Delayed pre-maximize UI reports may arrive, but cannot reclaim or
        // resize the hidden group. Its session remains attached for output.
        commands
            .send(Command::new(
                scope,
                CommandKind::Visible {
                    route_generation: split.route_generation(),
                    screen: Some(first.screen_key(&screen)),
                    panes: vec![pane_a.clone(), pane_b.pane_id.clone()],
                },
            ))
            .await
            .unwrap();
        commands
            .send(Command::new(
                scope,
                CommandKind::ResizePane {
                    route_generation: 0,
                    screen: first.screen_key(&screen),
                    route: TerminalToken::new(scope, &pane_b.pane_id, &pane_b.session_id),
                    cols: 15,
                    rows: 15,
                },
            ))
            .await
            .unwrap();
        commands
            .send(Command::new(
                scope,
                CommandKind::Input {
                    route: TerminalToken::new(scope, &pane_b.pane_id, &pane_b.session_id),
                    bytes: b"printf 'HIDDEN_%s\\n' \"$(stty size)\"\n".into(),
                },
            ))
            .await
            .unwrap();
        // With no competing claim the PTY could retain 73x19 even if hide was
        // omitted. 120x40 proves this worker really withdrew its claim while
        // keeping hidden output attached and rejecting stale 15x15 reports.
        output_contains(&mut updates, &pane_b.session_id, b"HIDDEN_40 120").await;
        commands
            .send(Command::new(
                scope,
                CommandKind::SetMaximized {
                    screen: screen.clone(),
                    connection,
                    target: None,
                },
            ))
            .await
            .unwrap();
        loop {
            if let Update::Workspace(model) = next_update(&mut updates).await {
                let model = local_projection(&model);
                if model.maximized_slot_id().is_none() && model.displayed_panes().len() == 2 {
                    break;
                }
            }
        }
        commands
            .send(Command::new(
                scope,
                CommandKind::Visible {
                    screen: Some(first.screen_key(&screen)),
                    route_generation: split.route_generation(),
                    panes: vec![pane_a, pane_b.pane_id.clone()],
                },
            ))
            .await
            .unwrap();
        commands
            .send(Command::new(
                scope,
                CommandKind::Input {
                    route: TerminalToken::new(scope, &pane_b.pane_id, &pane_b.session_id),
                    bytes: b"printf 'RESTORED_%s\\n' \"$(stty size)\"\n".into(),
                },
            ))
            .await
            .unwrap();
        output_contains(&mut updates, &pane_b.session_id, b"RESTORED_19 73").await;
        other.finish().await.unwrap();
        stop.store(true, Ordering::Release);
        tokio::time::timeout(Duration::from_secs(10), worker)
            .await
            .expect("owned worker cleanup")
            .unwrap()
            .unwrap();
        assert!(cleanup.load(Ordering::Acquire));
    }

    #[test]
    fn pre_discovery_close_requires_exact_confirmed_unknown_window_scope() {
        let plan = ClosePlan::startup_window(3);
        assert!(validate_pre_discovery_close(&plan, true).is_ok());
        assert!(validate_pre_discovery_close(&plan, false).is_err());
        let mut changed = plan;
        changed.target = CloseTarget::Screen {
            screen: "other".into(),
        };
        assert!(validate_pre_discovery_close(&changed, true).is_err());
    }

    #[tokio::test]
    async fn early_run_failure_still_awaits_real_owned_service_cleanup() {
        let service = crate::EmbeddedService::isolated();
        let completed = AtomicBool::new(false);
        let stop = AtomicBool::new(false);
        let error = finish_owned_run(
            service.into(),
            Err(anyhow::anyhow!("connection failed before client admission")),
            Ok(()),
            &completed,
            &stop,
            &AtomicBool::new(false),
        )
        .await
        .unwrap_err();
        assert!(error.to_string().contains("connection failed"));
        assert!(
            completed.load(Ordering::Acquire),
            "actual service.close completed before failure returned"
        );
    }

    /// Another start after a failure finds the terminals only if the helper has
    /// waited.
    #[cfg(unix)]
    #[tokio::test]
    async fn only_an_app_that_quits_tells_its_helper_so() {
        let failed = || Err(anyhow::anyhow!("the connection broke"));
        for (result, stopped, fails, quits) in [
            (Ok(()), false, false, true),
            (failed(), true, false, true),
            (failed(), false, false, false),
            (Ok(()), true, true, false),
        ] {
            let heard =
                std::env::temp_dir().join(format!("splitty-heard-{}", uuid::Uuid::new_v4()));
            let service = crate::owned_service::OwnedService::with_last_words(&heard).await;
            let [completed, stop, fails] = [false, stopped, fails].map(AtomicBool::new);
            finish_owned_run(service, result, Ok(()), &completed, &stop, &fails)
                .await
                .ok();
            assert!(completed.load(Ordering::Acquire));
            let words = std::fs::read_to_string(&heard).unwrap();
            assert_eq!(words.contains("closed"), quits, "{words}");
            std::fs::remove_file(heard).unwrap();
        }
    }

    #[tokio::test]
    async fn rejected_close_keeps_worker_available_for_new_approved_close() {
        let (commands, receiver) = mpsc::channel(16);
        let (sender, mut updates) = mpsc::channel(64);
        let worker = Worker::start_isolated(receiver, sender);
        let model = stable_model(&mut updates).await;
        let scope = model.source_token();
        commands
            .send(Command {
                window: crate::workspace::WindowId::FIRST,
                source: None,
                kind: CommandKind::RequestClose {
                    plan: ClosePlan::startup_window(1),
                    confirmed: false,
                },
            })
            .await
            .unwrap();
        loop {
            if let Update::CloseRejected { request_id, .. } = next_update(&mut updates).await {
                assert_eq!(request_id, 1);
                break;
            }
        }
        let plan = model.assess_close(2, CloseTarget::Window).unwrap();
        commands
            .send(Command {
                window: crate::workspace::WindowId::FIRST,
                source: Some(scope),
                kind: CommandKind::RequestClose {
                    plan,
                    confirmed: true,
                },
            })
            .await
            .unwrap();
        loop {
            match next_update(&mut updates).await {
                Update::WindowCloseApproved { request_id, .. } => {
                    assert_eq!(request_id, 2);
                    break;
                }
                Update::CloseRejected { reason, .. } => {
                    panic!("healthy worker rejected fresh close: {reason}")
                }
                _ => {}
            }
        }
        worker.shutdown().unwrap();
    }

    #[test]
    fn old_snapshot_and_unscoped_late_failure_wait_for_ordered_close_barrier() {
        let target = CloseTarget::Pane {
            screen: "screen".into(),
            pane: "pane".into(),
        };
        let mut close = PendingClose {
            source: None,
            request_id: 7,
            target: target.clone(),
            barrier_generation: 4,
            catalog_barrier_seen: false,
            failure: None,
        };
        assert!(close.is_duplicate(7));
        assert!(!close.is_duplicate(8));
        assert!(
            close.settlement(true, true, false).is_none(),
            "old removed-pane snapshot cannot settle"
        );
        close.observe_failure(&json!({"op":"close_pane","screenId":"screen"}));
        assert!(
            close.failure.is_some(),
            "paneId is not required in server failure"
        );
        assert!(!close.observe_catalog(Some(3)));
        assert!(
            close.settlement(true, true, false).is_none(),
            "old catalog cannot release failure"
        );
        assert!(close.observe_catalog(Some(4)));
        assert!(close.settlement(true, false, true).unwrap().is_err());
        let mut next = PendingClose {
            source: None,
            request_id: 8,
            target,
            barrier_generation: 5,
            catalog_barrier_seen: false,
            failure: None,
        };
        assert!(!next.observe_catalog(Some(4)));
        assert!(next.settlement(true, true, false).is_none());
        assert!(next.observe_catalog(Some(5)));
        assert!(
            next.settlement(true, false, false).is_none(),
            "rejected or absent snapshot cannot prove pane removal"
        );
        assert!(next.settlement(true, true, false).unwrap().is_ok());
    }

    #[tokio::test]
    async fn stale_close_request_cannot_lower_worker_high_water() {
        let (commands, receiver) = mpsc::channel(16);
        let (sender, mut updates) = mpsc::channel(64);
        let worker = Worker::start_isolated(receiver, sender);
        let model = loop {
            if let Update::Workspace(model) = next_update(&mut updates).await {
                let model = local_projection(&model);
                break model;
            }
        };
        let invalid = |request_id| {
            let mut plan = model.assess_close(request_id, CloseTarget::Window).unwrap();
            plan.affected.clear();
            Command::close(plan, true)
        };
        commands.send(invalid(10)).await.unwrap();
        let mut rejections = Vec::new();
        for request in [2, 5, 10] {
            commands.send(invalid(request)).await.unwrap();
        }
        while rejections.len() < 4 {
            if let Update::CloseRejected {
                request_id, reason, ..
            } = next_update(&mut updates).await
            {
                rejections.push((request_id, reason));
            }
        }
        assert_eq!(
            rejections.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
            vec![10, 2, 5, 10]
        );
        assert!(rejections[1..]
            .iter()
            .all(|(_, reason)| reason.contains("stale")));
        assert!(model.connection_id().to_string().len() > 10);
        worker.shutdown().unwrap();
    }

    #[tokio::test]
    async fn approved_window_close_completes_owned_service_cleanup() {
        let (commands, receiver) = mpsc::channel(16);
        let (sender, mut updates) = mpsc::channel(64);
        let worker = Worker::start_isolated(receiver, sender);
        let model = stable_model(&mut updates).await;
        let scope = model.source_token();
        let plan = model.assess_close(1, CloseTarget::Window).unwrap();
        commands
            .send(Command {
                window: crate::workspace::WindowId::FIRST,
                source: Some(scope),
                kind: CommandKind::RequestClose {
                    plan: plan.clone(),
                    confirmed: true,
                },
            })
            .await
            .unwrap();
        commands
            .send(Command::new(
                scope,
                CommandKind::CreateScreen(Some("must not run".into())),
            ))
            .await
            .unwrap();
        loop {
            if let Update::WindowCloseApproved { request_id, source } =
                next_update(&mut updates).await
            {
                assert_eq!(request_id, 1);
                assert_eq!(source, plan.source_token());
                break;
            }
        }
        let completed = worker.cleanup_complete.clone();
        loop {
            match tokio::time::timeout(Duration::from_secs(10), updates.recv())
                .await
                .expect("owned worker did not finish after approval")
            {
                Some(Update::Workspace(model)) => {
                    let model = local_projection(&model);
                    assert!(
                        model
                            .screens()
                            .iter()
                            .all(|screen| screen.name.as_deref() != Some("must not run")),
                        "a mutation queued after approved close must not execute"
                    );
                }
                Some(_) => {}
                None => break,
            }
        }
        assert!(
            completed.load(Ordering::Acquire),
            "owned cleanup completed before update channel closure"
        );
        worker.shutdown().unwrap();
    }
}

#[cfg(all(test, not(target_os = "windows")))]
mod profile_launch_tests;

#[cfg(all(test, not(target_os = "windows")))]
mod zoom_tests;

#[cfg(all(test, not(target_os = "windows")))]
mod files_tests;

#[cfg(all(test, not(target_os = "windows")))]
mod transfer_tests;

#[cfg(all(test, not(target_os = "windows")))]
mod navigation_tests;

#[cfg(all(test, not(target_os = "windows")))]
mod windows_tests;

#[cfg(all(test, not(target_os = "windows")))]
mod hub_tests;

#[cfg(all(test, not(target_os = "windows")))]
mod floating_tests;
#[cfg(all(test, not(target_os = "windows")))]
mod template_tests;

#[cfg(all(test, not(target_os = "windows")))]
mod source_tests;

#[cfg(test)]
mod startup_tests {
    use super::*;
    use crate::owned_service::{LocalBackend, StartupPhase, WslPreparation};

    /// A preparation's phases reach the window in order, and its failure is
    /// reported as the local service's failure; nothing is started after it.
    #[test]
    fn a_failed_preparation_reports_its_phase_and_then_its_reason() {
        let (_commands, receiver) = mpsc::channel(4);
        let (sender, mut updates) = mpsc::channel(8);
        let preparation = WslPreparation::spawn(|progress| {
            progress.phase(StartupPhase::StartingDistribution("Ubuntu".into()));
            Err("The WSL distribution 'Ubuntu' could not be inspected: no error output".into())
        })
        .unwrap();
        let worker = Worker::start_with_backend(
            receiver,
            sender,
            ColorScheme::Dark,
            LocalBackend::Preparing(preparation),
            Vec::new(),
        );
        let mut received = Vec::new();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while received.len() < 2 {
            assert!(std::time::Instant::now() < deadline, "{received:?}");
            match updates.try_recv() {
                Ok(Update::Startup(phase)) => received.push(format!("{phase:?}")),
                Ok(Update::LocalServiceFailed(reason)) => received.push(reason),
                Ok(_) => {}
                Err(_) => std::thread::sleep(Duration::from_millis(5)),
            }
        }
        assert_eq!(
            received,
            [
                format!("{:?}", StartupPhase::StartingDistribution("Ubuntu".into())),
                "The WSL distribution 'Ubuntu' could not be inspected: no error output".into()
            ]
        );
        assert!(worker.shutdown().is_err(), "the start failed");
    }

    /// The reason is not lost where the window has yet to read what was before,
    /// and it holds up nobody once the window reads nothing more.
    #[test]
    fn a_failure_waits_for_a_window_that_is_behind() {
        for reads in [true, false] {
            let (_commands, receiver) = mpsc::channel(1);
            let (sender, mut updates) = mpsc::channel(1);
            let (failed, fails) = std::sync::mpsc::channel();
            let preparation = WslPreparation::spawn(move |progress| {
                progress.phase(StartupPhase::FindingDistribution);
                failed.send(()).unwrap();
                Err("WSL is not installed.".into())
            })
            .unwrap();
            let backend = LocalBackend::Preparing(preparation);
            let scheme = ColorScheme::Dark;
            let worker = Worker::start_with_backend(receiver, sender, scheme, backend, Vec::new());
            fails.recv_timeout(Duration::from_secs(5)).unwrap();
            // Long enough for the worker to have the failure as well.
            std::thread::sleep(Duration::from_millis(200));
            if reads {
                let phase = updates.blocking_recv();
                assert!(matches!(phase, Some(Update::Startup(_))));
                let reason = updates.blocking_recv();
                assert!(
                    matches!(reason, Some(Update::LocalServiceFailed(why)) if why == "WSL is not installed.")
                );
            }
            let since = std::time::Instant::now();
            assert!(worker.shutdown().is_err());
            assert!(since.elapsed() < Duration::from_secs(2));
        }
    }

    /// Closing the window during the preparation is no failure: the worker
    /// ends the preparation, waits for it and starts nothing.
    #[test]
    fn a_stop_during_the_preparation_ends_it_without_an_error() {
        let (_commands, receiver) = mpsc::channel(4);
        let (sender, mut updates) = mpsc::channel(8);
        let ended = Arc::new(AtomicBool::new(false));
        let observed = ended.clone();
        let preparation = WslPreparation::spawn(move |progress| {
            progress.phase(StartupPhase::FindingDistribution);
            while !progress.stop().load(Ordering::Acquire) {
                std::thread::sleep(Duration::from_millis(5));
            }
            observed.store(true, Ordering::Release);
            Err("The start was cancelled.".into())
        })
        .unwrap();
        let worker = Worker::start_with_backend(
            receiver,
            sender,
            ColorScheme::Dark,
            LocalBackend::Preparing(preparation),
            Vec::new(),
        );
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            assert!(std::time::Instant::now() < deadline);
            match updates.try_recv() {
                Ok(Update::Startup(StartupPhase::FindingDistribution)) => break,
                Ok(_) => {}
                Err(_) => std::thread::sleep(Duration::from_millis(5)),
            }
        }
        let cleanup = worker.cleanup_complete.clone();
        worker.shutdown().unwrap();
        assert!(ended.load(Ordering::Acquire), "the preparation was joined");
        assert!(
            cleanup.load(Ordering::Acquire),
            "no service was left behind"
        );
        while let Ok(update) = updates.try_recv() {
            assert!(
                !matches!(
                    update,
                    Update::Startup(StartupPhase::StartingBackend(_))
                        | Update::LocalServiceFailed(_)
                ),
                "nothing started or failed after the stop"
            );
        }
    }
}

#[cfg(all(test, target_os = "windows"))]
mod windows_startup_tests {
    use super::*;
    #[test]
    fn missing_explicit_backend_finishes_but_does_not_claim_successful_cleanup() {
        let (_commands, receiver) = mpsc::channel(4);
        let (updates, _receiver) = mpsc::channel(4);
        let worker = Worker::start_isolated(receiver, updates);
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !worker.finished.load(Ordering::Acquire) {
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!worker.cleanup_complete.load(Ordering::Acquire));
        assert!(worker.shutdown().is_err());
    }
}

#[cfg(all(test, not(target_os = "windows")))]
mod ports_tests;

#[cfg(all(test, not(target_os = "windows")))]
mod program_status_tests;
