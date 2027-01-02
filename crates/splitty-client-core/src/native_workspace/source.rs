//! The one session driver shared by local and deliberately opened host sources.
//! Canonical models stay in WindowWorkspace; this owns only one Client's controls.
use super::*;
use crate::{
    workspace::{RemoteScreenCreateRequest, SourceId, SourceKind, WorkspaceDelta},
    Client,
};
use splitty_core::mux;
use splitty_core::protocol::message_type::MessageType;
use std::{io, time::Instant};

#[derive(Default)]
pub(super) struct SourceEffects {
    pub observation_error: Option<String>,
    pub changed: bool,
    pub close_window: bool,
    /// The Screen a window created, to show in that window.
    pub select_created: Option<(WindowId, ScreenKey)>,
    pub follow_remote_creation: Option<RemoteScreenCreateRequest>,
    pub updates: Vec<Update>,
}
impl SourceEffects {
    fn push(&mut self, update: Update) {
        self.updates.push(update);
    }
}
/// What one window shows of a source.
#[derive(Default)]
struct ShownByWindow {
    /// The Screen the window reported its panes for.
    screen: Option<String>,
    panes: HashSet<String>,
    /// The tab groups, as (Screen, slot), of those panes.
    slots: HashSet<(String, String)>,
}
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Exposure {
    Hidden,
    Visible,
    Focused,
}

pub(super) struct SourceRuntime {
    pub client: Client,
    owner: SourceToken,
    pub welcomed: bool,
    /// What this connection's `mux.welcome` listed; none before it.
    capabilities: Vec<String>,
    catalog_requests: HashMap<uuid::Uuid, Instant>,
    workspace_refresh: WorkspaceRefresh,
    attached: HashSet<String>,
    visible: HashSet<String>,
    /// The panes the client's windows show, together.
    desired_visible: HashSet<String>,
    /// The tab groups, as (Screen, slot), of the panes the windows show.
    /// Their other terminal tabs follow the shown tab's measured size.
    shown_slots: HashSet<(String, String)>,
    /// What each window shows of this source: its panes and their tab groups.
    shown_by: HashMap<WindowId, ShownByWindow>,
    owned_sessions: HashSet<String>,
    closed_sessions: HashSet<String>,
    pending_hide: HashSet<String>,
    pending_resize: HashSet<String>,
    /// Sessions whose attach fell back to byte replay. Only their first
    /// size report asks the server to redraw at an unchanged size.
    redraw_pending: HashSet<String>,
    /// Sessions that changed while another Screen, tab or window had the
    /// user's attention. One request covers the whole background interval.
    background_changes: HashMap<String, Exposure>,
    /// What this connection's server still has to hear for its size policy.
    presence: presence::ConnectionPresence,
    /// The windows' presence, read when a welcome is greeted.
    window_presence: presence::WindowPresences,
    /// The latest valid PTY size of each owned session (`size` events).
    pty_sizes: HashMap<String, presence::PtySize>,
    /// The size the window last reported for each session's pane, in the
    /// current route generation. A session without one is not reported.
    sizes: HashMap<String, (u16, u16)>,
    /// The size this connection last reported for each session, until the
    /// session is hidden, detached, closed or attached again.
    reported: HashMap<String, (u16, u16)>,
    refresh_error: Option<String>,
    control_error: Option<String>,
    /// The highest close request ID seen from each window; windows draw IDs
    /// from disjoint ranges (`window_id.ordinal() << 32`), so staleness is
    /// monotonic per window rather than across windows.
    last_close_request: HashMap<WindowId, u64>,
    pending_close: Option<PendingClose>,
    select_created: Option<(WindowId, String)>,
    files: files::FileTransfers,
    viewers: viewers::Viewers,
    folder_requests: folder_requests::FolderRequests,
    checkouts: checkouts::Checkouts,
    editors: editors::EditorRequests,
    /// Template extractions under way: the request's wire ID with the
    /// connection that keeps templates and the window's request.
    extractions: HashMap<String, (uuid::Uuid, uuid::Uuid)>,
    /// Close assessments under way: the request's wire ID with the window's
    /// close request (`mux-protocol`, Close Assessment).
    assessments: HashMap<String, u64>,
    /// Whether an empty local workspace gets a Screen at the start.
    first_screen: bool,
}
impl SourceRuntime {
    pub fn new(client: Client, owner: SourceToken) -> Self {
        Self {
            client,
            owner,
            welcomed: false,
            capabilities: Vec::new(),
            catalog_requests: HashMap::new(),
            workspace_refresh: WorkspaceRefresh::default(),
            attached: HashSet::new(),
            visible: HashSet::new(),
            desired_visible: HashSet::new(),
            shown_slots: HashSet::new(),
            shown_by: HashMap::new(),
            owned_sessions: HashSet::new(),
            closed_sessions: HashSet::new(),
            pending_hide: HashSet::new(),
            pending_resize: HashSet::new(),
            redraw_pending: HashSet::new(),
            background_changes: HashMap::new(),
            presence: presence::ConnectionPresence::default(),
            window_presence: presence::WindowPresences::default(),
            pty_sizes: HashMap::new(),
            sizes: HashMap::new(),
            reported: HashMap::new(),
            refresh_error: None,
            control_error: None,
            last_close_request: HashMap::new(),
            pending_close: None,
            select_created: None,
            files: files::FileTransfers::default(),
            viewers: viewers::Viewers::default(),
            folder_requests: folder_requests::FolderRequests::default(),
            checkouts: checkouts::Checkouts::default(),
            editors: editors::EditorRequests::default(),
            extractions: HashMap::new(),
            assessments: HashMap::new(),
            first_screen: true,
        }
    }
    /// Whether an empty local workspace gets its first Screen at the start.
    pub fn with_first_screen(mut self, create: bool) -> Self {
        self.first_screen = create;
        self
    }
    /// Greet welcomes with the presence of this window; until set, the
    /// window counts as not in use.
    pub fn with_window_presence(mut self, presence: impl Into<presence::WindowPresences>) -> Self {
        self.window_presence = presence.into();
        self
    }
    /// The user acted in the window while it showed a Screen of this source.
    pub fn acted(&mut self) {
        self.presence.acted(std::time::Instant::now());
    }
    /// The window was hidden: this connection is not in use.
    pub fn hidden(&mut self) {
        self.presence.hidden();
    }
    pub fn owner(&self) -> SourceToken {
        self.owner
    }
    pub fn id(&self) -> SourceId {
        self.owner.source_id()
    }

    fn terminal_state_supported(&self) -> bool {
        self.presence.supported()
            && self
                .capabilities
                .iter()
                .any(|name| name == capability::TERMINAL_STATE)
    }

    fn exposure(&self, pane: &str) -> Exposure {
        let Some((id, _)) = self
            .shown_by
            .iter()
            .find(|(_, shown)| shown.panes.contains(pane))
        else {
            return Exposure::Hidden;
        };
        let presence = self.window_presence.get(*id);
        if presence.in_use() {
            Exposure::Focused
        } else if presence.visible {
            Exposure::Visible
        } else {
            Exposure::Hidden
        }
    }

    /// Both worker transports bypass JSON processing for PTY frames.
    /// Observe the bytes here before handing their delivery charge to the UI.
    pub(super) fn binary_event(&mut self, window: &WindowWorkspace, event: Box<Event>) -> Update {
        if let Some(output) = event.output().filter(|output| !output.replay) {
            if let Some(model) = window.source(self.id()).filter(|model| {
                event.connection_id == self.owner.connection_id()
                    && model.source_token() == self.owner
            }) {
                self.note_background_change(model, output.session_id);
            }
        }
        Update::Event {
            source: self.owner,
            event,
        }
    }

    fn note_background_change(&mut self, model: &SourceWorkspace, session: &str) {
        if self.background_changes.get(session) == Some(&Exposure::Hidden)
            || !self.attached.contains(session)
            || !self.terminal_state_supported()
        {
            return;
        }
        let Some(pane) = model.pane_for(session) else {
            return;
        };
        let exposure = self.exposure(pane);
        if exposure != Exposure::Focused {
            self.background_changes
                .entry(session.to_owned())
                .and_modify(|previous| *previous = (*previous).min(exposure))
                .or_insert(exposure);
        }
    }
    /// Window `window` no longer shows what it reported.
    pub fn withdraw_visibility(&mut self, window: WindowId) {
        self.shown_by.remove(&window);
    }
    /// The panes of `screen` that window `from` shows are shown by window
    /// `to` from now on, until `to` reports what it measures.
    pub fn move_visibility(&mut self, from: WindowId, to: WindowId, screen: &str) {
        if self
            .shown_by
            .get(&from)
            .is_some_and(|shown| shown.screen.as_deref() == Some(screen))
        {
            if let Some(shown) = self.shown_by.remove(&from) {
                self.shown_by.insert(to, shown);
            }
        }
    }
    pub fn has_pending_close(&self) -> bool {
        self.pending_close.is_some()
    }
    pub fn cancel_created_follow(&mut self) {
        self.select_created = None;
    }
    pub fn begin_observation(&mut self, window: &mut WindowWorkspace) -> io::Result<()> {
        let mut model = window
            .source_mut(self.id())
            .ok_or_else(|| crate::connection::invalid("source is gone"))?;
        self.workspace_refresh.begin(&mut model)
    }
    pub fn observation_pending(&self, window: &WindowWorkspace) -> bool {
        window
            .source(self.id())
            .is_some_and(|model| self.workspace_refresh.observation_pending(model))
    }
    pub fn observation_active(&self) -> bool {
        self.workspace_refresh.observation_active()
    }
    pub fn abort_observation(
        &mut self,
        window: &mut WindowWorkspace,
        reason: &str,
    ) -> SourceEffects {
        let mut out = SourceEffects::default();
        if let Some(mut model) = window.source_mut(self.id()) {
            self.workspace_refresh
                .abort_observation(&mut model, reason.into());
            if let Some(close) = self.pending_close.take() {
                out.push(Update::CloseRejected {
                    source: close.source,
                    request_id: close.request_id,
                    reason: reason.into(),
                });
            }
            out.changed = true;
        }
        out
    }
    pub fn reject_pending_close_on_loss(&mut self) -> Option<Update> {
        self.pending_close.take().map(|close| Update::CloseRejected {
            source: close.source,
            request_id: close.request_id,
            reason: "Connection lost before close completion was confirmed; its outcome is uncertain".into(),
        })
    }
    /// Whether `pane` is a viewer pane of this connection's Screens.
    fn viewer_known(&self, window: &WindowWorkspace, pane: &str) -> bool {
        window.source(self.id()).is_some_and(|model| {
            model.is_ready()
                && model
                    .screen_for(pane)
                    .and_then(|screen| model.screen(screen))
                    .and_then(|screen| screen.snapshot())
                    .is_some_and(|screen| {
                        screen
                            .panes
                            .values()
                            .any(|entry| entry.id.as_str() == pane && entry.viewer.is_some())
                    })
        })
    }

    /// What the server is taken to have announced, as an older one would.
    #[cfg(test)]
    pub(super) fn announce_only(&mut self, capabilities: &[&str]) {
        self.capabilities = capabilities.iter().map(|name| (*name).to_owned()).collect();
    }

    pub fn command(
        &mut self,
        window: &mut WindowWorkspace,
        command: Command,
    ) -> anyhow::Result<SourceEffects> {
        let mut out = SourceEffects::default();
        let sender = command.window();
        // Nothing reaches a server that did not announce what the command needs.
        let remote = window
            .source(self.id())
            .is_some_and(|model| model.kind() == SourceKind::Remote);
        // Nor one that ends the connection of a host at the local service.
        let is_stopped = capability_gate::required_capability(&command.kind)
            .is_some_and(|needed| !window.passes_on(self.id(), needed));
        let offered: &[String] = match is_stopped {
            true => &[],
            false => &self.capabilities,
        };
        if let Some(updates) = capability_gate::refusal(&command, offered, remote && !is_stopped) {
            out.updates = updates;
            return Ok(out);
        }
        if let CommandKind::CreateRemoteScreen { request } = &command.kind {
            // Identity precedes bounded deduplication; a retained UUID never
            // upgrades an old owner/attempt to the current connection.
            let identity = command.validate_source(self.owner).and_then(|()| {
                window.validate_remote_creation_owner(request.target(), request.source())
            });
            if identity.is_ok()
                && window
                    .source(self.id())
                    .is_some_and(|model| model.remote_creation_is_request(request))
            {
                out.changed = true;
                return Ok(out);
            }
            let validation = identity.and_then(|()| {
                if self.pending_close.is_some() {
                    return Err(crate::connection::invalid("A close operation is pending"));
                }
                window.validate_remote_screen_creation(request.target(), request.source())
            });
            if let Err(error) = validation {
                request.cancel_follow();
                out.push(rejected_command(
                    command.source,
                    &command.kind,
                    error.to_string(),
                ));
                return Ok(out);
            }
            // A new deliberate navigation supersedes prior creation follows across all sources.
            window.cancel_remote_creation_follow();
            let mut model = window.source_mut(self.id()).expect("validated source");
            match model.create_remote_screen(&self.client, request.clone()) {
                Ok(()) => {
                    if let Err(error) = self.workspace_refresh.begin(&mut model) {
                        model.remote_creation_uncertain(&error.to_string());
                    }
                    out.changed = true;
                }
                Err(error) => {
                    request.cancel_follow();
                    out.push(rejected_command(
                        command.source,
                        &command.kind,
                        error.to_string(),
                    ));
                }
            }
            return Ok(out);
        }
        if let CommandKind::ManagePortCatalog {
            request_id,
            port,
            name,
        } = &command.kind
        {
            let row = splitty_core::protocol::CatalogPort {
                port: *port,
                name: name.clone().unwrap_or_default(),
            };
            let result = command.validate_source(self.owner).and_then(|()| {
                if !row.is_valid() || self.catalog_requests.len() >= 32 {
                    return Err(crate::connection::invalid(
                        "Invalid port or too many pending catalog changes",
                    ));
                }
                self.client.sender().json(
                    splitty_transport::wire::Kind::Text,
                    &serde_json::json!({
                        "type": if name.is_some() { "ports.save" } else { "ports.remove" },
                        "requestId": request_id.to_string(), "port": port, "name": name,
                    }),
                )
            });
            match result {
                Ok(()) => {
                    self.catalog_requests.insert(*request_id, Instant::now());
                }
                Err(error) => out.push(rejected_command(
                    command.source,
                    &command.kind,
                    error.to_string(),
                )),
            }
            return Ok(out);
        }
        let shown_action = matches!(
            &command.kind,
            CommandKind::Split { .. }
                | CommandKind::SplitInFolder { .. }
                | CommandKind::Tab { .. }
                | CommandKind::TabInFolder { .. }
                | CommandKind::Select { .. }
                | CommandKind::Focus { .. }
                | CommandKind::ResizeSplit { .. }
                | CommandKind::ChangeSizes { .. }
                | CommandKind::CycleTab { .. }
                | CommandKind::CycleTabInSlot { .. }
                | CommandKind::SetMaximized { .. }
                | CommandKind::Minimize { .. }
                | CommandKind::MovePane { .. }
                | CommandKind::MoveGroup { .. }
                | CommandKind::PlaceTab { .. }
                | CommandKind::ProfileTab { .. }
                | CommandKind::OpenTextViewer { .. }
                | CommandKind::OpenPage { .. }
                | CommandKind::OpenDiff { .. }
                | CommandKind::OpenFile { .. }
                | CommandKind::NewTerminal { .. }
        );
        if shown_action
            && window
                .shown_key()
                .is_none_or(|key| key.source_id() != self.id())
        {
            out.push(rejected_command(
                command.source,
                &command.kind,
                "Command belongs to a source that is no longer shown".into(),
            ));
            return Ok(out);
        }
        // Input and geometry inspect immutable authority; terminal traffic must
        // not clone the window's bounded navigation order via SourceEdit.
        match &command.kind {
            CommandKind::AnswerEditorRequest { .. } => {
                if let CommandKind::AnswerEditorRequest {
                    request_id,
                    outcome,
                } = command.kind
                {
                    self.editors.answer(&self.client, &request_id, outcome);
                }
                return Ok(out);
            }
            CommandKind::StoreFiles { .. }
            | CommandKind::CancelFileStore { .. }
            | CommandKind::AnswerFileOffer { .. } => {
                let source = self.owner;
                match command.kind {
                    CommandKind::StoreFiles {
                        request_id,
                        items,
                        dropped,
                        directory,
                    } => self.files.store(
                        &self.client,
                        source,
                        request_id,
                        items,
                        dropped,
                        directory,
                        &mut out.updates,
                    ),
                    CommandKind::CancelFileStore { request_id } => {
                        self.files
                            .cancel(&self.client, source, request_id, &mut out.updates)
                    }
                    CommandKind::AnswerFileOffer { offer_id, save } => {
                        self.files
                            .answer(&self.client, source, &offer_id, save, &mut out.updates)
                    }
                    _ => unreachable!("file commands"),
                }
                return Ok(out);
            }
            CommandKind::Input { route, bytes } => {
                let result = if window.accepts_terminal(route)
                    && self.attached.contains(route.session_id())
                {
                    self.client.input_bytes(route.session_id(), bytes)
                } else {
                    Err(std::io::Error::new(
                        std::io::ErrorKind::WouldBlock,
                        "Terminal is not attached",
                    ))
                };
                if let Err(error) = result {
                    out.push(Update::Status(error.to_string()));
                }
                return Ok(out);
            }
            CommandKind::WriteViewer(write) => {
                let result = if self.viewer_known(window, &write.pane) {
                    self.viewers.write(&self.client, write)
                } else {
                    Err(crate::connection::invalid(
                        "The document is no longer on its Screen",
                    ))
                };
                if let Err(error) = result {
                    out.push(Update::ViewerWritten(ViewerWritten {
                        source: self.owner,
                        pane: write.pane.clone(),
                        id: write.id,
                        result: Err(crate::document::WriteFailed::not_sent(error.to_string())),
                    }));
                }
                return Ok(out);
            }
            CommandKind::AskFolder(request) => {
                // What ends an upload goes out also when its explorer is closed.
                let is_end = matches!(request.ask, crate::document::FolderAsk::CancelUpload(_));
                if is_end || self.viewer_known(window, &request.pane) {
                    self.folder_requests.send(&self.client, request);
                } else {
                    let _ = request.reply.try_send(Err("unknown_pane".into()));
                }
                return Ok(out);
            }
            CommandKind::AskCheckout(question) => {
                self.checkouts.ask(&self.client, question.clone());
                return Ok(out);
            }
            CommandKind::AnchorViewer { pane } => {
                let result = if self.viewer_known(window, pane) {
                    self.viewers.ask_anchors(&self.client, pane)
                } else {
                    Ok(())
                };
                if let Err(error) = result {
                    out.push(Update::Status(error.to_string()));
                }
                return Ok(out);
            }
            CommandKind::ReviewViewer {
                pane,
                token,
                verdict,
                changed_during_wait,
            } => {
                let result = if self.viewer_known(window, pane) {
                    self.viewers.ask_review(
                        &self.client,
                        pane,
                        *token,
                        *verdict,
                        *changed_during_wait,
                    )
                } else {
                    Err(crate::connection::invalid(
                        "The document is no longer on its Screen",
                    ))
                };
                if let Err(error) = result {
                    out.push(Update::ViewerReview(viewers::ViewerReviewed {
                        source: self.owner,
                        pane: pane.clone(),
                        token: *token,
                        version: None,
                        review: Err(error.to_string()),
                    }));
                }
                return Ok(out);
            }
            CommandKind::ReadChanges {
                pane,
                read,
                if_version,
            } => {
                if self.viewer_known(window, pane) {
                    self.viewers.read_changes(
                        &self.client,
                        self.owner,
                        pane,
                        read.clone(),
                        if_version.as_deref(),
                        &mut out.updates,
                    );
                }
                return Ok(out);
            }
            CommandKind::ReadViewer {
                browse,
                html_assets,
                media,
                pane,
                picture,
                if_version,
            } => {
                if media
                    .as_ref()
                    .and_then(|part| part.reply.as_ref())
                    .is_some_and(|reply| reply.is_closed())
                {
                    return Ok(out);
                }
                if self.viewer_known(window, pane) {
                    self.viewers.read(
                        &self.client,
                        self.owner,
                        viewers::ViewerRead {
                            pane,
                            picture: *picture,
                            media: media.as_deref().cloned(),
                            html_assets: html_assets.as_deref().cloned(),
                            browse: browse.clone(),
                            if_version: if_version.as_deref(),
                        },
                        &mut out.updates,
                    );
                } else if let Some(reply) = media.as_ref().and_then(|part| part.reply.as_ref()) {
                    let _ = reply.try_send(Err("unknown_pane".into()));
                } else {
                    out.push(Update::Viewer(viewers::ViewerUpdate {
                        source: self.owner,
                        pane: pane.clone(),
                        picture: *picture,
                        content: if let Some(read) = browse {
                            viewers::ViewerContent::Folder {
                                id: read.id,
                                result: Err("gone".into()),
                            }
                        } else {
                            viewers::ViewerContent::Failed {
                                code: "gone".into(),
                                error: "This document is no longer on its Screen".into(),
                            }
                        },
                    }));
                }
                return Ok(out);
            }
            CommandKind::ResizePane {
                route,
                screen,
                route_generation,
                cols,
                rows,
            } => {
                if let Some(model) = window.source(self.id()) {
                    if window.shown_key().as_ref() == Some(screen)
                        && model.route_generation() == *route_generation
                        && window.contains_terminal_binding(route)
                        && model.is_ready()
                        && model.screen_for(route.pane_id()) == Some(screen.screen_id())
                        && model.is_displayed_pane(route.pane_id())
                    {
                        self.sizes.insert(route.session_id().into(), (*cols, *rows));
                        self.pending_resize.insert(route.session_id().into());
                    }
                }
                return Ok(out);
            }
            CommandKind::TakeOverSize { route } => {
                if window.accepts_terminal(route) && self.attached.contains(route.session_id()) {
                    self.presence.take_over();
                }
                return Ok(out);
            }
            CommandKind::Visible {
                screen,
                route_generation,
                panes,
            } => {
                if let Some(model) = window.source(self.id()) {
                    if screen == &window.shown_key()
                        && *route_generation == model.route_generation()
                    {
                        let panes: HashSet<String> = panes
                            .iter()
                            .filter(|pane| model.is_displayed_pane(pane))
                            .cloned()
                            .collect();
                        let shown = model.shown_screen_id().unwrap_or_default();
                        let slots = panes
                            .iter()
                            .filter_map(|pane| model.slot_for(pane))
                            .map(|slot| (shown.to_owned(), slot.to_owned()))
                            .collect();
                        self.shown_by.insert(
                            command.window(),
                            ShownByWindow {
                                screen: Some(shown.to_owned()),
                                panes,
                                slots,
                            },
                        );
                    }
                }
                return Ok(out);
            }
            _ => {}
        }
        if matches!(
            &command.kind,
            CommandKind::CreateScreen(_) | CommandKind::ApplyTemplate { .. }
        ) {
            window.cancel_remote_creation_follow();
        }
        if matches!(&command.kind, CommandKind::RequestClose { .. }) {
            self.last_close_request
                .retain(|id, _| window.has_window(*id));
        }
        let mut close_window = false;
        let compares_branches = window.compares_branches(self.id());
        let mut model = Some(
            window
                .source_mut(self.id())
                .ok_or_else(|| crate::connection::invalid("source is gone"))?,
        );
        let command_source = command.source;
        let command = command.kind;

        if let CommandKind::ApplyTemplate {
            plan,
            choice,
            replace_confirmed,
        } = command
        {
            let (connection_id, request_id) = (plan.connection_id(), plan.request_id());
            if model
                .as_ref()
                .is_some_and(|m| m.template_request_pending(request_id))
            {
                return Ok(out);
            }
            let mut post_failure = None;
            let result = if self.pending_close.is_some() {
                Err(std::io::Error::other("A close operation is pending"))
            } else {
                model
                    .as_mut()
                    .ok_or_else(|| std::io::Error::other("Workspace is not ready"))
                    .and_then(|m| {
                        m.apply_template(&self.client, plan, choice, replace_confirmed)
                            .map(|()| {
                                if let Err(error) = self.workspace_refresh.begin(m) {
                                    post_failure = m.fail_template_observation(error.to_string());
                                }
                            })
                    })
            };
            out.changed = true;
            if let Some(result) = post_failure {
                out.push(Update::TemplateApply(result));
            }
            if let Err(error) = result {
                out.push(Update::TemplateApply(TemplateApplyResult {
                    connection_id,
                    request_id,
                    outcome: TemplateApplyOutcome::Rejected {
                        reason: error.to_string(),
                    },
                }));
            }
            return Ok(out);
        }
        if let CommandKind::RequestClose {
            mut plan,
            confirmed,
        } = command
        {
            let response_source = command_source;
            if plan.source_token().is_none() {
                // The channel-owned startup prompt may race publication.
                if let Err(error) = validate_pre_discovery_close(&plan, confirmed) {
                    let last = self.last_close_request.entry(sender).or_insert(0);
                    *last = (*last).max(plan.request_id);
                    out.push(Update::CloseRejected {
                        source: response_source,
                        request_id: plan.request_id,
                        reason: error.to_string(),
                    });
                    return Ok(out);
                }
                if let Some(model) = &model {
                    plan = model.assess_close(plan.request_id, CloseTarget::Window)?;
                }
            }
            let request_id = plan.request_id;
            if self
                .pending_close
                .as_ref()
                .is_some_and(|close| close.is_duplicate(request_id))
            {
                // The original is still awaiting authoritative settlement.
                // Rejecting this duplicate would clear the UI's matching pending request.
                return Ok(out);
            }
            let last_close_request = self.last_close_request.get(&sender).copied().unwrap_or(0);
            // A service that stands still never confirms a pane or Screen. The
            // app must be able to end nevertheless.
            let result = if self.pending_close.is_some() && plan.target != CloseTarget::Window {
                Err(std::io::Error::new(
                    std::io::ErrorKind::WouldBlock,
                    "previous close still settling",
                ))
            } else if request_id <= last_close_request {
                Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "stale close request",
                ))
            } else if let Some(model) = &mut model {
                model
                    .validate_close(&plan, confirmed)
                    .and_then(|()| match &plan.target {
                        CloseTarget::Pane { screen, pane } => {
                            model.close_pane_on_screen(&self.client, screen, pane)
                        }
                        CloseTarget::Screen { screen } => model.close_screen(&self.client, screen),
                        CloseTarget::Window => Ok(()),
                    })
            } else {
                validate_pre_discovery_close(&plan, confirmed)
            };
            let last = self.last_close_request.entry(sender).or_insert(0);
            *last = (*last).max(request_id);
            match result {
                Ok(()) => {
                    if plan.target == CloseTarget::Window {
                        close_window = true;
                        out.push(Update::WindowCloseApproved {
                            request_id,
                            source: response_source,
                        });
                    } else {
                        let generation = model
                            .as_ref()
                            .map_or(0, |model| model.mutation_generation());
                        self.pending_close = Some(PendingClose {
                            source: response_source,
                            request_id,
                            target: plan.target,
                            barrier_generation: generation,
                            catalog_barrier_seen: false,
                            failure: None,
                        });
                        out.push(Update::CloseSubmitted {
                            request_id,
                            source: response_source,
                        });
                    }
                }
                Err(error) => {
                    out.push(Update::CloseRejected {
                        source: response_source,
                        request_id,
                        reason: error.to_string(),
                    });
                }
            }
            if close_window {
                drop(model);
                window.cancel_remote_creation_follow();
                out.close_window = true;
                return Ok(out);
            }
            return Ok(out);
        }
        let floating_request = match &command {
            CommandKind::FloatPane { request_id, source } => {
                Some((*request_id, source.connection_id))
            }
            CommandKind::DockFloat { request_id, target }
            | CommandKind::MoveFloat {
                request_id, target, ..
            } => Some((*request_id, target.connection_id())),
            _ => None,
        };
        if let Some((request_id, connection_id)) = floating_request {
            if model
                .as_ref()
                .is_some_and(|model| model.floating_request_pending(request_id))
            {
                return Ok(out);
            }
            let result = if self.pending_close.is_some() {
                Err(std::io::Error::other("A close operation is pending"))
            } else if let Some(model) = &mut model {
                match command {
                    CommandKind::FloatPane { source, .. } => {
                        model.float_pane(&self.client, request_id, source)
                    }
                    CommandKind::DockFloat { target, .. } => {
                        model.dock_float(&self.client, request_id, target)
                    }
                    CommandKind::MoveFloat { target, bounds, .. } => {
                        model.move_float(&self.client, request_id, target, bounds)
                    }
                    _ => unreachable!("floating command classified"),
                }
            } else {
                Err(std::io::Error::other("Workspace is not ready"))
            };
            match result {
                Err(error) => out.push(Update::FloatingAction(FloatingActionResult {
                    connection_id,
                    request_id,
                    outcome: FloatingActionOutcome::Rejected(error.to_string()),
                })),
                Ok(false) => out.push(Update::FloatingAction(FloatingActionResult {
                    connection_id,
                    request_id,
                    outcome: FloatingActionOutcome::Confirmed,
                })),
                Ok(true) => {
                    out.changed = true;
                }
            }
            return Ok(out);
        }
        if let CommandKind::TransferPane {
            request_id,
            source,
            target,
        } = command
        {
            if model
                .as_ref()
                .is_some_and(|model| model.transfer_request_pending(request_id))
            {
                return Ok(out);
            }
            let connection_id = source.connection_id;
            let result = if self.pending_close.is_some() {
                Err(std::io::Error::other("A close operation is pending"))
            } else if let Some(model) = &mut model {
                model
                    .transfer_pane(&self.client, request_id, source, target)
                    .and_then(|()| self.workspace_refresh.begin(model))
            } else {
                Err(std::io::Error::other("Workspace is not ready"))
            };
            if let Err(error) = result {
                out.push(Update::ScreenTransfer(ScreenTransferResult {
                    connection_id,
                    request_id,
                    outcome: ScreenTransferOutcome::Rejected(error.to_string()),
                }));
            } else {
                out.changed = true;
            }
            return Ok(out);
        }
        if let CommandKind::TransferGroup {
            request_id,
            source,
            target,
        } = command
        {
            if model
                .as_ref()
                .is_some_and(|model| model.transfer_request_pending(request_id))
            {
                return Ok(out);
            }
            let connection_id = source.shown.connection_id;
            let result = if self.pending_close.is_some() {
                Err(std::io::Error::other("A close operation is pending"))
            } else if let Some(model) = &mut model {
                model
                    .transfer_group(&self.client, request_id, source, target)
                    .and_then(|()| self.workspace_refresh.begin(model))
            } else {
                Err(std::io::Error::other("Workspace is not ready"))
            };
            if let Err(error) = result {
                out.push(Update::ScreenTransfer(ScreenTransferResult {
                    connection_id,
                    request_id,
                    outcome: ScreenTransferOutcome::Rejected(error.to_string()),
                }));
            } else {
                out.changed = true;
            }
            return Ok(out);
        }
        if let CommandKind::AssessClose { request_id, scope } = command {
            // The server's answer arrives as `mux.close_assessed`; without
            // the capability the window asks generically.
            let wire = format!("close-{request_id}");
            let result = if !model
                .as_ref()
                .is_some_and(|model| model.close_assessments_supported())
            {
                Err(std::io::Error::other("This service does not assess closes"))
            } else if self.assessments.len() >= 16 {
                Err(std::io::Error::other("Too many close assessments"))
            } else {
                self.client.assess_close(&wire, &scope)
            };
            match result {
                Ok(()) => {
                    self.assessments.insert(wire, request_id);
                }
                Err(_) => out.push(Update::CloseAssessed {
                    source: self.owner,
                    request_id,
                    impact: CloseImpact::Unknown,
                }),
            }
            return Ok(out);
        }
        if let CommandKind::ExtractTemplate {
            owner,
            request_id,
            screen,
            name,
            root,
        } = command
        {
            let wire = request_id.to_string();
            let result = if self.extractions.len() >= 8 {
                Err(std::io::Error::other("Too many template extractions"))
            } else if !model
                .as_ref()
                .is_some_and(|model| model.templates_supported())
            {
                Err(std::io::Error::other(
                    "Update this host's Splitty to save its Screens as templates",
                ))
            } else {
                self.client.extract_template(&wire, &screen, &name, &root)
            };
            match result {
                Ok(()) => {
                    self.extractions.insert(wire, (owner, request_id));
                }
                Err(error) => out.push(Update::TemplateApi(TemplateApiResult::rejected(
                    owner,
                    request_id,
                    error.to_string(),
                ))),
            }
            return Ok(out);
        }

        let Some(model) = &mut model else {
            return Ok(out);
        };
        if let Err(error) = validate_command_target(model, &command) {
            out.push(rejected_command(
                command_source,
                &command,
                error.to_string(),
            ));
            return Ok(out);
        }
        let result: std::io::Result<()> = match command {
            CommandKind::CreateRemoteScreen { .. }
            | CommandKind::ManageForward { .. }
            | CommandKind::ManagePortCatalog { .. }
            | CommandKind::RefreshForwards
            | CommandKind::ManageShare { .. }
            | CommandKind::RefreshShares
            | CommandKind::AnswerSshPrompt { .. }
            | CommandKind::CancelForwardOpen { .. }
            | CommandKind::ManageHost { .. }
            | CommandKind::WithdrawHostConnect { .. }
            | CommandKind::ReleaseHostBrowsing
            | CommandKind::ConnectHost { .. }
            | CommandKind::RetryHost { .. }
            | CommandKind::RequestHostUpdate { .. }
            | CommandKind::ConfirmHostUpdate { .. }
            | CommandKind::DismissHostUpdate { .. }
            | CommandKind::RefreshBackendVersion
            | CommandKind::CancelHost { .. }
            | CommandKind::ReleaseHostBrowse { .. }
            | CommandKind::CloseHost { .. }
            | CommandKind::OpenRemoteScreen { .. }
            | CommandKind::OpenRemoteScreens { .. }
            | CommandKind::DetachRemoteScreen { .. }
            | CommandKind::SwitchScreen(_)
            | CommandKind::SetCompact(_)
            | CommandKind::MoveScreen { .. }
            | CommandKind::CycleScreen { .. }
            | CommandKind::RefreshHostDirectory { .. }
            | CommandKind::TemplateApi { .. }
            | CommandKind::ApplyTemplate { .. }
            | CommandKind::ExtractTemplate { .. }
            | CommandKind::AssessClose { .. }
            | CommandKind::FloatPane { .. }
            | CommandKind::DockFloat { .. }
            | CommandKind::MoveFloat { .. }
            | CommandKind::TransferPane { .. }
            | CommandKind::TransferGroup { .. }
            | CommandKind::Zoom { .. }
            | CommandKind::UpdateSettings { .. }
            | CommandKind::SetDrawerVisibility { .. }
            | CommandKind::SetColorScheme { .. }
            | CommandKind::OpenWindow { .. }
            | CommandKind::CloseWindow
            | CommandKind::MoveScreenToWindow { .. }
            | CommandKind::MoveScreensToWindow { .. }
            | CommandKind::RequestClose { .. } => {
                unreachable!("close is handled before normal commands")
            }
            CommandKind::CreateScreen(name) => {
                let result = match name {
                    Some(name) => model.create_screen(&self.client, &name),
                    None => model.create_default_screen(&self.client),
                }
                .map(|ids| {
                    self.select_created = Some((sender, ids.screen_id));
                });
                if result.is_ok() {
                    out.changed = true;
                }
                result
            }
            CommandKind::RenameScreen {
                screen,
                connection,
                name,
            } => {
                if self.pending_close.is_some() {
                    Err(std::io::Error::other("A close operation is pending"))
                } else if model.connection_id() == connection {
                    model.rename_screen(&self.client, &screen, &name)
                } else {
                    Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidInput,
                        "Rename belongs to a previous connection",
                    ))
                }
            }
            CommandKind::SetScratchpad {
                screen,
                connection,
                session,
                text,
                if_version,
            } => {
                if self.pending_close.is_some() {
                    Err(std::io::Error::other("A close operation is pending"))
                } else if model.connection_id() == connection {
                    model.set_scratchpad(&self.client, &screen, &session, text, if_version)
                } else {
                    Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidInput,
                        "Scratchpad edit belongs to a previous connection",
                    ))
                }
            }
            CommandKind::Split { pane, axis, .. } => {
                let result = model.split(&self.client, &pane, axis).map(|_| ());
                if result.is_ok() {
                    out.changed = true;
                }
                result
            }
            CommandKind::SplitInFolder {
                pane,
                axis,
                directory,
                ..
            } => {
                let result = model
                    .split_at(&self.client, &pane, axis, Some(directory))
                    .map(|_| ());
                if result.is_ok() {
                    out.changed = true;
                }
                result
            }
            CommandKind::TabInFolder {
                pane, directory, ..
            } => model
                .new_tab_at(&self.client, &pane, Some(directory))
                .map(|_| ()),
            CommandKind::Tab { pane, .. } => model.new_tab(&self.client, &pane).map(|_| ()),
            CommandKind::ProfileTab {
                connection,
                screen,
                pane,
                session,
                program,
            } => {
                if connection != model.connection_id()
                    || model.shown_screen_id() != Some(screen.as_str())
                    || model.screen_for(&pane) != Some(screen.as_str())
                    || model.session_for(&pane) != Some(session.as_str())
                    || !model.is_displayed_pane(&pane)
                {
                    Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidInput,
                        "Shell profile choice belongs to a previous terminal",
                    ))
                } else {
                    model
                        .new_tab_with_profile(&self.client, &pane, &program)
                        .map(|_| ())
                }
            }
            CommandKind::PlaceTab {
                drag,
                target,
                before,
            } => {
                let result = model.place_tab(&self.client, drag, target, before);
                if result.as_ref().is_ok_and(|moved| *moved) {
                    out.changed = true;
                }
                result.map(|_| ())
            }
            CommandKind::CycleTab {
                connection,
                screen,
                slot,
                step,
            } => match model.cycle_tab(connection, &screen, &slot, step) {
                Ok(true) => {
                    let result = model.sync_selected_tabs(&self.client);
                    out.changed = true;
                    result
                }
                Ok(false) => Ok(()),
                Err(error) => Err(error),
            },
            CommandKind::CycleTabInSlot {
                connection,
                screen,
                slot,
                step,
            } => match model.cycle_tab_in_slot(connection, &screen, &slot, step) {
                Ok(true) => {
                    let result = model.sync_selected_tabs(&self.client);
                    out.changed = true;
                    result
                }
                Ok(false) => Ok(()),
                Err(error) => Err(error),
            },
            CommandKind::MovePane {
                drag,
                target,
                placement,
            } => {
                let result = model.move_pane(&self.client, drag, target, placement);
                if result.as_ref().is_ok_and(|moved| *moved) {
                    out.changed = true;
                }
                result.map(|_| ())
            }
            CommandKind::MoveGroup {
                drag,
                target,
                placement,
                before,
            } => {
                let result = model.move_group(&self.client, drag, target, placement, before);
                if result.as_ref().is_ok_and(|moved| *moved) {
                    out.changed = true;
                }
                result.map(|_| ())
            }
            CommandKind::SetMaximized {
                screen,
                connection,
                target,
            } => {
                if model.connection_id() == connection
                    && model.shown_screen_id() == Some(screen.as_str())
                    && model.set_maximized(target.as_ref())
                {
                    out.changed = true;
                }
                Ok(())
            }
            CommandKind::Minimize {
                screen,
                connection,
                slot,
                pane,
                alone,
            } => {
                if model.connection_id() == connection
                    && model.shown_screen_id() == Some(screen.as_str())
                {
                    out.changed = if alone {
                        model.minimize_tab(&slot, &pane)
                    } else {
                        model.minimize(&slot, &pane)
                    };
                }
                Ok(())
            }
            CommandKind::NewTerminal { screen, connection } => {
                if model.connection_id() == connection
                    && model.shown_screen_id() == Some(screen.as_str())
                {
                    model.new_terminal(&self.client).map(|_| ())
                } else {
                    Ok(())
                }
            }
            CommandKind::Annotate { screen, pane, op } => {
                if model.screen_for(&pane) != Some(screen.as_str()) {
                    Err(crate::connection::invalid(
                        "The document is no longer on its Screen",
                    ))
                } else {
                    model.annotation_op(&self.client, &screen, &op.screen_op(&pane))
                }
            }
            CommandKind::AnswerReview {
                screen,
                pane,
                wait_id,
                verdict,
                review,
            } => {
                if model.screen_for(&pane) != Some(screen.as_str()) {
                    Err(crate::connection::invalid(
                        "The document is no longer on its Screen",
                    ))
                } else {
                    let result = self.client.answer_review(
                        &screen,
                        &pane,
                        &wait_id,
                        verdict,
                        review.as_deref(),
                    );
                    if result.is_ok() {
                        model.mark_screen_dirty(&screen);
                    }
                    result
                }
            }
            CommandKind::OpenTextViewer {
                screen,
                pane,
                title,
                text,
                cwd,
            } => {
                if !model.viewers_supported() {
                    Err(std::io::Error::new(
                        std::io::ErrorKind::Unsupported,
                        "This host does not open viewers",
                    ))
                } else if model.shown_screen_id() != Some(screen.as_str())
                    || model.screen_for(&pane) != Some(screen.as_str())
                {
                    Err(crate::connection::invalid(
                        "The terminal is no longer on the shown Screen",
                    ))
                } else {
                    let result =
                        self.client
                            .open_text_viewer(&screen, &pane, &title, &text, cwd.as_deref());
                    if result.is_ok() {
                        model.mark_screen_dirty(&screen);
                    }
                    result.map(|_| ())
                }
            }
            CommandKind::OpenPage {
                screen,
                pane,
                address,
            } => {
                if !model.pages_supported() {
                    Err(std::io::Error::new(
                        std::io::ErrorKind::Unsupported,
                        "This host does not open web pages in panes. Update Splitty there",
                    ))
                } else if model.shown_screen_id() != Some(screen.as_str())
                    || model.screen_for(&pane) != Some(screen.as_str())
                {
                    Err(crate::connection::invalid(
                        "The pane is no longer on the shown Screen",
                    ))
                } else {
                    let result = self.client.open_page(&screen, &pane, address.as_str());
                    if result.is_ok() {
                        model.mark_screen_dirty(&screen);
                    }
                    result
                }
            }
            CommandKind::OpenDiff {
                screen,
                pane,
                directory,
                base,
            } => {
                if model.shown_screen_id() != Some(screen.as_str())
                    || model.screen_for(&pane) != Some(screen.as_str())
                {
                    Err(crate::connection::invalid(
                        "The terminal is no longer on the shown Screen",
                    ))
                } else {
                    let comparison = mux::diff::Comparison {
                        directory,
                        base: base.filter(|_| compares_branches),
                        branch: compares_branches,
                        ..Default::default()
                    };
                    let result = self.client.open_diff(&screen, &pane, &comparison);
                    if result.is_ok() {
                        model.mark_screen_dirty(&screen);
                    }
                    result
                }
            }
            CommandKind::SetComparison { screen, pane, base } => {
                if model.screen_for(&pane) != Some(screen.as_str()) {
                    Err(crate::connection::invalid(
                        "The comparison is no longer on its Screen",
                    ))
                } else {
                    let op = mux::ScreenOp::SetComparison {
                        pane_id: pane.into(),
                        staged: false,
                        base,
                        branch: true,
                        directory: None,
                    };
                    let result = self.client.submit_screen_op(&screen, &op);
                    if result.is_ok() {
                        model.mark_screen_dirty(&screen);
                    }
                    result
                }
            }
            CommandKind::OpenFile {
                screen,
                pane,
                path,
                tab,
            } => {
                if !model.viewers_supported() {
                    Err(std::io::Error::new(
                        std::io::ErrorKind::Unsupported,
                        "This host does not open files in panes. Update Splitty there",
                    ))
                } else if model.shown_screen_id() != Some(screen.as_str())
                    || model.screen_for(&pane) != Some(screen.as_str())
                {
                    Err(crate::connection::invalid(
                        "The pane is no longer on the shown Screen",
                    ))
                } else {
                    let result = self.client.open_file_in(&screen, &pane, &path, tab);
                    if result.is_ok() {
                        model.mark_screen_dirty(&screen);
                    }
                    result
                }
            }
            CommandKind::ResizeSplit { node, sizes, .. } => {
                let result = model.resize_split(&self.client, &node, sizes);
                if result.is_ok() {
                    out.changed = true;
                }
                result
            }
            CommandKind::ChangeSizes { change, .. } => {
                // The first of several splits can be changed already.
                out.changed = true;
                model.change_sizes(&self.client, &change)
            }
            CommandKind::Select { pane, .. } => {
                model.select_tab(&pane);
                let result = model.sync_selected_tabs(&self.client);
                out.changed = true;
                result
            }
            CommandKind::Focus { .. } => unreachable!("focus is owned by the window worker"),
            CommandKind::Input { .. }
            | CommandKind::StoreFiles { .. }
            | CommandKind::CancelFileStore { .. }
            | CommandKind::AnswerFileOffer { .. }
            | CommandKind::AnswerEditorRequest { .. }
            | CommandKind::ResizePane { .. }
            | CommandKind::ReadViewer { .. }
            | CommandKind::ReadChanges { .. }
            | CommandKind::WriteViewer(_)
            | CommandKind::AskFolder(_)
            | CommandKind::AskCheckout(_)
            | CommandKind::AnchorViewer { .. }
            | CommandKind::ReviewViewer { .. }
            | CommandKind::TakeOverSize { .. }
            | CommandKind::Visible { .. } => {
                unreachable!("read-only controls handled before model mutation")
            }
        };
        if let Err(error) = result {
            out.push(Update::Status(error.to_string()));
        }

        Ok(out)
    }

    pub fn event(
        &mut self,
        window: &mut WindowWorkspace,
        event: Box<Event>,
    ) -> anyhow::Result<SourceEffects> {
        let mut out = SourceEffects::default();
        let source = self.owner;
        if event.connection_id != source.connection_id()
            || window
                .source(self.id())
                .is_none_or(|model| model.source_token() != source)
        {
            return Ok(out);
        }
        if event.json().is_none() {
            out.push(self.binary_event(window, event));
            return Ok(out);
        }
        let local = window
            .source(self.id())
            .is_some_and(|source| source.kind() == SourceKind::Local);
        // An outcome a window waits for changes what that window shows.
        window.enter_awaited(self.id());
        let shown_in = window.windows_showing(self.id());
        let mut model = Some(
            window
                .source_mut(self.id())
                .ok_or_else(|| crate::connection::invalid("source is gone"))?,
        );
        let mut delta = WorkspaceDelta::default();
        let mut accepted_close_snapshot = false;
        let mut terminated = None;
        self.viewers
            .event(&self.client, source, &event, &mut out.updates);
        self.folder_requests.event(&self.client, &event);
        self.checkouts.event(&self.client, &event);
        if let Some(model) = &mut model {
            model.note_marks();
            for update in &out.updates {
                if let Update::ReviewAnswered(answer) = update {
                    if answer.accepted {
                        out.changed |=
                            model.review_accepted(&self.client, &answer.pane, &answer.wait_id);
                    }
                }
            }
        }
        self.template_extracted(&event, &mut out.updates);
        self.close_assessed(&event, &mut out.updates);
        if let Some(json) = event.json() {
            let kind = MessageType::of(json);
            match kind {
                MessageType::MuxWelcome if !self.welcomed => {
                    let workspace = model.as_mut().expect("owned local source");
                    self.capabilities = json["capabilities"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|offered| offered.as_str().filter(|name| name.len() <= 64))
                        .take(256)
                        .map(str::to_owned)
                        .collect();
                    workspace.set_capabilities(self.capabilities.clone());
                    let is_valid = |path: &&str| splitty_core::mux::viewer_path_is_valid(path);
                    let home = json["homePaths"]
                        .as_array()
                        .filter(|paths| paths.len() <= 64);
                    let home = home.into_iter().flatten().map(|path| path.as_str());
                    // An odd one says that the others are no better.
                    let home = home.map(|path| path.filter(is_valid).map(str::to_owned));
                    let home = home.collect::<Option<Vec<_>>>();
                    workspace.set_home_paths(home.unwrap_or_default());
                    let offered = |name: &str| capability::offered(json, name);
                    workspace.set_templates_supported(offered(capability::SERVER_TEMPLATES));
                    workspace.set_viewers_supported(offered(capability::VIEWER));
                    workspace.set_pages_supported(offered(capability::VIEWER_PAGES));
                    workspace.set_diffs_supported(offered(capability::VIEWER_DIFFS));
                    workspace.set_folders_supported(offered(capability::VIEWER_FOLDERS));
                    workspace.set_ranges_supported(offered(capability::VIEWER_RANGES));
                    workspace.set_changes_supported(offered(capability::VIEWER_CHANGES));
                    workspace.set_writes_supported(offered(capability::VIEWER_WRITE));
                    workspace.set_html_assets_supported(offered(capability::VIEWER_HTML_ASSETS));
                    workspace.set_html_files_supported(offered(capability::VIEWER_HTML_FILES));
                    workspace.set_reviews_supported(
                        offered(capability::VIEWER_REVIEWS)
                            && offered(capability::VIEWER_ANNOTATIONS),
                    );
                    workspace
                        .set_close_assessments_supported(offered(capability::CLOSE_ASSESSMENT));
                    workspace.set_screen_names_supported(offered(capability::SCREEN_NAMES));
                    workspace.set_template_names_supported(offered(capability::TEMPLATE_NAMES));
                    workspace.set_scratchpad_versions_supported(offered(
                        capability::SCRATCHPAD_VERSIONS,
                    ));
                    workspace.set_tab_selection_supported(offered(capability::TAB_SELECT));
                    workspace.set_program_status_supported(offered(capability::PROGRAM_STATUS));
                    workspace.set_tab_placement_supported(offered(capability::TAB_PLACEMENT));
                    let supports_catalog = offered(capability::WORKSPACE_CATALOG);
                    workspace.set_catalog_supported(supports_catalog);
                    workspace.set_screen_placement_supported(offered(capability::SCREEN_PLACEMENT));
                    if supports_catalog {
                        workspace.mark_catalog_dirty();
                    } else {
                        out.push(Update::Status(
                            "Local service does not support workspace-catalog-v1".into(),
                        ));
                    }
                    out.changed = true;
                    self.welcomed = true;
                    // Greeted in the next reconcile, before any attach.
                    self.presence.welcome(
                        presence::decides_sizes(json),
                        self.window_presence.in_use(&shown_in),
                    );
                    self.files.welcome(&self.client, json);
                    self.editors.welcome(&self.client, json);
                }
                MessageType::EditorRequest | MessageType::EditorCancelled => {
                    self.editors.event(
                        &self.client,
                        source,
                        &self.attached,
                        json,
                        &mut out.updates,
                    );
                }
                MessageType::FileOffer
                | MessageType::FileChunk
                | MessageType::FileClosed
                | MessageType::ImageSaved
                | MessageType::ImageFailed
                | MessageType::UploadProgress
                | MessageType::UploadSaved
                | MessageType::UploadFailed => {
                    self.files
                        .event(&self.client, source, &self.attached, json, &mut out.updates);
                }
                MessageType::PortCatalogResult => {
                    if let Some(id) = json["requestId"]
                        .as_str()
                        .and_then(|s| uuid::Uuid::parse_str(s).ok())
                    {
                        let error = match json.get("error") {
                            Some(serde_json::Value::Null) => Some(None),
                            Some(serde_json::Value::String(e)) if e.len() <= 2048 => {
                                Some(Some(e.clone()))
                            }
                            _ => None,
                        };
                        if let Some(error) = error {
                            if self.catalog_requests.remove(&id).is_some() {
                                out.push(Update::PortCatalogResult {
                                    source,
                                    request_id: id,
                                    error,
                                });
                            }
                        }
                    }
                }
                MessageType::PortCatalog => {
                    if let Some(model) = &mut model {
                        match model.observe_port_catalog(
                            source,
                            json,
                            &self.client.sender().context().budget,
                        ) {
                            Ok(accepted) => out.changed |= accepted,
                            Err(error) => out.push(Update::Status(error.to_string())),
                        }
                    }
                }
                MessageType::PortsChanged => {
                    if let Some(model) = &mut model {
                        match model.observe_ports(
                            source,
                            json,
                            &self.client.sender().context().budget,
                        ) {
                            Ok(accepted) => out.changed |= accepted,
                            Err(error) => out.push(Update::Status(error.to_string())),
                        }
                    }
                }
                MessageType::ProgramStatusChanged => {
                    if let Some(model) = &mut model {
                        match model.observe_program_status(
                            source,
                            json,
                            &self.client.sender().context().budget,
                        ) {
                            Ok(accepted) => out.changed |= accepted,
                            Err(error) => out.push(Update::Status(error.to_string())),
                        }
                    }
                }
                MessageType::MuxWorkspaceSnapshot => {
                    if let Some(model) = &mut model {
                        let response_generation = model.catalog_request_generation();
                        let first = !model.catalog_initialized();
                        match self
                            .workspace_refresh
                            .apply_catalog(model, event.connection_id, json)
                        {
                            Ok(applied) => {
                                delta = applied;
                                // A catalog that would end routes starts a
                                // refresh instead of being applied; a closed
                                // Screen is gone only once that commits.
                                let unapplied = self.workspace_refresh.observation_active();
                                if let Some(close) = self.pending_close.as_mut().filter(|close| {
                                    !(unapplied
                                        && matches!(close.target, CloseTarget::Screen { .. }))
                                }) {
                                    if close.observe_catalog(response_generation) {
                                        if let CloseTarget::Pane { screen, .. } = &close.target {
                                            if model.screen(screen).is_some() {
                                                model.mark_screen_dirty(screen);
                                            }
                                        }
                                    }
                                }
                            }
                            Err(error) => {
                                if event.connection_id == model.connection_id() {
                                    if let Some(close) = &mut self.pending_close {
                                        if close.observe_catalog(response_generation) {
                                            close.failure = Some(format!(
                                                "Close could not be verified: {error}"
                                            ));
                                        }
                                    }
                                }
                                out.changed = true;
                                let reason = format!("Workspace catalog rejected: {error}");
                                if local {
                                    out.push(Update::Status(reason));
                                } else {
                                    out.observation_error = Some(reason);
                                }
                            }
                        }
                        if local
                            && first
                            && self.first_screen
                            && model.catalog_initialized()
                            && model.screens().is_empty()
                        {
                            // Another window may create it first; its catalog
                            // then drops this one (`mux-protocol`, Client
                            // Resynchronization).
                            match model.create_first_screen(&self.client) {
                                Ok(_) => delta.snapshot_changed = true,
                                Err(error) => out.push(Update::Status(format!(
                                    "Initial screen not created: {error}"
                                ))),
                            }
                        }
                    }
                }
                MessageType::MuxScreenSnapshot => {
                    if let Some(model) = &mut model {
                        match self.workspace_refresh.apply_snapshot(
                            model,
                            event.connection_id,
                            json,
                        ) {
                            Ok(applied) => {
                                delta = applied;
                                accepted_close_snapshot =
                                    delta.snapshot_changed && !model.routes_reconciling();
                            }
                            Err(error) => {
                                if event.connection_id == model.connection_id() {
                                    if let Some(close) = &mut self.pending_close {
                                        if close.catalog_barrier_seen
                                            && matches!(&close.target, CloseTarget::Pane { screen, .. } if json["screen"]["id"] == *screen)
                                        {
                                            close.failure = Some(format!(
                                                "Close could not be verified: {error}"
                                            ));
                                        }
                                    }
                                }
                                out.changed = true;
                                out.push(Update::Status(format!(
                                    "Screen snapshot rejected: {error}"
                                )))
                            }
                        }
                    }
                }
                MessageType::MuxPaneSpawned => {
                    if let (Some(model), Some(pane), Some(session)) = (
                        &mut model,
                        json["paneId"].as_str(),
                        json["sessionId"].as_str(),
                    ) {
                        model.observe_template_spawn(event.connection_id, pane, session, json);
                        delta = model.observe_spawn(event.connection_id, pane, session);
                        if let Some(message) =
                            profile_fallback_status(model, event.connection_id, pane, session, json)
                        {
                            out.push(Update::Status(message));
                        }
                    }
                }
                MessageType::MuxNudge => {
                    if let Some(model) = &mut model {
                        let id = json["screenId"].as_str();
                        if matches!(json["reason"].as_str(), Some("mux_op" | "cli_op"))
                            || id.is_none_or(|id| model.screen(id).is_none())
                        {
                            model.mark_catalog_dirty();
                        }
                        if let Some(id) = id {
                            if json["reason"] == "session_metadata" {
                                model.mark_screen_metadata_dirty(id);
                            } else {
                                model.mark_screen_dirty(id);
                            }
                        }
                    }
                }
                MessageType::Attached => {
                    if let Some(session) = json["sessionId"].as_str() {
                        if model.as_mut().is_some_and(|model| {
                            let pid = json["shellPid"]
                                .as_u64()
                                .and_then(|v| u32::try_from(v).ok());
                            model.attach_with_pid(event.connection_id, session, pid)
                        }) {
                            self.attached.insert(session.to_owned());
                            if !self.client.restored_terminal(session) {
                                self.redraw_pending.insert(session.to_owned());
                            }
                            self.reported.remove(session);
                            if model
                                .as_ref()
                                .and_then(|model| model.pane_for(session))
                                .is_some_and(|pane| self.desired_visible.contains(pane))
                            {
                                self.pending_resize.insert(session.to_owned());
                            } else {
                                self.pending_hide.insert(session.to_owned());
                            }
                            out.changed = true;
                            out.push(Update::Attached {
                                source,
                                session: session.to_owned(),
                            });
                        }
                    }
                }
                MessageType::Size => {
                    if let Some(session) = json["sessionId"]
                        .as_str()
                        .filter(|session| self.owned_sessions.contains(*session))
                        .filter(|_| self.presence.supported())
                    {
                        if let Some(size) = presence::PtySize::from_event(json) {
                            if self.pty_sizes.insert(session.to_owned(), size) != Some(size) {
                                if let Some(model) = &model {
                                    self.note_background_change(model, session);
                                }
                                out.push(Update::PtySize {
                                    source,
                                    session: session.to_owned(),
                                    size,
                                });
                            }
                        }
                    }
                }
                MessageType::Closed => {
                    if let Some(session) = json["sessionId"].as_str() {
                        self.attached.remove(session);
                        self.pty_sizes.remove(session);
                        self.redraw_pending.remove(session);
                        self.background_changes.remove(session);
                        self.reported.remove(session);
                        self.editors.session_closed(
                            &self.client,
                            source,
                            session,
                            &mut out.updates,
                        );
                        // Client already forgets this attachment on `closed`.
                        self.owned_sessions.remove(session);
                        self.closed_sessions.insert(session.to_owned());
                    }
                }
                MessageType::MuxOpFailed | MessageType::Error => {
                    let file_answer = self.files.event(
                        &self.client,
                        source,
                        &self.attached,
                        json,
                        &mut out.updates,
                    );
                    if kind == MessageType::MuxOpFailed {
                        if let Some(model) = &mut model {
                            model.observe_placement_failure(event.connection_id, json);
                            model.observe_transfer_failure(event.connection_id, json);
                            model.observe_floating_failure(event.connection_id, json);
                            model.observe_template_failure(event.connection_id, json);
                            model.observe_remote_creation_failure(event.connection_id, json);
                        }
                        if let Some(close) = &mut self.pending_close {
                            close.observe_failure(json);
                        }
                    }
                    if kind == MessageType::Error {
                        if let Some(session) = json["sessionId"].as_str() {
                            if !self.attached.contains(session) {
                                // A server-rejected pending attach is removed by
                                // Client. Tombstone it until its route changes so
                                // an absent session does not hot-loop reattach.
                                self.owned_sessions.remove(session);
                                self.closed_sessions.insert(session.to_owned());
                                if let Some(model) = &mut model {
                                    if let Some(screen) = model
                                        .pane_for(session)
                                        .and_then(|pane| model.screen_for(pane))
                                        .map(str::to_owned)
                                    {
                                        model.mark_screen_dirty(&screen);
                                    }
                                }
                            }
                        }
                    }
                    if json["op"] == "move_pane" {
                        if let Some(model) = &mut model {
                            model.reject_move(event.connection_id);
                        }
                    }
                    // A rejected group move shows the service's layout again.
                    if json["op"] == "resize_split" || json["op"] == "arrange_panes" {
                        if let Some(model) = &mut model {
                            model.reject_resize(event.connection_id, json);
                        }
                    }
                    if let (Some(model), Some(pane)) = (&mut model, json["paneId"].as_str()) {
                        delta = model.observe_spawn_failure(event.connection_id, pane);
                    }
                    if !file_answer {
                        out.push(Update::Status(format!("Operation rejected: {json}")));
                    }
                    if let Some(model) = &mut model {
                        // A rejected lifecycle or pane operation can change
                        // catalog membership as well as one screen's layout.
                        model.mark_catalog_dirty();
                        if let Some(id) = json["screenId"].as_str() {
                            model.mark_screen_dirty(id);
                        }
                    }
                }
                _ => {}
            }
            let settled = self.pending_close.as_ref().and_then(|close| {
                let model = model.as_ref()?;
                let (screen_exists, pane_exists, matching_snapshot) = match &close.target {
                    CloseTarget::Pane { screen, pane } => (
                        model.screen(screen).is_some(),
                        model
                            .screen(screen)
                            .and_then(|screen| screen.snapshot())
                            .is_some_and(|snapshot| {
                                snapshot
                                    .panes
                                    .contains_key(&splitty_core::ids::PaneId::from(pane.as_str()))
                            }),
                        (accepted_close_snapshot && json["screen"]["id"] == *screen)
                            || delta.coherent_refresh,
                    ),
                    CloseTarget::Screen { screen } => {
                        (model.screen(screen).is_some(), false, false)
                    }
                    CloseTarget::Window => (false, false, false),
                };
                close.settlement(screen_exists, matching_snapshot, pane_exists)
            });
            if let Some(settled) = settled {
                if let Some(close) = self.pending_close.take() {
                    if settled.is_ok() && !local {
                        if let CloseTarget::Screen { screen } = &close.target {
                            terminated = model.as_ref().map(|source| source.screen_key(screen));
                        }
                    }
                    if settled.is_ok() {
                        if let (CloseTarget::Pane { screen, .. }, Some(model)) =
                            (&close.target, &mut model)
                        {
                            // A service removes a Screen with its last pane. One
                            // of an earlier version keeps it without panes, and
                            // the window closes it there with a second operation.
                            if model.screen_ran_empty(screen) {
                                if let Err(error) = model.close_screen(&self.client, screen) {
                                    out.push(Update::Status(format!(
                                        "Empty Screen was not closed: {error}"
                                    )));
                                }
                            }
                        }
                    }
                    let update = match settled {
                        Ok(()) => Update::CloseSettled {
                            source: close.source,
                            request_id: close.request_id,
                        },
                        Err(reason) => Update::CloseRejected {
                            source: close.source,
                            request_id: close.request_id,
                            reason,
                        },
                    };
                    out.push(update);
                }
            }
        }
        if let Some(model) = model.as_mut().filter(|_| delta.snapshot_changed) {
            let now = std::time::Instant::now();
            model.show_arrivals(&self.window_presence.written(now));
        }
        // Attachment changes are reconciled below. Queue pressure
        // must not discard a route or close the owned connection.
        if delta.snapshot_changed
            || delta.placement.is_some()
            || delta.transfer.is_some()
            || delta.floating.is_some()
            || delta.template.is_some()
            || !delta.added.is_empty()
            || !delta.removed.is_empty()
        {
            out.changed = true;
        }
        if delta.coherent_refresh {
            // Geometry belongs to the new route generation. The UI
            // must measure/report again, even when its grid is equal.
            self.sizes.clear();
            self.pending_resize.clear();
            // A shown pane that keeps its session keeps this connection's
            // size report until the window's next visibility says otherwise:
            // a host refreshes for every layout operation of any client, and
            // a `hide` here would hand the PTY to another connection's size
            // and back. Panes no longer displayed are hidden by `reconcile`;
            // a pane whose route changed hides the session it showed.
            for route in &delta.removed {
                if self.visible.remove(&route.pane_id) {
                    self.pending_hide.insert(route.session_id.clone());
                }
                self.desired_visible.remove(&route.pane_id);
                for shown in self.shown_by.values_mut() {
                    shown.panes.remove(&route.pane_id);
                }
            }
        }
        if let Some(result) = delta.template {
            out.push(Update::TemplateApply(result));
        }
        if let Some(result) = delta.floating {
            out.push(Update::FloatingAction(result));
        }
        if let Some(result) = delta.transfer {
            out.push(Update::ScreenTransfer(result));
        }
        if let Some(reason) = delta.reconciliation_error {
            if local {
                out.push(Update::Status(reason));
            } else {
                out.observation_error = Some(reason);
            }
        }
        if let Some(PlacementOutcome::Rejected(reason)) = delta.placement {
            out.push(Update::Status(reason));
        }
        // The original native accounting stays alive until UI consumption.
        out.push(Update::Event { source, event });

        if let Some(model) = &model {
            out.follow_remote_creation = model.remote_creation_follow();
        }
        if let Some((creator, created)) = &self.select_created {
            let source = model.as_ref().expect("runtime source");
            if source
                .screens()
                .iter()
                .any(|screen| screen.id.as_str() == created)
            {
                out.select_created = Some((*creator, source.screen_key(created)));
                self.select_created = None;
            }
        }
        drop(model);
        if let Some(key) = terminated {
            window.detach(window.lifecycle_token(), &key)?;
            out.changed = true;
        }
        Ok(out)
    }
    /// Withdraw this connection's size report; a server that does not decide
    /// sizes knows no `hide` and keeps the PTY as it is.
    fn hide(&self, session: &str) -> io::Result<()> {
        if self.presence.supported() {
            self.client.hide(session)
        } else {
            Ok(())
        }
    }
    /// Report a shown pane's size. A server that does not decide sizes knows
    /// no `redraw`: the first report after an attach resizes the PTY by one
    /// row and back instead, so that the session's programs redraw.
    fn report_size(&self, session: &str, cols: u16, rows: u16, redraw: bool) -> io::Result<()> {
        if redraw && !self.presence.supported() {
            let nudged = if rows < u16::MAX { rows + 1 } else { rows - 1 };
            self.client.resize(session, cols, nudged, false)?;
            return self.client.resize(session, cols, rows, false);
        }
        self.client.resize(session, cols, rows, redraw)
    }
    /// The background tabs of the tab groups the window shows, with the size
    /// each follows: its group's shown terminal's measured size, or `None`
    /// while that is not measured yet. A group whose shown tab is not a
    /// terminal has none, and a server that does not decide sizes gets none:
    /// without `hide` a report there would claim the PTY for good.
    /// `shown` is what one window shows, and `model` the source as that
    /// window sees it.
    fn followers(
        &self,
        shown: &mut ShownByWindow,
        model: &SourceWorkspace,
    ) -> HashMap<String, Option<(u16, u16)>> {
        let mut followers = HashMap::new();
        if !self.presence.supported() {
            shown.slots.clear();
            return followers;
        }
        let screen = model.shown_screen_id();
        shown.slots.retain(|(of, slot)| {
            screen == Some(of.as_str()) && model.displayed_tabs(slot).is_some()
        });
        for (_, slot) in &shown.slots {
            let Some((selected, tabs)) = model.displayed_tabs(slot) else {
                continue;
            };
            let Some(session) = model.session_for(selected) else {
                continue;
            };
            let size = shown
                .panes
                .contains(selected)
                .then(|| self.sizes.get(session).copied())
                .flatten();
            for tab in tabs {
                if !shown.panes.contains(tab) && model.session_for(tab).is_some() {
                    followers.insert(tab.to_owned(), size);
                }
            }
        }
        followers
    }
    /// What the windows show of this source, together: each window's panes
    /// checked against the Screen that window shows, and the background tabs
    /// that follow them. A window that shows no Screen of this source, or
    /// that is hidden while another window is visible, shows nothing.
    fn shown_together(
        &mut self,
        window: &mut WindowWorkspace,
    ) -> HashMap<String, Option<(u16, u16)>> {
        let back = window.window();
        let hidden = self.window_presence.hidden_beside_visible();
        let mut by_window = std::mem::take(&mut self.shown_by);
        by_window.retain(|id, _| window.has_window(*id));
        let mut followers = HashMap::new();
        self.desired_visible.clear();
        self.shown_slots.clear();
        for (id, shown) in &mut by_window {
            window.enter(*id);
            let here = window
                .shown_key()
                .is_some_and(|key| key.source_id() == self.id());
            let Some(model) = window.source(self.id()).filter(|_| here) else {
                shown.panes.clear();
                shown.slots.clear();
                continue;
            };
            shown.panes.retain(|pane| {
                model.screen_for(pane) == model.shown_screen_id()
                    && model.session_for(pane).is_some()
                    && model.is_displayed_pane(pane)
            });
            // What a hidden window showed is kept, and counts again once the
            // window is visible, without the window reporting anew.
            if hidden.contains(id) {
                continue;
            }
            followers.extend(self.followers(shown, model));
            self.desired_visible.extend(shown.panes.iter().cloned());
            self.shown_slots.extend(shown.slots.iter().cloned());
        }
        by_window.retain(|_, shown| !shown.panes.is_empty() || !shown.slots.is_empty());
        self.shown_by = by_window;
        window.enter(back);
        followers
    }
    pub fn reconcile(&mut self, window: &mut WindowWorkspace) -> anyhow::Result<SourceEffects> {
        let mut out = SourceEffects::default();
        self.files
            .expire(&self.client, self.owner, &mut out.updates);
        self.checkouts.go_on(&self.client);
        self.catalog_requests.retain(|request_id, started| {
            if started.elapsed() < Duration::from_secs(15) { return true; }
            out.push(Update::PortCatalogResult { source: self.owner, request_id: *request_id, error: Some("Host did not confirm the change; reconnect to check its catalog before retrying".into()) });
            false
        });
        let followers = self.shown_together(window);
        if let Some(model) = window.source(self.id()) {
            let desired_sessions: HashSet<String> = model
                .routes()
                .into_iter()
                .map(|route| route.session_id)
                .collect();
            self.sizes
                .retain(|session, _| desired_sessions.contains(session));
            self.pending_resize
                .retain(|session| desired_sessions.contains(session));
            self.redraw_pending
                .retain(|session| desired_sessions.contains(session));
            self.background_changes
                .retain(|session, _| desired_sessions.contains(session));
            self.pty_sizes
                .retain(|session, _| desired_sessions.contains(session));
            self.reported
                .retain(|session, _| desired_sessions.contains(session));
            // A background tab is kept reported while it follows a measured
            // size, and while its group's size is not measured yet once it
            // has been reported (a tab switch, a route refresh).
            let keeps = |visible: &HashSet<String>, pane: &str| match followers.get(pane) {
                Some(Some(_)) => true,
                Some(None) => visible.contains(pane),
                None => false,
            };
            self.closed_sessions
                .retain(|session| desired_sessions.contains(session));
            self.closed_sessions
                .extend(model.failed_template_sessions().map(str::to_owned));
            let mut pending_error = None::<String>;
            for session in self.owned_sessions.clone() {
                if !desired_sessions.contains(&session) {
                    match self.client.detach(&session) {
                        Ok(()) => {
                            self.owned_sessions.remove(&session);
                            self.attached.remove(&session);
                            self.pending_hide.remove(&session);
                            self.pending_resize.remove(&session);
                            self.redraw_pending.remove(&session);
                            self.sizes.remove(&session);
                            self.reported.remove(&session);
                            self.pty_sizes.remove(&session);
                        }
                        Err(error) => {
                            pending_error.get_or_insert_with(|| format!("Detach pending: {error}"));
                        }
                    }
                }
            }
            self.visible
                .retain(|pane| model.session_for(pane).is_some());
            let missing = desired_sessions.difference(&self.owned_sessions);
            let missing = attach_order(model, missing.cloned().collect());
            // A welcome's greeting precedes every attach, so that a window
            // nobody uses never counts as active for the sessions it attaches.
            let client = &self.client;
            if let Err(error) = self.presence.flush(Instant::now(), |report| match report {
                presence::Report::Activity { takeover } => client.activity(takeover),
                presence::Report::Idle => client.idle(),
            }) {
                pending_error.get_or_insert_with(|| format!("Activity pending: {error}"));
            }
            // A window drops the output of a connection that it does not show.
            let attach_ready = self.presence.attach_ready() && !window.shows_last(self.id());
            for session in missing {
                if attach_ready && !self.closed_sessions.contains(&session) {
                    match self
                        .client
                        .attach_terminal(&session, self.terminal_state_supported())
                    {
                        Ok(()) => {
                            self.owned_sessions.insert(session);
                        }
                        Err(error) => {
                            pending_error.get_or_insert_with(|| format!("Attach pending: {error}"));
                        }
                    }
                }
            }
            for pane in self.visible.clone() {
                if !self.desired_visible.contains(&pane) && !keeps(&self.visible, &pane) {
                    if let Some(session) = model.session_for(&pane) {
                        match self.hide(session) {
                            Ok(()) => {
                                self.visible.remove(&pane);
                                self.reported.remove(session);
                            }
                            Err(error) => {
                                pending_error
                                    .get_or_insert_with(|| format!("Hide pending: {error}"));
                            }
                        }
                    } else {
                        self.visible.remove(&pane);
                    }
                }
            }
            for session in self.pending_hide.clone() {
                if !self.attached.contains(&session) || !desired_sessions.contains(&session) {
                    self.pending_hide.remove(&session);
                } else if model.pane_for(&session).is_some_and(|pane| {
                    self.desired_visible.contains(pane) || keeps(&self.visible, pane)
                }) {
                    self.pending_hide.remove(&session);
                    self.pending_resize.insert(session);
                } else {
                    match self.hide(&session) {
                        Ok(()) => {
                            self.pending_hide.remove(&session);
                            self.reported.remove(&session);
                        }
                        Err(error) => {
                            pending_error.get_or_insert_with(|| format!("Hide pending: {error}"));
                        }
                    }
                }
            }
            for pane in &self.desired_visible {
                if let Some(session) = model.session_for(pane) {
                    if self.attached.contains(session)
                        && (!self.visible.contains(pane) || self.pending_resize.contains(session))
                    {
                        // A pane is reported at its measured size only. After a
                        // route refresh the window measures every shown pane
                        // again; a placeholder sent before that would resize
                        // the PTY there and back.
                        let Some(&(cols, rows)) = self.sizes.get(session) else {
                            continue;
                        };
                        let redraw = self.redraw_pending.contains(session);
                        match self.report_size(session, cols, rows, redraw) {
                            Ok(()) => {
                                self.visible.insert(pane.clone());
                                self.pending_resize.remove(session);
                                self.redraw_pending.remove(session);
                                self.reported.insert(session.to_owned(), (cols, rows));
                            }
                            Err(error) => {
                                pending_error
                                    .get_or_insert_with(|| format!("Resize pending: {error}"));
                            }
                        }
                    }
                }
            }
            for (pane, size) in &followers {
                let (Some((cols, rows)), Some(session)) = (*size, model.session_for(pane)) else {
                    continue;
                };
                if !self.attached.contains(session)
                    || (self.visible.contains(pane)
                        && !self.pending_resize.contains(session)
                        && self.reported.get(session) == Some(&(cols, rows)))
                {
                    continue;
                }
                let redraw = self.redraw_pending.contains(session);
                match self.report_size(session, cols, rows, redraw) {
                    Ok(()) => {
                        self.visible.insert(pane.clone());
                        self.pending_resize.remove(session);
                        self.redraw_pending.remove(session);
                        self.reported.insert(session.to_owned(), (cols, rows));
                    }
                    Err(error) => {
                        pending_error.get_or_insert_with(|| format!("Resize pending: {error}"));
                    }
                }
            }
            // Report the pane geometry first. Restore from the same ordered
            // stream without detaching, changing activity or nudging the PTY.
            for pane in &self.desired_visible {
                let Some(session) = model.session_for(pane) else {
                    continue;
                };
                let Some(&previous) = self.background_changes.get(session) else {
                    continue;
                };
                if self.exposure(pane) <= previous || !self.reported.contains_key(session) {
                    continue;
                }
                match self.client.resync_terminal(session) {
                    Ok(()) => {
                        self.background_changes.remove(session);
                    }
                    Err(error) => {
                        pending_error
                            .get_or_insert_with(|| format!("Terminal resync pending: {error}"));
                    }
                }
            }
            match pending_error {
                None => self.control_error = None,
                Some(status) if self.control_error.as_deref() == Some(status.as_str()) => {}
                Some(status) => {
                    out.push(Update::Status(status.clone()));
                    self.control_error = Some(status);
                }
            }
        }
        if window
            .source(self.id())
            .is_some_and(|model| self.workspace_refresh.needs_flush(model))
        {
            let mut model = window.source_mut(self.id()).expect("runtime source");
            match self.workspace_refresh.flush(&mut model, &self.client) {
                Ok(()) => self.refresh_error = None,
                Err(error) => {
                    // Refreshes are read-only and keep their dirty state on
                    // admission failure. Retry them without ending the owned
                    // service or replaying a mutation/input command.
                    let status = format!("Workspace refresh pending: {error}");
                    if self.refresh_error.as_deref() != Some(status.as_str()) {
                        out.push(Update::Status(status.clone()));
                        self.refresh_error = Some(status);
                    }
                }
            }
        }

        Ok(out)
    }
}

/// Terminals in sight get their picture first. The others follow in a fixed
/// order.
fn attach_order(model: &SourceWorkspace, mut sessions: Vec<String>) -> Vec<String> {
    sessions.sort_by_cached_key(|session| {
        let pane = model.pane_for(session);
        let shown = pane.is_some_and(|pane| model.is_displayed_pane(pane));
        (!shown, session.clone())
    });
    sessions
}

#[cfg(all(test, not(target_os = "windows")))]
mod tests {
    use super::*;
    use crate::workspace::MaximizeTarget;

    #[test]
    fn terminals_in_sight_are_attached_first() {
        let mut window = WindowWorkspace::new(uuid::Uuid::new_v4());
        let screens = ["a", "b", "c"];
        let screens = window.ui_test_local_screens_fixture(&screens).unwrap();
        window
            .select(window.lifecycle_token(), &screens[1])
            .unwrap();
        let model = window.local_source();
        let sessions = ["s-c", "s-b", "s-a"].map(str::to_owned).to_vec();
        assert_eq!(attach_order(model, sessions), ["s-b", "s-a", "s-c"]);
    }

    #[tokio::test]
    async fn remote_creation_real_stream_confirms_canonical_name_and_late_cancel_prevents_selection(
    ) {
        if !splitty_core::pty::testing::pty_available() {
            return;
        }
        let (runtime, path) = crate::appearance::local::tests::fixture();
        let service = crate::EmbeddedService::from_runtime(runtime);
        let client = service.connect().await.unwrap();
        let initial = client.create_screen("Screen 1").unwrap();
        let unopened = client.create_screen("Screen 3").unwrap();
        let mut window = WindowWorkspace::new(uuid::Uuid::new_v4());
        let local_key = window
            .ui_test_screen_order_fixture(&[(&initial.screen_id, "Local")], None)
            .unwrap()
            .remove(0);
        let id = window
            .admit_remote(window.lifecycle_token(), "create.test")
            .unwrap();
        window.test_bind_remote_client(id, &client);
        let token = window.source(id).unwrap().source_token();
        window.confirm_ready(token).unwrap();
        let target = window.host(id).unwrap().action_target().clone();
        let mut source = SourceRuntime::new(client, token);
        tokio::time::timeout(std::time::Duration::from_secs(15), async {
            loop {
                source.reconcile(&mut window).unwrap();
                let event = source.client.next_event().await.unwrap().unwrap();
                source.event(&mut window, Box::new(event)).unwrap();
                if window
                    .source(id)
                    .unwrap()
                    .live_catalog()
                    .is_some_and(|catalog| catalog.len() == 2)
                    && !source.observation_pending(&window)
                {
                    break;
                }
            }
        })
        .await
        .unwrap();
        window.host_mut(&target).unwrap().catalog = crate::workspace::CatalogState::Ready;
        let old = window.source(id).unwrap().screen_key(&initial.screen_id);
        window.open_existing(token, &old).unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(15), async {
            loop {
                source.reconcile(&mut window).unwrap();
                let event = source.client.next_event().await.unwrap().unwrap();
                source.event(&mut window, Box::new(event)).unwrap();
                if window
                    .source(id)
                    .unwrap()
                    .screen(&initial.screen_id)
                    .unwrap()
                    .snapshot()
                    .is_some()
                    && !source.observation_pending(&window)
                {
                    break;
                }
            }
        })
        .await
        .unwrap();
        window.select(window.lifecycle_token(), &local_key).unwrap();
        let stale = source
            .command(
                &mut window,
                Command::new(
                    token,
                    CommandKind::RenameScreen {
                        screen: initial.screen_id.clone(),
                        connection: uuid::Uuid::new_v4(),
                        name: "Stale rename".into(),
                    },
                ),
            )
            .unwrap();
        assert!(
            matches!(stale.updates.as_slice(), [Update::Status(reason)] if reason.contains("previous connection"))
        );
        let rename = Command::new(
            token,
            CommandKind::RenameScreen {
                screen: initial.screen_id.clone(),
                connection: token.connection_id(),
                name: "Renamed on host".into(),
            },
        );
        // The live worker checks this envelope before reaching SourceRuntime.
        // Exercising only the driver would miss a local-only classification.
        validate_worker_command_source(&window, &rename)
            .expect("worker ingress admits the captured remote rename while local is selected");
        source.command(&mut window, rename).unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(15), async {
            loop {
                source.reconcile(&mut window).unwrap();
                let event = source.client.next_event().await.unwrap().unwrap();
                source.event(&mut window, Box::new(event)).unwrap();
                if window.source(id).unwrap().screens().iter().any(|screen| {
                    screen.id.as_str() == initial.screen_id
                        && screen.name.as_deref() == Some("Renamed on host")
                }) {
                    break;
                }
            }
        })
        .await
        .unwrap();
        assert_eq!(window.shown_key(), Some(local_key.clone()));
        assert_eq!(
            window.local_source().screens()[0].name.as_deref(),
            Some("Local")
        );
        let blocked = window
            .prepare_remote_screen_creation(&target, token)
            .unwrap();
        source.pending_close = Some(PendingClose {
            source: Some(token),
            request_id: 8,
            target: CloseTarget::Pane {
                screen: initial.screen_id.clone(),
                pane: initial.pane_id.clone(),
            },
            barrier_generation: 0,
            catalog_barrier_seen: false,
            failure: None,
        });
        let closing = source
            .command(
                &mut window,
                Command::new(
                    token,
                    CommandKind::RenameScreen {
                        screen: initial.screen_id.clone(),
                        connection: token.connection_id(),
                        name: "Closing rename".into(),
                    },
                ),
            )
            .unwrap();
        assert!(
            matches!(closing.updates.as_slice(), [Update::Status(reason)] if reason.contains("close operation"))
        );
        let rejected = source
            .command(
                &mut window,
                Command::new(
                    token,
                    CommandKind::CreateRemoteScreen {
                        request: blocked.clone(),
                    },
                ),
            )
            .unwrap();
        assert!(matches!(
            rejected.updates.as_slice(),
            [Update::RemoteScreenCreateRejected { .. }]
        ));
        assert!(window
            .source(id)
            .unwrap()
            .remote_screen_creation()
            .is_none());
        source.pending_close = None;
        let request = window
            .prepare_remote_screen_creation(&target, token)
            .unwrap();
        let result = source
            .command(
                &mut window,
                Command::new(
                    token,
                    CommandKind::CreateRemoteScreen {
                        request: request.clone(),
                    },
                ),
            )
            .unwrap();
        assert!(result.changed);
        assert!(result.updates.is_empty());
        let duplicate = source
            .command(
                &mut window,
                Command::new(
                    token,
                    CommandKind::CreateRemoteScreen {
                        request: request.clone(),
                    },
                ),
            )
            .unwrap();
        assert!(duplicate.updates.is_empty());
        assert!(request.is_follow_requested());
        let created = window
            .source(id)
            .unwrap()
            .remote_screen_creation()
            .unwrap()
            .screen_id()
            .to_owned();
        assert!(window
            .source(id)
            .unwrap()
            .screen(&unopened.screen_id)
            .is_none());
        let effects = tokio::time::timeout(std::time::Duration::from_secs(15), async {
            loop {
                source.reconcile(&mut window).unwrap();
                let event = source.client.next_event().await.unwrap().unwrap();
                let effects = source.event(&mut window, Box::new(event)).unwrap();
                if effects.follow_remote_creation.is_some() {
                    break effects;
                }
            }
        })
        .await
        .unwrap();
        // Renaming the original frees its old suggested name for creation.
        assert_eq!(
            window
                .source(id)
                .unwrap()
                .screens()
                .iter()
                .find(|screen| screen.id.as_str() == created)
                .unwrap()
                .name
                .as_deref(),
            Some("Screen 1")
        );
        assert!(window
            .source(id)
            .unwrap()
            .screen(&created)
            .unwrap()
            .snapshot()
            .unwrap()
            .panes
            .values()
            .any(|pane| pane.session_id.is_some()));
        request.cancel_follow(); // Between event preparation and publication, as destination navigation can do.
        let (updates, mut receive) = mpsc::channel(16);
        publish_source_effects(
            &mut window,
            effects,
            &outbox::Outbox::new(updates.clone()),
            &AtomicBool::new(false),
        )
        .await
        .unwrap();
        while receive.try_recv().is_ok() {}
        assert_eq!(window.shown_key(), Some(local_key));
        let key = window.source(id).unwrap().screen_key(&created);
        window.detach(window.lifecycle_token(), &key).unwrap();
        source.reconcile(&mut window).unwrap();
        source.client.request_workspace().unwrap();
        let catalog = tokio::time::timeout(std::time::Duration::from_secs(15), async {
            loop {
                let event = source.client.next_event().await.unwrap().unwrap();
                if event
                    .json()
                    .is_some_and(|value| value["type"] == "mux.workspace_snapshot")
                {
                    break event;
                }
            }
        })
        .await
        .unwrap();
        let screens = catalog.json().unwrap()["screens"].as_array().unwrap();
        assert_eq!(
            screens.len(),
            3,
            "reconciliation never repeats creation or closes detached host work"
        );
        assert!(screens.iter().any(|screen| screen["id"] == created));
        drop(catalog);
        source.client.finish().await.unwrap();
        service.close().await.unwrap();
        let _ = std::fs::remove_dir_all(path);
    }

    /// Drive the source as the worker does (reconcile, then one event) until
    /// `done`, collecting each session's terminal output.
    async fn pump_until(
        source: &mut SourceRuntime,
        window: &mut WindowWorkspace,
        output: &mut HashMap<String, Vec<u8>>,
        what: &str,
        mut done: impl FnMut(&SourceRuntime, &WindowWorkspace, &HashMap<String, Vec<u8>>) -> bool,
    ) {
        tokio::time::timeout(std::time::Duration::from_secs(15), async {
            loop {
                source.reconcile(window).unwrap();
                if done(source, window, output) {
                    break;
                }
                let event = source.client.next_event().await.unwrap().unwrap();
                if let Some(chunk) = event.output() {
                    output
                        .entry(chunk.session_id.to_owned())
                        .or_default()
                        .extend_from_slice(chunk.bytes);
                }
                source.event(window, Box::new(event)).unwrap();
            }
        })
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for {what}"));
    }

    fn contains(haystack: &[u8], needle: &[u8]) -> bool {
        haystack.windows(needle.len()).any(|part| part == needle)
    }

    /// What the window sends after a route refresh: the shown panes, then
    /// each pane's measured size, as separate commands.
    fn report_layout(
        source: &mut SourceRuntime,
        window: &mut WindowWorkspace,
        id: SourceId,
        screen: &ScreenKey,
        sizes: &[(&str, u16, u16)],
    ) {
        let model = window.source(id).unwrap();
        let token = model.source_token();
        let generation = model.route_generation();
        let routes: Vec<_> = sizes
            .iter()
            .map(|(pane, cols, rows)| {
                let session = model.session_for(pane).unwrap().to_owned();
                (TerminalToken::new(token, pane, &session), *cols, *rows)
            })
            .collect();
        source
            .command(
                window,
                Command::new(
                    token,
                    CommandKind::Visible {
                        screen: Some(screen.clone()),
                        route_generation: generation,
                        panes: sizes.iter().map(|(pane, ..)| (*pane).to_owned()).collect(),
                    },
                ),
            )
            .unwrap();
        source.reconcile(window).unwrap();
        for (route, cols, rows) in routes {
            source
                .command(
                    window,
                    Command::new(
                        token,
                        CommandKind::ResizePane {
                            route,
                            screen: screen.clone(),
                            route_generation: generation,
                            cols,
                            rows,
                        },
                    ),
                )
                .unwrap();
            source.reconcile(window).unwrap();
        }
    }

    #[tokio::test]
    async fn host_layout_refresh_leaves_a_pane_of_unchanged_size_alone() {
        if !splitty_core::pty::testing::pty_available() {
            return;
        }
        let (runtime, path) = crate::appearance::local::tests::fixture();
        let service = crate::EmbeddedService::from_runtime(runtime);
        let client = service.connect().await.unwrap();
        let initial = client.create_screen("Screen 1").unwrap();
        let mut window = WindowWorkspace::new(uuid::Uuid::new_v4());
        window
            .ui_test_screen_order_fixture(&[(&initial.screen_id, "Local")], None)
            .unwrap();
        let id = window
            .admit_remote(window.lifecycle_token(), "layout.test")
            .unwrap();
        window.test_bind_remote_client(id, &client);
        let token = window.source(id).unwrap().source_token();
        window.confirm_ready(token).unwrap();
        let target = window.host(id).unwrap().action_target().clone();
        let mut source = SourceRuntime::new(client, token);
        let mut output = HashMap::new();
        pump_until(
            &mut source,
            &mut window,
            &mut output,
            "the host catalog",
            |source, window, _| {
                window
                    .source(id)
                    .unwrap()
                    .live_catalog()
                    .is_some_and(|catalog| !catalog.is_empty())
                    && !source.observation_pending(window)
            },
        )
        .await;
        window.host_mut(&target).unwrap().catalog = crate::workspace::CatalogState::Ready;
        let screen = window.source(id).unwrap().screen_key(&initial.screen_id);
        window.open_existing(token, &screen).unwrap();
        if window.shown_key().as_ref() != Some(&screen) {
            window.select(window.lifecycle_token(), &screen).unwrap();
        }
        assert_eq!(
            window.source(id).unwrap().kind(),
            SourceKind::Remote,
            "every layout operation refreshes a host source's routes"
        );
        let attached = |count: usize| {
            move |source: &SourceRuntime, window: &WindowWorkspace, _: &HashMap<_, _>| {
                let model = window.source(id).unwrap();
                let routes = model.routes();
                routes.len() == count
                    && routes
                        .iter()
                        .all(|route| source.attached.contains(&route.session_id))
                    && !source.observation_pending(window)
            }
        };
        pump_until(
            &mut source,
            &mut window,
            &mut output,
            "the first pane",
            attached(1),
        )
        .await;
        let pane_a = initial.pane_id.clone();
        source
            .command(
                &mut window,
                Command::new(
                    token,
                    CommandKind::Split {
                        screen: screen.clone(),
                        pane: pane_a.clone(),
                        axis: Axis::Horizontal,
                    },
                ),
            )
            .unwrap();
        pump_until(
            &mut source,
            &mut window,
            &mut output,
            "the split",
            attached(2),
        )
        .await;
        let model = window.source(id).unwrap();
        let pane_b = model
            .routes()
            .into_iter()
            .find(|route| route.pane_id != pane_a)
            .unwrap();
        report_layout(
            &mut source,
            &mut window,
            id,
            &screen,
            &[(&pane_a, 50, 30), (&pane_b.pane_id, 50, 30)],
        );
        // A program that prints each SIGWINCH it gets, then each input line.
        let watcher = br#"exec sh -c 'trap "printf \"W%sH_%s\\n\" INC \"\$(stty size)\"" WINCH; printf "RE%sY\\n" AD; while :; do read -r line && printf "GOT_%s\\n" "$line"; done'"#;
        let input = |bytes: Vec<u8>| {
            Command::new(
                token,
                CommandKind::Input {
                    route: TerminalToken::new(token, &pane_b.pane_id, &pane_b.session_id),
                    bytes,
                },
            )
        };
        source
            .command(&mut window, input([&watcher[..], b"\n"].concat()))
            .unwrap();
        let session_b = pane_b.session_id.clone();
        pump_until(
            &mut source,
            &mut window,
            &mut output,
            "the watcher",
            |_, _, output| {
                output
                    .get(&session_b)
                    .is_some_and(|bytes| contains(bytes, b"READY"))
            },
        )
        .await;
        // The redraw after the attach has passed before the watcher's output
        // counts: what it printed for that redraw is drained and dropped.
        redraw_settled().await;
        source
            .command(&mut window, input(b"SETTLED\n".to_vec()))
            .unwrap();
        pump_until(
            &mut source,
            &mut window,
            &mut output,
            "the redraw's end",
            |_, _, output| {
                output
                    .get(&session_b)
                    .is_some_and(|bytes| contains(bytes, b"GOT_SETTLED"))
            },
        )
        .await;
        output.remove(&session_b);

        // Splitting the other pane changes nothing about this one's size.
        source
            .command(
                &mut window,
                Command::new(
                    token,
                    CommandKind::Split {
                        screen: screen.clone(),
                        pane: pane_a.clone(),
                        axis: Axis::Vertical,
                    },
                ),
            )
            .unwrap();
        pump_until(
            &mut source,
            &mut window,
            &mut output,
            "the second split",
            attached(3),
        )
        .await;
        redraw_settled().await;
        let model = window.source(id).unwrap();
        let pane_c = model
            .routes()
            .into_iter()
            .find(|route| route.pane_id != pane_a && route.pane_id != pane_b.pane_id)
            .unwrap();
        report_layout(
            &mut source,
            &mut window,
            id,
            &screen,
            &[
                (&pane_a, 50, 15),
                (&pane_c.pane_id, 50, 14),
                (&pane_b.pane_id, 50, 30),
            ],
        );
        source
            .command(&mut window, input(b"FIRST\n".to_vec()))
            .unwrap();
        pump_until(
            &mut source,
            &mut window,
            &mut output,
            "the first line",
            |_, _, output| {
                output
                    .get(&session_b)
                    .is_some_and(|bytes| contains(bytes, b"GOT_FIRST"))
            },
        )
        .await;
        let seen = String::from_utf8_lossy(&output[&session_b]).into_owned();
        assert!(
            !seen.contains("WINCH_"),
            "a pane whose size did not change got SIGWINCH: {seen:?}"
        );

        // A real change of its size still reaches the PTY.
        report_layout(
            &mut source,
            &mut window,
            id,
            &screen,
            &[
                (&pane_a, 50, 15),
                (&pane_c.pane_id, 50, 14),
                (&pane_b.pane_id, 50, 29),
            ],
        );
        source
            .command(&mut window, input(b"SECOND\n".to_vec()))
            .unwrap();
        pump_until(
            &mut source,
            &mut window,
            &mut output,
            "the second line",
            |_, _, output| {
                output
                    .get(&session_b)
                    .is_some_and(|bytes| contains(bytes, b"GOT_SECOND"))
            },
        )
        .await;
        let seen = String::from_utf8_lossy(&output[&session_b]).into_owned();
        assert!(seen.contains("WINCH_29 50"), "{seen:?}");
        source.client.finish().await.unwrap();
        service.close().await.unwrap();
        let _ = std::fs::remove_dir_all(path);
    }

    /// [`pump_until`], reporting `pane` (its id and size) as shown again
    /// after every route refresh, as the window measures its panes then.
    #[allow(clippy::too_many_arguments)]
    async fn pump_reporting(
        source: &mut SourceRuntime,
        window: &mut WindowWorkspace,
        output: &mut HashMap<String, Vec<u8>>,
        id: SourceId,
        screen: &ScreenKey,
        pane: (&str, u16, u16),
        what: &str,
        mut done: impl FnMut(&SourceRuntime, &WindowWorkspace, &HashMap<String, Vec<u8>>) -> bool,
    ) {
        let mut reported = window.source(id).unwrap().route_generation();
        tokio::time::timeout(std::time::Duration::from_secs(15), async {
            loop {
                source.reconcile(window).unwrap();
                if done(source, window, output) {
                    break;
                }
                let event = source.client.next_event().await.unwrap().unwrap();
                if let Some(chunk) = event.output() {
                    output
                        .entry(chunk.session_id.to_owned())
                        .or_default()
                        .extend_from_slice(chunk.bytes);
                }
                source.event(window, Box::new(event)).unwrap();
                let generation = window.source(id).unwrap().route_generation();
                if generation != reported && !source.observation_pending(window) {
                    // The worker acts on the refresh before the window's
                    // measurement of the new routes reaches it.
                    source.reconcile(window).unwrap();
                    report_layout(source, window, id, screen, &[pane]);
                    reported = generation;
                }
            }
        })
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for {what}"));
    }

    /// A program's title change makes the host publish the pane's metadata,
    /// and the host source reads the pane's Screen again while nobody touches
    /// the window. With `other_viewer`, a second connection shows the session
    /// at another size and is idle, so the PTY follows this window's report
    /// only as long as the window keeps it.
    async fn host_metadata_refresh_leaves_pane_sizes_alone(other_viewer: bool) {
        if !splitty_core::pty::testing::pty_available() {
            return;
        }
        let (runtime, path) = crate::appearance::local::tests::fixture();
        let host = runtime.state.clone();
        let service = crate::EmbeddedService::from_runtime(runtime);
        let client = service.connect().await.unwrap();
        let initial = client.create_screen("Screen 1").unwrap();
        let mut window = WindowWorkspace::new(uuid::Uuid::new_v4());
        window
            .ui_test_screen_order_fixture(&[(&initial.screen_id, "Local")], None)
            .unwrap();
        let id = window
            .admit_remote(window.lifecycle_token(), "metadata.test")
            .unwrap();
        window.test_bind_remote_client(id, &client);
        let token = window.source(id).unwrap().source_token();
        window.confirm_ready(token).unwrap();
        let target = window.host(id).unwrap().action_target().clone();
        let mut source = SourceRuntime::new(client, token);
        let mut output = HashMap::new();
        pump_until(
            &mut source,
            &mut window,
            &mut output,
            "the host catalog",
            |source, window, _| {
                window
                    .source(id)
                    .unwrap()
                    .live_catalog()
                    .is_some_and(|catalog| !catalog.is_empty())
                    && !source.observation_pending(window)
            },
        )
        .await;
        window.host_mut(&target).unwrap().catalog = crate::workspace::CatalogState::Ready;
        let screen = window.source(id).unwrap().screen_key(&initial.screen_id);
        window.open_existing(token, &screen).unwrap();
        if window.shown_key().as_ref() != Some(&screen) {
            window.select(window.lifecycle_token(), &screen).unwrap();
        }
        let pane = initial.pane_id.clone();
        pump_until(
            &mut source,
            &mut window,
            &mut output,
            "the pane",
            |source, window, _| {
                let model = window.source(id).unwrap();
                model.routes().len() == 1
                    && source.attached.contains(&model.routes()[0].session_id)
                    && !source.observation_pending(window)
            },
        )
        .await;
        let session = window.source(id).unwrap().routes()[0].session_id.clone();
        report_layout(&mut source, &mut window, id, &screen, &[(&pane, 50, 30)]);

        let mut other = None;
        if other_viewer {
            let mut viewer = service.connect().await.unwrap();
            viewer.attach(&session).unwrap();
            let mut sizes = 0;
            tokio::time::timeout(std::time::Duration::from_secs(15), async {
                while sizes < 2 {
                    let event = viewer.next_event().await.unwrap().unwrap();
                    match event.json().and_then(|json| json["type"].as_str()) {
                        Some("attached") => {
                            viewer.resize(&session, 60, 20, false).unwrap();
                            viewer.idle().unwrap();
                            // Answered once the idle before it counts.
                            viewer.resize(&session, 60, 20, false).unwrap();
                        }
                        Some("size") => sizes += 1,
                        _ => {}
                    }
                }
            })
            .await
            .expect("the other viewer's size");
            other = Some(viewer);
        }

        // A program that prints each SIGWINCH it gets, then each input line.
        let watcher = br#"exec sh -c 'trap "printf \"W%sH_%s\\n\" INC \"\$(stty size)\"" WINCH; printf "RE%sY\\n" AD; while :; do read -r line && printf "GOT_%s\\n" "$line"; done'"#;
        let input = |bytes: Vec<u8>| {
            Command::new(
                token,
                CommandKind::Input {
                    route: TerminalToken::new(token, &pane, &session),
                    bytes,
                },
            )
        };
        source
            .command(&mut window, input([&watcher[..], b"\n"].concat()))
            .unwrap();
        let seen = |needle: &'static [u8]| {
            let session = session.clone();
            move |_: &SourceRuntime, _: &WindowWorkspace, output: &HashMap<String, Vec<u8>>| {
                output
                    .get(&session)
                    .is_some_and(|bytes| contains(bytes, needle))
            }
        };
        pump_reporting(
            &mut source,
            &mut window,
            &mut output,
            id,
            &screen,
            (&pane, 50, 30),
            "the watcher",
            seen(b"READY"),
        )
        .await;
        // The redraw after the attach has passed before the watcher's output
        // counts.
        redraw_settled().await;
        source
            .command(&mut window, input(b"SETTLED\n".to_vec()))
            .unwrap();
        pump_reporting(
            &mut source,
            &mut window,
            &mut output,
            id,
            &screen,
            (&pane, 50, 30),
            "the redraw's end",
            seen(b"GOT_SETTLED"),
        )
        .await;
        output.remove(&session);
        let before = window.source(id).unwrap().route_generation();

        // What the host's pane observer does when the program changes the
        // terminal title, as such programs do in bursts while they wait.
        for title in ["Working", "Working.", "Working.."] {
            host.mux_store
                .dispatch(splitty_core::mux::Op::UpdateSessionMetadata {
                    title_process: None,
                    session_id: session.as_str().into(),
                    display_title: title.into(),
                    cwd: String::new(),
                    shell_cwd: None,
                    busy: true,
                    exited: false,
                    exit_code: None,
                    close: false,
                })
                .unwrap();
            host.client_state
                .notify_tx
                .send(&splitty_core::protocol::ServerEvent::mux_nudge(
                    "session_metadata".into(),
                    Some(initial.screen_id.clone()),
                ));
        }
        let revision = host
            .mux_store
            .get_screen(&initial.screen_id.as_str().into())
            .unwrap()
            .revision;
        pump_reporting(
            &mut source,
            &mut window,
            &mut output,
            id,
            &screen,
            (&pane, 50, 30),
            "the title's refresh",
            |source, window, _| {
                window
                    .source(id)
                    .unwrap()
                    .screen(&initial.screen_id)
                    .and_then(|screen| screen.snapshot())
                    .is_some_and(|snapshot| snapshot.revision >= revision)
                    && !source.observation_pending(window)
            },
        )
        .await;
        assert_eq!(
            window.source(id).unwrap().route_generation(),
            before,
            "a title change keeps the host source's routes"
        );
        source
            .command(&mut window, input(b"PING\n".to_vec()))
            .unwrap();
        pump_reporting(
            &mut source,
            &mut window,
            &mut output,
            id,
            &screen,
            (&pane, 50, 30),
            "the next line",
            seen(b"GOT_PING"),
        )
        .await;
        let seen = String::from_utf8_lossy(&output[&session]).into_owned();
        assert!(
            !seen.contains("WINCH_"),
            "a refresh for a title change resized the PTY: {seen:?}"
        );
        drop(other);
        source.client.finish().await.unwrap();
        service.close().await.unwrap();
        let _ = std::fs::remove_dir_all(path);
    }

    #[tokio::test]
    async fn host_metadata_refresh_leaves_a_pane_of_unchanged_size_alone() {
        host_metadata_refresh_leaves_pane_sizes_alone(false).await;
    }

    #[tokio::test]
    async fn host_metadata_refresh_keeps_the_size_report_of_a_shown_pane() {
        host_metadata_refresh_leaves_pane_sizes_alone(true).await;
    }

    /// The reads a host source asks its connection for, as their answers
    /// arrive, and the nudges that ask for them.
    #[derive(Debug, Default)]
    struct Reads {
        catalogs: usize,
        snapshots: HashMap<String, usize>,
        metadata_nudges: HashMap<String, usize>,
    }

    impl Reads {
        fn see(&mut self, json: &serde_json::Value) {
            match json["type"].as_str() {
                Some("mux.workspace_snapshot") => self.catalogs += 1,
                Some("mux.screen_snapshot") => {
                    if let Some(screen) = json["screen"]["id"].as_str() {
                        *self.snapshots.entry(screen.to_owned()).or_default() += 1;
                    }
                }
                Some("mux.nudge") if json["reason"] == "session_metadata" => {
                    if let Some(screen) = json["screenId"].as_str() {
                        *self.metadata_nudges.entry(screen.to_owned()).or_default() += 1;
                    }
                }
                _ => {}
            }
        }
        fn snapshots_of(&self, screen: &str) -> usize {
            self.snapshots.get(screen).copied().unwrap_or_default()
        }
    }

    /// [`pump_until`], counting the source's reads in `reads`.
    async fn pump_counting(
        source: &mut SourceRuntime,
        window: &mut WindowWorkspace,
        output: &mut HashMap<String, Vec<u8>>,
        reads: &mut Reads,
        what: &str,
        mut done: impl FnMut(&SourceRuntime, &WindowWorkspace, &HashMap<String, Vec<u8>>) -> bool,
    ) {
        tokio::time::timeout(std::time::Duration::from_secs(15), async {
            loop {
                source.reconcile(window).unwrap();
                if done(source, window, output) {
                    break;
                }
                let event = source.client.next_event().await.unwrap().unwrap();
                if let Some(chunk) = event.output() {
                    output
                        .entry(chunk.session_id.to_owned())
                        .or_default()
                        .extend_from_slice(chunk.bytes);
                }
                if let Some(json) = event.json() {
                    reads.see(json);
                }
                source.event(window, Box::new(event)).unwrap();
            }
        })
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for {what}: {reads:?}"));
    }

    /// A program that animates its title on a host makes the host nudge the
    /// pane's Screen with `session_metadata` for every change. The host source
    /// reads that Screen alone and keeps its routes; a layout change, also one
    /// that arrives with a metadata nudge, still refreshes every opened Screen
    /// coherently.
    #[tokio::test]
    async fn host_title_changes_read_only_their_screen_and_keep_the_routes() {
        if !splitty_core::pty::testing::pty_available() {
            return;
        }
        let (runtime, path) = crate::appearance::local::tests::fixture();
        let host = runtime.state.clone();
        let service = crate::EmbeddedService::from_runtime(runtime);
        let client = service.connect().await.unwrap();
        let shown = client.create_screen("Screen 1").unwrap();
        let hidden = client.create_screen("Screen 2").unwrap();
        let mut window = WindowWorkspace::new(uuid::Uuid::new_v4());
        window
            .ui_test_screen_order_fixture(&[(&shown.screen_id, "Local")], None)
            .unwrap();
        let id = window
            .admit_remote(window.lifecycle_token(), "title.test")
            .unwrap();
        window.test_bind_remote_client(id, &client);
        let token = window.source(id).unwrap().source_token();
        window.confirm_ready(token).unwrap();
        let target = window.host(id).unwrap().action_target().clone();
        let mut source = SourceRuntime::new(client, token);
        let mut output = HashMap::new();
        let mut reads = Reads::default();
        pump_counting(
            &mut source,
            &mut window,
            &mut output,
            &mut reads,
            "the host catalog",
            |source, window, _| {
                window
                    .source(id)
                    .unwrap()
                    .live_catalog()
                    .is_some_and(|catalog| catalog.len() == 2)
                    && !source.observation_pending(window)
            },
        )
        .await;
        window.host_mut(&target).unwrap().catalog = crate::workspace::CatalogState::Ready;
        let shown_key = window.source(id).unwrap().screen_key(&shown.screen_id);
        let hidden_key = window.source(id).unwrap().screen_key(&hidden.screen_id);
        window.open_existing(token, &hidden_key).unwrap();
        window.open_existing(token, &shown_key).unwrap();
        if window.shown_key().as_ref() != Some(&shown_key) {
            window.select(window.lifecycle_token(), &shown_key).unwrap();
        }
        let attached = |count: usize| {
            move |source: &SourceRuntime, window: &WindowWorkspace, _: &HashMap<_, _>| {
                let routes = window.source(id).unwrap().routes();
                routes.len() == count
                    && routes
                        .iter()
                        .all(|route| source.attached.contains(&route.session_id))
                    && !source.observation_pending(window)
            }
        };
        pump_counting(
            &mut source,
            &mut window,
            &mut output,
            &mut reads,
            "both panes",
            attached(2),
        )
        .await;
        let model = window.source(id).unwrap();
        let session = model.session_for(&shown.pane_id).unwrap().to_owned();
        let title = |window: &WindowWorkspace| {
            window
                .source(id)
                .unwrap()
                .screen(&shown.screen_id)
                .and_then(|screen| screen.snapshot())
                .and_then(|snapshot| snapshot.sessions.get(&session.as_str().into()))
                .and_then(|entry| entry.display_title.clone())
        };

        // What the host's pane observer does, about every 500 ms, while a
        // program in the shown pane animates its title: store the metadata,
        // then nudge the Screen. Each title is waited for, so every nudge is
        // read on its own, as when the observer's reads are apart.
        let metadata = |session: &str, title: &str, exited: bool| {
            splitty_core::mux::Op::UpdateSessionMetadata {
                title_process: None,
                session_id: session.into(),
                display_title: title.into(),
                cwd: String::new(),
                shell_cwd: None,
                busy: !exited,
                exited,
                exit_code: exited.then_some(0),
                close: exited,
            }
        };
        let nudge = |screen: &str| {
            splitty_core::protocol::ServerEvent::mux_nudge(
                "session_metadata".into(),
                Some(screen.to_owned()),
            )
        };
        let before = window.source(id).unwrap().route_generation();
        reads = Reads::default();
        let titles = ["Working", "Working.", "Working..", "Working..."];
        for step in titles {
            host.mux_store
                .dispatch(metadata(&session, step, false))
                .unwrap();
            host.client_state.notify_tx.send(&nudge(&shown.screen_id));
            pump_counting(
                &mut source,
                &mut window,
                &mut output,
                &mut reads,
                "the title",
                |source, window, _| {
                    title(window).as_deref() == Some(step) && !source.observation_pending(window)
                },
            )
            .await;
        }
        eprintln!("title burst: {reads:?}");
        assert_eq!(
            window.source(id).unwrap().route_generation(),
            before,
            "title changes keep the routes"
        );
        assert_eq!(reads.catalogs, 0, "no catalog read: {reads:?}");
        assert_eq!(
            reads.snapshots_of(&shown.screen_id),
            titles.len(),
            "one read of the Screen per nudge: {reads:?}"
        );
        assert_eq!(
            reads.snapshots_of(&hidden.screen_id),
            0,
            "no read of another Screen: {reads:?}"
        );
        assert_eq!(window.source(id).unwrap().routes().len(), 2);

        // Another connection splits the shown pane: a layout operation.
        let other = service.connect().await.unwrap();
        other
            .submit_screen_op(
                &shown.screen_id,
                &splitty_core::mux::ScreenOp::SplitPane {
                    pane_id: shown.pane_id.as_str().into(),
                    axis: Axis::Horizontal,
                    new_pane_index: None,
                    new_pane_id: None,
                    resulting_sizes: None,
                    cwd: None,
                    shell_profile_id: None,
                },
            )
            .unwrap();
        let before = window.source(id).unwrap().route_generation();
        reads = Reads::default();
        pump_counting(
            &mut source,
            &mut window,
            &mut output,
            &mut reads,
            "the split",
            attached(3),
        )
        .await;
        eprintln!("external split: {reads:?}");
        assert!(window.source(id).unwrap().route_generation() > before);
        assert!(reads.catalogs >= 2, "fenced by two catalogs: {reads:?}");
        assert!(reads.snapshots_of(&hidden.screen_id) >= 1, "{reads:?}");

        // The new pane's program exits and the host closes its pane on exit,
        // as its observer does, with a metadata nudge: the read of the Screen
        // shows the layout change.
        let model = window.source(id).unwrap();
        let split = model
            .routes()
            .into_iter()
            .find(|route| {
                route.pane_id != shown.pane_id
                    && model.screen_for(&route.pane_id) == Some(shown.screen_id.as_str())
            })
            .unwrap();
        let before = model.route_generation();
        reads = Reads::default();
        let effects = host
            .mux_store
            .dispatch(metadata(&split.session_id, "exited", true))
            .unwrap();
        host.client_state
            .effect_runner
            .execute(effects, &host.client_state.env)
            .await;
        host.client_state.notify_tx.send(&nudge(&shown.screen_id));
        pump_counting(
            &mut source,
            &mut window,
            &mut output,
            &mut reads,
            "the closed pane",
            |source, window, _| {
                window
                    .source(id)
                    .unwrap()
                    .session_for(&split.pane_id)
                    .is_none()
                    && !source.observation_pending(window)
            },
        )
        .await;
        eprintln!("close on exit: {reads:?}");
        assert!(window.source(id).unwrap().route_generation() > before);
        assert!(reads.catalogs >= 2, "fenced by two catalogs: {reads:?}");
        assert!(reads.snapshots_of(&hidden.screen_id) >= 1, "{reads:?}");
        assert_eq!(window.source(id).unwrap().routes().len(), 2);

        drop(other);
        source.client.finish().await.unwrap();
        service.close().await.unwrap();
        let _ = std::fs::remove_dir_all(path);
    }

    /// A window whose source drives a connection to the test service as a
    /// host's, showing one Screen whose pane it reports at `pane_size`.
    struct ShownWindow {
        source: SourceRuntime,
        window: WindowWorkspace,
        presence: presence::WindowPresenceCell,
        id: SourceId,
        token: SourceToken,
        screen: ScreenKey,
        /// The window's local Screen, of another source.
        local: ScreenKey,
        pane: String,
        session: String,
        pane_size: (u16, u16),
        output: HashMap<String, Vec<u8>>,
        /// Every `Update::PtySize` the source published, in order.
        sizes: Vec<(String, presence::PtySize)>,
        snapshots: Vec<String>,
    }

    impl ShownWindow {
        async fn open(
            client: Client,
            screen_id: &str,
            presence: presence::WindowPresence,
            pane_size: (u16, u16),
        ) -> Self {
            let mut window = WindowWorkspace::new(uuid::Uuid::new_v4());
            let local = window
                .ui_test_screen_order_fixture(&[(screen_id, "Local")], None)
                .unwrap()
                .remove(0);
            let id = window
                .admit_remote(window.lifecycle_token(), "size.test")
                .unwrap();
            window.test_bind_remote_client(id, &client);
            let token = window.source(id).unwrap().source_token();
            window.confirm_ready(token).unwrap();
            let target = window.host(id).unwrap().action_target().clone();
            let cell = presence::WindowPresenceCell::default();
            cell.set(presence);
            let source = SourceRuntime::new(client, token).with_window_presence(cell.clone());
            let screen = window.source(id).unwrap().screen_key(screen_id);
            let mut shown = Self {
                source,
                window,
                presence: cell,
                id,
                token,
                screen,
                local,
                pane: String::new(),
                session: String::new(),
                pane_size,
                output: HashMap::new(),
                sizes: Vec::new(),
                snapshots: Vec::new(),
            };
            shown
                .pump("the host catalog", |this| {
                    this.window
                        .source(id)
                        .unwrap()
                        .live_catalog()
                        .is_some_and(|catalog| !catalog.is_empty())
                })
                .await;
            shown.window.host_mut(&target).unwrap().catalog = crate::workspace::CatalogState::Ready;
            let key = shown.screen.clone();
            shown.window.open_existing(token, &key).unwrap();
            if shown.window.shown_key().as_ref() != Some(&key) {
                let owner = shown.window.lifecycle_token();
                shown.window.select(owner, &key).unwrap();
            }
            shown
                .pump("the pane", |this| {
                    let model = this.window.source(id).unwrap();
                    model.routes().len() == 1
                        && this.source.attached.contains(&model.routes()[0].session_id)
                })
                .await;
            let route = shown.window.source(id).unwrap().routes()[0].clone();
            shown.pane = route.pane_id;
            shown.session = route.session_id;
            shown.report();
            shown
        }

        /// What the window sends once it measured its pane.
        fn report(&mut self) {
            let pane = self.pane.clone();
            let screen = self.screen.clone();
            let (cols, rows) = self.pane_size;
            report_layout(
                &mut self.source,
                &mut self.window,
                self.id,
                &screen,
                &[(&pane, cols, rows)],
            );
        }

        /// Run the source as the worker does until `done`, reporting the pane
        /// again after each route refresh, as the window measures it then.
        async fn pump(&mut self, what: &str, mut done: impl FnMut(&Self) -> bool) {
            let mut reported = self.window.source(self.id).unwrap().route_generation();
            tokio::time::timeout(std::time::Duration::from_secs(15), async {
                loop {
                    self.source.reconcile(&mut self.window).unwrap();
                    if done(self) && !self.source.observation_pending(&self.window) {
                        break;
                    }
                    let event = self.source.client.next_event().await.unwrap().unwrap();
                    if let Some(part) = event.terminal_output() {
                        if part.snapshot == Some(crate::connection::SnapshotPart::Ready) {
                            self.snapshots.push(part.session_id.to_owned());
                        }
                    }
                    if let Some(chunk) = event.output() {
                        self.output
                            .entry(chunk.session_id.to_owned())
                            .or_default()
                            .extend_from_slice(chunk.bytes);
                    }
                    let effects = self
                        .source
                        .event(&mut self.window, Box::new(event))
                        .unwrap();
                    for update in effects.updates {
                        if let Update::PtySize {
                            source,
                            session,
                            size,
                        } = update
                        {
                            assert_eq!(source, self.token);
                            self.sizes.push((session, size));
                        }
                    }
                    let generation = self.window.source(self.id).unwrap().route_generation();
                    if !self.pane.is_empty()
                        && generation != reported
                        && !self.source.observation_pending(&self.window)
                    {
                        self.source.reconcile(&mut self.window).unwrap();
                        self.report();
                        reported = generation;
                    }
                }
            })
            .await
            .unwrap_or_else(|_| panic!("timed out waiting for {what}"));
        }

        /// The PTY size (columns, rows) the session's shell reports now.
        async fn stty(&mut self, marker: &str) -> (u16, u16) {
            let (pane, session) = (self.pane.clone(), self.session.clone());
            self.stty_in(&pane, &session, marker).await
        }

        /// [`Self::stty`] once the size has settled at `expected`. A size the
        /// server decides reaches the PTY some time after the command that
        /// led to it, so a shell asked at once may still report the size
        /// before; the answer of the last try is returned.
        async fn stty_settled(&mut self, marker: &str, expected: (u16, u16)) -> (u16, u16) {
            let mut size = self.stty(marker).await;
            for attempt in 0..40 {
                if size == expected {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                size = self.stty(&format!("{marker}{attempt}")).await;
            }
            size
        }

        /// [`Self::stty`] for the session of `pane`, shown or not.
        async fn stty_in(&mut self, pane: &str, session: &str, marker: &str) -> (u16, u16) {
            // A redraw after an attach gives the PTY one row more for a
            // moment; the size asked for is the one it settles at.
            redraw_settled().await;
            let command = format!("printf '{marker}_%s_\\n' \"$(stty size)\"\n");
            let route = TerminalToken::new(self.token, pane, session);
            self.source
                .command(
                    &mut self.window,
                    Command::new(
                        self.token,
                        CommandKind::Input {
                            route,
                            bytes: command.into_bytes(),
                        },
                    ),
                )
                .unwrap();
            let found = |this: &Self| stty_answer(this.output.get(session), marker);
            self.pump("the shell's size", |this| found(this).is_some())
                .await;
            let size = found(self).unwrap();
            self.output.remove(session);
            size
        }
    }

    /// Wait until a redraw the server may hold a PTY for has passed.
    async fn redraw_settled() {
        tokio::time::sleep(
            splitty_core::protocol::sizing::NUDGE + std::time::Duration::from_millis(100),
        )
        .await;
    }

    /// `<marker>_<rows> <cols>_` in a shell's output, not its echoed command.
    fn stty_answer(output: Option<&Vec<u8>>, marker: &str) -> Option<(u16, u16)> {
        let text = String::from_utf8_lossy(output?);
        let prefix = format!("{marker}_");
        text.match_indices(&prefix).find_map(|(at, _)| {
            let rest = &text[at + prefix.len()..];
            let (size, _) = rest.split_once('_')?;
            let (rows, cols) = size.trim().split_once(' ')?;
            Some((cols.parse().ok()?, rows.parse().ok()?))
        })
    }

    /// Another client that shows `session` at `cols`×`rows` and is in use.
    async fn client_in_use(
        service: &crate::EmbeddedService,
        session: &str,
        cols: u16,
        rows: u16,
    ) -> Client {
        let mut viewer = service.connect().await.unwrap();
        viewer.attach(session).unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(15), async {
            loop {
                let event = viewer.next_event().await.unwrap().unwrap();
                let Some(json) = event.json() else { continue };
                match json["type"].as_str() {
                    Some("attached") => {
                        viewer.activity(false).unwrap();
                        viewer.resize(session, cols, rows, false).unwrap();
                    }
                    Some("size") if json["cols"] == cols && json["rows"] == rows => break,
                    _ => {}
                }
            }
        })
        .await
        .expect("the other client's size");
        viewer
    }

    fn in_use() -> presence::WindowPresence {
        presence::WindowPresence {
            visible: true,
            focused: true,
        }
    }

    /// What window `in_window` sends once it measured the pane it shows.
    fn report_in(
        shown: &mut ShownWindow,
        in_window: WindowId,
        screen: &ScreenKey,
        pane: &str,
        (cols, rows): (u16, u16),
    ) {
        let back = shown.window.window();
        assert!(shown.window.enter(in_window));
        let model = shown.window.source(shown.id).unwrap();
        let (token, generation) = (model.source_token(), model.route_generation());
        let route = TerminalToken::new(token, pane, model.session_for(pane).unwrap());
        for kind in [
            CommandKind::Visible {
                screen: Some(screen.clone()),
                route_generation: generation,
                panes: vec![pane.to_owned()],
            },
            CommandKind::ResizePane {
                route,
                screen: screen.clone(),
                route_generation: generation,
                cols,
                rows,
            },
        ] {
            shown
                .source
                .command(
                    &mut shown.window,
                    Command::new(token, kind).in_window(in_window),
                )
                .unwrap();
            shown.source.reconcile(&mut shown.window).unwrap();
        }
        shown.window.enter(back);
    }

    #[tokio::test]
    async fn each_windows_panes_are_reported_and_a_hidden_window_beside_a_visible_one_gives_its_sizes_back(
    ) {
        if !splitty_core::pty::testing::pty_available() {
            return;
        }
        const SECOND: WindowId = WindowId::new(1);
        let (runtime, path) = crate::appearance::local::tests::fixture();
        let service = crate::EmbeddedService::from_runtime(runtime);
        let client = service.connect().await.unwrap();
        let work = client.create_screen("Screen 1").unwrap();
        let logs = client.create_screen("Screen 2").unwrap();
        // The first window shows one Screen of the connection in use.
        let mut shown = ShownWindow::open(client, &work.screen_id, in_use(), (50, 15)).await;
        shown.source.acted();
        let session = shown.session.clone();
        let other = client_in_use(&service, &session, 60, 20).await;
        assert_eq!(shown.stty("FIRST").await, (50, 15));

        // A second window of the same client shows another Screen of it.
        shown.window.open_window(SECOND).unwrap();
        let second_presence = presence::WindowPresenceCell::default();
        second_presence.set(in_use());
        shown.source.window_presence.insert(SECOND, second_presence);
        assert!(shown.window.enter(SECOND));
        let logs_key = shown
            .window
            .source(shown.id)
            .unwrap()
            .screen_key(&logs.screen_id);
        let token = shown.token;
        shown.window.open_existing(token, &logs_key).unwrap();
        assert!(shown.window.enter(WindowId::FIRST));
        let id = shown.id;
        shown
            .pump("the second window's pane", |this| {
                let model = this.window.source(id).unwrap();
                model.routes().len() == 2
                    && model
                        .routes()
                        .iter()
                        .all(|route| this.source.attached.contains(&route.session_id))
            })
            .await;
        let route = shown
            .window
            .source(id)
            .unwrap()
            .routes()
            .into_iter()
            .find(|route| route.session_id != session)
            .unwrap();
        report_in(&mut shown, SECOND, &logs_key, &route.pane_id, (70, 25));
        shown.report();
        assert_eq!(
            shown.source.reported.get(&route.session_id),
            Some(&(70, 25))
        );
        assert_eq!(shown.source.reported.get(&session), Some(&(50, 15)));
        assert_eq!(shown.window.windows_showing(id), [WindowId::FIRST, SECOND]);

        // The first window is hidden while the second stays visible: its
        // session gives its size back, and the second's keeps its own.
        shown.presence.set(presence::WindowPresence {
            visible: false,
            focused: false,
        });
        assert_eq!(shown.stty_settled("HIDDEN", (60, 20)).await, (60, 20));
        assert_eq!(shown.source.reported.get(&session), None);
        assert_eq!(
            shown.source.reported.get(&route.session_id),
            Some(&(70, 25))
        );

        // Visible again, it reports what it showed without measuring anew.
        shown.presence.set(in_use());
        assert_eq!(shown.stty_settled("BACK", (50, 15)).await, (50, 15));
        assert_eq!(shown.source.reported.get(&session), Some(&(50, 15)));

        // A window that shows another Screen hides only what it showed.
        shown.source.withdraw_visibility(SECOND);
        shown.source.reconcile(&mut shown.window).unwrap();
        assert_eq!(shown.source.reported.get(&route.session_id), None);
        assert_eq!(shown.source.reported.get(&session), Some(&(50, 15)));

        drop(other);
        shown.source.client.finish().await.unwrap();
        service.close().await.unwrap();
        let _ = std::fs::remove_dir_all(path);
    }

    /// The whole way of a document that a program shows on a host: the
    /// service's op, the host's Screens read together, and the window's place
    /// for it, beside a line that is being written and after it.
    #[tokio::test]
    async fn a_document_waits_for_the_line_that_is_written_and_then_covers_its_terminal() {
        if !splitty_core::pty::testing::pty_available() {
            return;
        }
        let (runtime, path) = crate::appearance::local::tests::fixture();
        let service = crate::EmbeddedService::from_runtime(runtime);
        let client = service.connect().await.unwrap();
        let screen = client.create_screen("Screen 1").unwrap().screen_id;
        let mut shown = ShownWindow::open(client, &screen, in_use(), (50, 30)).await;
        let program = service.connect().await.unwrap();
        let (id, terminal) = (shown.id, shown.pane.clone());
        let open = serde_json::json!({
            "type": "open_viewer", "paneId": terminal, "placement": "tab",
            "source": {"kind": "file", "path": "/plan.md"},
        });
        let open: splitty_core::mux::ScreenOp = serde_json::from_value(open).unwrap();
        let revision = |window: &WindowWorkspace| {
            let screen = window.source(id).unwrap().snapshot().unwrap();
            let mut documents = screen
                .panes
                .values()
                .filter_map(|pane| pane.viewer.as_ref());
            documents.next().map(|viewer| viewer.revision)
        };

        let model = shown.window.source(id).unwrap();
        shown.presence.writes(model.pane_key(&terminal));
        program.submit_screen_op(&screen, &open).unwrap();
        shown
            .pump("the document", |this| revision(&this.window) == Some(1))
            .await;
        let model = shown.window.source(id).unwrap();
        assert_eq!(model.displayed_panes(), [terminal.as_str()]);
        let document = model.snapshot().unwrap().panes.values();
        let document = document.filter(|pane| pane.viewer.is_some());
        let document: Vec<_> = document.map(|pane| pane.id.to_string()).collect();
        assert!(model.document_waits(&document[0]));

        shown.presence.wrote();
        program.submit_screen_op(&screen, &open).unwrap();
        shown
            .pump("the document again", |this| {
                revision(&this.window) == Some(2)
            })
            .await;
        let model = shown.window.source(id).unwrap();
        assert_eq!(model.displayed_panes(), document);
        assert_eq!(model.focused_pane(), Some(document[0].as_str()));
        assert!(!model.document_waits(&document[0]));

        // The review of the document is answered.
        for (accepted, displayed) in [(false, &document[0]), (true, &terminal)] {
            let connection = shown.token.connection_id();
            let answered = serde_json::json!({
                "type": "viewer.review_answered", "paneId": document[0],
                "waitId": "wait-1", "accepted": accepted,
            });
            let answered = Event::ui_test_json(connection, &answered).await.unwrap();
            let effects = shown.source.event(&mut shown.window, Box::new(answered));
            let effects = effects.unwrap();
            assert_eq!(effects.changed, accepted);
            let model = shown.window.source(id).unwrap();
            assert_eq!(model.displayed_panes(), [displayed.as_str()]);
            assert_eq!(model.focused_pane(), Some(displayed.as_str()));
        }
        shown
            .pump("the terminal in front at the service", |this| {
                let screen = this.window.source(id).unwrap().snapshot().unwrap();
                let slot = screen.root.find_slot(&terminal.as_str().into()).unwrap();
                matches!(slot, mux::LayoutNode::Slot { active_pane_id: Some(active), .. }
                    if active.as_str() == terminal)
            })
            .await;

        drop(program);
        // The same where the service cannot be told of it.
        let connection = shown.token.connection_id();
        let answered = serde_json::json!({
            "type": "viewer.review_answered", "paneId": document[0],
            "waitId": "wait-2", "accepted": true,
        });
        let answered = Event::ui_test_json(connection, &answered).await.unwrap();
        let mut model = shown.window.source_mut(id).unwrap();
        model.select_tab(&document[0]);
        drop(model);
        let other = service.connect().await.unwrap();
        let client = std::mem::replace(&mut shown.source.client, other);
        let effects = shown.source.event(&mut shown.window, Box::new(answered));
        assert!(effects.unwrap().changed);
        let model = shown.window.source(id).unwrap();
        assert_eq!(model.displayed_panes(), [terminal.as_str()]);
        client.finish().await.unwrap();
        shown.source.client.finish().await.unwrap();
        service.close().await.unwrap();
        let _ = std::fs::remove_dir_all(path);
    }

    #[tokio::test]
    async fn folder_tabs_and_terminal_stay_in_the_same_group_and_service() {
        if !splitty_core::pty::testing::pty_available() {
            return;
        }
        let (runtime, path) = crate::appearance::local::tests::fixture();
        let directory = path.join("folder with spaces");
        std::fs::create_dir_all(&directory).unwrap();
        let service = crate::EmbeddedService::from_runtime(runtime);
        let client = service.connect().await.unwrap();
        let screen = client.create_screen("Work").unwrap().screen_id;
        let mut shown = ShownWindow::open(client, &screen, in_use(), (50, 30)).await;
        let (id, token, initial) = (shown.id, shown.token, shown.pane.clone());
        let send = |shown: &mut ShownWindow, kind| {
            let effects = shown
                .source
                .command(&mut shown.window, Command::new(token, kind))
                .unwrap();
            for update in effects.updates {
                if let Update::Status(error) = update {
                    panic!("{error}");
                }
            }
        };
        let mut anchor = initial.clone();
        for count in 1..=2 {
            send(
                &mut shown,
                CommandKind::OpenFile {
                    tab: FileTab::Beside,
                    screen: screen.clone(),
                    pane: anchor.clone(),
                    path: path.to_str().unwrap().into(),
                },
            );
            shown
                .pump("an explicit folder tab", |w| {
                    let snapshot = w.window.source(id).unwrap().snapshot().unwrap();
                    snapshot
                        .panes
                        .values()
                        .filter(|pane| pane.viewer.is_some())
                        .count()
                        == count
                })
                .await;
            let model = shown.window.source(id).unwrap();
            assert!(model.folders_supported());
            let next = model
                .snapshot()
                .unwrap()
                .panes
                .values()
                .find(|pane| pane.viewer.is_some() && pane.id.as_str() != anchor)
                .unwrap()
                .id
                .to_string();
            assert_eq!(model.slot_for(&initial), model.slot_for(&next));
            anchor = next;
        }
        // viewer-panes, Opening A Viewer (A new tab behind the others).
        let order = |w: &ShownWindow| {
            let model = w.window.source(id).unwrap();
            let screen = model.snapshot().unwrap();
            let slot = screen.root.find_slot(&initial.as_str().into()).unwrap();
            slot.collect_pane_ids()
        };
        let before = order(&shown);
        send(
            &mut shown,
            CommandKind::OpenFile {
                tab: FileTab::Last,
                screen: screen.clone(),
                pane: initial.clone(),
                path: path.to_str().unwrap().into(),
            },
        );
        shown
            .pump("a folder tab behind the others", |w| {
                order(w).len() == before.len() + 1
            })
            .await;
        assert_eq!(order(&shown)[..before.len()], before);
        // A refresh uses the original preview path and the version that
        // actually arrived over the pane's connection.
        use crate::native_workspace::{FolderData, ViewerContent};
        async fn preview(
            shown: &mut ShownWindow,
            pane: &str,
            directory: &str,
            if_version: Option<String>,
        ) -> Result<FolderData, String> {
            let read = crate::document::FolderRead::new(crate::document::Browse {
                directory: directory.into(),
                name: Some("notes".into()),
            });
            let id = read.id;
            let kind = CommandKind::ReadViewer {
                pane: pane.into(),
                picture: 0,
                browse: Some(read),
                if_version,
                html_assets: None,
                media: None,
            };
            let mut effects = shown
                .source
                .command(&mut shown.window, Command::new(shown.token, kind))
                .unwrap();
            tokio::time::timeout(std::time::Duration::from_secs(10), async {
                loop {
                    for update in effects.updates.drain(..) {
                        if let Update::Viewer(update) = update {
                            if let ViewerContent::Folder { id: reply, result } = update.content {
                                assert_eq!(id, reply);
                                return result;
                            }
                        }
                    }
                    let event = shown.source.client.next_event().await.unwrap().unwrap();
                    effects = shown
                        .source
                        .event(&mut shown.window, Box::new(event))
                        .unwrap();
                }
            })
            .await
            .unwrap()
        }
        let notes = path.join("notes");
        let folder = path.to_str().unwrap();
        std::fs::write(&notes, b"one").unwrap();
        let Ok(FolderData::Preview(first)) = preview(&mut shown, &anchor, folder, None).await
        else {
            panic!("expected file contents")
        };
        let version = Some(first.version().to_owned());
        assert!(matches!(
            preview(&mut shown, &anchor, folder, version.clone()).await,
            Ok(FolderData::Unchanged)
        ));
        std::fs::write(&notes, b"second").unwrap();
        assert!(
            matches!(preview(&mut shown, &anchor, folder, version.clone()).await, Ok(FolderData::Preview(doc)) if doc.bytes() == b"second")
        );
        std::fs::remove_file(&notes).unwrap();
        assert!(
            matches!(preview(&mut shown, &anchor, folder, version).await, Err(code) if code == "not_found")
        );

        // What changed since the last commit is read beside the document: no
        // read of the pane ends another of a different kind.
        assert!(shown.window.source(id).unwrap().changes_supported());
        use crate::document::{changes, Browse, ChangesRead, FolderRead};
        use crate::native_workspace::ChangesData;
        let repository = path.join("repository");
        std::fs::create_dir(&repository).unwrap();
        std::fs::write(repository.join("tracked"), b"one\n").unwrap();
        let git = |args: &[&str]| {
            let mut git = std::process::Command::new("git");
            git.env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .current_dir(&repository)
                .args(["-c", "user.name=test"])
                .args(["-c", "user.email=test@example.invalid"]);
            assert!(git.args(args).status().unwrap().success());
        };
        git(&["init", "-q", "-b", "main"]);
        git(&["add", "."]);
        git(&["commit", "-qm", "base"]);
        std::fs::write(repository.join("tracked"), b"two\n").unwrap();
        let target = |name: Option<&str>| Browse {
            directory: repository.to_str().unwrap().into(),
            name: name.map(str::to_owned),
        };
        let changes_of = |name, if_version| CommandKind::ReadChanges {
            pane: anchor.clone(),
            read: ChangesRead::new(Some(target(name)), None),
            if_version,
        };
        send(&mut shown, changes_of(None, None));
        send(&mut shown, changes_of(Some("tracked"), None));
        send(
            &mut shown,
            CommandKind::ReadViewer {
                pane: anchor.clone(),
                picture: 0,
                if_version: None,
                html_assets: None,
                media: None,
                browse: Some(FolderRead::new(target(Some("tracked")))),
            },
        );
        async fn answers(shown: &mut ShownWindow, count: usize) -> Vec<ViewerContent> {
            let mut found = Vec::new();
            tokio::time::timeout(std::time::Duration::from_secs(10), async {
                while found.len() < count {
                    let event = shown.source.client.next_event().await.unwrap().unwrap();
                    let effects = shown
                        .source
                        .event(&mut shown.window, Box::new(event))
                        .unwrap();
                    found.extend(
                        effects
                            .updates
                            .into_iter()
                            .filter_map(|update| match update {
                                Update::Viewer(update) => Some(update.content),
                                _ => None,
                            }),
                    );
                }
            })
            .await
            .unwrap();
            found
        }
        let (mut listed, mut known, mut read) = (false, None, false);
        for content in answers(&mut shown, 3).await {
            match content {
                ViewerContent::Changes { result, .. } => match result.unwrap() {
                    ChangesData::Folder(list) => {
                        assert_eq!(list.entries.len(), 1);
                        assert_eq!(list.entries[0].path, "tracked");
                        listed = true;
                    }
                    ChangesData::File { version, change } => {
                        assert_eq!(change.status, changes::Status::Modified);
                        assert!(change.patch.unwrap().contains("-one\n+two\n"));
                        known = Some(version);
                    }
                    ChangesData::Unchanged => panic!("nothing was known"),
                },
                ViewerContent::Folder { result, .. } => {
                    read = matches!(result, Ok(FolderData::Preview(doc)) if doc.bytes() == b"two\n")
                }
                other => panic!("{other:?}"),
            }
        }
        assert!(listed && known.is_some() && read);
        send(&mut shown, changes_of(Some("tracked"), known));
        assert!(matches!(
            answers(&mut shown, 1).await.as_slice(),
            [ViewerContent::Changes {
                result: Ok(ChangesData::Unchanged),
                ..
            }]
        ));

        // They can begin where the branch did, which the local service has to
        // know as well.
        git(&["checkout", "-q", "-b", "fix"]);
        git(&["commit", "-qam", "edit"]);
        let local = shown.window.local_source().source_token().source_id();
        shown
            .window
            .ui_test_capabilities(local, &["branch-changes-v1"]);
        let mut since = ChangesRead::new(Some(target(None)), None);
        since.since = Some(changes::Fork::default());
        for (read, committed) in [(ChangesRead::new(Some(target(None)), None), 0), (since, 1)] {
            let is_since = read.since.is_some();
            let question = CommandKind::ReadChanges {
                pane: anchor.clone(),
                read,
                if_version: None,
            };
            send(&mut shown, question);
            let answer = answers(&mut shown, 1).await.remove(0);
            let ViewerContent::Changes {
                result: Ok(ChangesData::Folder(list)),
                ..
            } = answer
            else {
                panic!("{answer:?}")
            };
            assert_eq!(list.entries.len(), committed);
            assert_eq!(list.standing.branch.as_deref(), Some("fix"));
            let begun = list.standing.since.as_ref();
            assert_eq!(begun.is_some_and(|it| it.name == "main"), is_since);
        }

        // Engine replies and a new listing can arrive in either order.
        assert!(shown.window.source(id).unwrap().ranges_supported());
        std::fs::write(path.join("clip.mp4"), b"recording").unwrap();
        let target = crate::document::Browse {
            directory: folder.into(),
            name: Some("clip.mp4".into()),
        };
        let request = |target, media| CommandKind::ReadViewer {
            pane: anchor.clone(),
            picture: 0,
            if_version: None,
            html_assets: None,
            media,
            browse: Some(crate::document::FolderRead::new(target)),
        };
        let mut pending = Vec::new();
        for download in [true, false] {
            let (reply, rx) = tokio::sync::mpsc::channel(1);
            pending.push(rx);
            send(
                &mut shown,
                request(
                    target.clone(),
                    Some(Box::new(crate::document::MediaPosition {
                        range_bytes: Some(3),
                        download,
                        reply: Some(reply),
                        ..Default::default()
                    })),
                ),
            );
        }
        send(
            &mut shown,
            request(
                crate::document::Browse {
                    directory: folder.into(),
                    name: None,
                },
                None,
            ),
        );
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            let mut listed = false;
            while !listed || pending.iter().any(|rx| rx.is_empty()) {
                let event = shown.source.client.next_event().await.unwrap().unwrap();
                let effects = shown
                    .source
                    .event(&mut shown.window, Box::new(event))
                    .unwrap();
                listed |= effects.updates.iter().any(|u| {
                    matches!(
                        u,
                        Update::Viewer(viewers::ViewerUpdate {
                            content: ViewerContent::Folder {
                                result: Ok(FolderData::Listing(_)),
                                ..
                            },
                            ..
                        })
                    )
                });
            }
        })
        .await
        .unwrap();
        for mut rx in pending {
            let (size, chunk) = rx.try_recv().unwrap().unwrap();
            assert_eq!(size, 9);
            assert_eq!(chunk.bytes(), b"rec");
        }
        let kind = CommandKind::TabInFolder {
            screen: shown.screen.clone(),
            pane: anchor,
            directory: directory.to_str().unwrap().into(),
        };
        send(&mut shown, kind);
        shown
            .pump("the terminal in the folder", |w| {
                let routes = w.window.source(id).unwrap().routes();
                routes.len() == 2
                    && routes
                        .iter()
                        .all(|route| w.source.attached.contains(&route.session_id))
            })
            .await;
        let model = shown.window.source(id).unwrap();
        let tab = model
            .routes()
            .into_iter()
            .find(|r| r.pane_id != initial)
            .unwrap();
        assert_eq!(model.slot_for(&initial), model.slot_for(&tab.pane_id));
        let route = TerminalToken::new(token, &tab.pane_id, &tab.session_id);
        send(
            &mut shown,
            CommandKind::Input {
                route,
                bytes: b"printf 'HERE=%s\\n' \"$PWD\"\n".to_vec(),
            },
        );
        let expected = format!("HERE={}", directory.canonicalize().unwrap().display());
        shown
            .pump("the requested working directory", |w| {
                w.output
                    .get(&tab.session_id)
                    .is_some_and(|bytes| String::from_utf8_lossy(bytes).contains(&expected))
            })
            .await;

        // workspace-model, Split Session Inheritance: a chosen folder counts,
        // not the one of the shell beside it.
        let before = shown.window.source(id).unwrap().routes();
        let before: Vec<_> = before.into_iter().map(|r| r.pane_id).collect();
        let kind = CommandKind::SplitInFolder {
            screen: shown.screen.clone(),
            pane: initial.clone(),
            axis: Axis::Horizontal,
            directory: directory.to_str().unwrap().into(),
        };
        send(&mut shown, kind);
        shown
            .pump("the terminal beside it", |w| {
                let routes = w.window.source(id).unwrap().routes();
                routes.len() == 3
                    && routes
                        .iter()
                        .all(|route| w.source.attached.contains(&route.session_id))
            })
            .await;
        let model = shown.window.source(id).unwrap();
        let mut routes = model.routes().into_iter();
        let split = routes.find(|r| !before.contains(&r.pane_id)).unwrap();
        assert_ne!(model.slot_for(&initial), model.slot_for(&split.pane_id));
        let route = TerminalToken::new(token, &split.pane_id, &split.session_id);
        send(
            &mut shown,
            CommandKind::Input {
                route,
                bytes: b"printf 'HERE=%s\\n' \"$PWD\"\n".to_vec(),
            },
        );
        shown
            .pump("the chosen folder beside it", |w| {
                w.output
                    .get(&split.session_id)
                    .is_some_and(|bytes| String::from_utf8_lossy(bytes).contains(&expected))
            })
            .await;
        shown.source.client.finish().await.unwrap();
        service.close().await.unwrap();
        let _ = std::fs::remove_dir_all(path);
    }

    /// agent-session-view, Links in messages: a file opens in front of the
    /// terminal of the agent that named it.
    #[tokio::test]
    async fn a_window_opens_a_file_that_a_chat_names() {
        if !splitty_core::pty::testing::pty_available() {
            return;
        }
        let (runtime, path) = crate::appearance::local::tests::fixture();
        let service = crate::EmbeddedService::from_runtime(runtime);
        let client = service.connect().await.unwrap();
        let screen = client.create_screen("Screen 1").unwrap().screen_id;
        let mut shown = ShownWindow::open(client, &screen, in_use(), (50, 30)).await;
        let (id, token, terminal) = (shown.id, shown.token, shown.pane.clone());
        let open = |shown: &mut ShownWindow, pane: &str| {
            let kind = CommandKind::OpenFile {
                tab: FileTab::Shown,
                screen: screen.clone(),
                pane: pane.into(),
                path: "/w/docs/plan.md".into(),
            };
            let effects = shown
                .source
                .command(&mut shown.window, Command::new(token, kind));
            let updates = effects.unwrap().updates;
            updates.into_iter().find_map(|update| match update {
                Update::Status(why) => Some(why),
                _ => None,
            })
        };
        let refused = open(&mut shown, "another").expect("a reason");
        assert!(refused.contains("no longer"), "{refused}");
        assert_eq!(open(&mut shown, &terminal), None);
        let files = |shown: &ShownWindow| -> Vec<String> {
            let model = shown.window.source(id).unwrap();
            let panes = model.snapshot().unwrap().panes.values();
            let viewers = panes.filter_map(|pane| pane.viewer.as_ref());
            let paths = viewers.filter_map(|viewer| match &viewer.source {
                splitty_core::mux::ViewerSource::File { path, .. } => Some(path.clone()),
                _ => None,
            });
            paths.collect()
        };
        shown
            .pump("the file", |shown| !files(shown).is_empty())
            .await;
        assert_eq!(files(&shown), ["/w/docs/plan.md"]);
        let diff = |shown: &mut ShownWindow| {
            shown
                .source
                .command(
                    &mut shown.window,
                    Command::new(
                        token,
                        CommandKind::OpenDiff {
                            screen: screen.clone(),
                            pane: terminal.clone(),
                            directory: "/w".into(),
                            base: None,
                        },
                    ),
                )
                .unwrap()
                .updates
        };
        let offered = shown.source.capabilities.clone();
        shown
            .source
            .capabilities
            .retain(|name| name != capability::VIEWER_DIFFS);
        assert!(diff(&mut shown)
            .iter()
            .any(|u| matches!(u, Update::ServerOutdated(_))));
        shown.source.capabilities = offered;
        for revision in 1..=2 {
            diff(&mut shown);
            shown
                .pump("reused comparison", |v| {
                    let snapshot = v.window.source(id).unwrap().snapshot().unwrap();
                    let mut records = snapshot
                        .panes
                        .values()
                        .filter_map(|p| p.viewer.as_ref())
                        .filter(|v| v.source.is_diff());
                    records.next().is_some_and(|r| r.revision == revision)
                        && records.next().is_none()
                })
                .await;
        }
        // The service in between did not know comparisons of a branch. Once it
        // does, they are what is opened.
        let compared = |shown: &ShownWindow| -> Vec<(String, mux::diff::Comparison)> {
            let model = shown.window.source(id).unwrap();
            let panes = model.snapshot().unwrap().panes.values();
            let compared = panes.filter_map(|pane| {
                let comparison = pane.viewer.as_ref()?.source.comparison()?;
                Some((pane.id.to_string(), comparison.clone()))
            });
            compared.collect()
        };
        assert!(!compared(&shown)[0].1.branch);
        let local = shown.window.local_source().source_token().source_id();
        let known = vec![capability::BRANCH_CHANGES.to_owned()];
        let mut model = shown.window.source_mut(local).unwrap();
        model.set_capabilities(known);
        drop(model);
        diff(&mut shown);
        let of_branch = |shown: &ShownWindow| {
            let compared = compared(shown).into_iter();
            compared.filter(|(_, it)| it.branch).collect::<Vec<_>>()
        };
        shown
            .pump("the branch", |shown| !of_branch(shown).is_empty())
            .await;
        let (pane, whole) = of_branch(&shown).remove(0);
        assert_eq!(whole.base, None);
        let kind = CommandKind::SetComparison {
            screen: screen.clone(),
            pane: pane.clone(),
            base: Some("develop".into()),
        };
        let effects = shown
            .source
            .command(&mut shown.window, Command::new(token, kind));
        assert!(effects.unwrap().updates.is_empty());
        shown
            .pump("another start", |shown| {
                of_branch(shown)[0].1.base.as_deref() == Some("develop")
            })
            .await;
        assert_eq!(of_branch(&shown)[0].0, pane);
        assert_eq!(compared(&shown).len(), 2);
        shown.source.client.finish().await.unwrap();
        service.close().await.unwrap();
        let _ = std::fs::remove_dir_all(path);
    }

    /// mux-protocol, Questions About A Checkout: a service that has much to send
    /// can lose an answer, and nothing else has to come then.
    #[tokio::test]
    async fn answers_that_are_lost_hold_up_no_other_question() {
        let (runtime, path) = crate::appearance::local::tests::fixture();
        let service = crate::EmbeddedService::from_runtime(runtime);
        let client = service.connect().await.unwrap();
        let mut window = WindowWorkspace::new(uuid::Uuid::new_v4());
        let owner = window.lifecycle_token();
        let id = window.admit_remote(owner, "ask.test").unwrap();
        window.test_bind_remote_client(id, &client);
        let token = window.source(id).unwrap().source_token();
        window.confirm_ready(token).unwrap();
        let mut source = SourceRuntime::new(client, token);
        let (reply, mut answers) = mpsc::channel(3);
        for _ in 0..3 {
            let question = CheckoutQuestion::Summary {
                directory: path.to_str().unwrap().into(),
                base: None,
                reply: reply.clone(),
            };
            source.checkouts.ask(&source.client, question);
        }
        source.checkouts.lose_answers();
        let mut lost = 0;
        let third = async {
            // The service is done with the first two, which count for nothing.
            while lost < 2 {
                let event = source.client.next_event().await.unwrap().unwrap();
                let failed = event.json().is_some_and(|it| it["type"] == "git.failed");
                lost += usize::from(failed);
                source.event(&mut window, Box::new(event)).unwrap();
            }
            loop {
                source.reconcile(&mut window).unwrap();
                if let Ok(answer) = answers.try_recv() {
                    return answer;
                }
                let event = source.client.next_event().await.unwrap().unwrap();
                source.event(&mut window, Box::new(event)).unwrap();
            }
        };
        let limit = std::time::Duration::from_secs(15);
        let answer = tokio::time::timeout(limit, third).await.expect("an answer");
        assert_eq!(answer.unwrap_err(), "not_found");
        source.client.finish().await.unwrap();
        service.close().await.unwrap();
        let _ = std::fs::remove_dir_all(path);
    }

    /// page-panes, Opening A Page: from a pane of the shown Screen, where the
    /// service knows pages.
    #[tokio::test]
    async fn a_window_opens_a_page_beside_a_pane_that_it_shows() {
        if !splitty_core::pty::testing::pty_available() {
            return;
        }
        let (runtime, path) = crate::appearance::local::tests::fixture();
        let service = crate::EmbeddedService::from_runtime(runtime);
        let client = service.connect().await.unwrap();
        let screen = client.create_screen("Screen 1").unwrap().screen_id;
        let mut shown = ShownWindow::open(client, &screen, in_use(), (50, 30)).await;
        let (id, token, terminal) = (shown.id, shown.token, shown.pane.clone());
        let open = |shown: &mut ShownWindow, screen: &str, pane: &str| {
            let kind = CommandKind::OpenPage {
                screen: screen.into(),
                pane: pane.into(),
                address: crate::external_links::WebUrl::parse("http://localhost:5173/admin")
                    .unwrap(),
            };
            let effects = shown
                .source
                .command(&mut shown.window, Command::new(token, kind));
            let updates = effects.unwrap().updates;
            updates.into_iter().find_map(|update| match update {
                Update::Status(why) => Some(why),
                _ => None,
            })
        };
        for (screen, pane) in [("another", terminal.as_str()), (&screen, "another")] {
            let refused = open(&mut shown, screen, pane).expect("a reason");
            assert!(refused.contains("no longer"), "{refused}");
        }
        let model = shown.window.source_mut(id).unwrap();
        assert!(model.pages_supported());
        drop(model);
        let supports = |shown: &mut ShownWindow, value| {
            let mut model = shown.window.source_mut(id).unwrap();
            model.set_pages_supported(value);
        };
        supports(&mut shown, false);
        let refused = open(&mut shown, &screen, &terminal).expect("a reason");
        assert!(refused.contains("Update Splitty"), "{refused}");
        supports(&mut shown, true);
        assert_eq!(open(&mut shown, &screen, &terminal), None);
        let pages = |shown: &ShownWindow| -> Vec<String> {
            let model = shown.window.source(id).unwrap();
            let panes = model.snapshot().unwrap().panes.values();
            let sources = panes
                .filter_map(|pane| pane.viewer.as_ref())
                .map(|it| &it.source);
            let pages = sources.filter_map(|source| source.page_address());
            pages.map(str::to_owned).collect()
        };
        shown
            .pump("the page", |shown| !pages(shown).is_empty())
            .await;
        assert_eq!(pages(&shown), ["http://localhost:5173/admin"]);
        shown.source.client.finish().await.unwrap();
        service.close().await.unwrap();
        let _ = std::fs::remove_dir_all(path);
    }

    fn pty(cols: u16, rows: u16) -> presence::PtySize {
        presence::PtySize {
            cols,
            rows,
            policy: presence::SizePolicy::Active,
        }
    }

    #[tokio::test]
    async fn an_untouched_window_that_attaches_again_leaves_the_size_to_the_client_in_use() {
        if !splitty_core::pty::testing::pty_available() {
            return;
        }
        let (runtime, path) = crate::appearance::local::tests::fixture();
        let service = crate::EmbeddedService::from_runtime(runtime);
        let client = service.connect().await.unwrap();
        let initial = client.create_screen("Screen 1").unwrap();
        // The window's first connection, which then goes away.
        let first = ShownWindow::open(client, &initial.screen_id, in_use(), (50, 30)).await;
        let session = first.session.clone();
        let other = client_in_use(&service, &session, 60, 20).await;
        first.source.client.finish().await.unwrap();

        // Reconnected: visible and focused, but nobody acted in it since.
        let client = service.connect().await.unwrap();
        let mut window = ShownWindow::open(client, &initial.screen_id, in_use(), (50, 30)).await;
        assert_eq!(window.session, session);
        assert!(window.source.presence.supported());
        assert_eq!(window.stty("UNTOUCHED").await, (60, 20));
        assert_eq!(window.source.pty_sizes.get(&session), Some(&pty(60, 20)));
        assert_eq!(
            window.sizes.last(),
            Some(&(session.clone(), pty(60, 20))),
            "the size reaches the window"
        );

        // The user acts: both clients are in use, the smaller size decides.
        window.source.acted();
        assert_eq!(window.stty_settled("ACTED", (50, 20)).await, (50, 20));

        // Taking the size over makes the other client idle until it acts.
        let route = TerminalToken::new(window.token, &window.pane, &session);
        let token = window.token;
        window
            .source
            .command(
                &mut window.window,
                Command::new(token, CommandKind::TakeOverSize { route }),
            )
            .unwrap();
        assert_eq!(window.stty_settled("TAKEN", (50, 30)).await, (50, 30));
        assert_eq!(window.sizes.last(), Some(&(session.clone(), pty(50, 30))));

        drop(other);
        window.source.client.finish().await.unwrap();
        service.close().await.unwrap();
        let _ = std::fs::remove_dir_all(path);
    }

    #[tokio::test]
    async fn terminal_snapshot_is_not_requested_without_an_offer() {
        if !splitty_core::pty::testing::pty_available() {
            return;
        }
        let (runtime, path) = crate::appearance::local::tests::fixture();
        let service = crate::EmbeddedService::from_runtime(runtime);
        let client = service.connect().await.unwrap();
        let initial = client.create_screen("Screen 1").unwrap();
        let mut shown = ShownWindow::open(client, &initial.screen_id, in_use(), (50, 15)).await;
        shown
            .source
            .capabilities
            .retain(|name| name != capability::TERMINAL_STATE);
        shown.open_tab((50, 15)).await;
        let session = shown.session.clone();
        assert!(!shown.source.client.restored_terminal(&session));
        assert!(!shown.snapshots.contains(&session));
        shown.presence.set(presence::WindowPresence::default());
        assert_eq!(shown.stty_settled("LEGACY", (50, 15)).await, (50, 15));
        assert!(!shown.source.background_changes.contains_key(&session));
        shown.presence.set(in_use());
        assert_eq!(shown.stty("LIVE").await, (50, 15));
        assert!(!shown.snapshots.contains(&session));
        shown.source.client.finish().await.unwrap();
        service.close().await.unwrap();
        let _ = std::fs::remove_dir_all(path);
    }

    #[tokio::test]
    async fn terminal_snapshot_unavailable_leaves_live_output_and_legacy_replay() {
        if !splitty_core::pty::testing::pty_available() {
            return;
        }
        let (runtime, path) = crate::appearance::local::tests::fixture();
        let service = crate::EmbeddedService::from_runtime(runtime);
        let client = service.connect().await.unwrap();
        let initial = client.create_screen("Screen 1").unwrap();
        let mut shown = ShownWindow::open(client, &initial.screen_id, in_use(), (50, 15)).await;
        shown.stty_settled("FIRST", (50, 15)).await;
        let count = shown.snapshots.len();
        assert!(count > 0);
        shown.presence.set(presence::WindowPresence::default());
        // A sixel image makes a text checkpoint unsafe. Wait for output
        // behind it, then return and keep using the same live attachment.
        shown
            .source
            .client
            .input(&shown.session, "printf '\\033Pq~\\033\\\\'\n")
            .unwrap();
        shown.stty("GRAPHICS").await;
        assert!(shown.source.background_changes.contains_key(&shown.session));
        shown.presence.set(in_use());
        shown.source.reconcile(&mut shown.window).unwrap();
        assert!(!shown.source.background_changes.contains_key(&shown.session));
        assert_eq!(shown.stty("AFTER").await, (50, 15));
        assert_eq!(shown.snapshots.len(), count);
        shown.source.client.finish().await.unwrap();

        let client = service.connect().await.unwrap();
        let mut again = ShownWindow::open(client, &initial.screen_id, in_use(), (50, 15)).await;
        assert!(again.snapshots.is_empty());
        assert!(again.output[&again.session]
            .windows(4)
            .any(|s| s == b"\x1bPq~"));
        assert_eq!(again.stty_settled("REPLAY", (50, 15)).await, (50, 15));
        again.source.client.finish().await.unwrap();
        service.close().await.unwrap();
        let _ = std::fs::remove_dir_all(path);
    }

    #[tokio::test]
    async fn terminal_snapshot_on_return_after_background_output_with_no_resize() {
        if !splitty_core::pty::testing::pty_available() {
            return;
        }
        let (runtime, path) = crate::appearance::local::tests::fixture();
        let service = crate::EmbeddedService::from_runtime(runtime);
        let client = service.connect().await.unwrap();
        let initial = client.create_screen("Screen 1").unwrap();
        let mut shown = ShownWindow::open(client, &initial.screen_id, in_use(), (50, 15)).await;
        let session = shown.session.clone();
        assert!(shown.source.client.restored_terminal(&session));
        assert!(!shown.source.redraw_pending.contains(&session));
        assert_eq!(shown.stty_settled("FIRST", (50, 15)).await, (50, 15));
        let mut count = shown.snapshots.len();
        let sizes = shown.sizes.len();
        for (visible, marker) in [(true, "UNFOCUSED"), (false, "HIDDEN")] {
            shown.presence.set(presence::WindowPresence {
                visible,
                focused: false,
            });
            assert_eq!(shown.stty(marker).await, (50, 15));
            assert_eq!(shown.snapshots.len(), count, "no resync while away");
            shown.presence.set(in_use());
            count += 1;
            shown
                .pump("window resync", |this| this.snapshots.len() == count)
                .await;
        }
        let owner = shown.window.lifecycle_token();
        shown.window.select(owner, &shown.local).unwrap();
        shown.source.reconcile(&mut shown.window).unwrap();
        assert_eq!(shown.stty("OTHER_SCREEN").await, (50, 15));
        assert_eq!(shown.snapshots.len(), count);
        shown.window.select(owner, &shown.screen).unwrap();
        shown.report();
        count += 1;
        shown
            .pump("Screen resync", |this| this.snapshots.len() == count)
            .await;
        assert_eq!(shown.stty("LIVE").await, (50, 15));
        assert_eq!(shown.snapshots.len(), count);
        assert!(shown.snapshots.iter().all(|id| id == &session));
        assert_eq!(shown.sizes.len(), sizes, "no PTY size nudge");
        let (back, back_session) = shown.open_tab((50, 15)).await;
        shown.stty_in(&back, &back_session, "OTHER_TAB").await;
        let before = shown.snapshots.len();
        shown.select_tab(&back, &back_session).await;
        shown
            .pump("tab resync", |this| {
                this.snapshots[before..].contains(&back_session)
            })
            .await;
        shown.source.client.finish().await.unwrap();
        service.close().await.unwrap();
        let _ = std::fs::remove_dir_all(path);
    }

    /// A program prints faster than the window takes it, and the window is
    /// busy for a moment. The connection carries every other terminal too, so
    /// it has to outlast that.
    #[tokio::test]
    async fn a_flood_of_output_does_not_cost_the_connection() {
        if !splitty_core::pty::testing::pty_available() {
            return;
        }
        let (runtime, path) = crate::appearance::local::tests::fixture();
        let service = crate::EmbeddedService::from_runtime(runtime);
        let client = service.connect().await.unwrap();
        let initial = client.create_screen("Screen 1").unwrap();
        let mut shown = ShownWindow::open(client, &initial.screen_id, in_use(), (50, 15)).await;
        assert_eq!(shown.stty_settled("FIRST", (50, 15)).await, (50, 15));
        let session = shown.session.clone();
        let count = shown.snapshots.len();
        // How much a second brings depends on what else the machine does.
        for seconds in [1, 2, 4, 8] {
            shown
                .source
                .client
                .input(&session, "while :; do echo splitty; done\n")
                .unwrap();
            tokio::time::sleep(std::time::Duration::from_secs(seconds)).await;
            shown.source.client.input(&session, "\x03").unwrap();
            assert_eq!(shown.stty("AFTER").await, (50, 15));
            if shown.snapshots.len() > count {
                break;
            }
        }
        assert!(shown.snapshots.len() > count, "no state after the gap");
        shown.source.client.finish().await.unwrap();
        service.close().await.unwrap();
        let _ = std::fs::remove_dir_all(path);
    }

    #[tokio::test]
    async fn a_hidden_window_is_idle_and_the_other_clients_size_applies() {
        if !splitty_core::pty::testing::pty_available() {
            return;
        }
        let (runtime, path) = crate::appearance::local::tests::fixture();
        let service = crate::EmbeddedService::from_runtime(runtime);
        let client = service.connect().await.unwrap();
        let initial = client.create_screen("Screen 1").unwrap();
        let mut window = ShownWindow::open(client, &initial.screen_id, in_use(), (50, 15)).await;
        window.source.acted();
        let session = window.session.clone();
        let other = client_in_use(&service, &session, 60, 20).await;
        assert_eq!(window.stty("SHOWN").await, (50, 15));

        window.presence.set(presence::WindowPresence {
            visible: false,
            focused: false,
        });
        window.source.hidden();
        assert_eq!(window.stty_settled("HIDDEN", (60, 20)).await, (60, 20));
        assert_eq!(window.sizes.last(), Some(&(session.clone(), pty(60, 20))));

        drop(other);
        window.source.client.finish().await.unwrap();
        service.close().await.unwrap();
        let _ = std::fs::remove_dir_all(path);
    }

    impl ShownWindow {
        /// Open a second tab in the shown pane's slot and show it, measured at
        /// `size`. Returns the background tab's pane and session.
        async fn open_tab(&mut self, size: (u16, u16)) -> (String, String) {
            let (pane, session) = (self.pane.clone(), self.session.clone());
            let (token, screen, id) = (self.token, self.screen.clone(), self.id);
            self.source
                .command(
                    &mut self.window,
                    Command::new(
                        token,
                        CommandKind::Tab {
                            screen,
                            pane: pane.clone(),
                        },
                    ),
                )
                .unwrap();
            self.pump("the second tab", |this| {
                let routes = this.window.source(id).unwrap().routes();
                routes.len() == 2
                    && routes
                        .iter()
                        .all(|route| this.source.attached.contains(&route.session_id))
            })
            .await;
            let model = self.window.source(id).unwrap();
            let tab = model
                .routes()
                .into_iter()
                .find(|route| route.pane_id != pane)
                .unwrap();
            assert_eq!(model.slot_for(&tab.pane_id), model.slot_for(&pane));
            assert_eq!(model.displayed_panes(), std::slice::from_ref(&tab.pane_id));
            self.pane = tab.pane_id;
            self.session = tab.session_id;
            self.pane_size = size;
            self.report();
            (pane, session)
        }

        /// Switch the shown tab of its slot to `pane`, as the window does: the
        /// selection first, then the shown panes, then the tab's measured
        /// size, the service answering a shell in between.
        async fn select_tab(&mut self, pane: &str, session: &str) {
            let (token, screen, id) = (self.token, self.screen.clone(), self.id);
            let command = |kind| Command::new(token, kind);
            self.source
                .command(
                    &mut self.window,
                    command(CommandKind::Select {
                        screen: screen.clone(),
                        pane: pane.to_owned(),
                    }),
                )
                .unwrap();
            self.pane = pane.to_owned();
            self.session = session.to_owned();
            self.stty("SELECTED").await;
            let generation = self.window.source(id).unwrap().route_generation();
            self.source
                .command(
                    &mut self.window,
                    command(CommandKind::Visible {
                        screen: Some(screen.clone()),
                        route_generation: generation,
                        panes: vec![pane.to_owned()],
                    }),
                )
                .unwrap();
            self.stty("VISIBLE").await;
            let (cols, rows) = self.pane_size;
            self.source
                .command(
                    &mut self.window,
                    command(CommandKind::ResizePane {
                        route: TerminalToken::new(token, pane, session),
                        screen,
                        route_generation: generation,
                        cols,
                        rows,
                    }),
                )
                .unwrap();
            self.source.reconcile(&mut self.window).unwrap();
        }
    }

    #[tokio::test]
    async fn background_tabs_follow_the_shown_tab_of_their_group() {
        if !splitty_core::pty::testing::pty_available() {
            return;
        }
        let (runtime, path) = crate::appearance::local::tests::fixture();
        let service = crate::EmbeddedService::from_runtime(runtime);
        let client = service.connect().await.unwrap();
        let initial = client.create_screen("Screen 1").unwrap();
        let mut window = ShownWindow::open(client, &initial.screen_id, in_use(), (50, 30)).await;
        assert!(window.source.presence.supported());
        let (back, back_session) = window.open_tab((44, 22)).await;
        let (front, front_session) = (window.pane.clone(), window.session.clone());

        // The background tab takes the shown tab's size.
        assert_eq!(window.stty("FRONT").await, (44, 22));
        assert_eq!(window.stty_in(&back, &back_session, "BACK").await, (44, 22));

        // Another client in use shows both sessions larger; once this window
        // is in use too, the smaller size of each session decides, so a `hide`
        // of this window shows as the other client's size.
        let others = [
            client_in_use(&service, &front_session, 100, 40).await,
            client_in_use(&service, &back_session, 100, 40).await,
        ];
        window.source.acted();
        assert_eq!(window.stty("ACTED").await, (44, 22));
        assert_eq!(
            window.stty_in(&back, &back_session, "BACK_ACTED").await,
            (44, 22)
        );

        // A new size of the shown tab reaches the background tab.
        window.pane_size = (40, 20);
        window.report();
        assert_eq!(
            window.stty_in(&back, &back_session, "RESIZED").await,
            (40, 20)
        );

        // Switching tabs keeps both sessions at this window's size throughout.
        let switched = window.sizes.len();
        window.select_tab(&back, &back_session).await;
        assert_eq!(window.stty("SWITCHED").await, (40, 20));
        assert_eq!(
            window.stty_in(&front, &front_session, "NOW_BACK").await,
            (40, 20)
        );
        window.pane_size = (38, 19);
        window.report();
        assert_eq!(
            window.stty_in(&front, &front_session, "FOLLOWS").await,
            (38, 19)
        );
        let large = window.sizes[switched..]
            .iter()
            .find(|(_, size)| (size.cols, size.rows) == (100, 40));
        assert_eq!(large, None, "a tab switch withdrew a size report");

        // Maximizing another slot hides the whole group.
        let (token, screen, id) = (window.token, window.screen.clone(), window.id);
        window
            .source
            .command(
                &mut window.window,
                Command::new(
                    token,
                    CommandKind::Split {
                        screen: screen.clone(),
                        pane: back.clone(),
                        axis: Axis::Horizontal,
                    },
                ),
            )
            .unwrap();
        window
            .pump("the split", |this| {
                let routes = this.window.source(id).unwrap().routes();
                routes.len() == 3
                    && routes
                        .iter()
                        .all(|route| this.source.attached.contains(&route.session_id))
            })
            .await;
        let model = window.window.source(id).unwrap();
        let beside = model
            .routes()
            .into_iter()
            .find(|route| route.pane_id != front && route.pane_id != back)
            .unwrap()
            .pane_id;
        let beside_slot = model.slot_for(&beside).unwrap().to_owned();
        let connection = model.connection_id();
        report_layout(
            &mut window.source,
            &mut window.window,
            id,
            &screen,
            &[(&back, 38, 19), (&beside, 30, 19)],
        );
        window
            .source
            .command(
                &mut window.window,
                Command::new(
                    token,
                    CommandKind::SetMaximized {
                        screen: initial.screen_id.clone(),
                        connection,
                        target: Some(MaximizeTarget {
                            slot: beside_slot,
                            pane: beside.clone(),
                        }),
                    },
                ),
            )
            .unwrap();
        assert_eq!(
            window.window.source(id).unwrap().displayed_panes(),
            std::slice::from_ref(&beside)
        );
        assert_eq!(window.stty("MAXIMIZED").await, (100, 40));
        assert_eq!(
            window
                .stty_in(&front, &front_session, "MAXIMIZED_BACK")
                .await,
            (100, 40)
        );
        window
            .source
            .command(
                &mut window.window,
                Command::new(
                    token,
                    CommandKind::SetMaximized {
                        screen: initial.screen_id.clone(),
                        connection,
                        target: None,
                    },
                ),
            )
            .unwrap();
        report_layout(
            &mut window.source,
            &mut window.window,
            id,
            &screen,
            &[(&back, 38, 19), (&beside, 30, 19)],
        );
        assert_eq!(
            window.stty_in(&front, &front_session, "RESTORED").await,
            (38, 19)
        );

        // Showing a Screen of another source hides the whole group.
        let owner = window.window.lifecycle_token();
        let local = window.local.clone();
        window.window.select(owner, &local).unwrap();
        assert_eq!(window.stty("HIDDEN").await, (100, 40));
        assert_eq!(
            window.stty_in(&front, &front_session, "HIDDEN_BACK").await,
            (100, 40)
        );

        drop(others);
        window.source.client.finish().await.unwrap();
        service.close().await.unwrap();
        let _ = std::fs::remove_dir_all(path);
    }

    #[tokio::test]
    async fn background_tabs_keep_their_size_on_a_server_that_does_not_decide_sizes() {
        if !splitty_core::pty::testing::pty_available() {
            return;
        }
        let (runtime, path) = crate::appearance::local::tests::fixture();
        let service = crate::EmbeddedService::from_runtime(runtime);
        let client = service.connect().await.unwrap();
        let initial = client.create_screen("Screen 1").unwrap();
        let mut window = ShownWindow::open(client, &initial.screen_id, in_use(), (50, 30)).await;
        // As after the welcome of a server without `pty-size-v1`.
        window.source.presence.welcome(false, false);
        let (back, back_session) = window.open_tab((44, 22)).await;
        assert_eq!(window.stty("FRONT").await, (44, 22));
        assert_eq!(window.stty_in(&back, &back_session, "BACK").await, (50, 30));
        window.source.client.finish().await.unwrap();
        service.close().await.unwrap();
        let _ = std::fs::remove_dir_all(path);
    }

    #[tokio::test]
    async fn size_events_of_unknown_sessions_or_out_of_range_are_not_published() {
        let (runtime, path) = crate::appearance::local::tests::fixture();
        let service = crate::EmbeddedService::from_runtime(runtime);
        let client = service.connect().await.unwrap();
        let mut window = WindowWorkspace::new(client.connection_id());
        let token = window.lifecycle_token();
        let mut source = SourceRuntime::new(client, token);
        source.presence.welcome(true, false);
        source.owned_sessions.insert("known".into());
        let connection = source.client.connection_id();
        let mut published = Vec::new();
        for (session, cols, rows, policy) in [
            ("known", 100, 30, "latest"),
            ("known", 100, 30, "latest"),
            ("unknown", 90, 20, "latest"),
            ("known", 5000, 30, "latest"),
            ("known", 80, 24, "largest"),
            ("known", 80, 24, "smallest"),
        ] {
            let event = Event::ui_test_json(
                connection,
                &serde_json::json!({"type":"size","sessionId":session,"cols":cols,"rows":rows,"policy":policy}),
            )
            .await
            .unwrap();
            let effects = source.event(&mut window, Box::new(event)).unwrap();
            published.extend(
                effects
                    .updates
                    .into_iter()
                    .filter_map(|update| match update {
                        Update::PtySize { session, size, .. } => Some((session, size)),
                        _ => None,
                    }),
            );
        }
        let size = |cols, rows, policy| presence::PtySize { cols, rows, policy };
        assert_eq!(
            published,
            [
                (
                    "known".to_owned(),
                    size(100, 30, presence::SizePolicy::Latest)
                ),
                (
                    "known".to_owned(),
                    size(80, 24, presence::SizePolicy::Smallest)
                ),
            ]
        );
        source.client.finish().await.unwrap();
        service.close().await.unwrap();
        let _ = std::fs::remove_dir_all(path);
    }

    #[tokio::test]
    async fn connection_loss_rejects_pending_close_once_with_original_owner_and_request() {
        let (runtime, path) = crate::appearance::local::tests::fixture();
        let service = crate::EmbeddedService::from_runtime(runtime);
        let client = service.connect().await.unwrap();
        let owner = SourceWorkspace::new(client.connection_id()).source_token();
        let mut source = SourceRuntime::new(client, owner);
        source.pending_close = Some(PendingClose {
            source: Some(owner),
            request_id: 41,
            target: CloseTarget::Screen {
                screen: "existing".into(),
            },
            barrier_generation: 7,
            catalog_barrier_seen: false,
            failure: None,
        });
        // A service that stands still never confirms it. The app ends anyway.
        let mut window = WindowWorkspace::new(owner.connection_id());
        let ended = source
            .command(
                &mut window,
                Command::new(
                    owner,
                    CommandKind::RequestClose {
                        plan: ClosePlan::startup_window(1),
                        confirmed: true,
                    },
                ),
            )
            .unwrap();
        assert!(ended.close_window);
        match source.reject_pending_close_on_loss().unwrap() {
            Update::CloseRejected {
                source: captured,
                request_id,
                reason,
            } => {
                assert_eq!(captured, Some(owner));
                assert_eq!(request_id, 41);
                assert!(reason.contains("uncertain"));
            }
            _ => panic!("close loss must reject the original assessment"),
        }
        assert!(source.reject_pending_close_on_loss().is_none());
        let mut window = WindowWorkspace::new(owner.connection_id());
        let (remote, _) = window
            .ui_test_remote_terminal_fixture("close.test")
            .unwrap();
        let target = window
            .host(remote.source_id())
            .unwrap()
            .action_target()
            .clone();
        let request = window
            .prepare_remote_screen_creation(
                &target,
                window.execution_token(remote.source_id()).unwrap(),
            )
            .unwrap();
        window
            .ui_test_remote_creation_fixture(&request, false)
            .unwrap();
        let plan = window
            .local_source()
            .assess_close(42, CloseTarget::Window)
            .unwrap();
        let approved = source
            .command(
                &mut window,
                Command::new(
                    owner,
                    CommandKind::RequestClose {
                        plan,
                        confirmed: true,
                    },
                ),
            )
            .unwrap();
        assert!(
            approved.close_window,
            "remote pending creation cannot block local assessed shutdown"
        );
        assert!(!request.is_follow_requested());
        assert!(window
            .source(remote.source_id())
            .unwrap()
            .remote_screen_creation()
            .unwrap()
            .is_unresolved());
        source.client.finish().await.unwrap();
        service.close().await.unwrap();
        let _ = std::fs::remove_dir_all(path);
    }
}
impl SourceRuntime {
    /// The service's answer to a close assessment. A malformed answer or an
    /// error asks generically; it never reads as nothing lost.
    fn close_assessed(&mut self, event: &Event, out: &mut Vec<Update>) {
        let Some(value) = event
            .json()
            .filter(|value| MessageType::MuxCloseAssessed.is(value))
        else {
            return;
        };
        let Some(request_id) = value["requestId"]
            .as_str()
            .and_then(|id| self.assessments.remove(id))
        else {
            return;
        };
        let impact = if value.get("error").is_some() {
            CloseImpact::Unknown
        } else {
            serde_json::from_value::<mux::CloseAssessment>(value["assessment"].clone())
                .ok()
                .filter(|assessment| assessment.entries.len() <= mux::CLOSE_SCOPE_LIMIT * 4)
                .map_or(CloseImpact::Unknown, |mut assessment| {
                    assessment.confirm |= !assessment.entries.is_empty();
                    CloseImpact::Assessed(assessment)
                })
        };
        out.push(Update::CloseAssessed {
            source: self.owner,
            request_id,
            impact,
        });
    }

    /// The service's answer to a template extraction, as the draft the
    /// window reviews before the local service stores it.
    fn template_extracted(&mut self, event: &Event, out: &mut Vec<Update>) {
        let Some(value) = event
            .json()
            .filter(|value| MessageType::MuxTemplateExtracted.is(value))
        else {
            return;
        };
        let Some((owner, request_id)) = value["requestId"]
            .as_str()
            .and_then(|id| self.extractions.remove(id))
        else {
            return;
        };
        let budget = self.client.budget();
        let draft = match value["error"].as_str() {
            Some(error) => Err(io::Error::other(
                error.chars().take(512).collect::<String>(),
            )),
            None => serde_json::to_vec(&value["template"])
                .map_err(io::Error::other)
                .and_then(|bytes| {
                    let lease = budget
                        .reserve(bytes.len().saturating_mul(8), false)
                        .map_err(io::Error::other)?;
                    let template = serde_json::from_slice(&bytes).map_err(|_| {
                        io::Error::new(io::ErrorKind::InvalidData, "invalid template")
                    })?;
                    crate::templates::TemplateDraft::new(
                        owner,
                        request_id,
                        lease.charge(template),
                        budget.clone(),
                    )
                }),
        };
        out.push(Update::TemplateApi(match draft {
            Ok(draft) => TemplateApiResult {
                connection_id: owner,
                request_id,
                outcome: crate::templates::TemplateApiOutcome::Draft(Arc::new(draft)),
            },
            Err(error) => TemplateApiResult::rejected(owner, request_id, error.to_string()),
        }));
    }
}
