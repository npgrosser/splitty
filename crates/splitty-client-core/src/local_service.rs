//! One owned API stream for local settings reads and bounded mutations, separate from PTY events.
use crate::api_stream::ApiStream as Client;
use crate::{
    appearance::{AppearanceSnapshot, ColorScheme, DrawerVisibilityResult},
    settings::{SettingsDomain, SettingsEdit, SettingsField, SettingsMetadata},
    shell_profiles::ShellProfilesSnapshot,
    zoom::{ZoomAction, ZoomResult},
};
use splitty_transport::budget::Charged;
use std::{collections::VecDeque, future::Future, io, pin::Pin, sync::Arc};
use tokio::sync::Notify;
use uuid::Uuid;

mod settings;
pub use settings::{SettingsReconciled, SettingsWriteOutcome, SettingsWriteResult};
mod notification_settings;
pub use notification_settings::NotificationSettingsRead;

pub enum LocalServiceUpdate {
    BackendVersion {
        connection: Uuid,
        result: io::Result<Arc<splitty_transport::budget::Charged<String>>>,
    },
    SettingsWrite(SettingsWriteResult),
    SettingsReconciled(SettingsReconciled),
    Template(crate::templates::TemplateApiResult),
    Zoom(ZoomResult),
    DrawerVisibility(DrawerVisibilityResult),
    Appearance(io::Result<Arc<AppearanceSnapshot>>),
    ShellProfiles(io::Result<Arc<ShellProfilesSnapshot>>),
    NotificationSettings(NotificationSettingsRead),
}

#[derive(Clone, Copy)]
enum Feature {
    Appearance,
    Profiles,
    Notifications,
}
impl Feature {
    fn settings(domain: SettingsDomain) -> Self {
        match domain {
            SettingsDomain::Appearance => Self::Appearance,
            SettingsDomain::Notifications => Self::Notifications,
        }
    }
    fn index(self) -> usize {
        match self {
            Self::Appearance => 0,
            Self::Profiles => 1,
            Self::Notifications => 2,
        }
    }
    fn next(self) -> Self {
        match self {
            Self::Appearance => Self::Profiles,
            Self::Profiles => Self::Notifications,
            Self::Notifications => Self::Appearance,
        }
    }
}
const MAX_QUEUED_ZOOM: usize = 32;
/// One pending write per field.
const MAX_QUEUED_SETTINGS: usize = SettingsField::ALL.len();
#[derive(Clone)]
enum Job {
    BackendVersion,
    Settings(Uuid, SettingsEdit, u64),
    Read(Feature, u64),
    /// Every action that was waiting when the job started, in order.
    Zoom(Vec<(Uuid, ZoomAction)>),
    DrawerVisibility(Uuid, bool),
    Template(Uuid, crate::templates::TemplateApiRequest),
}
/// Settings metadata a read fetched, for [`LocalServiceClient::metadata`].
type Fetched = Option<Arc<Charged<SettingsMetadata>>>;
/// A finished job: the stream back, what it did, its update, the settings
/// domain it observed and the metadata it fetched.
type Done = (
    Client,
    Job,
    LocalServiceUpdate,
    Option<SettingsDomain>,
    Fetched,
);
type Read = Pin<Box<dyn Future<Output = Done> + Send>>;

/// `next_update` may be cancelled without cancelling the retained request. Each
/// feature coalesces its own refreshes; completing even a superseded read gives
/// the other dirty feature priority. Read failures wait for another refresh;
/// mutations are submitted at most once and never automatically retried.
/// Zoom actions that wait behind running work are carried out together, as
/// one read and one write, and each keeps its own outcome.
pub struct LocalServiceClient {
    client: Option<Client>,
    ready: VecDeque<(SettingsDomain, u64, LocalServiceUpdate)>,
    settings: VecDeque<(Uuid, SettingsEdit)>,
    active_settings: Option<(Uuid, SettingsField)>,
    uncertain_settings: Vec<(SettingsField, Uuid)>,
    uncertain_legacy: Vec<SettingsField>,
    last_appearance: Option<Arc<AppearanceSnapshot>>,
    last_notifications: Option<NotificationSettingsRead>,
    /// The service's settings metadata, once a read fetched it. Its limits and
    /// defaults stay fixed while the service runs (only the detected shells
    /// in its defaults can change, and no setting here reads them), so later
    /// appearance and notification reads reuse it instead of asking again.
    metadata: Fetched,
    terminal_generation: u64,
    pending: Option<Read>,
    active_zoom: Vec<Uuid>,
    /// Outcomes of merged zoom actions, published ahead of any other update.
    zoom_ready: VecDeque<ZoomResult>,
    /// The last job was a confirmed zoom write: waiting steps come before the
    /// appearance read it made due.
    zoom_follows: bool,
    drawer_visibility: Option<(Uuid, bool)>,
    active_drawer_visibility: Option<Uuid>,
    prefer_drawer_visibility: bool,
    template: Option<(Uuid, crate::templates::TemplateApiRequest)>,
    active_template: Option<Uuid>,
    last_template: bool,
    zoom: VecDeque<(Uuid, ZoomAction)>,
    prefer_write: bool,
    cancel: Arc<Notify>,
    connection_id: Uuid,
    generations: [u64; 3],
    dirty: [bool; 3],
    build_dirty: bool,
    build_pending: bool,
    next: Feature,
    scheme: ColorScheme,
}
impl LocalServiceClient {
    pub(crate) fn new(client: impl Into<Client>, connection_id: Uuid, scheme: ColorScheme) -> Self {
        Self {
            client: Some(client.into()),
            ready: VecDeque::new(),
            settings: VecDeque::new(),
            active_settings: None,
            uncertain_settings: Vec::new(),
            uncertain_legacy: Vec::new(),
            last_appearance: None,
            last_notifications: None,
            metadata: None,
            terminal_generation: 1,
            pending: None,
            active_zoom: Vec::new(),
            zoom_ready: VecDeque::new(),
            zoom_follows: false,
            drawer_visibility: None,
            active_drawer_visibility: None,
            prefer_drawer_visibility: false,
            template: None,
            active_template: None,
            last_template: false,
            zoom: VecDeque::new(),
            prefer_write: false,
            cancel: Arc::new(Notify::new()),
            connection_id,
            generations: [1; 3],
            dirty: [true; 3],
            build_dirty: false,
            build_pending: false,
            next: Feature::Appearance,
            scheme,
        }
    }
    fn check_owner(&self, owner: Uuid) -> io::Result<()> {
        if owner != self.connection_id {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "local settings source changed",
            ));
        }
        Ok(())
    }
    pub fn refresh_backend_version(&mut self, owner: Uuid) -> io::Result<()> {
        self.check_owner(owner)?;
        if !self.build_pending {
            self.build_dirty = true;
        }
        Ok(())
    }
    pub fn refresh_settings(&mut self, owner: Uuid) -> io::Result<()> {
        self.check_owner(owner)?;
        let generations = [
            increment(self.generations[0])?,
            increment(self.generations[1])?,
            increment(self.generations[2])?,
        ];
        self.terminal_generation = increment(self.terminal_generation)?;
        self.generations = generations;
        self.dirty = [true; 3];
        Ok(())
    }
    pub fn set_scheme(&mut self, owner: Uuid, scheme: ColorScheme) -> io::Result<()> {
        self.check_owner(owner)?;
        if scheme != self.scheme {
            self.generations[0] = increment(self.generations[0])?;
            self.terminal_generation = increment(self.terminal_generation)?;
            self.scheme = scheme;
            self.dirty[0] = true;
        }
        Ok(())
    }
    fn field_pending(&self, field: SettingsField) -> bool {
        self.uncertain_legacy.contains(&field)
            || self
                .active_settings
                .is_some_and(|(_, active)| active == field)
            || self.settings.iter().any(|(_, edit)| edit.field() == field)
            || self
                .uncertain_settings
                .iter()
                .any(|(blocked, _)| *blocked == field)
    }
    pub fn enqueue_settings(
        &mut self,
        owner: Uuid,
        request: Uuid,
        edit: SettingsEdit,
    ) -> io::Result<()> {
        self.check_owner(owner)?;
        let field = edit.field();
        if self.active_settings.is_some_and(|(id, _)| id == request)
            || self.settings.iter().any(|(id, _)| *id == request)
            || self.uncertain_settings.iter().any(|(_, id)| *id == request)
        {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "Settings request is already pending",
            ));
        }
        if self.settings.len() + usize::from(self.active_settings.is_some()) >= MAX_QUEUED_SETTINGS
        {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "Settings queue is full",
            ));
        }
        if self.field_pending(field)
            || (field == SettingsField::DrawerPinned
                && (self.drawer_visibility.is_some() || self.active_drawer_visibility.is_some()))
            || (field == SettingsField::Zoom
                && (!self.zoom.is_empty() || !self.active_zoom.is_empty()))
        {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "This setting is pending or awaiting reconciliation",
            ));
        }
        match field.domain() {
            SettingsDomain::Appearance => self
                .last_appearance
                .as_ref()
                .ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::WouldBlock,
                        "Local appearance settings are not ready",
                    )
                })?
                .validate_edit(&edit)?,
            SettingsDomain::Notifications => {
                if !self
                    .last_notifications
                    .as_ref()
                    .is_some_and(|read| read.value(field).is_some())
                {
                    return Err(io::Error::new(
                        io::ErrorKind::WouldBlock,
                        "Local notification settings are not ready",
                    ));
                }
            }
        }
        self.settings.push_back((request, edit));
        Ok(())
    }
    /// Admit one action once. Queue rejection never starts an API request.
    pub fn enqueue_zoom(
        &mut self,
        owner: Uuid,
        request: Uuid,
        action: ZoomAction,
    ) -> io::Result<()> {
        self.check_owner(owner)?;
        if self.field_pending(SettingsField::Zoom) {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "Display zoom is pending or awaiting reconciliation",
            ));
        }
        if self.active_zoom.contains(&request) || self.zoom.iter().any(|(id, _)| *id == request) {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "zoom request is already pending",
            ));
        }
        if self.zoom.len() == MAX_QUEUED_ZOOM {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "zoom queue is full",
            ));
        }
        self.zoom.push_back((request, action));
        Ok(())
    }
    /// Admit one visibility change. A second intent waits for the first outcome.
    pub fn enqueue_drawer_visibility(
        &mut self,
        owner: Uuid,
        request: Uuid,
        pinned: bool,
    ) -> io::Result<()> {
        self.check_owner(owner)?;
        if self.field_pending(SettingsField::DrawerPinned) {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "Drawer visibility is pending or awaiting reconciliation",
            ));
        }
        if self.active_drawer_visibility == Some(request)
            || self.drawer_visibility.is_some_and(|(id, _)| id == request)
        {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "drawer visibility request is already pending",
            ));
        }
        if self.drawer_visibility.is_some() || self.active_drawer_visibility.is_some() {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "a drawer visibility update is pending",
            ));
        }
        self.drawer_visibility = Some((request, pinned));
        Ok(())
    }
    pub fn enqueue_template(
        &mut self,
        owner: Uuid,
        id: Uuid,
        request: crate::templates::TemplateApiRequest,
    ) -> io::Result<()> {
        self.check_owner(owner)?;
        if self.active_template == Some(id)
            || self
                .template
                .as_ref()
                .is_some_and(|(pending, _)| *pending == id)
        {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "Template request is already pending",
            ));
        }
        request.validate(owner)?;
        if self.template.is_some() || self.active_template.is_some() {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "A template library operation is pending",
            ));
        }
        self.template = Some((id, request));
        Ok(())
    }
    pub async fn next_update(&mut self) -> LocalServiceUpdate {
        self.next_on_stream(false)
            .await
            .expect("standalone reader keeps its stream")
    }

    /// Only retire a stream between jobs. A reply received before EOF can
    /// still settle a pending write, and its outcome must be delivered once.
    pub(crate) async fn next_on_stream(&mut self, recover: bool) -> Option<LocalServiceUpdate> {
        if let Some(result) = self.zoom_ready.pop_front() {
            return Some(LocalServiceUpdate::Zoom(result));
        }
        while let Some((domain, generation, update)) = self.ready.pop_front() {
            if generation == self.generations[Feature::settings(domain).index()] {
                return Some(update);
            }
        }
        loop {
            if self.pending.is_none() {
                let stream = self.client.as_ref().expect("settings stream");
                if recover && stream.sender().writer_closed() {
                    return None;
                }
                let feature = (0..3)
                    .map(|step| {
                        let mut candidate = self.next;
                        for _ in 0..step {
                            candidate = candidate.next();
                        }
                        candidate
                    })
                    .find(|candidate| self.dirty[candidate.index()]);
                let job = if self.build_dirty {
                    self.build_dirty = false;
                    self.build_pending = true;
                    Job::BackendVersion
                } else if self.template.is_some()
                    && (!self.last_template
                        || (self.zoom.is_empty()
                            && self.settings.is_empty()
                            && self.drawer_visibility.is_none()
                            && feature.is_none()))
                {
                    let (id, request) = self.template.take().expect("queued template");
                    self.active_template = Some(id);
                    Job::Template(id, request)
                } else if !self.settings.is_empty() && (self.prefer_write || feature.is_none()) {
                    let (id, edit) = self.settings.pop_front().expect("queued settings");
                    let index = Feature::settings(edit.field().domain()).index();
                    let generation = match increment(self.generations[index]) {
                        Ok(generation) => generation,
                        Err(error) => {
                            return Some(LocalServiceUpdate::SettingsWrite(
                                SettingsWriteResult::rejected(
                                    self.connection_id,
                                    id,
                                    edit.field(),
                                    error.to_string(),
                                ),
                            ))
                        }
                    };
                    self.generations[index] = generation;
                    if edit.field().domain() == SettingsDomain::Appearance {
                        self.terminal_generation = generation.max(self.terminal_generation);
                    }
                    self.active_settings = Some((id, edit.field()));
                    Job::Settings(id, edit, generation)
                } else if self.drawer_visibility.is_some()
                    && (self.prefer_write || feature.is_none())
                    && (self.prefer_drawer_visibility || self.zoom.is_empty())
                {
                    let generation = match increment(self.generations[0]) {
                        Ok(generation) => generation,
                        Err(error) => {
                            let (id, _) = self
                                .drawer_visibility
                                .take()
                                .expect("queued drawer visibility");
                            return Some(LocalServiceUpdate::DrawerVisibility(
                                DrawerVisibilityResult::rejected(
                                    self.connection_id,
                                    id,
                                    error.to_string(),
                                ),
                            ));
                        }
                    };
                    self.generations[0] = generation;
                    let (id, pinned) = self
                        .drawer_visibility
                        .take()
                        .expect("queued drawer visibility");
                    self.active_drawer_visibility = Some(id);
                    Job::DrawerVisibility(id, pinned)
                } else if !self.zoom.is_empty()
                    && (self.prefer_write || self.zoom_follows || feature.is_none())
                {
                    // What waited is one job: a burst of steps costs one read
                    // and one write instead of one of each per step.
                    let actions: Vec<_> = self.zoom.drain(..).collect();
                    // Reserve a generation before starting this indivisible job.
                    // No read can publish it until after the mutation outcome.
                    let generation = match increment(self.generations[0]) {
                        Ok(generation) => generation,
                        Err(error) => {
                            self.zoom_ready.extend(actions.iter().map(|(id, _)| {
                                ZoomResult::rejected(self.connection_id, *id, error.to_string())
                            }));
                            let first = self.zoom_ready.pop_front().expect("queued zoom");
                            return Some(LocalServiceUpdate::Zoom(first));
                        }
                    };
                    self.generations[0] = generation;
                    self.active_zoom = actions.iter().map(|(id, _)| *id).collect();
                    Job::Zoom(actions)
                } else if let Some(feature) = feature {
                    self.dirty[feature.index()] = false;
                    Job::Read(feature, self.generations[feature.index()])
                } else {
                    if recover {
                        stream.sender().wait_for_writer_close().await;
                        return None;
                    }
                    std::future::pending::<Job>().await
                };
                let mut client = self
                    .client
                    .take()
                    .expect("local settings client owns its stream");
                let cancel = self.cancel.clone();
                let connection = self.connection_id;
                let scheme = self.scheme;
                let terminal_generation = self.terminal_generation;
                let metadata = self.metadata.clone();
                self.pending = Some(Box::pin(async move {
                    let cancelled = || {
                        io::Error::new(io::ErrorKind::Interrupted, "local settings read cancelled")
                    };
                    let mut observed = None;
                    let mut fetched = None;
                    let result = match job.clone() {
                        Job::BackendVersion => LocalServiceUpdate::BackendVersion {
                            connection,
                            result: tokio::select! { biased;
                                _ = cancel.notified() => Err(cancelled()),
                                result = read_backend_version(&mut client) => result,
                            },
                        },
                        Job::Settings(id, edit, generation) => LocalServiceUpdate::SettingsWrite(
                            settings::execute(
                                &mut client,
                                connection,
                                id,
                                edit,
                                generation,
                                &cancel,
                            )
                            .await,
                        ),
                        Job::Template(id, request) => LocalServiceUpdate::Template(
                            crate::templates::execute(
                                &mut client,
                                connection,
                                id,
                                request,
                                &cancel,
                            )
                            .await,
                        ),
                        Job::Read(Feature::Appearance, generation) => {
                            let result = tokio::select! { biased;
                                _ = cancel.notified() => Err(cancelled()),
                                result = crate::appearance::local::read(&mut client, connection, generation, scheme, terminal_generation, metadata, &mut observed) => result.map(Arc::new),
                            };
                            if let Ok(snapshot) = &result {
                                fetched = snapshot.shared_metadata();
                            }
                            LocalServiceUpdate::Appearance(result)
                        }
                        Job::Read(Feature::Profiles, generation) => {
                            LocalServiceUpdate::ShellProfiles(tokio::select! { biased;
                                _ = cancel.notified() => Err(cancelled()),
                                result = crate::shell_profiles::read(&mut client, connection, generation) => result.map(Arc::new),
                            })
                        }
                        Job::Read(Feature::Notifications, generation) => {
                            let result = tokio::select! { biased;
                                _ = cancel.notified() => Err(cancelled()),
                                (result, metadata) = notification_settings::read(&mut client, metadata) => {
                                    fetched = metadata;
                                    result
                                }
                            };
                            if result.is_ok() {
                                observed = Some(SettingsDomain::Notifications);
                            }
                            LocalServiceUpdate::NotificationSettings(NotificationSettingsRead::new(
                                connection, generation, result,
                            ))
                        }
                        Job::Zoom(actions) => LocalServiceUpdate::Zoom(
                            zoom::execute(&mut client, connection, &actions, &cancel).await,
                        ),
                        Job::DrawerVisibility(id, pinned) => LocalServiceUpdate::DrawerVisibility(
                            drawer_visibility::execute(
                                &mut client,
                                connection,
                                id,
                                pinned,
                                &cancel,
                            )
                            .await,
                        ),
                    };
                    (client, job, result, observed, fetched)
                }));
            }
            let (client, job, mut result, observed, fetched) =
                self.pending.as_mut().expect("settings job started").await;
            self.pending = None;
            self.client = Some(client);
            if self.metadata.is_none() {
                self.metadata = fetched;
            }
            self.last_template = matches!(job, Job::Template(..));
            self.zoom_follows = false;
            match job {
                Job::BackendVersion => {
                    self.build_pending = false;
                }
                Job::Settings(id, edit, _) => {
                    self.active_settings = None;
                    self.prefer_write = false;
                    let index = Feature::settings(edit.field().domain()).index();
                    self.dirty[index] = true;
                    if let LocalServiceUpdate::SettingsWrite(outcome) = &mut result {
                        // A same-service notification invalidates reads, not a
                        // matched successful write acknowledgement. The writer's
                        // own broadcast commonly arrives before its API reply.
                        // Reserve completion for the latest subsequent read; no
                        // effective values from the mutation reply are published.
                        outcome.require_refresh(self.generations[index]);
                        if matches!(outcome.outcome(), SettingsWriteOutcome::Uncertain { .. }) {
                            self.uncertain_settings.push((edit.field(), id));
                        }
                    }
                }
                Job::Template(..) => {
                    self.active_template = None;
                }
                Job::Read(feature, generation) => {
                    self.next = feature.next();
                    self.prefer_write = true;
                    if generation != self.generations[feature.index()] {
                        continue;
                    }
                    if let LocalServiceUpdate::Appearance(Ok(snapshot)) = &mut result {
                        self.last_appearance = Some(snapshot.clone());
                    }
                    if let LocalServiceUpdate::NotificationSettings(read) = &result {
                        if read.result().is_ok() {
                            self.last_notifications = Some(read.clone());
                        }
                    }
                }
                Job::Zoom(actions) => {
                    let mut confirmed = false;
                    if let LocalServiceUpdate::Zoom(first) = &result {
                        use crate::zoom::ZoomOutcome;
                        confirmed = matches!(first.outcome, ZoomOutcome::Confirmed(_));
                        if matches!(first.outcome, ZoomOutcome::Uncertain { .. })
                            && !self.uncertain_legacy.contains(&SettingsField::Zoom)
                        {
                            self.uncertain_legacy.push(SettingsField::Zoom);
                        }
                        // The actions carried out with the first share its outcome.
                        self.zoom_ready
                            .extend(actions.iter().skip(1).map(|(id, _)| ZoomResult {
                                request_id: *id,
                                ..first.clone()
                            }));
                    }
                    self.active_zoom.clear();
                    // Steps that wait follow a confirmed write at once and
                    // the appearance is read after the last of them. After
                    // any other outcome a current read comes first.
                    self.zoom_follows = confirmed;
                    self.prefer_write = false;
                    self.prefer_drawer_visibility = true;
                    // There is no concurrent read: every later appearance starts
                    // after this outcome, even when a settings event raced it.
                    self.dirty[0] = true;
                }
                Job::DrawerVisibility(..) => {
                    if matches!(&result, LocalServiceUpdate::DrawerVisibility(result) if matches!(result.outcome, crate::appearance::DrawerVisibilityOutcome::Uncertain { .. }))
                        && !self.uncertain_legacy.contains(&SettingsField::DrawerPinned)
                    {
                        self.uncertain_legacy.push(SettingsField::DrawerPinned);
                    }
                    self.active_drawer_visibility = None;
                    self.prefer_write = false;
                    self.prefer_drawer_visibility = false;
                    self.dirty[0] = true;
                }
            }
            if let Some(domain) = observed {
                if domain == SettingsDomain::Appearance {
                    self.uncertain_legacy.clear();
                }
                let (requests, remaining): (Vec<_>, Vec<_>) =
                    std::mem::take(&mut self.uncertain_settings)
                        .into_iter()
                        .partition(|(field, _)| field.domain() == domain);
                self.uncertain_settings = remaining;
                if !requests.is_empty() {
                    let generation = self.generations[Feature::settings(domain).index()];
                    let reconciled = SettingsReconciled {
                        connection_id: self.connection_id,
                        generation,
                        domain,
                        requests,
                    };
                    self.ready.push_back((domain, generation, result));
                    return Some(LocalServiceUpdate::SettingsReconciled(reconciled));
                }
            }
            return Some(result);
        }
    }

    pub(crate) fn take_ended_stream(&mut self) -> Client {
        self.client
            .take()
            .expect("settings stream ended between jobs")
    }

    pub(crate) fn reconnect(&mut self, client: Client) -> io::Result<()> {
        self.client = Some(client);
        self.refresh_settings(self.connection_id)?;
        self.refresh_backend_version(self.connection_id)
    }
    pub async fn finish(self) -> io::Result<()> {
        self.finish_with_outcomes().await.map(|_| ())
    }
    /// Discard queued edits, join the owned stream, and retain the active write's
    /// uncertain close outcome for callers that still have a presentation sink.
    pub async fn finish_with_outcomes(mut self) -> io::Result<Vec<SettingsWriteResult>> {
        self.settings.clear();
        let mut outcomes = Vec::new();
        if let Some(pending) = self.pending.take() {
            self.cancel.notify_one();
            let (client, _, result, _, _) = pending.await;
            if let LocalServiceUpdate::SettingsWrite(result) = result {
                outcomes.push(result);
            }
            self.client = Some(client);
        }
        if let Some(client) = self.client.take() {
            client.finish().await?;
        }
        Ok(outcomes)
    }
}
fn increment(generation: u64) -> io::Result<u64> {
    generation
        .checked_add(1)
        .ok_or_else(|| io::Error::other("local settings generation exhausted"))
}

pub(crate) use crate::api_stream::decode;
#[cfg(test)]
pub(crate) use crate::api_stream::decode_with_budget;

#[cfg(all(test, not(target_os = "windows")))]
mod tests;

mod drawer_visibility;
mod zoom;

#[cfg(all(test, unix))]
mod zoom_tests;

async fn read_backend_version(
    client: &mut Client,
) -> io::Result<Arc<splitty_transport::budget::Charged<String>>> {
    #[derive(serde::Deserialize)]
    struct Build {
        version: String,
    }
    let reply = client
        .request(
            splitty_core::native_api::Operation::BuildGet,
            serde_json::Map::new(),
        )
        .await?;
    let parsed = decode::<Build>(client, &reply)?;
    if parsed.version.is_empty()
        || parsed.version.len() > 64
        || parsed.version.chars().any(char::is_control)
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Invalid backend build version",
        ));
    }
    Ok(Arc::new(parsed.map(|build| build.version)))
}
