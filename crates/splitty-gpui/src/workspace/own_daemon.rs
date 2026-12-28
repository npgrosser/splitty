//! The Screens of the daemon that runs on this computer already, for example
//! since somebody has worked here over SSH. They are offered below the
//! computer's own ones, and are a host's Screens once they are open.
use super::hosts::HostAction;
use super::popover::{PopoverAnchor, PopoverKind};
use super::*;
use gpui_kit::base::Selectable as _;
use splitty_client_core::hub::OWN_MACHINE;

const ANCHOR: &str = "own-daemon";
/// As the names of hosts below it.
const TEXT: f32 = 12.5;

impl Workspace {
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
        if self.drawer_popover_host() != Some(OWN_MACHINE) {
            return;
        }
        if let Some(action @ (HostAction::Connect { .. } | HostAction::Retry(_))) =
            self.host_row_action(OWN_MACHINE)
        {
            self.host_action(action, cx);
        }
    }
}

#[cfg(all(test, feature = "ui-test-support"))]
mod tests {
    use crate::workspace::ports::OpenOrigin;
    use crate::workspace::{chrome::view_tests::with_view, Command, WorkerCommand, Workspace};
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

    fn draw(window: &mut VisualTestContext) {
        window.run_until_parked();
        window.update(|window, cx| window.draw(cx).clear(cx));
    }

    /// A window whose service has seen these Screens in the own daemon.
    fn setup(
        window: &mut VisualTestContext,
        view: &Entity<Workspace>,
        model: WindowWorkspace,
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
                let seen = HostDirectorySnapshot::ui_test_own_daemon_fixture(owner, screens);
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
            let mut commands = setup(window, &view, model, &["api", "web"]);
            let offer = window.debug_bounds(OFFER).expect("the offer");
            assert!(commands.try_recv().is_err(), "nothing opens by itself");
            window.simulate_click(offer.center(), Modifiers::default());
            draw(window);
            window.update(|_, cx| {
                assert_eq!(view.read(cx).drawer_popover_host(), Some(OWN_MACHINE));
            });
            let sent: Vec<_> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
            assert!(sent.iter().any(|command| matches!(
                command.kind(),
                Command::ConnectHost { target } if target == OWN_MACHINE
            )));
        });
        with_view(|window, view| {
            let model = WindowWorkspace::new(Uuid::new_v4());
            setup(window, &view, model, &[]);
            assert!(window.debug_bounds(OFFER).is_none());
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
            let mut commands = setup(window, &view, model, &["api", "web"]);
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
