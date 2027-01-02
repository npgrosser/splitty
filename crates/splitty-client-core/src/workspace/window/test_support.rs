//! In-memory canonical Screen fixtures for selected-backend view tests.
use super::*;
use serde_json::json;

impl WindowWorkspace {
    /// Reserve through production admission; optionally settle current absence
    /// through the same coherent collector, without a transport mutation.
    #[doc(hidden)]
    pub fn ui_test_remote_creation_fixture(
        &mut self,
        request: &RemoteScreenCreateRequest,
        missing: bool,
    ) -> io::Result<()> {
        self.validate_remote_screen_creation(request.target(), request.source())?;
        self.source_mut(request.source().source_id())
            .ok_or_else(|| invalid("fixture source missing"))?
            .fixture_remote_creation(request.clone(), missing)
    }

    /// Observe current absence for an existing exact creation, retaining its IDs.
    #[doc(hidden)]
    pub fn ui_test_remote_creation_settle_missing_fixture(
        &mut self,
        request: &RemoteScreenCreateRequest,
    ) -> io::Result<()> {
        self.validate_remote_creation_owner(request.target(), request.source())?;
        self.source_mut(request.source().source_id())
            .ok_or_else(|| invalid("fixture source missing"))?
            .fixture_remote_creation_missing(request)
    }

    /// Whether the source's service shows web pages in panes.
    #[doc(hidden)]
    pub fn ui_test_pages(&mut self, id: SourceId, are_shown: bool) {
        self.source_mut(id).unwrap().set_pages_supported(are_shown);
    }

    /// Feed bounded discovery through the production observation validator.
    #[doc(hidden)]
    pub fn ui_test_port_observation(
        &mut self,
        id: SourceId,
        ports: &[(u16, &str)],
    ) -> io::Result<()> {
        let mut source = self
            .source_mut(id)
            .ok_or_else(|| invalid("fixture source missing"))?;
        let owner = source.source_token();
        source.observe_ports(owner, &json!({"ports": ports.iter().map(|(port, process)|
            json!({"port":port,"process":process,"sessionId":"fixture-session"})).collect::<Vec<_>>()
        }), &ConnectionBudget::default())?;
        Ok(())
    }

    #[doc(hidden)]
    pub fn ui_test_port_catalog(&mut self, id: SourceId, ports: &[(u16, &str)]) -> io::Result<()> {
        let mut source = self
            .source_mut(id)
            .ok_or_else(|| invalid("fixture source missing"))?;
        let owner = source.source_token();
        source.observe_port_catalog(owner, &json!({"revision":1,"ports":ports.iter().map(|(port,name)|json!({"port":port,"name":name})).collect::<Vec<_>>(),"error":null}), &ConnectionBudget::default())?;
        Ok(())
    }

    /// Apply one `program_status.changed` through the production validator,
    /// as a source whose welcome listed the capability.
    #[doc(hidden)]
    pub fn ui_test_program_status(
        &mut self,
        id: SourceId,
        event: &serde_json::Value,
    ) -> io::Result<bool> {
        let mut source = self
            .source_mut(id)
            .ok_or_else(|| invalid("fixture source missing"))?;
        if !source.program_status_supported() {
            source.set_program_status_supported(true);
        }
        let owner = source.source_token();
        source.observe_program_status(owner, event, &ConnectionBudget::default())
    }

    /// The host reports these Screens now; opened ones it lacks are missing.
    #[doc(hidden)]
    pub fn ui_test_remote_catalog(&mut self, id: SourceId, screens: &[&str]) -> io::Result<()> {
        let mut source = self
            .source_mut(id)
            .ok_or_else(|| invalid("fixture source missing"))?;
        source.mark_catalog_dirty();
        source.flush_catalog_request(|| Ok(()))?;
        let connection = source.connection_id();
        source.apply_catalog(
            connection,
            &json!({
                "type":"mux.workspace_snapshot",
                "screens":screens.iter().map(|id|json!({"id":id,"name":id})).collect::<Vec<_>>(),
                "activeScreenId":screens.first()
            }),
        )?;
        Ok(())
    }

    /// A shown Screen `kept` without panes, as a service reports one it kept
    /// after its last pane closed: of the local source, or of a ready host.
    #[doc(hidden)]
    pub fn ui_test_empty_screen_fixture(
        &mut self,
        remote_target: Option<&str>,
    ) -> io::Result<ScreenKey> {
        let key = self
            .ui_test_screen_order_fixture(&[("kept", "Kept")], remote_target)?
            .remove(0);
        {
            let mut source = self
                .source_mut(key.source_id())
                .ok_or_else(|| invalid("fixture source missing"))?;
            let connection = source.connection_id();
            source.apply_snapshot(
                connection,
                &json!({"type":"mux.screen_snapshot","screen":{
                    "id":"kept","revision":2,
                    "root":{"type":"slot","id":"slot","paneIds":[]},
                    "panes":{},
                    "sessions":{}
                }}),
            )?;
        }
        self.select(self.lifecycle_token(), &key)?;
        Ok(key)
    }

    /// Ordered canonical catalogs for production Drawer interaction tests.
    #[doc(hidden)]
    pub fn ui_test_screen_order_fixture(
        &mut self,
        screens: &[(&str, &str)],
        remote_target: Option<&str>,
    ) -> io::Result<Vec<ScreenKey>> {
        let id = if let Some(target) = remote_target {
            let id = self.admit_remote(self.lifecycle_token(), target)?;
            self.bind_remote_parts(id, Uuid::new_v4(), ConnectionBudget::default())?;
            let owner = self
                .source(id)
                .ok_or_else(|| invalid("fixture source missing"))?
                .source_token();
            self.confirm_ready(owner)?;
            id
        } else {
            self.lifecycle_token().source_id()
        };
        let owner = {
            let mut source = self
                .source_mut(id)
                .ok_or_else(|| invalid("fixture source missing"))?;
            source.set_catalog_supported(true);
            source.set_screen_placement_supported(true);
            source.mark_catalog_dirty();
            source.flush_catalog_request(|| Ok(()))?;
            let owner = source.source_token();
            source.apply_catalog(owner.connection_id(), &json!({
                "type":"mux.workspace_snapshot",
                "screens":screens.iter().map(|(id,name)|json!({"id":id,"name":name})).collect::<Vec<_>>(),
                "activeScreenId":screens.first().map(|(id,_)|id)
            }))?;
            owner
        };
        if let Some(action) = self.host(id).map(|host| host.action_target().clone()) {
            self.host_mut(&action)
                .ok_or_else(|| invalid("fixture host missing"))?
                .catalog = CatalogState::Ready;
        }
        let keys = screens
            .iter()
            .map(|(screen, _)| self.source(id).expect("fixture source").screen_key(screen))
            .collect::<Vec<_>>();
        if remote_target.is_some() {
            for key in &keys {
                self.open_existing(owner, key)?;
            }
        }
        Ok(keys)
    }

    #[doc(hidden)]
    pub fn ui_test_host_update_fixture(
        &mut self,
        target: &str,
        legacy: bool,
    ) -> io::Result<HostActionTarget> {
        self.ui_test_remote_terminal_fixture(target)?;
        let id = self
            .source_for_target(target)
            .ok_or_else(|| invalid("host update fixture source missing"))?;
        let action = self
            .host(id)
            .ok_or_else(|| invalid("host update fixture host missing"))?
            .action_target()
            .clone();
        let budget = ConnectionBudget::default();
        let offer = if legacy {
            let migration = serde_json::from_value(json!({
                "available": true,
                "fromVersion": "0.1.0",
                "toVersion": "0.2.4",
                "sessions": 3
            }))
            .map_err(io::Error::other)?;
            let offer =
                host_update::from_failure(Some("0.1.0".into()), Some(true), None, Some(migration))?
                    .ok_or_else(|| invalid("legacy update fixture missing offer"))?;
            let lease = budget
                .reserve(offer.retained_bytes(), false)
                .map_err(io::Error::other)?;
            Arc::new(lease.charge(offer))
        } else {
            let backend = "0.2.4".to_owned();
            let lease = budget
                .reserve(backend.len(), false)
                .map_err(io::Error::other)?;
            self.set_backend_version(
                self.lifecycle_token().connection_id(),
                Ok(Arc::new(lease.charge(backend))),
            );
            HostUpdateOffer::from_ready(
                &json!({
                    "update": {"available": true, "keepsSessions": true},
                    "daemon": {"version": "0.2.3", "keepsSessions": true}
                }),
                &budget,
            )?
            .ok_or_else(|| invalid("ordinary update fixture missing offer"))?
        };
        self.host_mut(&action)
            .ok_or_else(|| invalid("host update fixture host changed"))?
            .update_offer = Some(offer);
        Ok(action)
    }

    #[doc(hidden)]
    pub fn ui_test_host_update_plan(
        &self,
        request_id: Uuid,
        action: &HostActionTarget,
    ) -> io::Result<Arc<HostUpdatePlan>> {
        let offer = self
            .host(action.source_id())
            .filter(|host| host.action_target() == action)
            .and_then(|host| host.update_offer.clone())
            .ok_or_else(|| invalid("host update fixture offer missing"))?;
        Ok(Arc::new(HostUpdatePlan::new(
            request_id,
            action.clone(),
            offer,
            self.backend_version(),
            &ConnectionBudget::default(),
        )?))
    }

    #[doc(hidden)]
    pub fn ui_test_revoke_host_update_offer(
        &mut self,
        action: &HostActionTarget,
    ) -> io::Result<()> {
        self.host_mut(action)
            .ok_or_else(|| invalid("host update fixture host changed"))?
            .update_offer = None;
        Ok(())
    }

    /// Record the daemon version a host's `remote.ready` carried.
    #[doc(hidden)]
    pub fn ui_test_host_daemon_version(
        &mut self,
        action: &HostActionTarget,
        ready: &serde_json::Value,
    ) -> io::Result<()> {
        self.host_mut(action)
            .ok_or_else(|| invalid("host version fixture host changed"))?
            .daemon_version =
            host_update::daemon_version_from_ready(ready, &ConnectionBudget::default());
        Ok(())
    }

    /// What a ready host says about the desktop apps that are open there.
    #[doc(hidden)]
    pub fn ui_test_host_desktops(&mut self, id: SourceId, desktops: &serde_json::Value) {
        let action = self.host(id).expect("host").action_target().clone();
        let desktops = splitty_remote::handshake::desktops_from(desktops);
        let desktops = ConnectionBudget::default().charge(0, false, || desktops);
        let desktops = desktops.unwrap();
        self.host_mut(&action).expect("host").desktops = Some(Arc::new(desktops));
    }

    /// What the service of this app says about the devices that use it.
    #[doc(hidden)]
    pub fn ui_test_devices(&mut self, devices: &serde_json::Value, left: &serde_json::Value) {
        let mut message = serde_json::json!({"type":"desktop.devices","devices":devices});
        if !left.is_null() {
            message["left"] = left.clone();
        }
        assert!(self.set_devices(&message), "other devices than before");
    }

    #[doc(hidden)]
    pub fn ui_test_fail_backend_version(&mut self) {
        self.set_backend_version(
            self.lifecycle_token().connection_id(),
            Err(io::Error::other("fixture backend version unavailable")),
        );
    }

    #[doc(hidden)]
    pub fn ui_test_host_update_catalog_failed(
        &mut self,
        action: &HostActionTarget,
    ) -> io::Result<()> {
        self.host_mut(action)
            .ok_or_else(|| invalid("host update fixture host changed"))?
            .catalog = CatalogState::Failed;
        Ok(())
    }

    /// Local Screens named by their IDs, each with one running terminal: the
    /// pane `p-<id>` on the session `s-<id>`. The first one is shown.
    #[doc(hidden)]
    pub fn ui_test_local_screens_fixture(
        &mut self,
        screens: &[&str],
    ) -> io::Result<Vec<ScreenKey>> {
        let owner = self.lifecycle_token();
        {
            let mut source = self
                .source_mut(owner.source_id())
                .ok_or_else(|| invalid("local fixture source missing"))?;
            source.set_catalog_supported(true);
            source.mark_catalog_dirty();
            source.flush_catalog_request(|| Ok(()))?;
            source.apply_catalog(
                owner.connection_id(),
                &json!({
                    "type": "mux.workspace_snapshot",
                    "screens": screens.iter().map(|id| json!({"id": id, "name": id})).collect::<Vec<_>>(),
                    "activeScreenId": screens.first(),
                }),
            )?;
            for id in screens {
                let (pane, session) = (format!("p-{id}"), format!("s-{id}"));
                source.apply_snapshot(
                    owner.connection_id(),
                    &json!({"type":"mux.screen_snapshot","screen":{
                        "id":id,"revision":1,
                        "root":{"type":"slot","id":format!("slot-{id}"),"paneIds":[pane],"activePaneId":pane},
                        "panes":{pane.clone():{"id":pane,"sessionId":session}},
                        "sessions":{session.clone():{"id":session,"status":"running"}}
                    }}),
                )?;
            }
        }
        let keys: Vec<ScreenKey> = screens
            .iter()
            .map(|id| self.local_source().screen_key(id))
            .collect();
        if let Some(first) = keys.first() {
            self.select(owner, first)?;
        }
        Ok(keys)
    }

    /// The host's connection dropped and is being opened again.
    #[doc(hidden)]
    pub fn ui_test_reconnecting(&mut self, id: SourceId) -> io::Result<()> {
        self.disconnect(id)?;
        self.wait_recovery(id)
    }
    /// A host that is being opened again was not reached.
    #[doc(hidden)]
    pub fn ui_test_offline(&mut self, id: SourceId) -> io::Result<()> {
        self.disconnect(id)?;
        self.finish_attempt(id)
    }
    /// Why a host was given up, as the hub reports it.
    #[doc(hidden)]
    pub fn ui_test_refused(&mut self, id: SourceId, code: &str, retryable: bool) -> io::Result<()> {
        let message = serde_json::json!({
            "type": "remote.error", "code": code, "message": "not reached", "retryable": retryable,
        });
        let closed = splitty_transport::wire::Closed {
            code: splitty_transport::wire::CloseCode::BackendLost,
            message: message.to_string(),
            retryable,
        };
        let diagnostic = HostDiagnostic::from_closed(&closed, &ConnectionBudget::default())?;
        let action = self.host(id).map(|host| host.action_target().clone());
        let host = action.and_then(|action| self.host_mut(&action));
        host.ok_or_else(|| invalid("fixture host missing"))?
            .diagnostic = Some(Arc::new(diagnostic));
        Ok(())
    }
    /// A lost host is connected again. Its Screens have not arrived yet.
    #[doc(hidden)]
    pub fn ui_test_reached(&mut self, id: SourceId) -> io::Result<SourceToken> {
        let status = self.host(id).map(|host| host.status());
        if status != Some(SourceStatus::Connecting) {
            self.recover(id)?;
        }
        self.bind_remote_parts(id, Uuid::new_v4(), ConnectionBudget::default())?;
        let source = self.source(id);
        let owner = source.ok_or_else(|| invalid("fixture source missing"))?;
        let owner = owner.source_token();
        self.confirm_ready(owner)?;
        if let Some(mut source) = self.source_mut(id) {
            source.set_catalog_supported(true);
        }
        Ok(owner)
    }
    /// The Screens of a host that is connected again, each with the panes that
    /// it has now, see `ui_test_tabs`.
    #[doc(hidden)]
    pub fn ui_test_returned(
        &mut self,
        id: SourceId,
        screens: &[(&str, &[&str])],
    ) -> io::Result<()> {
        self.ui_test_screens_back(id, screens)?;
        for (screen, panes) in screens {
            self.ui_test_tabs(id, screen, panes)?;
        }
        Ok(())
    }
    /// The same before its terminals are attached.
    #[doc(hidden)]
    pub fn ui_test_screens_back(
        &mut self,
        id: SourceId,
        screens: &[(&str, &[&str])],
    ) -> io::Result<()> {
        let ids: Vec<_> = screens.iter().map(|(screen, _)| *screen).collect();
        self.ui_test_remote_catalog(id, &ids)?;
        for (screen, panes) in screens {
            self.tabs(id, screen, panes)?;
        }
        self.screens_complete(id)
    }
    fn screens_complete(&mut self, id: SourceId) -> io::Result<()> {
        let action = self.host(id).map(|host| host.action_target().clone());
        let host = action.and_then(|action| self.host_mut(&action));
        host.ok_or_else(|| invalid("fixture host missing"))?.catalog = CatalogState::Ready;
        self.show_current(id, &[]);
        Ok(())
    }
    /// One tab group with a running terminal per pane: on the session `s-<pane>`
    /// or the one that is named after it, as in `p0=s-other`.
    #[doc(hidden)]
    pub fn ui_test_tabs(&mut self, id: SourceId, screen: &str, panes: &[&str]) -> io::Result<()> {
        let sessions = self.tabs(id, screen, panes)?;
        let source = self.source_mut(id);
        let mut source = source.ok_or_else(|| invalid("fixture source missing"))?;
        let connection = source.connection_id();
        for session in &sessions {
            source.attach_with_pid(connection, session, None);
        }
        Ok(())
    }
    /// The sessions of these tabs.
    fn tabs(&mut self, id: SourceId, screen: &str, panes: &[&str]) -> io::Result<Vec<String>> {
        let source = self.source_mut(id);
        let mut source = source.ok_or_else(|| invalid("fixture source missing"))?;
        let connection = source.connection_id();
        let named = panes.iter().map(|pane| match pane.split_once('=') {
            Some((pane, session)) => (pane.to_owned(), session.to_owned()),
            None => ((*pane).to_owned(), format!("s-{pane}")),
        });
        let named: Vec<(String, String)> = named.collect();
        let ids: Vec<_> = named.iter().map(|(pane, _)| pane).collect();
        let entry = |(pane, session): &(String, String)| {
            let entry = json!({"id": pane, "sessionId": session});
            (pane.clone(), entry)
        };
        let entries: serde_json::Map<_, _> = named.iter().map(entry).collect();
        let running = |(_, session): &(String, String)| {
            let entry = json!({"id": session, "status": "running"});
            (session.clone(), entry)
        };
        let sessions: serde_json::Map<_, _> = named.iter().map(running).collect();
        source.apply_snapshot(
            connection,
            &json!({"type":"mux.screen_snapshot","screen":{
                "id":screen,"revision":3,
                "root":{"type":"slot","id":format!("slot-{screen}"),
                    "paneIds":ids,"activePaneId":ids.first()},
                "panes":entries,"sessions":sessions
            }}),
        )?;
        Ok(named.into_iter().map(|(_, session)| session).collect())
    }
    #[doc(hidden)]
    pub fn ui_test_silent(&mut self, id: SourceId, silent: bool) {
        let action = self.host(id).map(|host| host.action_target().clone());
        if let Some(host) = action.and_then(|action| self.host_mut(&action)) {
            host.silent = silent;
        }
    }
    /// What the worker does once the service of this computer has ended.
    #[doc(hidden)]
    pub fn ui_test_end_service(&mut self, reason: &str) {
        self.end_service(reason, Vec::new());
    }
    /// What the worker does for another window of the client.
    #[doc(hidden)]
    pub fn ui_test_open_window(&mut self, id: WindowId) -> io::Result<()> {
        self.open_window(id)
    }
    #[doc(hidden)]
    pub fn ui_test_move_screen(&mut self, key: &ScreenKey, target: WindowId) -> io::Result<()> {
        self.move_screen_to_window(key, target)
    }
    #[doc(hidden)]
    pub fn ui_test_close_window(&mut self, id: WindowId, heir: WindowId) -> io::Result<()> {
        self.close_window(id, heir)
    }

    /// Attaches a session whose shell has this process ID.
    #[doc(hidden)]
    pub fn ui_test_attach(&mut self, id: SourceId, session: &str, pid: u32) -> io::Result<()> {
        let mut source = self
            .source_mut(id)
            .ok_or_else(|| invalid("fixture source missing"))?;
        let connection = source.connection_id();
        source.attach_with_pid(connection, session, Some(pid));
        Ok(())
    }

    #[doc(hidden)]
    pub fn ui_test_local_screen_fixture(&mut self, name: &str) -> io::Result<ScreenKey> {
        let owner = self.lifecycle_token();
        {
            let mut source = self
                .source_mut(owner.source_id())
                .ok_or_else(|| invalid("local fixture source missing"))?;
            source.set_catalog_supported(true);
            source.mark_catalog_dirty();
            source.flush_catalog_request(|| Ok(()))?;
            source.apply_catalog(
                owner.connection_id(),
                &json!({
                    "type": "mux.workspace_snapshot",
                    "screens": [{"id": "work", "name": name}],
                    "activeScreenId": "work"
                }),
            )?;
            source.apply_snapshot(
                owner.connection_id(),
                &json!({"type":"mux.screen_snapshot","screen":{
                    "id":"work","revision":1,
                    "root":{"type":"slot","id":"slot","paneIds":["p0"],"activePaneId":"p0"},
                    "panes":{"p0":{"id":"p0"}},
                    "sessions":{}
                }}),
            )?;
        }
        Ok(self.local_source().screen_key("work"))
    }

    #[doc(hidden)]
    pub fn ui_test_remote_terminal_fixture(
        &mut self,
        target: &str,
    ) -> io::Result<(ScreenKey, TerminalToken)> {
        self.remote_terminal_with_pid(target, None)
    }

    #[doc(hidden)]
    pub fn ui_test_remote_agent_fixture(
        &mut self,
        target: &str,
        pid: u32,
        hub: splitty_agent::Hub,
    ) -> io::Result<(ScreenKey, TerminalToken)> {
        let (screen, terminal) = self.remote_terminal_with_pid(target, Some(pid))?;
        self.ui_test_agents(screen.source_id(), Some(hub));
        Ok((screen, terminal))
    }

    /// The current connection of this host reads the conversations of its
    /// agents with `hub`, or not at all.
    #[doc(hidden)]
    pub fn ui_test_agents(&mut self, id: SourceId, hub: Option<splitty_agent::Hub>) {
        let launchers = vec![crate::shell_profiles::AgentCli::Codex];
        let agents = hub.map(|hub| (Arc::new(hub), launchers));
        let source = self.source_mut(id);
        source.expect("ready host").set_remote_agents(agents);
    }

    fn remote_terminal_with_pid(
        &mut self,
        target: &str,
        pid: Option<u32>,
    ) -> io::Result<(ScreenKey, TerminalToken)> {
        let id = if let Some(id) = self.source_for_target(target) {
            self.disconnect(id)?;
            self.finish_attempt(id)?;
            self.retry(id)?;
            id
        } else {
            self.admit_remote(self.lifecycle_token(), target)?
        };
        self.bind_remote_parts(id, Uuid::new_v4(), ConnectionBudget::default())?;
        let owner = self
            .source(id)
            .ok_or_else(|| invalid("remote fixture source missing"))?
            .source_token();
        self.confirm_ready(owner)?;
        let key = self.ui_test_host_screens(id, &["work"])?.remove(0);
        let event = json!({"type":"mux.screen_snapshot","screen":{
            "id":"work","revision":1,
            "root":{"type":"slot","id":"slot","paneIds":["p0"],"activePaneId":"p0"},
            "panes":{"p0":{"id":"p0","sessionId":"s-p0"}},
            "sessions":{"s-p0":{"id":"s-p0","status":"running"}}
        }});
        let terminal = {
            let mut source = self
                .source_mut(id)
                .ok_or_else(|| invalid("remote fixture source missing"))?;
            source.apply_snapshot(owner.connection_id(), &event)?;
            let terminal = source
                .terminal_token("p0")
                .ok_or_else(|| invalid("remote fixture terminal missing"))?;
            source.attach_with_pid(owner.connection_id(), terminal.session_id(), pid);
            terminal
        };
        Ok((key, terminal))
    }

    /// The host names its Screens, and the window opens each of them.
    #[doc(hidden)]
    pub fn ui_test_host_screens(
        &mut self,
        id: SourceId,
        screens: &[&str],
    ) -> io::Result<Vec<ScreenKey>> {
        let missing = || invalid("remote fixture host missing");
        let mut source = self.source_mut(id).ok_or_else(missing)?;
        let owner = source.source_token();
        source.set_catalog_supported(true);
        source.mark_catalog_dirty();
        source.flush_catalog_request(|| Ok(()))?;
        let names: Vec<_> = screens
            .iter()
            .map(|id| json!({"id": id, "name": id}))
            .collect();
        source.apply_catalog(
            owner.connection_id(),
            &json!({
                "type":"mux.workspace_snapshot", "screens":names,
                "activeScreenId":screens.first()
            }),
        )?;
        let keys: Vec<_> = screens.iter().map(|id| source.screen_key(id)).collect();
        drop(source);
        let action = self.host(id).ok_or_else(missing)?.action_target().clone();
        self.host_mut(&action).ok_or_else(missing)?.catalog = CatalogState::Ready;
        for key in &keys {
            self.open_existing(owner, key)?;
        }
        Ok(keys)
    }

    /// The source's service makes Screens of templates.
    #[doc(hidden)]
    pub fn ui_test_templates(&mut self, id: SourceId) {
        if let Some(mut source) = self.source_mut(id) {
            source.set_templates_supported(true);
        }
    }

    /// The source's service takes remarks and writes reviews.
    #[doc(hidden)]
    pub fn ui_test_reviews(&mut self, id: SourceId) {
        self.source_mut(id).unwrap().set_reviews_supported(true);
        self.source_mut(id).unwrap().set_diffs_supported(true);
        self.source_mut(id).unwrap().set_folders_supported(true);
        self.source_mut(id).unwrap().set_ranges_supported(true);
        self.source_mut(id).unwrap().set_changes_supported(true);
        self.source_mut(id).unwrap().set_writes_supported(true);
        self.source_mut(id).unwrap().set_html_assets_supported(true);
    }

    /// The source's service has announced these capabilities and no others.
    #[doc(hidden)]
    pub fn ui_test_capabilities(&mut self, id: SourceId, capabilities: &[&str]) {
        let names = capabilities.iter().map(|name| (*name).to_owned());
        self.source_mut(id)
            .unwrap()
            .set_capabilities(names.collect());
    }

    /// The source's service has named the home of its user.
    #[doc(hidden)]
    pub fn ui_test_home(&mut self, id: SourceId, paths: &[&str]) {
        let paths = paths.iter().map(|path| (*path).to_owned());
        let mut source = self.source_mut(id).unwrap();
        source.set_home_paths(paths.collect());
    }

    /// The source's service reads each resource of an HTML file by itself.
    #[doc(hidden)]
    pub fn ui_test_html_files(&mut self, id: SourceId) {
        self.source_mut(id).unwrap().set_html_files_supported(true);
    }

    /// Give the documents that have arrived their places, as the worker does
    /// while `written` are written in.
    #[doc(hidden)]
    pub fn ui_test_show_arrivals(&mut self, id: SourceId, written: &[PaneKey]) {
        let mut source = self.source_mut(id).expect("fixture source");
        source.show_arrivals(written);
    }

    /// The remote terminal fixture with a viewer pane `v1` of `/srv/plan.html`
    /// beside its terminal pane, opened from it.
    #[doc(hidden)]
    pub fn ui_test_remote_viewer_fixture(
        &mut self,
        target: &str,
    ) -> io::Result<(ScreenKey, TerminalToken)> {
        let (key, terminal) = self.ui_test_remote_terminal_fixture(target)?;
        self.viewer_beside_a_terminal(terminal.source_token().source_id())?;
        Ok((key, terminal))
    }

    /// The same Screen once its host is connected again.
    #[doc(hidden)]
    pub fn ui_test_viewer_returned(&mut self, id: SourceId) -> io::Result<()> {
        self.ui_test_remote_catalog(id, &["work"])?;
        self.viewer_beside_a_terminal(id)?;
        self.screens_complete(id)
    }

    fn viewer_beside_a_terminal(&mut self, id: SourceId) -> io::Result<()> {
        let mut source = self
            .source_mut(id)
            .ok_or_else(|| invalid("remote fixture source missing"))?;
        let connection = source.connection_id();
        let event = json!({"type":"mux.screen_snapshot","screen":{
            "id":"work","revision":4,
            "root":{"type":"slot","id":"slot","paneIds":["p0","v1"],"activePaneId":"p0"},
            "panes":{
                "p0":{"id":"p0","sessionId":"s-p0"},
                "v1":{"id":"v1","role":"viewer","viewer":{
                    "source":{"kind":"file","path":"/srv/plan.html"},
                    "originPaneId":"p0","revision":1
                }}
            },
            "sessions":{"s-p0":{"id":"s-p0","status":"running"}}
        }});
        source.apply_snapshot(connection, &event)?;
        Ok(())
    }
}
