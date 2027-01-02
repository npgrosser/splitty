//! Promised files on macOS. Paths go out with GPUI itself.
//!
//! GPUI knows no promises, so they get a drag of their own beside its one, which
//! ends then. It does not turn back into that one over its window.
use super::{End, Entry, Promised};
use block2::DynBlock;
use gpui_kit::{App, ExternalDragPayload, Pixels, Point, Window};
use objc2::{
    define_class, msg_send,
    rc::{Allocated, Retained},
    runtime::{NSObject, NSObjectProtocol, ProtocolObject},
    AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, Message,
};
use objc2_app_kit::{
    NSApplication, NSDragOperation, NSDraggingContext, NSDraggingItem, NSDraggingSession,
    NSDraggingSource, NSEvent, NSEventModifierFlags, NSEventType, NSFilePromiseProvider,
    NSFilePromiseProviderDelegate, NSView, NSWindow, NSWorkspace,
};
use objc2_foundation::{
    NSArray, NSCocoaErrorDomain, NSDictionary, NSError, NSLocalizedDescriptionKey,
    NSOperationQueue, NSPoint, NSProcessInfo, NSRect, NSSize, NSString, NSURL,
};
use objc2_uniform_type_identifiers::{UTType, UTTypeData, UTTypeFolder};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    cell::RefCell,
    path::Path,
    ptr,
    sync::{Arc, Mutex, PoisonError},
};

/// `NSFileWriteUnknownError`
const WRITE_FAILED: isize = 512;

/// What the objects of one drag share.
struct Drag {
    promised: Arc<Promised>,
    /// Files are written here. Without one of its own that would be the window's
    /// thread.
    queue: Retained<NSOperationQueue>,
    progress: Mutex<Progress>,
}

#[derive(Default)]
struct Progress {
    /// How many items are done with, in one way or the other.
    done: usize,
    failure: Option<String>,
}

impl Drag {
    fn new(promised: Arc<Promised>) -> Self {
        let queue = NSOperationQueue::new();
        queue.setMaxConcurrentOperationCount(1);
        Self {
            promised,
            queue,
            progress: Mutex::default(),
        }
    }

    fn write(&self, item: usize, to: Option<&Path>) -> Result<(), String> {
        let to = to.ok_or("There is no path to write to.");
        let written = to
            .map_err(str::to_owned)
            .and_then(|to| self.promised.write(item, to));
        let mut progress = self.progress.lock().unwrap_or_else(PoisonError::into_inner);
        progress.done += 1;
        if let Err(why) = &written {
            progress.failure.get_or_insert_with(|| why.clone());
        }
        let is_all = progress.done == self.promised.items.len();
        drop(progress);
        if is_all {
            self.end();
        }
        written
    }

    fn end(&self) {
        let progress = self.progress.lock().unwrap_or_else(PoisonError::into_inner);
        let end = match (&progress.failure, progress.done) {
            (Some(why), _) => End::Failed(why.clone()),
            (None, 0) => End::Cancelled,
            (None, _) => End::Taken,
        };
        drop(progress);
        self.promised.end(end);
    }
}

impl Drop for Drag {
    fn drop(&mut self) {
        // Nobody can take it any more.
        self.end();
    }
}

struct Item {
    drag: Arc<Drag>,
    number: usize,
}

define_class!(
    /// Writes a dragged item where something has taken it.
    // SAFETY: NSObject asks nothing of its subclasses, and this one does not
    // implement `Drop`.
    #[unsafe(super(NSObject))]
    #[ivars = Item]
    struct PromisedItem;

    unsafe impl NSObjectProtocol for PromisedItem {}

    unsafe impl NSFilePromiseProviderDelegate for PromisedItem {
        #[unsafe(method_id(filePromiseProvider:fileNameForType:))]
        fn name(&self, _: &NSFilePromiseProvider, _: &NSString) -> Retained<NSString> {
            let Item { drag, number } = self.ivars();
            NSString::from_str(&drag.promised.items[*number].path)
        }

        #[unsafe(method(filePromiseProvider:writePromiseToURL:completionHandler:))]
        fn write(
            &self,
            _: &NSFilePromiseProvider,
            to: &NSURL,
            done: &DynBlock<dyn Fn(*mut NSError)>,
        ) {
            let Item { drag, number } = self.ivars();
            match drag.write(*number, to.to_file_path().as_deref()) {
                Ok(()) => done.call((ptr::null_mut(),)),
                Err(why) => done.call((Retained::as_ptr(&error(&why)).cast_mut(),)),
            }
        }

        #[unsafe(method_id(operationQueueForFilePromiseProvider:))]
        fn queue(&self, _: &NSFilePromiseProvider) -> Retained<NSOperationQueue> {
            self.ivars().drag.queue.clone()
        }
    }
);

impl PromisedItem {
    fn new(item: Item) -> Retained<Self> {
        let this: Allocated<Self> = Self::alloc();
        let this = this.set_ivars(item);
        // SAFETY: this is how an NSObject is initialized.
        unsafe { msg_send![super(this), init] }
    }
}

struct Carried {
    drag: Arc<Drag>,
    /// Nothing else is sure to keep the source of a drag.
    itself: RefCell<Option<Retained<Source>>>,
}

define_class!(
    /// The app's side of a drag.
    // SAFETY: NSObject asks nothing of its subclasses, and this one does not
    // implement `Drop`.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Carried]
    struct Source;

    unsafe impl NSObjectProtocol for Source {}

    unsafe impl NSDraggingSource for Source {
        #[unsafe(method(draggingSession:sourceOperationMaskForDraggingContext:))]
        fn operations(&self, _: &NSDraggingSession, context: NSDraggingContext) -> NSDragOperation {
            // The app's windows take paths only, but do not look for them.
            if context == NSDraggingContext::OutsideApplication {
                NSDragOperation::Copy
            } else {
                NSDragOperation::None
            }
        }

        #[unsafe(method(draggingSession:endedAtPoint:operation:))]
        fn ended(&self, _: &NSDraggingSession, _: NSPoint, operation: NSDragOperation) {
            if operation == NSDragOperation::None {
                self.ivars().drag.end();
            }
            self.ivars().itself.take();
        }
    }
);

impl Source {
    fn new(drag: Arc<Drag>, main: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(main).set_ivars(Carried {
            drag,
            itself: RefCell::default(),
        });
        // SAFETY: this is how an NSObject is initialized.
        let this: Retained<Self> = unsafe { msg_send![super(this), init] };
        this.ivars().itself.replace(Some(this.clone()));
        this
    }
}

pub(super) fn hand_over(
    promised: Arc<Promised>,
    window: &mut Window,
    cx: &mut App,
) -> Result<Option<ExternalDragPayload>, String> {
    let main = MainThreadMarker::new().ok_or("A drag starts on the main thread.")?;
    let view = view(window).ok_or("The window has no view for a drag.")?;
    let event = event(&view, main).ok_or("There is no event for a drag.")?;
    let drag = Arc::new(Drag::new(promised));
    // The picture keeps its distance from the place of the event.
    let at = event.locationInWindow();
    let frame = NSRect::new(NSPoint::new(at.x - 16., at.y - 16.), NSSize::new(32., 32.));
    let items = drag
        .promised
        .items
        .iter()
        .enumerate()
        .map(|(number, entry)| {
            let kind = kind(entry);
            let item = PromisedItem::new(Item {
                drag: drag.clone(),
                number,
            });
            let provider = NSFilePromiseProvider::initWithFileType_delegate(
                NSFilePromiseProvider::alloc(),
                &kind.identifier(),
                ProtocolObject::from_ref(&*item),
            );
            let icon = NSWorkspace::sharedWorkspace().iconForContentType(&kind);
            let item = {
                // SAFETY: any object will do. It is how the provider keeps its
                // delegate.
                unsafe { provider.setUserInfo(Some(&item)) };
                NSDraggingItem::initWithPasteboardWriter(
                    NSDraggingItem::alloc(),
                    ProtocolObject::from_ref(&*provider),
                )
            };
            // SAFETY: a picture is among what it takes.
            unsafe { item.setDraggingFrame_contents(frame, Some(&icon)) };
            item
        });
    let items: Vec<_> = items.collect();
    let source = Source::new(drag.clone(), main);
    view.beginDraggingSessionWithItems_event_source(
        &NSArray::from_retained_slice(&items),
        &event,
        ProtocolObject::from_ref(&*source),
    );
    cx.stop_active_drag(window);
    Ok(None)
}

pub(super) fn is_covered(_: Point<Pixels>, window: &Window) -> bool {
    let Some(main) = MainThreadMarker::new() else {
        return false;
    };
    let Some(window) = view(window).and_then(|view| view.window()) else {
        return false;
    };
    let front = NSWindow::windowNumberAtPoint_belowWindowWithWindowNumber(
        NSEvent::mouseLocation(),
        0,
        main,
    );
    front != window.windowNumber()
}

fn view(window: &Window) -> Option<Retained<NSView>> {
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        // SAFETY: the handle names the view of a window that is there.
        RawWindowHandle::AppKit(handle) => unsafe {
            Retained::retain(handle.ns_view.as_ptr().cast::<NSView>())
        },
        _ => None,
    }
}

/// The event that a drag begins with. GPUI repeats the last move while the
/// pointer rests outside of the window, and then there is none.
fn event(view: &NSView, main: MainThreadMarker) -> Option<Retained<NSEvent>> {
    let window = view.window()?;
    let number = window.windowNumber();
    let current = NSApplication::sharedApplication(main).currentEvent();
    let current = current.filter(|event| {
        event.r#type() == NSEventType::LeftMouseDragged && event.windowNumber() == number
    });
    current.or_else(|| {
        NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
            NSEventType::LeftMouseDragged,
            window.mouseLocationOutsideOfEventStream(),
            NSEventModifierFlags::empty(),
            NSProcessInfo::processInfo().systemUptime(),
            number,
            None,
            0,
            1,
            1.,
        )
    })
}

fn kind(entry: &Entry) -> Retained<UTType> {
    // SAFETY: both are constants of the system.
    let (folder, data) = unsafe { (UTTypeFolder, UTTypeData) };
    if entry.is_folder {
        return folder.retain();
    }
    let extension = Path::new(&entry.path).extension();
    let extension = extension.and_then(|extension| extension.to_str());
    extension
        .and_then(|it| UTType::typeWithFilenameExtension(&NSString::from_str(it)))
        // Some are those of folders that look like a file.
        .filter(|kind| kind.conformsToType(data))
        .unwrap_or_else(|| data.retain())
}

fn error(why: &str) -> Retained<NSError> {
    let text = NSString::from_str(why);
    // SAFETY: the keys are constants of the system, and this one names a text.
    unsafe {
        let about = NSDictionary::from_slices(&[NSLocalizedDescriptionKey], &[text.as_ref()]);
        NSError::errorWithDomain_code_userInfo(NSCocoaErrorDomain, WRITE_FAILED, Some(&about))
    }
}
