//! The document in WebView2.
//!
//! What keeps the document to itself, besides its headers:
//! - every request goes to [`Served::answer`], which knows the document with its files and, for the built-in player, its recording;
//! - every navigation, window, download, dialog, permission and other program
//!   the document asks for is refused by an event handler;
//! - WebRTC, which no event reports, is taken out of the document, and the
//!   engine lets it out through a proxy only;
//! - the engine's proxy and name service lead nowhere, for whatever is left,
//!   such as the engine's own services;
//! - it runs in private mode, with the bridges between a page and an app off.
use super::{
    super::policy::{headers, is_part_of_document, may_load, player_headers, REMOVE_INTERFACES},
    *,
};

/// No server listens on port 1, and `<-loopback>` sends the host's own
/// addresses there too. The other switches keep WebRTC from going past the
/// proxy and turn off the engine's services that would otherwise try.
const ARGUMENTS: &str = concat!(
    "--proxy-server=http://127.0.0.1:1 ",
    "--proxy-bypass-list=<-loopback> ",
    "--host-resolver-rules=\"MAP * ~NOTFOUND\" ",
    "--webrtc-ip-handling-policy=disable_non_proxied_udp ",
    "--disable-background-networking ",
    "--disable-component-update ",
    "--disable-domain-reliability ",
    "--disable-sync ",
    "--no-pings ",
    "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection"
);

pub(super) const ENGINE: Engine = Engine {
    folder: "document-engine-1",
    arguments: ARGUMENTS,
};

/// The entries of the engine's menu that concern the document's text.
const KEPT_ENTRIES: [&str; 7] = [
    "undo",
    "redo",
    "cut",
    "copy",
    "paste",
    "pasteAsPlainText",
    "selectAll",
];

/// What the engine's event handlers know of the document.
pub(super) struct Served {
    /// Where the document and its files are. The name is one that no name
    /// service may resolve (RFC 6761), and random, so documents share no origin.
    origin: String,
    /// The document's own address there.
    pub(super) address: String,
    document: RefCell<HtmlDocument>,
    player: Option<media::Player>,
    environment: ICoreWebView2Environment10,
    pub(super) reports: Reports,
    has_loaded: Cell<bool>,
    is_painted: Cell<bool>,
}

impl Served {
    pub(super) fn new(
        document: HtmlDocument,
        player: Option<media::Player>,
        environment: ICoreWebView2Environment10,
        reports: Reports,
    ) -> Self {
        let origin = format!("https://{}.invalid/", uuid::Uuid::new_v4().simple());
        Self {
            address: document.address(&origin),
            origin,
            document: RefCell::new(document),
            player,
            environment,
            reports,
            has_loaded: Cell::new(false),
            is_painted: Cell::new(false),
        }
    }

    /// Tells what there is of the document by now.
    fn report(&self) {
        let report = match (self.has_loaded.get(), self.is_painted.get()) {
            (true, true) => Report::Ready,
            (true, false) => Report::Loaded,
            (false, _) => return,
        };
        let _ = self.reports.send(report);
    }

    /// Takes over another version, and returns whether it is one.
    pub(super) fn replace(&self, document: &HtmlDocument) -> bool {
        if self.player.is_some() {
            return false;
        }
        let is_new = *self.document.borrow() != *document;
        self.document.replace(document.clone());
        is_new
    }

    /// The answer to a request: the document or one of its files for its own
    /// addresses, and an empty refusal for any other.
    fn answer(&self, address: &str) -> WinResult<ICoreWebView2WebResourceResponse> {
        let document = self.document.borrow();
        // A player has no address but the one, and its recording.
        let is_known = self.player.is_none() || address == self.address;
        let answer = document.answer(if is_known { address } else { "" }, &self.origin);
        let mut content: Option<IStream> = None;
        let mut lines = String::new();
        if let Some(mime) = answer.mime {
            // SAFETY: the stream copies the content.
            content = unsafe { SHCreateMemStream(Some(answer.body)) };
            let fields = if self.player.is_some() {
                player_headers()
            } else {
                headers(mime)
            };
            for (name, value) in fields {
                lines.push_str(name);
                lines.push_str(": ");
                lines.push_str(value);
                lines.push_str("\r\n");
            }
        }
        // SAFETY: called on the environment's thread.
        unsafe {
            self.environment.CreateWebResourceResponse(
                content.as_ref(),
                answer.status.into(),
                &HSTRING::from(answer.reason),
                &HSTRING::from(lines.trim_end()),
            )
        }
    }
}

impl Shown {
    /// Leaves the document nothing but itself.
    pub(super) fn confine_document(&self, served: &Rc<Served>) -> WinResult<()> {
        self.close_settings()?;
        self.refuse_requests(served)?;
        self.follow_paint(served)
    }

    /// Hears when the document is painted for the first time, which is after it
    /// has loaded. No event of the engine's own interface says so. That one of
    /// its frames can be meant makes no difference to what is seen.
    fn follow_paint(&self, served: &Rc<Served>) -> WinResult<()> {
        let mut token = 0;
        let engine = &self.surface.engine;
        // SAFETY: called on the engine's thread, like all of it.
        unsafe {
            let known = served.clone();
            engine
                .GetDevToolsProtocolEventReceiver(::windows::core::w!("Page.lifecycleEvent"))?
                .add_DevToolsProtocolEventReceived(
                    &DevToolsProtocolEventReceivedEventHandler::create(Box::new(move |_, args| {
                        let Some(args) = args else { return Ok(()) };
                        let event = text(|value| args.ParameterObjectAsJson(value))?;
                        if !known.is_painted.get() && event.contains(r#""firstPaint""#) {
                            known.is_painted.set(true);
                            known.report();
                        }
                        Ok(())
                    })),
                    &mut token,
                )?;
            for (method, parameters) in [
                ("Page.enable", "{}"),
                ("Page.setLifecycleEventsEnabled", r#"{"enabled":true}"#),
            ] {
                engine.CallDevToolsProtocolMethod(
                    &HSTRING::from(method),
                    &HSTRING::from(parameters),
                    None::<&ICoreWebView2CallDevToolsProtocolMethodCompletedHandler>,
                )?;
            }
        }
        Ok(())
    }

    /// Turns off what a document has no use for, and what the engine offers
    /// besides showing it.
    fn close_settings(&self) -> WinResult<()> {
        unsafe {
            let settings = self.surface.engine.Settings()?;
            settings.SetAreHostObjectsAllowed(false)?;
            settings.SetIsWebMessageEnabled(false)?;
            settings.SetAreDevToolsEnabled(false)?;
            settings.SetAreDefaultScriptDialogsEnabled(false)?;
            settings.SetIsStatusBarEnabled(false)?;
            settings.SetIsBuiltInErrorPageEnabled(false)?;
            let settings = settings.cast::<ICoreWebView2Settings8>()?;
            settings.SetAreBrowserAcceleratorKeysEnabled(false)?;
            settings.SetIsPasswordAutosaveEnabled(false)?;
            settings.SetIsGeneralAutofillEnabled(false)?;
            settings.SetIsSwipeNavigationEnabled(false)?;
            // It would ask a service about addresses.
            settings.SetIsReputationCheckingRequired(false)?;
        }
        Ok(())
    }

    /// Whatever a handler cannot find out, it refuses: one that fails instead
    /// lets the engine go on.
    fn refuse_requests(&self, served: &Rc<Served>) -> WinResult<()> {
        let mut token = 0;
        let engine = &self.surface.engine;
        unsafe {
            let known = served.clone();
            engine
                .cast::<ICoreWebView2_22>()?
                .AddWebResourceRequestedFilterWithRequestSourceKinds(
                    ::windows::core::w!("*"),
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
                    COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL,
                )?;
            engine.add_WebResourceRequested(
                &WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
                    let Some(args) = args else { return Ok(()) };
                    let address = text(|value| args.Request()?.Uri(value)).unwrap_or_default();
                    if let Some(player) = known
                        .player
                        .as_ref()
                        .filter(|player| player.matches(&address, &known.origin))
                    {
                        let request = args.Request()?;
                        if text(|v| request.Method(v)).is_ok_and(|method| method == "GET") {
                            let range = text(|out| {
                                request
                                    .Headers()?
                                    .GetHeader(::windows::core::w!("Range"), out)
                            })
                            .unwrap_or_else(|_| "bytes=0-".into());
                            let deferral = args.GetDeferral()?;
                            let args = args.clone();
                            let environment = known.environment.clone();
                            // The callback returns on this same UI thread, including on failure.
                            player.serve(&range, move |reply| {
                                let mut lines = String::new();
                                for (name, value) in reply.fields {
                                    lines.push_str(&format!("{name}: {value}\r\n"));
                                }
                                let reason = match reply.status {
                                    206 => "Partial Content",
                                    416 => "Range Not Satisfiable",
                                    _ => "Service Unavailable",
                                };
                                let stream = SHCreateMemStream(Some(reply.body));
                                if let Ok(response) = environment.CreateWebResourceResponse(
                                    stream.as_ref(),
                                    reply.status.into(),
                                    &HSTRING::from(reason),
                                    &HSTRING::from(lines.trim_end()),
                                ) {
                                    let _ = args.SetResponse(&response);
                                }
                                let _ = deferral.Complete();
                            });
                            return Ok(());
                        }
                    }
                    args.SetResponse(&known.answer(&address)?)
                })),
                &mut token,
            )?;

            let (origin, own) = (served.origin.clone(), served.address.clone());
            let surface = Rc::downgrade(&self.surface);
            engine.add_NavigationStarting(
                &NavigationStartingEventHandler::create(Box::new(move |_, args| {
                    let Some(args) = args else { return Ok(()) };
                    let mut kind = COREWEBVIEW2_NAVIGATION_KIND_NEW_DOCUMENT;
                    let _ = args
                        .cast::<ICoreWebView2NavigationStartingEventArgs3>()
                        .and_then(|args| args.NavigationKind(&mut kind));
                    let again = kind != COREWEBVIEW2_NAVIGATION_KIND_NEW_DOCUMENT;
                    let allowed = text(|value| args.Uri(value))
                        .is_ok_and(|address| may_load(&address, &origin, &own, again));
                    // What is dragged belongs to the document as it was.
                    if let Some(surface) = surface.upgrade().filter(|_| allowed) {
                        surface.cancel_drag();
                    }
                    args.SetCancel(!allowed)
                })),
                &mut token,
            )?;
            engine.add_FrameNavigationStarting(
                &NavigationStartingEventHandler::create(Box::new(|_, args| {
                    let Some(args) = args else { return Ok(()) };
                    let allowed = text(|value| args.Uri(value))
                        .is_ok_and(|address| is_part_of_document(&address));
                    args.SetCancel(!allowed)
                })),
                &mut token,
            )?;
            engine.add_NewWindowRequested(
                &NewWindowRequestedEventHandler::create(Box::new(|_, args| {
                    let Some(args) = args else { return Ok(()) };
                    // Handled without a window: there is none.
                    args.SetHandled(true)
                })),
                &mut token,
            )?;
            engine.add_PermissionRequested(
                &PermissionRequestedEventHandler::create(Box::new(|_, args| {
                    let Some(args) = args else { return Ok(()) };
                    args.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY)
                })),
                &mut token,
            )?;
            engine
                .cast::<ICoreWebView2_27>()?
                .add_ScreenCaptureStarting(
                    &ScreenCaptureStartingEventHandler::create(Box::new(|_, args| {
                        let Some(args) = args else { return Ok(()) };
                        args.SetCancel(true)?;
                        args.SetHandled(true)
                    })),
                    &mut token,
                )?;
            engine.cast::<ICoreWebView2_4>()?.add_DownloadStarting(
                &DownloadStartingEventHandler::create(Box::new(|_, args| {
                    let Some(args) = args else { return Ok(()) };
                    args.SetCancel(true)?;
                    args.SetHandled(true)
                })),
                &mut token,
            )?;
            engine
                .cast::<ICoreWebView2_18>()?
                .add_LaunchingExternalUriScheme(
                    &LaunchingExternalUriSchemeEventHandler::create(Box::new(|_, args| {
                        let Some(args) = args else { return Ok(()) };
                        args.SetCancel(true)
                    })),
                    &mut token,
                )?;
            engine
                .cast::<ICoreWebView2_11>()?
                .add_ContextMenuRequested(
                    &ContextMenuRequestedEventHandler::create(Box::new(|_, args| {
                        let Some(args) = args else { return Ok(()) };
                        let left = args
                            .MenuItems()
                            .and_then(|entries| keep_entries(&entries, &KEPT_ENTRIES));
                        args.SetHandled(left.unwrap_or(0) == 0)
                    })),
                    &mut token,
                )?;
            let known = served.clone();
            engine.add_NavigationCompleted(
                &NavigationCompletedEventHandler::create(Box::new(move |_, _| {
                    known.has_loaded.set(true);
                    known.report();
                    Ok(())
                })),
                &mut token,
            )?;
        }
        Ok(())
    }

    pub(super) async fn remove_interfaces(&self) -> WinResult<()> {
        let (sender, receiver) = oneshot::channel();
        let added = AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(
            move |result, _| {
                let _ = sender.send(result);
                Ok(())
            },
        ));
        unsafe {
            self.surface
                .engine
                .AddScriptToExecuteOnDocumentCreated(&HSTRING::from(REMOVE_INTERFACES), &added)?;
        }
        result_of(receiver).await
    }
}
