//! The daemon that runs on this computer already, for example since somebody has
//! worked here over SSH. Its Screens are offered below the computer's own ones,
//! and are a host's Screens once they are open. It goes on with its version when
//! the app is updated, and that is said without a connection to it.
use super::backend_updates::APP;
use super::hosts::HostAction;
use super::popover::{PopoverAnchor, PopoverKind};
use super::*;
use gpui_kit::base::Selectable as _;
use splitty_client_core::hub::OWN_MACHINE;
use splitty_client_core::workspace::{HostPresentation, HostUpdateState};

const ANCHOR: &str = "own-daemon";
/// As the names of hosts below it.
const TEXT: f32 = 12.5;

impl Workspace {
    fn own_daemon_host(&self) -> Option<&HostPresentation> {
        let model = self.model.as_ref()?;
        model.host(model.source_for_target(OWN_MACHINE)?)
    }

    /// What it runs. A connection knows that best, and the list of hosts knows
    /// it without one.
    pub(super) fn own_daemon_version(&self) -> Option<&str> {
        let connected = self
            .own_daemon_host()
            .and_then(|host| host.daemon_version());
        connected.or_else(|| self.hosts.snapshot()?.own_daemon_version())
    }

    /// That version while it is older than the app. An update that is under way
    /// has its own words.
    pub(super) fn older_own_daemon(&self) -> Option<&str> {
        if let Some(host) = self.own_daemon_host() {
            if host.update_state() != HostUpdateState::Idle {
                return None;
            }
            if let Some(version) = host.daemon_version() {
                return host.daemon_older_than(APP).then_some(version);
            }
        }
        self.hosts.snapshot()?.older_own_daemon(APP)
    }

    /// Lead to its update. The offer comes with a connection, which costs no
    /// login. Nothing is changed before the user confirms it there.
    pub(super) fn review_own_daemon(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.older_own_daemon().is_some() && self.review_host(OWN_MACHINE.to_owned(), window, cx)
        {
            self.connect_own_daemon(cx);
        }
    }

    /// The same from its panel, which opens over every view. First there and then
    /// out of here, since a panel that closes lets go of what it has connected.
    pub(super) fn review_own_daemon_from_panel(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.reveal_host(OWN_MACHINE.to_owned(), window, cx) {
            self.connect_own_daemon(cx);
            self.close_drawer_popover(window, cx);
        }
    }

    /// Also where another window has connected it. The connection ends with the
    /// last window that has asked for it.
    fn connect_own_daemon(&mut self, cx: &mut Context<Self>) {
        let action = match self.host_row_action(OWN_MACHINE) {
            Some(retry @ HostAction::Retry(_)) => retry,
            _ => match self.lifecycle_token() {
                Some(owner) => HostAction::Connect {
                    owner,
                    target: OWN_MACHINE.to_owned(),
                },
                None => return,
            },
        };
        self.host_action(action, cx);
    }

    /// How many there are, while none of them is open here. Then their group
    /// leads to the rest.
    fn own_daemon_offer(&self) -> Option<usize> {
        let model = self.model.as_ref()?;
        let source = model.source_for_target(OWN_MACHINE);
        if source.is_some_and(|source| {
            let opened = model.opened();
            opened.iter().any(|entry| entry.key().source_id() == source)
        }) {
            return None;
        }
        let directory = self.hosts.snapshot()?.directory();
        let own = directory.hosts.iter().find(|h| h.target == OWN_MACHINE)?;
        (!own.screens.is_empty()).then_some(own.screens.len())
    }

    pub(super) fn render_own_daemon_offer(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let count = self.own_daemon_offer()?;
        let owner = self.lifecycle_token();
        let label = match count {
            1 => "1 background Screen".to_owned(),
            count => format!("{count} background Screens"),
        };
        let button = drawer::drawer_control(
            "drawer-own-daemon",
            rgb(self.appearance.secondary).into(),
            self.appearance.corner(drawer::ICON_BUTTON_RADIUS),
            &self.appearance,
            window,
            cx,
        )
        .debug_selector(|| "drawer-own-daemon".into())
        .accessibility_label(label.clone())
        .small()
        .w_full()
        .selected(self.drawer_popover_host() == Some(OWN_MACHINE))
        .child(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .items_center()
                .gap_2()
                .text_size(chrome_rems(TEXT))
                .child(Icon::new(IconName::PanelsTopLeft).size(chrome_rems(13.)))
                .child(div().min_w_0().truncate().child(label)),
        )
        .tooltip("Screens that keep running on this computer, for example from work over SSH")
        .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
            if this.lifecycle_token() == owner {
                this.show_own_daemon(event.position(), window, cx);
            }
        }));
        let row = div()
            .relative()
            .mx(chrome_rems(drawer::CARD_INSET))
            .mt_1()
            .child(self.anchor_probe(ANCHOR))
            .child(button);
        Some(row.into_any_element())
    }

    /// Show them to choose from. Connecting costs no login, so it needs no
    /// step of its own.
    fn show_own_daemon(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let row = self.drawer_anchor(ANCHOR);
        let anchor = row.map_or(PopoverAnchor::Pointer(position), PopoverAnchor::Row);
        let kind = PopoverKind::Host(OWN_MACHINE.to_owned());
        self.open_drawer_popover(kind, anchor, None, window, cx);
        if self.drawer_popover_host() == Some(OWN_MACHINE) {
            self.connect_own_daemon(cx);
        }
    }
}

#[cfg(all(test, feature = "ui-test-support"))]
mod tests {
    use crate::workspace::backend_updates::APP;
    use crate::workspace::hosts::HostRow;
    use crate::workspace::ports::OpenOrigin;
    use crate::workspace::{
        chrome::view_tests::with_view, Command, Destination, WorkerCommand, Workspace,
    };
    use gpui_kit::{Entity, Modifiers, VisualTestContext};
    use splitty_client_core::external_links::WebUrl;
    use splitty_client_core::hub::{
        HostDirectorySnapshot, HostDirectoryState, HubUpdate, OWN_MACHINE,
    };
    use splitty_client_core::ports::{ForwardRequest, MappingKey};
    use splitty_client_core::workspace::WindowWorkspace;
    use std::sync::Arc;
    use tokio::sync::mpsc;
    use uuid::Uuid;

    const OFFER: &str = "drawer-own-daemon";
    const NOTICE: &str = "own-daemon-notice";

    fn draw(window: &mut VisualTestContext) {
        window.run_until_parked();
        window.update(|window, cx| window.draw(cx).clear(cx));
    }

    /// A window whose service has seen this version and these Screens in the
    /// own daemon.
    fn setup(
        window: &mut VisualTestContext,
        view: &Entity<Workspace>,
        model: WindowWorkspace,
        version: Option<&str>,
        screens: &[&str],
    ) -> mpsc::Receiver<WorkerCommand> {
        let (commands, mut receiver) = mpsc::channel(32);
        let owner = model.lifecycle_token().connection_id();
        window.update(|_, cx| {
            cx.set_reduce_motion(true);
            view.update(cx, |workspace, cx| {
                workspace.commands = commands.into();
                workspace.ports.set_owner(model.lifecycle_token());
                workspace.model = Some(model);
                workspace.hosts.set_owner(owner);
                let seen =
                    HostDirectorySnapshot::ui_test_own_daemon_fixture(owner, version, screens);
                assert!(workspace.hosts.accept(HubUpdate {
                    connection_id: owner,
                    generation: 1,
                    state: HostDirectoryState::Ready(Arc::new(seen)),
                }));
                workspace.drawer_visible = true;
                cx.notify();
            });
        });
        draw(window);
        while receiver.try_recv().is_ok() {}
        receiver
    }

    #[test]
    fn a_click_on_the_offer_connects_and_lists_the_screens() {
        with_view(|window, view| {
            let model = WindowWorkspace::new(Uuid::new_v4());
            let mut commands = setup(window, &view, model, Some(APP), &["api", "web"]);
            let offer = window.debug_bounds(OFFER).expect("the offer");
            assert!(commands.try_recv().is_err(), "nothing opens by itself");
            window.simulate_click(offer.center(), Modifiers::default());
            draw(window);
            window.update(|_, cx| {
                assert_eq!(view.read(cx).drawer_popover_host(), Some(OWN_MACHINE));
            });
            assert!(sent(&mut commands).iter().any(connects));
        });
        with_view(|window, view| {
            let model = WindowWorkspace::new(Uuid::new_v4());
            setup(window, &view, model, Some(APP), &[]);
            assert!(window.debug_bounds(OFFER).is_none());
        });
    }

    /// What the list of hosts says of the own daemon.
    fn state(window: &mut VisualTestContext, view: &Entity<Workspace>) -> String {
        window.update(|_, cx| {
            let rows = view.read(cx).project_host_rows().into_iter();
            let mut own = rows.filter_map(|row| match row {
                HostRow::Host { target, state, .. } => (target == OWN_MACHINE).then_some(state),
                _ => None,
            });
            own.next().expect("the own daemon is listed")
        })
    }

    #[test]
    fn an_old_daemon_is_named_without_screens_and_a_click_leads_to_its_update() {
        with_view(|window, view| {
            let model = WindowWorkspace::new(Uuid::new_v4());
            let mut commands = setup(window, &view, model, Some("0.0.9"), &[]);
            assert!(window.debug_bounds(OFFER).is_none(), "no Screens to offer");
            let notice = window.debug_bounds(NOTICE).expect("the notice");
            assert!(commands.try_recv().is_err(), "nothing connects by itself");
            assert_eq!(
                state(window, &view),
                "Not connected · v0.0.9 · Older than app"
            );
            window.simulate_click(notice.center(), Modifiers::default());
            draw(window);
            window.update(|_, cx| {
                let workspace = view.read(cx);
                assert!(workspace.destination == Destination::Hosts);
                assert_eq!(workspace.hosts.selected.as_deref(), Some(OWN_MACHINE));
                assert!(workspace.hosts.update_prompt.is_none());
            });
            let sent = sent(&mut commands);
            assert!(sent.iter().any(connects));
            assert!(!sent.iter().any(|command| matches!(
                command.kind(),
                Command::RequestHostUpdate { .. } | Command::ConfirmHostUpdate { .. }
            )));
        });
    }

    #[test]
    fn a_daemon_that_is_not_older_or_says_no_version_gives_no_notice() {
        let current = format!("Not connected · v{APP}");
        for (version, expected) in [
            (Some(APP), current.as_str()),
            (Some("999.0.0"), "Not connected · v999.0.0"),
            (Some("unknown"), "Not connected · unknown"),
            (None, "Not connected"),
        ] {
            with_view(|window, view| {
                let model = WindowWorkspace::new(Uuid::new_v4());
                setup(window, &view, model, version, &["api"]);
                assert!(window.debug_bounds(NOTICE).is_none(), "{version:?}");
                assert!(window.debug_bounds(OFFER).is_some(), "{version:?}");
                assert_eq!(state(window, &view), expected);
            });
        }
    }

    #[test]
    fn a_connection_knows_the_version_better_than_the_list() {
        with_view(|window, view| {
            let mut model = WindowWorkspace::new(Uuid::new_v4());
            let action = model
                .ui_test_host_update_fixture(OWN_MACHINE, false)
                .unwrap();
            let says = |model: &mut WindowWorkspace, version: &str| {
                let ready = serde_json::json!({"daemon":{"version":version}});
                model.ui_test_host_daemon_version(&action, &ready).unwrap();
            };
            says(&mut model, "0.0.9");
            setup(window, &view, model, Some("0.0.9"), &["api"]);
            assert!(window.debug_bounds(NOTICE).is_some());
            assert!(
                window.debug_bounds("host-version-notice").is_none(),
                "the daemon of this computer counts as no other host"
            );
            assert_eq!(
                state(window, &view),
                "Connected · v0.0.9 · Update available"
            );
            // The list still says what ran before the update.
            window.update(|_, cx| {
                view.update(cx, |workspace, cx| {
                    let model = workspace.model.as_mut().unwrap();
                    model.ui_test_revoke_host_update_offer(&action).unwrap();
                    says(model, APP);
                    cx.notify();
                })
            });
            draw(window);
            assert!(window.debug_bounds(NOTICE).is_none());
            assert_eq!(state(window, &view), format!("Connected · v{APP}"));
        });
    }

    fn sent(commands: &mut mpsc::Receiver<WorkerCommand>) -> Vec<WorkerCommand> {
        std::iter::from_fn(|| commands.try_recv().ok()).collect()
    }

    fn connects(command: &WorkerCommand) -> bool {
        matches!(command.kind(), Command::ConnectHost { target } if target == OWN_MACHINE)
    }

    /// Another window has connected it and may let go of it at any time.
    #[test]
    fn the_notice_asks_for_a_connection_of_its_own() {
        with_view(|window, view| {
            let mut model = WindowWorkspace::new(Uuid::new_v4());
            let action = model
                .ui_test_host_update_fixture(OWN_MACHINE, false)
                .unwrap();
            let ready = serde_json::json!({"daemon":{"version":"0.0.9"}});
            model.ui_test_host_daemon_version(&action, &ready).unwrap();
            let mut commands = setup(window, &view, model, Some("0.0.9"), &[]);
            let notice = window.debug_bounds(NOTICE).expect("the notice");
            window.simulate_click(notice.center(), Modifiers::default());
            draw(window);
            assert!(sent(&mut commands).iter().any(connects));
        });
    }

    #[test]
    fn the_update_in_the_panel_keeps_the_connection() {
        with_view(|window, view| {
            let model = WindowWorkspace::new(Uuid::new_v4());
            let mut commands = setup(window, &view, model, Some("0.0.9"), &["api"]);
            let offer = window.debug_bounds(OFFER).expect("the offer");
            window.simulate_click(offer.center(), Modifiers::default());
            draw(window);
            assert!(sent(&mut commands).iter().any(connects));
            let update = window.debug_bounds("popover-host-update");
            window.simulate_click(update.expect("the update").center(), Modifiers::default());
            draw(window);
            window.update(|_, cx| {
                let workspace = view.read(cx);
                assert!(workspace.destination == Destination::Hosts);
                assert_eq!(workspace.hosts.selected.as_deref(), Some(OWN_MACHINE));
                assert_eq!(workspace.drawer_popover_host(), None);
            });
            let sent = sent(&mut commands);
            assert!(sent.iter().any(connects));
            assert!(!sent
                .iter()
                .any(|command| matches!(command.kind(), Command::ReleaseHostBrowsing)));
        });
    }

    /// The panel opens over the settings as well.
    #[test]
    fn the_update_in_the_panel_leaves_the_settings() {
        with_view(|window, view| {
            let model = WindowWorkspace::new(Uuid::new_v4());
            let mut commands = setup(window, &view, model, Some("0.0.9"), &[]);
            window.update(|window, cx| {
                view.update(cx, |workspace, cx| {
                    workspace.show_settings(window, cx);
                    workspace.toggle_hosts_popover(window, cx)
                })
            });
            draw(window);
            for entry in ["popover-host-@this-computer", "popover-host-update"] {
                let entry = window.debug_bounds(entry).expect(entry);
                window.simulate_click(entry.center(), Modifiers::default());
                draw(window);
            }
            window.update(|_, cx| {
                let workspace = view.read(cx);
                assert!(workspace.destination == Destination::Hosts);
                assert_eq!(workspace.hosts.selected.as_deref(), Some(OWN_MACHINE));
                assert_eq!(workspace.drawer_popover_host(), None);
            });
            let sent = sent(&mut commands);
            assert!(sent.iter().any(connects));
            assert!(!sent
                .iter()
                .any(|command| matches!(command.kind(), Command::ReleaseHostBrowsing)));
        });
    }

    /// A host may have the name that this window gives to the own daemon.
    #[test]
    fn a_typed_target_comes_before_the_own_daemon() {
        with_view(|window, view| {
            let model = WindowWorkspace::new(Uuid::new_v4());
            let owner = model.lifecycle_token().connection_id();
            let mut commands = setup(window, &view, model, Some(APP), &[]);
            window.update(|window, cx| {
                view.update(cx, |workspace, cx| {
                    let listed = HostDirectorySnapshot::ui_test_with_own_daemon_fixture;
                    let listed = listed(owner, &["background"]);
                    assert!(workspace.hosts.accept(HubUpdate {
                        connection_id: owner,
                        generation: 2,
                        state: HostDirectoryState::Ready(Arc::new(listed)),
                    }));
                    workspace.toggle_hosts_popover(window, cx)
                })
            });
            draw(window);
            window.simulate_input("background");
            draw(window);
            window.simulate_keystrokes("enter");
            draw(window);
            assert!(!sent(&mut commands).iter().any(connects));
            window.update(|_, cx| {
                assert_eq!(view.read(cx).drawer_popover_host(), Some("background"));
            });
        });
    }

    #[test]
    fn a_typed_target_never_leads_to_the_own_daemon() {
        with_view(|window, view| {
            let model = WindowWorkspace::new(Uuid::new_v4());
            let mut commands = setup(window, &view, model, Some(APP), &[]);
            window.update(|window, cx| {
                view.update(cx, |workspace, cx| {
                    workspace.toggle_hosts_popover(window, cx)
                })
            });
            draw(window);
            let listed = format!("popover-host-{OWN_MACHINE}");
            let listed: &'static str = Box::leak(listed.into_boxed_str());
            assert!(window.debug_bounds(listed).is_some(), "it is in the list");
            window.simulate_input(OWN_MACHINE);
            draw(window);
            assert!(window.debug_bounds(listed).is_none());
            window.simulate_keystrokes("enter");
            draw(window);
            assert!(!sent(&mut commands).iter().any(connects));
            window.update(|_, cx| {
                assert_eq!(view.read(cx).drawer_popover_host(), None);
            });
        });
    }

    #[test]
    fn open_screens_have_their_group_and_open_ports_directly() {
        with_view(|window, view| {
            let mut model = WindowWorkspace::new(Uuid::new_v4());
            let fixture = model.ui_test_remote_terminal_fixture(OWN_MACHINE);
            let (screen, terminal) = fixture.unwrap();
            assert!(model.is_on_this_computer(screen.source_id()));
            assert_eq!(model.ssh_target(screen.source_id()), None);
            let mut commands = setup(window, &view, model, None, &["api", "web"]);
            assert!(window.debug_bounds(OFFER).is_none(), "its group has them");
            let link = "http://127.0.0.1:5173/a";
            window.update(|_, cx| {
                view.update(cx, |workspace, cx| {
                    workspace.remote_link(terminal, WebUrl::parse(link).unwrap(), cx)
                })
            });
            assert_eq!(window.opened_url().as_deref(), Some(link));
            window.update(|_, cx| {
                view.update(cx, |workspace, cx| {
                    let key = MappingKey::new(OWN_MACHINE, 3000).unwrap();
                    let open = ForwardRequest::open(key, None, false, None).unwrap();
                    workspace.submit_forward(open, OpenOrigin::Hosts, cx);
                })
            });
            assert_eq!(
                window.opened_url().as_deref(),
                Some("http://localhost:3000/")
            );
            let sent = std::iter::from_fn(|| commands.try_recv().ok());
            assert!(sent
                .into_iter()
                .all(|command| !matches!(command.kind(), Command::ManageForward { .. })));
        });
    }
}
