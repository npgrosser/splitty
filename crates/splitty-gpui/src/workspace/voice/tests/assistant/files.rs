//! The assistant works with files: in an explorer, as the user does, and with
//! the changes from another branch.
use super::*;
use crate::workspace::recent::Machine;
use crate::workspace::viewer::into_folder;
use splitty_client_core::assistant::{Explorer, LastMove, Target};
use splitty_client_core::capability;
use splitty_client_core::document::entries::{split, Action as Arrange, Outcome as Arranged, Step};
use splitty_client_core::document::folders::{Entry, Kind, Listing};
use splitty_client_core::document::tree::Tree;
use splitty_client_core::document::{FolderAnswer, FolderAsk};
use splitty_client_core::external_links::UserHome;
use splitty_client_core::native_workspace::{
    CheckoutQuestion, Choices, FolderData, ViewerContent, ViewerUpdate, Worktree,
};
use splitty_client_core::workspace::PaneKey;
use splitty_voice::testing::Session;

/// A computer with the folder `/srv/shop`: the terminal `p0` works there, and
/// the explorer `p1` beside it shows it.
struct Shop<'a> {
    window: &'a mut VisualTestContext,
    view: Entity<Workspace>,
    receiver: mpsc::Receiver<WorkerCommand>,
    revision: u64,
    /// Whatever has opened since, behind the terminal.
    opened: Vec<Value>,
    /// What it was told to do.
    did: Vec<String>,
}

const SHOP: &str = "/srv/shop";

fn with_shop(window: &mut VisualTestContext, view: Entity<Workspace>, run: impl FnOnce(&mut Shop)) {
    let mut model = attached_model();
    let source = model.lifecycle_token().source_id();
    model.ui_test_reviews(source);
    let all = [
        capability::VIEWER_FILES,
        capability::VIEWER_TREES,
        capability::UPLOAD_EXACT,
        capability::BRANCH_CHANGES,
    ];
    model.ui_test_capabilities(source, &all);
    model.ui_test_home(source, &["/home/me"]);
    let receiver = setup(window, &view, model);
    let mut shop = Shop {
        window,
        view,
        receiver,
        revision: 3,
        opened: Vec::new(),
        did: Vec::new(),
    };
    shop.changes();
    shop.comes("the explorer", |shop| {
        shop.window.debug_bounds("folder-row-a.md")
    });
    // The drawer takes its shade away.
    pass(shop.window, 1000);
    run(&mut shop);
}

impl Shop<'_> {
    fn updates<T>(&mut self, run: impl FnOnce(&mut Workspace) -> T) -> T {
        update(self.window, &self.view, |w, _, _| run(w))
    }

    fn explorers(&mut self) -> Vec<(PaneKey, Explorer)> {
        update(self.window, &self.view, |w, _, cx| {
            w.voice_scene(cx).explorers()
        })
    }

    /// The explorer, and what it shows now.
    fn explorer(&mut self) -> (PaneKey, Explorer) {
        self.explorers().into_iter().next().unwrap()
    }

    /// Another explorer opens before the terminal.
    fn opens(&mut self, folder: &str) {
        let source = json!({"kind": "file", "path": folder});
        let pane = json!({"role": "viewer", "viewer": {"revision": 1, "source": source}});
        self.opened.push(pane);
        self.changes();
        let id = format!("p{}", self.opened.len() + 1);
        update(self.window, &self.view, |w, window, cx| {
            let pane = w.selected_model().unwrap().pane_key(&id);
            w.bring_into_view(&Target::Pane(pane), window, cx).unwrap();
        });
        self.comes(folder, |shop| {
            let explorers = shop.explorers();
            let mut folders = explorers.iter().map(|(_, it)| it.directory.as_str());
            folders.any(|shown| shown == folder).then_some(())
        });
    }

    /// The user writes this to the assistant, once that knows where the skills
    /// are.
    fn asks_for(&mut self, text: &str) {
        tap(self.window, OPENS);
        self.comes("the skills", |shop| {
            shop.updates(|w| w.voice.library.skills_folders().pop())
        });
        goes_on(self.window, text);
    }

    /// The window hears which panes there are.
    fn changes(&mut self) {
        self.revision += 1;
        let revision = self.revision;
        let file = |id: &str, path: &str| {
            json!({"id": id, "role": "viewer", "viewer": {"revision": 3,
                "source": {"kind": "file", "path": path}, "originPaneId": "p0"}})
        };
        let mut panes =
            json!({"p0": {"id": "p0", "sessionId": "s0", "cwd": SHOP}, "p1": file("p1", SHOP)});
        let mut left = vec!["p0".to_owned()];
        for (at, pane) in self.opened.iter().enumerate() {
            let id = format!("p{}", at + 2);
            panes[&id] = pane.clone();
            panes[&id]["id"] = id.clone().into();
            left.push(id);
        }
        let shown = left.last().unwrap();
        let root = json!({"type": "split", "id": "split", "axis": "horizontal", "sizes": [1, 1],
            "children": [
                {"type": "slot", "id": "left", "paneIds": left, "activePaneId": shown},
                {"type": "slot", "id": "right", "paneIds": ["p1"], "activePaneId": "p1"}
        ]});
        let screen = json!({"type": "mux.screen_snapshot", "screen": {
            "id": "work", "revision": revision, "root": root, "floating": no_floats(),
            "panes": panes,
            "sessions": {"s0": {"id": "s0", "status": "running", "busy": false}},
        }});
        update(self.window, &self.view, |w, window, cx| {
            let mut model = w.model.clone().unwrap();
            let owner = model.lifecycle_token();
            let mut source = model.source_mut(owner.source_id()).unwrap();
            source
                .apply_snapshot(owner.connection_id(), &screen)
                .unwrap();
            drop(source);
            w.reconcile(model, window, cx);
        });
    }

    fn reads(&mut self, pane: &str, content: ViewerContent) {
        update(self.window, &self.view, |w, _, cx| {
            let source = w.selected_model().unwrap().source_token();
            let pane = pane.to_owned();
            let update = ViewerUpdate {
                source,
                pane,
                picture: 0,
                content,
            };
            w.viewer_update(update, cx);
        });
    }

    fn arranges(&mut self, action: &Arrange) -> Arranged {
        let step = |from: Option<&str>, to: String| Step {
            from: from.map(str::to_owned),
            to,
        };
        let name = |path: &str| split(path).unwrap().1.to_owned();
        let (did, done) = match action {
            Arrange::Move { entries, directory } => {
                let to = |path: &String| format!("{directory}/{}", name(path));
                let done = entries.iter().map(|path| step(Some(path), to(path)));
                (
                    format!("move {} to {directory}", entries.join(" ")),
                    done.collect(),
                )
            }
            Arrange::Rename { path, name } => {
                let to = format!("{}/{name}", split(path).unwrap().0);
                (format!("rename {path} {name}"), vec![step(Some(path), to)])
            }
            Arrange::CreateFolder {
                directory,
                name,
                existing,
            } => {
                assert!(!existing);
                let path = format!("{directory}/{name}");
                (format!("make {path}"), vec![step(None, path)])
            }
        };
        self.did.push(did);
        Arranged {
            done,
            failed: Vec::new(),
        }
    }

    /// Do what the window has asked for.
    fn works(&mut self) {
        update(self.window, &self.view, |w, _, cx| w.sync_viewers(cx));
        for command in sent(&mut self.receiver) {
            match command.kind() {
                Command::ReadViewer {
                    pane, browse: None, ..
                } => {
                    let content = ViewerContent::Failed {
                        code: "not_a_file".into(),
                        error: String::new(),
                    };
                    self.reads(pane, content);
                }
                Command::ReadViewer {
                    pane,
                    browse: Some(read),
                    ..
                } if read.target.name.is_none() => {
                    let entry = |(name, kind): (&str, Kind)| Entry {
                        name: name.into(),
                        kind,
                        size: 3,
                        link: false,
                    };
                    let all = [
                        ("src", Kind::Folder),
                        (".env", Kind::File),
                        ("a.md", Kind::File),
                    ];
                    let listing = Listing {
                        entries: all.map(entry).into(),
                        incomplete: false,
                    };
                    let listing = FolderData::Listing(listing.into());
                    let (id, result) = (read.id, Ok(listing));
                    self.reads(pane, ViewerContent::Folder { id, result });
                }
                Command::TemplateApi {
                    connection,
                    request_id,
                    request,
                } => {
                    let outcome = match request {
                        TemplateApiRequest::Skills(_) => skills(&[]),
                        TemplateApiRequest::List => {
                            let none = TemplateCatalogSnapshot::ui_test_fixture(*connection, &[]);
                            TemplateApiOutcome::Catalog(Arc::new(none))
                        }
                        other => panic!("{other:?}"),
                    };
                    let asked = (*connection, *request_id);
                    answers_library(self.window, &self.view, asked, outcome);
                }
                Command::AskFolder(request) => {
                    let answer = match &request.ask {
                        FolderAsk::Arrange(action) => {
                            Ok(FolderAnswer::Arranged(self.arranges(action)))
                        }
                        FolderAsk::Tree(path) => {
                            self.did.push(format!("list {path}"));
                            Ok(FolderAnswer::Tree(Tree::default()))
                        }
                        other => panic!("{other:?}"),
                    };
                    request.reply.try_send(answer).unwrap();
                }
                Command::AskCheckout(CheckoutQuestion::Choices { directory, reply }) => {
                    self.did.push(format!("branches of {directory}"));
                    let worktree = Worktree {
                        path: "/srv/next".into(),
                        branch: None,
                    };
                    let found = Choices {
                        branches: vec!["main".into(), "fix/export".into()],
                        worktrees: vec![worktree],
                    };
                    reply.try_send(Ok(found)).unwrap();
                }
                Command::OpenDiff {
                    directory,
                    base,
                    pane,
                    ..
                } => {
                    let base = base.as_deref().unwrap_or("its start");
                    self.did
                        .push(format!("changes of {directory} from {base} beside {pane}"));
                    self.opened
                        .push(json!({"role": "viewer", "viewer": {"revision": 1,
                        "source": {"kind": "text", "title": "Branch changes",
                            "diff": {"directory": directory}, "branch": true}}}));
                    self.changes();
                }
                Command::OpenFile { path, pane, .. } => {
                    self.did.push(format!("open {path} beside {pane}"));
                    self.opened
                        .push(json!({"role": "viewer", "viewer": {"revision": 1,
                        "source": {"kind": "file", "path": path}}}));
                    self.changes();
                }
                _ => {}
            }
        }
    }

    fn comes<T>(&mut self, what: &str, mut look: impl FnMut(&mut Self) -> Option<T>) -> T {
        let since = Instant::now();
        loop {
            self.works();
            if let Some(found) = look(self) {
                return found;
            }
            assert!(
                since.elapsed() < Duration::from_secs(20),
                "never: {what}. {:?}",
                self.did
            );
            pass(self.window, 10);
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}

/// What has become of these calls, which are in their order, and what else the
/// model has heard by then.
/// It goes on without one that takes longer, and hears of that later.
async fn became<const N: usize>(mind: &mut Session, calls: [&str; N]) -> ([String; N], String) {
    let is_open = |end: &String| end.contains("Still under way.");
    let mut heard = told(&mind.asked().await);
    let mut ends = calls.map(|call| {
        let is_its = |it: &String| it.starts_with(&format!("{call}: "));
        let at = heard.iter().position(is_its);
        heard.remove(at.unwrap_or_else(|| panic!("nothing of {call}: {heard:?}")))
    });
    while ends.iter().any(is_open) {
        mind.respond("later", []).await;
        for news in told(&mind.asked().await) {
            let late = news.split_once("What became of `");
            let late = late.and_then(|(_, it)| it.split_once("`: "));
            // They are carried out one after the other.
            match (late, ends.iter().position(is_open)) {
                (Some((_, end)), Some(at)) => ends[at] = format!("{}: {end}", calls[at]),
                _ => heard.push(news),
            }
        }
    }
    (ends, heard.join("\n"))
}

/// assistant, A Fixed Set Of Actions (Files that the user names, Files that the
/// user has chosen, Compare with a branch): all of it goes through the explorer,
/// and what it cannot do is told.
#[test]
fn it_works_with_files_in_an_explorer() {
    let (tells, is_told) = std::sync::mpsc::channel();
    let (service, script) = serve(move |fake| async move {
        let mut mind = fake.accept().await;
        let list = told(&mind.asked().await).join("\n");
        let shop = "file explorer in \"/srv/shop\", chosen there: \"a.md\"";
        assert!(list.contains(shop), "{list}");
        let step = |id, name, arguments| act(id, name, "Aufräumen", false, arguments);
        let rename = json!({"pane": "p2", "path": "docs/a.md", "name": "b.md"});
        let calls = [
            step("c1", "new_folder", json!({"pane": "p2", "path": "docs"})),
            step(
                "c2",
                "move_files",
                json!({"pane": "p2", "paths": [], "folder": "docs"}),
            ),
            step("c3", "rename_file", rename),
        ];
        mind.respond("r1", calls).await;
        for what in [
            "make the folder \\\"/srv/shop/docs\\\"",
            "move \\\"/srv/shop/a.md\\\" (what is chosen there) to",
            "rename \\\"/srv/shop/docs/a.md\\\" to \\\"b.md\\\"",
        ] {
            let question = mind.judged(&harmless()).await;
            assert!(
                question.contains(what) && question.contains("file explorer in"),
                "{question}"
            );
        }
        let (ends, _) = became(&mut mind, ["c1", "c2", "c3"]).await;
        let expected = [
            "c1: \"/srv/shop/docs\" is there now",
            "c2: \"/srv/shop/a.md\" is now \"/srv/shop/docs/a.md\"",
            "c3: \"/srv/shop/docs/a.md\" is now \"/srv/shop/docs/b.md\"",
        ];
        assert_eq!(ends, expected);

        let undo = step("c4", "command", json!({"name": "Undo Move or Rename"}));
        let load = |id, paths: &[&str]| step(id, "download", json!({"pane": "p2", "paths": paths}));
        mind.respond("r2", [undo, load("c5", &["src", ".env"])])
            .await;
        let back = "in \\\"/srv/shop/docs\\\": \\\"b.md\\\" becomes \\\"a.md\\\"";
        for what in [back, "download \\\"/srv/shop/src\\\""] {
            let question = mind.judged(&harmless()).await;
            assert!(question.contains(what), "{question}");
        }
        let ([undone, begun], _) = became(&mut mind, ["c4", "c5"]).await;
        let back = "c4: \"/srv/shop/docs/b.md\" is now \"/srv/shop/docs/a.md\"";
        assert_eq!(undone, back);
        assert!(begun.starts_with("c5: It has begun."), "{begun}");

        let compare = |id, pane: &str, against: &str| {
            let view = json!({"pane": pane, "what": "changes", "against": against});
            step(id, "view", view)
        };
        let calls = [
            load("c6", &["src/gone"]),
            compare("c7", "p1", "Export"),
            compare("c8", "p2", "next"),
            compare("c9", "p2", "HEAD"),
            compare("c10", "p2", "nobody"),
            step("c11", "view", json!({"pane": "p2", "what": "src"})),
        ];
        mind.respond("r3", calls).await;
        mind.judged(&harmless()).await;
        let calls = ["c6", "c7", "c8", "c9", "c10", "c11"];
        let ([gone, export, next, last, unknown, src], list) = became(&mut mind, calls).await;
        let is_gone = "c6: Problem: \"gone\" is not in the list of that folder";
        assert_eq!(gone, is_gone);
        let is_there = ["c7", "c8", "c9", "c11"].map(|call| format!("{call}: It is there."));
        assert_eq!([export, next, last, src], is_there);
        assert!(
            unknown.contains("\"main\", \"fix/export\". Other worktrees: \"next\""),
            "{unknown}"
        );
        // It knows what has opened, and can go on in it.
        assert!(
            list.contains("file explorer in \"/srv/shop/src\" (visible"),
            "{list}"
        );
        tells.send(()).unwrap();
        mind.respond("r4", [done("c12", "Aufräumen", "")]).await;
        mind.rest().await;
    });
    with_view(|window, view| {
        with_shop(window, view, |shop| {
            let downloads = tempfile::tempdir().unwrap();
            let into = downloads.path().to_path_buf();
            shop.updates(|w| w.explorers.downloads = Some(into));
            click(shop.window, "folder-row-a.md");
            let _directory = speech(shop.window, &service, Some(key()), typing());
            shop.asks_for("räum hier auf");
            shop.comes("the end", |_| is_told.try_recv().ok());
            let expected = [
                "make /srv/shop/docs",
                "move /srv/shop/a.md to /srv/shop/docs",
                "rename /srv/shop/docs/a.md b.md",
                "rename /srv/shop/docs/b.md a.md",
                "list /srv/shop/src",
                "branches of /srv/shop",
                "changes of /srv/shop from fix/export beside p0",
                // The download has led the explorer to `src` by now.
                "branches of /srv/shop",
                "changes of /srv/next from its start beside p1",
                "changes of /srv/shop from HEAD beside p1",
                "branches of /srv/shop",
                "open /srv/shop/src beside p1",
            ];
            assert_eq!(shop.did, expected);
        });
    });
    script.join().unwrap();
}

/// assistant, What Waits For The User: whoever wants to decide about everything
/// reads which files it is about. What goes up, only they choose.
#[test]
fn it_asks_before_it_moves_files_and_leaves_uploads_to_the_user() {
    let (tells, is_told) = std::sync::mpsc::channel();
    let (service, script) = serve(move |fake| async move {
        let mut mind = fake.accept().await;
        mind.asked().await;
        let step = |id, name, arguments| act(id, name, "Aufräumen", false, arguments);
        let files = json!({"pane": "p2", "paths": ["a.md", ".env"], "folder": "src"});
        let calls = [
            step("c1", "command", json!({"name": "Upload Files…"})),
            step("c2", "move_files", files),
        ];
        mind.respond("r1", calls).await;
        let mut news = told(&mind.asked().await).join("\n");
        let opens = "c1: The user does the rest there now.";
        assert!(news.contains(opens), "{news}");
        while !news.contains("the user has agreed to this") {
            mind.respond("r2", []).await;
            news = told(&mind.asked().await).join("\n");
        }
        let agreed = "move \"/srv/shop/a.md\", \"/srv/shop/.env\" to \"/srv/shop/src\". ";
        let moved = "\"/srv/shop/.env\" is now \"/srv/shop/src/.env\"";
        assert!(news.contains(agreed) && news.contains(moved), "{news}");
        tells.send(()).unwrap();
        mind.respond("r3", [done("c3", "Aufräumen", "")]).await;
        mind.rest().await;
    });
    with_view(|window, view| {
        with_shop(window, view, |shop| {
            let mut settings = typing();
            settings.asks = Asks::Always;
            let _directory = speech(shop.window, &service, Some(key()), settings);
            shop.asks_for("räum hier auf");
            shop.comes("the question", |shop| {
                let asked = asks(shop.window, &shop.view);
                let is_it = matches!(asked.as_slice(), [Action::Files { .. }]);
                is_it.then_some(())
            });
            assert!(shop.did.is_empty(), "{:?}", shop.did);
            shop.window.simulate_path_prompt_response(|options| {
                assert!(options.files && !options.directories);
                None
            });
            pass(shop.window, 400);
            tap(shop.window, "tab");
            shop.comes("the end", |_| is_told.try_recv().ok());
            let moved = "move /srv/shop/a.md /srv/shop/.env to /srv/shop/src";
            assert_eq!(shop.did, [moved]);
        });
    });
    script.join().unwrap();
}

/// assistant, A Fixed Set Of Actions (The explorer goes elsewhere) and What Waits
/// For The User (Another move in between): the user looks at something else
/// while the model thinks, and before they answer.
#[test]
fn a_step_is_about_the_files_that_were_meant() {
    let (tells, is_told) = std::sync::mpsc::channel();
    let (leaves, mut has_left) = mpsc::unbounded_channel();
    let (service, script) = serve(move |fake| async move {
        let mut mind = fake.accept().await;
        mind.asked().await;
        tells.send(()).unwrap();
        has_left.recv().await.unwrap();
        let step = |id, name, arguments| act(id, name, "Aufräumen", false, arguments);
        let chosen = json!({"pane": "p2", "paths": [], "folder": "docs"});
        let named = json!({"pane": "p2", "path": ".env", "name": "env"});
        let changes = json!({"pane": "p2", "what": "changes", "against": "export"});
        let calls = [
            step("c0", "view", changes),
            step("c1", "move_files", chosen),
            step("c2", "rename_file", named),
            step("c3", "command", json!({"name": "Undo Move or Rename"})),
        ];
        mind.respond("r1", calls).await;
        let mut news = String::new();
        while !news.contains("is now \"/srv/shop/src/old.md\"") {
            news = told(&mind.asked().await).join("\n");
            mind.respond("r2", []).await;
        }
        tells.send(()).unwrap();
        mind.rest().await;
    });
    with_view(|window, view| {
        with_shop(window, view, |shop| {
            let mut settings = typing();
            settings.asks = Asks::Always;
            let _directory = speech(shop.window, &service, Some(key()), settings);
            click(shop.window, "folder-row-a.md");
            shop.asks_for("räum hier auf");
            shop.comes("its turn", |_| is_told.try_recv().ok());
            // By its call a file of the same name is chosen in another folder.
            click(shop.window, "folder-row-src");
            shop.comes("the folder", |shop| {
                (shop.explorer().1.directory == "/srv/shop/src").then_some(())
            });
            shop.comes("its list", |shop| {
                shop.window.debug_bounds("folder-row-a.md")
            });
            click(shop.window, "folder-row-a.md");
            assert_eq!(shop.explorer().1.paths(), ["/srv/shop/src/a.md"]);
            leaves.send(()).unwrap();
            let question = |shop: &mut Shop, what: fn(&[Action]) -> bool| {
                shop.comes("the question", |shop| {
                    what(&asks(shop.window, &shop.view)).then_some(())
                });
                pass(shop.window, 400);
            };
            question(shop, |asked| {
                matches!(asked, [Action::Files { .. }, Action::Files { .. }])
            });
            click(shop.window, "assistant-confirm");
            let did = |shop: &mut Shop, what: &str| {
                shop.comes(what, |shop| {
                    (shop.did.last().map(String::as_str) == Some(what)).then_some(())
                });
            };
            did(shop, "rename /srv/shop/.env env");
            let expected = [
                "branches of /srv/shop",
                "changes of /srv/shop from fix/export beside p1",
                "move /srv/shop/a.md to /srv/shop/docs",
                "rename /srv/shop/.env env",
            ];
            assert_eq!(shop.did, expected);

            // What was moved last is something else when they answer.
            let undoes = |asked: &[Action]| *asked == [Action::Run(KeyCommand::UndoMove)];
            question(shop, undoes);
            let (explorer, _) = shop.explorer();
            update(shop.window, &shop.view, |w, _, cx| {
                let rename = Arrange::Rename {
                    path: "/srv/shop/src/old.md".into(),
                    name: "new.md".into(),
                };
                let ends = w.arrange_by_path(&explorer, vec![rename], cx);
                ends.unwrap().detach();
            });
            did(shop, "rename /srv/shop/src/old.md new.md");
            pass(shop.window, 400);
            click(shop.window, "assistant-confirm");
            question(shop, undoes);
            did(shop, "rename /srv/shop/src/old.md new.md");
            click(shop.window, "assistant-confirm");
            did(shop, "rename /srv/shop/src/new.md old.md");
            shop.comes("the end", |_| is_told.try_recv().ok());
        });
    });
    script.join().unwrap();
}

/// assistant, A Fixed Set Of Actions (The explorer goes elsewhere), and
/// access-control, What The Assistant Is Told (Somebody else's home): `~` is the
/// home of the user there, whichever pane a call is about. An explorer that the
/// model has not been told of yet does nothing for it.
#[test]
fn a_path_means_the_same_in_every_explorer() {
    let (tells, is_told) = std::sync::mpsc::channel();
    let (opens, mut has_opened) = mpsc::unbounded_channel();
    let (service, script) = serve(move |fake| async move {
        let mut mind = fake.accept().await;
        let list = told(&mind.asked().await).join("\n");
        for line in [
            "p2 file explorer in \"/home/you/app\"",
            "p3 file explorer in \"~/app\"",
        ] {
            assert!(list.contains(line), "{list}");
        }
        let rename = |id, pane: &str, path: &str| {
            let arguments = json!({"pane": pane, "path": path, "name": "b.md"});
            act(id, "rename_file", "Aufräumen", false, arguments)
        };
        let calls = [rename("c1", "p2", "a.md"), rename("c2", "p2", "~/a.md")];
        mind.respond("r1", calls).await;
        for path in ["/home/you/app/a.md", "~/a.md"] {
            let question = mind.judged(&harmless()).await;
            let what = format!("rename \\\"{path}\\\" to \\\"b.md\\\"");
            assert!(question.contains(&what), "{question}");
        }
        let (ends, _) = became(&mut mind, ["c1", "c2"]).await;
        let expected = [
            "c1: \"/home/you/app/a.md\" is now \"/home/you/app/b.md\"",
            "c2: \"~/a.md\" is now \"~/b.md\"",
        ];
        assert_eq!(ends, expected);
        tells.send(()).unwrap();
        has_opened.recv().await.unwrap();
        let view = json!({"pane": "p2", "what": "~/docs"});
        let view = act("c3", "view", "Aufräumen", false, view);
        mind.respond("r2", [view, rename("c4", "p5", "a.md")]).await;
        let mut results = told(&mind.asked().await);
        while !results.iter().any(|result| result.starts_with("c3: ")) {
            mind.respond("r3", []).await;
            results.extend(told(&mind.asked().await));
        }
        let refused = "c4: Problem: This file explorer has shown other things";
        let is_refused = results.iter().any(|result| result.starts_with(refused));
        assert!(is_refused, "{results:?}");
        tells.send(()).unwrap();
        mind.rest().await;
    });
    with_view(|window, view| {
        with_shop(window, view, |shop| {
            shop.opens("/home/you/app");
            shop.opens("/home/me/app");
            let _directory = speech(shop.window, &service, Some(key()), typing());
            shop.asks_for("räum hier auf");
            shop.comes("its turn", |_| is_told.try_recv().ok());
            shop.opens("/home/me/new");
            opens.send(()).unwrap();
            shop.comes("the end", |_| is_told.try_recv().ok());
            let expected = [
                "rename /home/you/app/a.md b.md",
                "rename /home/me/a.md b.md",
                "open /home/me/docs beside p2",
            ];
            assert_eq!(shop.did, expected);
        });
    });
    script.join().unwrap();
}

/// assistant, A Fixed Set Of Actions (A host is connected anew): the user can be
/// somebody else there by then, so a yes from before is nothing for it.
#[test]
fn a_step_is_nothing_for_the_next_connection() {
    let (tells, is_told) = std::sync::mpsc::channel();
    let (service, script) = serve(move |fake| async move {
        let mut mind = fake.accept().await;
        let list = told(&mind.asked().await).join("\n");
        assert!(list.contains("pane p2 file explorer in"), "{list}");
        let named = json!({"pane": "p2", "path": "~/a.md", "name": "b.md"});
        let rename = act("c1", "rename_file", "Aufräumen", false, named);
        mind.respond("r1", [rename]).await;
        let mut news = String::new();
        while !news.contains("Problem: Its computer was connected anew") {
            news = told(&mind.asked().await).join("\n");
            mind.respond("r2", []).await;
        }
        tells.send(()).unwrap();
        mind.rest().await;
    });
    with_view(|window, view| {
        let mut model = WindowWorkspace::new(Uuid::new_v4());
        let (screen, _) = model.ui_test_remote_viewer_fixture("devbox").unwrap();
        let host = screen.source_id();
        // What the service says at the begin of each connection.
        let begins = |model: &mut WindowWorkspace, home: &str| {
            let all = [capability::VIEWER_FILES, capability::VIEWER_TREES];
            model.ui_test_reviews(host);
            model.ui_test_capabilities(host, &all);
            model.ui_test_capabilities(model.lifecycle_token().source_id(), &all);
            model.ui_test_home(host, &[home]);
            model.source_mut(host).unwrap().select_tab("v1");
            model.select(model.lifecycle_token(), &screen).unwrap();
            model.projection(WindowId::FIRST).unwrap()
        };
        let receiver = setup(window, &view, begins(&mut model, "/home/me"));
        let mut shop = Shop {
            window,
            view,
            receiver,
            revision: 4,
            opened: Vec::new(),
            did: Vec::new(),
        };
        let shows = |shop: &mut Shop, home: &str| {
            update(shop.window, &shop.view, |w, window, cx| {
                w.select("v1", window, cx);
                w.sync_viewers(cx);
            });
            let error = String::new();
            let code = "not_a_file".into();
            shop.reads("v1", ViewerContent::Failed { code, error });
            let it = shop.comes("the explorer", |shop| shop.explorers().pop());
            assert_eq!(it.1.home.whole("~", None).as_deref(), Some(home));
        };
        shows(&mut shop, "/home/me");
        pass(shop.window, 1000);
        let mut settings = typing();
        settings.asks = Asks::Always;
        let _directory = speech(shop.window, &service, Some(key()), settings);
        shop.asks_for("räum hier auf");
        shop.comes("the question", |shop| {
            (!asks(shop.window, &shop.view).is_empty()).then_some(())
        });

        model.ui_test_reconnecting(host).unwrap();
        model.ui_test_reached(host).unwrap();
        model.ui_test_viewer_returned(host).unwrap();
        let next = begins(&mut model, "/root");
        update(shop.window, &shop.view, |w, window, cx| {
            w.reconcile(next, window, cx);
        });
        shows(&mut shop, "/root");
        pass(shop.window, 400);
        click(shop.window, "assistant-confirm");
        shop.comes("the end", |_| is_told.try_recv().ok());
        assert!(shop.did.is_empty(), "{:?}", shop.did);
    });
    script.join().unwrap();
}

/// assistant, What Waits For The User (More than anybody reads): nobody decides
/// about what they cannot read, and it does not happen.
#[test]
fn it_leaves_what_is_too_much_to_the_user() {
    let (tells, is_told) = std::sync::mpsc::channel();
    let (service, script) = serve(move |fake| async move {
        let mut mind = fake.accept().await;
        mind.asked().await;
        let undo = json!({"name": "Undo Move or Rename"});
        let undo = act("c1", "command", "Zurück", false, undo);
        mind.respond("r1", [undo]).await;
        let results = told(&mind.asked().await);
        let why = "c1: Problem: The last move was about 2000 files, too many to name here";
        assert!(results[0].starts_with(why), "{}", results[0]);
        tells.send(()).unwrap();
        mind.rest().await;
    });
    with_view(|window, view| {
        with_shop(window, view, |shop| {
            let (explorer, _) = shop.explorer();
            let all: Vec<_> = (0..2000).map(|n| format!("/srv/shop/{n}.md")).collect();
            let ends = update(shop.window, &shop.view, |w, _, cx| {
                w.arrange_by_path(&explorer, into_folder(&all, "/srv/all"), cx)
            });
            ends.unwrap().detach();
            shop.comes("the move", |shop| {
                let moved = shop.updates(|w| w.last_move().map(|(.., steps)| steps.len()));
                moved.filter(|steps| *steps == all.len())
            });
            let did = shop.did.len();
            let _directory = speech(shop.window, &service, Some(key()), typing());
            shop.asks_for("nimm das zurück");
            shop.comes("the end", |_| is_told.try_recv().ok());
            assert_eq!(shop.did.len(), did);
        });
    });
    script.join().unwrap();
}

#[test]
fn a_yes_to_take_back_holds_on_one_computer() {
    let moved = |target: &str| {
        let step = Step {
            from: Some("/srv/a".into()),
            to: "/srv/b".into(),
        };
        let last = LastMove {
            host: Some("devbox".into()),
            home: UserHome::default(),
            steps: [step].into(),
        };
        Ground::Moved(Some((Machine::Host(target.into()), last)))
    };
    assert!(moved("devbox").is_still(&moved("devbox")));
    assert!(!moved("me@devbox").is_still(&moved("devbox")));
}
