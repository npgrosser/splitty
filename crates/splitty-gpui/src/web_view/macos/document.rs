//! The document in WKWebView.
//!
//! What keeps the document to itself, besides its headers:
//! - it has a scheme of its own, whose requests all go to [`Keeper::answer`],
//!   which knows only the document;
//! - content rules block every other request, and the engine is told that no
//!   host may be reached at all;
//! - every navigation, download and other program the document asks for is
//!   refused by the navigation delegate, and windows, dialogs and capture by
//!   the UI delegate, which offers none;
//! - WebRTC, which goes past all of these, is switched off. An engine without
//!   the switch runs no document;
//! - it keeps its data in memory, and the app gives it no message handler.
use super::{
    super::policy::{headers, is_own_address, is_part_of_document, may_load, REMOVE_INTERFACES},
    *,
};
use objc2_foundation::{NSData, NSDictionary, NSHTTPURLResponse, NSSet};

/// Exists only inside the document's own view. The engine takes a scheme that
/// an app serves for as trustworthy as `https`.
const SCHEME: &str = "splitty-document";

/// What the engine may load: what the document is made of. The store keeps the
/// compiled rules under their name, so other rules need another name.
const RULES: &str = r#"[
{"trigger": {"url-filter": ".*"}, "action": {"type": "block"}},
{"trigger": {"url-filter": "^splitty-document:"}, "action": {"type": "ignore-previous-rules"}},
{"trigger": {"url-filter": "^about:"}, "action": {"type": "ignore-previous-rules"}},
{"trigger": {"url-filter": "^data:"}, "action": {"type": "ignore-previous-rules"}},
{"trigger": {"url-filter": "^blob:"}, "action": {"type": "ignore-previous-rules"}}
]"#;
const RULES_NAME: &str = "splitty-document-1";

thread_local! {
    static COMPILED_RULES: RefCell<Option<Retained<WKContentRuleList>>> =
        const { RefCell::new(None) };
}

/// The entries of the engine's menu that concern the document's text. The
/// others lead out of the document.
const KEPT_ENTRIES: [&str; 2] = ["WKMenuItemIdentifierCopy", "WKMenuItemIdentifierPaste"];

async fn rules(main: MainThreadMarker) -> Result<Retained<WKContentRuleList>, SharedString> {
    if let Some(rules) = COMPILED_RULES.with_borrow(Clone::clone) {
        return Ok(rules);
    }
    let (sender, receiver) = oneshot::channel();
    {
        let sender = Cell::new(Some(sender));
        let compiled = RcBlock::new(move |rules: *mut WKContentRuleList, error: *mut NSError| {
            // SAFETY: each is an object that lives as long as the call, or null.
            let (rules, error) = unsafe { (Retained::retain(rules), error.as_ref()) };
            let result = rules.ok_or_else(|| match error {
                Some(error) => error.localizedDescription().to_string(),
                None => "its rules are missing".to_owned(),
            });
            if let Some(sender) = sender.take() {
                let _ = sender.send(result);
            }
        });
        // SAFETY: called on the main thread, and nothing passed is missing.
        unsafe {
            WKContentRuleListStore::defaultStore(main)
                .ok_or_else(|| explain("it has no place for its rules"))?
                .compileContentRuleListForIdentifier_encodedContentRuleList_completionHandler(
                    Some(&NSString::from_str(RULES_NAME)),
                    Some(&NSString::from_str(RULES)),
                    Some(&compiled),
                );
        }
    }
    let rules = receiver.await.map_err(explain)?.map_err(explain)?;
    COMPILED_RULES.set(Some(rules.clone()));
    Ok(rules)
}

/// What the engine's callbacks know of the document.
pub(super) struct Served {
    /// The document's own address. Its host is random, so documents share no
    /// origin.
    address: String,
    document: RefCell<Arc<str>>,
    reports: Reports,
}

define_class!(
    /// Serves the document, and answers for the app whatever it asks for.
    // SAFETY: NSObject asks nothing of its subclasses, and this one does not
    // implement `Drop`.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Served]
    pub(super) struct Keeper;

    unsafe impl NSObjectProtocol for Keeper {}

    unsafe impl WKURLSchemeHandler for Keeper {
        #[unsafe(method(webView:startURLSchemeTask:))]
        fn start_task(&self, _: &WKWebView, task: &ProtocolObject<dyn WKURLSchemeTask>) {
            self.answer(task);
        }

        #[unsafe(method(webView:stopURLSchemeTask:))]
        fn stop_task(&self, _: &WKWebView, _: &ProtocolObject<dyn WKURLSchemeTask>) {
            // A task is over as soon as it has started.
        }
    }

    unsafe impl WKNavigationDelegate for Keeper {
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

        #[unsafe(method(webView:didFinishNavigation:))]
        fn finished(&self, _: &WKWebView, _: Option<&WKNavigation>) {
            let _ = self.ivars().reports.send(Report::Ready);
        }

        #[unsafe(method(webViewWebContentProcessDidTerminate:))]
        fn terminated(&self, _: &WKWebView) {
            let why = Report::Stopped("The document has ended unexpectedly.");
            let _ = self.ivars().reports.send(why);
        }
    }

    // A window, a dialog or a file picker takes a method that is not here.
    unsafe impl WKUIDelegate for Keeper {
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

impl Keeper {
    /// Answers a request with the document for its own address, and with an
    /// empty refusal for any other.
    fn answer(&self, task: &ProtocolObject<dyn WKURLSchemeTask>) {
        let served = self.ivars();
        // SAFETY: the task has just started, so it takes an answer.
        let Some(url) = (unsafe { task.request() }).URL() else {
            return;
        };
        let own = is_own_address(&address_of(Some(&url)), &served.address);
        let (status, content, fields) = if own {
            let (names, values): (Vec<_>, Vec<_>) = headers()
                .into_iter()
                .map(|(name, value)| (NSString::from_str(name), NSString::from_str(value)))
                .unzip();
            let names: Vec<&NSString> = names.iter().map(|name| &**name).collect();
            let fields = NSDictionary::from_retained_objects(&names, &values);
            let content = NSData::with_bytes(served.document.borrow().as_bytes());
            (200, content, Some(fields))
        } else {
            (403, NSData::new(), None)
        };
        let response = NSHTTPURLResponse::initWithURL_statusCode_HTTPVersion_headerFields(
            NSHTTPURLResponse::alloc(),
            &url,
            status,
            Some(&NSString::from_str("HTTP/1.1")),
            fields.as_deref(),
        );
        let Some(response) = response else {
            return;
        };
        // SAFETY: as above, in the order that the engine expects.
        unsafe {
            task.didReceiveResponse(&response);
            task.didReceiveData(&content);
            task.didFinish();
        }
    }

    fn allows(&self, action: &WKNavigationAction) -> bool {
        // SAFETY: the engine hands over a complete action. The question about a
        // download is newer than the first systems the app runs on.
        unsafe {
            if action.respondsToSelector(sel!(shouldPerformDownload))
                && action.shouldPerformDownload()
            {
                return false;
            }
            let address = address_of(action.request().URL().as_deref());
            match action.targetFrame() {
                Some(frame) if frame.isMainFrame() => {
                    let again = matches!(
                        action.navigationType(),
                        WKNavigationType::Reload | WKNavigationType::BackForward
                    );
                    may_load(&address, &self.ivars().address, again)
                }
                Some(_) => is_part_of_document(&address),
                // It is for a window of its own.
                None => false,
            }
        }
    }
}

/// Turns off what only undocumented switches of the engine turn off.
///
/// # Errors
///
/// Fails without the one for WebRTC, which nothing else holds back. The other
/// ones double what the document's headers and the content rules say.
fn turn_off_undocumented(
    configuration: &WKWebViewConfiguration,
    preferences: &WKPreferences,
) -> Result<(), SharedString> {
    if !preferences.respondsToSelector(sel!(_setPeerConnectionEnabled:)) {
        return Err(explain(
            "this version of macOS cannot keep a document off the network",
        ));
    }
    // SAFETY: each sets a property that WebKit's own headers declare with the
    // type that is passed, and that this version has.
    unsafe {
        let _: () = msg_send![preferences, _setPeerConnectionEnabled: false];
        if preferences.respondsToSelector(sel!(_setMediaDevicesEnabled:)) {
            let _: () = msg_send![preferences, _setMediaDevicesEnabled: false];
        }
        if preferences.respondsToSelector(sel!(_setDNSPrefetchingEnabled:)) {
            let _: () = msg_send![preferences, _setDNSPrefetchingEnabled: false];
        }
        if configuration.respondsToSelector(sel!(_setAllowedNetworkHosts:)) {
            let none = NSSet::<NSString>::new();
            let _: () = msg_send![configuration, _setAllowedNetworkHosts: &*none];
        }
    }
    Ok(())
}

/// Opens the document, which loads once its view has its place.
pub(super) async fn open(
    main: MainThreadMarker,
    document: Arc<str>,
    reports: Reports,
) -> Result<Shown, SharedString> {
    let rules = rules(main).await?;
    let keeper = Keeper::alloc(main).set_ivars(Served {
        address: format!("{SCHEME}://{}/", uuid::Uuid::new_v4().simple()),
        document: RefCell::new(document),
        reports,
    });
    // SAFETY: NSObject's initializer, with the instance variables set.
    let keeper: Retained<Keeper> = unsafe { msg_send![super(keeper), init] };
    let address = NSString::from_str(&keeper.ivars().address);
    let address = NSURL::URLWithString(&address)
        .ok_or_else(|| explain("it does not take the document's address"))?;
    let request = NSURLRequest::requestWithURL(&address);
    // SAFETY: called on the main thread, and the engine keeps what it needs
    // of what is passed, except for its delegates, which the page keeps.
    let view = unsafe {
        let configuration = WKWebViewConfiguration::new(main);
        configuration.setURLSchemeHandler_forURLScheme(
            Some(ProtocolObject::from_ref(&*keeper)),
            &NSString::from_str(SCHEME),
        );
        configuration.setWebsiteDataStore(&WKWebsiteDataStore::nonPersistentDataStore(main));
        configuration.setAllowsAirPlayForMediaPlayback(false);
        let preferences = configuration.preferences();
        preferences.setJavaScriptCanOpenWindowsAutomatically(false);
        // It would ask a service about addresses.
        preferences.setFraudulentWebsiteWarningEnabled(false);
        turn_off_undocumented(&configuration, &preferences)?;
        let content = configuration.userContentController();
        content.addContentRuleList(&rules);
        content.addUserScript(
            &WKUserScript::initWithSource_injectionTime_forMainFrameOnly(
                WKUserScript::alloc(main),
                &NSString::from_str(REMOVE_INTERFACES),
                WKUserScriptInjectionTime::AtDocumentStart,
                false,
            ),
        );
        let view = EngineView::open(main, request, &configuration, &KEPT_ENTRIES);
        view.setNavigationDelegate(Some(ProtocolObject::from_ref(&*keeper)));
        view.setUIDelegate(Some(ProtocolObject::from_ref(&*keeper)));
        view
    };
    Ok(Shown {
        view,
        delegate: Delegate::Document(keeper),
    })
}

impl Keeper {
    /// Takes over another version, and returns whether it is one.
    pub(super) fn replace(&self, document: &Arc<str>) -> bool {
        let served = self.ivars();
        let is_new = *served.document.borrow() != *document;
        served.document.replace(document.clone());
        is_new
    }
}
