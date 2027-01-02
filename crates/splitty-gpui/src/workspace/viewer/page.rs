//! A web page in a pane (`page-panes`): its bar, the user's word for what a
//! program of a host has opened, the forward that a page of a host is loaded
//! through, and the wait for a server that does not listen yet.
#[cfg(all(test, feature = "ui-test-support"))]
mod tests;

use super::*;
use crate::web_view::{Content, Go, PageEvent, Site, WebView};
use crate::workspace::{
    ports::OpenOrigin,
    working::{Later, Turning, Wait},
};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use splitty_client_core::{
    external_links::WebUrl,
    pages::{self, Home, Next, Way, Ways},
    ports::{ForwardId, ForwardRequest, MappingKey},
};

/// A server that does not answer is asked again soon at first, and then less
/// and less often.
const FIRST_WAIT: Duration = Duration::from_secs(1);
const LONGEST_WAIT: Duration = Duration::from_secs(5);
const BAR_ICON: f32 = 13.;

/// What the user has opened pages of since the app started. Pages of hosts load
/// from nowhere else, whoever opens them.
#[derive(Default)]
struct Opened {
    /// The forwards of hosts' ports. Another forward of the same port is
    /// another question.
    forwards: HashSet<ForwardId>,
    /// Servers elsewhere, each with the host whose page it was.
    sites: HashSet<(String, String)>,
}
impl Global for Opened {}

/// The forward that has been opened for a page of the user is there.
pub(in crate::workspace) fn allow_pages_through(forward: Option<&ForwardId>, cx: &mut App) {
    let opened = cx.default_global::<Opened>();
    opened.forwards.extend(forward.cloned());
}

/// The host's port that an address leads to, if it is one of the host.
fn mapping(host: &str, address: &WebUrl) -> Option<MappingKey> {
    MappingKey::new(host, pages::own_port(address)?).ok()
}

pub(in crate::workspace) struct PagePane {
    source: SourceToken,
    /// The Screen that has its pane, as far as it is known.
    screen: String,
    /// The host that `localhost` means in it; none for this computer.
    host: Option<String>,
    /// The revision and the address of the record that it has followed last.
    recorded: (u64, String),
    /// What it shows or is to show, as the pane's machine names it.
    address: WebUrl,
    /// It has to go to the address, however it came to have it.
    is_due: bool,
    /// The user has asked for that, so the pane says what has become of it.
    was_asked: bool,
    /// The host's forwards that its pages may have come through.
    ways: Ways,
    /// The host's port whose forward has ended, and with it the page.
    stopped: Option<u16>,
    view: Option<Entity<WebView>>,
    /// Since when, and for how long, a server that has not answered is left
    /// alone.
    wait: Option<(Instant, Duration)>,
    field: Entity<InputState>,
    is_editing: bool,
    /// What the page wanted and did not get.
    notice: Option<SharedString>,
    _field_events: Subscription,
    _view_events: Vec<Subscription>,
}

/// What a page pane shows.
enum Stage {
    /// This system has no engine for it.
    NoEngine,
    /// The user has not asked for it, but a program of the host.
    Unasked,
    /// The forward of this port has ended, and with it the page before.
    Stopped(u16),
    /// It is on its way to its server.
    Connecting,
    /// The way there failed.
    NoWay(String),
    Page(Entity<WebView>),
}

impl PagePane {
    fn home(&self) -> Home {
        match self.host {
            Some(_) => Home::Host(self.ways.clone()),
            None => Home::Here,
        }
    }

    /// The host's port that its address leads to, if it is one of a host.
    fn mapping(&self) -> Option<MappingKey> {
        mapping(self.host.as_deref()?, &self.address)
    }

    /// Whether its address is no port of the pane's machine.
    fn is_elsewhere(&self) -> bool {
        pages::own_port(&self.address).is_none()
    }

    /// Goes to an address, once it may.
    fn head_for(&mut self, address: WebUrl) {
        self.address = address;
        self.is_due = true;
        self.was_asked = false;
        self.stopped = None;
        self.notice = None;
    }

    /// Whether it still has the page that it is about to leave.
    fn can_stay(&self, cx: &App) -> bool {
        let has_shown = |view: &Entity<WebView>| !view.read(cx).is_starting();
        self.is_due && self.view.as_ref().is_some_and(has_shown)
    }

    fn stay(&mut self, cx: &App) {
        let view = self.view.as_ref().map(|view| view.read(cx));
        let address = view.and_then(|view| self.home().address(view.address()));
        if let Some(address) = address {
            self.address = address;
            self.is_due = false;
        }
    }

    /// Whether the page itself can be used: nothing covers it.
    fn shown_view(&self, cx: &App) -> Option<&Entity<WebView>> {
        let view = self.view.as_ref()?;
        let is_covered = self.is_due || self.wait.is_some();
        (!is_covered && view.read(cx).failure().is_none()).then_some(view)
    }
}

/// What the record of a pane says about its page.
struct Recorded {
    source: SourceToken,
    screen: String,
    host: Option<String>,
    /// Its revision and its address.
    page: (u64, String),
}

impl Workspace {
    /// Whether the host of a pane shows web pages, as this window does.
    pub(in crate::workspace) fn shows_pages(&self, pane: &TerminalToken) -> bool {
        let source = pane.source_token().source_id();
        let model = self.model_for_source(source);
        model.is_some_and(SourceWorkspace::pages_supported) && WebView::is_available()
    }

    /// Opens a web page of a pane's machine as a tab in front of the pane. The
    /// user has asked for it, so it needs no further word.
    pub(in crate::workspace) fn open_page(
        &mut self,
        pane: &TerminalToken,
        address: WebUrl,
        cx: &mut Context<Self>,
    ) {
        self.open_page_beside(pane, pane.pane_id(), address, cx);
    }

    /// The same from the terminal in use (`page_opener`), next to the document
    /// that has the keyboard instead of it, if one does.
    pub(in crate::workspace) fn open_page_in_use(
        &mut self,
        pane: &TerminalToken,
        address: WebUrl,
        cx: &mut Context<Self>,
    ) {
        let model = self.model_for_source(pane.source_token().source_id());
        let document = model.and_then(|model| {
            let screen = model.shown()?;
            let focused = screen.focused_pane()?;
            let mut panes = screen.snapshot()?.panes.values();
            let pane = panes.find(|pane| pane.id.as_str() == focused)?;
            pane.viewer.is_some().then(|| focused.to_owned())
        });
        let beside = document.as_deref().unwrap_or(pane.pane_id());
        self.open_page_beside(pane, beside, address, cx);
    }

    fn open_page_beside(
        &mut self,
        pane: &TerminalToken,
        beside: &str,
        address: WebUrl,
        cx: &mut Context<Self>,
    ) {
        let source = pane.source_token();
        let model = self.model_for_source(source.source_id());
        // The service would refuse it, and no word would be taken back.
        let Some(model) = model.filter(|_| pages::opens_in_pane(&address)) else {
            return;
        };
        let Some(screen) = model.screen_for(pane.pane_id()).map(str::to_owned) else {
            return;
        };
        let host = model.ssh_target().map(str::to_owned);
        self.allow_page(host.as_deref(), &address, cx);
        // What was typed before does not hold it back.
        self.presence.wrote();
        let command = Command::OpenPage {
            screen,
            pane: beside.to_owned(),
            address,
        };
        self.send_captured(source, command, cx);
    }

    /// The terminal in use on a host whose Screen is in view, where a page of
    /// the host can be opened.
    pub(in crate::workspace) fn page_opener(&self, host: SourceId) -> Option<TerminalToken> {
        let model = self.selected_model()?;
        let is_in_view = self.destination == Destination::Screens
            && model.source_token().source_id() == host
            && self.execution_token(host).is_some();
        let pane = model.terminal_token(model.shown()?.terminal_in_use()?)?;
        (is_in_view && self.shows_pages(&pane)).then_some(pane)
    }

    /// The forward of a host's port, as far as this window knows.
    fn forward_of(&self, port: &MappingKey) -> Option<ForwardId> {
        self.ports.snapshot.as_ref()?.id(port)
    }

    /// The user has opened a page. That counts at once, for the forward that
    /// its port has or gets now, and never later for another one.
    fn allow_page(&mut self, host: Option<&str>, address: &WebUrl, cx: &mut Context<Self>) {
        let Some(host) = host else {
            return;
        };
        let Some(port) = mapping(host, address) else {
            let site = (host.to_owned(), pages::server(address));
            cx.default_global::<Opened>().sites.insert(site);
            return;
        };
        let forward = self.forward_of(&port);
        if forward.is_some() {
            return allow_pages_through(forward.as_ref(), cx);
        }
        if let Ok(request) = ForwardRequest::start(port, None, false, None) {
            self.submit_forward(request, OpenOrigin::Pane, cx);
        }
    }

    /// Whether the user has opened a page where this one is to go.
    fn may_load(&self, page: &PagePane, cx: &App) -> bool {
        let Some(host) = &page.host else {
            return true;
        };
        let opened = cx.try_global::<Opened>();
        opened.is_some_and(|opened| match page.mapping() {
            Some(port) => {
                let forward = self.forward_of(&port);
                forward.is_some_and(|forward| opened.forwards.contains(&forward))
            }
            None => {
                let site = (host.clone(), pages::server(&page.address));
                opened.sites.contains(&site)
            }
        })
    }

    /// What the record of a pane says about its page, if it has one and is known
    /// at present.
    fn page_record(&self, key: &PaneKey) -> Option<Recorded> {
        let model = self.model_for_source(key.source_id())?;
        let screen = model.screen_for(key.pane_id())?;
        let mut panes = model.screen(screen)?.snapshot()?.panes.values();
        let pane = panes.find(|pane| pane.id.as_str() == key.pane_id())?;
        let viewer = pane.viewer.as_ref()?;
        Some(Recorded {
            source: model.source_token(),
            screen: screen.to_owned(),
            host: model.ssh_target().map(str::to_owned),
            page: (viewer.revision, viewer.source.page_address()?.to_owned()),
        })
    }

    /// Whether a page's pane is gone or shows something else. Nobody knows that
    /// while its host is away or its Screen has not come back yet.
    fn has_lost_page(&self, key: &PaneKey, page: &PagePane, is_shown: bool) -> bool {
        let Some(model) = self.model_for_source(key.source_id()) else {
            return true;
        };
        let Some(record) = self.page_record(key) else {
            let screen = model.screen(&page.screen);
            return screen.is_none_or(|screen| screen.snapshot().is_some());
        };
        // In sight a later record leads the page on. It can also be the one of
        // another pane, to which a closed one has left its name.
        page.recorded != record.page && !(is_shown && page.recorded.0 < record.page.0)
    }

    fn shown_page_panes(&self) -> Vec<PaneKey> {
        let Some(model) = self
            .selected_model()
            .filter(|_| self.destination == Destination::Screens)
        else {
            return Vec::new();
        };
        let source = model.source_token();
        if self.execution_token(source.source_id()) != Some(source) {
            return Vec::new();
        }
        let panes = model.displayed_panes().into_iter();
        panes
            .map(|pane| model.pane_key(&pane))
            .filter(|key| self.page_record(key).is_some())
            .collect()
    }

    /// Follows the records of the page panes and the forwards of their hosts,
    /// and takes each page that is in view a step further on its way.
    pub(in crate::workspace) fn sync_pages(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let shown = self.shown_page_panes();
        let known: Vec<_> = self.pages.keys().cloned().collect();
        for key in known {
            if self.has_lost_page(&key, &self.pages[&key], shown.contains(&key)) {
                self.pages.remove(&key);
                cx.notify();
                continue;
            }
            let record = self.page_record(&key);
            if let Some((page, record)) = self.pages.get_mut(&key).zip(record) {
                page.screen = record.screen;
            }
            self.end_page_without_way(&key, window, cx);
        }
        for key in shown {
            if let Some(record) = self.page_record(&key) {
                self.follow_page_record(&key, record, window, cx);
                self.advance_page(&key, window, cx);
            }
        }
    }

    /// Ends a page with the first forward that is no longer there of those that
    /// it may have come through: anything can listen at its local port from now
    /// on. An engine tells late where it is, so that does not count.
    fn end_page_without_way(&mut self, key: &PaneKey, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(forwards), Some(page)) = (&self.ports.snapshot, self.pages.get_mut(key)) else {
            return;
        };
        let Some(host) = &page.host else {
            return;
        };
        let ended = page.ways.iter().filter(|way| !forwards.keeps(host, way));
        // The pane names the one of its address, if that is among them.
        let own = pages::own_port(&page.address);
        let Some(port) = ended.map(Way::port).max_by_key(|port| Some(*port) == own) else {
            return;
        };
        if !page.is_due {
            page.is_due = true;
            page.stopped = Some(port);
        }
        page.wait = None;
        page.ways = Ways::default();
        page._view_events.clear();
        let view = page.view.take();
        if view.is_some_and(|view| view.read(cx).has_keyboard(window, cx)) {
            self.focus.focus(window, cx);
        }
        cx.notify();
    }

    fn follow_page_record(
        &mut self,
        key: &PaneKey,
        record: Recorded,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(address) = WebUrl::parse(&record.page.1) else {
            // The pane says so in its place.
            self.pages.remove(key);
            return;
        };
        if let Some(page) = self.pages.get_mut(key) {
            page.source = record.source;
            if page.recorded == record.page {
                return;
            }
        }
        // A program or the user has opened it.
        if let Some(page) = self.pages.get_mut(key) {
            page.head_for(address);
            page.recorded = record.page;
            self.show_page_address(key, window, cx);
        } else {
            let page = self.new_page(key, record, address, window, cx);
            self.pages.insert(key.clone(), page);
        }
        cx.notify();
    }

    fn new_page(
        &self,
        key: &PaneKey,
        record: Recorded,
        address: WebUrl,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> PagePane {
        let field = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Address")
                .default_value(address.as_str().to_owned())
        });
        let key = key.clone();
        PagePane {
            source: record.source,
            screen: record.screen,
            host: record.host,
            recorded: record.page,
            address,
            is_due: true,
            was_asked: false,
            ways: Ways::default(),
            stopped: None,
            view: None,
            wait: None,
            _field_events: cx.subscribe_in(
                &field,
                window,
                move |this, _, event: &InputEvent, window, cx| {
                    this.page_field_event(&key, event, window, cx)
                },
            ),
            field,
            is_editing: false,
            notice: None,
            _view_events: Vec::new(),
        }
    }

    /// Loads the page once it may and there is a way to it.
    fn advance_page(&mut self, key: &PaneKey, window: &mut Window, cx: &mut Context<Self>) {
        let Some(page) = self.pages.get(key) else {
            return;
        };
        if !page.is_due {
            return self.ask_server_again(key, cx);
        }
        let port = page.mapping();
        let is_coming = port
            .as_ref()
            .is_some_and(|port| self.ports.opens_page(port));
        let may_load = self.may_load(page, cx) && WebView::is_available();
        let forwards = self.ports.snapshot.as_ref();
        let way = port.as_ref().and_then(|port| forwards?.way(port));
        if is_coming {
            self.pages.get_mut(key).expect("looked up above").was_asked = true;
        }
        if !may_load || port.is_some() && way.is_none() || !self.notification_window_visible {
            return;
        }
        let look = self.web_look();
        let page = self.pages.get_mut(key).expect("looked up above");
        let Some(address) = (match &way {
            Some(way) => way.here(&page.address),
            None => Some(page.address.clone()),
        }) else {
            return;
        };
        if let Some(way) = way {
            page.ways.take(way);
        }
        page.is_due = false;
        page.was_asked = false;
        page.stopped = None;
        let site = Site {
            address,
            home: page.home(),
            store: page
                .host
                .clone()
                .unwrap_or_else(|| "This computer".into())
                .into(),
        };
        cx.notify();
        let running = page.view.as_ref();
        if let Some(view) = running.filter(|view| view.read(cx).failure().is_none()) {
            return view.update(cx, |view, cx| view.open(site, cx));
        }
        let view = cx.new(|cx| WebView::new(Content::Page(site), look, window, cx));
        let events = key.clone();
        let mut follows = Vec::from(running::follow(key, &view, window, cx));
        follows.push(
            cx.subscribe_in(&view, window, move |this, _, event, window, cx| {
                this.page_event(&events, event, window, cx)
            }),
        );
        page._view_events = follows;
        page.view = Some(view);
        self.settle_web_keyboard(window, cx);
    }

    /// Asks a server that has not answered once more when its time has come,
    /// and not while it takes its time for an answer.
    fn ask_server_again(&mut self, key: &PaneKey, cx: &mut Context<Self>) {
        let is_visible = self.notification_window_visible;
        let Some(page) = self.pages.get_mut(key).filter(|_| is_visible) else {
            return;
        };
        let (Some(view), Some((since, wait))) = (&page.view, &mut page.wait) else {
            return;
        };
        let view = view.read(cx);
        let now = cx.background_executor().now();
        if now.saturating_duration_since(*since) >= *wait && !view.page().is_loading {
            *since = now;
            view.go(Go::Again);
        }
    }

    /// The user wants the page that the pane is to go to.
    fn open_here(&mut self, key: &PaneKey, window: &mut Window, cx: &mut Context<Self>) {
        let Some(page) = self.pages.get_mut(key) else {
            return;
        };
        page.was_asked = true;
        let (host, address) = (page.host.clone(), page.address.clone());
        self.allow_page(host.as_deref(), &address, cx);
        self.advance_page(key, window, cx);
    }

    fn page_event(
        &mut self,
        key: &PaneKey,
        event: &PageEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(page) = self.pages.get_mut(key) else {
            return;
        };
        match event {
            PageEvent::Changed => {
                let state = page.view.as_ref().map(|view| view.read(cx).page().clone());
                let address = state.and_then(|state| page.home().address(&state.address));
                // Where it is about to go is not where it is yet.
                if let Some(address) = address.filter(|_| !page.is_due) {
                    page.address = address;
                }
                self.show_page_address(key, window, cx);
            }
            PageEvent::Answers(true) => page.wait = None,
            PageEvent::Answers(false) => {
                let next = page.wait.map(|(_, wait)| (wait * 2).min(LONGEST_WAIT));
                page.wait = Some((cx.background_executor().now(), next.unwrap_or(FIRST_WAIT)));
            }
            PageEvent::Leads { address, by_click } => {
                page.head_for(address.clone());
                self.show_page_address(key, window, cx);
                match by_click {
                    true => self.open_here(key, window, cx),
                    false => self.advance_page(key, window, cx),
                }
            }
            PageEvent::AsksForWindow(address) => match page.home().next(address) {
                Next::Load => cx.open_url(address),
                Next::Host(address) => self.browse_from(key, &address, cx),
                Next::Refuse => {}
            },
            PageEvent::SavesFile => {
                page.notice =
                    Some("Files are not saved from here. Open the page in the browser.".into())
            }
        }
        cx.notify();
    }

    /// Shows an address that a page or a document names in the system browser.
    /// `localhost` is the machine of its pane.
    pub(super) fn browse_from(&mut self, key: &PaneKey, address: &WebUrl, cx: &mut Context<Self>) {
        let Some(model) = self.model_for_source(key.source_id()) else {
            return;
        };
        let Some((host, port)) = model.ssh_target().zip(pages::own_port(address)) else {
            return cx.open_url(address.as_str());
        };
        let request = MappingKey::new(host, port)
            .and_then(|mapping| ForwardRequest::open_link(mapping, None, address.clone()));
        if let Ok(request) = request {
            self.submit_forward(request, OpenOrigin::Page(key.clone()), cx);
        }
    }

    /// Whether a pane still shows what may have asked for the browser. What the
    /// window keeps for a pane can outlast it until the next look.
    pub(in crate::workspace) fn has_page_or_document(&self, key: &PaneKey) -> bool {
        let model = self.model_for_source(key.source_id());
        model.is_some_and(|model| model.screen_for(key.pane_id()).is_some())
            && (self.pages.contains_key(key) || self.viewers.contains_key(key))
    }

    /// The title that the page of a pane gives itself.
    pub(in crate::workspace) fn page_title(&self, key: &PaneKey, cx: &App) -> Option<String> {
        let title = &self.pages.get(key)?.view.as_ref()?.read(cx).page().title;
        let title = crate::workspace::hosts::display(title.trim());
        (!title.is_empty()).then_some(title)
    }

    /// Whether the address of the focused pane's page is being written.
    pub(in crate::workspace) fn page_field_has_keyboard(&self, window: &Window, cx: &App) -> bool {
        self.focused_page()
            .is_some_and(|page| page.field.read(cx).focus_handle(cx).is_focused(window))
    }

    pub(super) fn select_address(&self, window: &mut Window, cx: &mut App) -> bool {
        let Some(page) = self.focused_page() else {
            return false;
        };
        page.field.update(cx, |field, cx| {
            field.focus(window, cx);
            field.select_all(window, cx);
        });
        true
    }

    fn focused_page(&self) -> Option<&PagePane> {
        let model = self.selected_model()?;
        self.pages.get(&model.pane_key(model.focused_pane()?))
    }

    /// The page that the focused pane shows, where it can take the keyboard.
    pub(super) fn focused_page_view(&self, cx: &App) -> Option<&Entity<WebView>> {
        self.focused_page()?.shown_view(cx)
    }

    /// Nobody types into what they do not see.
    pub(super) fn take_keyboard_from_covered_page(&self, window: &mut Window, cx: &mut App) {
        let page = self.focused_page().and_then(|page| page.view.as_ref());
        if page.is_some_and(|view| view.read(cx).has_keyboard(window, cx)) {
            self.focus.focus(window, cx);
        }
    }

    /// Lets the pages follow the theme and the zoom.
    pub(super) fn sync_page_looks(&self, look: crate::web_view::Look, cx: &mut Context<Self>) {
        for view in self.pages.values().filter_map(|page| page.view.as_ref()) {
            view.update(cx, |view, cx| view.set_look(look, cx));
        }
    }

    fn page_field_event(
        &mut self,
        key: &PaneKey,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(page) = self.pages.get_mut(key) else {
            return;
        };
        match event {
            InputEvent::Focus => {
                page.is_editing = true;
                page.field
                    .clone()
                    .update(cx, |field, cx| field.select_all(window, cx));
                self.use_pane(key, window, cx);
            }
            InputEvent::Blur => {
                page.is_editing = false;
                self.show_page_address(key, window, cx);
            }
            InputEvent::PressEnter { .. } => {
                let text = page.field.read(cx).value();
                match pages::entered(&text, &page.address) {
                    Some(address) => {
                        page.head_for(address);
                        page.is_editing = false;
                        self.show_page_address(key, window, cx);
                        self.open_here(key, window, cx);
                        self.leave_page_field(window, cx);
                    }
                    None => page.notice = Some("This is not the address of a web page.".into()),
                }
            }
            InputEvent::Change => return,
        }
        cx.notify();
    }

    /// Gives the keyboard from the address to the page.
    fn leave_page_field(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.focus_web_view(window, cx) {
            self.focus.focus(window, cx);
        }
    }

    /// Has the field name what the pane shows, unless the user is writing.
    fn show_page_address(&mut self, key: &PaneKey, window: &mut Window, cx: &mut Context<Self>) {
        let Some(page) = self.pages.get(key).filter(|page| !page.is_editing) else {
            return;
        };
        let address = page.address.as_str().to_owned();
        page.field.update(cx, |field, cx| {
            if field.value() != address.as_str() {
                field.set_value(address, window, cx);
            }
        });
    }

    fn page_stage(&self, key: &PaneKey, cx: &App) -> Option<Stage> {
        let page = self.pages.get(key)?;
        if !WebView::is_available() {
            return Some(Stage::NoEngine);
        }
        if let Some(view) = page.view.as_ref().filter(|_| !page.is_due) {
            return Some(Stage::Page(view.clone()));
        }
        let port = page.mapping();
        let is_coming = |port: &MappingKey| self.ports.opens_page(port);
        if self.may_load(page, cx) || port.as_ref().is_some_and(is_coming) {
            return Some(Stage::Connecting);
        }
        Some(match port.filter(|_| page.was_asked) {
            // Without a reason it has come and has ended again.
            Some(port) => match self.ports.failure(&port) {
                Some(why) => Stage::NoWay(why),
                None => Stage::Stopped(port.remote()),
            },
            None => page.stopped.map_or(Stage::Unasked, Stage::Stopped),
        })
    }

    /// A page pane's body: its bar and the page, or why there is none.
    pub(super) fn render_page(&self, key: &PaneKey, cx: &mut Context<Self>) -> AnyElement {
        let colors = &self.appearance;
        let (Some(page), Some(stage)) = (self.pages.get(key), self.page_stage(key, cx)) else {
            let record = self.page_record(key);
            let address = record.map(|record| record.page.1);
            let address = address.filter(|address| WebUrl::parse(address).is_none());
            let message = address.map(|address| {
                let address = crate::workspace::hosts::display(&address);
                let lines = vec![
                    "This is not the address of a web page:".into(),
                    address.into(),
                ];
                self.page_message(key, "page-no-address", lines, &[], cx)
            });
            return div()
                .size_full()
                .bg(colors.surface_bg())
                .children(message)
                .into_any_element();
        };
        let host = page.host.as_deref().unwrap_or("This computer");
        let host = crate::workspace::hosts::display(host);
        let address = crate::workspace::hosts::display(page.address.as_str());
        let server = pages::server(&page.address);
        let body = match stage {
            Stage::NoEngine => self.page_message(
                key,
                "page-no-engine",
                vec!["Web pages open in the browser on this system.".into()],
                &[PageAction::Browse],
                cx,
            ),
            Stage::Unasked => self.page_message(
                key,
                "page-unasked",
                {
                    let mut lines: Vec<SharedString> = vec![
                        format!("A program on {host} wants to show this page:").into(),
                        address.into(),
                    ];
                    let elsewhere = "This computer loads it, without the logins of your browser.";
                    lines.extend(page.is_elsewhere().then(|| elsewhere.into()));
                    lines
                },
                &[PageAction::Open, PageAction::Browse],
                cx,
            ),
            Stage::Stopped(port) => self.page_message(
                key,
                "page-stopped",
                vec![format!("The forward of port {port} of {host} has ended.").into()],
                &[PageAction::Open],
                cx,
            ),
            Stage::Connecting => {
                let wait = Wait(match page.is_elsewhere() {
                    true => format!("Connecting to {server}…").into(),
                    false => format!("Connecting to {server} on {host}…").into(),
                });
                let place = div().debug_selector(|| "page-connecting".into());
                let place = place.relative().size_full().child(wait);
                place.into_any_element()
            }
            Stage::NoWay(why) => self.page_message(
                key,
                "page-no-way",
                vec![format!("{host} cannot be reached for this page: {why}").into()],
                &[PageAction::Again],
                cx,
            ),
            Stage::Page(view) => {
                if let Some(failure) = view.read(cx).failure() {
                    self.page_message(
                        key,
                        "page-failed",
                        vec![failure],
                        &[PageAction::Restart, PageAction::Browse],
                        cx,
                    )
                } else {
                    let is_waiting = page.wait.is_some();
                    let shown = if is_waiting {
                        view.into_any_element()
                    } else {
                        running::started(&view, "Loading the page…", cx)
                    };
                    div()
                        .relative()
                        .size_full()
                        .child(shown)
                        .when(is_waiting, |place| {
                            let message = self.page_message(
                                key,
                                "page-waiting",
                                vec![
                                    format!("{server} does not answer.").into(),
                                    "The page appears as soon as it does.".into(),
                                ],
                                &[PageAction::Again, PageAction::Browse],
                                cx,
                            );
                            place.child(
                                div()
                                    .absolute()
                                    .inset_0()
                                    .occlude()
                                    .bg(rgb(colors.surface))
                                    .child(message),
                            )
                        })
                        .into_any_element()
                }
            }
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .min_h_0()
            .bg(colors.surface_bg())
            .child(self.render_page_bar(key, page, cx))
            .children(self.find_strip(key, cx))
            .children(page.notice.clone().map(|notice| {
                div()
                    .debug_selector(|| "page-notice".into())
                    .flex_none()
                    .px(chrome_rems(10.))
                    .py(chrome_rems(4.))
                    .text_size(chrome_rems(11.))
                    .text_color(rgb(colors.warning))
                    .child(notice)
            }))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .overflow_hidden()
                    .child(body),
            )
            .into_any_element()
    }

    fn render_page_bar(
        &self,
        key: &PaneKey,
        page: &PagePane,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let colors = &self.appearance;
        let view = page.view.as_ref().map(|view| view.read(cx));
        let is_starting = view.is_some_and(WebView::is_starting);
        let state = view.map(|view| view.page().clone()).unwrap_or_default();
        let has_page = page.shown_view(cx).is_some();
        let button = |name: &'static str,
                      label: &'static str,
                      icon: IconName,
                      is_enabled: bool,
                      action: PageAction| {
            let key = key.clone();
            Button::new(SharedString::from(format!("{name}-{key}")))
                .focus_ring(focus_visible(cx))
                .accessibility_label(label)
                .tooltip(label)
                .child(Icon::new(icon).size(chrome_rems(BAR_ICON)))
                .ghost()
                .compact()
                .xsmall()
                .disabled(!is_enabled)
                .debug_selector(move || name.to_owned())
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.page_action(&key, action, window, cx)
                }))
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(chrome_rems(4.))
            .h(chrome_rems(HEADER_HEIGHT))
            .px(chrome_rems(6.))
            .edged_subtle(colors, Relief::Etched, Sides::BOTTOM)
            .text_size(chrome_rems(11.))
            .child(button(
                "page-back",
                "Back",
                IconName::ArrowLeft,
                has_page && state.can_go_back || page.can_stay(cx),
                PageAction::Go(Go::Back),
            ))
            .child(button(
                "page-forward",
                "Forward",
                IconName::ArrowRight,
                has_page && state.can_go_forward,
                PageAction::Go(Go::Forward),
            ))
            .child(button(
                "page-again",
                "Load again",
                IconName::RotateCw,
                page.view.is_some() && !page.is_due,
                PageAction::Again,
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .debug_selector(|| "page-address".into())
                    .child(
                        Input::new(&page.field)
                            .appearance(false)
                            .bordered(false)
                            .p_0()
                            .text_size(chrome_rems(11.))
                            .text_color(rgb(if state.is_loading {
                                colors.muted
                            } else {
                                colors.secondary
                            })),
                    ),
            )
            .when(state.is_loading && !is_starting && has_page, |bar| {
                bar.child(Later {
                    id: "page-loads",
                    what: div()
                        .debug_selector(|| "page-loads".into())
                        .child(Turning {
                            size: px(BAR_ICON),
                            color: rgb(colors.muted).into(),
                        })
                        .into_any_element(),
                })
            })
            .child(button(
                "page-browse",
                "Open in browser",
                IconName::ExternalLink,
                true,
                PageAction::Browse,
            ))
    }

    /// Some lines in place of the page, and what the user can do.
    fn page_message(
        &self,
        key: &PaneKey,
        name: &'static str,
        lines: Vec<SharedString>,
        actions: &[PageAction],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = &self.appearance;
        let actions = actions.iter().map(|action| {
            let (key, action) = (key.clone(), *action);
            let (name, label) = action.name();
            div()
                .id(SharedString::from(format!("{name}-{key}")))
                .debug_selector(move || format!("{name}-button"))
                .px(chrome_rems(8.))
                .py(chrome_rems(4.))
                .rounded(chrome_rems(colors.corner(4.)))
                .edged(colors, Relief::Raised)
                .cursor_pointer()
                .hover(|style| style.bg(rgba(colors.hover_overlay)))
                .child(label)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.page_action(&key, action, window, cx)
                }))
        });
        div()
            .debug_selector(move || name.into())
            .p(chrome_rems(14.))
            .flex()
            .flex_col()
            .gap(chrome_rems(8.))
            .text_size(chrome_rems(12.))
            .text_color(rgb(colors.secondary))
            .children(lines)
            .child(div().flex().gap(chrome_rems(8.)).children(actions))
            .into_any_element()
    }

    fn page_action(
        &mut self,
        key: &PaneKey,
        action: PageAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(page) = self.pages.get_mut(key) else {
            return;
        };
        page.notice = None;
        match action {
            PageAction::Open => self.open_here(key, window, cx),
            PageAction::Browse => {
                let address = page.address.clone();
                self.browse_from(key, &address, cx);
            }
            PageAction::Go(Go::Back) if page.can_stay(cx) => {
                page.stay(cx);
                self.show_page_address(key, window, cx);
            }
            PageAction::Go(to) => {
                if let Some(view) = &page.view {
                    view.read(cx).go(to);
                }
            }
            PageAction::Again if page.is_due => self.open_here(key, window, cx),
            PageAction::Again => {
                if let Some(view) = &page.view {
                    if let Some(wait) = &mut page.wait {
                        *wait = (cx.background_executor().now(), FIRST_WAIT);
                    }
                    view.read(cx).go(Go::Again);
                }
                self.advance_page(key, window, cx);
            }
            PageAction::Restart => {
                if let Some(view) = page.view.clone() {
                    view.update(cx, |view, cx| view.restart(window, cx));
                }
            }
        }
        // The click has taken the keyboard from whoever had it.
        self.focus_current(window, cx);
        cx.notify();
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum PageAction {
    Open,
    Browse,
    Go(Go),
    Again,
    Restart,
}

impl PageAction {
    fn name(self) -> (&'static str, &'static str) {
        match self {
            Self::Open => ("page-open", "Open page"),
            Self::Browse => ("page-open-browser", "Open in browser"),
            Self::Go(_) | Self::Again => ("page-try", "Try again"),
            Self::Restart => ("page-restart", "Load again"),
        }
    }
}
