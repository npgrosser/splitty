//! An engine for the window tests. It shows nothing, and notes what it is told.
use super::*;
use std::{
    cell::{Cell, RefCell},
    ptr::NonNull,
    rc::Rc,
    result::Result,
};
use tokio::sync::oneshot;

pub(super) const AVAILABLE: bool = true;

thread_local! {
    static OPEN: RefCell<Vec<Rc<Document>>> = const { RefCell::new(Vec::new()) };
    static HELD: RefCell<Option<oneshot::Receiver<()>>> = const { RefCell::new(None) };
}

/// A document or a page in the engine.
pub(crate) struct Document {
    pub(crate) player: RefCell<Option<media::Player>>,
    /// What the engine was given of it, from its first version on. Of a page
    /// that is its address.
    pub versions: RefCell<Vec<String>>,
    /// The document as it was given last, with its files.
    pub html: RefCell<Option<HtmlDocument>>,
    /// The page, as the engine was given it last.
    pub site: RefCell<Option<Site>>,
    /// Where the page was sent since.
    pub steps: RefCell<Vec<Go>>,
    pub look: Cell<Look>,
    reports: Reports,
}

impl Document {
    /// What runs at present, the oldest first.
    pub(crate) fn all() -> Vec<Rc<Self>> {
        OPEN.with_borrow(Clone::clone)
    }

    pub(crate) fn load(&self) {
        let _ = self.reports.send(Report::Loaded);
    }

    pub(crate) fn show(&self) {
        let _ = self.reports.send(Report::Ready);
    }

    pub(crate) fn stop(&self, why: &'static str) {
        let _ = self.reports.send(Report::Stopped(why));
    }

    /// The page shows something else.
    pub(crate) fn change(&self, page: PageState) {
        let _ = self.reports.send(Report::Page(page));
    }

    pub(crate) fn emit(&self, event: PageEvent) {
        let _ = self.reports.send(Report::Event(event));
    }

    fn give(&self, content: &Content) {
        let mut versions = self.versions.borrow_mut();
        match content {
            Content::Player(player) => {
                self.player.replace(Some(player.clone()));
                versions.push(player.page().to_string());
            }
            Content::Document(document) => {
                // An engine takes the same one only once.
                if self.html.borrow().as_ref() != Some(document) {
                    versions.push(document.text.to_string());
                    self.html.replace(Some(document.clone()));
                }
            }
            // An engine loads a page anew each time.
            Content::Page(site) => {
                self.site.replace(Some(site.clone()));
                versions.push(site.address.as_str().to_owned());
            }
        }
    }
}

/// Whether the window takes a key before a document that has the keyboard in
/// this context, as GPUI decides it.
pub(crate) fn is_reserved(key: &str, context: &[KeyContext], cx: &App) -> bool {
    let key = Keystroke::parse_with_os(key, cx.platform_info().os).expect("a keystroke");
    let keymap = cx.key_bindings();
    let (bindings, _) = keymap.borrow().bindings_for_input(&[key], context);
    bindings
        .first()
        .is_some_and(|binding| binding.action().as_any().is::<CommandKey>())
}

/// Lets the engine take its time for the next document, until the returned
/// sender is dropped.
pub(crate) fn hold_next() -> oneshot::Sender<()> {
    let (sender, receiver) = oneshot::channel();
    HELD.set(Some(receiver));
    sender
}

pub(super) struct Shown(Rc<Document>);

pub(super) fn open(
    _: &Window,
    content: Content,
    look: Look,
    reports: Reports,
) -> impl std::future::Future<Output = Result<Shown, SharedString>> + 'static {
    let held = HELD.take();
    async move {
        if let Some(held) = held {
            let _ = held.await;
        }
        let document = Rc::new(Document {
            versions: RefCell::default(),
            html: RefCell::default(),
            player: RefCell::default(),
            site: RefCell::default(),
            steps: RefCell::default(),
            look: Cell::new(look),
            reports,
        });
        // A page is given again once it has its place in the window.
        if matches!(content, Content::Document(_) | Content::Player(_)) {
            document.give(&content);
        }
        OPEN.with_borrow_mut(|open| open.push(document.clone()));
        Ok(Shown(document))
    }
}

impl Drop for Shown {
    fn drop(&mut self) {
        OPEN.with_borrow_mut(|open| open.retain(|document| !Rc::ptr_eq(document, &self.0)));
    }
}

impl Shown {
    pub(super) fn attach(
        &self,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<NativeView, SharedString> {
        // SAFETY: a test window counts its views and does not look at them.
        unsafe { NativeView::new(NonNull::dangling(), window, cx) }
            .map_err(|error| error.to_string().into())
    }

    pub(super) fn load(&self, content: &Content) {
        self.0.give(content);
    }

    pub(super) fn find(&self, _: &str, _: Option<bool>) -> bool {
        AVAILABLE
    }

    pub(super) fn go(&self, to: Go) {
        self.0.steps.borrow_mut().push(to);
    }

    pub(super) fn set_look(&self, look: Look) {
        self.0.look.set(look);
    }

    pub(super) fn title(&self) -> String {
        String::new()
    }
}
