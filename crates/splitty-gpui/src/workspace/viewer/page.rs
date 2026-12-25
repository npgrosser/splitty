//! A web page in a pane (`page-panes`): its bar, the user's word for what a
//! program of a host has opened, the forward that a page of a host is loaded
//! through, and the wait for a server that does not listen yet.
#[cfg(all(test, feature = "ui-test-support"))]
mod tests;

use super::*;
use crate::web_view::{Content, Go, PageEvent, Site, WebView};
use crate::workspace::ports::OpenOrigin;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use splitty_client_core::{
    external_links::WebUrl,
    pages::{self, Home, Next, Way},
    ports::{ForwardRequest, MappingKey},
};

/// A server that does not answer is asked again soon at first, and then less
/// and less often.
const FIRST_WAIT: Duration = Duration::from_secs(1);
const LONGEST_WAIT: Duration = Duration::from_secs(5);
const BAR_ICON: f32 = 13.;

/// The servers of hosts whose pages the user has opened since the app started,
/// each with its host.
#[derive(Default)]
struct Welcome(HashSet<(String, String)>);
impl Global for Welcome {}

fn welcome(host: &str, address: &WebUrl, cx: &mut App) {
    let server = (host.to_owned(), pages::server(address));
    cx.default_global::<Welcome>().0.insert(server);
}

pub(in crate::workspace) struct PagePane {
    source: SourceToken,
    /// The host that `localhost` means in it; none for this computer.
    host: Option<String>,
    /// The record's revision that it has followed last.
    revision: u64,
    /// What it shows or is to show, as the pane's machine names it.
    address: WebUrl,
    /// It has to go to the address, however it came to have it.
    is_due: bool,
    /// The host's forwards that its pages were loaded through, the latest last.
    ways: Vec<Way>,
    /// The connection to the host that was asked for a forward last, and the
    /// forward. The answer stands with the forward.
    asked: Option<(SourceToken, MappingKey)>,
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
    /// A program of the host has opened it, and the user has not asked for it.
    Unasked,
    /// It is on its way to the host's port.
    Connecting(u16),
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
        MappingKey::new(self.host.as_deref()?, pages::own_port(&self.address)?).ok()
    }

    fn is_welcome(&self, cx: &App) -> bool {
        let Some(host) = &self.host else {
            return true;
        };
        let server = (host.clone(), pages::server(&self.address));
        cx.try_global::<Welcome>()
            .is_some_and(|known| known.0.contains(&server))
    }

    /// Goes to an address that the user has asked for.
    fn go_to(&mut self, address: WebUrl, cx: &mut App) {
        if let Some(host) = &self.host {
            welcome(host, &address, cx);
        }
        self.address = address;
        self.is_due = true;
        self.asked = None;
        self.notice = None;
    }

    /// Whether the page itself can be used: nothing covers it.
    fn shown_view(&self, cx: &App) -> Option<&Entity<WebView>> {
        let view = self.view.as_ref()?;
        (self.wait.is_none() && view.read(cx).failure().is_none()).then_some(view)
    }
}

/// A page of the shown Screen as its record has it.
struct Recorded {
    key: PaneKey,
    source: SourceToken,
    host: Option<String>,
    address: WebUrl,
    revision: u64,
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
        let source = pane.source_token();
        let Some(model) = self.model_for_source(source.source_id()) else {
            return;
        };
        let Some(screen) = model.screen_for(pane.pane_id()).map(str::to_owned) else {
            return;
        };
        if let Some(host) = model.target().map(str::to_owned) {
            welcome(&host, &address, cx);
        }
        // What was typed before does not hold it back.
        self.presence.wrote();
        let command = Command::OpenPage {
            screen,
            pane: pane.pane_id().to_owned(),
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

    fn shown_pages(&self) -> Vec<Recorded> {
        let Some(model) = self
            .selected_model()
            .filter(|_| self.destination == Destination::Screens)
        else {
            return Vec::new();
        };
        let source = model.source_token();
        let is_ready = self.execution_token(source.source_id()) == Some(source);
        let Some(screen) = model.snapshot().filter(|_| is_ready) else {
            return Vec::new();
        };
        let host = model.target().map(str::to_owned);
        let shown = model.displayed_panes().into_iter().filter_map(|pane| {
            let viewer = screen.panes.values().find(|it| it.id.as_str() == pane)?;
            let viewer = viewer.viewer.as_ref()?;
            Some(Recorded {
                key: model.pane_key(&pane),
                source,
                host: host.clone(),
                address: WebUrl::parse(viewer.source.page_address()?)?,
                revision: viewer.revision,
            })
        });
        shown.collect()
    }

    /// Follows the records of the shown pages, and takes each of them a step
    /// further on its way.
    pub(in crate::workspace) fn sync_pages(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A page stays while its host is away, and goes with its pane.
        let gone: Vec<_> = self
            .pages
            .keys()
            .filter(|key| {
                self.model_for_source(key.source_id()).is_none_or(|model| {
                    model.screen_for(key.pane_id()).is_none()
                        && self.execution_token(key.source_id()).is_some()
                })
            })
            .cloned()
            .collect();
        for key in gone {
            self.pages.remove(&key);
        }
        for recorded in self.shown_pages() {
            let key = recorded.key.clone();
            if !self.pages.contains_key(&key) {
                let page = self.new_page(&recorded, window, cx);
                self.pages.insert(key.clone(), page);
                cx.notify();
            }
            let page = self.pages.get_mut(&key).expect("inserted above");
            page.source = recorded.source;
            if recorded.revision > page.revision {
                // A program or the user has opened it again.
                page.revision = recorded.revision;
                page.address = recorded.address;
                page.is_due = true;
                page.asked = None;
                self.show_page_address(&key, window, cx);
                cx.notify();
            }
            self.advance_page(&key, window, cx);
        }
    }

    fn new_page(
        &self,
        recorded: &Recorded,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> PagePane {
        let address = recorded.address.clone();
        let field = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Address")
                .default_value(address.as_str().to_owned())
        });
        let key = recorded.key.clone();
        PagePane {
            source: recorded.source,
            host: recorded.host.clone(),
            revision: recorded.revision,
            address,
            is_due: true,
            ways: Vec::new(),
            asked: None,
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

    /// Loads the page once there is a way to its server, or asks for one.
    fn advance_page(&mut self, key: &PaneKey, window: &mut Window, cx: &mut Context<Self>) {
        let Some(page) = self.pages.get(key) else {
            return;
        };
        if !page.is_welcome(cx) || !WebView::is_available() {
            return;
        }
        let is_waiting = page.wait.is_some();
        let is_time = page
            .wait
            .is_some_and(|(since, wait)| since.elapsed() >= wait);
        let mapping = page.mapping();
        let way = mapping
            .as_ref()
            .and_then(|mapping| self.ports.snapshot.as_ref()?.way(mapping));
        // Another way to the same port, while the page is there.
        let is_moved = way.as_ref().is_some_and(|way| {
            let used = page
                .ways
                .iter()
                .rev()
                .find(|used| used.port() == way.port());
            used != Some(way)
        });
        if !(page.is_due || is_moved || is_waiting && is_time) {
            return;
        }
        if let (Some(mapping), None) = (mapping, &way) {
            self.ask_for_way(key, mapping, cx);
            return;
        }
        if !self.notification_window_visible {
            return;
        }
        let look = self.web_look();
        let page = self.pages.get_mut(key).expect("looked up above");
        if !page.is_due && !is_moved {
            // The same server once more.
            if let (Some(view), Some((since, wait))) = (&page.view, &mut page.wait) {
                *since = Instant::now();
                *wait = (*wait * 2).min(LONGEST_WAIT);
                view.read(cx).go(Go::Again);
            }
            return;
        }
        let Some(address) = (match &way {
            Some(way) => way.here(&page.address),
            None => Some(page.address.clone()),
        }) else {
            return;
        };
        page.ways.extend(way.filter(|_| is_moved));
        page.is_due = false;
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
        if let Some(view) = &page.view {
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

    /// Asks for the forward of a host's port, once for each connection to the
    /// host and each time that the user wants it.
    fn ask_for_way(&mut self, key: &PaneKey, mapping: MappingKey, cx: &mut Context<Self>) {
        let Some(page) = self.pages.get_mut(key) else {
            return;
        };
        let asked = Some((page.source, mapping.clone()));
        if page.asked == asked || !self.ports.can_manage() || self.ports.snapshot.is_none() {
            return;
        }
        page.asked = asked;
        if let Ok(request) = ForwardRequest::start(mapping, None, false, None) {
            // It opens nothing in the browser, so nothing is to say about that.
            self.submit_forward(request, OpenOrigin::Hosts, cx);
        }
        cx.notify();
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
                if page.wait.is_none() {
                    page.wait = Some((Instant::now(), FIRST_WAIT));
                }
                // The way may have ended meanwhile.
                page.asked = None;
            }
            // The user has opened this host's page, and it leads on.
            PageEvent::Leads(address) => {
                page.go_to(address.clone(), cx);
                self.show_page_address(key, window, cx);
                self.advance_page(key, window, cx);
            }
            PageEvent::AsksForWindow(address) => match page.home().next(address) {
                Next::Load => cx.open_url(address),
                Next::Host(address) => self.browse(key, &address, cx),
                Next::Refuse => {}
            },
            PageEvent::SavesFile => {
                page.notice =
                    Some("Files are not saved from here. Open the page in the browser.".into())
            }
        }
        cx.notify();
    }

    /// Shows an address of the pane's machine in the system browser.
    fn browse(&mut self, key: &PaneKey, address: &WebUrl, cx: &mut Context<Self>) {
        let Some(page) = self.pages.get(key) else {
            return;
        };
        let host = page.host.as_deref();
        let Some((host, port)) = host.zip(pages::own_port(address)) else {
            return cx.open_url(address.as_str());
        };
        let request = MappingKey::new(host, port)
            .and_then(|mapping| ForwardRequest::open_link(mapping, None, address.clone()));
        if let Ok(request) = request {
            self.submit_forward(request, OpenOrigin::Page(key.clone()), cx);
        }
    }

    pub(in crate::workspace) fn has_page(&self, key: &PaneKey) -> bool {
        self.pages.contains_key(key)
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

    fn focused_page(&self) -> Option<&PagePane> {
        let model = self.selected_model()?;
        self.pages.get(&model.pane_key(model.focused_pane()?))
    }

    /// The page that the focused pane shows, where it can take the keyboard.
    pub(super) fn focused_page_view(&self, cx: &App) -> Option<&Entity<WebView>> {
        self.focused_page()?.shown_view(cx)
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
                        page.go_to(address, cx);
                        page.is_editing = false;
                        self.show_page_address(key, window, cx);
                        self.advance_page(key, window, cx);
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
        if !page.is_welcome(cx) {
            return Some(Stage::Unasked);
        }
        let asked = page.asked.as_ref().map(|(_, mapping)| mapping);
        let failure = asked.and_then(|mapping| self.ports.failure(mapping));
        if page.is_due || page.view.is_none() || failure.is_some() && page.wait.is_some() {
            if let Some(failure) = failure {
                return Some(Stage::NoWay(failure));
            }
            let port = pages::own_port(&page.address).unwrap_or_default();
            return Some(Stage::Connecting(port));
        }
        page.view.clone().map(Stage::Page)
    }

    /// A page pane's body: its bar and the page, or why there is none.
    pub(super) fn render_page(&self, key: &PaneKey, cx: &mut Context<Self>) -> AnyElement {
        let colors = &self.appearance;
        let (Some(page), Some(stage)) = (self.pages.get(key), self.page_stage(key, cx)) else {
            return div().size_full().bg(colors.surface_bg()).into_any_element();
        };
        let host = page.host.as_deref().unwrap_or("This computer");
        let host = crate::workspace::hosts::display(host);
        let address = crate::workspace::hosts::display(page.address.as_str());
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
                vec![
                    format!("A program on {host} wants to show this page:").into(),
                    address.into(),
                ],
                &[PageAction::Open, PageAction::Browse],
                cx,
            ),
            Stage::Connecting(port) => self.page_message(
                key,
                "page-connecting",
                vec![format!("Connecting to port {port} of {host}…").into()],
                &[],
                cx,
            ),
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
                    let server = pages::server(&page.address);
                    let is_waiting = page.wait.is_some();
                    div()
                        .relative()
                        .size_full()
                        .child(view)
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
        let state = page.view.as_ref().map(|view| view.read(cx).page().clone());
        let state = state.unwrap_or_default();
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
                has_page && state.can_go_back,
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
                page.view.is_some(),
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
            PageAction::Open => {
                page.go_to(page.address.clone(), cx);
                self.advance_page(key, window, cx);
            }
            PageAction::Browse => {
                let address = page.address.clone();
                self.browse(key, &address, cx);
            }
            PageAction::Go(to) => {
                if let Some(view) = &page.view {
                    view.read(cx).go(to);
                }
            }
            PageAction::Again => {
                page.asked = None;
                match (&page.view, page.wait) {
                    (Some(_), Some(_)) => page.wait = Some((Instant::now(), Duration::ZERO)),
                    (Some(view), None) if !page.is_due => view.read(cx).go(Go::Again),
                    _ => page.is_due = true,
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
