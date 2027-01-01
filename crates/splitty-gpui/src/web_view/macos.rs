//! WKWebView.
//!
//! [`document`] and [`page`] say what each of the two may load and do. What is
//! the same for both is here: the engine's place in the window, its keys and
//! its menu. Nothing can be dragged out of it, and it takes nothing that is
//! dropped.
mod document;
mod page;

use super::*;
use block2::{DynBlock, RcBlock};
use objc2::{
    define_class, msg_send,
    rc::Retained,
    runtime::{AnyObject, NSObject, NSObjectProtocol, ProtocolObject},
    sel, AllocAnyThread, DefinedClass, MainThreadMarker, MainThreadOnly,
};
use objc2_app_kit::{
    NSAppearance, NSAppearanceCustomization, NSAppearanceNameAqua, NSAppearanceNameDarkAqua,
    NSDragOperation, NSDraggingContext, NSDraggingSession, NSEvent, NSEventModifierFlags, NSMenu,
    NSUserInterfaceItemIdentification, NSView,
};
use objc2_foundation::{NSError, NSRect, NSSize, NSString, NSURLRequest, NSURL};
use objc2_web_kit::*;
use std::{
    cell::{Cell, RefCell},
    future::Future,
    ptr::NonNull,
    result::Result,
};
use tokio::sync::oneshot;

pub(super) const AVAILABLE: bool = true;

fn explain(why: impl std::fmt::Display) -> SharedString {
    format!("The web engine did not start: {why}").into()
}

fn address_of(url: Option<&NSURL>) -> String {
    url.and_then(NSURL::absoluteString)
        .map(|address| address.to_string())
        .unwrap_or_default()
}

/// What the view knows of what it shows.
struct Place {
    /// What it is to load, until it has its place in the window.
    request: RefCell<Option<Retained<NSURLRequest>>>,
    /// The entries of the engine's menu that stay.
    kept: &'static [&'static str],
}

define_class!(
    /// The view that the window embeds.
    // SAFETY: the engine's view may have subclasses, this one asks its
    // superclass first, and it does not implement `Drop`.
    #[unsafe(super(WKWebView))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Place]
    struct EngineView;

    unsafe impl NSObjectProtocol for EngineView {}

    impl EngineView {
        #[unsafe(method(setFrameSize:))]
        fn set_frame_size(&self, size: NSSize) {
            let _: () = unsafe { msg_send![super(self), setFrameSize: size] };
            // It may measure itself while it loads, so it waited for its place
            // in the window.
            if size.width > 0. && size.height > 0. {
                if let Some(request) = self.ivars().request.take() {
                    // SAFETY: called on the main thread, like all of the view.
                    unsafe { self.loadRequest(&request) };
                }
            }
        }

        /// Allows nothing to be done with what the user drags, since the
        /// system could make a file of it.
        #[unsafe(method(draggingSession:sourceOperationMaskForDraggingContext:))]
        fn drag_operations(&self, _: &NSDraggingSession, _: NSDraggingContext) -> NSDragOperation {
            NSDragOperation::None
        }

        #[unsafe(method(performKeyEquivalent:))]
        fn perform_key_equivalent(&self, event: &NSEvent) -> bool {
            // The engine takes every key at first, and brings back what the
            // document or the page has not used.
            let used: bool = unsafe { msg_send![super(self), performKeyEquivalent: event] };
            used || self.edit(event)
        }

        #[unsafe(method(willOpenMenu:withEvent:))]
        fn will_open_menu(&self, menu: &NSMenu, event: &NSEvent) {
            let _: () = unsafe { msg_send![super(self), willOpenMenu: menu, withEvent: event] };
            for entry in menu.itemArray() {
                let is_kept = entry
                    .identifier()
                    .is_some_and(|name| self.ivars().kept.contains(&name.to_string().as_str()));
                if !is_kept {
                    menu.removeItem(&entry);
                }
            }
        }
    }
);

impl EngineView {
    /// A view that loads `request` in its place, with the `kept` entries of the
    /// engine's menu.
    ///
    /// # Safety
    ///
    /// The configuration's delegates have to outlive the view.
    unsafe fn open(
        main: MainThreadMarker,
        request: Retained<NSURLRequest>,
        configuration: &WKWebViewConfiguration,
        kept: &'static [&'static str],
    ) -> Retained<Self> {
        let view = Self::alloc(main).set_ivars(Place {
            request: RefCell::new(Some(request)),
            kept,
        });
        // SAFETY: the initializer of the engine's view, on the main thread.
        let view: Retained<Self> = unsafe {
            msg_send![
                super(view),
                initWithFrame: NSRect::ZERO,
                configuration: configuration
            ]
        };
        // SAFETY: as above. A preview would load what a link leads to.
        unsafe { view.setAllowsLinkPreview(false) };
        // What is dropped on the pane is not meant for what it shows.
        view.unregisterDraggedTypes();
        view
    }

    /// Loads it once it has its place, or at once.
    fn load(&self, request: Retained<NSURLRequest>) {
        let is_loaded = self.ivars().request.borrow().is_none();
        if is_loaded {
            // SAFETY: called on the main thread, like all of the view.
            unsafe { self.loadRequest(&request) };
        } else {
            self.ivars().request.replace(Some(request));
        }
    }

    fn is_loaded(&self) -> bool {
        self.ivars().request.borrow().is_none()
    }

    /// Edits the text as the system's Edit menu would, which the app does not
    /// have. Returns whether the key is one for that.
    fn edit(&self, event: &NSEvent) -> bool {
        let held = event.modifierFlags()
            & (NSEventModifierFlags::Command
                | NSEventModifierFlags::Control
                | NSEventModifierFlags::Option
                | NSEventModifierFlags::Shift);
        let is_shifted = held.contains(NSEventModifierFlags::Shift);
        if held.difference(NSEventModifierFlags::Shift) != NSEventModifierFlags::Command {
            return false;
        }
        // The key as it is with Command, which is a Latin one on every layout.
        let Some(key) = event.charactersByApplyingModifiers(NSEventModifierFlags::Command) else {
            return false;
        };
        let nobody = None::<&AnyObject>;
        // SAFETY: the engine's view has each of these actions, which take the
        // sender.
        unsafe {
            match (key.to_string().as_str(), is_shifted) {
                ("a", false) => msg_send![self, selectAll: nobody],
                ("c", false) => msg_send![self, copy: nobody],
                ("v", false) => msg_send![self, paste: nobody],
                ("x", false) => msg_send![self, cut: nobody],
                ("z", _) => {
                    if let Some(manager) = self.undoManager() {
                        if is_shifted {
                            manager.redo();
                        } else {
                            manager.undo();
                        }
                    }
                }
                _ => return false,
            }
        }
        true
    }
}

/// What answers for the app whatever the engine asks.
enum Delegate {
    Document(Retained<document::Keeper>),
    Page(Retained<page::Guide>),
}

/// A document or a page in the engine. Dropping it ends it, once the window has
/// let go of the view.
pub(super) struct Shown {
    view: Retained<EngineView>,
    /// The view knows it only as long as it exists.
    delegate: Delegate,
}

impl Drop for Shown {
    fn drop(&mut self) {
        if let Delegate::Page(guide) = &self.delegate {
            guide.leave(&self.view);
        }
    }
}

pub(super) fn open(
    _: &Window,
    content: Content,
    look: Look,
    reports: Reports,
) -> impl Future<Output = Result<Shown, SharedString>> + 'static {
    async move {
        let main = MainThreadMarker::new()
            .ok_or_else(|| explain("it was not called on the main thread"))?;
        let shown = match content {
            Content::Document(document) => document::open(main, document, None, reports).await?,
            Content::Player(player) => {
                document::open(main, player.page().into(), Some(player), reports).await?
            }
            Content::Page(site) => page::open(main, site, reports)?,
        };
        shown.set_look(look);
        Ok(shown)
    }
}

impl Shown {
    /// Puts it into the window, where the returned view is painted.
    pub(super) fn attach(
        &self,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<NativeView, SharedString> {
        let view: &NSView = &self.view;
        // SAFETY: the view is alive and in no other view, and the app leaves
        // its place to GPUI from here on.
        unsafe { NativeView::new(NonNull::from(view).cast(), window, cx) }
            .map_err(|error| format!("This cannot be shown here: {error}").into())
    }

    /// Shows another version of the document, or another page.
    pub(super) fn load(&self, content: &Content) {
        match (&self.delegate, content) {
            (Delegate::Document(keeper), Content::Document(document)) => {
                if keeper.replace(document) && self.view.is_loaded() {
                    // The document's side keeps the reading position.
                    // SAFETY: called on the main thread, like all of the view.
                    unsafe { self.view.reload() };
                }
            }
            (Delegate::Page(guide), Content::Page(site)) => {
                if let Some(request) = guide.replace(site) {
                    self.view.load(request);
                }
            }
            _ => {}
        }
    }

    pub(super) fn find(&self, query: &str, step: Option<bool>) -> bool {
        let Some(main) = MainThreadMarker::new() else {
            return false;
        };
        // SAFETY: this view and the configuration belong to the main thread.
        // WebKit retains the completion block for the duration of the search.
        unsafe {
            let options = WKFindConfiguration::new(main);
            options.setBackwards(step == Some(true));
            options.setCaseSensitive(false);
            options.setWraps(true);
            let done = RcBlock::new(|_: NonNull<WKFindResult>| {});
            self.view.findString_withConfiguration_completionHandler(
                &NSString::from_str(query),
                Some(&options),
                &done,
            );
        }
        true
    }

    pub(super) fn go(&self, to: Go) {
        let unanswered = match &self.delegate {
            Delegate::Page(guide) => guide.unanswered_request(),
            Delegate::Document(_) => None,
        };
        // SAFETY: called on the main thread, like all of the view.
        unsafe {
            match to {
                Go::Back => drop(self.view.goBack()),
                Go::Forward => drop(self.view.goForward()),
                Go::Again => match unanswered {
                    Some(request) => self.view.load(request),
                    None => drop(self.view.reload()),
                },
            }
        }
    }

    #[cfg(test)]
    pub(super) fn title(&self) -> String {
        // SAFETY: called on the main thread, like all of the view.
        unsafe { self.view.title() }
            .map(|title| title.to_string())
            .unwrap_or_default()
    }

    pub(super) fn set_look(&self, look: Look) {
        // SAFETY: the system's own names, and a zoom that the app limits.
        unsafe {
            let name = if look.dark {
                NSAppearanceNameDarkAqua
            } else {
                NSAppearanceNameAqua
            };
            self.view
                .setAppearance(NSAppearance::appearanceNamed(name).as_deref());
            self.view.setPageZoom(look.zoom.into());
        }
    }
}
