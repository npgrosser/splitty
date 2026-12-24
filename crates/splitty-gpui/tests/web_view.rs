//! A hostile document in the system's own web engine.
//!
//! In-process, except that the engine has processes of its own. A stand-in
//! would not do: only the engine itself shows whether it keeps a document to
//! what the app allows. The test opens a window for some seconds. Systems whose
//! engine the app does not embed have nothing to test.
#[allow(dead_code, unused_imports, reason = "the app uses more of them")]
#[path = "../src"]
mod app {
    pub mod keys;
    pub mod web_view;
}

use app::{keys, web_view};
use gpui_kit::{px, size, AppContext, AsyncApp, Hsla, WindowBounds, WindowHandle, WindowOptions};
use serde_json::Value;
use std::{
    io::Read,
    net::{TcpListener, TcpStream, UdpSocket},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use web_view::{Look, WebView};

const HOSTILE: &str = include_str!("web_view/hostile.html");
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
        std::thread::sleep(Duration::from_secs(120));
        eprintln!("the web engine did not finish");
        std::process::exit(1);
    });
    let listeners = Listeners::start();
    gpui_kit::application().run(move |cx| {
        gpui_kit::init(cx);
        cx.spawn(async move |cx| {
            // The run loop of macOS does not come back, so this is the end.
            std::process::exit(match check(&listeners, cx).await {
                Ok(()) => 0,
                Err(error) => {
                    eprintln!("{error}");
                    1
                }
            });
        })
        .detach();
    });
}

async fn check(listeners: &Listeners, cx: &mut AsyncApp) -> Result<(), String> {
    let document = listeners.address(HOSTILE);
    let window = cx
        .update(|cx| {
            let bounds = WindowBounds::centered(None, size(px(700.), px(500.)), cx);
            let options = WindowOptions {
                window_bounds: Some(bounds),
                ..Default::default()
            };
            cx.open_window(options, move |window, cx| {
                cx.new(|cx| WebView::new(document.into(), LIGHT, window, cx))
            })
        })
        .await
        .map_err(|error| format!("no window: {error}"))?;

    let report = report(&window, cx, |report| report["done"] == true).await?;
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
        ensure(outcome == wanted, || format!("{name} is wrong: {outcome}"))?;
    }
    let refused = report["refused"].as_object().ok_or("no attempts")?;
    ensure(refused.len() > 35, || "attempts are missing".into())?;
    for (name, outcome) in refused {
        let reached = outcome.as_str().is_none_or(|it| it.starts_with("REACHED"));
        ensure(!reached, || format!("a document may: {name}, {outcome}"))?;
    }
    // An update of the engine can offer more than the policy knows. That is no
    // way out by itself, but needs a look, and GitHub shows such a line.
    let offered = report["offered"].as_array().ok_or("no list of features")?;
    if !offered.is_empty() {
        println!("::warning::PERMISSIONS_POLICY does not name {offered:?}");
    }
    let heard = listeners.heard();
    ensure(heard.is_empty(), || format!("it got out: {heard:?}"))?;
    // They do hear whoever comes.
    listeners.knock();
    cx.background_executor()
        .timer(Duration::from_millis(300))
        .await;
    ensure(listeners.heard().len() == 2, || {
        "the listeners are deaf".into()
    })?;

    // Another version of the document stays at the reading position.
    let show = |version: u8, script: &str, cx: &mut AsyncApp| {
        let document = format!(
            "<title>{{}}</title><body style='height:5000px'><script>
            const dark = matchMedia('(prefers-color-scheme: dark)');
            const wasDark = dark.matches;
            onload = () => setTimeout(() => {{ {script} }}, 200);
            setInterval(() => document.title = JSON.stringify({{
                version: {version}, scroll: scrollY, dark: dark.matches, wasDark,
                place: location.pathname + location.search }}), 50);
            </script>"
        );
        window
            .update(cx, |view, _, cx| view.load(document.into(), cx))
            .map_err(|error| error.to_string())
    };
    show(1, "scrollTo(0, 400)", cx)?;
    self::report(&window, cx, |report| {
        report["version"] == 1 && report["scroll"] == 400 && report["dark"] == false
    })
    .await?;
    show(2, "", cx)?;
    self::report(&window, cx, |report| {
        report["version"] == 2 && report["scroll"] == 400
    })
    .await?;

    // So it does where the document has moved itself to another address.
    show(3, "history.replaceState(null, '', '?part=2')", cx)?;
    self::report(&window, cx, |report| report["place"] == "/?part=2").await?;
    show(4, "history.pushState(null, '', '/elsewhere')", cx)?;
    self::report(&window, cx, |report| {
        report["version"] == 4 && report["scroll"] == 400 && report["place"] == "/?part=2"
    })
    .await?;
    self::report(&window, cx, |report| report["place"] == "/elsewhere").await?;
    show(5, "", cx)?;
    self::report(&window, cx, |report| {
        report["version"] == 5 && report["scroll"] == 400 && report["place"] == "/elsewhere"
    })
    .await?;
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
    self::report(&window, cx, |report| report["dark"] == true).await?;
    show(6, "", cx)?;
    let report = self::report(&window, cx, |report| report["version"] == 6).await?;
    ensure(report["wasDark"] == true, || {
        "a new version starts in the wrong scheme".into()
    })
}

fn ensure(holds: bool, why: impl FnOnce() -> String) -> Result<(), String> {
    holds.then_some(()).ok_or_else(why)
}

/// Waits until the document's title, which is JSON, is as wanted.
async fn report(
    window: &WindowHandle<WebView>,
    cx: &mut AsyncApp,
    is_wanted: impl Fn(&Value) -> bool,
) -> Result<Value, String> {
    let start = Instant::now();
    loop {
        let (title, failure) = window
            .update(cx, |view, _, _| (view.title(), view.failure()))
            .map_err(|error| error.to_string())?;
        if let Some(failure) = failure {
            return Err(failure.to_string());
        }
        let report = serde_json::from_str(&title).unwrap_or(Value::Null);
        if is_wanted(&report) {
            return Ok(report);
        }
        if start.elapsed() > Duration::from_secs(60) {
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
