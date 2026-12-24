//! Native views, which the window composites beneath its own content.
//!
//! A native view on Windows draws into a visual of a DirectComposition tree, as
//! WebView2 does in visual hosting. The window's own content is the upper one of
//! the window's two trees, and the views hang in the lower one. The renderer
//! leaves the place of a view transparent, so the view shows wherever the window
//! draws nothing in front of it.
//!
//! A visual receives no input. The window gets all mouse input and hands on what
//! the scene routes to a view. Keyboard input goes to a window of the view's own
//! while the view has the focus, which follows GPUI's focus.

use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
};

use anyhow::{Context as _, Result};
use gpui_util::ResultExt;
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{
            Direct2D::Common::D2D_RECT_F,
            Direct3D::D3D_DRIVER_TYPE_WARP,
            Direct3D11::{
                D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11CreateDevice,
                ID3D11Device, ID3D11DeviceContext, ID3D11DeviceContext1, ID3D11Texture2D,
            },
            DirectComposition::{
                DCOMPOSITION_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR, DCompositionCreateDevice2,
                IDCompositionDesktopDevice, IDCompositionSurface, IDCompositionTarget,
                IDCompositionVisual, IDCompositionVisual2,
            },
            Dxgi::{
                Common::{DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM},
                IDXGIDevice,
            },
            Gdi::ScreenToClient,
        },
        System::SystemServices::*,
        UI::{Controls::WM_MOUSELEAVE, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::{IUnknown, Interface},
};
use windows_numerics::Matrix3x2;

use crate::*;
use gpui::*;

/// A view that draws into a visual of the window it is embedded in with
/// [`gpui::NativeView::new`].
///
/// `NativeView::new` takes a pointer to an `Rc<dyn CompositedView>`, which the
/// window clones. The window calls the view on its own thread, and outside of
/// any update of the app except in [`attach`](Self::attach) and
/// [`detach`](Self::detach). Positions and sizes are in physical pixels.
pub trait CompositedView {
    /// Gives the view the visual to draw in, an `IDCompositionVisual`, and its
    /// way to reach the window. The view stays hidden until it is shown.
    fn attach(&self, visual: &IUnknown, host: ViewHost) -> windows::core::Result<()>;

    /// Takes the visual back. The window does not call the view again.
    fn detach(&self);

    /// Lays the view out in the window's client area.
    fn place(&self, bounds: RECT, scale_factor: f32);

    /// Whether any of the view can be seen.
    fn show(&self, visible: bool);

    /// The window has moved on the screen, and with it the view.
    fn window_moved(&self);

    /// Mouse input that belongs to the view.
    fn mouse(&self, input: ViewMouse);

    /// The cursor to show while the pointer is over the view.
    fn cursor(&self) -> Option<HCURSOR>;

    /// Takes the keyboard focus.
    fn focus(&self);
}

/// A mouse message for a [`CompositedView`].
#[derive(Clone, Copy, Debug)]
pub struct ViewMouse {
    /// The window message, with the second press of a double click as
    /// `WM_LBUTTONDBLCLK` and the like.
    pub message: u32,
    /// The buttons and modifier keys that are held, as `MK_` flags.
    pub keys: u32,
    /// How far the wheel turned, or which of the extra buttons it is.
    pub data: u32,
    /// Where the pointer is, from the top left corner of the view.
    pub position: POINT,
}

/// How a [`CompositedView`] reaches the window it is attached to.
#[derive(Clone)]
pub struct ViewHost {
    window: Weak<WindowsWindowInner>,
    id: NativeViewId,
}

impl ViewHost {
    /// Offers the window a key that was pressed while the view has the focus,
    /// before the view uses it. Returns whether the window used it.
    pub fn key_down(&self, key: VIRTUAL_KEY, lparam: LPARAM) -> bool {
        self.window
            .upgrade()
            .is_some_and(|window| window.key_down_before_native_view(key, lparam))
    }

    /// Tells the window that a key was released while the view has the focus.
    pub fn key_up(&self) {
        if let Some(window) = self.window.upgrade() {
            window.report_modifiers();
        }
    }

    /// Tells the window that the view has the keyboard focus now, or lost it.
    pub fn focus_changed(&self, focused: bool) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let holder = &window.state.native_views.holder;
        if focused {
            holder.set(Some(self.id));
        } else if holder.get() == Some(self.id) {
            holder.set(None);
        }
        // A view may take the focus unasked, as when a script of a page focuses
        // its window. The update gives it back.
        window.schedule_native_view_update();
    }

    /// Whether the pointer reaches the view at this point, which is given from
    /// the top left corner of the view. A held button can take it out of the
    /// view or to where the window shows something in front of it.
    pub fn is_reached_at(&self, position: POINT) -> bool {
        self.window.upgrade().is_some_and(|window| {
            let views = &window.state.native_views;
            views.placement(self.id).is_some_and(|placement| {
                let position = POINT {
                    x: position.x + placement.bounds.left,
                    y: position.y + placement.bounds.top,
                };
                window.native_view_at(position) == Some(self.id)
            })
        })
    }

    /// Tells the window that [`CompositedView::cursor`] has changed.
    pub fn cursor_changed(&self) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let views = &window.state.native_views;
        if views.under_pointer() == Some(self.id) {
            let cursor = views.get(self.id).and_then(|view| view.cursor());
            unsafe { SetCursor(cursor) };
        }
    }
}

type HitTestCallback = Box<dyn FnMut(Point<Pixels>) -> Option<NativeViewId>>;

/// The native views attached to a window.
#[derive(Default)]
pub(crate) struct NativeViews {
    tree: RefCell<Option<Tree>>,
    attached: RefCell<Vec<AttachedView>>,
    /// What the last scene shows of them, from back to front.
    plan: RefCell<Vec<Placement>>,
    /// The order in which the window's tree holds them, from back to front.
    /// `None` where a change of the tree is still to be made or has failed.
    stacking: RefCell<Option<Vec<NativeViewId>>>,
    /// Whether an update is on its way.
    scheduled: Cell<bool>,
    /// The view that GPUI has focused.
    focused: Cell<Option<NativeViewId>>,
    /// The view that has the keyboard focus.
    holder: Cell<Option<NativeViewId>>,
    /// The view under the pointer, unless a button is held.
    hovered: Cell<Option<NativeViewId>>,
    /// The view in which buttons were pressed that are still held.
    pressed: Cell<Option<(NativeViewId, u8)>>,
    pub(crate) hit_test: Cell<Option<HitTestCallback>>,
    pub(crate) view_focused: Cell<Option<Box<dyn FnMut(NativeViewId)>>>,
    pub(crate) key_down_before: Cell<Option<Box<dyn FnMut(KeyDownEvent) -> bool>>>,
}

/// The lower one of the window's two visual trees.
struct Tree {
    device: IDCompositionDesktopDevice,
    root: IDCompositionVisual2,
    _target: IDCompositionTarget,
}

struct AttachedView {
    id: NativeViewId,
    view: Rc<dyn CompositedView>,
    /// Clips the view, in the window's coordinates.
    container: IDCompositionVisual2,
    /// What the view draws in, at the view's place.
    content: IDCompositionVisual2,
    /// Shows a color where the view has not caught up with its place.
    background: Option<(Rgba, IDCompositionVisual2)>,
    /// Where the view was last placed, or `None` while it is hidden.
    placement: Option<Placement>,
}

/// Where a scene shows a view, in physical pixels of the client area.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Placement {
    id: NativeViewId,
    bounds: RECT,
    /// What the clip leaves of the bounds.
    visible: RECT,
    background: Rgba,
    scale_factor: f32,
}

impl Placement {
    fn new(native_view: &PaintNativeView, scale_factor: f32) -> Option<Self> {
        let visible = native_view
            .bounds
            .intersect(&native_view.content_mask.bounds);
        if visible.is_empty() {
            return None;
        }
        let rect = |bounds: Bounds<ScaledPixels>| RECT {
            left: bounds.left().0.round() as i32,
            top: bounds.top().0.round() as i32,
            right: bounds.right().0.round() as i32,
            bottom: bounds.bottom().0.round() as i32,
        };
        Some(Self {
            id: native_view.id,
            bounds: rect(native_view.bounds),
            visible: rect(visible),
            background: native_view.background.into(),
            scale_factor,
        })
    }
}

/// The views a scene shows, from back to front. One that is painted more than
/// once shows where it was painted first.
fn plan(native_views: &[PaintNativeView], scale_factor: f32) -> Vec<Placement> {
    let mut plan: Vec<Placement> = Vec::new();
    for native_view in native_views {
        if plan.iter().all(|placement| placement.id != native_view.id) {
            plan.extend(Placement::new(native_view, scale_factor));
        }
    }
    plan
}

impl NativeViews {
    fn get(&self, id: NativeViewId) -> Option<Rc<dyn CompositedView>> {
        self.attached
            .borrow()
            .iter()
            .find(|attached| attached.id == id)
            .map(|attached| attached.view.clone())
    }

    /// Where the view is while it is shown.
    fn placement(&self, id: NativeViewId) -> Option<Placement> {
        self.attached
            .borrow()
            .iter()
            .find(|attached| attached.id == id)?
            .placement
    }

    /// The view that mouse input goes to: the one a held button was pressed in,
    /// or the one under the pointer.
    fn under_pointer(&self) -> Option<NativeViewId> {
        self.pressed
            .get()
            .map(|(id, _)| id)
            .or_else(|| self.hovered.get())
    }

    /// Whether the pointer is over a view, which then handles scrolling itself.
    pub(crate) fn has_pointer(&self) -> bool {
        self.under_pointer().is_some()
    }

    fn press(&self, id: NativeViewId, button: u8) {
        let held = self.pressed.get().map_or(0, |(_, held)| held);
        self.pressed.set(Some((id, held | button)));
    }

    /// Notes that a button was released, and returns the view it was pressed in.
    fn release(&self, button: u8) -> Option<NativeViewId> {
        let (id, held) = self.pressed.get()?;
        if held & button == 0 {
            return None;
        }
        let held = held & !button;
        self.pressed.set((held != 0).then_some((id, held)));
        Some(id)
    }

    fn forget(&self, id: NativeViewId) {
        for state in [&self.focused, &self.holder, &self.hovered] {
            if state.get() == Some(id) {
                state.set(None);
            }
        }
        if self.pressed.get().is_some_and(|(pressed, _)| pressed == id) {
            self.pressed.set(None);
        }
    }
}

impl Tree {
    fn new(hwnd: HWND) -> Result<Self> {
        unsafe {
            // Without a rendering device it outlives a lost graphics device.
            let device: IDCompositionDesktopDevice =
                DCompositionCreateDevice2(None::<&IUnknown>).context("creating the device")?;
            let target = device
                .CreateTargetForHwnd(hwnd, false)
                .context("creating the target beneath the window's content")?;
            let root = device.CreateVisual()?;
            target.SetRoot(&root)?;
            device.Commit()?;
            Ok(Self {
                device,
                root,
                _target: target,
            })
        }
    }

    /// Puts these visuals into the tree, from back to front, and no other.
    fn stack<'a>(
        &self,
        containers: impl Iterator<Item = &'a IDCompositionVisual2>,
    ) -> windows::core::Result<()> {
        unsafe {
            self.root.RemoveAllVisuals()?;
            for container in containers {
                // Beneath nothing, which is above all others.
                self.root
                    .AddVisual(container, false, None::<&IDCompositionVisual>)?;
            }
        }
        Ok(())
    }

    /// A single pixel, for a visual to scale to the size it fills.
    fn solid_pixel(&self, color: Rgba) -> Result<IDCompositionSurface> {
        unsafe {
            let mut device: Option<ID3D11Device> = None;
            let mut context: Option<ID3D11DeviceContext> = None;
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_WARP,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
            let device = device.context("no software device")?;
            let context: ID3D11DeviceContext1 = context.context("no software device")?.cast()?;
            let surface = self
                .device
                .CreateSurfaceFactory(&device.cast::<IDXGIDevice>()?)?
                .CreateSurface(
                    1,
                    1,
                    DXGI_FORMAT_B8G8R8A8_UNORM,
                    DXGI_ALPHA_MODE_PREMULTIPLIED,
                )?;
            let mut offset = POINT::default();
            let texture: ID3D11Texture2D = surface.BeginDraw(None, &mut offset)?;
            let mut target = None;
            device.CreateRenderTargetView(&texture, None, Some(&mut target))?;
            context.ClearView(
                &target.context("no render target")?,
                &[
                    color.r * color.a,
                    color.g * color.a,
                    color.b * color.a,
                    color.a,
                ],
                Some(&[RECT {
                    left: offset.x,
                    top: offset.y,
                    right: offset.x + 1,
                    bottom: offset.y + 1,
                }]),
            );
            surface.EndDraw()?;
            Ok(surface)
        }
    }
}

impl AttachedView {
    fn move_visuals(&mut self, tree: &Tree, placement: &Placement) -> Result<()> {
        let Placement {
            bounds,
            visible,
            background,
            ..
        } = *placement;
        unsafe {
            self.container.SetClip2(&D2D_RECT_F {
                left: visible.left as f32,
                top: visible.top as f32,
                right: visible.right as f32,
                bottom: visible.bottom as f32,
            })?;
            self.content.SetOffsetX2(bounds.left as f32)?;
            self.content.SetOffsetY2(bounds.top as f32)?;
        }
        let shown = self.background.as_ref().map(|(color, _)| *color);
        let wanted = (background.a > 0.).then_some(background);
        if shown != wanted {
            if let Some((_, visual)) = self.background.take() {
                unsafe { self.container.RemoveVisual(&visual)? };
            }
            if let Some(color) = wanted {
                unsafe {
                    let visual = tree.device.CreateVisual()?;
                    visual.SetContent(&tree.solid_pixel(color)?)?;
                    visual.SetBitmapInterpolationMode(
                        DCOMPOSITION_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
                    )?;
                    // Above nothing, which is beneath the view.
                    self.container
                        .AddVisual(&visual, true, None::<&IDCompositionVisual>)?;
                    self.background = Some((color, visual));
                }
            }
        }
        if let Some((_, visual)) = &self.background {
            let matrix = Matrix3x2 {
                M11: (bounds.right - bounds.left) as f32,
                M12: 0.,
                M21: 0.,
                M22: (bounds.bottom - bounds.top) as f32,
                M31: bounds.left as f32,
                M32: bounds.top as f32,
            };
            unsafe { visual.SetTransform2(&matrix)? };
        }
        Ok(())
    }
}

/// Takes the view out of the window when it is dropped.
struct Attachment {
    window: Weak<WindowsWindowInner>,
    id: NativeViewId,
}

impl Drop for Attachment {
    fn drop(&mut self) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let views = &window.state.native_views;
        let detached = {
            let mut attached = views.attached.borrow_mut();
            let index = attached.iter().position(|attached| attached.id == self.id);
            index.map(|index| attached.remove(index))
        };
        let Some(detached) = detached else {
            return;
        };
        views.forget(self.id);
        views.stacking.replace(None);
        detached.view.detach();
        // Takes it out of the tree. The keyboard focus may have been in it, too.
        window.schedule_native_view_update();
    }
}

fn point_of(lparam: LPARAM) -> POINT {
    POINT {
        x: lparam.signed_loword().into(),
        y: lparam.signed_hiword().into(),
    }
}

/// The button a message is about, with a bit of its own for each button.
fn button_of(message: u32, wparam: WPARAM) -> Option<(MouseButton, u8)> {
    Some(match message {
        WM_LBUTTONDOWN | WM_LBUTTONUP => (MouseButton::Left, 1),
        WM_RBUTTONDOWN | WM_RBUTTONUP => (MouseButton::Right, 2),
        WM_MBUTTONDOWN | WM_MBUTTONUP => (MouseButton::Middle, 4),
        WM_XBUTTONDOWN | WM_XBUTTONUP => match wparam.hiword() {
            XBUTTON1 => (MouseButton::Navigate(NavigationDirection::Back), 8),
            XBUTTON2 => (MouseButton::Navigate(NavigationDirection::Forward), 16),
            _ => return None,
        },
        _ => return None,
    })
}

/// The message of a press that completes a double click.
fn double_click_message(message: u32) -> u32 {
    match message {
        WM_LBUTTONDOWN => WM_LBUTTONDBLCLK,
        WM_RBUTTONDOWN => WM_RBUTTONDBLCLK,
        WM_MBUTTONDOWN => WM_MBUTTONDBLCLK,
        WM_XBUTTONDOWN => WM_XBUTTONDBLCLK,
        message => message,
    }
}

const BUTTONS_HELD: u32 =
    MK_LBUTTON.0 | MK_RBUTTON.0 | MK_MBUTTON.0 | MK_XBUTTON1.0 | MK_XBUTTON2.0;

impl WindowsWindowInner {
    pub(crate) fn attach_native_view(
        self: &Rc<Self>,
        id: NativeViewId,
        view: Rc<dyn CompositedView>,
    ) -> Result<Box<dyn std::any::Any>> {
        let style = unsafe { get_window_long(self.hwnd, GWL_EXSTYLE) } as u32;
        anyhow::ensure!(
            style & WS_EX_NOREDIRECTIONBITMAP.0 != 0,
            "the window does not use DirectComposition"
        );
        let views = &self.state.native_views;
        if views.tree.borrow().is_none() {
            let tree = Tree::new(self.hwnd).context("composing native views")?;
            views.tree.replace(Some(tree));
        }
        let (container, content) = {
            let tree = views.tree.borrow();
            let tree = tree.as_ref().context("no composition tree")?;
            unsafe {
                let container = tree.device.CreateVisual()?;
                let content = tree.device.CreateVisual()?;
                container.AddVisual(&content, false, None::<&IDCompositionVisual>)?;
                (container, content)
            }
        };
        view.attach(
            &content.cast()?,
            ViewHost {
                window: Rc::downgrade(self),
                id,
            },
        )
        .context("giving the view its visual")?;
        views.attached.borrow_mut().push(AttachedView {
            id,
            view,
            container,
            content,
            background: None,
            placement: None,
        });
        Ok(Box::new(Attachment {
            window: Rc::downgrade(self),
            id,
        }))
    }

    /// Notes what a scene that is being drawn shows of the views.
    pub(crate) fn plan_native_views(self: &Rc<Self>, scene: &Scene) {
        let views = &self.state.native_views;
        if views.tree.borrow().is_none() {
            return;
        }
        let plan = plan(&scene.native_views, self.state.scale_factor.get());
        let was_empty = views.plan.replace(plan).is_empty();
        // What is under a pointer that isn't moving can change with any scene.
        let is_settled = views.stacking.borrow().is_some();
        if !was_empty || !views.plan.borrow().is_empty() || !is_settled {
            self.schedule_native_view_update();
        }
    }

    pub(crate) fn focus_native_view(self: &Rc<Self>, id: Option<NativeViewId>) {
        if self.state.native_views.focused.replace(id) != id {
            self.schedule_native_view_update();
        }
    }

    /// Brings the views in line with the last scene and with GPUI's focus.
    ///
    /// This waits for the update of the app that is under way, because a view
    /// that is moved or focused can call back into the window.
    fn schedule_native_view_update(self: &Rc<Self>) {
        if self.state.native_views.scheduled.replace(true) {
            return;
        }
        let this = self.clone();
        self.executor
            .spawn(async move {
                this.state.native_views.scheduled.set(false);
                if this.destroyed.get() {
                    return;
                }
                this.place_native_views();
                this.find_pointer_after_frame();
                this.settle_native_view_focus();
            })
            .detach();
    }

    /// What fails here is tried again with the next frame that is drawn.
    fn place_native_views(&self) {
        let views = &self.state.native_views;
        let plan = views.plan.borrow().clone();
        let mut moved = Vec::new();
        let (device, stacking) = {
            let tree = views.tree.borrow();
            let Some(tree) = tree.as_ref() else {
                return;
            };
            let mut attached = views.attached.borrow_mut();
            for attached in attached.iter_mut() {
                let placement = plan
                    .iter()
                    .find(|placement| placement.id == attached.id)
                    .copied();
                if attached.placement == placement {
                    continue;
                }
                if let Some(placement) = &placement {
                    if attached.move_visuals(tree, placement).log_err().is_none() {
                        continue;
                    }
                }
                let before = std::mem::replace(&mut attached.placement, placement);
                moved.push((attached.view.clone(), before, placement));
            }
            let shown: Vec<_> = plan
                .iter()
                .filter_map(|placement| attached.iter().find(|view| view.id == placement.id))
                .filter(|view| view.placement.is_some())
                .collect();
            let stacking: Vec<_> = shown.iter().map(|view| view.id).collect();
            let is_stacked = views.stacking.borrow().as_ref() == Some(&stacking);
            if moved.is_empty() && is_stacked {
                return;
            }
            let containers = shown.iter().map(|view| &view.container);
            let is_stacked = is_stacked || tree.stack(containers).log_err().is_some();
            views.stacking.replace(None);
            (tree.device.clone(), is_stacked.then_some(stacking))
        };
        // Nothing is borrowed here: a view may call back into the window.
        for (view, before, placement) in moved {
            match placement {
                Some(placement) => {
                    let resized = before.is_none_or(|before| {
                        (before.bounds, before.scale_factor)
                            != (placement.bounds, placement.scale_factor)
                    });
                    if resized {
                        view.place(placement.bounds, placement.scale_factor);
                    }
                    if before.is_none() {
                        view.show(true);
                    }
                }
                None => view.show(false),
            }
        }
        // The window does not get to see half a tree.
        if stacking.is_some() && unsafe { device.Commit() }.log_err().is_some() {
            views.stacking.replace(stacking);
        }
    }

    /// Asks GPUI which native view, if any, a point of the client area reaches.
    fn native_view_at(&self, position: POINT) -> Option<NativeViewId> {
        let views = &self.state.native_views;
        let mut callback = views.hit_test.take()?;
        let id = callback(logical_point(
            position.x as f32,
            position.y as f32,
            self.state.scale_factor.get(),
        ));
        views.hit_test.set(Some(callback));
        id.filter(|id| views.placement(*id).is_some())
    }

    fn send_mouse(
        &self,
        id: NativeViewId,
        message: u32,
        wparam: WPARAM,
        data: u32,
        position: POINT,
    ) {
        let views = &self.state.native_views;
        let (Some(view), Some(placement)) = (views.get(id), views.placement(id)) else {
            return;
        };
        view.mouse(ViewMouse {
            message,
            keys: wparam.loword().into(),
            data,
            position: POINT {
                x: position.x - placement.bounds.left,
                y: position.y - placement.bounds.top,
            },
        });
    }

    /// Tells a view that it hears no more of the mouse for now.
    fn take_mouse_from(&self, id: NativeViewId) {
        if let Some(view) = self.state.native_views.get(id) {
            view.mouse(ViewMouse {
                message: WM_MOUSELEAVE,
                keys: 0,
                data: 0,
                position: POINT::default(),
            });
        }
    }

    /// Lets go of the view that a button was pressed in, where the window does
    /// not get to see the release.
    fn end_press(&self) {
        if let Some((id, _)) = self.state.native_views.pressed.take() {
            self.take_mouse_from(id);
        }
    }

    /// Notes which view the pointer is over, which sets the cursor from then on.
    fn hover_native_view(&self, id: Option<NativeViewId>) {
        let views = &self.state.native_views;
        let before = views.hovered.replace(id);
        if before == id {
            return;
        }
        if let Some(before) = before {
            self.take_mouse_from(before);
        }
        let cursor = match id {
            Some(id) => views.get(id).and_then(|view| view.cursor()),
            None => self.state.current_cursor.get(),
        };
        unsafe { SetCursor(cursor) };
    }

    /// Looks again for what is under the pointer: the window may have drawn
    /// something there in front of a view, or taken it away.
    fn find_pointer_after_frame(&self) {
        let views = &self.state.native_views;
        if views.pressed.get().is_some() || !self.state.hovered.get() {
            return;
        }
        let is_held = |button: VIRTUAL_KEY| unsafe { GetKeyState(button.0.into()) } < 0;
        if [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON]
            .into_iter()
            .any(is_held)
        {
            return;
        }
        let mut position = POINT::default();
        unsafe {
            if GetCursorPos(&mut position).is_err()
                || !ScreenToClient(self.hwnd, &mut position).as_bool()
            {
                return;
            }
        }
        let id = self.native_view_at(position);
        if id != views.hovered.get() {
            self.hover_native_view(id);
            if let Some(id) = id {
                self.send_mouse(id, WM_MOUSEMOVE, WPARAM(0), 0, position);
            }
        }
    }

    /// Moves the keyboard focus to where GPUI has it, unless it is outside the
    /// window.
    fn settle_native_view_focus(&self) {
        let views = &self.state.native_views;
        let wanted = views
            .focused
            .get()
            .filter(|id| views.placement(*id).is_some());
        let focus = unsafe { GetFocus() };
        let is_inside = !focus.is_invalid() && unsafe { IsChild(self.hwnd, focus) }.as_bool();
        match wanted {
            Some(id) => {
                // A view that was hidden may not have said that it lost the
                // focus. Where the window itself has it, no view does.
                let is_elsewhere = is_inside && views.holder.get() != Some(id);
                if focus == self.hwnd || is_elsewhere {
                    if let Some(view) = views.get(id) {
                        view.focus();
                    }
                }
            }
            None => {
                if is_inside {
                    unsafe { SetFocus(Some(self.hwnd)) }.log_err();
                }
            }
        }
    }

    /// Tells GPUI which modifier keys are held, if that has changed. The window
    /// does not hear of them itself while a view has the keyboard focus.
    fn report_modifiers(&self) {
        let modifiers = current_modifiers();
        let state = &self.state;
        if state.last_reported_modifiers.replace(Some(modifiers)) == Some(modifiers) {
            return;
        }
        if let Some(mut callback) = state.callbacks.input.take() {
            callback(PlatformInput::ModifiersChanged(ModifiersChangedEvent {
                modifiers,
                capslock: current_capslock(),
            }));
            state.callbacks.input.set(Some(callback));
        }
    }

    fn key_down_before_native_view(&self, key: VIRTUAL_KEY, lparam: LPARAM) -> bool {
        self.report_modifiers();
        let Some((keystroke, prefer_character_input)) =
            parse_normal_key(key, lparam, current_modifiers())
        else {
            return false;
        };
        let views = &self.state.native_views;
        let Some(mut callback) = views.key_down_before.take() else {
            return false;
        };
        let used = callback(KeyDownEvent {
            keystroke,
            is_held: lparam.0 & (1 << 30) != 0,
            prefer_character_input,
        });
        views.key_down_before.set(Some(callback));
        used
    }

    /// Hands on a message to the native view it belongs to. Returns `None` for
    /// one that the window handles itself, maybe as well.
    pub(crate) fn handle_native_view_msg(
        self: &Rc<Self>,
        handle: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> Option<isize> {
        let views = &self.state.native_views;
        if views.attached.borrow().is_empty() {
            return None;
        }
        match message {
            WM_MOUSEMOVE => {
                let position = point_of(lparam);
                let is_drag = u32::from(wparam.loword()) & BUTTONS_HELD != 0;
                if !is_drag {
                    // The release can have gone to another window.
                    self.end_press();
                }
                if let Some((id, _)) = views.pressed.get() {
                    // A drag stays with the view it began in, wherever it goes.
                    self.send_mouse(id, message, wparam, 0, position);
                    return Some(0);
                }
                // One that began in the window's own content stays there.
                let id = if is_drag {
                    None
                } else {
                    self.native_view_at(position)
                };
                self.hover_native_view(id);
                if let Some(id) = id {
                    self.send_mouse(id, message, wparam, 0, position);
                }
                // The window hears of the move too, so that what the pointer
                // left is no longer hovered.
                None
            }
            WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN => {
                let position = point_of(lparam);
                let (button, bit) = button_of(message, wparam)?;
                let id = match views.pressed.get() {
                    Some((id, _)) => id,
                    None => self.native_view_at(position)?,
                };
                // GPUI goes first. The press reaches nothing behind the view,
                // but the window's own content notices a press outside of it,
                // and an element in front of the view can keep the press.
                let is_kept = self
                    .dispatch_mouse_down(handle, button, lparam)
                    .is_some_and(|result| !result.propagate || result.default_prevented);
                if is_kept || views.placement(id).is_none() {
                    return Some(0);
                }
                let is_double = self.state.click_state.current_count.get().is_multiple_of(2);
                let kind = if is_double {
                    double_click_message(message)
                } else {
                    message
                };
                views.press(id, bit);
                self.send_mouse(id, kind, wparam, wparam.hiword().into(), position);
                if let Some(mut callback) = views.view_focused.take() {
                    callback(id);
                    views.view_focused.set(Some(callback));
                }
                Some(0)
            }
            WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP | WM_XBUTTONUP => {
                let (_, bit) = button_of(message, wparam)?;
                let id = views.release(bit)?;
                let data = wparam.hiword().into();
                self.send_mouse(id, message, wparam, data, point_of(lparam));
                // GPUI was told of the press, so it is told of the release.
                None
            }
            WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
                let mut position = point_of(lparam);
                unsafe { ScreenToClient(handle, &mut position).ok().log_err()? };
                let id = match views.pressed.get() {
                    Some((id, _)) => id,
                    None => self.native_view_at(position)?,
                };
                let distance = i32::from(wparam.signed_hiword()) as u32;
                self.send_mouse(id, message, wparam, distance, position);
                Some(0)
            }
            WM_MOUSELEAVE => {
                self.hover_native_view(None);
                None
            }
            WM_CAPTURECHANGED => {
                // The capture also ends with the release, which is noted before.
                if HWND(lparam.0 as _) != handle {
                    self.end_press();
                }
                None
            }
            WM_SETCURSOR => {
                let id = views.under_pointer()?;
                let is_client = u32::from(lparam.loword()) == HTCLIENT;
                if !is_client || !unsafe { IsWindowEnabled(handle) }.as_bool() {
                    return None;
                }
                unsafe { SetCursor(views.get(id)?.cursor()) };
                Some(1)
            }
            WM_SETFOCUS => {
                // The window gets the focus when it is activated.
                self.schedule_native_view_update();
                self.report_modifiers();
                None
            }
            WM_MOVE => {
                let shown: Vec<_> = views
                    .attached
                    .borrow()
                    .iter()
                    .filter(|attached| attached.placement.is_some())
                    .map(|attached| attached.view.clone())
                    .collect();
                for view in shown {
                    view.window_moved();
                }
                None
            }
            WM_SIZE => {
                let is_minimized = wparam.0 == SIZE_MINIMIZED as usize;
                let shown: Vec<_> = views
                    .attached
                    .borrow()
                    .iter()
                    .filter(|attached| attached.placement.is_some())
                    .map(|attached| attached.view.clone())
                    .collect();
                for view in shown {
                    view.show(!is_minimized);
                }
                None
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{NativeViews, plan};
    use gpui::{
        Bounds, ContentMask, HitboxId, NativeViewId, PaintNativeView, ScaledPixels, point, size,
        transparent_black,
    };
    use windows::Win32::Foundation::RECT;

    fn painted(id: u64, bounds: [f32; 4], mask: [f32; 4]) -> PaintNativeView {
        let bounds_of = |[x, y, width, height]: [f32; 4]| {
            Bounds::new(
                point(ScaledPixels(x), ScaledPixels(y)),
                size(ScaledPixels(width), ScaledPixels(height)),
            )
        };
        PaintNativeView {
            order: 0,
            id: NativeViewId::for_test(id),
            hitbox_id: HitboxId::placeholder(),
            bounds: bounds_of(bounds),
            content_mask: ContentMask {
                bounds: bounds_of(mask),
            },
            background: transparent_black(),
        }
    }

    #[test]
    fn a_view_shows_where_it_was_painted_first_and_what_its_clip_leaves() {
        let shown = plan(
            &[
                painted(1, [10., 20., 100., 50.], [0., 0., 60., 60.]),
                painted(2, [0., 0., 10., 10.], [20., 20., 5., 5.]),
                painted(1, [0., 0., 5., 5.], [0., 0., 5., 5.]),
            ],
            1.5,
        );
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].id, NativeViewId::for_test(1));
        let rect = |left, top, right, bottom| RECT {
            left,
            top,
            right,
            bottom,
        };
        assert_eq!(shown[0].bounds, rect(10, 20, 110, 70));
        assert_eq!(shown[0].visible, rect(10, 20, 60, 60));
    }

    #[test]
    fn a_view_keeps_the_mouse_until_every_button_pressed_in_it_is_released() {
        let views = NativeViews::default();
        let id = NativeViewId::for_test(1);
        assert_eq!(views.release(1), None);
        views.press(id, 1);
        views.press(id, 2);
        assert_eq!(views.release(4), None);
        assert_eq!(views.release(1), Some(id));
        assert_eq!(views.under_pointer(), Some(id));
        assert_eq!(views.release(2), Some(id));
        assert_eq!(views.under_pointer(), None);
    }
}
