//! Drags out of a window.
//!
//! GPUI hands a drag over when the pointer leaves the window, in the middle of
//! an update of the app. From then on the system carries it: `DoDragDrop` runs a
//! message loop until the user lets go, and the window's callbacks run in it. So
//! it begins with a message of its own. No update is under way then, and no
//! foreground task, for whose end all others would wait.
//!
//! When the drag comes back into its window, GPUI goes on with what it was
//! before. Other programs are only offered a copy.

use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    mem::ManuallyDrop,
    os::windows::ffi::OsStrExt as _,
    rc::Rc,
    sync::atomic::{AtomicBool, Ordering},
};

use anyhow::{Context as _, Result, ensure};
use gpui_util::ResultExt;
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::ScreenToClient,
        Media::{
            Audio::{CoRegisterMessageFilter, IMessageFilter, IMessageFilter_Impl},
            HTASK,
        },
        System::{Com::*, Memory::*, Ole::*, SystemServices::*},
        UI::{
            Input::KeyboardAndMouse::{GetKeyState, VK_LBUTTON},
            Shell::*,
            WindowsAndMessaging::*,
        },
    },
    core::{BOOL, HRESULT, Ref, implement},
};

use crate::*;
use gpui::*;

/// What a drag offers, as its data object is asked for it.
pub trait DragContent: Send + Sync + 'static {
    /// The formats, each with the medium it comes in.
    fn formats(&self) -> Vec<(u16, TYMED)>;

    /// The content in one of them.
    fn get(&self, asked: &FORMATETC) -> windows::core::Result<STGMEDIUM>;

    /// Something copies it in the background from now on.
    fn copy_begins(&self) {}

    /// It is done with that, or has given up.
    fn copy_ends(&self, _was_taken: bool) {}
}

/// The data object of a drag. What takes the drag is answered in the apartment
/// that this is called in.
pub fn drag_data(content: impl DragContent) -> IDataObject {
    Data {
        content: Box::new(content),
        is_copying: AtomicBool::new(false),
    }
    .into()
}

fn format_of(format: u16, medium: TYMED) -> FORMATETC {
    FORMATETC {
        cfFormat: format,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: medium.0 as u32,
    }
}

/// A medium that holds these bytes.
pub fn memory_medium(bytes: &[u8]) -> windows::core::Result<STGMEDIUM> {
    // SAFETY: the memory is as large as the bytes, and nobody else has it yet.
    unsafe {
        let memory = GlobalAlloc(GMEM_MOVEABLE, bytes.len())?;
        let to = GlobalLock(memory);
        if to.is_null() {
            return Err(windows::core::Error::from_thread());
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), to.cast(), bytes.len());
        // This reports the end of the last lock as an error.
        GlobalUnlock(memory).ok();
        Ok(STGMEDIUM {
            tymed: TYMED_HGLOBAL.0 as u32,
            u: STGMEDIUM_0 { hGlobal: memory },
            pUnkForRelease: ManuallyDrop::new(None),
        })
    }
}

/// A drag that offers something else than paths.
pub trait DragOffer {
    fn data(&self) -> &IDataObject;

    /// The user lets go, and what is under the pointer may take it.
    fn let_go(&self) {}

    /// The system no longer carries it. Whether something outside of the window
    /// has taken it, which can still copy.
    fn ended(&self, was_taken: bool);
}

/// What became of a drag, and what was done with it.
pub type Carried = (HRESULT, DROPEFFECT);

/// Has the system carry a drag until the user lets go.
fn carry(data: &IDataObject, source: &IDropSource) -> Carried {
    let mut effect = DROPEFFECT_NONE;
    // SAFETY: called on a thread that has windows, as all of this.
    unsafe {
        // The button can be up again before the message for this comes. The
        // system would drop on whatever is under the pointer by then.
        if GetKeyState(VK_LBUTTON.0.into()) >= 0 {
            return (DRAGDROP_S_CANCEL, effect);
        }
        let result = DoDragDrop(data, source, DROPEFFECT_COPY, &mut effect);
        (result, effect)
    }
}

/// Has drags carried by this from now on, for a test that has no hand on the
/// mouse.
pub fn carry_drags_with(carry: impl Fn(&IDataObject, &IDropSource) -> Carried + 'static) {
    CARRY.set(Rc::new(carry));
}

thread_local! {
    /// What was offered last in a window, by its raw handle.
    static OFFERS: RefCell<BTreeMap<usize, Rc<dyn DragOffer>>> =
        const { RefCell::new(BTreeMap::new()) };
    /// The window whose drag the system carries.
    static CARRIED: Cell<Option<HWND>> = const { Cell::new(None) };
    static CARRY: RefCell<Rc<dyn Fn(&IDataObject, &IDropSource) -> Carried>> =
        RefCell::new(Rc::new(carry));
}

/// Offers this with the next drag of the window, which GPUI has to hand over
/// without paths.
pub fn offer_drag(window: HWND, offer: impl DragOffer + 'static) {
    OFFERS.with_borrow_mut(|offers| offers.insert(window.0 as usize, Rc::new(offer)));
}

/// What a window knows of drags that began in the app.
#[derive(Default)]
pub(crate) struct DragOut {
    /// Handed over, and waiting for its message.
    next: Cell<Option<Rc<dyn DragOffer>>>,
    above: Cell<Above>,
}

/// The drag over a window.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Above {
    /// None, or one that is treated as all others: it began elsewhere, or has
    /// paths for another window of the app.
    #[default]
    Any,
    /// The one that began in the window.
    Own,
    /// One that has nothing for it.
    Useless,
}

impl WindowsWindowInner {
    /// Takes a drag over from GPUI. Returns whether the system will carry it.
    pub(crate) fn hand_over_drag(&self, paths: &FileDragPaths) -> bool {
        let offer = if paths.entries().is_empty() {
            OFFERS.with_borrow_mut(|offers| offers.remove(&(self.hwnd.0 as usize)))
        } else {
            let paths = Paths::new(paths).log_err();
            paths.map(|paths| Rc::new(paths) as Rc<dyn DragOffer>)
        };
        let Some(offer) = offer else {
            return false;
        };
        let (message, number) = (WM_GPUI_CARRY_DRAG, WPARAM(self.validation_number));
        let posted = unsafe { PostMessageW(Some(self.hwnd), message, number, LPARAM(0)) };
        if posted.log_err().is_none() {
            offer.ended(false);
            return false;
        }
        self.state.drag_out.next.set(Some(offer));
        true
    }

    /// Has the system carry the drag that was handed over.
    pub(crate) fn carry_drag(self: &Rc<Self>) -> Option<isize> {
        let offer = self.state.drag_out.next.take()?;
        let source: IDropSource = Source {
            window: self.clone(),
            offer: offer.clone(),
        }
        .into();
        let carry = CARRY.with_borrow(Rc::clone);
        CARRIED.set(Some(self.hwnd));
        let (result, effect) =
            with_foreground_tasks(self.platform_window_handle, || carry(offer.data(), &source));
        CARRIED.set(None);
        if result.is_err() {
            log::error!("the system does not carry a drag: {}", result.message());
        }
        // Over its own window it was let go of as what it was before.
        let was_taken = self.state.drag_out.above.take() != Above::Own
            && result == DRAGDROP_S_DROP
            && effect != DROPEFFECT_NONE;
        self.report_file_drop(FileDropEvent::Ended);
        offer.ended(was_taken);
        Some(0)
    }

    /// The answer of the window's drop target to a drag that began in the app,
    /// unless it is treated as all others.
    pub(crate) fn own_drag_enters(
        &self,
        data: Option<&IDataObject>,
        at: &POINTL,
    ) -> Option<DROPEFFECT> {
        let paths = format_of(CF_HDROP.0, TYMED_HGLOBAL);
        let above = match (CARRIED.get(), data) {
            (Some(window), _) if window == self.hwnd => Above::Own,
            (Some(_), Some(data)) if unsafe { data.QueryGetData(&paths) } != S_OK => Above::Useless,
            _ => Above::Any,
        };
        self.state.drag_out.above.set(above);
        self.answer_own_drag(FileDropEvent::Entered {
            position: self.position_of(at),
            // GPUI still has what is dragged. The app takes no files of its own.
            paths: ExternalPaths::default(),
        })
    }

    pub(crate) fn own_drag_moves(&self, at: &POINTL) -> Option<DROPEFFECT> {
        let position = self.position_of(at);
        self.answer_own_drag(FileDropEvent::Pending { position })
    }

    pub(crate) fn own_drag_leaves(&self) -> Option<DROPEFFECT> {
        let answer = self.answer_own_drag(FileDropEvent::Exited);
        self.state.drag_out.above.take();
        answer
    }

    /// The drag stays above its window, which tells its end who has it.
    pub(crate) fn own_drag_drops(&self, at: &POINTL) -> Option<DROPEFFECT> {
        let position = self.position_of(at);
        self.answer_own_drag(FileDropEvent::Submit { position })
    }

    fn answer_own_drag(&self, event: FileDropEvent) -> Option<DROPEFFECT> {
        match self.state.drag_out.above.get() {
            Above::Any => None,
            Above::Useless => Some(DROPEFFECT_NONE),
            Above::Own => {
                self.report_file_drop(event);
                Some(DROPEFFECT_COPY)
            }
        }
    }

    fn report_file_drop(&self, event: FileDropEvent) {
        if let Some(mut callback) = self.state.callbacks.input.take() {
            callback(PlatformInput::FileDrop(event));
            self.state.callbacks.input.set(Some(callback));
        }
    }

    fn position_of(&self, at: &POINTL) -> Point<Pixels> {
        let mut position = POINT { x: at.x, y: at.y };
        unsafe { ScreenToClient(self.hwnd, &mut position) }
            .ok()
            .log_err();
        let scale_factor = self.state.scale_factor.get();
        logical_point(position.x as f32, position.y as f32, scale_factor)
    }
}

/// Files that exist, by their paths.
struct Paths(IDataObject);

impl Paths {
    fn new(paths: &FileDragPaths) -> Result<Self> {
        ensure!(!paths.entries().is_empty(), "a drag without paths");
        let mut names = Vec::new();
        for (path, _) in paths.entries() {
            let start = names.len();
            names.extend(path.as_os_str().encode_wide());
            // A zero would end the name early and begin another one.
            ensure!(
                path.is_absolute() && !names[start..].contains(&0),
                "a drag of no path of a file: {path:?}"
            );
            names.push(0);
        }
        names.push(0);
        let header = DROPFILES {
            pFiles: size_of::<DROPFILES>() as u32,
            fWide: true.into(),
            ..Default::default()
        };
        // SAFETY: it is plain data.
        let header = unsafe {
            std::slice::from_raw_parts((&raw const header).cast::<u8>(), size_of::<DROPFILES>())
        };
        let names = names.into_iter().flat_map(u16::to_le_bytes);
        let list = PathList(header.iter().copied().chain(names).collect());
        Ok(Self(drag_data(list)))
    }
}

impl DragOffer for Paths {
    fn data(&self) -> &IDataObject {
        &self.0
    }

    fn ended(&self, _: bool) {}
}

/// Paths as the system hands them on, with nothing to wait for.
struct PathList(Vec<u8>);

impl DragContent for PathList {
    fn formats(&self) -> Vec<(u16, TYMED)> {
        vec![(CF_HDROP.0, TYMED_HGLOBAL)]
    }

    fn get(&self, _: &FORMATETC) -> windows::core::Result<STGMEDIUM> {
        memory_medium(&self.0)
    }
}

/// Explorer copies in the background only for an object that has the second
/// interface. Else the drop, and the drag with it, would last as long as the
/// copy. The system's own object from `SHCreateDataObject` has it and never
/// admits to it.
#[implement(IDataObject, IDataObjectAsyncCapability, Agile = false)]
struct Data {
    content: Box<dyn DragContent>,
    is_copying: AtomicBool,
}

impl Data {
    fn has(&self, asked: &FORMATETC) -> bool {
        self.content
            .formats()
            .iter()
            .any(|(format, medium)| asked.cfFormat == *format && asked.tymed & medium.0 as u32 != 0)
    }
}

#[allow(non_snake_case)]
impl IDataObject_Impl for Data_Impl {
    fn GetData(&self, asked: *const FORMATETC) -> windows::core::Result<STGMEDIUM> {
        // SAFETY: the caller passes one.
        let asked = unsafe { asked.as_ref() }.ok_or(E_POINTER)?;
        if self.has(asked) {
            self.content.get(asked)
        } else {
            Err(DV_E_FORMATETC.into())
        }
    }

    fn GetDataHere(&self, _: *const FORMATETC, _: *mut STGMEDIUM) -> windows::core::Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn QueryGetData(&self, asked: *const FORMATETC) -> HRESULT {
        // SAFETY: the caller passes one.
        match unsafe { asked.as_ref() } {
            None => E_POINTER,
            Some(asked) if self.has(asked) => S_OK,
            Some(_) => DV_E_FORMATETC,
        }
    }

    fn GetCanonicalFormatEtc(&self, _: *const FORMATETC, to: *mut FORMATETC) -> HRESULT {
        // SAFETY: the caller passes one to fill.
        match unsafe { to.as_mut() } {
            None => return E_POINTER,
            Some(to) => to.ptd = std::ptr::null_mut(),
        }
        DATA_S_SAMEFORMATETC
    }

    fn SetData(
        &self,
        _: *const FORMATETC,
        _: *const STGMEDIUM,
        _: BOOL,
    ) -> windows::core::Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn EnumFormatEtc(&self, direction: u32) -> windows::core::Result<IEnumFORMATETC> {
        if direction != DATADIR_GET.0 as u32 {
            return Err(E_NOTIMPL.into());
        }
        let formats = self.content.formats().into_iter();
        let formats: Vec<_> = formats
            .map(|(format, medium)| format_of(format, medium))
            .collect();
        // SAFETY: the system copies them.
        unsafe { SHCreateStdEnumFmtEtc(&formats) }
    }

    fn DAdvise(
        &self,
        _: *const FORMATETC,
        _: u32,
        _: Ref<IAdviseSink>,
    ) -> windows::core::Result<u32> {
        Err(OLE_E_ADVISENOTSUPPORTED.into())
    }

    fn DUnadvise(&self, _: u32) -> windows::core::Result<()> {
        Err(OLE_E_ADVISENOTSUPPORTED.into())
    }

    fn EnumDAdvise(&self) -> windows::core::Result<IEnumSTATDATA> {
        Err(OLE_E_ADVISENOTSUPPORTED.into())
    }
}

#[allow(non_snake_case)]
impl IDataObjectAsyncCapability_Impl for Data_Impl {
    fn SetAsyncMode(&self, _: BOOL) -> windows::core::Result<()> {
        Ok(())
    }

    fn GetAsyncMode(&self) -> windows::core::Result<BOOL> {
        Ok(true.into())
    }

    fn StartOperation(&self, _: Ref<IBindCtx>) -> windows::core::Result<()> {
        self.is_copying.store(true, Ordering::Release);
        self.content.copy_begins();
        Ok(())
    }

    fn InOperation(&self) -> windows::core::Result<BOOL> {
        Ok(self.is_copying.load(Ordering::Acquire).into())
    }

    fn EndOperation(
        &self,
        result: HRESULT,
        _: Ref<IBindCtx>,
        effects: u32,
    ) -> windows::core::Result<()> {
        self.is_copying.store(false, Ordering::Release);
        // A cancelled copy still names its effect.
        self.content.copy_ends(result.is_ok() && effects != 0);
        Ok(())
    }
}

/// The window's side of a drag, which the system asks again and again.
#[implement(IDropSource, Agile = false)]
struct Source {
    window: Rc<WindowsWindowInner>,
    offer: Rc<dyn DragOffer>,
}

#[allow(non_snake_case)]
impl IDropSource_Impl for Source_Impl {
    fn QueryContinueDrag(&self, escape: BOOL, keys: MODIFIERKEYS_FLAGS) -> HRESULT {
        if escape.as_bool() || keys.contains(MK_RBUTTON) {
            return DRAGDROP_S_CANCEL;
        }
        if keys.contains(MK_LBUTTON) {
            return S_OK;
        }
        if self.window.state.drag_out.above.get() != Above::Own {
            self.offer.let_go();
        }
        DRAGDROP_S_DROP
    }

    fn GiveFeedback(&self, _: DROPEFFECT) -> HRESULT {
        if self.window.state.drag_out.above.get() != Above::Own {
            return DRAGDROP_S_USEDEFAULTCURSORS;
        }
        // Over its own window it does what it did before, which may be no copy.
        unsafe { SetCursor(self.window.state.current_cursor.get()) };
        S_OK
    }
}

/// Runs the app's foreground tasks while this thread waits for another process.
///
/// The system asks the window under the pointer, and a program that copies
/// within its drop keeps this thread waiting until it is done. COM paints the
/// windows meanwhile, but runs no message that was posted to one, and the tasks
/// come with such a message. What the program copies can itself depend on a
/// task, and then neither would ever end. Measured on Windows 11 26H2, in a wait
/// of 1.5 s: none of 30 posted messages ran without this filter, all with it.
#[implement(IMessageFilter, Agile = false)]
struct ForegroundTasks {
    /// The window that the tasks' messages are for.
    platform_window: HWND,
}

#[allow(non_snake_case)]
impl IMessageFilter_Impl for ForegroundTasks_Impl {
    fn HandleInComingCall(&self, _: u32, _: HTASK, _: u32, _: *const INTERFACEINFO) -> u32 {
        SERVERCALL_ISHANDLED.0 as u32
    }

    fn RetryRejectedCall(&self, _: HTASK, _: u32, _: u32) -> u32 {
        // Gives up, as without a filter.
        u32::MAX
    }

    fn MessagePending(&self, _: HTASK, _: u32, _: u32) -> u32 {
        const TASKS: u32 = WM_GPUI_TASK_DISPATCHED_ON_MAIN_THREAD;
        let mut message = MSG::default();
        // SAFETY: called on the window's thread. There is one such message at a
        // time, and the next one leads here again.
        unsafe {
            let window = Some(self.platform_window);
            if PeekMessageW(&mut message, window, TASKS, TASKS, PM_REMOVE).as_bool() {
                DispatchMessageW(&message);
            }
        }
        PENDINGMSG_WAITDEFPROCESS.0 as u32
    }
}

fn with_foreground_tasks<T>(platform_window: HWND, wait: impl FnOnce() -> T) -> T {
    let filter: IMessageFilter = ForegroundTasks { platform_window }.into();
    let mut before = None;
    let is_set = unsafe { CoRegisterMessageFilter(&filter, Some(&mut before)) }
        .context("a drag goes on without the app's tasks")
        .log_err()
        .is_some();
    let result = wait();
    if is_set {
        unsafe { CoRegisterMessageFilter(before.as_ref(), None) }.log_err();
    }
    result
}
