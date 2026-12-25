//! A development server's page in the system's own web engine. It loads, reloads
//! itself and stays logged in, for each host apart, and it does not get what the
//! app has to refuse.
use super::{
    comes_to,
    web_view::{Content, Go, PageEvent, Site, WebView},
    LIGHT,
};
use gpui_kit::{px, size, AppContext, AsyncApp, WindowBounds, WindowHandle, WindowOptions};
use serde_json::json;
use splitty_client_core::{
    external_links::WebUrl,
    pages::{Home, Way, Ways},
};
use std::{
    cell::RefCell,
    io::{Read, Write},
    net::{Ipv4Addr, TcpListener, TcpStream},
    rc::Rc,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tungstenite::{Message, WebSocket};

const PAGE: &str = include_str!("page.html");

/// Serves one page, and tells it over a WebSocket what to run.
#[derive(Clone, Default)]
struct Server {
    port: u16,
    version: Arc<Mutex<u32>>,
    live: Arc<Mutex<Vec<WebSocket<TcpStream>>>>,
    /// Whether it takes what it is asked for and says nothing.
    is_silent: Arc<Mutex<bool>>,
    /// The paths that it was asked for.
    asked: Arc<Mutex<Vec<String>>>,
}

impl Server {
    /// Listens at `port`, or at one that is free.
    fn start(port: u16) -> Self {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).unwrap();
        let this = Self {
            port: listener.local_addr().unwrap().port(),
            version: Arc::new(Mutex::new(1)),
            ..Default::default()
        };
        let server = this.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let server = server.clone();
                std::thread::spawn(move || server.serve(stream));
            }
        });
        this
    }

    fn serve(&self, mut stream: TcpStream) -> std::io::Result<()> {
        let mut head = [0; 8192];
        let head = loop {
            let length = stream.peek(&mut head)?;
            let head = String::from_utf8_lossy(&head[..length]);
            if length == 0 || head.contains("\r\n\r\n") {
                break head.into_owned();
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        let path = head.split(' ').nth(1).unwrap_or_default().to_owned();
        self.asked.lock().unwrap().push(path.clone());
        if *self.is_silent.lock().unwrap() {
            std::thread::sleep(Duration::from_secs(60));
            return Ok(());
        }
        if path == "/live" {
            let live = tungstenite::accept(stream).map_err(std::io::Error::other)?;
            self.live.lock().unwrap().push(live);
            return Ok(());
        }
        let (status, field) = match path.as_str() {
            "/login" => (
                "302 Found",
                "Location: /\r\nSet-Cookie: login=yes; Max-Age=600; Path=/",
            ),
            "/file" => ("200 OK", "Content-Disposition: attachment; filename=a.html"),
            path if path.starts_with("/to/") => {
                let port = path.trim_start_matches("/to/").to_owned();
                stream.read_exact(&mut vec![0; head.len()])?;
                return write!(
                    stream,
                    "HTTP/1.1 302 Found\r\nLocation: http://localhost:{port}/docs\r\n\
                     Content-Length: 0\r\nConnection: close\r\n\r\n"
                );
            }
            _ => ("200 OK", "Cache-Control: no-store"),
        };
        let page = PAGE.replace("VERSION", &self.version.lock().unwrap().to_string());
        let length = page.len();
        // What has only been looked at is still to be read.
        stream.read_exact(&mut vec![0; head.len()])?;
        write!(
            stream,
            "HTTP/1.1 {status}\r\n{field}\r\nContent-Type: text/html\r\n\
             Content-Length: {length}\r\nConnection: close\r\n\r\n{page}"
        )
    }

    fn address(&self, path: &str) -> WebUrl {
        WebUrl::parse(&format!("http://localhost:{}{path}", self.port)).unwrap()
    }

    /// Has its page run `script`.
    fn tell(&self, script: &str) {
        for live in self.live.lock().unwrap().iter_mut() {
            let _ = live.send(Message::text(script));
        }
    }
}

struct Page {
    site: Site,
    window: WindowHandle<WebView>,
    events: Rc<RefCell<Vec<PageEvent>>>,
}

impl Page {
    async fn open(address: WebUrl, home: Home, store: &str, cx: &AsyncApp) -> Result<Self, String> {
        let events = Rc::<RefCell<Vec<PageEvent>>>::default();
        let heard = events.clone();
        let site = Site {
            address,
            home,
            store: store.to_owned().into(),
        };
        let shown = site.clone();
        let window = cx.update(|cx| {
            let bounds = WindowBounds::centered(None, size(px(500.), px(400.)), cx);
            let options = WindowOptions {
                window_bounds: Some(bounds),
                ..Default::default()
            };
            cx.open_window(options, move |window, cx| {
                let view = cx.new(|cx| WebView::new(Content::Page(shown), LIGHT, window, cx));
                cx.subscribe(&view, move |_, event: &PageEvent, _| {
                    heard.borrow_mut().push(event.clone())
                })
                .detach();
                view
            })
        });
        let window = window
            .await
            .map_err(|error| format!("no window: {error}"))?;
        Ok(Self {
            site,
            window,
            events,
        })
    }

    async fn until(
        &self,
        cx: &mut AsyncApp,
        what: &str,
        is_so: impl Fn(&WebView, &[PageEvent]) -> bool,
    ) -> Result<(), String> {
        let start = Instant::now();
        loop {
            let (is_done, state) = self
                .window
                .update(cx, |view, _, _| {
                    let failure = view.failure();
                    let is_done = is_so(view, &self.events.borrow());
                    (is_done, format!("{:?}, {failure:?}", view.page()))
                })
                .map_err(|error| error.to_string())?;
            if is_done {
                return Ok(());
            }
            if start.elapsed() > Duration::from_secs(15) {
                let events = self.events.borrow();
                return Err(format!("a page: not {what}: {state}, {events:?}"));
            }
            cx.background_executor()
                .timer(Duration::from_millis(50))
                .await;
        }
    }

    async fn is_at(&self, cx: &mut AsyncApp, address: &WebUrl) -> Result<(), String> {
        self.until(cx, address.as_str(), |view, _| {
            view.page().address == address.as_str()
        })
        .await
    }

    async fn hears(&self, cx: &mut AsyncApp, event: PageEvent) -> Result<(), String> {
        let what = format!("{event:?}");
        self.until(cx, &what, |_, events| events.contains(&event))
            .await
    }

    /// It does not say for ever that it loads what it was refused.
    async fn rests(&self, cx: &mut AsyncApp) -> Result<(), String> {
        self.until(cx, "at rest", |view, _| !view.page().is_loading)
            .await
    }

    fn go(&self, cx: &mut AsyncApp, to: Go) {
        let _ = self.window.update(cx, |view, _, _| view.go(to));
    }

    fn close(self, cx: &mut AsyncApp) {
        let _ = self
            .window
            .update(cx, |_, window, _| window.remove_window());
    }
}

/// Notes all that is `wrong`, and fails where it cannot go on.
pub async fn check(cx: &mut AsyncApp, wrong: &mut Vec<String>) -> Result<(), String> {
    let shop = Server::start(0);
    let page = Page::open(shop.address("/"), Home::Here, "test one", cx).await?;
    comes_to(
        &page.window,
        cx,
        &json!({"version": 1, "live": true, "done": true, "got": []}),
    )
    .await?;
    let _ = page.window.update(cx, |view, _, _| {
        println!("a page got nothing: {}", view.title());
    });
    // Its own script loads it again.
    *shop.version.lock().unwrap() = 2;
    shop.tell("location.reload()");
    wrong.extend(
        comes_to(&page.window, cx, &json!({"version": 2, "live": true}))
            .await
            .err(),
    );

    // A login lasts, and is one of its host alone.
    shop.tell("location.href = '/login'");
    let login = json!({"login": "login=yes", "live": true});
    wrong.extend(comes_to(&page.window, cx, &login).await.err());
    for (store, login) in [("test one", "login=yes"), ("test two", "")] {
        let other = Server::start(0);
        let page = Page::open(other.address("/"), Home::Here, store, cx).await?;
        let state = json!({"version": 1, "live": true, "login": login});
        wrong.extend(comes_to(&page.window, cx, &state).await.err());
        page.close(cx);
    }

    // It changes its address without loading anything.
    shop.tell("history.pushState(null, '', '/cart')");
    let cart = shop.address("/cart");
    wrong.extend(page.is_at(cx, &cart).await.err());
    // The user goes to another address and back.
    let orders = shop.address("/orders");
    let site = Site {
        address: orders.clone(),
        ..page.site.clone()
    };
    let _ = page.window.update(cx, |view, _, cx| view.open(site, cx));
    wrong.extend(page.is_at(cx, &orders).await.err());
    let is_loaded = |view: &WebView, _: &[PageEvent]| view.page().can_go_back;
    wrong.extend(page.until(cx, "a way back", is_loaded).await.err());
    page.go(cx, Go::Back);
    wrong.extend(page.is_at(cx, &cart).await.err());
    let is_back = |view: &WebView, _: &[PageEvent]| view.page().can_go_forward;
    wrong.extend(page.until(cx, "a way forward", is_back).await.err());
    let live = json!({"version": 2, "live": true});
    wrong.extend(comes_to(&page.window, cx, &live).await.err());

    // What leaves the page is refused, and the page stays.
    for script in [
        "location.href = 'mailto:someone@example.com'",
        "location.href = 'file:///etc/passwd'",
        "location.href = '/file'",
    ] {
        shop.tell(script);
        cx.background_executor()
            .timer(Duration::from_millis(500))
            .await;
    }
    wrong.extend(page.hears(cx, PageEvent::SavesFile).await.err());
    wrong.extend(page.rests(cx).await.err());
    shop.tell("report.stays = true; say()");
    let stays = json!({"version": 2, "stays": true});
    wrong.extend(comes_to(&page.window, cx, &stays).await.err());
    let is_window = |event: &PageEvent| matches!(event, PageEvent::AsksForWindow(_));
    let has_window = shop.asked.lock().unwrap().iter().any(|it| it == "/window");
    if has_window || page.events.borrow().iter().any(is_window) {
        wrong.push("a page may open a window by itself".into());
    }
    page.close(cx);

    // A server that says nothing at first can be asked again.
    let slow = Server::start(0);
    *slow.is_silent.lock().unwrap() = true;
    let page = Page::open(slow.address("/"), Home::Here, "test one", cx).await?;
    let start = Instant::now();
    while slow.asked.lock().unwrap().is_empty() && start.elapsed() < Duration::from_secs(15) {
        cx.background_executor()
            .timer(Duration::from_millis(50))
            .await;
    }
    *slow.is_silent.lock().unwrap() = false;
    page.go(cx, Go::Again);
    let asked_again = json!({"version": 1, "live": true});
    if let Err(problem) = comes_to(&page.window, cx, &asked_again).await {
        wrong.push(format!("asked again: {problem}"));
    }
    page.close(cx);

    // The server comes later than the page. Its port was in use a moment ago: a
    // system that gives them away in turn could give the next one to the engine,
    // which would then reach itself.
    let port = {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        listener.local_addr().unwrap().port()
    };
    let late = WebUrl::parse(&format!("http://localhost:{port}/")).unwrap();
    let page = Page::open(late, Home::Here, "test one", cx).await?;
    wrong.extend(page.hears(cx, PageEvent::Answers(false)).await.err());
    let late = Server::start(port);
    page.go(cx, Go::Again);
    wrong.extend(page.hears(cx, PageEvent::Answers(true)).await.err());
    wrong.extend(
        comes_to(&page.window, cx, &json!({"live": true}))
            .await
            .err(),
    );
    page.close(cx);

    // Another port of a host's `localhost` is one of the host, and whatever
    // listens there on this computer hears nothing of it. That the app has the
    // page load is no click of the user on where it leads.
    let mut ways = Ways::default();
    ways.take(Way::new(
        5173,
        Ipv4Addr::LOCALHOST.into(),
        late.port,
        "late".into(),
    ));
    let own = Server::start(0);
    let leads = || PageEvent::Leads {
        address: own.address("/docs"),
        by_click: false,
    };
    let home = Home::Host(ways);
    let redirect = late.address(&format!("/to/{}", own.port));
    let page = Page::open(redirect, home, "test two", cx).await?;
    wrong.extend(page.hears(cx, leads()).await.err());
    wrong.extend(page.rests(cx).await.err());
    let site = Site {
        address: late.address("/"),
        ..page.site.clone()
    };
    let _ = page.window.update(cx, |view, _, cx| view.open(site, cx));
    let live = json!({"live": true, "done": true});
    wrong.extend(comes_to(&page.window, cx, &live).await.err());
    page.events.borrow_mut().clear();
    late.tell(&format!(
        "location.href = '{}'",
        own.address("/docs").as_str()
    ));
    wrong.extend(page.hears(cx, leads()).await.err());
    // The engine may ask before it tells.
    cx.background_executor()
        .timer(Duration::from_millis(500))
        .await;
    let asked = own.asked.lock().unwrap().clone();
    if !asked.is_empty() {
        wrong.push(format!("a page of a host asked this computer: {asked:?}"));
    }
    page.close(cx);
    Ok(())
}
