//! A web page in WebView2.
//!
//! It loads what it likes, in an engine process of its own and from a store of
//! its own machine's pages. What it may not do is refused by the engine's
//! events: windows, downloads, devices, other programs, and addresses that are
//! not the web's or that [`Home`] leaves to the window.
use super::*;
use splitty_client_core::pages::Next;

pub(super) const ENGINE: Engine = Engine {
    folder: "page-engine-1",
    // The engine's services stay off. What a page asks for goes its usual way.
    arguments: concat!(
        "--disable-background-networking ",
        "--disable-component-update ",
        "--disable-domain-reliability ",
        "--disable-sync ",
        "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection"
    ),
};

/// The entries of the engine's menu that stay in the page, copy something from
/// it, or lead to the system browser.
const KEPT_ENTRIES: [&str; 15] = [
    "back",
    "forward",
    "reload",
    "undo",
    "redo",
    "cut",
    "copy",
    "paste",
    "pasteAsPlainText",
    "selectAll",
    "copyLinkLocation",
    "copyImage",
    "copyImageLocation",
    "openLinkInNewWindow",
    "inspectElement",
];

/// A page and what the engine's event handlers know of it.
pub(super) struct Visit {
    site: RefCell<Site>,
    /// Where it goes or has gone last, and whether nothing has answered there.
    target: RefCell<String>,
    /// Where it wanted to go last and may not.
    refused: RefCell<Option<String>>,
    has_failed: Cell<bool>,
    /// Whether anything has answered yet.
    has_shown: Cell<bool>,
    /// The engine's number of the navigation that is under way.
    loading: Cell<Option<u64>>,
    pub(super) reports: Reports,
}

impl Visit {
    pub(super) fn new(site: Site, reports: Reports) -> Self {
        Self {
            target: RefCell::new(site.address.as_str().to_owned()),
            site: RefCell::new(site),
            refused: RefCell::default(),
            has_failed: Cell::new(false),
            has_shown: Cell::new(false),
            loading: Cell::new(None),
            reports,
        }
    }

    /// Where it is loaded from, or once more if nothing has answered there.
    pub(super) fn address(&self) -> String {
        self.target.borrow().clone()
    }

    pub(super) fn replace(&self, site: &Site) {
        self.target.replace(site.address.as_str().to_owned());
        self.site.replace(site.clone());
    }

    fn has_failed(&self) -> bool {
        self.has_failed.get()
    }

    /// Whether what is shown has not answered. The engine loads again only
    /// what has.
    pub(super) fn is_unanswered(&self) -> bool {
        self.has_failed() || !self.has_shown.get()
    }

    fn event(&self, event: PageEvent) {
        let _ = self.reports.send(Report::Event(event));
    }

    /// Reports what the engine shows.
    fn report(&self, engine: &ICoreWebView2) -> WinResult<()> {
        let (mut back, mut forward) = Default::default();
        // SAFETY: called on the engine's thread.
        unsafe {
            engine.CanGoBack(&mut back)?;
            engine.CanGoForward(&mut forward)?;
        }
        // The engine names an address that has not answered in its own words.
        let title = if self.has_failed() {
            String::new()
        } else {
            text(|value| unsafe { engine.DocumentTitle(value) })?
        };
        let _ = self.reports.send(Report::Page(PageState {
            address: text(|value| unsafe { engine.Source(value) })?,
            title,
            can_go_back: back.as_bool(),
            can_go_forward: forward.as_bool(),
            is_loading: self.loading.get().is_some(),
        }));
        Ok(())
    }
}

/// Whether nothing has answered, as opposed to an answer that is an error.
fn is_unanswered(status: COREWEBVIEW2_WEB_ERROR_STATUS) -> bool {
    [
        COREWEBVIEW2_WEB_ERROR_STATUS_SERVER_UNREACHABLE,
        COREWEBVIEW2_WEB_ERROR_STATUS_TIMEOUT,
        // A forward accepts what its host's port then refuses.
        COREWEBVIEW2_WEB_ERROR_STATUS_ERROR_HTTP_INVALID_SERVER_RESPONSE,
        COREWEBVIEW2_WEB_ERROR_STATUS_CONNECTION_ABORTED,
        COREWEBVIEW2_WEB_ERROR_STATUS_CONNECTION_RESET,
        COREWEBVIEW2_WEB_ERROR_STATUS_DISCONNECTED,
        COREWEBVIEW2_WEB_ERROR_STATUS_CANNOT_CONNECT,
        COREWEBVIEW2_WEB_ERROR_STATUS_HOST_NAME_NOT_RESOLVED,
    ]
    .contains(&status)
}

impl Shown {
    /// Lets a page load, and holds it to its place.
    pub(super) fn follow_page(&self, visit: &Rc<Visit>) -> WinResult<()> {
        self.set_up_page()?;
        self.follow_loading(visit)?;
        self.answer_what_is_refused(visit)?;
        self.refuse_what_leaves(visit)
    }

    fn set_up_page(&self) -> WinResult<()> {
        // SAFETY: called on the engine's thread.
        unsafe {
            let settings = self.surface.engine.Settings()?;
            settings.SetAreHostObjectsAllowed(false)?;
            settings.SetIsWebMessageEnabled(false)?;
            // It would name the forward of a host's page, and not its address.
            settings.SetIsStatusBarEnabled(false)?;
            let settings = settings.cast::<ICoreWebView2Settings8>()?;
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
    fn follow_loading(&self, visit: &Rc<Visit>) -> WinResult<()> {
        let mut token = 0;
        let engine = &self.surface.engine;
        unsafe {
            let known = visit.clone();
            let surface = Rc::downgrade(&self.surface);
            engine.add_NavigationStarting(
                &NavigationStartingEventHandler::create(Box::new(move |engine, args| {
                    let Some(args) = args else { return Ok(()) };
                    let address = text(|value| args.Uri(value)).unwrap_or_default();
                    let next = known.site.borrow().home.next(&address);
                    if next != Next::Load {
                        known.refused.replace(Some(address));
                        args.SetCancel(true)?;
                        if let Next::Host(address) = next {
                            // The engine counts what the app has it load as the
                            // user's own, and with it where that leads on.
                            let (mut is_users, mut is_redirected) = Default::default();
                            args.IsUserInitiated(&mut is_users)?;
                            args.IsRedirected(&mut is_redirected)?;
                            let by_click = is_users.as_bool() && !is_redirected.as_bool();
                            known.event(PageEvent::Leads { address, by_click });
                        }
                        return Ok(());
                    }
                    // What is dragged belongs to the page as it was.
                    if let Some(surface) = surface.upgrade() {
                        surface.cancel_drag();
                    }
                    known.target.replace(address);
                    let mut number = 0;
                    args.NavigationId(&mut number)?;
                    known.loading.set(Some(number));
                    engine.map_or(Ok(()), |engine| known.report(&engine))
                })),
                &mut token,
            )?;
            engine.add_FrameNavigationStarting(
                &NavigationStartingEventHandler::create(Box::new(|_, args| {
                    let Some(args) = args else { return Ok(()) };
                    let is_web =
                        text(|value| args.Uri(value)).is_ok_and(|address| is_web(&address));
                    args.SetCancel(!is_web)
                })),
                &mut token,
            )?;
            let known = visit.clone();
            engine.add_ContentLoading(
                &ContentLoadingEventHandler::create(Box::new(move |engine, args| {
                    let Some(args) = args else { return Ok(()) };
                    let mut is_error = Default::default();
                    args.IsErrorPage(&mut is_error)?;
                    known.has_failed.set(is_error.as_bool());
                    if !is_error.as_bool() {
                        known.has_shown.set(true);
                        known.event(PageEvent::Answers(true));
                        let _ = known.reports.send(Report::Ready);
                    }
                    engine.map_or(Ok(()), |engine| known.report(&engine))
                })),
                &mut token,
            )?;
            let known = visit.clone();
            engine.add_NavigationCompleted(
                &NavigationCompletedEventHandler::create(Box::new(move |engine, args| {
                    let Some(args) = args else { return Ok(()) };
                    let (mut status, mut number) = Default::default();
                    args.WebErrorStatus(&mut status)?;
                    args.NavigationId(&mut number)?;
                    // One that another has ended leaves that one under way.
                    if known.loading.get() == Some(number) {
                        known.loading.set(None);
                    }
                    if status == COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED {
                        // It was refused, or it led to what was.
                    } else if known.has_failed() && is_unanswered(status) {
                        known.event(PageEvent::Answers(false));
                    } else {
                        // The engine says itself what is wrong, such as a
                        // certificate, and lets the user go on.
                        known.event(PageEvent::Answers(true));
                        let _ = known.reports.send(Report::Ready);
                    }
                    engine.map_or(Ok(()), |engine| known.report(&engine))
                })),
                &mut token,
            )?;
            let known = visit.clone();
            engine.add_SourceChanged(
                &SourceChangedEventHandler::create(Box::new(move |engine, _| {
                    engine.map_or(Ok(()), |engine| known.report(&engine))
                })),
                &mut token,
            )?;
            let known = visit.clone();
            engine.add_HistoryChanged(
                &HistoryChangedEventHandler::create(Box::new(move |engine, _| {
                    engine.map_or(Ok(()), |engine| known.report(&engine))
                })),
                &mut token,
            )?;
            let known = visit.clone();
            engine.add_DocumentTitleChanged(
                &DocumentTitleChangedEventHandler::create(Box::new(move |engine, _| {
                    engine.map_or(Ok(()), |engine| known.report(&engine))
                })),
                &mut token,
            )?;
        }
        Ok(())
    }

    /// The engine asks a server for a page already while the app decides about
    /// it, and with the page's cookies. So whatever listens at an address that
    /// the app has refused would still hear of it.
    fn answer_what_is_refused(&self, visit: &Rc<Visit>) -> WinResult<()> {
        let mut token = 0;
        // SAFETY: called on the engine's thread.
        unsafe {
            let engine = self.surface.engine.cast::<ICoreWebView2_22>()?;
            engine.AddWebResourceRequestedFilterWithRequestSourceKinds(
                ::windows::core::w!("*"),
                COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT,
                COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_DOCUMENT,
            )?;
            let known = visit.clone();
            let environment = engine.Environment()?;
            engine.add_WebResourceRequested(
                &WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
                    let Some(args) = args else { return Ok(()) };
                    let address = text(|value| args.Request()?.Uri(value))?;
                    let mut refused = known.refused.borrow_mut();
                    if refused.take_if(|refused| *refused == address).is_none() {
                        return Ok(());
                    }
                    args.SetResponse(&environment.CreateWebResourceResponse(
                        None,
                        204,
                        ::windows::core::w!("No Content"),
                        ::windows::core::w!(""),
                    )?)
                })),
                &mut token,
            )?;
        }
        Ok(())
    }

    fn refuse_what_leaves(&self, visit: &Rc<Visit>) -> WinResult<()> {
        let mut token = 0;
        let engine = &self.surface.engine;
        unsafe {
            let known = visit.clone();
            engine.add_NewWindowRequested(
                &NewWindowRequestedEventHandler::create(Box::new(move |_, args| {
                    let Some(args) = args else { return Ok(()) };
                    // Handled without a window: there is none.
                    args.SetHandled(true)?;
                    let mut is_wanted = Default::default();
                    args.IsUserInitiated(&mut is_wanted)?;
                    if is_wanted.as_bool() {
                        known.event(PageEvent::AsksForWindow(text(|value| args.Uri(value))?));
                    }
                    Ok(())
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
            let known = visit.clone();
            engine.cast::<ICoreWebView2_4>()?.add_DownloadStarting(
                &DownloadStartingEventHandler::create(Box::new(move |_, args| {
                    let Some(args) = args else { return Ok(()) };
                    args.SetCancel(true)?;
                    args.SetHandled(true)?;
                    known.event(PageEvent::SavesFile);
                    Ok(())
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
        }
        Ok(())
    }
}
