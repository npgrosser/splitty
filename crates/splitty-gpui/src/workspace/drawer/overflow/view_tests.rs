use super::{Beyond, End, Notice, Viewport, HINT_ROOM, ROW_HEIGHT};
use crate::workspace::chrome::view_tests::{click, with_view};
use crate::workspace::{Command, WorkerCommand, Workspace};
use gpui_kit::{
    point, px, size, Entity, KeyUpEvent, Keystroke, Modifiers, MouseButton, Pixels, Point,
    ScrollDelta, ScrollEvent, TouchPhase, VisualTestContext,
};
use serde_json::json;
use splitty_client_core::workspace::{ScreenKey, TabStep, WindowWorkspace};
use std::time::Duration;
use tokio::sync::mpsc;
use uuid::Uuid;

/// A window whose Drawer shows local Screens of one pane each.
struct Drawer<'a> {
    window: &'a mut VisualTestContext,
    view: Entity<Workspace>,
    model: WindowWorkspace,
    screens: Vec<ScreenKey>,
    commands: mpsc::Receiver<WorkerCommand>,
}

fn names(count: usize) -> Vec<String> {
    (0..count).map(|index| format!("s{index:02}")).collect()
}

fn with_screens(count: usize, run: impl FnOnce(Drawer<'_>)) {
    with_view(|window, view| {
        window.simulate_resize(size(px(1000.), px(600.)));
        let (sender, commands) = mpsc::channel(256);
        window.update(|_, cx| {
            view.update(cx, |workspace, _| workspace.commands = sender.into());
        });
        let mut drawer = Drawer {
            window,
            view,
            model: WindowWorkspace::new(Uuid::new_v4()),
            screens: Vec::new(),
            commands,
        };
        drawer.open(&names(count));
        drawer.show();
        run(drawer);
    });
}

impl Drawer<'_> {
    /// The model lists these Screens and selects the first.
    fn open(&mut self, names: &[String]) {
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        self.screens = self.model.ui_test_local_screens_fixture(&names).unwrap();
    }

    fn select(&mut self, index: usize) {
        let owner = self.model.lifecycle_token();
        self.model.select(owner, &self.screens[index]).unwrap();
    }

    /// The window takes the model, without time passing.
    fn take_model(&mut self) {
        let model = self.model.clone();
        let view = self.view.clone();
        self.window.update(|window, cx| {
            view.update(cx, |workspace, cx| workspace.reconcile(model, window, cx));
        });
        self.draw();
    }

    fn show(&mut self) {
        self.take_model();
        self.settle();
        while self.commands.try_recv().is_ok() {}
    }

    fn draw(&mut self) {
        self.window.update(|window, cx| window.draw(cx).clear(cx));
        self.window.run_until_parked();
    }

    fn pass(&mut self, millis: u64) {
        self.window
            .executor()
            .advance_clock(Duration::from_millis(millis));
        self.draw();
    }

    /// The list comes to rest where it is sent.
    fn settle(&mut self) {
        for _ in 0..4 {
            self.pass(60);
        }
    }

    fn view(&mut self) -> Viewport {
        let view = self.view.clone();
        self.window
            .update(|window, cx| view.read(cx).drawer_viewport(window))
    }

    fn beyond(&mut self) -> [Beyond; 2] {
        let view = self.view.clone();
        self.window
            .update(|_, cx| view.read(cx).drawer_list.beyond.get())
    }

    /// Where a Screen's card stands in the window.
    fn card(&mut self, index: usize) -> (f32, f32) {
        let key = self.screens[index].clone();
        let view = self.view.clone();
        let offset = self.view().offset;
        self.window.update(|_, cx| {
            let slot = view.read(cx).drawer_row_slots.borrow()[&key];
            (slot.top + offset, slot.top + offset + slot.height)
        })
    }

    /// Whether a Screen's card is in sight, clear of the hints at the ends.
    fn is_clear(&mut self, index: usize) -> bool {
        let view = self.view();
        let room = |end| {
            if view.rest(end) > 0. {
                HINT_ROOM * view.unit - 0.5
            } else {
                0.
            }
        };
        let (top, bottom) = self.card(index);
        top >= view.top + room(End::Above) && bottom <= view.bottom - room(End::Below)
    }

    fn middle(&mut self) -> Point<Pixels> {
        let view = self.view.clone();
        self.window
            .update(|_, cx| view.read(cx).drawer_scroll.bounds().center())
    }

    /// Somewhere on a card's title, beside the hints, which take the middle.
    fn title(&mut self, index: usize) -> Point<Pixels> {
        let (top, _) = self.card(index);
        point(px(40.), px(top + self.view().unit * ROW_HEIGHT / 2.))
    }

    fn hover(&mut self, position: Point<Pixels>) {
        self.window
            .simulate_mouse_move(position, None, Modifiers::default());
        self.draw();
    }

    /// A click on a card that is not selected asks for its Screen.
    fn click(&mut self, position: Point<Pixels>, index: usize) {
        self.hover(position);
        while self.commands.try_recv().is_ok() {}
        self.window.simulate_click(position, Modifiers::default());
        assert_eq!(self.asked().as_ref(), Some(&self.screens[index]));
    }

    /// The Screen the window has asked for.
    fn asked(&mut self) -> Option<ScreenKey> {
        std::iter::from_fn(|| self.commands.try_recv().ok()).find_map(|command| {
            match command.kind() {
                Command::SwitchScreen(screen) => Some(screen.clone()),
                _ => None,
            }
        })
    }

    /// A wheel, whose notches are lines.
    fn turn(&mut self, position: Point<Pixels>, x: f32, y: f32, shift: bool) {
        self.scroll(position, ScrollDelta::Lines(point(x, y)), shift);
    }

    /// A touchpad.
    fn swipe(&mut self, position: Point<Pixels>, x: f32, y: f32, shift: bool) {
        self.scroll(position, ScrollDelta::Pixels(point(px(x), px(y))), shift);
    }

    fn scroll(&mut self, position: Point<Pixels>, delta: ScrollDelta, shift: bool) {
        self.window.simulate_event(ScrollEvent {
            position,
            delta,
            modifiers: Modifiers {
                shift,
                ..Default::default()
            },
            touch_phase: TouchPhase::Moved,
            ..Default::default()
        });
        self.draw();
    }

    /// The steps the wheel has asked for, in Screens.
    fn steps(&mut self) -> Vec<i32> {
        let mut steps = Vec::new();
        while let Ok(command) = self.commands.try_recv() {
            match command.kind() {
                Command::CycleScreen {
                    step: TabStep::Next,
                } => steps.push(1),
                Command::CycleScreen {
                    step: TabStep::Previous,
                } => steps.push(-1),
                _ => {}
            }
        }
        steps
    }
}

#[test]
fn the_wheel_scrolls_a_long_list_from_anywhere_and_shift_selects() {
    with_screens(20, |mut drawer| {
        let list = drawer.middle();
        let view = drawer.view();
        assert!(view.overflows());
        // The Drawer's title and its navigation, above and below the list.
        let header = point(list.x, px(view.top - 10.));
        let footer = point(list.x, px(view.bottom + 30.));
        let notch = 3. * ROW_HEIGHT * view.unit;
        for (turns, position) in [list, header, footer].into_iter().enumerate() {
            drawer.turn(position, 0., -3., false);
            let expected = -notch * (turns + 1) as f32;
            assert!((drawer.view().offset - expected).abs() < 0.1);
        }
        // A wheel that is set to turn whole pages.
        let before = drawer.view().offset;
        drawer.turn(list, 0., -1e9, false);
        let page = before - drawer.view().offset;
        assert!((page - (view.bottom - view.top)).abs() < 0.1);
        for _ in 0..4 {
            drawer.turn(list, 0., -1e9, false);
        }
        assert_eq!(drawer.view().offset, -view.limit, "it stops at the end");
        drawer.pass(200);
        drawer.turn(list, 0., -3., false);
        assert!(drawer.steps().is_empty(), "scrolling selects nothing");

        // Platforms report Shift and the wheel as sideways motion.
        drawer.pass(200);
        drawer.turn(footer, 3., 0., true);
        assert_eq!(drawer.steps(), [-1]);
        drawer.pass(200);
        drawer.turn(list, 0., -3., true);
        assert_eq!(drawer.steps(), [1]);
        assert_eq!(drawer.view().offset, -view.limit, "Shift does not scroll");
    });
}

#[test]
fn a_list_in_sight_leaves_the_wheel_to_the_screens() {
    with_screens(3, |mut drawer| {
        let list = drawer.middle();
        assert!(!drawer.view().overflows());
        assert_eq!(drawer.beyond(), [Beyond::default(); 2]);
        assert!(drawer.window.debug_bounds("drawer-more-below").is_none());
        drawer.turn(list, 0., -3., false);
        assert_eq!(drawer.steps(), [1]);
        drawer.pass(200);
        drawer.turn(list, -3., 0., true);
        assert_eq!(drawer.steps(), [1]);
        assert_eq!(drawer.view().offset, 0.);
    });
}

#[test]
fn sideways_input_neither_scrolls_nor_takes_the_swipe() {
    with_screens(20, |mut drawer| {
        let list = drawer.middle();
        drawer.swipe(list, 60., -20., false);
        drawer.swipe(list, 60., 0., false);
        assert_eq!(drawer.view().offset, 0.);
        drawer.swipe(list, -20., 0., true);
        assert_eq!(drawer.steps(), [1]);
        drawer.pass(200);
        drawer.swipe(list, 5., -20., false);
        assert_eq!(drawer.view().offset, -20.);
    });
}

#[test]
fn a_swipe_scrolls_or_selects_but_not_both() {
    with_screens(20, |mut drawer| {
        let list = drawer.middle();
        drawer.turn(list, 0., -3., false);
        let scrolled = drawer.view().offset;
        assert!(scrolled < 0.);
        // The swipe goes on with Shift, and over a list that is short now.
        drawer.turn(list, 0., -3., true);
        drawer.open(&names(3));
        drawer.take_model();
        assert!(!drawer.view().overflows());
        drawer.turn(list, 0., -3., false);
        assert!(drawer.steps().is_empty());
        drawer.pass(200);
        drawer.turn(list, 0., -3., false);
        assert_eq!(drawer.steps(), [1]);

        drawer.open(&names(20));
        drawer.show();
        let offset = drawer.view().offset;
        drawer.turn(list, 0., -3., true);
        assert_eq!(drawer.steps(), [1]);
        // Shift is let go before the swipe has run out.
        drawer.turn(list, 0., -3., false);
        assert_eq!(drawer.view().offset, offset);
        drawer.pass(200);
        drawer.turn(list, 0., -3., false);
        assert!(drawer.view().offset < offset);
        assert!(drawer.steps().is_empty());
    });
}

#[test]
fn hints_count_what_lies_beyond_and_lead_there() {
    with_screens(20, |mut drawer| {
        let [above, below] = drawer.beyond();
        assert_eq!(above, Beyond::default());
        assert!(below.screens > 0 && below.notice.is_none());
        let hint = drawer.window.debug_bounds("drawer-more-below").unwrap();
        let middle = f32::from(hint.center().y);
        let first = 20 - below.screens;
        let title = |drawer: &mut Drawer<'_>, index: usize| {
            let selector = format!("drawer-select-{}", drawer.screens[index]);
            let bounds = drawer
                .window
                .debug_bounds(Box::leak(selector.into_boxed_str()));
            f32::from(bounds.unwrap().center().y)
        };
        assert!(title(&mut drawer, first - 1) <= middle);
        assert!(title(&mut drawer, first) > middle);

        click(drawer.window, "drawer-more-below");
        drawer.settle();
        assert!(drawer.steps().is_empty(), "a hint selects nothing");
        let [above, _] = drawer.beyond();
        assert!(above.screens > 0 && above.screens <= first);
        assert!(drawer.is_clear(first), "what was beyond comes next");

        // A program waits on a Screen above and on one below.
        let source = drawer.model.lifecycle_token().source_id();
        for index in [0, 19] {
            let screen = format!("s{index:02}");
            drawer
                .model
                .ui_test_program_status(
                    source,
                    &json!({"type":"program_status.changed","id":format!("status-{screen}"),
                        "timestamp":1,"sessionId":format!("s-{screen}"),
                        "paneId":format!("p-{screen}"),"screenId":screen,
                        "status":{"state":"blocked","kind":"question","updatedAt":1}}),
                )
                .unwrap();
        }
        drawer.show();
        assert_eq!(
            drawer.beyond().map(|beyond| beyond.notice),
            [Some(Notice::Blocked); 2]
        );
        for _ in 0..8 {
            if drawer.window.debug_bounds("drawer-more-below").is_none() {
                break;
            }
            click(drawer.window, "drawer-more-below");
            drawer.settle();
        }
        let view = drawer.view();
        assert_eq!(view.offset, -view.limit);
        assert_eq!(drawer.beyond()[1], Beyond::default());
        for _ in 0..8 {
            if drawer.window.debug_bounds("drawer-more-above").is_none() {
                break;
            }
            click(drawer.window, "drawer-more-above");
            drawer.settle();
        }
        assert_eq!(drawer.view().offset, 0.);
        assert!(drawer.steps().is_empty());
    });
}

#[test]
fn a_selected_screen_comes_into_sight() {
    with_screens(20, |mut drawer| {
        for index in [19, 10, 11, 0] {
            drawer.select(index);
            drawer.show();
            assert!(drawer.is_clear(index), "Screen {index}");
        }
        // A new one too, which has no place in the list before.
        drawer.open(&names(21));
        drawer.select(20);
        drawer.show();
        assert!(drawer.is_clear(20));

        // And the row that has the keyboard.
        drawer.select(0);
        drawer.show();
        let view = drawer.view.clone();
        for index in 0..15 {
            let row = drawer.screens[index].clone();
            drawer.window.update(|window, cx| {
                view.update(cx, |workspace, cx| {
                    assert!(workspace.drawer_row_key(&row, "down", window, cx));
                });
            });
        }
        drawer.settle();
        assert!(drawer.is_clear(15));

        // Also while the list is on its way elsewhere.
        for index in [1, 0] {
            drawer.select(index);
            drawer.show();
        }
        assert_eq!(drawer.view().offset, 0.);
        click(drawer.window, "drawer-more-below");
        let row = drawer.screens[1].clone();
        drawer.window.update(|window, cx| {
            view.update(cx, |workspace, cx| {
                assert!(workspace.drawer_row_key(&row, "down", window, cx));
            });
        });
        drawer.settle();
        assert!(drawer.is_clear(2));

        // And the Screen that gets a new name.
        let list = drawer.middle();
        drawer.turn(list, 0., -1e9, false);
        assert!(!drawer.is_clear(0));
        drawer.window.update(|window, cx| {
            view.update(cx, |workspace, cx| {
                workspace.rename_shown_screen(window, cx);
                assert!(workspace.rename.is_some());
            });
        });
        drawer.settle();
        assert!(drawer.is_clear(0));
        drawer.pass(200);
        drawer.turn(list, 0., -3., false);
        drawer.settle();
        assert!(
            drawer.view().offset < 0.,
            "its editor does not hold the list"
        );
    });
}

#[test]
fn a_selected_screen_comes_into_sight_though_others_change_at_once() {
    with_screens(20, |mut drawer| {
        // The last title in sight, its card cut off by the end of the list.
        let index = 20 - drawer.beyond()[1].screens - 1;
        assert!(!drawer.is_clear(index));
        drawer.select(index);
        let selected = drawer.model.clone();
        drawer.open(&names(21));
        drawer.select(index);
        let changed = drawer.model.clone();
        let view = drawer.view.clone();
        drawer.window.update(|window, cx| {
            view.update(cx, |workspace, cx| {
                workspace.reconcile(selected, window, cx);
                workspace.reconcile(changed, window, cx);
            });
        });
        drawer.settle();
        assert!(drawer.is_clear(index));
    });
}

#[test]
fn others_that_come_and_go_leave_the_list_where_it_is() {
    with_screens(20, |mut drawer| {
        let list = drawer.middle();
        drawer.turn(list, 0., -15., false);
        let browsed = drawer.view().offset;
        assert!(drawer.beyond()[0].screens > 0);
        for count in [21, 19] {
            drawer.open(&names(count));
            drawer.show();
            assert_eq!(drawer.view().offset, browsed);
        }

        // The selected Screen stays in sight where it was.
        drawer.open(&names(20));
        drawer.select(3);
        drawer.show();
        assert!(drawer.is_clear(3));
        let more: Vec<String> = (0..10)
            .map(|index| format!("n{index}"))
            .chain(names(20))
            .collect();
        drawer.open(&more);
        drawer.select(13);
        drawer.show();
        assert!(drawer.is_clear(13));
    });
}

#[test]
fn a_card_that_is_clicked_stays_under_the_pointer() {
    with_screens(20, |mut drawer| {
        // The last title in sight, its card cut off by the end of the list.
        let index = 20 - drawer.beyond()[1].screens - 1;
        assert!(!drawer.is_clear(index));
        let title = drawer.title(index);
        drawer.click(title, index);
        drawer.select(index);
        drawer.show();
        assert_eq!(drawer.view().offset, 0.);

        // A pane whose card has its title above the list.
        let list = drawer.middle();
        let view = drawer.view();
        let (top, _) = drawer.card(3);
        let way = top - view.top + view.unit * ROW_HEIGHT;
        drawer.turn(list, 0., -way / (view.unit * ROW_HEIGHT), false);
        let offset = drawer.view().offset;
        drawer.click(point(px(40.), px(view.top + 10.)), 3);
        drawer.select(3);
        drawer.show();
        assert_eq!(drawer.view().offset, offset);

        // On the way to another Screen, the list stops for it.
        drawer.select(19);
        drawer.take_model();
        for _ in 0..3 {
            drawer.pass(10);
        }
        let passing = drawer.view().offset;
        assert!(passing < offset && passing > -view.limit);
        let title = drawer.title(8);
        drawer.click(title, 8);
        drawer.select(8);
        drawer.show();
        assert!((drawer.view().offset - passing).abs() < view.unit * ROW_HEIGHT);

        // A Screen that is selected otherwise comes into sight, also from
        // under the pointer.
        drawer.select(0);
        drawer.show();
        let title = drawer.title(index);
        drawer.hover(title);
        drawer.select(index);
        drawer.show();
        assert!(drawer.is_clear(index));
    });
}

#[test]
fn a_row_activated_by_key_comes_into_sight() {
    with_screens(20, |mut drawer| {
        let view = drawer.view.clone();
        drawer.window.update(|window, cx| {
            view.update(cx, |workspace, cx| workspace.focus_drawer(window, cx));
        });
        drawer.window.simulate_keystrokes("down");
        drawer.settle();
        // The list was scrolled since, until the hint covers the row.
        let list = drawer.middle();
        drawer.turn(list, 0., -3., false);
        drawer.settle();
        assert!(!drawer.is_clear(1));
        while drawer.commands.try_recv().is_ok() {}
        // A focused button activates when Enter is released.
        drawer.window.simulate_keystrokes("enter");
        drawer.window.simulate_event(KeyUpEvent {
            keystroke: Keystroke::parse("enter").unwrap(),
        });
        assert_eq!(drawer.asked().as_ref(), Some(&drawer.screens[1]));
        drawer.select(1);
        drawer.show();
        assert!(drawer.is_clear(1));
    });
}

#[test]
fn a_hint_is_part_of_an_unpinned_drawer() {
    with_screens(20, |mut drawer| {
        let view = drawer.view.clone();
        drawer.window.update(|_, cx| {
            view.update(cx, |workspace, cx| {
                workspace.drawer_visible = false;
                workspace.drawer_overlay_open = true;
                cx.notify();
            });
        });
        drawer.settle();
        let is_open = |drawer: &mut Drawer<'_>| {
            drawer
                .window
                .update(|_, cx| view.read(cx).drawer_overlay_open)
        };
        let hint = drawer.window.debug_bounds("drawer-more-below").unwrap();
        for position in [drawer.middle(), hint.center()] {
            drawer.hover(position);
            drawer.settle();
            assert!(is_open(&mut drawer));
        }
        drawer.turn(hint.center(), 0., -3., false);
        assert!(drawer.view().offset < 0.);
        drawer.hover(point(px(900.), px(300.)));
        assert!(!is_open(&mut drawer));
    });
}

#[test]
fn a_dragged_screen_stays_at_the_pointer_while_the_list_scrolls() {
    with_screens(3, |mut drawer| {
        // Cards of one height, without panes.
        let ids: Vec<String> = (0..30).map(|index| format!("m{index:02}")).collect();
        let screens: Vec<(&str, &str)> = ids.iter().map(|id| (id.as_str(), "A")).collect();
        drawer.screens = drawer
            .model
            .ui_test_screen_order_fixture(&screens, None)
            .unwrap();
        drawer.select(0);
        drawer.show();
        let view = drawer.view();
        let pitch = drawer.card(2).0 - drawer.card(1).0;
        let start = drawer.title(1);
        let left = MouseButton::Left;
        drawer
            .window
            .simulate_mouse_down(start, left, Modifiers::default());
        // Past one neighbor with the pointer, then past two with the wheel.
        let finish = point(start.x, start.y + px(1.1 * pitch));
        for position in [point(start.x + px(9.), start.y), finish] {
            drawer
                .window
                .simulate_mouse_move(position, left, Modifiers::default());
            drawer.draw();
        }
        drawer.turn(finish, 0., -2. * pitch / (view.unit * ROW_HEIGHT), false);
        drawer
            .window
            .simulate_mouse_up(finish, left, Modifiers::default());
        let moved = std::iter::from_fn(|| drawer.commands.try_recv().ok())
            .find_map(|command| match command.kind() {
                Command::MoveScreen { screen, before } => Some((screen.clone(), before.clone())),
                _ => None,
            })
            .unwrap();
        let expected = (drawer.screens[1].clone(), Some(drawer.screens[5].clone()));
        assert_eq!(moved, expected);
    });
}
