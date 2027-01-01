//! WebView2, which draws into a visual of the window.
//!
//! [`document`] and [`page`] say what each of the two may load and do. What is
//! the same for both is here: the engine's place in the window, its focus and
//! keys, and what the user drags in it, which stays in it ([`Drag`]).
mod document;
mod drag;
mod page;

use self::{document::Served, drag::Drag, page::Visit};
use super::*;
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
    collections::HashMap,
    future::Future,
    ptr::NonNull,
    rc::{Rc, Weak},
    result::Result,
};
use tokio::sync::oneshot;
use webview2_com::{Microsoft::Web::WebView2::Win32::*, *};

pub(super) const AVAILABLE: bool = true;

const HRESULT_FILE_NOT_FOUND: HRESULT = HRESULT(0x80070002u32 as i32);
const HRESULT_INVALID_STATE: HRESULT = HRESULT(0x8007139Fu32 as i32);

/// An engine process apart from the others. Those that share a folder must be
/// given the same arguments, also by another process of the app: another set of
/// them needs another name.
struct Engine {
    folder: &'static str,
    arguments: &'static str,
}

thread_local! {
    /// The engines that run, by their folder.
    static ENVIRONMENTS: RefCell<HashMap<&'static str, ICoreWebView2Environment10>> =
        RefCell::default();
}

fn explain(error: ::windows::core::Error) -> SharedString {
    match error.code() {
        HRESULT_FILE_NOT_FOUND => {
            "The Microsoft Edge WebView2 Runtime is not installed. Install it to see this here."
                .into()
        }
        // The folder is in use with other arguments.
        HRESULT_INVALID_STATE => {
            "Another version of Splitty uses the web engine. Close documents and pages there first."
                .into()
        }
        // It lacks something that a document or a page is held back with.
        E_NOINTERFACE => {
            "The Microsoft Edge WebView2 Runtime is too old. Update it to see this here.".into()
        }
        _ => format!("The web engine did not start: {error}").into(),
    }
}

/// Waits for a result that the engine hands to a callback.
async fn result_of<T>(receiver: oneshot::Receiver<WinResult<T>>) -> WinResult<T> {
    receiver.await.unwrap_or_else(|_| Err(E_FAIL.into()))
}

async fn environment(engine: &Engine) -> WinResult<ICoreWebView2Environment10> {
    if let Some(environment) = ENVIRONMENTS.with_borrow(|known| known.get(engine.folder).cloned()) {
        return Ok(environment);
    }
    let folder = std::env::var_os("LOCALAPPDATA")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("com.splitty.app")
        // A test is another program, which the engine does not let in beside a
        // running app.
        .join(if cfg!(test) {
            format!("{}-test", engine.folder)
        } else {
            engine.folder.to_owned()
        });
    let options = CoreWebView2EnvironmentOptions::default();
    // SAFETY: the options are not shared with the engine yet.
    unsafe {
        options.set_additional_browser_arguments(engine.arguments.into());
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
    ENVIRONMENTS.with_borrow_mut(|known| known.insert(engine.folder, environment.clone()));
    Ok(environment)
}

/// `profile` names the store of what is shown. Without one it keeps nothing.
async fn controller(
    environment: &ICoreWebView2Environment10,
    parent: HWND,
    profile: Option<&str>,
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
        options.SetIsInPrivateModeEnabled(profile.is_none())?;
        if let Some(profile) = profile {
            options.SetProfileName(&HSTRING::from(profile))?;
        }
        environment
            .CreateCoreWebView2CompositionControllerWithOptions(parent, &options, &created)?;
    }
    result_of(receiver).await
}

/// Reads a string that an engine's getter returns.
fn text(get: impl FnOnce(*mut PWSTR) -> WinResult<()>) -> WinResult<String> {
    let mut value = PWSTR::null();
    get(&mut value)?;
    Ok(take_pwstr(value))
}

/// What the engine shows, and what its event handlers know of it.
enum Shows {
    Document(Rc<Served>),
    Page(Rc<Visit>),
}

impl Shows {
    fn engine(content: &Content) -> &'static Engine {
        match content {
            Content::Document(_) | Content::Player(_) => &document::ENGINE,
            Content::Page(_) => &page::ENGINE,
        }
    }

    fn reports(&self) -> &Reports {
        match self {
            Self::Document(served) => &served.reports,
            Self::Page(visit) => &visit.reports,
        }
    }

    /// Where the engine loads it from.
    fn address(&self) -> String {
        match self {
            Self::Document(served) => served.address.clone(),
            Self::Page(visit) => visit.address(),
        }
    }
}

/// What the engine shows, as the window embeds it.
struct Surface {
    controller: ICoreWebView2Controller,
    composition: ICoreWebView2CompositionController5,
    engine: ICoreWebView2,
    shows: Shows,
    host: RefCell<Option<ViewHost>>,
    drag: RefCell<Option<Rc<Drag>>>,
    /// Whether the window shows any of it.
    visible: Cell<bool>,
    /// Whether it has been loaded.
    started: Cell<bool>,
}

impl Surface {
    fn host(&self) -> Option<ViewHost> {
        self.host.borrow().clone()
    }

    /// Loads it from its address.
    fn load(&self) {
        let address = HSTRING::from(self.shows.address());
        if unsafe { self.engine.Navigate(&address) }.is_err() {
            let why = match self.shows {
                Shows::Document(_) => "The document could not be loaded.",
                Shows::Page(_) => "The page could not be loaded.",
            };
            let _ = self.shows.reports().send(Report::Stopped(why));
        }
    }

    /// Takes over what the user has begun to drag.
    fn begin_drag(&self, args: &ICoreWebView2DragStartingEventArgs) -> WinResult<()> {
        // It can take its time until something can be dragged. By then the user
        // may have let go of it, or the window hidden it.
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
            self.load();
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

/// A document or a page in the engine. Dropping it ends it.
pub(super) struct Shown {
    /// What [`NativeView::new`] takes a pointer to.
    view: Rc<dyn CompositedView>,
    surface: Rc<Surface>,
}

impl Drop for Shown {
    fn drop(&mut self) {
        // The handlers go with the engine. A script that never ends does not
        // keep it, since it runs in a process of its own.
        let _ = unsafe { self.surface.controller.Close() };
    }
}

pub(super) fn open(
    window: &Window,
    content: Content,
    look: Look,
    reports: Reports,
) -> impl Future<Output = Result<Shown, SharedString>> + 'static {
    let parent = HasWindowHandle::window_handle(window)
        .ok()
        .and_then(|handle| match handle.as_raw() {
            RawWindowHandle::Win32(handle) => Some(HWND(handle.hwnd.get() as _)),
            _ => None,
        });
    async move {
        let parent = parent.ok_or("The window has no handle for the web engine.")?;
        let engine = Shows::engine(&content);
        let environment = environment(engine).await.map_err(explain)?;
        let profile = match &content {
            Content::Document(_) | Content::Player(_) => None,
            Content::Page(site) => {
                Some(uuid::Uuid::from_bytes(site.store_id()).simple().to_string())
            }
        };
        let composition = match controller(&environment, parent, profile.as_deref()).await {
            Ok(composition) => composition,
            Err(error) => {
                // The engine may have ended meanwhile: start over next time.
                forget(engine);
                return Err(explain(error));
            }
        };
        let shown = Shown::new(environment, composition, content, reports).map_err(explain)?;
        shown.set_look(look);
        if let Shows::Document(_) = shown.surface.shows {
            // It starts with its place in the window, and must not do so before
            // the script is there.
            shown.remove_interfaces().await.map_err(explain)?;
        }
        Ok(shown)
    }
}

/// Has the engine started anew for what is shown next.
fn forget(engine: &Engine) {
    ENVIRONMENTS.with_borrow_mut(|known| known.remove(engine.folder));
}

impl Shown {
    fn new(
        environment: ICoreWebView2Environment10,
        composition: ICoreWebView2CompositionController,
        content: Content,
        reports: Reports,
    ) -> WinResult<Self> {
        let controller: ICoreWebView2Controller = composition.cast()?;
        let surface = Rc::new(Surface {
            engine: unsafe { controller.CoreWebView2() }?,
            controller,
            composition: composition.cast()?,
            shows: match content {
                Content::Document(document) => {
                    Shows::Document(Rc::new(Served::new(document, None, environment, reports)))
                }
                Content::Player(player) => Shows::Document(Rc::new(Served::new(
                    player.page().into(),
                    Some(player),
                    environment,
                    reports,
                ))),
                Content::Page(site) => Shows::Page(Rc::new(Visit::new(site, reports))),
            },
            host: RefCell::default(),
            drag: RefCell::default(),
            visible: Cell::new(true),
            started: Cell::new(false),
        });
        let shown = Self {
            view: surface.clone(),
            surface,
        };
        shown.surface.show(false);
        // SAFETY: called on the engine's thread, like all of it.
        unsafe {
            let controller = shown
                .surface
                .controller
                .cast::<ICoreWebView2Controller4>()?;
            // The window says how large and how dense it is.
            controller.SetBoundsMode(COREWEBVIEW2_BOUNDS_MODE_USE_RAW_PIXELS)?;
            controller.SetShouldDetectMonitorScaleChanges(false)?;
        }
        match &shown.surface.shows {
            Shows::Document(served) => shown.confine_document(served)?,
            Shows::Page(visit) => shown.follow_page(visit)?,
        }
        shown.follow_input()?;
        shown.follow_process()?;
        Ok(shown)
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
        let reports = self.surface.shows.reports().clone();
        let (engine, ended) = match self.surface.shows {
            Shows::Document(_) => (&document::ENGINE, "The document has ended unexpectedly."),
            Shows::Page(_) => (&page::ENGINE, "The page has ended unexpectedly."),
        };
        unsafe {
            self.surface.engine.add_ProcessFailed(
                &ProcessFailedEventHandler::create(Box::new(move |_, args| {
                    let Some(args) = args else { return Ok(()) };
                    let mut kind = Default::default();
                    args.ProcessFailedKind(&mut kind)?;
                    let why = match kind {
                        COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED => {
                            forget(engine);
                            "The web engine has ended."
                        }
                        COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED => ended,
                        // The engine starts its other processes again by
                        // itself. What does not respond may be busy, and ending
                        // it is the user's choice.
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

    /// Puts it into the window, where the returned view is painted.
    pub(super) fn attach(
        &self,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<NativeView, SharedString> {
        // SAFETY: the pointer is to an `Rc<dyn CompositedView>`, which the
        // window clones before this returns, and no other window has the view.
        unsafe { NativeView::new(NonNull::from(&self.view).cast(), window, cx) }
            .map_err(|error| format!("This cannot be shown here: {error}").into())
    }

    /// Shows another version of the document, or another page.
    pub(super) fn load(&self, content: &Content) {
        let surface = &self.surface;
        match (&surface.shows, content) {
            (Shows::Document(served), Content::Document(document)) => {
                if served.replace(document)
                    && surface.started.get()
                    // Loading it again keeps the reading position.
                    && unsafe { surface.engine.Reload() }.is_err()
                {
                    surface.load();
                }
            }
            (Shows::Page(visit), Content::Page(site)) => {
                visit.replace(site);
                if surface.started.get() {
                    surface.load();
                }
            }
            _ => {}
        }
    }

    pub(super) fn find(&self, query: &str, step: Option<bool>) -> bool {
        self.native_find(query, step).is_ok()
    }
    fn native_find(&self, query: &str, step: Option<bool>) -> WinResult<()> {
        // SAFETY: this runs on the controller's apartment. The native find
        // service owns the query and highlights, outside the page's scripts.
        unsafe {
            let engine = &self.surface.engine;
            let find = engine.cast::<ICoreWebView2_28>()?.Find()?;
            if query.is_empty() {
                return find.Stop();
            }
            if let Some(back) = step {
                return if back {
                    find.FindPrevious()
                } else {
                    find.FindNext()
                };
            }
            let environment = engine.cast::<ICoreWebView2_2>()?.Environment()?;
            let options = environment
                .cast::<ICoreWebView2Environment15>()?
                .CreateFindOptions()?;
            options.SetFindTerm(&HSTRING::from(query))?;
            options.SetIsCaseSensitive(false)?;
            options.SetShouldHighlightAllMatches(true)?;
            options.SetSuppressDefaultFindDialog(true)?;
            let done = FindStartCompletedHandler::create(Box::new(|_| Ok(())));
            find.Start(&options, &done)
        }
    }

    pub(super) fn go(&self, to: Go) {
        let (engine, shows) = (&self.surface.engine, &self.surface.shows);
        // SAFETY: called on the engine's thread, like all of it.
        let _ = unsafe {
            match (to, shows) {
                (Go::Back, _) => engine.GoBack(),
                (Go::Forward, _) => engine.GoForward(),
                (Go::Again, Shows::Page(visit)) if visit.is_unanswered() => {
                    engine.Navigate(&HSTRING::from(visit.address()))
                }
                (Go::Again, _) => engine.Reload(),
            }
        };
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
            if let Shows::Document(_) = self.surface.shows {
                let _ = engine.CallDevToolsProtocolMethod(
                    ::windows::core::w!("Emulation.setEmulatedMedia"),
                    &HSTRING::from(media),
                    None::<&ICoreWebView2CallDevToolsProtocolMethodCompletedHandler>,
                );
            }
        }
    }
}

/// Leaves of the engine's menu the entries that are `kept`, and returns how many
/// that are.
fn keep_entries(entries: &ICoreWebView2ContextMenuItemCollection, kept: &[&str]) -> WinResult<u32> {
    // SAFETY: called on the engine's thread, with an entry of the menu.
    unsafe {
        let mut count = 0;
        entries.Count(&mut count)?;
        let mut left = 0;
        for index in (0..count).rev() {
            let entry = entries.GetValueAtIndex(index)?;
            let name = text(|value| entry.Name(value))?;
            if kept.contains(&name.as_str()) {
                left += 1;
            } else {
                entries.RemoveValueAtIndex(index)?;
            }
        }
        Ok(left)
    }
}
