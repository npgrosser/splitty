//! The document in WebView2, which draws into a visual of the window.
//!
//! What keeps the document to itself, besides its headers:
//! - every request goes to [`Served::answer`], which knows only the document;
//! - every navigation, window, download, dialog, permission and other program
//!   the document asks for is refused by an event handler;
//! - what the user drags in the document stays in it ([`Drag`]);
//! - WebRTC, which no event reports, is taken out of the document, and the
//!   engine lets it out through a proxy only;
//! - the engine's proxy and name service lead nowhere, for whatever is left,
//!   such as the engine's own services;
//! - it runs in private mode, with the bridges between a page and an app off.
mod drag;

use self::drag::Drag;
use super::{
    policy::{headers, is_own_address, is_part_of_document, may_load, REMOVE_INTERFACES},
    *,
};
use ::windows::{
    core::{Interface, Result as WinResult, HRESULT, HSTRING, PCWSTR, PWSTR},
    Win32::{
        Foundation::{E_FAIL, E_NOINTERFACE, HWND, LPARAM, RECT},
        System::{Com::IStream, SystemServices::MK_LBUTTON},
        UI::{
            Input::KeyboardAndMouse::{GetKeyState, VIRTUAL_KEY, VK_ESCAPE, VK_LBUTTON},
            Shell::SHCreateMemStream,
            WindowsAndMessaging::{
                LoadCursorW, HCURSOR, IDC_ARROW, IDC_NO, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN,
                WM_LBUTTONUP, WM_MOUSEMOVE,
            },
        },
    },
};
use gpui_platform_windows::{CompositedView, ViewHost, ViewMouse};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    cell::{Cell, RefCell},
    future::Future,
    ptr::NonNull,
    rc::{Rc, Weak},
    result::Result,
};
use tokio::sync::oneshot;
use webview2_com::{Microsoft::Web::WebView2::Win32::*, *};

pub(super) const AVAILABLE: bool = true;

/// No server listens on port 1, and `<-loopback>` sends the host's own
/// addresses there too. The other switches keep WebRTC from going past the
/// proxy and turn off the engine's services that would otherwise try.
const ENGINE_ARGUMENTS: &str = concat!(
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

/// The engine shares its folder between the app's processes, which must then
/// give the same arguments: another set of them needs another name. A test is
/// another program, which the engine does not let in beside a running app.
const FOLDER: &str = if cfg!(test) {
    "document-engine-test"
} else {
    "document-engine-1"
};

const HRESULT_FILE_NOT_FOUND: HRESULT = HRESULT(0x80070002u32 as i32);
const HRESULT_INVALID_STATE: HRESULT = HRESULT(0x8007139Fu32 as i32);

thread_local! {
    static ENVIRONMENT: RefCell<Option<ICoreWebView2Environment10>> = const { RefCell::new(None) };
}

fn explain(error: ::windows::core::Error) -> SharedString {
    match error.code() {
        HRESULT_FILE_NOT_FOUND => {
            "The Microsoft Edge WebView2 Runtime is not installed. Install it to run documents."
                .into()
        }
        // The folder is in use with other arguments.
        HRESULT_INVALID_STATE => {
            "Another version of Splitty is running documents. Stop them there to run this one."
                .into()
        }
        // It lacks something that a document is held back with.
        E_NOINTERFACE => {
            "The Microsoft Edge WebView2 Runtime is too old. Update it to run documents.".into()
        }
        _ => format!("The web engine did not start: {error}").into(),
    }
}

/// Waits for a result that the engine hands to a callback.
async fn result_of<T>(receiver: oneshot::Receiver<WinResult<T>>) -> WinResult<T> {
    receiver.await.unwrap_or_else(|_| Err(E_FAIL.into()))
}

async fn environment() -> WinResult<ICoreWebView2Environment10> {
    if let Some(environment) = ENVIRONMENT.with_borrow(Clone::clone) {
        return Ok(environment);
    }
    let folder = std::env::var_os("LOCALAPPDATA")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("com.splitty.app")
        .join(FOLDER);
    let options = CoreWebView2EnvironmentOptions::default();
    // SAFETY: the options are not shared with the engine yet.
    unsafe {
        options.set_additional_browser_arguments(ENGINE_ARGUMENTS.into());
        options.set_are_browser_extensions_enabled(false);
        // Crash reports stay on this computer.
        options.set_is_custom_crash_reporting_enabled(true);
    }
    let options: ICoreWebView2EnvironmentOptions = options.into();
    let (sender, receiver) = oneshot::channel();
    let created = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(
        move |result, environment| {
            let result = result.and_then(|()| {
                environment
                    .ok_or_else(|| E_FAIL.into())
                    .and_then(|environment| environment.cast())
            });
            let _ = sender.send(result);
            Ok(())
        },
    ));
    // SAFETY: called on the window's thread, which has a message loop.
    unsafe {
        CreateCoreWebView2EnvironmentWithOptions(
            PCWSTR::null(),
            &HSTRING::from(folder.as_os_str()),
            &options,
            &created,
        )?;
    }
    let environment: ICoreWebView2Environment10 = result_of(receiver).await?;
    ENVIRONMENT.set(Some(environment.clone()));
    Ok(environment)
}

async fn controller(
    environment: &ICoreWebView2Environment10,
    parent: HWND,
) -> WinResult<ICoreWebView2CompositionController> {
    let (sender, receiver) = oneshot::channel();
    let created = CreateCoreWebView2CompositionControllerCompletedHandler::create(Box::new(
        move |result, controller| {
            let controller: WinResult<ICoreWebView2CompositionController> =
                result.and_then(|()| controller.ok_or_else(|| E_FAIL.into()));
            if let Err(Ok(late)) = sender.send(controller) {
                // Nobody waits any more: the engine must not stay.
                if let Ok(late) = late.cast::<ICoreWebView2Controller>() {
                    // SAFETY: the engine handed it over on this thread.
                    unsafe { late.Close() }?;
                }
            }
            Ok(())
        },
    ));
    // SAFETY: the window is alive, and this is its thread.
    unsafe {
        let options = environment.CreateCoreWebView2ControllerOptions()?;
        options.SetIsInPrivateModeEnabled(true)?;
        environment
            .CreateCoreWebView2CompositionControllerWithOptions(parent, &options, &created)?;
    }
    result_of(receiver).await
}

/// What the engine's event handlers know of the document.
struct Served {
    /// The document's own address. The name is one that no name service may
    /// resolve (RFC 6761), and random, so documents share no origin.
    address: String,
    document: RefCell<Arc<str>>,
    environment: ICoreWebView2Environment10,
    reports: Reports,
}

impl Served {
    /// The answer to a request: the document for its own address, and an empty
    /// refusal for any other.
    fn answer(&self, address: &str) -> WinResult<ICoreWebView2WebResourceResponse> {
        let own = is_own_address(address, &self.address);
        let (status, reason) = if own { (200, "OK") } else { (403, "Forbidden") };
        let mut content: Option<IStream> = None;
        let mut lines = String::new();
        if own {
            // SAFETY: the stream copies the text.
            content = unsafe { SHCreateMemStream(Some(self.document.borrow().as_bytes())) };
            for (name, value) in headers() {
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
                status,
                &HSTRING::from(reason),
                &HSTRING::from(lines.trim_end()),
            )
        }
    }
}

/// Reads a string that an engine's getter returns.
fn text(get: impl FnOnce(*mut PWSTR) -> WinResult<()>) -> WinResult<String> {
    let mut value = PWSTR::null();
    get(&mut value)?;
    Ok(take_pwstr(value))
}

/// The document, as the window embeds it.
struct Surface {
    controller: ICoreWebView2Controller,
    composition: ICoreWebView2CompositionController5,
    engine: ICoreWebView2,
    served: Rc<Served>,
    host: RefCell<Option<ViewHost>>,
    drag: RefCell<Option<Rc<Drag>>>,
    /// Whether the window shows any of the document.
    visible: Cell<bool>,
    /// Whether the document has been loaded.
    started: Cell<bool>,
}

impl Surface {
    fn host(&self) -> Option<ViewHost> {
        self.host.borrow().clone()
    }

    fn show_document(&self) {
        let address = HSTRING::from(self.served.address.as_str());
        if unsafe { self.engine.Navigate(&address) }.is_err() {
            let why = Report::Stopped("The document could not be loaded.");
            let _ = self.served.reports.send(why);
        }
    }

    /// Takes over what the user has begun to drag.
    fn begin_drag(&self, args: &ICoreWebView2DragStartingEventArgs) -> WinResult<()> {
        // A document can take its time until it lets something be dragged. By
        // then the user may have let go of it, or the window hidden it.
        let is_held = unsafe { GetKeyState(VK_LBUTTON.0.into()) } < 0;
        if is_held && self.visible.get() {
            let mut window = HWND::default();
            unsafe { self.controller.ParentWindow(&mut window) }?;
            let drag = Drag::begin(self.composition.clone(), window, args)?;
            self.drag.replace(Some(Rc::new(drag)));
        }
        Ok(())
    }

    /// Returns whether there was anything to cancel.
    fn cancel_drag(&self) -> bool {
        let is_cancelled = self.drag.take().is_some();
        if let Some(host) = self.host().filter(|_| is_cancelled) {
            host.cursor_changed();
        }
        is_cancelled
    }

    /// Hands the mouse to what the user drags. Returns whether that has used
    /// the message.
    fn drag(&self, input: &ViewMouse) -> bool {
        // The engine can call back while it is asked, and that can cancel the
        // drag, which then ends with this function.
        let Some(drag) = self.drag.borrow().clone() else {
            return false;
        };
        let host = self.host();
        let is_inside = || {
            host.as_ref()
                .is_some_and(|host| host.is_reached_at(input.position))
        };
        let is_held = input.keys & MK_LBUTTON.0 != 0;
        let is_press = matches!(input.message, WM_LBUTTONDOWN | WM_LBUTTONDBLCLK);
        let is_used = if input.message == WM_LBUTTONUP {
            let is_inside = is_inside();
            drag.follow(input, is_inside);
            if self.drag.take().is_some() && is_inside {
                drag.let_go(input);
            }
            true
        } else if is_held && !is_press {
            if input.message == WM_MOUSEMOVE {
                drag.follow(input, is_inside());
            }
            true
        } else {
            // The button was released where the window did not hear of it.
            self.drag.take();
            false
        };
        drop(drag);
        if let Some(host) = host {
            host.cursor_changed();
        }
        is_used
    }
}

impl CompositedView for Surface {
    fn attach(&self, visual: &::windows::core::IUnknown, host: ViewHost) -> WinResult<()> {
        self.host.replace(Some(host));
        unsafe { self.composition.SetRootVisualTarget(visual) }
    }

    fn detach(&self) {
        self.host.replace(None);
        self.show(false);
        let _ = unsafe {
            self.composition
                .SetRootVisualTarget(None::<&::windows::core::IUnknown>)
        };
    }

    fn place(&self, bounds: RECT, scale_factor: f32) {
        unsafe {
            if let Ok(controller) = self.controller.cast::<ICoreWebView2Controller3>() {
                let _ = controller.SetRasterizationScale(scale_factor.into());
            }
            let _ = self.controller.SetBounds(bounds);
        }
    }

    fn show(&self, visible: bool) {
        if self.visible.replace(visible) != visible {
            let _ = unsafe { self.controller.SetIsVisible(visible) };
        }
        if !visible {
            self.drag.take();
        }
        // It may measure itself while it loads, so it waited for its place.
        if visible && !self.started.replace(true) {
            self.show_document();
        }
    }

    fn window_moved(&self) {
        let _ = unsafe { self.controller.NotifyParentWindowPositionChanged() };
    }

    fn mouse(&self, input: ViewMouse) {
        if self.drag(&input) {
            return;
        }
        // The engine names the messages and the keys with the system's numbers.
        let _ = unsafe {
            self.composition.SendMouseInput(
                COREWEBVIEW2_MOUSE_EVENT_KIND(input.message as i32),
                COREWEBVIEW2_MOUSE_EVENT_VIRTUAL_KEYS(input.keys as i32),
                input.data,
                input.position,
            )
        };
    }

    fn cursor(&self) -> Option<HCURSOR> {
        if let Some(drag) = &*self.drag.borrow() {
            let name = if drag.is_welcome() { IDC_ARROW } else { IDC_NO };
            return unsafe { LoadCursorW(None, name) }.ok();
        }
        let mut cursor = HCURSOR::default();
        unsafe { self.composition.Cursor(&mut cursor) }.ok()?;
        (!cursor.is_invalid()).then_some(cursor)
    }

    fn focus(&self) {
        let _ = unsafe {
            self.controller
                .MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC)
        };
    }
}

/// A document in the engine. Dropping it ends the document.
pub(super) struct Page {
    /// What [`NativeView::new`] takes a pointer to.
    view: Rc<dyn CompositedView>,
    surface: Rc<Surface>,
}

impl Drop for Page {
    fn drop(&mut self) {
        // The handlers go with the engine. A script that never ends does not
        // keep it, since the document runs in a process of its own.
        let _ = unsafe { self.surface.controller.Close() };
    }
}

pub(super) fn open(
    window: &Window,
    document: Arc<str>,
    look: Look,
    reports: Reports,
) -> impl Future<Output = Result<Page, SharedString>> + 'static {
    let parent = HasWindowHandle::window_handle(window)
        .ok()
        .and_then(|handle| match handle.as_raw() {
            RawWindowHandle::Win32(handle) => Some(HWND(handle.hwnd.get() as _)),
            _ => None,
        });
    async move {
        let parent = parent.ok_or("The window has no handle for the web engine.")?;
        let environment = environment().await.map_err(explain)?;
        let composition = match controller(&environment, parent).await {
            Ok(composition) => composition,
            Err(error) => {
                // The engine may have ended meanwhile: start over next time.
                ENVIRONMENT.set(None);
                return Err(explain(error));
            }
        };
        let page = Page::new(environment, composition, document, reports).map_err(explain)?;
        page.set_look(look);
        // The document starts with its place in the window, and must not do so
        // before the script is there.
        page.remove_interfaces().await.map_err(explain)?;
        Ok(page)
    }
}

impl Page {
    fn new(
        environment: ICoreWebView2Environment10,
        composition: ICoreWebView2CompositionController,
        document: Arc<str>,
        reports: Reports,
    ) -> WinResult<Self> {
        let controller: ICoreWebView2Controller = composition.cast()?;
        let surface = Rc::new(Surface {
            engine: unsafe { controller.CoreWebView2() }?,
            controller,
            composition: composition.cast()?,
            served: Rc::new(Served {
                address: format!("https://{}.invalid/", uuid::Uuid::new_v4().simple()),
                document: RefCell::new(document),
                environment,
                reports,
            }),
            host: RefCell::default(),
            drag: RefCell::default(),
            visible: Cell::new(true),
            started: Cell::new(false),
        });
        let page = Self {
            view: surface.clone(),
            surface,
        };
        page.surface.show(false);
        page.close_settings()?;
        page.refuse_requests()?;
        page.follow_input()?;
        page.follow_process()?;
        Ok(page)
    }

    /// Turns off what a document has no use for, and what the engine offers
    /// besides showing it.
    fn close_settings(&self) -> WinResult<()> {
        unsafe {
            let controller = self.surface.controller.cast::<ICoreWebView2Controller4>()?;
            // The window says how large and how dense the document is.
            controller.SetBoundsMode(COREWEBVIEW2_BOUNDS_MODE_USE_RAW_PIXELS)?;
            controller.SetShouldDetectMonitorScaleChanges(false)?;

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
    fn refuse_requests(&self) -> WinResult<()> {
        let mut token = 0;
        let Surface { engine, served, .. } = &*self.surface;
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
                    args.SetResponse(&known.answer(&address)?)
                })),
                &mut token,
            )?;

            let own = served.address.clone();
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
                        .is_ok_and(|address| may_load(&address, &own, again));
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
                            .and_then(|entries| keep_editing_entries(&entries));
                        args.SetHandled(left.unwrap_or(0) == 0)
                    })),
                    &mut token,
                )?;
        }
        Ok(())
    }

    async fn remove_interfaces(&self) -> WinResult<()> {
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

    /// Ties the engine's focus, keys and cursor to the window.
    fn follow_input(&self) -> WinResult<()> {
        let mut token = 0;
        let host = |surface: &Weak<Surface>| surface.upgrade().and_then(|surface| surface.host());
        let controller = &self.surface.controller;
        unsafe {
            let surface = Rc::downgrade(&self.surface);
            controller.add_GotFocus(
                &FocusChangedEventHandler::create(Box::new(move |_, _| {
                    if let Some(host) = host(&surface) {
                        host.focus_changed(true);
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            let surface = Rc::downgrade(&self.surface);
            controller.add_LostFocus(
                &FocusChangedEventHandler::create(Box::new(move |_, _| {
                    if let Some(host) = host(&surface) {
                        host.focus_changed(false);
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            let surface = Rc::downgrade(&self.surface);
            self.surface.composition.add_CursorChanged(
                &CursorChangedEventHandler::create(Box::new(move |_, _| {
                    if let Some(host) = host(&surface) {
                        host.cursor_changed();
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            let surface = Rc::downgrade(&self.surface);
            self.surface.composition.add_DragStarting(
                &DragStartingEventHandler::create(Box::new(move |_, args| {
                    let Some(args) = args else { return Ok(()) };
                    args.SetHandled(true)?;
                    match surface.upgrade() {
                        Some(surface) => surface.begin_drag(&args),
                        None => Ok(()),
                    }
                })),
                &mut token,
            )?;
            let surface = Rc::downgrade(&self.surface);
            controller.add_AcceleratorKeyPressed(
                &AcceleratorKeyPressedEventHandler::create(Box::new(move |_, args| {
                    let (Some(args), Some(host)) = (args, host(&surface)) else {
                        return Ok(());
                    };
                    let (mut kind, mut key, mut lparam) = Default::default();
                    args.KeyEventKind(&mut kind)?;
                    args.VirtualKey(&mut key)?;
                    args.KeyEventLParam(&mut lparam)?;
                    let pressed = [
                        COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN,
                        COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN,
                    ]
                    .contains(&kind);
                    if !pressed {
                        host.key_up();
                        return Ok(());
                    }
                    let is_used = (key == u32::from(VK_ESCAPE.0)
                        && surface.upgrade().is_some_and(|it| it.cancel_drag()))
                        || host.key_down(VIRTUAL_KEY(key as u16), LPARAM(lparam as isize));
                    if is_used {
                        args.SetHandled(true)?;
                    }
                    Ok(())
                })),
                &mut token,
            )?;
        }
        Ok(())
    }

    fn follow_process(&self) -> WinResult<()> {
        let mut token = 0;
        let Surface { engine, served, .. } = &*self.surface;
        unsafe {
            let reports = served.reports.clone();
            engine.add_NavigationCompleted(
                &NavigationCompletedEventHandler::create(Box::new(move |_, _| {
                    let _ = reports.send(Report::Ready);
                    Ok(())
                })),
                &mut token,
            )?;
            let reports = served.reports.clone();
            engine.add_ProcessFailed(
                &ProcessFailedEventHandler::create(Box::new(move |_, args| {
                    let Some(args) = args else { return Ok(()) };
                    let mut kind = Default::default();
                    args.ProcessFailedKind(&mut kind)?;
                    let why = match kind {
                        COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED => {
                            ENVIRONMENT.set(None);
                            "The web engine has ended."
                        }
                        COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED => {
                            "The document has ended unexpectedly."
                        }
                        // The engine starts its other processes again by
                        // itself. A document that does not respond may be busy,
                        // and ending it is the user's choice.
                        _ => return Ok(()),
                    };
                    let _ = reports.send(Report::Stopped(why));
                    Ok(())
                })),
                &mut token,
            )?;
        }
        Ok(())
    }

    /// Puts the document into the window, where the returned view is painted.
    pub(super) fn attach(
        &self,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<NativeView, SharedString> {
        // SAFETY: the pointer is to an `Rc<dyn CompositedView>`, which the
        // window clones before this returns, and no other window has the view.
        unsafe { NativeView::new(NonNull::from(&self.view).cast(), window, cx) }
            .map_err(|error| format!("The document cannot be shown here: {error}").into())
    }

    pub(super) fn load(&self, document: &Arc<str>) {
        let surface = &self.surface;
        if *surface.served.document.borrow() == *document {
            return;
        }
        surface.served.document.replace(document.clone());
        // Loading it again keeps the reading position.
        if surface.started.get() && unsafe { surface.engine.Reload() }.is_err() {
            surface.show_document();
        }
    }

    #[cfg(test)]
    pub(super) fn title(&self) -> String {
        text(|value| unsafe { self.surface.engine.DocumentTitle(value) }).unwrap_or_default()
    }

    pub(super) fn set_look(&self, look: Look) {
        let (scheme, name) = if look.dark {
            (COREWEBVIEW2_PREFERRED_COLOR_SCHEME_DARK, "dark")
        } else {
            (COREWEBVIEW2_PREFERRED_COLOR_SCHEME_LIGHT, "light")
        };
        let media =
            format!(r#"{{"features":[{{"name":"prefers-color-scheme","value":"{name}"}}]}}"#);
        let engine = &self.surface.engine;
        unsafe {
            let _ = self.surface.controller.SetZoomFactor(look.zoom.into());
            // The profile's scheme colors the engine's own menus. In private
            // mode it does not reach the document, which is told by itself.
            let _ = engine
                .cast::<ICoreWebView2_13>()
                .and_then(|engine| engine.Profile()?.SetPreferredColorScheme(scheme));
            let _ = engine.CallDevToolsProtocolMethod(
                ::windows::core::w!("Emulation.setEmulatedMedia"),
                &HSTRING::from(media),
                None::<&ICoreWebView2CallDevToolsProtocolMethodCompletedHandler>,
            );
        }
    }
}

/// Leaves of the engine's menu what concerns the document's text, and returns
/// how many entries that are.
fn keep_editing_entries(entries: &ICoreWebView2ContextMenuItemCollection) -> WinResult<u32> {
    const KEPT: [&str; 7] = [
        "undo",
        "redo",
        "cut",
        "copy",
        "paste",
        "pasteAsPlainText",
        "selectAll",
    ];
    unsafe {
        let mut count = 0;
        entries.Count(&mut count)?;
        let mut kept = 0;
        for index in (0..count).rev() {
            let entry = entries.GetValueAtIndex(index)?;
            let name = text(|value| entry.Name(value))?;
            if KEPT.contains(&name.as_str()) {
                kept += 1;
            } else {
                entries.RemoveValueAtIndex(index)?;
            }
        }
        Ok(kept)
    }
}
