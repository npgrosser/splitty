//! The system's web engine, shown inside the window.
//!
//! The engine is WebView2 on Windows and WKWebView on macOS. It composites
//! beneath the window's own content, so menus and dialogs stay in front of what
//! it shows. Each surface has rules of its own:
//!
//! - A document. Its scripts run, and reach nothing but the document and the files
//!   the app has read for it: no address exists for them but its own. It may do what [`policy`] says, and each engine
//!   refuses the rest once more by itself.
//! - A built-in player. Its only resource is the selected recording.
//! - A web page. It is loaded from its address as in a browser, and stays in its
//!   place: it gets no window, file, device or program.
//!
//! Of a page the app hears its address, its
//! title, whether its server answers, and what the user has clicked that leads
//! out of it.
use gpui_kit::{prelude::*, *};
use html::HtmlDocument;
use sha2::{Digest, Sha256};
use splitty_client_core::{
    external_links::WebUrl,
    keymap::{Category, Chord, Command},
    pages::Home,
};
use std::{collections::BTreeSet, time::Duration};
use tokio::sync::mpsc;

#[cfg(all(test, feature = "ui-test-support"))]
pub(crate) mod fake;
pub(crate) mod html;
#[cfg(all(target_os = "macos", not(all(test, feature = "ui-test-support"))))]
mod macos;
#[cfg_attr(
    not(any(target_os = "windows", target_os = "macos", test)),
    allow(dead_code)
)]
pub(crate) mod media;
#[cfg(not(any(
    target_os = "macos",
    target_os = "windows",
    all(test, feature = "ui-test-support")
)))]
mod none;
#[cfg_attr(
    any(
        not(any(target_os = "macos", target_os = "windows")),
        all(test, feature = "ui-test-support")
    ),
    expect(dead_code, reason = "this build has no engine to apply it")
)]
mod policy;
#[cfg(all(target_os = "windows", not(all(test, feature = "ui-test-support"))))]
mod windows;

#[cfg(all(test, feature = "ui-test-support"))]
use fake as engine;
#[cfg(all(target_os = "macos", not(all(test, feature = "ui-test-support"))))]
use macos as engine;
#[cfg(not(any(
    target_os = "macos",
    target_os = "windows",
    all(test, feature = "ui-test-support")
)))]
use none as engine;
#[cfg(all(target_os = "windows", not(all(test, feature = "ui-test-support"))))]
use windows as engine;

/// What the engine shows.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Content {
    Document(HtmlDocument),
    Player(media::Player),
    Page(Site),
}

/// A web page, and what holds for it because of the machine it belongs to.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Site {
    /// Where the engine loads it from.
    pub address: WebUrl,
    pub home: Home,
    /// Names the store of its cookies and logins. Pages of one machine share it.
    pub store: SharedString,
}

impl Site {
    /// The store's name for the engine, which takes few characters in one.
    #[cfg_attr(
        any(
            not(any(target_os = "macos", target_os = "windows")),
            all(test, feature = "ui-test-support")
        ),
        expect(dead_code, reason = "this build has no engine that stores")
    )]
    fn store_id(&self) -> [u8; 16] {
        let digest = Sha256::digest(self.store.as_bytes());
        std::array::from_fn(|index| digest[index])
    }
}

/// What a page shows at present.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct PageState {
    /// Where the engine has loaded it from.
    pub address: String,
    pub title: String,
    pub can_go_back: bool,
    pub can_go_forward: bool,
    pub is_loading: bool,
}

/// What happens in a page that its pane has to know.
#[cfg_attr(
    not(any(
        target_os = "macos",
        target_os = "windows",
        all(test, feature = "ui-test-support")
    )),
    expect(dead_code, reason = "this build has no engine to report")
)]
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum PageEvent {
    /// Its [`PageState`] is another one.
    Changed,
    /// Its server has answered, or has not.
    Answers(bool),
    /// It goes to an address of its host that no way leads to at present. The
    /// user may have clicked there; else it goes there by itself, or that is
    /// not known.
    Leads { address: WebUrl, by_click: bool },
    /// The user has clicked what asks for a window of its own.
    AsksForWindow(String),
    /// It wanted to save a file, which it may not.
    SavesFile,
}

/// Where a page goes from what it shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Go {
    Back,
    Forward,
    /// To the same address once more, or to the one that did not answer.
    Again,
}

/// Whether a frame within a page may show `address`.
#[cfg_attr(
    any(
        not(any(target_os = "macos", target_os = "windows")),
        all(test, feature = "ui-test-support")
    ),
    expect(dead_code, reason = "this build has no engine to ask")
)]
fn is_web(address: &str) -> bool {
    ["https:", "http:", "about:", "data:", "blob:"]
        .iter()
        .any(|scheme| address.starts_with(scheme))
}

/// How a document or a page looks where it says nothing about it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Look {
    /// Whether it is told that dark colors are preferred.
    pub dark: bool,
    /// Shown while the engine has not caught up with the pane's size.
    pub background: Hsla,
    pub zoom: f32,
}

/// What the engine reports of what it shows.
#[cfg_attr(
    not(any(
        target_os = "macos",
        target_os = "windows",
        all(test, feature = "ui-test-support")
    )),
    expect(dead_code, reason = "this build has no engine to report")
)]
enum Report {
    /// The document has loaded, but there is nothing to see of it yet.
    #[cfg(any(target_os = "windows", all(test, feature = "ui-test-support")))]
    Loaded,
    /// It can be shown.
    Ready,
    /// It no longer runs.
    Stopped(&'static str),
    Page(PageState),
    Event(PageEvent),
}

type Reports = mpsc::UnboundedSender<Report>;

actions!(web_view, [CommandKey]);

const CONTEXT: &str = "WebView";
/// The key context of a window with something open that Escape closes, while
/// every other key stays with the document.
pub(crate) const DISMISSIBLE: &str = "Dismissible";

/// How long the first page stays covered at most once its content arrives. The
/// styles of a dev server come with its scripts, and until then a page is white.
pub(crate) const FIRST_LOOK: Duration = Duration::from_millis(400);

/// The same for a document that has loaded and that the engine has not painted.
/// The first one after its start takes some tenths of a second. One without
/// anything to see is never painted.
#[cfg(any(target_os = "windows", all(test, feature = "ui-test-support")))]
pub(crate) const FIRST_PAINT: Duration = Duration::from_secs(1);

enum State {
    Starting,
    Running {
        page: engine::Shown,
        view: NativeView,
        /// Whether there is something to show.
        ready: bool,
        /// Uncovers a page that has not finished loading in time.
        soon: Option<Task<()>>,
    },
    Failed(SharedString),
}

pub(crate) struct WebView {
    content: Content,
    look: Look,
    state: State,
    /// What a page has reported of itself.
    page: PageState,
    /// Has the keyboard while nothing is shown that could have it.
    focus: FocusHandle,
    /// Starts the engine and then follows its reports.
    _work: Task<()>,
}

/// The document or page got the keyboard focus.
pub(crate) struct Focused;
impl EventEmitter<Focused> for WebView {}
impl EventEmitter<PageEvent> for WebView {}

impl WebView {
    /// Whether this system has an engine that can be shown in the window.
    pub(crate) fn is_available() -> bool {
        engine::AVAILABLE
    }

    pub(crate) fn new(
        content: Content,
        look: Look,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut this = Self {
            content,
            look,
            state: State::Starting,
            page: PageState::default(),
            focus: cx.focus_handle(),
            _work: Task::ready(()),
        };
        this.start(window, cx);
        this
    }

    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.end(State::Starting, window, cx);
        if !cx.has_global::<CommandKeys>() {
            reserve_command_keys(cx);
        }
        let (reports, mut reported) = mpsc::unbounded_channel();
        let page = engine::open(window, self.content.clone(), self.look, reports);
        self._work = cx.spawn_in(window, async move |this, cx| {
            let page = page.await;
            let shown = this.update_in(cx, |this, window, cx| {
                let shown = page.and_then(|page| {
                    let view = page.attach(window, cx)?;
                    Ok((page, view))
                });
                this.state = match shown {
                    Ok((page, view)) => {
                        this.settle(&page, &view, window, cx);
                        State::Running {
                            page,
                            view,
                            ready: false,
                            soon: None,
                        }
                    }
                    Err(error) => State::Failed(error),
                };
                cx.notify();
            });
            if shown.is_err() {
                return;
            }
            while let Some(report) = reported.recv().await {
                let heard = this.update_in(cx, |this, window, cx| {
                    match report {
                        #[cfg(any(target_os = "windows", all(test, feature = "ui-test-support")))]
                        Report::Loaded => this.uncover_in(FIRST_PAINT, window, cx),
                        Report::Ready => this.arrives(window, cx),
                        Report::Stopped(why) => this.end(State::Failed(why.into()), window, cx),
                        Report::Page(page) => {
                            if this.page == page {
                                return;
                            }
                            this.page = page;
                            if matches!(this.state, State::Running { soon: Some(_), .. }) {
                                this.arrives(window, cx);
                            }
                            cx.emit(PageEvent::Changed);
                        }
                        Report::Event(event) => cx.emit(event),
                    }
                    cx.notify();
                });
                if heard.is_err() {
                    return;
                }
            }
        });
        cx.notify();
    }

    /// There is something to show. The first page is shown once it has loaded,
    /// or soon.
    fn arrives(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let is_loading = matches!(self.content, Content::Page(_)) && self.page.is_loading;
        if is_loading && self.is_starting() {
            self.uncover_in(FIRST_LOOK, window, cx);
        } else {
            self.uncover(window, cx);
        }
    }

    /// Shows what there is after this time, if nothing else has it shown before.
    fn uncover_in(&mut self, time: Duration, window: &mut Window, cx: &mut Context<Self>) {
        if let State::Running {
            ready: false, soon, ..
        } = &mut self.state
        {
            soon.get_or_insert_with(|| {
                cx.spawn_in(window, async move |this, cx| {
                    cx.background_executor().timer(time).await;
                    let _ = this.update_in(cx, |this, window, cx| this.uncover(window, cx));
                })
            });
        }
    }

    fn uncover(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let State::Running { ready, soon, .. } = &mut self.state {
            *ready = true;
            *soon = None;
        }
        if self.focus.is_focused(window) {
            self.focus(window, cx);
        }
        cx.notify();
    }

    /// Leaves what was shown, and keeps the keyboard if it had it.
    fn end(&mut self, state: State, window: &mut Window, cx: &mut Context<Self>) {
        if let State::Running { view, .. } = &self.state {
            if view.focus_handle(cx).is_focused(window) {
                self.focus.focus(window, cx);
            }
        }
        self.state = state;
    }

    /// Catches up with what changed while the engine started, and ties the
    /// view to the app's focus and keys.
    fn settle(
        &self,
        page: &engine::Shown,
        view: &NativeView,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        page.load(&self.content);
        page.set_look(self.look);
        view.set_background(self.look.background, cx);
        view.reserve_action::<CommandKey>();
        cx.on_focus(&view.focus_handle(cx), window, |_, _, cx| cx.emit(Focused))
            .detach();
    }

    /// Shows another version of the document in place of this one.
    pub(crate) fn load(&mut self, document: HtmlDocument, cx: &mut Context<Self>) {
        let content = Content::Document(document);
        if self.content != content {
            self.show(content, cx);
        }
    }

    /// Loads a page in place of this one, also the same one again.
    pub(crate) fn open(&mut self, site: Site, cx: &mut Context<Self>) {
        self.show(Content::Page(site), cx);
    }

    fn show(&mut self, content: Content, cx: &mut Context<Self>) {
        self.content = content;
        if let State::Running { page, .. } = &self.state {
            page.load(&self.content);
        }
        cx.notify();
    }

    /// Goes from the page it shows to another one.
    pub(crate) fn find(&self, query: &str, step: Option<bool>) -> bool {
        match &self.state {
            State::Running { page, .. } => page.find(query, step),
            _ => false,
        }
    }

    pub(crate) fn go(&self, to: Go) {
        if let State::Running { page, .. } = &self.state {
            page.go(to);
        }
    }

    pub(crate) fn page(&self) -> &PageState {
        &self.page
    }

    /// Where the engine has loaded the page from, or is to.
    pub(crate) fn address(&self) -> &str {
        match &self.content {
            Content::Page(site) if self.page.address.is_empty() => site.address.as_str(),
            _ => &self.page.address,
        }
    }

    pub(crate) fn set_look(&mut self, look: Look, cx: &mut Context<Self>) {
        if self.look == look {
            return;
        }
        self.look = look;
        if let State::Running { page, view, .. } = &self.state {
            page.set_look(look);
            view.set_background(look.background, cx);
        }
    }

    /// Runs the document, or loads the page, from its beginning.
    pub(crate) fn restart(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Where the user had come to.
        let address = WebUrl::parse(self.address());
        if let (Content::Page(site), Some(address)) = (&mut self.content, address) {
            site.address = address;
            self.page = PageState::default();
        }
        self.start(window, cx);
        self.focus(window, cx);
    }

    /// Whether it has nothing to show yet.
    pub(crate) fn is_starting(&self) -> bool {
        matches!(
            self.state,
            State::Starting | State::Running { ready: false, .. }
        )
    }

    /// Why nothing runs.
    pub(crate) fn failure(&self) -> Option<SharedString> {
        match &self.state {
            State::Failed(error) => Some(error.clone()),
            _ => None,
        }
    }

    /// Gives the keyboard to what is shown, or as soon as it is shown.
    pub(crate) fn focus(&self, window: &mut Window, cx: &mut App) {
        match &self.state {
            State::Running {
                view, ready: true, ..
            } => view.focus_handle(cx).focus(window, cx),
            _ => self.focus.focus(window, cx),
        }
    }

    /// What a document of `tests/web_view.rs` reports.
    #[cfg(test)]
    #[allow(dead_code, reason = "called only where that test includes this module")]
    pub(crate) fn title(&self) -> String {
        match &self.state {
            State::Running { page, .. } => page.title(),
            _ => String::new(),
        }
    }

    /// Whether the document or page itself has the keyboard.
    pub(crate) fn has_keyboard(&self, window: &Window, cx: &App) -> bool {
        match &self.state {
            State::Running { view, .. } => view.focus_handle(cx).is_focused(window),
            _ => false,
        }
    }
}

impl Render for WebView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let place = div()
            .relative()
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .size_full();
        let State::Running { view, ready, .. } = &self.state else {
            return place;
        };
        // It loads in its place, so that what it measures is right. Until it
        // has something to show, the window covers it.
        place.child(view.clone()).when(!ready, |place| {
            place.child(
                div()
                    .debug_selector(|| "web-view-cover".into())
                    .absolute()
                    .inset_0()
                    .occlude()
                    .bg(self.look.background),
            )
        })
    }
}

/// The keys that commands have or had since the app started.
#[derive(Default)]
struct CommandKeys(BTreeSet<String>);
impl Global for CommandKeys {}

/// Lets the app's commands keep their keys while a document or page has the
/// keyboard. It gets every other key, among them those of the commands that a
/// terminal carries out. To be called for each new keymap.
pub(crate) fn reserve_command_keys(cx: &mut App) {
    if !WebView::is_available() {
        return;
    }
    let keymap = crate::keys::keymap(cx);
    let taken: BTreeSet<String> = Command::all()
        .into_iter()
        .filter(|command| command.category() != Category::Terminal || *command == Command::Find)
        .filter(|command| !crate::keys::is_off(*command, cx))
        .flat_map(|command| keymap.bindings(command))
        .flat_map(keystrokes)
        .chain(if cx.platform_info().is_mac() {
            vec!["cmd-l".to_owned()]
        } else {
            vec!["ctrl-f".to_owned(), "ctrl-l".to_owned()]
        })
        .collect();
    let mut known = std::mem::take(&mut cx.default_global::<CommandKeys>().0);
    known.extend(taken.iter().cloned());
    let context = KeyBindingContextPredicate::parse(CONTEXT)
        .ok()
        .map(std::rc::Rc::new);
    let mut bindings: Vec<_> = known
        .iter()
        .filter_map(|keys| {
            // A later binding decides, so a key that no command has any more
            // is the document's again.
            let action: Box<dyn Action> = if taken.contains(keys) {
                Box::new(CommandKey)
            } else {
                Box::new(NoAction)
            };
            KeyBinding::load(keys, action, context.clone(), false, None, cx).ok()
        })
        .collect();
    let dismissing = format!("{DISMISSIBLE} > {CONTEXT}");
    bindings.push(KeyBinding::new("escape", CommandKey, Some(&dismissing)));
    cx.bind_keys(bindings);
    cx.set_global(CommandKeys(known));
}

/// The keystrokes a system may report for a chord: Shift is left out where it
/// is part of the symbol that the key types.
fn keystrokes(chord: &Chord) -> Vec<String> {
    let text = |shift: bool| {
        let mut text = String::new();
        for (held, name) in [
            (chord.ctrl, "ctrl-"),
            (chord.alt, "alt-"),
            (shift, "shift-"),
            (chord.platform, "cmd-"),
        ] {
            if held {
                text.push_str(name);
            }
        }
        text.push_str(&chord.key);
        text
    };
    let mut keys = vec![text(chord.shift)];
    let is_symbol = chord.key.chars().count() == 1 && !chord.key.chars().all(char::is_alphanumeric);
    if is_symbol {
        keys.push(text(!chord.shift));
    }
    keys
}

#[cfg(test)]
mod tests {
    use super::keystrokes;
    use gpui_kit::{Keystroke, OperatingSystem};
    use splitty_client_core::keymap::{Chord, Command, Keymap, Platform};

    #[test]
    fn every_default_key_can_be_reserved() {
        for platform in [Platform::Mac, Platform::Windows, Platform::Linux] {
            let keymap = Keymap::defaults(platform);
            for command in Command::all() {
                for chord in keymap.bindings(command) {
                    for keys in keystrokes(chord) {
                        let parsed = Keystroke::parse_with_os(&keys, OperatingSystem::Windows)
                            .unwrap_or_else(|_| panic!("{keys}"));
                        assert_eq!(parsed.key, chord.key);
                        assert_eq!(parsed.modifiers.control, chord.ctrl);
                        assert_eq!(parsed.modifiers.platform, chord.platform);
                    }
                }
            }
        }
    }

    #[cfg(feature = "ui-test-support")]
    #[test]
    fn a_document_leaves_the_app_the_keys_of_its_commands() {
        use super::{fake, reserve_command_keys, CONTEXT};
        use gpui_kit::{KeyContext, TestAppContext};
        use splitty_client_core::keymap::Overrides;
        let app = TestAppContext::single();
        app.update(|cx| {
            let platform = crate::keys::platform(cx);
            let is_reserved = |chord: &Chord, cx: &gpui_kit::App| {
                let context = [KeyContext::parse(CONTEXT).unwrap()];
                fake::is_reserved(&keystrokes(chord)[0], &context, cx)
            };
            let defaults = Keymap::defaults(platform);
            let of = |command| defaults.bindings(command)[0].clone();
            reserve_command_keys(cx);
            assert!(is_reserved(&of(Command::CommandPalette), cx));
            assert!(is_reserved(&of(Command::Settings), cx));
            // The document's text has these commands of its own.
            assert!(!is_reserved(&of(Command::Copy), cx));
            assert!(!is_reserved(&of(Command::ScrollTop), cx));

            // A key that no command has any more is the document's.
            let mut changes = Overrides::default();
            changes
                .set(Command::CommandPalette, vec![of(Command::Copy)])
                .unwrap();
            crate::keys::set_keymap(Keymap::new(platform, &changes), cx);
            reserve_command_keys(cx);
            assert!(!is_reserved(&of(Command::CommandPalette), cx));
            assert!(is_reserved(&of(Command::Settings), cx));
        });
    }

    #[test]
    fn a_symbol_is_reserved_with_and_without_shift() {
        let plus = Chord {
            ctrl: true,
            shift: true,
            key: "+".into(),
            ..Default::default()
        };
        assert_eq!(keystrokes(&plus), ["ctrl-shift-+", "ctrl-+"]);
        let letter = Chord {
            ctrl: true,
            shift: true,
            key: "d".into(),
            ..Default::default()
        };
        assert_eq!(keystrokes(&letter), ["ctrl-shift-d"]);
    }
}
