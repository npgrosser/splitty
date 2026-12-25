//! A web page in WKWebView.
//!
//! It loads what it likes, from a store of its own machine's pages. What it may
//! not do is refused by the engine's delegates: windows, downloads, devices, and
//! addresses that are not the web's or that [`Home`] leaves to the window. The
//! engine opens no other program by itself, and it shows a page's dialogs only
//! where the app does so, which it does not.
use super::*;
use objc2::ClassType;
use objc2_foundation::{
    NSDictionary, NSHTTPURLResponse, NSKeyValueObservingOptions,
    NSObjectNSKeyValueObserverRegistration, NSURLErrorDomain, NSUUID,
};
use splitty_client_core::pages::Next;
use std::{collections::HashMap, ffi::c_void, ptr::null_mut};

/// The entries of the engine's menu that stay in the page, copy something from
/// it, or lead to the system browser.
const KEPT_ENTRIES: [&str; 8] = [
    "WKMenuItemIdentifierCopy",
    "WKMenuItemIdentifierCopyImage",
    "WKMenuItemIdentifierCopyLink",
    "WKMenuItemIdentifierGoBack",
    "WKMenuItemIdentifierGoForward",
    "WKMenuItemIdentifierOpenLinkInNewWindow",
    "WKMenuItemIdentifierPaste",
    "WKMenuItemIdentifierReload",
];

/// What the view tells about a page as it changes, also where the page changes
/// it without loading anything.
const OBSERVED: [&str; 5] = ["URL", "title", "canGoBack", "canGoForward", "loading"];

thread_local! {
    /// The stores of systems that keep none under a name. They end with the app.
    static STORES: RefCell<HashMap<[u8; 16], Retained<WKWebsiteDataStore>>> =
        RefCell::default();
}

fn store(main: MainThreadMarker, id: [u8; 16]) -> Retained<WKWebsiteDataStore> {
    // It is newer than the first systems the app runs on.
    let named = WKWebsiteDataStore::class().class_method(sel!(dataStoreForIdentifier:));
    // As text, since the class behind `NSUUID` declares its bytes in a way that
    // the bindings refuse in a debug build.
    let text = NSString::from_str(&uuid::Uuid::from_bytes(id).to_string());
    let name = NSUUID::initWithUUIDString(NSUUID::alloc(), &text);
    if let Some(name) = name.filter(|_| named.is_some()) {
        // SAFETY: called on the main thread, with the hash of a name.
        return unsafe { WKWebsiteDataStore::dataStoreForIdentifier(&name, main) };
    }
    STORES.with_borrow_mut(|stores| {
        // SAFETY: called on the main thread.
        let new = || unsafe { WKWebsiteDataStore::nonPersistentDataStore(main) };
        stores.entry(id).or_insert_with(new).clone()
    })
}

/// What the engine's callbacks know of the page.
pub(super) struct Visit {
    site: RefCell<Site>,
    /// Where it goes or has gone last, and whether nothing has answered there.
    target: RefCell<String>,
    has_failed: Cell<bool>,
    /// Whether anything has answered yet.
    has_shown: Cell<bool>,
    reports: Reports,
}

define_class!(
    /// Answers for the app whatever the page asks for, and reports what it
    /// shows.
    // SAFETY: NSObject asks nothing of its subclasses, and this one does not
    // implement `Drop`.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Visit]
    pub(super) struct Guide;

    unsafe impl NSObjectProtocol for Guide {}

    impl Guide {
        #[unsafe(method(observeValueForKeyPath:ofObject:change:context:))]
        fn changed(
            &self,
            _: Option<&NSString>,
            view: Option<&AnyObject>,
            _: Option<&NSDictionary>,
            _: *mut c_void,
        ) {
            if let Some(view) = view.and_then(|view| view.downcast_ref::<WKWebView>()) {
                self.report(view);
            }
        }
    }

    unsafe impl WKNavigationDelegate for Guide {
        #[unsafe(method(webView:decidePolicyForNavigationAction:decisionHandler:))]
        fn decide_navigation(
            &self,
            _: &WKWebView,
            action: &WKNavigationAction,
            decide: &DynBlock<dyn Fn(WKNavigationActionPolicy)>,
        ) {
            decide.call((if self.allows(action) {
                WKNavigationActionPolicy::Allow
            } else {
                WKNavigationActionPolicy::Cancel
            },));
        }

        #[unsafe(method(webView:decidePolicyForNavigationResponse:decisionHandler:))]
        fn decide_response(
            &self,
            _: &WKWebView,
            response: &WKNavigationResponse,
            decide: &DynBlock<dyn Fn(WKNavigationResponsePolicy)>,
        ) {
            decide.call((if is_file(response) {
                self.event(PageEvent::SavesFile);
                WKNavigationResponsePolicy::Cancel
            } else {
                WKNavigationResponsePolicy::Allow
            },));
        }

        #[unsafe(method(webView:didCommitNavigation:))]
        fn committed(&self, view: &WKWebView, _: Option<&WKNavigation>) {
            self.ivars().has_failed.set(false);
            self.ivars().has_shown.set(true);
            self.event(PageEvent::Answers(true));
            let _ = self.ivars().reports.send(Report::Ready);
            self.report(view);
        }

        #[unsafe(method(webView:didFailProvisionalNavigation:withError:))]
        fn failed(&self, view: &WKWebView, _: Option<&WKNavigation>, error: &NSError) {
            match Failure::of(error) {
                Failure::Ended => {}
                Failure::Unanswered => {
                    self.ivars().has_failed.set(true);
                    self.report(view);
                    self.event(PageEvent::Answers(false));
                }
                Failure::Broken(why) => {
                    self.ivars().has_failed.set(true);
                    self.report(view);
                    let _ = self.ivars().reports.send(Report::Stopped(why));
                }
            }
        }

        #[unsafe(method(webViewWebContentProcessDidTerminate:))]
        fn terminated(&self, _: &WKWebView) {
            let why = Report::Stopped("The page has ended unexpectedly.");
            let _ = self.ivars().reports.send(why);
        }
    }

    // A dialog or a file picker takes a method that is not here.
    unsafe impl WKUIDelegate for Guide {
        #[unsafe(method_id(webView:createWebViewWithConfiguration:forNavigationAction:windowFeatures:))]
        fn open_window(
            &self,
            _: &WKWebView,
            _: &WKWebViewConfiguration,
            action: &WKNavigationAction,
            _: &WKWindowFeatures,
        ) -> Option<Retained<WKWebView>> {
            // The engine asks only after a click of the user.
            // SAFETY: the engine hands over a complete action.
            let address = unsafe { action.request() }.URL();
            self.event(PageEvent::AsksForWindow(address_of(address.as_deref())));
            None
        }

        #[unsafe(method(webView:requestMediaCapturePermissionForOrigin:initiatedByFrame:type:decisionHandler:))]
        fn decide_capture(
            &self,
            _: &WKWebView,
            _: &WKSecurityOrigin,
            _: &WKFrameInfo,
            _: WKMediaCaptureType,
            decide: &DynBlock<dyn Fn(WKPermissionDecision)>,
        ) {
            decide.call((WKPermissionDecision::Deny,));
        }
    }
);

/// Why a page has not appeared.
enum Failure {
    /// Another address, or a refusal, has ended it.
    Ended,
    /// Nothing has answered.
    Unanswered,
    Broken(&'static str),
}

impl Failure {
    fn of(error: &NSError) -> Self {
        // SAFETY: a constant of the system.
        if *error.domain() != *unsafe { NSURLErrorDomain } {
            // The engine's own: a file, or an address that the app has refused.
            return Self::Ended;
        }
        match error.code() {
            // Cancelled.
            -999 => Self::Ended,
            // Timed out, no such host, no connection, one that was lost, no
            // name service, no network, and an answer that is none: a forward
            // accepts what its host's port then refuses.
            -1001 | -1003 | -1004 | -1005 | -1006 | -1009 | -1011 | -1017 => Self::Unanswered,
            -1206..=-1200 => Self::Broken("The page's certificate is not trusted here."),
            _ => Self::Broken("The page could not be loaded."),
        }
    }
}

/// Whether an answer is a file to save rather than something to show.
fn is_file(response: &WKNavigationResponse) -> bool {
    // SAFETY: the engine hands over a complete answer.
    let (is_shown, answer) = unsafe { (response.canShowMIMEType(), response.response()) };
    let disposition = answer
        .downcast_ref::<NSHTTPURLResponse>()
        .and_then(|answer| {
            answer.valueForHTTPHeaderField(&NSString::from_str("Content-Disposition"))
        })
        .map(|value| value.to_string().to_ascii_lowercase());
    !is_shown || disposition.is_some_and(|value| value.trim_start().starts_with("attachment"))
}

fn request_for(address: &str) -> Option<Retained<NSURLRequest>> {
    let address = NSURL::URLWithString(&NSString::from_str(address))?;
    Some(NSURLRequest::requestWithURL(&address))
}

impl Guide {
    fn event(&self, event: PageEvent) {
        let _ = self.ivars().reports.send(Report::Event(event));
    }

    fn report(&self, view: &WKWebView) {
        let visit = self.ivars();
        let has_failed = visit.has_failed.get();
        // SAFETY: called on the main thread, like all of the view.
        let page = unsafe {
            PageState {
                // The view goes back to what it showed before.
                address: if has_failed {
                    visit.target.borrow().clone()
                } else {
                    address_of(view.URL().as_deref())
                },
                title: view
                    .title()
                    .filter(|_| !has_failed)
                    .map(|title| title.to_string())
                    .unwrap_or_default(),
                can_go_back: view.canGoBack(),
                can_go_forward: view.canGoForward(),
                is_loading: view.isLoading(),
            }
        };
        let _ = visit.reports.send(Report::Page(page));
    }

    fn allows(&self, action: &WKNavigationAction) -> bool {
        // SAFETY: the engine hands over a complete action. The question about a
        // download is newer than the first systems the app runs on.
        let (address, frame) = unsafe {
            if action.respondsToSelector(sel!(shouldPerformDownload))
                && action.shouldPerformDownload()
            {
                self.event(PageEvent::SavesFile);
                return false;
            }
            let address = address_of(action.request().URL().as_deref());
            (address, action.targetFrame())
        };
        match frame {
            // SAFETY: as above.
            Some(frame) if unsafe { frame.isMainFrame() } => {
                let next = self.ivars().site.borrow().home.next(&address);
                match next {
                    Next::Load => {
                        self.ivars().target.replace(address);
                        true
                    }
                    Next::Host(address) => {
                        // The engine names a click that a script has made like
                        // one of the user.
                        let by_click = false;
                        self.event(PageEvent::Leads { address, by_click });
                        false
                    }
                    Next::Refuse => false,
                }
            }
            Some(_) => is_web(&address),
            // It is for a window of its own, which `open_window` is asked for.
            None => true,
        }
    }

    /// Takes over another page, and returns the request for it.
    pub(super) fn replace(&self, site: &Site) -> Option<Retained<NSURLRequest>> {
        let address = site.address.as_str();
        self.ivars().target.replace(address.to_owned());
        self.ivars().site.replace(site.clone());
        request_for(address)
    }

    /// The request for what has not answered, if that is what is shown. The
    /// engine loads again only what has.
    pub(super) fn unanswered_request(&self) -> Option<Retained<NSURLRequest>> {
        let visit = self.ivars();
        let is_unanswered = visit.has_failed.get() || !visit.has_shown.get();
        is_unanswered.then(|| request_for(&visit.target.borrow()))?
    }

    fn watch(&self, view: &WKWebView) {
        for path in OBSERVED {
            // SAFETY: the view has these, and `leave` ends it before either is
            // gone.
            unsafe {
                view.addObserver_forKeyPath_options_context(
                    self,
                    &NSString::from_str(path),
                    NSKeyValueObservingOptions::empty(),
                    null_mut(),
                );
            }
        }
    }

    /// Lets go of the view, which the window can keep a little longer.
    pub(super) fn leave(&self, view: &WKWebView) {
        for path in OBSERVED {
            // SAFETY: `watch` has added it.
            unsafe { view.removeObserver_forKeyPath(self, &NSString::from_str(path)) };
        }
        // SAFETY: called on the main thread, like all of the view.
        unsafe { view.stopLoading() };
    }
}

/// Opens the page, which loads once its view has its place.
pub(super) fn open(
    main: MainThreadMarker,
    site: Site,
    reports: Reports,
) -> Result<Shown, SharedString> {
    let request = request_for(site.address.as_str())
        .ok_or_else(|| explain("it does not take the page's address"))?;
    let store = store(main, site.store_id());
    let guide = Guide::alloc(main).set_ivars(Visit {
        target: RefCell::new(site.address.as_str().to_owned()),
        site: RefCell::new(site),
        has_failed: Cell::new(false),
        has_shown: Cell::new(false),
        reports,
    });
    // SAFETY: NSObject's initializer, with the instance variables set.
    let guide: Retained<Guide> = unsafe { msg_send![super(guide), init] };
    // SAFETY: called on the main thread, and the engine keeps what it needs of
    // what is passed, except for its delegates, which `Shown` keeps. What newer
    // systems have is set where there is such a thing.
    let view = unsafe {
        let configuration = WKWebViewConfiguration::new(main);
        configuration.setWebsiteDataStore(&store);
        let preferences = configuration.preferences();
        preferences.setJavaScriptCanOpenWindowsAutomatically(false);
        // It would ask a service about addresses.
        preferences.setFraudulentWebsiteWarningEnabled(false);
        if preferences.respondsToSelector(sel!(_setScreenCaptureEnabled:)) {
            let _: () = msg_send![&*preferences, _setScreenCaptureEnabled: false];
        }
        let view = EngineView::open(main, request, &configuration, &KEPT_ENTRIES);
        view.setNavigationDelegate(Some(ProtocolObject::from_ref(&*guide)));
        view.setUIDelegate(Some(ProtocolObject::from_ref(&*guide)));
        if view.respondsToSelector(sel!(setInspectable:)) {
            // With the tools of the system's browser.
            view.setInspectable(true);
        }
        view
    };
    guide.watch(&view);
    Ok(Shown {
        view,
        delegate: Delegate::Page(guide),
    })
}
