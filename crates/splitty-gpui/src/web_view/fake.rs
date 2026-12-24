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

/// A document in the engine.
pub(crate) struct Document {
    /// What the engine was given of it, from its first version on.
    pub versions: RefCell<Vec<String>>,
    pub look: Cell<Look>,
    reports: Reports,
}

impl Document {
    /// The documents that run at present, the oldest first.
    pub(crate) fn all() -> Vec<Rc<Self>> {
        OPEN.with_borrow(Clone::clone)
    }

    pub(crate) fn show(&self) {
        let _ = self.reports.send(Report::Ready);
    }

    pub(crate) fn stop(&self, why: &'static str) {
        let _ = self.reports.send(Report::Stopped(why));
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

pub(super) struct Page(Rc<Document>);

pub(super) fn open(
    _: &Window,
    document: Arc<str>,
    look: Look,
    reports: Reports,
) -> impl std::future::Future<Output = Result<Page, SharedString>> + 'static {
    let held = HELD.take();
    async move {
        if let Some(held) = held {
            let _ = held.await;
        }
        let document = Rc::new(Document {
            versions: RefCell::new(vec![document.to_string()]),
            look: Cell::new(look),
            reports,
        });
        OPEN.with_borrow_mut(|open| open.push(document.clone()));
        Ok(Page(document))
    }
}

impl Drop for Page {
    fn drop(&mut self) {
        OPEN.with_borrow_mut(|open| open.retain(|document| !Rc::ptr_eq(document, &self.0)));
    }
}

impl Page {
    pub(super) fn attach(
        &self,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<NativeView, SharedString> {
        // SAFETY: a test window counts its views and does not look at them.
        unsafe { NativeView::new(NonNull::dangling(), window, cx) }
            .map_err(|error| error.to_string().into())
    }

    pub(super) fn load(&self, document: &Arc<str>) {
        let mut versions = self.0.versions.borrow_mut();
        if versions.last().map(String::as_str) != Some(&**document) {
            versions.push(document.to_string());
        }
    }

    pub(super) fn set_look(&self, look: Look) {
        self.0.look.set(look);
    }

    pub(super) fn title(&self) -> String {
        String::new()
    }
}
