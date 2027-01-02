//! Page panes in a window, with an engine that only notes what it is told.
use super::{Opened, LONGEST_WAIT};
use crate::web_view::{fake::Document, Go, PageEvent, PageState, FIRST_LOOK};
use crate::workspace::{
    chrome::view_tests::{click, with_view},
    command_tests::{model, no_floats, setup, side_by_side},
    hosts::HostGroupTarget,
    popover::{PopoverAnchor, PopoverKind},
    ports::OpenOrigin,
    Command, Destination, WorkerCommand, Workspace,
};
use gpui_kit::{point, px, App, Entity, Modifiers, MouseButton, Pixels, Point, VisualTestContext};
use splitty_client_core::{
    external_links::WebUrl,
    pages::{Home, Next},
    ports::{
        ForwardAction, ForwardOutcome, ForwardRequest, ForwardResult, ForwardSnapshot, MappingKey,
    },
    workspace::{SourceId, WindowWorkspace},
};
use std::{
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::mpsc;

const SHOP: &str = "http://localhost:5173/";

/// The page pane `p1` to the right of the terminal `p0`.
struct Pane<'a> {
    window: &'a mut VisualTestContext,
    view: Entity<Workspace>,
    sent: mpsc::Receiver<WorkerCommand>,
    /// The forwards that the window has asked for and no one has answered.
    open: Vec<WorkerCommand>,
    /// What the test has not looked at yet.
    asked: Vec<(u16, ForwardAction)>,
    opened: Vec<(String, String)>,
    revision: u64,
    generation: u64,
    /// The forwards that the service has told of last.
    known: Option<String>,
}

fn record(model: &mut WindowWorkspace, revision: u64, address: &str) {
    record_on(model, "work", revision, address);
}

fn record_on(model: &mut WindowWorkspace, screen: &str, revision: u64, address: &str) {
    let model_source = model.shown_key().unwrap().source_id();
    let connection = model
        .source(model_source)
        .unwrap()
        .source_token()
        .connection_id();
    let event = serde_json::json!({"type":"mux.screen_snapshot","screen":{
        "id":screen,"revision":revision,"root":side_by_side(),"floating":no_floats(),
        "panes":{
            "p0":{"id":"p0","sessionId":"s-p0"},
            "p1":{"id":"p1","role":"viewer","title":"localhost:5173","viewer":{
                "source":{"kind":"text","title":"localhost:5173","text":address,"page":true},
                "originPaneId":"p0","revision":revision
            }}
        },
        "sessions":{"s-p0":{"id":"s-p0","status":"running"}}
    }});
    model
        .source_mut(model_source)
        .unwrap()
        .apply_snapshot(connection, &event)
        .unwrap();
}

/// Runs `run` with a page at `address`, on this computer or on the host `vm1`.
fn with_page(host: Option<&str>, address: &str, run: impl FnOnce(&mut Pane)) {
    with_view(|window, view| {
        let mut model = model(side_by_side(), no_floats(), &["p0", "p1"], "p0");
        if let Some(host) = host {
            let (screen, _) = model.ui_test_remote_terminal_fixture(host).unwrap();
            model.select(model.lifecycle_token(), &screen).unwrap();
        }
        record(&mut model, 3, address);
        model.ui_test_pages(model.shown_key().unwrap().source_id(), true);
        let owner = model.lifecycle_token();
        let sent = setup(window, &view, model);
        window.update(|window, cx| {
            window.activate_window();
            cx.set_global(Opened::default());
            view.update(cx, |view, _| view.ports.set_owner(owner));
        });
        let mut pane = Pane {
            window,
            view,
            sent,
            open: Vec::new(),
            asked: Vec::new(),
            opened: Vec::new(),
            revision: 3,
            generation: 0,
            known: None,
        };
        pane.forward("[]");
        run(&mut pane);
        // The next page of the same test finds no engine of this one.
        pane.window
            .update(|_, cx| pane.view.update(cx, |view, _| view.pages.clear()));
    });
}

impl Pane<'_> {
    fn draw(&mut self) {
        for _ in 0..3 {
            self.window.update(|window, cx| {
                self.view.update(cx, |view, cx| view.sync_pages(window, cx));
                window.draw(cx).clear(cx);
            });
            self.window.run_until_parked();
        }
    }

    fn passes(&mut self, millis: u64) {
        let time = Duration::from_millis(millis);
        self.window.executor().advance_clock(time);
        self.draw();
    }

    /// The local service has done what it was asked for, and tells which
    /// forwards are active.
    fn forward(&mut self, active: &str) {
        self.tells(Some(active));
    }

    fn tells(&mut self, active: Option<&str>) {
        self.receive();
        self.asked.clear();
        let list = self.list(active);
        for command in std::mem::take(&mut self.open) {
            let Command::ManageForward { request, .. } = command.kind() else {
                panic!("no forward");
            };
            // It can have ended again until there is a list.
            let forward = list.id(request.key());
            let name = forward.map_or_else(|| "gone".into(), |id| id.to_string());
            self.answer(&command, None, &name);
        }
        // It takes a moment until the window has asked for the list as well.
        let was_connecting = self.is_shown("page-connecting");
        let before = self.known.clone();
        self.takes(before.as_deref(), ForwardSnapshot::ui_test_loading);
        assert_eq!(self.is_shown("page-connecting"), was_connecting);
        self.lists(active);
    }

    /// The service tells of its forwards, whatever it still has to do.
    fn lists(&mut self, active: Option<&str>) {
        self.known = active.map(str::to_owned);
        self.takes(active, |list| list);
    }

    fn takes(&mut self, active: Option<&str>, how: fn(ForwardSnapshot) -> ForwardSnapshot) {
        self.generation += 1;
        let list = Arc::new(how(self.list(active)));
        self.window.update(|_, cx| {
            self.view
                .update(cx, |view, _| assert!(view.ports.accept(list)))
        });
        self.draw();
    }

    fn list(&mut self, active: Option<&str>) -> ForwardSnapshot {
        let owner = |cx: &App| self.view.read(cx).lifecycle_token().unwrap();
        let owner = self.window.update(|_, cx| owner(cx));
        ForwardSnapshot::ui_test_fixture(owner, self.generation, active, None).unwrap()
    }

    /// The pane is opened again at `address`.
    fn open_again(&mut self, address: &str) {
        self.revision += 1;
        let revision = self.revision;
        self.step(|model, _| record(model, revision, address));
    }

    /// Has `step` happen in the window's model.
    fn step(&mut self, step: impl FnOnce(&mut WindowWorkspace, SourceId)) {
        self.window.update(|_, cx| {
            self.view.update(cx, |view, cx| {
                let model = view.model.as_mut().unwrap();
                let source = model.shown_key().unwrap().source_id();
                step(model, source);
                cx.notify();
            })
        });
        self.draw();
    }

    /// The pane is closed.
    fn close(&mut self) {
        self.revision += 1;
        let revision = self.revision;
        self.step(|model, source| {
            let event = serde_json::json!({"type":"mux.screen_snapshot","screen":{
                "id":"work","revision":revision,"floating":no_floats(),
                "root":{"type":"slot","id":"left","paneIds":["p0"]},
                "panes":{"p0":{"id":"p0","sessionId":"s-p0"}},
                "sessions":{"s-p0":{"id":"s-p0","status":"running"}}
            }});
            let mut source = model.source_mut(source).unwrap();
            let connection = source.source_token().connection_id();
            source.apply_snapshot(connection, &event).unwrap();
        });
    }

    fn engine(&mut self) -> Rc<Document> {
        let mut open = Document::all();
        assert_eq!(open.len(), 1);
        open.remove(0)
    }

    /// Where the engine was sent to, from the beginning.
    fn loaded(&mut self) -> Vec<String> {
        Document::all()
            .iter()
            .flat_map(|page| page.versions.borrow().clone())
            .collect()
    }

    /// The engine reports `event` of the page.
    fn happens(&mut self, event: PageEvent) {
        self.engine().emit(event);
        self.draw();
    }

    /// Takes what the window has sent.
    fn receive(&mut self) {
        while let Ok(command) = self.sent.try_recv() {
            match command.kind() {
                Command::ManageForward { request, .. } => {
                    assert_eq!(request.key().target(), "vm1");
                    self.asked.push((request.key().remote(), request.action()));
                    self.open.push(command);
                }
                Command::OpenPage { pane, address, .. } => self
                    .opened
                    .push((pane.clone(), address.as_str().to_owned())),
                _ => {}
            }
        }
    }

    /// The forwards that the window has asked for since the last time.
    fn asked(&mut self) -> Vec<(u16, ForwardAction)> {
        self.receive();
        std::mem::take(&mut self.asked)
    }

    /// The pages that the window has opened since the last time, each with the
    /// pane that it was opened from.
    fn opened(&mut self) -> Vec<(String, String)> {
        self.receive();
        std::mem::take(&mut self.opened)
    }

    /// The local service has done what `command` asks for, at port `local`,
    /// with the forward `name`.
    fn answer(&mut self, command: &WorkerCommand, local: Option<u16>, name: &str) {
        self.ends(command, ForwardOutcome::Succeeded, local, Some(name));
    }

    fn ends(
        &mut self,
        command: &WorkerCommand,
        outcome: ForwardOutcome,
        local: Option<u16>,
        name: Option<&str>,
    ) {
        let Command::ManageForward {
            request_id,
            request,
        } = command.kind()
        else {
            panic!("no forward");
        };
        let owner = command.source_token().unwrap();
        let reason = (outcome != ForwardOutcome::Succeeded).then(|| "it is so".into());
        let result =
            ForwardResult::ui_test_fixture(owner, *request_id, request, outcome, reason, local);
        let mut result = result.unwrap();
        if let Some(name) = name {
            result = result.ui_test_opened(name);
        }
        self.window.update(|window, cx| {
            self.view
                .update(cx, |view, cx| view.forward_result(result, window, cx))
        });
    }

    /// Whether the page itself has the keyboard.
    fn has_keyboard(&mut self) -> bool {
        self.window.update(|window, cx| {
            let page = self.view.read(cx).pages.values().next().unwrap();
            let view = page.view.as_ref().unwrap().read(cx);
            view.has_keyboard(window, cx)
        })
    }

    /// The user chooses a pane.
    fn choose(&mut self, pane: &str) {
        self.window.update(|window, cx| {
            self.view
                .update(cx, |view, cx| view.select(pane, window, cx))
        });
        self.draw();
    }

    /// The user looks at the Screen, or at something else.
    fn looks(&mut self, is_there: bool) {
        self.window.update(|_, cx| {
            self.view.update(cx, |view, _| {
                view.destination = match is_there {
                    true => Destination::Screens,
                    false => Destination::Settings,
                }
            })
        });
        self.draw();
    }

    fn is_shown(&mut self, selector: &'static str) -> bool {
        self.window.debug_bounds(selector).is_some()
    }

    fn click(&mut self, selector: &'static str) {
        click(self.window, selector);
        self.draw();
    }

    fn field(&mut self) -> String {
        self.window.update(|_, cx| {
            let view = self.view.read(cx);
            let page = view.pages.values().next().unwrap();
            page.field.read(cx).value().to_string()
        })
    }

    /// Chooses the first entry of the menu that a right click opens at `place`.
    fn choose_first(&mut self, place: Point<Pixels>) {
        self.choose_in_menu(place, "down enter");
    }

    fn choose_in_menu(&mut self, place: Point<Pixels>, keys: &str) {
        let none = Modifiers::default();
        self.window
            .simulate_mouse_down(place, MouseButton::Right, none);
        self.window
            .simulate_mouse_up(place, MouseButton::Right, none);
        self.draw();
        self.window.simulate_keystrokes(keys);
        self.draw();
    }

    /// As if the time to ask a server again had come.
    fn let_wait_pass(&mut self) {
        self.window.update(|_, cx| {
            self.view.update(cx, |view, cx| {
                let page = view.pages.values_mut().next().unwrap();
                let (since, _) = page.wait.as_mut().expect("it waits");
                *since = cx
                    .background_executor()
                    .now()
                    .checked_sub(LONGEST_WAIT)
                    .unwrap();
            })
        });
        self.draw();
    }
}

/// The host's forwards as the service tells of them: from which port to which.
fn active(ports: &[(u16, u16)]) -> String {
    let rows = ports.iter().map(|(remote, local)| {
        format!(
            r#"{{"id":"{remote} to {local}","target":"vm1","remote":{remote},"local":{local},"state":"up"}}"#
        )
    });
    format!("[{}]", rows.collect::<Vec<_>>().join(","))
}

/// Forwards of the same ports that others have taken the place of.
fn anew(forwards: &str) -> String {
    forwards.replace(" to ", " again to ")
}

fn state(address: &str, title: &str) -> PageState {
    PageState {
        address: address.into(),
        title: title.into(),
        ..Default::default()
    }
}

/// page-panes, Opening A Page and Page Controls.
#[test]
fn a_page_of_this_computer_is_loaded_at_once_and_names_itself() {
    with_page(None, SHOP, |pane| {
        assert_eq!(pane.loaded(), [SHOP]);
        assert!(pane.asked().is_empty());
        let site = pane.engine().site.borrow().clone().unwrap();
        assert_eq!(site.home, Home::Here);
        assert_eq!(site.store, "This computer");
        assert!(pane.is_shown("tab-title-p1-localhost:5173"));

        pane.engine().show();
        pane.engine()
            .change(state("http://localhost:5173/cart", "The shop"));
        pane.draw();
        assert!(pane.is_shown("tab-title-p1-The shop"));
        assert_eq!(pane.field(), "http://localhost:5173/cart");
        pane.click("page-again");
        assert_eq!(*pane.engine().steps.borrow(), [Go::Again]);

        // Opened again it starts from the address that it was opened with, as
        // soon as the window is in sight.
        for is_visible in [false, true] {
            pane.window.update(|_, cx| {
                pane.view
                    .update(cx, |view, _| view.notification_window_visible = is_visible)
            });
            if !is_visible {
                pane.open_again(SHOP);
                assert_eq!(pane.loaded(), [SHOP]);
            }
        }
        pane.draw();
        assert_eq!(pane.loaded(), [SHOP, SHOP]);
    });
}

/// page-panes, Pages That Programs Open: on this computer a page is loaded at once,
/// also one elsewhere.
#[test]
fn a_page_on_the_web_is_loaded_at_once_on_this_computer() {
    with_page(None, "https://example.com/one", |pane| {
        assert_eq!(pane.loaded(), ["https://example.com/one"]);
        pane.click("page-address");
        pane.window.simulate_input("example.net/docs");
        pane.window.simulate_keystrokes("enter");
        pane.draw();
        let last = pane.loaded().pop();
        assert_eq!(last.as_deref(), Some("https://example.net/docs"));
        assert!(pane.asked().is_empty());
    });
}

/// page-panes, Opening A Page (By its address).
#[test]
fn an_address_in_the_palette_opens_in_a_pane() {
    with_page(Some("vm1"), SHOP, |pane| {
        let types = |pane: &mut Pane, text: &str| {
            pane.window.update(|window, cx| {
                pane.view
                    .update(cx, |view, cx| view.toggle_palette(window, cx))
            });
            pane.draw();
            pane.window.simulate_input(text);
            pane.window.simulate_keystrokes("enter");
            pane.draw();
        };
        pane.opened();
        types(pane, "example.com/docs");
        let opened = ("p0".to_owned(), "https://example.com/docs".to_owned());
        assert_eq!(pane.opened(), [opened]);
        // Next to a document that has the keyboard.
        let selects = |pane: &mut Pane, tab: &str| {
            pane.window.update(|window, cx| {
                pane.view
                    .update(cx, |view, cx| view.select(tab, window, cx))
            });
        };
        selects(pane, "p1");
        types(pane, "example.com/docs");
        let opened = ("p1".to_owned(), "https://example.com/docs".to_owned());
        assert_eq!(pane.opened(), [opened]);
        selects(pane, "p0");
        // The user has asked for it.
        pane.open_again("https://example.com/docs");
        assert_eq!(pane.loaded(), ["https://example.com/docs"]);
        // An address with a password is none for a pane, and is no word for its
        // server either.
        types(pane, "https://me:secret@example.org/");
        assert!(pane.opened().is_empty());
        pane.window.simulate_keystrokes("escape");
        pane.open_again("https://example.org/");
        assert!(pane.is_shown("page-unasked"));
        // Where no page can be opened the text is no command.
        pane.window.update(|_, cx| {
            pane.view.update(cx, |view, _| {
                let model = view.model.as_mut().unwrap();
                let host = model.shown_key().unwrap().source_id();
                model.ui_test_pages(host, false);
            })
        });
        types(pane, "example.com/docs");
        assert!(pane.opened().is_empty());
    });
}

/// page-panes, Pages That Programs Open (An agent on a host shows its
/// application, The second time) and The Address Belongs To The Pane's Machine
/// (A page of a host, The local port is taken).
#[test]
fn a_page_of_a_host_waits_for_the_user_and_then_for_its_forward() {
    with_page(Some("vm1"), SHOP, |pane| {
        assert!(pane.is_shown("page-unasked"));
        assert!(pane.loaded().is_empty());
        assert!(pane.asked().is_empty(), "no port is forwarded unasked");

        pane.click("page-open-button");
        assert_eq!(pane.asked(), [(5173, ForwardAction::Start)]);
        assert!(pane.is_shown("page-connecting"));
        assert!(pane.loaded().is_empty());
        let way = active(&[(5173, 5174)]);
        pane.forward(&way.replace("up", "down"));
        assert!(pane.loaded().is_empty(), "it does not lead there yet");
        pane.forward(&way);
        assert_eq!(pane.loaded(), ["http://localhost:5174/"]);
        assert_eq!(pane.engine().site.borrow().as_ref().unwrap().store, "vm1");
        assert_eq!(pane.field(), SHOP);
        pane.engine()
            .change(state("http://localhost:5174/cart?a=1", ""));
        pane.draw();
        assert_eq!(pane.field(), "http://localhost:5173/cart?a=1");

        pane.open_again("http://localhost:5173/admin");
        assert_eq!(
            pane.loaded().last().map(String::as_str),
            Some("http://localhost:5174/admin")
        );
        // Another port of the host is another question.
        pane.open_again("http://localhost:9000/");
        assert!(pane.is_shown("page-unasked"));
        assert!(pane.asked().is_empty());
        // So is a server elsewhere, once.
        pane.open_again("https://example.com/one");
        assert!(pane.is_shown("page-unasked"));
        pane.click("page-open-button");
        pane.open_again("https://example.com/two");
        let last = pane.loaded().split_off(2);
        assert_eq!(last, ["https://example.com/one", "https://example.com/two"]);
        assert!(pane.asked().is_empty());
    });
}

/// page-panes, The Address Belongs To The Pane's Machine (The forward is
/// stopped): from then on anything can listen at its local port.
#[test]
fn a_page_lives_as_long_as_its_forward() {
    with_page(Some("vm1"), SHOP, |pane| {
        pane.click("page-open-button");
        let way = active(&[(5173, 5173)]);
        pane.forward(&way);
        pane.engine().show();
        pane.engine()
            .change(state("http://localhost:5173/cart", ""));
        pane.draw();
        pane.asked();

        // It is built anew on the same port.
        pane.forward(&way.replace("up", "down"));
        assert_eq!(pane.loaded(), [SHOP]);
        // A service that does not tell of its forwards has not ended them.
        pane.tells(None);
        assert_eq!(pane.loaded(), [SHOP]);
        // Others have taken its place, on the same port or on another one.
        for (way, here) in [
            (anew(&way), "http://localhost:5173/cart"),
            (active(&[(5173, 6000)]), "http://localhost:6000/cart"),
        ] {
            pane.forward(&way);
            assert!(Document::all().is_empty(), "{way}");
            assert!(pane.is_shown("page-stopped"));
            pane.click("page-open-button");
            assert_eq!(pane.loaded(), [here]);
            assert!(pane.asked().is_empty(), "it is there already");
        }

        // The wait for its server ends with it.
        pane.happens(PageEvent::Answers(false));
        assert!(pane.is_shown("page-waiting"));
        pane.forward("[]");
        assert!(Document::all().is_empty());
        assert!(pane.is_shown("page-stopped"));
        assert!(pane.asked().is_empty(), "the user has stopped it");
        pane.open_again(SHOP);
        assert!(pane.is_shown("page-unasked"), "and a program is not enough");
        assert!(pane.asked().is_empty());
        pane.click("page-open-button");
        assert_eq!(pane.asked(), [(5173, ForwardAction::Start)]);
        pane.lists(Some("[]"));
        assert!(pane.asked().is_empty(), "once is enough");
        assert!(pane.is_shown("page-connecting"));
        pane.forward(&way);
        assert_eq!(pane.loaded(), [SHOP]);
        assert!(!pane.is_shown("page-waiting"));

        // Also where nobody looks.
        pane.looks(false);
        pane.forward("[]");
        assert!(Document::all().is_empty());
    });
}

/// With the service of this computer every forward has ended.
#[test]
fn a_page_ends_with_the_service_of_its_forward() {
    with_page(Some("vm1"), SHOP, |pane| {
        pane.click("page-open-button");
        pane.forward(&active(&[(5173, 5173)]));
        assert_eq!(pane.loaded(), [SHOP]);
        pane.step(|model, _| model.ui_test_end_service("ended"));
        pane.takes(None, |list| ForwardSnapshot::ui_test_ended(list.owner()));
        assert!(Document::all().is_empty());
        assert!(pane.is_shown("page-stopped"));
        // Nobody can bring the port back.
        pane.passes(60_000);
        pane.click("page-open-button");
        pane.passes(60_000);
        assert!(Document::all().is_empty());
    });
}

/// A page that has gone elsewhere meanwhile ends as well. It is loaded again
/// there by an engine that has never come through the forward.
#[test]
fn a_page_that_has_left_a_forward_starts_anew_when_it_ends() {
    let docs = ("http://localhost:8080/docs", "http://localhost:8081/docs");
    let elsewhere = ("https://example.com/", "https://example.com/");
    for (address, here) in [docs, elsewhere] {
        with_page(Some("vm1"), SHOP, |pane| {
            pane.click("page-open-button");
            pane.forward(&active(&[(5173, 5173)]));
            let is_elsewhere = address == here;
            if !is_elsewhere {
                let address = WebUrl::parse(address).unwrap();
                let by_click = true;
                pane.happens(PageEvent::Leads { address, by_click });
                pane.forward(&active(&[(5173, 5173), (8080, 8081)]));
                assert_eq!(pane.loaded(), [SHOP, here]);
            }
            pane.engine().change(state(here, "Elsewhere"));
            pane.draw();
            let next = |pane: &mut Pane| {
                let site = pane.engine().site.borrow().clone().unwrap();
                site.home.next(SHOP)
            };
            assert_eq!(next(pane), Next::Load);
            pane.asked();
            pane.forward(&active(&[(8080, 8081)]));
            assert_eq!(pane.is_shown("page-stopped"), is_elsewhere);
            if is_elsewhere {
                assert!(Document::all().is_empty());
                pane.click("page-open-button");
            }
            assert_eq!(pane.loaded(), [here]);
            assert_eq!(next(pane), Next::Host(WebUrl::parse(SHOP).unwrap()));
            assert_eq!(pane.field(), address);
            assert!(pane.asked().is_empty());
        });
    }
}

/// An engine tells late where it has gone. Its page ends also with a forward
/// that it is still on its way through.
#[test]
fn a_page_ends_with_the_forward_that_it_is_about_to_come_through() {
    with_page(Some("vm1"), SHOP, |pane| {
        pane.click("page-open-button");
        pane.forward(&active(&[(5173, 5173), (8080, 8080)]));
        pane.engine().show();
        let address = WebUrl::parse("http://localhost:8080/docs").unwrap();
        let by_click = true;
        pane.happens(PageEvent::Leads { address, by_click });
        pane.engine().change(PageState {
            is_loading: true,
            ..state(SHOP, "The shop")
        });
        pane.draw();
        let engine = pane.engine();
        assert_eq!(engine.versions.borrow().len(), 2);
        pane.forward(&active(&[(5173, 5173)]));
        engine.change(state("http://localhost:8080/docs", "Somebody else"));
        pane.draw();
        assert!(!Rc::ptr_eq(&pane.engine(), &engine));
        assert_eq!(pane.loaded(), [SHOP], "it is back where it was");
        assert_eq!(pane.field(), SHOP);
    });
}

/// page-panes, Page Controls (The host comes back): a page stays while its host
/// is away, and goes with its pane.
#[test]
fn a_page_outlasts_the_connection_to_its_host_but_not_its_pane() {
    with_page(Some("vm1"), SHOP, |pane| {
        pane.click("page-open-button");
        pane.forward(&active(&[(5173, 5173)]));
        let engine = pane.engine();
        let step = |pane: &mut Pane, step: &dyn Fn(&mut WindowWorkspace, SourceId)| {
            pane.step(step);
            assert!(Rc::ptr_eq(&pane.engine(), &engine));
            assert_eq!(pane.loaded(), [SHOP]);
            assert!(pane.asked().is_empty());
        };
        step(pane, &|model, host| {
            model.ui_test_reconnecting(host).unwrap()
        });
        step(pane, &|model, host| {
            model.ui_test_reached(host).unwrap();
        });
        step(pane, &|model, _| record(model, 3, SHOP));

        // The pane was closed, and another one has got its name, which can have
        // been opened again more often. In sight only a later record of the
        // same pane leads the page on.
        for (revision, is_seen) in [(1, true), (9, false)] {
            let address = format!("http://localhost:900{revision}/");
            pane.looks(is_seen);
            pane.step(|model, host| {
                model.ui_test_reconnecting(host).unwrap();
                model.ui_test_reached(host).unwrap();
                record(model, revision, &address);
            });
            assert!(Document::all().is_empty());
            pane.looks(true);
            assert!(pane.is_shown("page-unasked"));
            assert_eq!(pane.field(), address);
            pane.click("page-open-button");
            let port = 9000 + revision as u16;
            assert_eq!(pane.asked(), [(port, ForwardAction::Start)]);
            pane.forward(&active(&[(5173, 5173), (port, port)]));
            assert_eq!(pane.loaded(), [address]);
        }
    });
    with_page(None, SHOP, |pane| {
        pane.close();
        assert!(Document::all().is_empty());
    });
}

/// page-panes, Page Controls (The host comes back): a page waits for its own
/// Screen, wherever its pane has gone meanwhile, and for no other one.
#[test]
fn a_page_ends_with_its_screen_while_others_are_still_to_come() {
    with_page(Some("vm1"), SHOP, |pane| {
        pane.click("page-open-button");
        pane.forward(&active(&[(5173, 5173)]));
        assert_eq!(pane.loaded(), [SHOP]);
        let comes_back = |screens: &'static [&'static str]| {
            move |model: &mut WindowWorkspace, host| {
                model.ui_test_reconnecting(host).unwrap();
                model.ui_test_reached(host).unwrap();
                model.ui_test_host_screens(host, screens).unwrap();
            }
        };
        pane.step(comes_back(&["work", "other"]));
        assert_eq!(pane.loaded(), [SHOP], "neither has told of its panes");
        pane.step(|model, _| record_on(model, "other", 3, SHOP));
        pane.step(comes_back(&["work", "other"]));
        pane.close();
        assert_eq!(pane.loaded(), [SHOP], "its pane has moved to the other one");
        pane.step(comes_back(&["work"]));
        assert!(Document::all().is_empty());
    });
}

/// access-control, Hub Port Forwards (A page asks for another port), and
/// page-panes, Pages That Programs Open: the word for a port ends with its
/// forward, whether or not a page is left of it.
#[test]
fn a_program_has_to_ask_again_once_the_forward_of_its_port_has_ended() {
    with_page(Some("vm1"), SHOP, |pane| {
        pane.click("page-open-button");
        assert_eq!(pane.asked(), [(5173, ForwardAction::Start)]);
        pane.lists(Some("[]"));
        assert!(pane.is_shown("page-connecting"), "it is still to come");
        // It has come and gone before the window has heard of it.
        pane.forward("[]");
        assert!(pane.is_shown("page-stopped"));
        pane.step(|model, host| {
            model.ui_test_reconnecting(host).unwrap();
            model.ui_test_reached(host).unwrap();
            record(model, 3, SHOP);
        });
        assert!(pane.is_shown("page-stopped"));
        assert!(pane.asked().is_empty());
        pane.click("page-open-button");
        pane.forward(&active(&[(5173, 5174)]));
        pane.asked();
        pane.close();
        assert!(Document::all().is_empty());

        // As long as it is there, the word holds.
        pane.tells(None);
        pane.forward(&active(&[(5173, 5174)]));
        pane.open_again(SHOP);
        assert_eq!(pane.loaded(), ["http://localhost:5174/"]);
        // Another one has taken its place, or none.
        for forwards in [anew(&active(&[(5173, 5174)])), "[]".into()] {
            pane.close();
            pane.forward(&forwards);
            pane.open_again(SHOP);
            assert!(pane.is_shown("page-unasked"), "{forwards}");
            assert!(pane.asked().is_empty());
        }

        // It has come and gone, or gone and another one has come, before the
        // window has heard of it: the page is closed or nobody looks.
        for (is_closed, forwards) in [
            (true, "[]".into()),
            (false, "[]".into()),
            (true, anew(&active(&[(5173, 5174)]))),
            (false, anew(&active(&[(5173, 5174)]))),
        ] {
            pane.click("page-open-button");
            assert_eq!(pane.asked(), [(5173, ForwardAction::Start)]);
            pane.looks(false);
            if is_closed {
                pane.close();
            }
            for command in std::mem::take(&mut pane.open) {
                pane.answer(&command, None, "gone");
            }
            pane.lists(Some(&forwards));
            pane.looks(true);
            assert!(is_closed || pane.is_shown("page-stopped"), "{forwards}");
            assert!(pane.loaded().is_empty());
            pane.open_again(SHOP);
            assert!(pane.is_shown("page-unasked"), "{forwards}");
            assert!(pane.asked().is_empty());
            pane.forward("[]");
        }

        // What the user has opened counts, also where its page is gone.
        pane.click("page-open-button");
        pane.close();
        pane.forward(&active(&[(5173, 5174)]));
        pane.open_again(SHOP);
        assert_eq!(pane.loaded(), ["http://localhost:5174/"]);
    });
}

/// page-panes, Pages That Programs Open: only the opening of a page is a word
/// for pages, and it counts also while the port is forwarded for the browser.
#[test]
fn a_forward_for_the_browser_is_no_word_for_a_page() {
    for is_wanted in [false, true] {
        with_page(Some("vm1"), SHOP, |pane| {
            pane.click("page-open-browser-button");
            assert_eq!(pane.asked(), [(5173, ForwardAction::Open)]);
            if is_wanted {
                pane.click("page-open-button");
                assert!(pane.asked().is_empty(), "one is under way");
                assert!(pane.is_shown("page-connecting"));
            }
            pane.forward(&active(&[(5173, 5174)]));
            assert_eq!(pane.is_shown("page-unasked"), !is_wanted);
            assert_eq!(pane.loaded().len(), usize::from(is_wanted));
        });
    }
}

/// The user opens a page while its port gets rid of what was saved for it.
#[test]
fn a_page_gets_its_forward_after_another_action_for_its_port() {
    with_page(Some("vm1"), SHOP, |pane| {
        pane.window.update(|_, cx| {
            pane.view.update(cx, |view, cx| {
                let port = MappingKey::new("vm1", 5173).unwrap();
                view.submit_forward(ForwardRequest::forget(port), OpenOrigin::Hosts, cx)
            })
        });
        assert_eq!(pane.asked(), [(5173, ForwardAction::Forget)]);
        pane.click("page-open-button");
        assert!(pane.asked().is_empty());
        pane.forward("[]");
        assert_eq!(pane.asked(), [(5173, ForwardAction::Start)]);
        assert!(pane.is_shown("page-connecting"));
        pane.forward(&active(&[(5173, 5174)]));
        assert_eq!(pane.loaded(), ["http://localhost:5174/"]);
    });
}

/// A forward that does not come has a reason, whether the user has opened the
/// page in its pane or elsewhere. One that has come counts, though something
/// else has gone wrong with it, as soon as the window can list it.
#[test]
fn a_page_says_why_it_has_no_forward() {
    with_page(Some("vm1"), "http://localhost:3000/", |pane| {
        pane.window.update(|_, cx| {
            pane.view.update(cx, |view, cx| {
                let model = view.model.as_ref().unwrap();
                let host = model.shown_key().unwrap().source_id();
                let terminal = view.page_opener(host).unwrap();
                view.open_page(&terminal, WebUrl::parse(SHOP).unwrap(), cx);
            })
        });
        pane.open_again(SHOP);
        assert!(pane.is_shown("page-connecting"));
        let name = Some("5173 to 5174");
        for (outcome, name) in [
            (ForwardOutcome::Failed, None),
            (ForwardOutcome::Uncertain, None),
            (ForwardOutcome::Partial, name),
        ] {
            assert_eq!(pane.asked(), [(5173, ForwardAction::Start)]);
            let command = pane.open.remove(0);
            pane.ends(&command, outcome, None, name);
            for (list, how) in [
                (Some("[]"), ForwardSnapshot::ui_test_loading as fn(_) -> _),
                (None, |list| list),
            ] {
                pane.takes(list, how);
                assert_eq!(pane.is_shown("page-no-way"), name.is_none());
                assert_eq!(pane.is_shown("page-connecting"), name.is_some());
            }
            if name.is_none() {
                pane.click("page-try-button");
            }
        }
        pane.lists(Some(&active(&[(5173, 5174)])));
        assert_eq!(pane.loaded(), ["http://localhost:5174/"]);
    });
}

/// The user has opened a page through a forward that is down, and it ends.
#[test]
fn a_page_that_waits_for_a_forward_ends_with_it() {
    with_page(Some("vm1"), SHOP, |pane| {
        let way = active(&[(5173, 5174)]);
        pane.forward(&way.replace("up", "down"));
        pane.click("page-open-button");
        assert!(pane.asked().is_empty(), "it is there");
        assert!(pane.is_shown("page-connecting"));
        pane.forward("[]");
        assert!(pane.is_shown("page-stopped"));
        pane.forward(&anew(&way));
        assert!(pane.is_shown("page-stopped"));
        assert!(pane.loaded().is_empty());
    });
}

/// A service of an earlier version tells its forwards apart by their ports
/// alone.
#[test]
fn a_forward_without_a_name_is_known_by_its_ports() {
    with_page(Some("vm1"), SHOP, |pane| {
        let list = |local| {
            let named = active(&[(5173, local)]);
            let list = named.replace(&format!(r#""id":"5173 to {local}","#), "");
            assert_ne!(list, named);
            list
        };
        pane.click("page-open-button");
        pane.forward(&list(5174));
        assert_eq!(pane.loaded(), ["http://localhost:5174/"]);
        pane.open_again(SHOP);
        pane.forward(&list(5174));
        assert_eq!(pane.loaded().len(), 2);
        pane.forward(&list(6000));
        assert!(pane.is_shown("page-stopped"));
        assert!(Document::all().is_empty());
    });
}

/// page-panes, The Address Belongs To The Pane's Machine (The forward is
/// stopped): whatever a page has made of its address.
#[test]
fn a_page_whose_address_nobody_can_read_ends_with_its_forward() {
    for address in ["http://localhost:5174/#LONG", "about:blank"] {
        with_page(Some("vm1"), SHOP, |pane| {
            pane.click("page-open-button");
            pane.forward(&active(&[(5173, 5174)]));
            let address = address.replace("LONG", &"a".repeat(20_000));
            pane.engine().change(state(&address, ""));
            pane.engine().show();
            pane.draw();
            assert_eq!(Document::all().len(), 1);
            pane.forward("[]");
            assert!(Document::all().is_empty());
            assert!(pane.is_shown("page-stopped"));
        });
    }
}

/// page-panes, Page Panes: an address that no client could open.
#[test]
fn a_record_without_an_address_shows_what_it_names() {
    with_page(None, "http://localhost:99999/", |pane| {
        assert!(pane.is_shown("page-no-address"));
        assert!(Document::all().is_empty());
        pane.open_again(SHOP);
        assert!(!pane.is_shown("page-no-address"));
        assert_eq!(pane.loaded(), [SHOP]);
    });
}

/// page-panes, Pages That Programs Open (A page goes on by itself).
#[test]
fn a_page_that_goes_to_another_port_by_itself_waits_for_the_user() {
    with_page(Some("vm1"), SHOP, |pane| {
        pane.click("page-open-button");
        pane.forward(&active(&[(5173, 5173)]));
        pane.engine().change(state(SHOP, "The shop"));
        pane.asked();
        let leads = |pane: &mut Pane| {
            let address = WebUrl::parse("http://localhost:9000/login").unwrap();
            let by_click = false;
            pane.happens(PageEvent::Leads { address, by_click });
            assert!(pane.is_shown("page-unasked"));
            assert_eq!(pane.field(), "http://localhost:9000/login");
            assert!(pane.asked().is_empty());
        };
        leads(pane);
        pane.click("page-back");
        assert!(pane.is_shown("page-unasked"), "nothing was shown before");
        pane.engine().show();
        pane.choose("p1");
        assert!(!pane.has_keyboard(), "the question covers it");
        pane.click("page-back");
        assert!(!pane.is_shown("page-unasked"));
        assert!(pane.has_keyboard());
        assert_eq!(pane.field(), SHOP);
        assert!(pane.engine().steps.borrow().is_empty(), "it is still there");

        leads(pane);
        pane.click("page-open-button");
        assert_eq!(pane.asked(), [(9000, ForwardAction::Start)]);
        assert!(pane.is_shown("page-connecting"));
        // The user stays, and the shop gets another forward meanwhile.
        pane.click("page-back");
        assert_eq!(pane.field(), SHOP);
        let shop = anew(&active(&[(5173, 5173)]));
        pane.forward(&shop.replace(']', &active(&[(9000, 9001)]).replace('[', ",")));
        assert!(pane.is_shown("page-stopped"), "that was for the login");
        assert!(Document::all().is_empty());
        pane.click("page-open-button");
        assert_eq!(pane.loaded(), [SHOP]);
        let address = WebUrl::parse("http://localhost:9000/login").unwrap();
        let by_click = false;
        pane.happens(PageEvent::Leads { address, by_click });
        assert_eq!(pane.loaded(), [SHOP, "http://localhost:9001/login"]);

        // The question stays, also where the page before it ends.
        let address = WebUrl::parse("http://localhost:7000/").unwrap();
        pane.happens(PageEvent::Leads { address, by_click });
        pane.forward("[]");
        assert!(Document::all().is_empty());
        assert!(pane.is_shown("page-unasked"));
    });
}

/// page-panes, Pages That Programs Open (A login elsewhere): where a page goes
/// from there is its own affair, as in a browser.
#[test]
fn a_page_of_a_host_leads_elsewhere_and_back() {
    with_page(Some("vm1"), SHOP, |pane| {
        pane.click("page-open-button");
        pane.forward(&active(&[(5173, 5174)]));
        pane.asked();
        for (address, named) in [
            (
                "https://accounts.example.com/login",
                "https://accounts.example.com/login",
            ),
            (
                "http://localhost:5174/callback?code=1",
                "http://localhost:5173/callback?code=1",
            ),
        ] {
            pane.engine().change(state(address, ""));
            pane.engine().show();
            pane.draw();
            assert_eq!(pane.field(), named);
            let has_page = |view: &Workspace, cx: &App| {
                let page = view.pages.values().next().unwrap();
                page.shown_view(cx).is_some()
            };
            let has_page = pane.window.update(|_, cx| has_page(pane.view.read(cx), cx));
            assert!(has_page, "{address}");
            assert!(!pane.is_shown("page-unasked"), "{address} is there");
        }
        assert!(pane.asked().is_empty());
        assert_eq!(pane.loaded().len(), 1);
    });
}

/// page-panes, The Address Belongs To The Pane's Machine (A link to another
/// service of the host).
#[test]
fn a_link_to_another_port_of_the_host_gets_a_forward_of_its_own() {
    with_page(Some("vm1"), SHOP, |pane| {
        pane.click("page-open-button");
        pane.forward(&active(&[(5173, 5173)]));
        pane.engine().show();
        pane.asked();

        let address = WebUrl::parse("http://localhost:8080/docs").unwrap();
        let by_click = true;
        pane.happens(PageEvent::Leads { address, by_click });
        assert_eq!(pane.asked(), [(8080, ForwardAction::Start)]);
        // The page that it leaves can still change.
        pane.engine().change(state(SHOP, "The shop"));
        pane.draw();
        assert_eq!(pane.field(), "http://localhost:8080/docs");
        assert_eq!(pane.loaded().len(), 1);
        pane.forward(&active(&[(5173, 5173), (8080, 8081)]));
        assert_eq!(pane.loaded(), [SHOP, "http://localhost:8081/docs"]);
        // The way back is known as well.
        let site = pane.engine().site.borrow().clone().unwrap();
        for (address, back) in [
            ("http://localhost:5173/", SHOP),
            ("http://localhost:8081/docs", "http://localhost:8080/docs"),
        ] {
            assert_eq!(site.home.address(address), WebUrl::parse(back));
        }

        // Where both end, the pane names the one of its address.
        pane.engine()
            .change(state("http://localhost:8081/docs", ""));
        pane.draw();
        pane.forward("[]");
        assert!(pane.is_shown("page-stopped"));
        let stopped = pane.window.update(|_, cx| {
            let view = pane.view.read(cx);
            view.pages.values().next().unwrap().stopped
        });
        assert_eq!(stopped, Some(8080));
    });
}

/// page-panes, Waiting For The Server (Opened before the server listens).
#[test]
fn a_page_asks_a_server_that_does_not_answer_again() {
    with_page(None, SHOP, |pane| {
        pane.happens(PageEvent::Answers(false));
        assert!(pane.is_shown("page-waiting"));
        assert!(pane.engine().steps.borrow().is_empty());
        for (asked, wait) in [(1, 2), (2, 4), (3, 5), (4, 5)] {
            pane.let_wait_pass();
            pane.happens(PageEvent::Answers(false));
            assert_eq!(*pane.engine().steps.borrow(), vec![Go::Again; asked]);
            let next = pane.window.update(|_, cx| {
                let page = pane.view.read(cx).pages.values().next().unwrap();
                page.wait.unwrap().1
            });
            assert_eq!(next, Duration::from_secs(wait));
        }
        // The user does not want to wait, and once more is once.
        pane.click("page-try-button");
        pane.draw();
        assert_eq!(pane.engine().steps.borrow().len(), 5);
        // A server that takes its time is left alone.
        pane.engine().change(PageState {
            is_loading: true,
            ..state(SHOP, "")
        });
        pane.draw();
        pane.let_wait_pass();
        assert_eq!(pane.engine().steps.borrow().len(), 5);
        pane.happens(PageEvent::Answers(true));
        assert!(!pane.is_shown("page-waiting"));
        pane.draw();
        assert_eq!(pane.engine().steps.borrow().len(), 5);
    });
}

/// An address that the user enters is loaded also where the page before it has
/// ended.
#[test]
fn another_page_follows_one_that_has_failed() {
    with_page(None, SHOP, |pane| {
        pane.engine().stop("The page has ended unexpectedly.");
        pane.draw();
        assert!(pane.is_shown("page-failed"));
        pane.click("page-address");
        pane.window.simulate_input("9000");
        pane.window.simulate_keystrokes("enter");
        pane.draw();
        assert!(!pane.is_shown("page-failed"));
        assert_eq!(pane.loaded(), ["http://localhost:9000/"]);
    });
}

/// The first page is covered until it `goes_on`, and later ones are not. Each
/// has a sign that it loads, in its place or in the bar.
fn first_page(goes_on: impl Fn(&mut Pane, PageState)) {
    const COVER: &str = "web-view-cover";
    let loading = |is_loading| PageState {
        is_loading,
        ..state(SHOP, "shop")
    };
    with_page(None, SHOP, |pane| {
        assert!(pane.is_shown(COVER));
        for is_first in [true, false] {
            pane.engine().change(loading(true));
            pane.engine().show();
            pane.passes(200); // What is over sooner has no sign in the bar.
            assert_eq!(pane.is_shown(COVER), is_first);
            assert_eq!(pane.is_shown("web-view-wait"), is_first);
            assert_eq!(pane.is_shown("page-loads"), !is_first);
            goes_on(pane, loading(false));
            pane.draw();
            assert!(!pane.is_shown(COVER));
            assert!(!pane.is_shown("web-view-wait"));
            pane.engine().change(loading(false));
            pane.draw();
            assert!(!pane.is_shown("page-loads"));
        }
    });
}

#[test]
fn the_first_page_appears_once_it_has_loaded() {
    first_page(|pane, loaded| pane.engine().change(loaded));
}

#[test]
fn a_first_page_that_loads_for_long_appears_before() {
    first_page(|pane, _| pane.window.executor().advance_clock(FIRST_LOOK));
}

/// page-panes, Opening A Page: the user's own address needs no further word.
#[test]
fn the_user_enters_an_address_and_goes_there() {
    with_page(Some("vm1"), SHOP, |pane| {
        pane.click("page-address");
        assert_eq!(pane.field(), SHOP);
        // The whole address is chosen, so that another one replaces it.
        pane.window.simulate_input("9000/a");
        pane.window.update(|window, cx| {
            view_keeps_field(&pane.view, window, cx);
        });
        pane.window.simulate_keystrokes("enter");
        pane.draw();
        assert_eq!(pane.asked(), [(9000, ForwardAction::Start)]);
        assert_eq!(pane.field(), "http://localhost:9000/a");
        pane.forward(&active(&[(9000, 9000)]));
        assert_eq!(pane.loaded(), ["http://localhost:9000/a"]);

        pane.click("page-address");
        pane.window.simulate_input("half an add");
        pane.engine()
            .change(state("http://localhost:9000/next", ""));
        pane.draw();
        assert_eq!(pane.field(), "half an add", "the page has gone on");
        pane.window.update(|window, cx| {
            pane.view
                .update(cx, |view, cx| view.select("p0", window, cx))
        });
        pane.draw();
        assert_eq!(pane.field(), "http://localhost:9000/next");

        pane.click("page-address");
        pane.window.simulate_input("file:///etc/passwd");
        pane.window.simulate_keystrokes("enter");
        pane.draw();
        assert!(pane.is_shown("page-notice"));
        assert_eq!(pane.loaded().len(), 1);
    });
}

/// What asks for the usual place of the keyboard leaves the address alone.
fn view_keeps_field(
    view: &Entity<Workspace>,
    window: &mut gpui_kit::Window,
    cx: &mut gpui_kit::App,
) {
    view.update(cx, |view, cx| {
        assert!(view.page_field_has_keyboard(window, cx));
        view.focus_current(window, cx);
        assert!(view.page_field_has_keyboard(window, cx));
    });
}

/// access-control, Pages Get Nothing Of Splitty: a window that a page asks for
/// is one of the system browser.
#[test]
fn what_asks_for_a_window_opens_in_the_browser() {
    with_page(None, SHOP, |pane| {
        pane.happens(PageEvent::AsksForWindow("https://example.com/a".into()));
        assert_eq!(
            pane.window.opened_url().as_deref(),
            Some("https://example.com/a")
        );
        pane.happens(PageEvent::AsksForWindow("file:///etc/passwd".into()));
        assert_eq!(
            pane.window.opened_url().as_deref(),
            Some("https://example.com/a")
        );
        assert!(!pane.is_shown("page-notice"));
        pane.happens(PageEvent::SavesFile);
        assert!(pane.is_shown("page-notice"));
    });
}

#[test]
fn a_window_of_a_hosts_page_opens_at_the_host() {
    with_page(Some("vm1"), SHOP, |pane| {
        pane.click("page-open-button");
        pane.forward(&active(&[(5173, 5174)]));
        pane.happens(PageEvent::AsksForWindow(
            "http://localhost:5174/help".into(),
        ));
        assert_eq!(
            pane.window.opened_url().as_deref(),
            Some("http://localhost:5174/help")
        );

        // Another port of the host, through a forward.
        pane.happens(PageEvent::AsksForWindow(
            "http://localhost:8080/docs".into(),
        ));
        assert_eq!(pane.asked(), [(8080, ForwardAction::Open)]);
        let command = pane.open.pop().unwrap();
        pane.answer(&command, Some(8082), "docs");
        assert_eq!(
            pane.window.opened_url().as_deref(),
            Some("http://localhost:8082/docs")
        );
    });
}

/// access-control, Pages Get Nothing Of Splitty: the keyboard is where the user
/// has put it.
#[test]
fn a_page_has_the_keyboard_only_in_the_focused_pane() {
    with_page(None, SHOP, |pane| {
        pane.engine().show();
        pane.draw();
        assert!(!pane.has_keyboard(), "the terminal has it");
        pane.choose("p1");
        assert!(pane.has_keyboard());
        for answers in [false, true] {
            pane.happens(PageEvent::Answers(answers));
            pane.draw();
            assert_eq!(pane.has_keyboard(), answers, "nobody types into it blindly");
        }
        pane.click("page-address");
        assert!(!pane.has_keyboard());
        pane.choose("p0");
        assert!(!pane.has_keyboard());
    });
}

/// page-panes, Opening A Page (From a terminal). What the user opens needs no
/// further word.
#[test]
fn a_link_in_a_terminal_opens_in_a_pane() {
    with_page(Some("vm1"), SHOP, |pane| {
        // It covers the middle of the terminal.
        let link = format!("http://localhost:3000/{}", "a".repeat(90));
        let middle = pane.window.update(|_, cx| {
            let view = pane.view.read(cx);
            let key = view.selected_model().unwrap().pane_key("p0");
            let terminal = view.panes[&key].terminal.clone();
            terminal.update(cx, |terminal, cx| {
                let rows = format!("{link}\r\n").repeat(200);
                terminal.feed(rows.as_bytes(), false, cx);
                terminal.presentation(cx).unwrap().bounds().center()
            })
        });
        let supports = |pane: &mut Pane, are_shown| {
            pane.window.update(|_, cx| {
                pane.view.update(cx, |view, _| {
                    let model = view.model.as_mut().unwrap();
                    let host = model.shown_key().unwrap();
                    model.ui_test_pages(host.source_id(), are_shown);
                    let terminal = view.selected_model().unwrap().pane_key("p0");
                    view.presence.writes(terminal);
                })
            });
            pane.draw();
            pane.opened();
        };
        supports(pane, false);
        pane.choose_first(middle);
        assert!(pane.opened().is_empty(), "the host does not know pages");
        supports(pane, true);
        pane.choose_first(middle);
        assert_eq!(pane.opened(), [("p0".to_owned(), link)]);
        let written = pane
            .window
            .update(|_, cx| pane.view.read(cx).presence.written(Instant::now()));
        assert!(written.is_none(), "the page need not wait for that line");
        // Its port is forwarded meanwhile.
        assert_eq!(pane.asked(), [(3000, ForwardAction::Start)]);
        pane.open_again("http://localhost:3000/");
        assert!(pane.is_shown("page-connecting"));
        pane.forward(&active(&[(3000, 3001)]));
        assert_eq!(pane.loaded(), ["http://localhost:3001/"]);
        pane.choose_first(middle);
        assert_eq!(pane.opened().len(), 1);
        assert!(pane.asked().is_empty(), "it is there");
    });
}

/// page-panes, Opening A Page: an address that an agent names in its chat.
#[test]
fn an_address_in_a_chat_opens_in_a_pane() {
    with_page(None, SHOP, |pane| {
        pane.window.update(|_, cx| {
            pane.view.update(cx, |view, cx| {
                let source = view.lifecycle_token().unwrap();
                let model = view.model.as_mut().unwrap();
                let mut source_model = model.source_mut(source.source_id()).unwrap();
                source_model.observe_attached(source.connection_id(), "s-p0");
                drop(source_model);
                view.fixture_agents_menu("p0", false, cx);
            })
        });
        pane.draw();
        pane.click("agent-toggle");
        let panel = pane.window.update(|_, cx| {
            let view = pane.view.read(cx);
            view.panes.values().find_map(|p| p.agent.clone()).unwrap()
        });
        pane.window.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                panel.fixture_chat(window, cx);
                let text = "See https://example.com/. It runs at `localhost:3000/shop`.";
                panel.fixture_text("Start it", text, cx);
            })
        });
        pane.draw();
        pane.opened();
        let reply = pane.window.debug_bounds("agent-body-answer").unwrap();
        let place = reply.origin + point(px(8.), px(8.));
        pane.choose_first(place);
        let opened = ("p0".to_owned(), "http://localhost:3000/shop".to_owned());
        assert_eq!(pane.opened(), [opened], "the machine's own first");
        pane.choose_in_menu(place, "down down enter");
        let opened = ("p0".to_owned(), "https://example.com/".to_owned());
        assert_eq!(pane.opened(), [opened]);
    });
}

/// page-panes, Opening A Page: a port of the host whose Screen is in view.
#[test]
fn a_port_of_the_list_opens_in_a_pane() {
    with_page(Some("vm1"), SHOP, |pane| {
        for focused in ["p0", "p1"] {
            pane.window.update(|window, cx| {
                pane.view.update(cx, |view, cx| {
                    let model = view.model.as_mut().unwrap();
                    let host = model.shown_key().unwrap().source_id();
                    model.ui_test_port_catalog(host, &[(3000, "node")]).unwrap();
                    model
                        .ui_test_port_observation(host, &[(3000, "node")])
                        .unwrap();
                    let group = HostGroupTarget::capture(model, host).unwrap();
                    let place = PopoverAnchor::Pointer(point(px(20.), px(20.)));
                    view.select(focused, window, cx);
                    view.open_drawer_popover(PopoverKind::Ports(group), place, None, window, cx);
                })
            });
            pane.draw();
            pane.opened();
            pane.click("popover-port-3000-action-0");
            let opened = (focused.to_owned(), "http://localhost:3000/".to_owned());
            assert_eq!(pane.opened(), [opened]);
            // Nothing opens in the browser.
            assert_eq!(pane.asked(), [(3000, ForwardAction::Start)]);
            pane.forward("[]");
        }
        pane.window.update(|_, cx| {
            pane.view.update(cx, |view, _| {
                let model = view.model.as_ref().unwrap();
                let host = model.shown_key().unwrap().source_id();
                let local = model.local_source().source_token().source_id();
                assert!(view.page_opener(host).is_some());
                assert!(view.page_opener(local).is_none(), "its Screen is not shown");
                view.destination = Destination::Settings;
                assert!(view.page_opener(host).is_none(), "no Screen is shown");
            })
        });
    });
}
