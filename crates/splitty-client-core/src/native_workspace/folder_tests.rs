//! Files and folders between this computer and the folder of a pane, through
//! the real worker and the real service.
use super::*;
use crate::document::{Browse, FolderAsk, FolderRequest};
use crate::transfers::{chosen, download, inspect, look, upload};
use crate::transfers::{Decision, Link, Progress, Promise, Promised, Wanted};
use splitty_core::protocol::entries::Action;
use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tokio::sync::watch;

/// What happens before a command of a job reaches the worker.
type Before = Box<dyn FnMut(&CommandKind) + Send>;

/// A service whose pane shows the folder `there`, and a folder `here`.
struct Bench {
    link: Link,
    /// Sends a command to the worker.
    send: Arc<dyn Fn(CommandKind) -> bool + Send + Sync>,
    before: Arc<Mutex<Before>>,
    here: tempfile::TempDir,
    there: tempfile::TempDir,
    stop: Arc<AtomicBool>,
    worker: tokio::task::JoinHandle<anyhow::Result<()>>,
}

impl Bench {
    async fn start() -> Option<Self> {
        if !splitty_core::pty::testing::pty_available() {
            return None;
        }
        let there = tempfile::tempdir().unwrap();
        let folder = there.path().canonicalize().unwrap();
        let (runtime, _) = crate::appearance::local::tests::fixture();
        let (commands, receiver) = mpsc::channel(64);
        let (sender, mut updates) = mpsc::channel(64);
        let stop = Arc::new(AtomicBool::new(false));
        let worker = tokio::spawn(run_service(
            crate::EmbeddedService::from_runtime(runtime),
            receiver,
            sender,
            stop.clone(),
            Arc::new(AtomicBool::new(false)),
            ColorScheme::Dark,
        ));
        let mut asked = false;
        let (owner, pane) = loop {
            let next = tokio::time::timeout(Duration::from_secs(20), updates.recv());
            let Update::Workspace(window) = next.await.expect("an update").expect("a worker")
            else {
                continue;
            };
            let model = window.local_source();
            let Some(screen) = model.snapshot().filter(|_| !model.routes().is_empty()) else {
                continue;
            };
            let owner = model.source_token();
            if let Some(pane) = screen.panes.values().find(|pane| pane.viewer.is_some()) {
                break (owner, pane.id.to_string());
            }
            if !std::mem::replace(&mut asked, true) {
                let open = CommandKind::OpenFile {
                    tab: FileTab::Beside,
                    screen: model.shown_screen_id().unwrap().into(),
                    pane: model.routes()[0].pane_id.clone(),
                    path: folder.to_str().unwrap().into(),
                };
                commands.send(Command::new(owner, open)).await.unwrap();
            }
        };
        // A window takes its updates all the time.
        tokio::spawn(async move { while updates.recv().await.is_some() {} });
        let before: Arc<Mutex<Before>> = Arc::new(Mutex::new(Box::new(|_| ())));
        let hook = before.clone();
        let send: Arc<dyn Fn(CommandKind) -> bool + Send + Sync> = Arc::new(move |kind| {
            hook.lock().unwrap()(&kind);
            commands.try_send(Command::new(owner, kind)).is_ok()
        });
        let sends = send.clone();
        let link = Link::new(&pane, move |kind| sends(kind), tokio::time::sleep);
        Some(Self {
            link,
            send,
            before,
            here: tempfile::tempdir().unwrap(),
            there,
            stop,
            worker,
        })
    }

    fn here(&self, name: &str) -> PathBuf {
        self.here.path().join(name)
    }

    fn there(&self, name: &str) -> PathBuf {
        self.there.path().canonicalize().unwrap().join(name)
    }

    fn folder(&self) -> String {
        self.there
            .path()
            .canonicalize()
            .unwrap()
            .to_str()
            .unwrap()
            .into()
    }

    fn wanted(&self, name: &str) -> Wanted {
        let entry = fs::metadata(self.there(name));
        Wanted {
            directory: self.folder(),
            name: name.into(),
            is_folder: entry.as_ref().is_ok_and(|entry| entry.is_dir()),
            size: entry.map_or(0, |entry| entry.len()),
        }
    }

    async fn end(self) {
        self.stop.store(true, Ordering::Release);
        let _ = self.worker.await;
    }
}

/// Every file below a folder with its text, and every folder with none.
fn all_below(folder: &Path) -> Vec<(String, Option<String>)> {
    let mut found = Vec::new();
    let mut waiting = vec![folder.to_owned()];
    while let Some(next) = waiting.pop() {
        for entry in fs::read_dir(next).unwrap() {
            let path = entry.unwrap().path();
            let name = path.strip_prefix(folder).unwrap().to_str().unwrap().into();
            if path.is_dir() {
                found.push((name, None));
                waiting.push(path);
            } else {
                found.push((name, Some(fs::read_to_string(path).unwrap())));
            }
        }
    }
    found.sort();
    found
}

fn write(path: PathBuf, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

#[tokio::test]
async fn a_folder_comes_down_whole_and_takes_no_others_place() {
    let Some(bench) = Bench::start().await else {
        return;
    };
    let long = "0123456789abcdef".repeat(100_000);
    for (name, text) in [
        ("docs/a b.txt", "text"),
        ("docs/.env", "SECRET=1"),
        ("docs/sub/empty", ""),
        ("docs/sub/long", &long),
        ("one.txt", "one"),
    ] {
        write(bench.there(name), text);
    }
    fs::create_dir(bench.there("docs/nothing")).unwrap();
    std::os::unix::fs::symlink("/", bench.there("docs/root")).unwrap();
    write(bench.here("docs/mine"), "mine");

    let (report, progress) = watch::channel(Progress::default());
    let wanted = [bench.wanted("docs"), bench.wanted("one.txt")];
    let done = download(&bench.link, &wanted, bench.here.path(), &report)
        .await
        .unwrap();
    assert_eq!(done.paths, [bench.here("docs (2)"), bench.here("one.txt")]);
    assert_eq!((done.files, done.left_out), (5, 1));
    let now = *progress.borrow();
    assert_eq!((now.files_done, now.bytes_done), (now.files, now.bytes));
    assert_eq!(
        (now.percent(), now.bytes),
        (100, 12 + 3 + long.len() as u64)
    );
    let below = all_below(&bench.here("docs (2)"));
    let text = |text: &str| Some(text.to_owned());
    assert_eq!(
        below,
        [
            (".env".into(), text("SECRET=1")),
            ("a b.txt".into(), text("text")),
            ("nothing".into(), None),
            ("sub".into(), None),
            ("sub/empty".into(), text("")),
            ("sub/long".into(), text(&long)),
        ]
    );
    assert_eq!(
        all_below(&bench.here("docs")),
        [("mine".into(), text("mine"))]
    );
    assert_eq!(fs::read_dir(bench.here.path()).unwrap().count(), 3);
    bench.end().await;
}

#[tokio::test]
async fn what_is_promised_is_read_in_the_version_that_was_taken() {
    let Some(bench) = Bench::start().await else {
        return;
    };
    for (name, text) in [
        ("docs/a.txt", "one"),
        ("docs/A.txt", "other"),
        ("docs/sub/b.txt", "two"),
        ("one.txt", "one, longer than listed"),
    ] {
        write(bench.there(name), text);
    }
    std::os::unix::fs::symlink("/", bench.there("docs/root")).unwrap();
    let mut one = bench.wanted("one.txt");
    one.size = 3;
    let promise = Promise::new(bench.link.clone(), vec![one, bench.wanted("docs")]);
    let shown = |entries: &[Promised]| -> Vec<(String, u64)> {
        let entries = entries.iter();
        entries.map(|it| (it.path.clone(), it.size)).collect()
    };
    let named = |name: &str, size| (name.to_owned(), size);
    assert_eq!(
        shown(&promise.items()),
        [named("one.txt", 3), named("docs", 0)]
    );
    assert!(
        promise.read(0, 0, 10).await.is_err(),
        "nothing is known yet"
    );
    let (entries, left_out) = promise.entries().await.unwrap();
    assert_eq!(
        shown(&entries),
        [
            named("one.txt", 23),
            named("docs", 0),
            named("docs/A.txt", 5),
            named("docs/a (2).txt", 3),
            named("docs/sub", 0),
            named("docs/sub/b.txt", 3),
        ]
    );
    assert_eq!(left_out, 1);
    let part = |entry, offset, length| promise.read(entry, offset, length);
    assert_eq!(part(0, 5, 6).await.unwrap(), b"longer");
    assert_eq!(part(0, 20, 10).await.unwrap(), b"ted");
    assert_eq!(part(0, 23, 10).await.unwrap(), b"");
    assert_eq!(part(3, 0, 10).await.unwrap(), b"one");
    assert!(part(1, 0, 10).await.is_err(), "a folder has no bytes");
    write(bench.there("docs/sub/b.txt"), "new");
    assert_eq!(part(5, 0, 10).await, Err("changed".into()));
    bench.end().await;
}

#[tokio::test]
async fn a_download_is_complete_or_leaves_nothing() {
    let Some(bench) = Bench::start().await else {
        return;
    };
    let (report, _progress) = watch::channel(Progress::default());
    write(bench.there("docs/a"), "a");
    fs::File::create(bench.there("docs/huge"))
        .and_then(|file| file.set_len(513 * 1024 * 1024))
        .unwrap();
    for (name, code) in [("docs", "too_large"), ("gone", "not_found")] {
        let wanted = [bench.wanted("docs/a"), bench.wanted(name)];
        let failed = download(&bench.link, &wanted[1..], bench.here.path(), &report).await;
        assert_eq!(failed, Err(code.to_owned()));
        assert_eq!(fs::read_dir(bench.here.path()).unwrap().count(), 0);
    }

    // A file that changes is read again from its beginning, and only once.
    let part = 1024 * 1024;
    for (changes, expected) in [
        (1, Ok("new".to_owned())),
        (usize::MAX, Err("changed".to_owned())),
    ] {
        let file = bench.there("log");
        fs::write(&file, vec![b'x'; 2 * part]).unwrap();
        let mut left = changes;
        *bench.before.lock().unwrap() = Box::new(move |kind| {
            let CommandKind::ReadViewer {
                media: Some(at), ..
            } = kind
            else {
                return;
            };
            if at.offset > 0 && left > 0 {
                left -= 1;
                // Another length each time, whatever the clock says.
                let text = if changes == 1 {
                    "new".into()
                } else {
                    "x".repeat(2 * part + left % 7)
                };
                fs::write(&file, text).unwrap();
            }
        });
        let wanted = [bench.wanted("log")];
        let result = download(&bench.link, &wanted, bench.here.path(), &report).await;
        let result = result.map(|done| fs::read_to_string(&done.paths[0]).unwrap());
        assert_eq!(result, expected);
    }
    assert_eq!(all_below(bench.here.path()).len(), 1);
    bench.end().await;
}

#[tokio::test]
async fn files_go_up_under_their_names_and_replace_only_what_the_user_has_seen() {
    let Some(bench) = Bench::start().await else {
        return;
    };
    let long = "0123456789abcdef".repeat(100_000);
    for (name, text) in [
        ("site/a.txt", "new a"),
        ("site/css/b c.css", "new b"),
        ("site/long", &long),
        (".env", "new env"),
        ("run.sh", "#!"),
    ] {
        write(bench.here(name), text);
    }
    fs::set_permissions(bench.here("run.sh"), fs::Permissions::from_mode(0o700)).unwrap();
    fs::set_permissions(bench.here(".env"), fs::Permissions::from_mode(0o600)).unwrap();
    let files = chosen(&["site", ".env", "run.sh"].map(|name| bench.here(name)));
    let old = [
        ("site/a.txt", "old a"),
        ("site/mine", "mine"),
        (".env", "old env"),
    ];
    let (report, progress) = watch::channel(Progress::default());
    let text = |name: &str| fs::read_to_string(bench.there(name)).ok();
    let folder = bench.folder();
    let link = &bench.link;

    for decision in [Decision::Skip, Decision::KeepBoth, Decision::Replace] {
        fs::remove_dir_all(bench.there("site")).ok();
        for (name, text) in old {
            write(bench.there(name), text);
        }
        let taken = look(link, &folder, &files).await.unwrap();
        let mut names: Vec<_> = taken.files.keys().map(String::as_str).collect();
        names.sort();
        assert_eq!(names, [".env", "site/a.txt"]);
        report.send_replace(Progress::default());
        let done = upload(link, &folder, &files, &taken, decision, &report)
            .await
            .unwrap();
        assert_eq!(done.failed, []);
        let now = *progress.borrow();
        assert_eq!((now.files_done, now.bytes_done), (5, files.size()));
        assert_eq!(text("site/mine").as_deref(), Some("mine"));
        let (a, env) = match decision {
            Decision::Skip => {
                assert_eq!((done.files, done.skipped), (3, 2));
                assert_eq!(done.names, ["run.sh", "site"]);
                ("old a", "old env")
            }
            Decision::KeepBoth => {
                assert_eq!(done.names, [".env (2)", "run.sh", "site (2)"]);
                assert_eq!(text("site (2)/a.txt").as_deref(), Some("new a"));
                assert_eq!(text("site (2)/css/b c.css").as_deref(), Some("new b"));
                assert_eq!(text(".env (2)").as_deref(), Some("new env"));
                assert_eq!(text("run (2).sh"), None);
                assert_eq!(text("site/css/b c.css"), None);
                fs::remove_file(bench.there("run.sh")).unwrap();
                ("old a", "old env")
            }
            Decision::Replace => {
                assert_eq!((done.files, done.skipped), (5, 0));
                assert_eq!(text("site/long").as_deref(), Some(long.as_str()));
                ("new a", "new env")
            }
        };
        assert_eq!(text("site/a.txt").as_deref(), Some(a));
        assert_eq!(text(".env").as_deref(), Some(env));
        if decision == Decision::Skip {
            let mode = |name: &str| {
                fs::metadata(bench.there(name))
                    .unwrap()
                    .permissions()
                    .mode()
            };
            assert_eq!(mode("run.sh") & 0o777, 0o700);
            fs::remove_file(bench.there("run.sh")).unwrap();
        }
    }

    // What an agent writes after the question stays.
    let taken = look(link, &folder, &files).await.unwrap();
    write(bench.there("site/a.txt"), "by an agent");
    fs::remove_file(bench.there("run.sh")).unwrap();
    fs::create_dir(bench.there("run.sh")).unwrap();
    let done = upload(link, &folder, &files, &taken, Decision::Replace, &report)
        .await
        .unwrap();
    let failed: Vec<_> = done
        .failed
        .iter()
        .map(|(path, code)| (path.as_str(), code.as_str()))
        .collect();
    assert_eq!(failed, [("run.sh", "exists"), ("site/a.txt", "changed")]);
    assert_eq!(
        (done.files, text("site/a.txt").as_deref()),
        (3, Some("by an agent"))
    );

    // Folders of one name stay apart. Each with a file that is there gets a name
    // of its own, and only those.
    for name in ["one/docs/a", "two/docs/a", "two/docs/b", "three/docs/c"] {
        write(bench.here(name), name);
    }
    write(bench.there("docs/a"), "old");
    let files = ["one/docs", "two/docs", "three/docs"].map(|name| bench.here(name));
    let files = chosen(&files);
    let taken = look(link, &folder, &files).await.unwrap();
    let done = upload(link, &folder, &files, &taken, Decision::KeepBoth, &report)
        .await
        .unwrap();
    assert_eq!(done.names, ["docs", "docs (2)", "docs (3)"]);
    assert_eq!((done.files, done.failed), (4, vec![]));
    let mut new = ["docs (2)", "docs (3)"].map(|name| {
        let [a, b, c] = ["a", "b", "c"].map(|file| text(&format!("{name}/{file}")));
        (a.unwrap(), b, c)
    });
    new.sort();
    let of = |name: &str| name.to_owned();
    assert_eq!(
        new,
        [
            (of("one/docs/a"), None, None),
            (of("two/docs/a"), Some(of("two/docs/b")), None)
        ]
    );
    for (name, expected) in [
        ("docs/a", Some("old")),
        ("docs/b", None),
        ("docs/c", Some("three/docs/c")),
    ] {
        assert_eq!(text(name).as_deref(), expected, "{name}");
    }

    // The parts of two versions are no file, and what is there stays.
    let file = bench.here("log");
    let of = |digit: u8| vec![digit; 1024 * 1024 + 1];
    fs::write(&file, of(b'1')).unwrap();
    write(bench.there("log"), "old");
    let files = chosen(std::slice::from_ref(&file));
    let taken = look(link, &folder, &files).await.unwrap();
    *bench.before.lock().unwrap() = Box::new(move |kind| {
        if let CommandKind::AskFolder(request) = kind {
            if matches!(&request.ask, FolderAsk::Upload(part) if part.offset == 0) {
                fs::write(&file, of(b'2')).unwrap();
            }
        }
    });
    let done = upload(link, &folder, &files, &taken, Decision::Replace, &report)
        .await
        .unwrap();
    assert_eq!(done.failed, [("log".to_owned(), "changed".to_owned())]);
    assert_eq!(text("log").as_deref(), Some("old"));
    bench.end().await;
}

#[tokio::test]
async fn a_transfer_that_is_cancelled_leaves_nothing_on_either_side() {
    let Some(bench) = Bench::start().await else {
        return;
    };
    for place in [bench.here("big"), bench.there("large")] {
        let file = fs::File::create(place).unwrap();
        file.set_len(200 * 1024 * 1024).unwrap();
    }
    let (report, mut progress) = watch::channel(Progress::default());
    let files = chosen(&[bench.here("big")]);
    let folder = bench.folder();
    let taken = look(&bench.link, &folder, &files).await.unwrap();
    for is_upload in [true, false] {
        report.send_replace(Progress::default());
        let job = async {
            if is_upload {
                let all = upload(
                    &bench.link,
                    &folder,
                    &files,
                    &taken,
                    Decision::Skip,
                    &report,
                );
                all.await.map(drop)
            } else {
                let wanted = [bench.wanted("large")];
                download(&bench.link, &wanted, bench.here.path(), &report)
                    .await
                    .map(drop)
            }
        };
        tokio::select! {
            ended = job => panic!("{ended:?}"),
            _ = progress.wait_for(|now| now.bytes_done > 0) => {}
        }
        let left = |folder: &Path, name: &str| {
            let names = fs::read_dir(folder)
                .unwrap()
                .map(|entry| entry.unwrap().file_name());
            names.filter(|found| found != name).count()
        };
        assert_eq!(left(bench.here.path(), "big"), 0);
        let gone = async {
            while left(bench.there.path(), "large") > 0 {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        let gone = tokio::time::timeout(Duration::from_secs(10), gone).await;
        gone.expect("the service forgets the upload");
    }
    bench.end().await;
}

/// Its explorer has closed, and the service forgets the upload all the same.
#[tokio::test]
async fn an_upload_ends_after_its_pane() {
    let Some(bench) = Bench::start().await else {
        return;
    };
    let big = fs::File::create(bench.here("big")).unwrap();
    big.set_len(200 * 1024 * 1024).unwrap();
    let id = Arc::new(Mutex::new(None));
    let seen = id.clone();
    *bench.before.lock().unwrap() = Box::new(move |kind| {
        if let CommandKind::AskFolder(request) = kind {
            if let FolderAsk::Upload(part) = &request.ask {
                *seen.lock().unwrap() = Some(part.id);
            }
        }
    });
    let (report, mut progress) = watch::channel(Progress::default());
    let files = chosen(&[bench.here("big")]);
    let (folder, taken) = (bench.folder(), Default::default());
    let (link, skip) = (&bench.link, Decision::Skip);
    let mut job = Box::pin(upload(link, &folder, &files, &taken, skip, &report));
    tokio::select! {
        ended = &mut job => panic!("{ended:?}"),
        _ = progress.wait_for(|now| now.bytes_done > 0) => {}
    }
    let (reply, _) = mpsc::channel(1);
    let id = id.lock().unwrap().expect("a part was sent");
    let end = CommandKind::AskFolder(Box::new(FolderRequest {
        pane: "closed".into(),
        ask: FolderAsk::CancelUpload(id),
        reply,
    }));
    assert!((bench.send)(end));
    let gone = async {
        while fs::read_dir(bench.there.path()).unwrap().count() > 0 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    let gone = tokio::time::timeout(Duration::from_secs(10), gone).await;
    gone.expect("the service forgets the upload");
    drop(job);
    bench.end().await;
}

#[tokio::test]
async fn a_request_for_a_folder_is_answered_on_its_own_channel() {
    let Some(bench) = Bench::start().await else {
        return;
    };
    write(bench.there("a.txt"), "a");
    fs::create_dir(bench.there("docs")).unwrap();
    let path = |name: &str| bench.there(name).to_str().unwrap().to_owned();
    let to = |entry: &str, directory: &str| Action::Move {
        entries: vec![path(entry)],
        directory: path(directory),
    };
    let moved = bench.link.arrange(to("a.txt", "docs")).await.unwrap();
    assert_eq!(moved.done[0].to, path("docs/a.txt"));
    // The same the other way round undoes it.
    let back = Action::Move {
        entries: vec![moved.done[0].to.clone()],
        directory: bench.folder(),
    };
    assert_eq!(bench.link.arrange(back).await.unwrap().failed, []);
    assert!(bench.there("a.txt").exists());

    let file = |name: &str| Browse {
        directory: bench.folder(),
        name: Some(name.into()),
    };
    let version = inspect(&bench.link, &file("a.txt")).await.unwrap();
    assert!(version.unwrap().starts_with("f-1-"));
    assert_eq!(inspect(&bench.link, &file("gone")).await, Ok(None));
    assert_eq!(
        inspect(&bench.link, &file("docs")).await,
        Err("not_a_file".into())
    );
    assert_eq!(
        bench.link.tree(&path("gone")).await.unwrap_err(),
        "not_found"
    );

    // More at once than the service and the connection have room for.
    let many = (0..40).map(|_| {
        let (link, folder) = (bench.link.clone(), bench.folder());
        tokio::spawn(async move { link.tree(&folder).await })
    });
    for tree in many.collect::<Vec<_>>() {
        assert_eq!(tree.await.unwrap().unwrap().entries.len(), 2);
    }
    bench.end().await;
}
