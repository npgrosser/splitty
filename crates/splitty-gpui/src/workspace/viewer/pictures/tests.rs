//! A pane of several pictures in a window, and what it asks its service for.
use super::super::{Shown, ANSWER_TIMEOUT, REREAD};
use super::KEPT;
use crate::workspace::{
    chrome::view_tests::{click, with_view},
    command_tests::{inputs, model, no_floats, press, setup, side_by_side},
    picture::Shows as _,
    Command, WorkerCommand, Workspace,
};
use gpui_kit::{Entity, VisualTestContext};
use splitty_client_core::native_workspace::{ViewerContent, ViewerUpdate};
use std::time::Duration;
use tokio::sync::mpsc;

/// The viewer pane `p1`, to the right of the terminal `p0`.
struct Pane<'a> {
    window: &'a mut VisualTestContext,
    view: Entity<Workspace>,
    sent: mpsc::Receiver<WorkerCommand>,
    /// What it has asked for since the last look.
    reads: Vec<(usize, Option<String>)>,
}

fn screen(revision: u64, count: usize) -> serde_json::Value {
    let files: Vec<_> = (0..count).map(|at| format!("/w/{at}.png")).collect();
    screen_of(revision, &files)
}

fn screen_of(revision: u64, files: &[String]) -> serde_json::Value {
    let (first, more) = files.split_first().unwrap();
    serde_json::json!({"type":"mux.screen_snapshot","screen":{
        "id":"work","revision":revision,"root":side_by_side(),"floating":no_floats(),
        "panes":{
            "p0":{"id":"p0","sessionId":"s0"},
            "p1":{"id":"p1","role":"viewer","viewer":{
                "source":{"kind":"file","path":first,"more":more},
                "originPaneId":"p0","revision":revision
            }}
        },
        "sessions":{"s0":{"id":"s0","status":"running"}}
    }})
}

/// Each picture has a width of its own.
fn png(at: usize) -> Vec<u8> {
    let mut png = std::io::Cursor::new(Vec::new());
    let width = u32::try_from(at).unwrap() * 10 + 10;
    image::RgbaImage::from_pixel(width, 10, image::Rgba([9, 90, 9, 255]))
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    png.into_inner()
}

fn with_pictures(count: usize, run: impl FnOnce(&mut Pane)) {
    with_view(|window, view| {
        let mut model = model(side_by_side(), no_floats(), &["p0", "p1"], "p1");
        let source = model.lifecycle_token();
        model
            .source_mut(source.source_id())
            .unwrap()
            .apply_snapshot(source.connection_id(), &screen(3, count))
            .unwrap();
        let sent = setup(window, &view, model);
        let mut pane = Pane {
            window,
            view,
            sent,
            reads: Vec::new(),
        };
        pane.draw();
        run(&mut pane);
    });
}

impl Pane<'_> {
    fn draw(&mut self) {
        for _ in 0..3 {
            self.window.update(|window, cx| window.draw(cx).clear(cx));
            self.window.run_until_parked();
        }
    }

    fn note(&mut self, sent: &[WorkerCommand]) {
        for command in sent {
            if let Command::ReadViewer {
                picture,
                if_version,
                ..
            } = command.kind()
            {
                self.reads.push((*picture, if_version.clone()));
            }
        }
    }

    /// The pictures that the pane has asked for since the last look, each with the
    /// version that it says it has.
    fn asks(&mut self) -> Vec<(usize, Option<String>)> {
        self.window.update(|_, cx| {
            self.view.update(cx, |view, cx| view.sync_viewers(cx));
        });
        let sent: Vec<_> = std::iter::from_fn(|| self.sent.try_recv().ok()).collect();
        self.note(&sent);
        std::mem::take(&mut self.reads)
    }

    fn changes(&mut self, screen: &serde_json::Value) {
        self.window.update(|_, cx| {
            self.view.update(cx, |view, _| {
                let source = view.selected_model().unwrap().source_token();
                let model = view.model.as_mut().unwrap();
                let mut source_model = model.source_mut(source.source_id()).unwrap();
                source_model
                    .apply_snapshot(source.connection_id(), screen)
                    .unwrap();
            })
        });
    }

    fn passes(&mut self, time: Duration) {
        self.window.update(|_, cx| {
            self.view.update(cx, |view, _| {
                let entry = view.viewers.values_mut().next().unwrap();
                entry.last_read = entry.last_read.and_then(|at| at.checked_sub(time));
            })
        });
    }

    fn answer(&mut self, picture: usize, content: ViewerContent) {
        self.window.update(|_, cx| {
            self.view.update(cx, |view, cx| {
                let source = view.selected_model().unwrap().source_token();
                let pane = "p1".into();
                let update = ViewerUpdate {
                    source,
                    pane,
                    picture,
                    content,
                };
                view.viewer_update(update, cx);
            });
        });
        self.draw();
    }

    fn arrive(&mut self, picture: usize) {
        let content = ViewerContent::Document {
            version: format!("v{picture}"),
            bytes: png(picture).into(),
        };
        self.answer(picture, content);
    }

    fn is_missing(&mut self, picture: usize) {
        let content = ViewerContent::Failed {
            code: "not_found".into(),
            error: String::new(),
        };
        self.answer(picture, content);
    }

    /// The place that the pane names, and the picture that it shows.
    fn shows(&mut self) -> (usize, Option<usize>) {
        let (at, count, shown) = self.window.update(|_, cx| {
            let view = self.view.read(cx);
            let entry = view.viewers.values().next().unwrap();
            let shown = match &entry.shown {
                Some(Shown::Image(image)) => Some(image.bytes().to_vec()),
                _ => None,
            };
            let (at, count) = entry.pictures.place().unwrap();
            (at, count, shown)
        });
        let place = Box::leak(format!("viewer-place-{}-of-{count}", at + 1).into_boxed_str());
        assert!(self.window.debug_bounds(place).is_some());
        let shown = shown.map(|bytes| (0..count).find(|at| png(*at) == bytes).unwrap());
        (at, shown)
    }

    fn press(&mut self, keys: &str) -> Vec<WorkerCommand> {
        let sent = press(self.window, &mut self.sent, keys);
        self.note(&sent);
        self.draw();
        sent
    }

    /// The name under which the picture over the window is saved.
    fn saves_as(&mut self) -> String {
        let source = self
            .window
            .update(|_, cx| self.view.update(cx, |view, cx| view.picture_source(cx)));
        source.unwrap().0
    }

    /// The picture over the window: its width and whether one is on its way.
    fn over_the_window(&mut self) -> Option<(f32, bool)> {
        self.draw();
        self.window.update(|window, cx| {
            let scale = window.scale_factor();
            self.view.update(cx, |view, _| {
                let viewer = view.viewer()?;
                Some((viewer.view.natural.width * scale, viewer.loading))
            })
        })
    }
}

fn new(picture: usize) -> (usize, Option<String>) {
    (picture, None)
}

fn again(picture: usize) -> (usize, Option<String>) {
    (picture, Some(format!("v{picture}")))
}

/// viewer-panes, Leafing Through Pictures (Screenshots of a trial): one after the
/// other, each read before it is wanted, and only the one in view again.
#[test]
fn the_keys_and_the_buttons_lead_through_the_pictures() {
    with_pictures(3, |pane| {
        assert_eq!(pane.asks(), [new(0)]);
        assert_eq!(pane.shows(), (0, None));
        pane.arrive(0);
        assert_eq!(pane.shows(), (0, Some(0)));
        assert_eq!(pane.asks(), [new(1)], "the next one ahead");
        pane.arrive(1);
        assert!(pane.window.debug_bounds("viewer-coming").is_some());
        assert_eq!(pane.asks(), []);

        let sent = pane.press("right");
        assert!(inputs(&sent).is_empty());
        assert_eq!(pane.shows(), (1, Some(1)), "at once");
        // It may have changed meanwhile.
        assert_eq!(pane.asks(), [again(1)]);
        pane.answer(1, ViewerContent::Unchanged);
        assert_eq!(pane.asks(), [new(2)]);
        pane.arrive(2);
        pane.press("right");
        assert_eq!(pane.shows(), (2, Some(2)));
        pane.answer(2, ViewerContent::Unchanged);
        assert_eq!(pane.asks(), [again(2)], "the first one is at hand");
        pane.press("right");
        assert_eq!(pane.shows(), (0, Some(0)), "around");
        pane.press("left");
        assert_eq!(pane.shows(), (2, Some(2)));
        assert_eq!(pane.asks(), [again(0), again(2)]);
        pane.answer(2, ViewerContent::Unchanged);
        click(pane.window, "viewer-previous");
        pane.draw();
        assert_eq!(pane.shows(), (1, Some(1)));
        click(pane.window, "viewer-next");
        pane.draw();
        assert_eq!(pane.shows(), (2, Some(2)));
        assert_eq!(pane.asks(), [again(1), again(2)]);
        pane.answer(2, ViewerContent::Unchanged);
        pane.passes(REREAD);
        assert_eq!(pane.asks(), [again(2)], "only the one in view");
        // Opened again the pane stays at its picture.
        pane.answer(2, ViewerContent::Unchanged);
        pane.changes(&screen(4, 3));
        assert_eq!(pane.asks(), [new(2)]);
        // Other keys and other panes keep theirs.
        pane.press("shift-right");
        assert_eq!(pane.shows().0, 2);
        pane.window.update(|window, cx| {
            pane.view
                .update(cx, |view, cx| view.select("p0", window, cx))
        });
        assert!(!inputs(&pane.press("right")).is_empty());
        assert_eq!(pane.shows().0, 2);
    });
}

/// viewer-panes, Leafing Through Pictures (One of them is gone): whoever is
/// faster than the reads gets the picture that is in view, and one that cannot be
/// read keeps nobody.
#[test]
fn a_late_answer_and_a_missing_file_keep_nobody_from_the_others() {
    with_pictures(4, |pane| {
        assert_eq!(pane.asks(), [new(0)]);
        pane.press("right");
        // The first one arrives all the same.
        pane.arrive(0);
        assert_eq!(pane.shows(), (1, None));
        assert_eq!(pane.asks(), [new(1)], "one at a time");
        pane.is_missing(1);
        assert_eq!(pane.shows(), (1, None));
        assert!(pane.window.debug_bounds("viewer-picture").is_none());
        assert_eq!(pane.asks(), [new(2)]);
        // It is on its way, so it is not asked for twice.
        pane.press("right");
        assert_eq!(pane.asks(), []);
        pane.arrive(2);
        assert_eq!(pane.shows(), (2, Some(2)));
        assert_eq!(pane.asks(), [new(3)]);
        pane.is_missing(3);
        assert_eq!(pane.asks(), [], "not again and again");
        // What was opened again does not wait for the next one.
        pane.press("left");
        pane.is_missing(1);
        assert_eq!(pane.asks(), [new(1), new(0)]);
        pane.press("right");
        pane.answer(2, ViewerContent::Unchanged);
        assert_eq!(pane.asks(), [again(2), new(3)]);
        pane.changes(&screen(4, 4));
        assert_eq!(pane.asks(), [new(2)]);
        // One that takes too long gives way to the one in view.
        pane.press("left");
        pane.press("right");
        pane.answer(2, ViewerContent::Unchanged);
        assert_eq!(pane.asks(), [new(1), again(2), new(3)]);
        pane.passes(ANSWER_TIMEOUT);
        assert_eq!(pane.asks(), [again(2)]);
        pane.answer(2, ViewerContent::Unchanged);
        assert_eq!(pane.asks(), []);
        // The service still reads what was leafed past.
        pane.press("left");
        pane.asks();
        let error = "Too many reads are in flight".into();
        let code = "busy".into();
        pane.answer(1, ViewerContent::Failed { code, error });
        assert_eq!(pane.asks(), []);
        pane.passes(REREAD);
        assert_eq!(pane.asks(), [new(1)]);
        pane.arrive(1);
        assert_eq!(pane.shows(), (1, Some(1)));
    });
}

/// Of many pictures those used last stay at hand, also decoded, and nothing of
/// them outlasts the window.
#[test]
fn few_pictures_stay_in_memory() {
    with_pictures(9, |pane| {
        let mut images = Vec::new();
        for next in 0..9 {
            assert_eq!(pane.asks().last(), Some(&new(next)));
            pane.arrive(next);
            if next > 0 {
                pane.press("right");
                pane.answer(next, ViewerContent::Unchanged);
            }
            assert_eq!(pane.shows(), (next, Some(next)));
            images.push(pane.window.update(|_, cx| {
                let view = pane.view.read(cx);
                match &view.viewers.values().next().unwrap().shown {
                    Some(Shown::Image(image)) => image.clone(),
                    _ => unreachable!(),
                }
            }));
        }
        let cached = |pane: &mut Pane| -> Vec<usize> {
            pane.window.update(|_, cx| {
                let cached = images.iter().enumerate();
                let cached = cached.filter(|(_, image)| image.is_asset_cached(cx));
                cached.map(|(at, _)| at).collect()
            })
        };
        assert_eq!(KEPT, 5);
        assert_eq!(cached(pane), [4, 5, 6, 7, 8]);
        pane.window.update(|_, cx| {
            pane.view.update(cx, |view, cx| view.forget_pictures(cx));
        });
        assert!(cached(pane).is_empty());
    });
}

/// A pane whose record names other files shows nothing of those before, whatever
/// is still on its way.
#[test]
fn other_files_start_anew() {
    with_pictures(3, |pane| {
        pane.asks();
        pane.arrive(0);
        pane.asks();
        pane.arrive(1);
        pane.press("right");
        pane.answer(1, ViewerContent::Unchanged);
        assert_eq!(pane.shows(), (1, Some(1)));
        assert_eq!(pane.asks(), [again(1), new(2)]);
        // The same revision, as from a service that knows one picture only.
        let others = ["/w/x.png", "/w/notes.md"].map(str::to_owned);
        pane.changes(&screen_of(3, &others));
        assert_eq!(pane.asks(), [new(0)]);
        assert_eq!(pane.shows(), (0, None));
        pane.arrive(2);
        pane.arrive(0);
        assert_eq!(pane.asks(), [new(1)]);
        // An operation would refuse this one, but a record can hold it.
        pane.arrive(1);
        assert_eq!(pane.asks(), [], "not again and again");
    });
}

/// viewer-panes, Leafing Through Pictures: the picture over the window leads
/// through the same ones, waits for one that is still being read, and the pane
/// goes with it.
#[test]
fn the_picture_over_the_window_leads_through_them() {
    with_pictures(3, |pane| {
        pane.asks();
        pane.arrive(0);
        click(pane.window, "viewer-picture");
        assert_eq!(pane.over_the_window(), Some((10., false)));
        assert!(pane.window.debug_bounds("picture-1-of-3").is_some());
        assert_eq!(pane.asks(), [new(1)]);
        pane.press("right");
        assert_eq!(pane.over_the_window(), Some((10., true)));
        assert_eq!(pane.saves_as(), "0.png", "that one is still in sight");
        assert!(pane.window.debug_bounds("picture-2-of-3").is_some());
        pane.arrive(1);
        assert_eq!(pane.over_the_window(), Some((20., false)));
        assert_eq!(pane.saves_as(), "1.png");
        click(pane.window, "picture-previous");
        assert_eq!(pane.over_the_window(), Some((10., false)));
        pane.press("left");
        pane.arrive(2);
        assert_eq!(pane.over_the_window(), Some((30., false)));
        pane.press("escape");
        assert_eq!(pane.over_the_window(), None);
        assert_eq!(pane.shows(), (2, Some(2)));

        // The pane says why one is not there, and that one is broken.
        click(pane.window, "viewer-picture");
        assert!(pane.over_the_window().is_some());
        pane.press("left");
        pane.answer(
            1,
            ViewerContent::Document {
                version: "broken".into(),
                bytes: png(1)[..40].to_vec().into(),
            },
        );
        assert_eq!(pane.over_the_window(), None);
        assert!(pane.window.debug_bounds("viewer-broken").is_some());
        pane.press("left");
        pane.answer(0, ViewerContent::Unchanged);
        click(pane.window, "viewer-picture");
        assert!(pane.over_the_window().is_some());
        pane.press("right");
        pane.is_missing(1);
        assert_eq!(pane.over_the_window(), None);
        assert_eq!(pane.shows(), (1, None));
    });
}

/// One picture has no place among others, and the keys do nothing.
#[test]
fn a_single_picture_stays_as_it_is() {
    with_pictures(1, |pane| {
        assert_eq!(pane.asks(), [new(0)]);
        pane.arrive(0);
        pane.press("right");
        assert!(pane.window.debug_bounds("viewer-previous").is_none());
        assert!(pane.window.debug_bounds("viewer-picture").is_some());
        assert_eq!(pane.asks(), []);
        pane.passes(REREAD);
        assert_eq!(pane.asks(), [again(0)]);
    });
}
