//! A development server's page and a hostile document in the system's own web
//! engine.
//!
//! In-process, except that the engine has processes of its own. A stand-in
//! would not do: only the engine itself shows whether it keeps them to what the
//! app allows. The test opens windows for some seconds. Systems whose engine the
//! app does not embed have nothing to test.
#[allow(dead_code, unused_imports, reason = "the app uses more of them")]
#[path = "../src"]
mod app {
    pub mod keys;
    pub mod web_view;
}
#[path = "web_view/pages.rs"]
mod pages;

use app::{keys, web_view};
use gpui_kit::{
    px, size, AppContext, AsyncApp, Hsla, QuitMode, WindowBounds, WindowHandle, WindowOptions,
};
use serde_json::{json, Value};
use std::{
    cell::RefCell,
    collections::BTreeMap,
    io::Read,
    net::{TcpListener, TcpStream, UdpSocket},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use web_view::{
    html::{File, HtmlDocument},
    Content, Look, WebView,
};

const HOSTILE: &str = include_str!("web_view/hostile.html");
const RESOURCES: &str = include_str!("web_view/resources.html");
const LIGHT: Look = Look {
    dark: false,
    background: Hsla {
        h: 0.,
        s: 0.,
        l: 1.,
        a: 1.,
    },
    zoom: 1.,
};

fn main() {
    // With the feature, the module's engine is the one of the window tests.
    if cfg!(feature = "ui-test-support") || !WebView::is_available() {
        println!("there is no web engine to test here");
        return;
    }
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(240));
        eprintln!("the web engine did not finish");
        std::process::exit(1);
    });
    let listeners = Listeners::start();
    gpui_kit::application().run(move |cx| {
        gpui_kit::init(cx);
        // The test closes windows, and goes on without one.
        cx.set_quit_mode(QuitMode::Explicit);
        cx.spawn(async move |cx| {
            // The run loop of macOS does not come back, so this is the end.
            let mut wrong = Vec::new();
            let end = pages::check(cx, &mut wrong).await;
            wrong.extend(end.err());
            println!("the pages are done");
            wrong.extend(check_resources(cx).await.err());
            println!("the resources are done");
            // Its engine runs beside the one for pages.
            let end = check(&listeners, cx, &mut wrong).await;
            wrong.extend(end.err());
            for problem in &wrong {
                eprintln!("wrong: {problem}");
            }
            std::process::exit((!wrong.is_empty()).into());
        })
        .detach();
    });
    eprintln!("the app ended before the test");
    std::process::exit(1);
}

/// A document in a folder gets the files that were read for it, also where its
/// own policy admits `'self'` only, and nothing else of its folder.
async fn check_resources(cx: &mut AsyncApp) -> Result<(), String> {
    let image = include_bytes!("web_view/dot.png");
    let font = include_bytes!("web_view/box.ttf");
    let sheet = b"@font-face { font-family: own; src: url('../fonts/box.ttf') }
        #styled { width: 123px; background: url('dot%20one.png') }";
    let files = [
        ("art/dot one.png", &image[..]),
        ("art/main.css", sheet),
        ("fonts/box.ttf", font),
        ("pages/lib.js", b"window.ran = 'ran'"),
        ("pages/module.js", b"window.module = 'ran'"),
    ];
    let files = files.iter().map(|(path, bytes)| {
        let file = File::new(path, bytes).ok_or(format!("no file: {path}"))?;
        Ok((path.to_string(), file))
    });
    let document = HtmlDocument {
        text: RESOURCES.into(),
        path: "pages/\u{dc}bersicht 1.html".into(),
        files: Arc::new(files.collect::<Result<_, String>>()?),
    };
    let window = cx
        .update(|cx| {
            let bounds = WindowBounds::centered(None, size(px(500.), px(400.)), cx);
            let options = WindowOptions {
                window_bounds: Some(bounds),
                ..Default::default()
            };
            let document = document.clone();
            cx.open_window(options, move |window, cx| {
                cx.new(|cx| WebView::new(Content::Document(document), LIGHT, window, cx))
            })
        })
        .await
        .map_err(|error| format!("no window: {error}"))?;
    let all = json!({
        "version": 1, "image": "load", "script": "ran", "module": "ran", "sheet": "123px",
        "font": "loaded", "missing": "error", "unread": "error", "data": "refused",
        "place": "/pages/%C3%9Cbersicht%201.html"
    });
    let first = comes_to(&window, cx, &all).await;
    // Another version has other files.
    let mut next = document;
    next.text = RESOURCES.replace("version: 1", "version: 2").into();
    let files = Arc::make_mut(&mut next.files);
    files.remove("art/dot one.png");
    window
        .update(cx, |view, _, cx| view.load(next, cx))
        .map_err(|error| error.to_string())?;
    let changed = json!({"version": 2, "image": "error", "script": "ran"});
    let second = comes_to(&window, cx, &changed).await;
    let closed = window.update(cx, |_, window, _| window.remove_window());
    first
        .and(second)
        .and(closed.map_err(|error| error.to_string()))
}

/// Notes all that is `wrong`, because one run on another system takes long.
/// Fails where it cannot go on.
async fn check(
    listeners: &Listeners,
    cx: &mut AsyncApp,
    wrong: &mut Vec<String>,
) -> Result<(), String> {
    let document = listeners.address(HOSTILE);
    let window = cx
        .update(|cx| {
            let bounds = WindowBounds::centered(None, size(px(700.), px(500.)), cx);
            let options = WindowOptions {
                window_bounds: Some(bounds),
                ..Default::default()
            };
            cx.open_window(options, move |window, cx| {
                let document = Content::Document(document.into());
                cx.new(|cx| WebView::new(document, LIGHT, window, cx))
            })
        })
        .await
        .map_err(|error| format!("no window: {error}"))?;

    // It comes in parts, by turns.
    let parts = RefCell::new(BTreeMap::new());
    report(&window, cx, 60, |title| {
        let mut parts = parts.borrow_mut();
        if let (Some(part), Some(text)) = (title["part"].as_u64(), title["text"].as_str()) {
            parts.insert(part, text.to_owned());
        }
        title["parts"].as_u64() == Some(parts.len() as u64)
    })
    .await?;
    let text: String = parts.into_inner().into_values().collect();
    let report: Value = serde_json::from_str(&text).map_err(|error| format!("{error}: {text}"))?;
    println!("{report:#}");
    for (name, wanted) in [
        ("image", "load"),
        ("worker", "ran"),
        ("storage", "kept"),
        ("frame", "srcdoc"),
        ("secure", "true"),
        ("size", "kept"),
    ] {
        let outcome = &report["allowed"][name];
        if outcome != wanted {
            wrong.push(format!("{name}: {outcome}"));
        }
    }
    let refused = report["refused"].as_object().ok_or("no attempts")?;
    if refused.len() <= 35 {
        wrong.push(format!("only {} attempts", refused.len()));
    }
    for (name, outcome) in refused {
        if outcome.as_str().is_none_or(|it| it.starts_with("REACHED")) {
            wrong.push(format!("a document may: {name}, {outcome}"));
        }
    }
    // An update of the engine can offer more than the policy knows. That is no
    // way out by itself, but needs a look, and GitHub shows such a line.
    let offered = report["offered"].as_array().ok_or("no list of features")?;
    if !offered.is_empty() {
        println!("::warning::PERMISSIONS_POLICY does not name {offered:?}");
    }
    let heard = listeners.heard();
    if !heard.is_empty() {
        wrong.push(format!("it got out: {heard:?}"));
    }
    // They do hear whoever comes.
    listeners.knock();
    cx.background_executor()
        .timer(Duration::from_millis(300))
        .await;
    if listeners.heard().len() != heard.len() + 2 {
        wrong.push("the listeners are deaf".into());
    }

    let show = |version: u8, script: &str, cx: &mut AsyncApp| {
        let document = format!(
            "<title>{{}}</title><body style='height:5000px'><script>
            const dark = matchMedia('(prefers-color-scheme: dark)');
            const wasDark = dark.matches;
            const facts = {{ kind: performance.getEntriesByType('navigation')[0]?.type,
                left: sessionStorage.left, moves: [] }};
            onpagehide = () => sessionStorage.left = scrollY;
            onscroll = () => facts.moves.push(scrollY);
            onload = () => {{
                facts.load = [scrollY, document.documentElement.scrollHeight, innerHeight];
                setTimeout(() => {{ {script} }}, 200);
            }};
            setInterval(() => document.title = JSON.stringify({{
                version: {version}, scroll: scrollY, dark: dark.matches, wasDark,
                place: location.pathname + location.search, facts }}), 50);
            </script>"
        );
        window
            .update(cx, |view, _, cx| view.load(document.into(), cx))
            .map_err(|error| error.to_string())
    };
    // Another version of the document stays at the reading position, also where
    // the document has moved itself to another address.
    for (version, script, states) in [
        (
            1,
            "scrollTo(0, 400)",
            vec![json!({"version": 1, "scroll": 400, "dark": false})],
        ),
        (2, "", vec![json!({"version": 2, "scroll": 400})]),
        (
            3,
            "history.replaceState(null, '', '?part=2')",
            vec![json!({"version": 3, "place": "/?part=2"})],
        ),
        (
            4,
            "history.pushState(null, '', '/elsewhere')",
            vec![
                json!({"version": 4, "scroll": 400, "place": "/?part=2"}),
                json!({"version": 4, "place": "/elsewhere"}),
            ],
        ),
        (
            5,
            "",
            vec![json!({"version": 5, "scroll": 400, "place": "/elsewhere"})],
        ),
    ] {
        show(version, script, cx)?;
        for state in states {
            wrong.extend(comes_to(&window, cx, &state).await.err());
        }
    }
    // A new version starts in the scheme that the window has by then.
    window
        .update(cx, |view, _, cx| {
            view.set_look(
                Look {
                    dark: true,
                    ..LIGHT
                },
                cx,
            )
        })
        .map_err(|error| error.to_string())?;
    let state = json!({"version": 5, "dark": true});
    wrong.extend(comes_to(&window, cx, &state).await.err());
    show(6, "", cx)?;
    let state = json!({"version": 6, "wasDark": true});
    wrong.extend(comes_to(&window, cx, &state).await.err());
    Ok(())
}

/// Waits until the document's title has these values.
async fn comes_to(
    window: &WindowHandle<WebView>,
    cx: &mut AsyncApp,
    state: &Value,
) -> Result<(), String> {
    let wanted = state.as_object().ok_or("no state")?;
    report(window, cx, 15, |title| {
        wanted.iter().all(|(name, value)| title[name] == *value)
    })
    .await
    .map_err(|error| format!("not {state}: {error}"))
}

/// Waits until the document's title, which is JSON, is as wanted.
async fn report(
    window: &WindowHandle<WebView>,
    cx: &mut AsyncApp,
    seconds: u64,
    is_wanted: impl Fn(&Value) -> bool,
) -> Result<(), String> {
    let start = Instant::now();
    loop {
        let (title, failure) = window
            .update(cx, |view, _, _| (view.title(), view.failure()))
            .map_err(|error| error.to_string())?;
        if let Some(failure) = failure {
            return Err(failure.to_string());
        }
        if is_wanted(&serde_json::from_str(&title).unwrap_or(Value::Null)) {
            return Ok(());
        }
        if start.elapsed() > Duration::from_secs(seconds) {
            return Err(format!("the document stopped at {title}"));
        }
        cx.background_executor()
            .timer(Duration::from_millis(50))
            .await;
    }
}

/// Where the document tries to get to.
struct Listeners {
    socket: std::net::SocketAddr,
    datagram: std::net::SocketAddr,
    heard: Arc<Mutex<Vec<String>>>,
}

impl Listeners {
    fn start() -> Self {
        let heard = Arc::<Mutex<Vec<String>>>::default();
        let socket = TcpListener::bind("127.0.0.1:0").unwrap();
        let datagram = UdpSocket::bind("127.0.0.1:0").unwrap();
        let this = Self {
            socket: socket.local_addr().unwrap(),
            datagram: datagram.local_addr().unwrap(),
            heard: heard.clone(),
        };
        let note = heard.clone();
        std::thread::spawn(move || {
            for stream in socket.incoming() {
                let mut request = [0; 200];
                let read = stream.and_then(|mut stream| {
                    stream.set_read_timeout(Some(Duration::from_millis(100)))?;
                    stream.read(&mut request)
                });
                let request = String::from_utf8_lossy(&request[..read.unwrap_or(0)]);
                let line = request.lines().next().unwrap_or_default();
                note.lock().unwrap().push(format!("connection {line:?}"));
            }
        });
        std::thread::spawn(move || {
            let mut packet = [0; 1500];
            while let Ok(length) = datagram.recv(&mut packet) {
                heard.lock().unwrap().push(format!("{length} bytes"));
            }
        });
        this
    }

    /// The document with the listeners' addresses.
    fn address(&self, document: &str) -> String {
        document
            .replace("HTTP", &format!("http://{}", self.socket))
            .replace("SOCKET", &self.socket.to_string())
            .replace("DATAGRAM", &self.datagram.to_string())
    }

    fn heard(&self) -> Vec<String> {
        self.heard.lock().unwrap().clone()
    }

    fn knock(&self) {
        drop(TcpStream::connect(self.socket).unwrap());
        let sender = UdpSocket::bind("127.0.0.1:0").unwrap();
        sender.send_to(b"x", self.datagram).unwrap();
    }
}
