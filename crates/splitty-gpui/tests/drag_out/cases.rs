//! The app's part: a window with something to drag, and what becomes of it.
use crate::{
    app::drag_out::{self, End, Entry, Promise, Take},
    desktop::{drop_target, press_ok},
    other::{Other, EXPLORER, READER},
};
use futures::{channel::mpsc as tasks, StreamExt as _};
use gpui_kit::{prelude::*, *};
use gpui_platform_windows::{carry_drags_with, Carried};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    fs,
    path::Path,
    process,
    rc::Rc,
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc, Arc, Condvar, Mutex,
    },
    thread,
    time::Duration,
};
use windows::Win32::{
    Foundation::{DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, HWND, LPARAM, POINT, POINTL, S_OK, WPARAM},
    Graphics::Gdi::ClientToScreen,
    System::{
        Com::IDataObject,
        Ole::{IDropSource, IDropTarget, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_NONE},
        SystemServices::{MK_LBUTTON, MODIFIERKEYS_FLAGS},
    },
    UI::{
        Input::KeyboardAndMouse::ReleaseCapture,
        WindowsAndMessaging::{SendMessageW, WM_LBUTTONDOWN, WM_MOUSEMOVE},
    },
};

const MIB: usize = 1024 * 1024;
const NONE: MODIFIERKEYS_FLAGS = MODIFIERKEYS_FLAGS(0);

pub fn run() {
    thread::spawn(|| {
        thread::sleep(Duration::from_secs(180));
        eprintln!("the drags did not finish");
        process::exit(1);
    });
    gpui_kit::application().run(|cx| {
        gpui_kit::init(cx);
        cx.spawn(async move |cx| {
            check(cx).await;
            process::exit(0);
        })
        .detach();
    });
}

/// The cases in turn. What is wrong ends the process with a word about it.
async fn check(cx: &mut AsyncApp) {
    let stage = Stage::open(cx).await;
    // Nobody holds the button of a mouse, so the system's own part ends at once.
    let files = Files::new(project(), Trouble::None, None);
    stage.take_up(Take::Promise(files.clone()));
    stage.mouse(WM_MOUSEMOVE, -20, 80);
    assert_eq!(files.end(cx).await, End::Cancelled);
    assert!(!cx.update(|cx| cx.has_active_drag()));
    println!("a button that is up again ends the drag");

    stage.carry_drags();
    stage.stays_in_the_app(cx).await;
    stage.goes_where_the_window_is_covered(cx).await;
    println!("the way of a drag is right");

    paths_are_copied(&stage, cx).await;
    for (kind, trouble) in [
        (EXPLORER, Trouble::None),
        (EXPLORER, Trouble::Slow),
        (READER, Trouble::None),
    ] {
        promises_are_kept(&stage, kind, trouble, cx).await;
    }
    println!("what is dragged arrives");
    for (kind, trouble) in [
        (EXPLORER, Trouble::Gone),
        (EXPLORER, Trouble::Longer),
        (EXPLORER, Trouble::Shorter),
        (EXPLORER, Trouble::OutOfTheFolder),
        (READER, Trouble::Gone),
    ] {
        promises_fail_as_a_whole(&stage, kind, trouble, cx).await;
    }
    println!("what does not arrive is no file");
}

/// What goes wrong with promised files.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Trouble {
    None,
    /// Every answer takes some time.
    Slow,
    /// The host goes away in the middle of the large file.
    Gone,
    /// The large file has another size than was said.
    Longer,
    Shorter,
    /// A name leads out of the folder that it is copied to.
    OutOfTheFolder,
}

/// The entries of a folder and of two files beside it, with what is in them.
fn project() -> Vec<(Entry, Vec<u8>)> {
    let entry = |path: &str, is_folder, size| {
        let contents = (0..size).map(|at| (at * 31 + at / 251) as u8);
        let entry = Entry {
            path: path.to_owned(),
            is_folder,
            size: size as u64,
        };
        (entry, contents.collect())
    };
    vec![
        entry("Projekt Übersicht", true, 0),
        entry("Projekt Übersicht/leer", true, 0),
        entry("Projekt Übersicht/tief", true, 0),
        entry("Projekt Übersicht/tief/noch tiefer", true, 0),
        entry(
            "Projekt Übersicht/tief/noch tiefer/größe (1).bin",
            false,
            5 * MIB + 123,
        ),
        entry("Projekt Übersicht/leere Datei.txt", false, 0),
        entry("Notiz mit Leerzeichen.txt", false, 9),
        // Whether it ends there takes a question of its own.
        entry("genau.bin", false, MIB),
    ]
}

const LARGE: usize = 4;

struct Files {
    entries: Vec<(Entry, Vec<u8>)>,
    trouble: Trouble,
    /// Takes every answer along through a task of the app, where there is one.
    /// What a host says can come that way.
    tasks: Option<tasks::UnboundedSender<mpsc::Sender<()>>>,
    /// How often its list was asked for.
    lists: AtomicUsize,
    end: Mutex<Option<End>>,
    has_ended: Condvar,
}

impl Files {
    fn new(
        entries: Vec<(Entry, Vec<u8>)>,
        trouble: Trouble,
        tasks: Option<tasks::UnboundedSender<mpsc::Sender<()>>>,
    ) -> Arc<Self> {
        Arc::new(Self {
            entries,
            trouble,
            tasks,
            lists: AtomicUsize::new(0),
            end: Mutex::default(),
            has_ended: Condvar::new(),
        })
    }

    fn wait_for_an_answer(&self) {
        if let Some(tasks) = &self.tasks {
            let (answer, answered) = mpsc::channel();
            tasks.unbounded_send(answer).unwrap();
            answered.recv().unwrap();
        }
        if self.trouble == Trouble::Slow {
            thread::sleep(Duration::from_millis(200));
        }
    }

    /// Lets this thread do nothing else until then.
    fn wait_for_the_end(&self, limit: Duration) -> Option<End> {
        let end = self.end.lock().unwrap();
        let end = self
            .has_ended
            .wait_timeout_while(end, limit, |end| end.is_none());
        end.unwrap().0.clone()
    }

    /// Waits for it while the app goes on.
    async fn end(&self, cx: &mut AsyncApp) -> End {
        for _ in 0..900 {
            if let Some(end) = self.wait_for_the_end(Duration::ZERO) {
                return end;
            }
            // Explorer waits for somebody to read why it stops.
            press_ok();
            pause(cx, 50).await;
        }
        panic!("the promise does not end");
    }
}

impl Promise for Files {
    fn items(&self) -> Vec<Entry> {
        let entries = self.entries.iter().map(|(entry, _)| entry.clone());
        entries.filter(|entry| !entry.path.contains('/')).collect()
    }

    fn entries(&self) -> Result<Vec<Entry>, String> {
        self.lists.fetch_add(1, Ordering::SeqCst);
        self.wait_for_an_answer();
        let entries = self.entries.iter().map(|(entry, _)| entry.clone());
        let mut entries: Vec<_> = entries.collect();
        match self.trouble {
            Trouble::Longer => entries[LARGE].size = 1000,
            Trouble::Shorter => entries[LARGE].size += 1,
            Trouble::OutOfTheFolder => {
                entries[LARGE].path = "Projekt Übersicht/../../evil.bin".to_owned();
            }
            _ => {}
        }
        Ok(entries)
    }

    fn read(&self, entry: usize, offset: u64, length: usize) -> Result<Vec<u8>, String> {
        self.wait_for_an_answer();
        if self.trouble == Trouble::Gone && offset > 2 * MIB as u64 {
            return Err("The host is gone.".to_owned());
        }
        let rest = &self.entries[entry].1[offset as usize..];
        Ok(rest[..rest.len().min(length)].to_vec())
    }

    fn ended(&self, end: End) {
        let before = self.end.lock().unwrap().replace(end);
        assert_eq!(before, None, "it ends twice");
        self.has_ended.notify_all();
    }
}

async fn pause(cx: &mut AsyncApp, millis: u64) {
    let time = Duration::from_millis(millis);
    cx.background_executor().timer(time).await;
}

/// All that is in a folder, by path. A folder has no contents.
fn listing(folder: &Path) -> BTreeMap<String, Option<Vec<u8>>> {
    let mut found = BTreeMap::new();
    let mut open = vec![folder.to_owned()];
    while let Some(next) = open.pop() {
        for entry in fs::read_dir(next).unwrap() {
            let path = entry.unwrap().path();
            let name = path.strip_prefix(folder).unwrap().to_str().unwrap();
            let contents = (!path.is_dir()).then(|| fs::read(&path).unwrap_or_default());
            found.insert(name.replace('\\', "/"), contents);
            if path.is_dir() {
                open.push(path);
            }
        }
    }
    found
}

fn as_listing(entries: &[(Entry, Vec<u8>)]) -> BTreeMap<String, Option<Vec<u8>>> {
    let entries = entries.iter().map(|(entry, contents)| {
        let contents = (!entry.is_folder).then(|| contents.clone());
        (entry.path.clone(), contents)
    });
    entries.collect()
}

/// Not a word about megabytes of contents.
fn assert_same(
    found: &BTreeMap<String, Option<Vec<u8>>>,
    wanted: &BTreeMap<String, Option<Vec<u8>>>,
    what: &str,
) {
    let names = |all: &BTreeMap<String, Option<Vec<u8>>>| all.keys().cloned().collect::<Vec<_>>();
    assert_eq!(names(found), names(wanted), "{what}");
    for (name, contents) in wanted {
        assert!(&found[name] == contents, "{what}: {name} has changed");
    }
}

async fn paths_are_copied(stage: &Stage, cx: &mut AsyncApp) {
    let home = tempfile::tempdir().unwrap();
    for (entry, contents) in project() {
        let path = home.path().join(entry.path);
        if entry.is_folder {
            fs::create_dir(path).unwrap();
        } else {
            fs::write(path, contents).unwrap();
        }
    }
    let mut folders = vec![home.path().to_owned()];
    // A folder in WSL is not on every system: `<distribution>:<path>`.
    if let Ok(folder) = std::env::var("SPLITTY_TEST_WSL_FOLDER") {
        let (distribution, path) = folder.split_once(':').unwrap();
        folders.push(drag_out::wsl_path(path, distribution).unwrap());
    }
    for from in folders {
        let to = tempfile::tempdir().unwrap();
        let other = Other::start(EXPLORER, to.path());
        let target = other.target();
        let items = fs::read_dir(&from).unwrap().map(|entry| {
            let path = entry.unwrap().path();
            let is_folder = path.is_dir();
            (path, is_folder)
        });
        let take = Take::Files(items.collect());
        let carry =
            move |data: &IDataObject, source: &IDropSource| let_go_over(&target, data, source);
        let (_, effect) = stage.drag(take, carry, cx).await;
        assert_eq!(effect, DROPEFFECT_COPY);
        // Explorer copies in the background and says nothing at the end.
        let wanted = listing(&from);
        let mut found = BTreeMap::new();
        for _ in 0..200 {
            pause(cx, 100).await;
            found = listing(to.path());
            if found == wanted {
                break;
            }
        }
        assert_same(&found, &wanted, "paths");
        assert!(listing(&from) == wanted, "a copy is not a move");
        println!("{} entries by their paths", wanted.len());
    }
}

async fn promises_are_kept(stage: &Stage, kind: &str, trouble: Trouble, cx: &mut AsyncApp) {
    let what = format!("{kind}, {trouble:?}");
    // Explorer reads after the drop. Once it has to without the window's thread,
    // which only waits for the end then. Otherwise every answer needs a task of
    // the app, also while the thread waits for a drop that takes its time.
    let is_blocked = kind == EXPLORER && trouble == Trouble::None;
    let tasks = (!is_blocked).then(|| answer_in_a_task(cx));
    let mut entries = project();
    if kind == READER {
        // It wants to see the names first, which a folder has not before it is
        // listed.
        entries.drain(..entries.len() - 2);
    }
    let files = Files::new(entries, trouble, tasks);
    let to = tempfile::tempdir().unwrap();
    let other = Other::start(kind, to.path());
    let (target, promise) = (other.target(), files.clone());
    let carry = move |data: &IDataObject, source: &IDropSource| {
        let carried = let_go_over(&target, data, source);
        if is_blocked {
            let end = promise.wait_for_the_end(Duration::from_secs(60));
            end.expect("Explorer waits for the window's thread");
        }
        carried
    };
    let (_, effect) = stage.drag(Take::Promise(files.clone()), carry, cx).await;
    assert_eq!(effect, DROPEFFECT_COPY, "{what}");
    assert_eq!(files.end(cx).await, End::Taken, "{what}");
    assert_eq!(files.lists.load(Ordering::SeqCst), 1, "{what}");
    assert_same(&listing(to.path()), &as_listing(&files.entries), &what);
}

async fn promises_fail_as_a_whole(stage: &Stage, kind: &str, trouble: Trouble, cx: &mut AsyncApp) {
    let what = format!("{kind}, {trouble:?}");
    let mut entries = project();
    if kind == READER {
        entries.drain(..LARGE);
        entries.remove(1);
        entries[0].0.path = "größe (1).bin".to_owned();
    }
    let files = Files::new(entries, trouble, Some(answer_in_a_task(cx)));
    let home = tempfile::tempdir().unwrap();
    let to = home.path().join("to");
    fs::create_dir(&to).unwrap();
    let other = Other::start(kind, &to);
    let target = other.target();
    let carry = move |data: &IDataObject, source: &IDropSource| let_go_over(&target, data, source);
    stage.drag(Take::Promise(files.clone()), carry, cx).await;
    match files.end(cx).await {
        End::Failed(why) => println!("{what}: {why}"),
        end => panic!("{what}: {end:?}"),
    }
    // Others may have arrived before, but this one did not.
    let found = listing(&to);
    let large = files.entries.iter().max_by_key(|(entry, _)| entry.size);
    let (large, _) = large.unwrap();
    assert!(!found.contains_key(&large.path), "{what}");
    let wanted = as_listing(&files.entries);
    let wanted = wanted
        .into_iter()
        .filter(|(name, _)| found.contains_key(name));
    assert_same(&found, &wanted.collect(), &what);
    assert_eq!(fs::read_dir(home.path()).unwrap().count(), 1, "{what}");
}

/// A task of the app that lets answers through.
fn answer_in_a_task(cx: &mut AsyncApp) -> tasks::UnboundedSender<mpsc::Sender<()>> {
    let (asked, mut questions) = tasks::unbounded::<mpsc::Sender<()>>();
    cx.spawn(async move |_| {
        while let Some(answer) = questions.next().await {
            let _ = answer.send(());
        }
    })
    .detach();
    asked
}

/// What the system does of a drag that goes to `target` and is let go there.
fn let_go_over(target: &IDropTarget, data: &IDataObject, source: &IDropSource) -> Carried {
    let at = POINTL::default();
    let mut effect = DROPEFFECT_COPY;
    // SAFETY: these are the calls of `DoDragDrop`, in its order.
    unsafe {
        assert_eq!(source.QueryContinueDrag(false, MK_LBUTTON), S_OK);
        target.DragEnter(data, MK_LBUTTON, at, &mut effect).unwrap();
        assert_eq!(effect, DROPEFFECT_COPY);
        target.DragOver(MK_LBUTTON, at, &mut effect).unwrap();
        assert_eq!(effect, DROPEFFECT_COPY);
        assert_eq!(source.QueryContinueDrag(false, NONE), DRAGDROP_S_DROP);
        effect = DROPEFFECT_COPY;
        if let Err(error) = target.Drop(data, NONE, at, &mut effect) {
            return (error.code(), DROPEFFECT_NONE);
        }
        (DRAGDROP_S_DROP, effect)
    }
}

type Carry = Box<dyn FnOnce(&IDataObject, &IDropSource) -> Carried>;

/// What the window and the cases have in common.
#[derive(Default)]
struct Shared {
    take: RefCell<Option<Take>>,
    carry: RefCell<Option<Carry>>,
    /// How often something of the window was let go of over it.
    landed: Cell<usize>,
    /// How often that was seen as files from outside.
    landed_as_files: Cell<usize>,
}

/// A window full of one thing to drag.
struct Board(Rc<Shared>);

struct Dragged;

impl Render for Board {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let (offered, landed, as_files) = (self.0.clone(), self.0.clone(), self.0.clone());
        div()
            .id("board")
            .size_full()
            .on_drag(Dragged, |_, _, _, cx| cx.new(|_| EmptyView))
            .external_drag_payload(move |_: &Dragged, window, cx| {
                let take = offered.take.borrow_mut().take()?;
                drag_out::payload(take, window, cx)
            })
            .on_drag_move::<Dragged>(|_, window, cx| drag_out::moved(window, cx))
            .on_drop::<Dragged>(move |_, _, _| landed.landed.set(landed.landed.get() + 1))
            .on_drop::<ExternalPaths>(move |_, _, _| {
                as_files
                    .landed_as_files
                    .set(as_files.landed_as_files.get() + 1);
            })
    }
}

struct Stage {
    shared: Rc<Shared>,
    board: HWND,
    /// Another window of the app, over the right half of the board.
    front: HWND,
    scale: f32,
}

impl Stage {
    async fn open(cx: &mut AsyncApp) -> Self {
        let shared = Rc::new(Shared::default());
        let mut handles = Vec::new();
        let mut scale = 1.;
        for (left, width) in [(100., 600.), (400., 400.)] {
            let shared = shared.clone();
            let bounds = Bounds::new(point(px(left), px(100.)), size(px(width), px(400.)));
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            };
            let window = cx.update(|cx| cx.open_window(options, |_, cx| cx.new(|_| Board(shared))));
            let window = window.await.unwrap();
            let handle = window.update(cx, |_, window, _| {
                scale = window.scale_factor();
                assert!(drag_out::is_offered(true, window) && drag_out::is_offered(false, window));
                match HasWindowHandle::window_handle(window).unwrap().as_raw() {
                    RawWindowHandle::Win32(handle) => HWND(handle.hwnd.get() as _),
                    other => panic!("{other:?}"),
                }
            });
            handles.push(handle.unwrap());
            // It is drawn then, and there is something under the pointer.
            pause(cx, 500).await;
        }
        Self {
            shared,
            board: handles[0],
            front: handles[1],
            scale,
        }
    }

    /// Has the cases do what the system does, from now on.
    fn carry_drags(&self) {
        let shared = self.shared.clone();
        carry_drags_with(move |data, source| {
            // The system takes the mouse from the window.
            let _ = unsafe { ReleaseCapture() };
            let carry = shared.carry.borrow_mut().take();
            carry.expect("a drag that was not expected")(data, source)
        });
    }

    fn mouse(&self, message: u32, x: i16, y: i16) {
        let at = LPARAM(isize::from(y) << 16 | (x as u16) as isize);
        let held = WPARAM(MK_LBUTTON.0 as usize);
        // SAFETY: the window is one of this thread.
        unsafe { SendMessageW(self.board, message, Some(held), Some(at)) };
    }

    /// Takes something up in the window.
    fn take_up(&self, take: Take) {
        self.shared.take.replace(Some(take));
        self.mouse(WM_LBUTTONDOWN, 30, 60);
        self.mouse(WM_MOUSEMOVE, 50, 80);
        assert!(self.shared.take.borrow().is_some(), "still in the window");
    }

    /// Drags something out of the window, where `carry` does what the system
    /// does.
    async fn drag(
        &self,
        take: Take,
        carry: impl FnOnce(&IDataObject, &IDropSource) -> Carried + 'static,
        cx: &mut AsyncApp,
    ) -> Carried {
        let carried = self.expect(carry);
        self.take_up(take);
        self.mouse(WM_MOUSEMOVE, -20, 80);
        let carried = carried.await.expect("the drag was not handed over");
        assert!(!cx.update(|cx| cx.has_active_drag()), "the app still drags");
        carried
    }

    fn expect(
        &self,
        carry: impl FnOnce(&IDataObject, &IDropSource) -> Carried + 'static,
    ) -> futures::channel::oneshot::Receiver<Carried> {
        let (done, carried) = futures::channel::oneshot::channel();
        self.shared
            .carry
            .replace(Some(Box::new(move |data, source| {
                let end = carry(data, source);
                let _ = done.send(end);
                end
            })));
        carried
    }

    /// A drag that comes back is what it was before, and one that is given up is
    /// nothing.
    async fn stays_in_the_app(&self, cx: &mut AsyncApp) {
        let app = cx.clone();
        let drags = move || app.update(|cx| cx.has_active_drag());
        let (own, other) = (drop_target(self.board), drop_target(self.front));
        let mut at = POINT { x: 60, y: 90 };
        // SAFETY: the window is there.
        assert!(unsafe { ClientToScreen(self.board, &mut at) }.as_bool());
        let at = POINTL { x: at.x, y: at.y };
        let files = Files::new(project(), Trouble::None, None);
        let carry = move |data: &IDataObject, source: &IDropSource| {
            let enter = |target: &IDropTarget| {
                let (mut entered, mut over) = (DROPEFFECT_COPY, DROPEFFECT_COPY);
                // SAFETY: these are the calls of `DoDragDrop`, as all below.
                unsafe {
                    target
                        .DragEnter(data, MK_LBUTTON, at, &mut entered)
                        .unwrap();
                    target.DragOver(MK_LBUTTON, at, &mut over).unwrap();
                }
                assert_eq!(entered, over);
                entered
            };
            let asks_the_system = |effect: DROPEFFECT| {
                // SAFETY: as above.
                unsafe { source.GiveFeedback(effect) != S_OK }
            };
            assert!(!drags() && asks_the_system(DROPEFFECT_NONE));
            assert_eq!(enter(&own), DROPEFFECT_COPY);
            // The pointer looks as the app wants it.
            assert!(drags() && !asks_the_system(DROPEFFECT_COPY));
            unsafe { own.DragLeave() }.unwrap();
            assert!(!drags() && asks_the_system(DROPEFFECT_NONE));
            // Another window of the app has no use for promised files.
            assert_eq!(enter(&other), DROPEFFECT_NONE);
            assert!(!drags());
            unsafe { other.DragLeave() }.unwrap();
            assert_eq!(enter(&own), DROPEFFECT_COPY);
            assert!(drags());
            let mut effect = DROPEFFECT_COPY;
            unsafe {
                assert_eq!(source.QueryContinueDrag(false, NONE), DRAGDROP_S_DROP);
                own.Drop(data, NONE, at, &mut effect).unwrap();
            }
            (DRAGDROP_S_DROP, effect)
        };
        self.drag(Take::Promise(files.clone()), carry, cx).await;
        assert_eq!(files.end(cx).await, End::Cancelled);
        assert_eq!(files.lists.load(Ordering::SeqCst), 0);
        assert_eq!(self.shared.landed.get(), 1);
        assert_eq!(self.shared.landed_as_files.get(), 0);

        let files = Files::new(project(), Trouble::None, None);
        let give_up = |_: &IDataObject, source: &IDropSource| {
            let asked = unsafe { source.QueryContinueDrag(true, MK_LBUTTON) };
            assert_eq!(asked, DRAGDROP_S_CANCEL);
            (asked, DROPEFFECT_NONE)
        };
        self.drag(Take::Promise(files.clone()), give_up, cx).await;
        assert_eq!(files.end(cx).await, End::Cancelled);
        assert_eq!(files.lists.load(Ordering::SeqCst), 0);
        assert_eq!(self.shared.landed.get(), 1);
    }

    /// What lies in front of the window is outside of it.
    async fn goes_where_the_window_is_covered(&self, cx: &mut AsyncApp) {
        let files = Files::new(project(), Trouble::None, None);
        let carried = self.expect(|_, _| (DRAGDROP_S_CANCEL, DROPEFFECT_NONE));
        self.take_up(Take::Promise(files.clone()));
        self.mouse(WM_MOUSEMOVE, (450. * self.scale) as i16, 120);
        carried.await.expect("the drag was not handed over");
        assert_eq!(files.end(cx).await, End::Cancelled);
    }
}
