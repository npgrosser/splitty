//! Usage limits of the subscription, next to the composer. The chat tells its
//! host when the user sees them. The host alone decides whether it asks.
use super::activity::{shade, share_bar};
use super::*;
use worker::{LimitWindow, Limits, LimitsProblem};

#[derive(Default)]
pub(in crate::workspace::agent) struct Watch {
    /// The setting is on.
    on: bool,
    /// The user sees this chat.
    sight: bool,
    /// The host has still to be told.
    due: bool,
    /// The agent worked or waited for the user at the last look.
    busy: bool,
    provider: Option<String>,
    /// The details are on display.
    open: bool,
    /// The last numbers of a host that was lost. They stay until there are
    /// new ones.
    last: Option<Limits>,
}

impl Watch {
    /// The host with these limits is lost. The next one has to be told as well.
    pub(in crate::workspace::agent) fn keep(&mut self, limits: Option<&Limits>) {
        if let Some(limits) = limits.filter(|limits| !limits.windows.is_empty()) {
            self.last = Some(limits.clone());
        }
        self.due = self.sight;
    }

    fn see(&mut self, sight: bool) {
        self.due = sight && (self.due || !self.sight);
        self.sight = sight;
    }

    /// The end of a turn and another provider are occasions too.
    fn follow(&mut self, busy: bool, provider: Option<&str>) {
        let ended = std::mem::replace(&mut self.busy, busy) && !busy;
        let other = provider.is_some() && self.provider.as_deref() != provider;
        if other {
            self.provider = provider.map(str::to_owned);
            self.last = None;
        }
        self.due |= self.sight && (ended || other);
    }
}

impl Workspace {
    /// Apply the display preferences and request limits only for visible chats.
    pub(in crate::workspace) fn sync_chat_settings(&self, cx: &mut Context<Self>) {
        let on = self.tab_prefs.agent_limits;
        for (pane, view) in &self.panes {
            let Some(panel) = &view.agent else { continue };
            let sight = on && view.show_agent && self.view_watch.seen(pane);
            panel.update(cx, |panel, cx| {
                if panel.show_subagent_results != self.tab_prefs.show_subagent_results {
                    panel.show_subagent_results = self.tab_prefs.show_subagent_results;
                    cx.notify();
                }
                if std::mem::replace(&mut panel.limits.on, on) != on {
                    cx.notify();
                }
                panel.limits.see(sight);
                panel.follow_limits();
            });
        }
    }
}

/// What there is to show at `now`. A host that has just been reached again has
/// no numbers yet, so the `last` ones stay. While it is away nobody else drops
/// a window that has reset.
fn latest(limits: &Limits, last: Option<&Limits>, now: i64) -> Limits {
    let none = limits.windows.is_empty() && limits.problem != Some(LimitsProblem::NoLimits);
    let same = |last: &&Limits| limits.plan.is_none() || limits.plan == last.plan;
    let mut latest = match last.filter(|_| none).filter(same) {
        Some(last) => Limits {
            asking: limits.asking,
            problem: limits.problem,
            ..last.clone()
        },
        None => limits.clone(),
    };
    let current = |window: &LimitWindow| window.resets.is_none_or(|at| at > now);
    latest.windows.retain(current);
    latest
}

fn share(window: &LimitWindow) -> f32 {
    f32::from(window.used) / 100.
}

/// What stands next to the composer. The limit of a single model can be of no
/// concern to this chat, so it appears only when it warns.
fn shown(limits: &Limits, compact: bool) -> Vec<&LimitWindow> {
    let windows = limits.windows.iter();
    let windows = windows.filter(|w| w.scope.is_none() || shade(share(w), [false, true, true]));
    if compact {
        return windows
            .max_by_key(|w| (w.used, w.minutes))
            .into_iter()
            .collect();
    }
    windows.collect()
}

fn name(window: &LimitWindow) -> String {
    let length = match window.minutes {
        Some(10_080) => "week".into(),
        Some(1_440) => "day".into(),
        Some(minutes) if minutes % 1_440 == 0 => format!("{} days", minutes / 1_440),
        Some(minutes) if minutes % 60 == 0 => format!("{}h", minutes / 60),
        Some(minutes) => format!("{minutes} min"),
        None => "limit".into(),
    };
    match &window.scope {
        Some(scope) => format!("{scope} {length}"),
        // At the beginning a word has a capital letter.
        None => length[..1].to_uppercase() + &length[1..],
    }
}

fn note(limits: &Limits) -> Option<&'static str> {
    Some(match limits.problem {
        _ if limits.asking => "Asking for new numbers…",
        Some(LimitsProblem::NoLimits) => "This account has no usage limits",
        Some(LimitsProblem::Failed) => "The limits could not be read",
        None if limits.windows.is_empty() => "No numbers yet",
        None => return None,
    })
}

/// In local time, with the day unless it is today.
fn moment(at: i64, today: Date) -> Option<String> {
    let at = worker::local_time(OffsetDateTime::from_unix_timestamp(at).ok()?);
    if at.date() == today {
        return Some(clock(at));
    }
    let day = format_description!("[weekday repr:short] [day padding:none] [month repr:short]");
    Some(format!("{}, {}", at.format(day).ok()?, clock(at)))
}

impl Panel {
    /// Called with every news of the agent and when the chat comes into sight.
    pub(in crate::workspace::agent) fn follow_limits(&mut self) {
        let busy = self.active() || self.blocked();
        let provider = self.frame.selected().map(|s| s.backend.as_str());
        self.limits.follow(busy, provider);
        let numbers = self.frame.limits.as_ref();
        if self.is_live() && numbers.is_some_and(|limits| !limits.windows.is_empty()) {
            self.limits.last = None;
        }
        // A host that announces no limits would end the stream.
        let awake = self.resume.is_none() && self.restoring.is_none();
        if self.limits.due && awake && self.frame.limits.is_some() {
            self.limits.due = self.requests.try_send(Request::Limits(false)).is_err();
        }
    }

    /// Frames from before a pause can hold windows that have reset meanwhile.
    fn limits(&self) -> Option<Limits> {
        // While the host is away they are as old as everything on display.
        let old = self.restoring.is_some() && self.is_live();
        let limits = self.frame.limits.as_ref();
        let limits = limits.filter(|_| self.limits.on && !old)?;
        let now = OffsetDateTime::now_utc().unix_timestamp();
        Some(latest(limits, self.limits.last.as_ref(), now))
    }

    /// The shares next to the context size. A click opens the details.
    pub(super) fn limits_toggle(&self, cx: &mut Context<Self>) -> Option<Button> {
        let limits = self.limits()?;
        let shown = shown(&limits, self.compact);
        if shown.is_empty() {
            return None;
        }
        let mut label = String::from("Usage limits");
        let mut line = row().gap_1();
        for (index, window) in shown.into_iter().enumerate() {
            let theme = cx.theme();
            let usual = theme.muted_foreground;
            let color = shade(share(window), [usual, theme.warning, theme.danger]);
            let text = format!("{} {}%", name(window), window.used);
            label = format!("{label}, {text}");
            let share = caption(cx).flex_none().text_color(color);
            line = line
                .when(index > 0, |line| line.child(caption(cx).child("·")))
                .child(share.debug_selector(|| text.clone()).child(text));
        }
        let toggle = Button::new("limits")
            .ghost()
            .xsmall()
            .debug_selector(|| "agent-limits".into())
            .accessibility_label(label)
            .tooltip("How much of the usage limits is used")
            .child(line)
            .on_click(cx.listener(|this, _, _, cx| {
                this.limits.open = !this.limits.open;
                cx.notify();
            }));
        Some(toggle)
    }

    /// Every window with its reset. Without a share to click on they are a part
    /// of the activity.
    pub(super) fn limits_details(&self, activity: bool, cx: &mut Context<Self>) -> Option<Div> {
        let limits = self.limits()?;
        let hidden = shown(&limits, self.compact).is_empty();
        if hidden != activity || !(activity || self.limits.open) {
            return None;
        }
        let today = worker::local_time(OffsetDateTime::now_utc()).date();
        let plan = limits.plan.as_ref().map(|plan| format!("Plan {plan}"));
        let at = limits.at.and_then(|at| moment(at, today));
        let facts = plan.into_iter().chain(at.map(|at| format!("As of {at}")));
        let refresh = Button::new("refresh-limits")
            .ghost()
            .xsmall()
            .debug_selector(|| "agent-limits-refresh".into())
            .label("Refresh")
            .disabled(limits.asking || !self.is_live())
            .on_click(cx.listener(|this, _, _, _| {
                let _ = this.requests.try_send(Request::Limits(true));
            }));
        let head = row()
            .gap_2()
            .child(
                caption(cx)
                    .flex_none()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(cx.theme().foreground)
                    .child("Usage limits"),
            )
            .child(
                caption(cx)
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(facts.collect::<Vec<_>>().join("  ·  ")),
            )
            .child(refresh);
        let lines = limits.windows.iter().map(|window| {
            let resets = window.resets.and_then(|at| moment(at, today));
            row()
                .gap_2()
                .child(
                    caption(cx)
                        .w(chrome_rems(130.))
                        .truncate()
                        .text_color(cx.theme().foreground)
                        .child(name(window)),
                )
                .child(share_bar(share(window), cx))
                .child(
                    caption(cx)
                        .flex_none()
                        .w(chrome_rems(34.))
                        .child(format!("{}%", window.used)),
                )
                .children(resets.map(|at| {
                    caption(cx)
                        .min_w_0()
                        .truncate()
                        .child(format!("Resets {at}"))
                }))
        });
        Some(
            column()
                .debug_selector(|| "agent-limits-details".into())
                .gap_1()
                .px_3()
                .py_2()
                .rounded_md()
                .bg(cx.theme().muted.opacity(0.4))
                .child(head)
                .children(lines)
                .children(note(&limits).map(|note| caption(cx).child(note))),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{clock, latest, moment, name, shade, share, shown, worker};
    use super::{LimitWindow, Limits, LimitsProblem, OffsetDateTime, Watch};

    fn window(scope: Option<&str>, minutes: u32, used: u8) -> LimitWindow {
        LimitWindow {
            scope: scope.map(str::to_owned),
            minutes: Some(minutes),
            used,
            resets: None,
        }
    }

    #[test]
    fn the_limit_of_one_model_joins_the_composer_when_it_warns() {
        let texts = |windows: &[LimitWindow], compact| {
            let limits = Limits {
                windows: windows.to_vec(),
                ..Default::default()
            };
            let shown = shown(&limits, compact).into_iter();
            shown
                .map(|w| format!("{} {}%", name(w), w.used))
                .collect::<Vec<_>>()
        };
        let mut windows = [
            window(None, 300, 12),
            window(None, 10_080, 6),
            window(Some("Demo"), 10_080, 74),
        ];
        assert_eq!(texts(&windows, false), ["5h 12%", "Week 6%"]);
        assert_eq!(texts(&windows, true), ["5h 12%"]);
        windows[2].used = 75;
        assert_eq!(
            texts(&windows, false),
            ["5h 12%", "Week 6%", "Demo week 75%"]
        );
        assert_eq!(texts(&windows, true), ["Demo week 75%"]);
        // The longer one of two equal shares lasts.
        windows[1].used = 12;
        assert_eq!(texts(&windows[..2], true), ["Week 12%"]);
        assert!(texts(&windows[..0], true).is_empty());
        let color = |used| {
            shade(
                share(&window(None, 300, used)),
                ["-", "warning", "critical"],
            )
        };
        assert_eq!(
            [0, 74, 75, 89, 90, 100].map(color),
            ["-", "-", "warning", "warning", "critical", "critical"]
        );
    }

    #[test]
    fn the_last_numbers_stay_until_the_next_host_has_some() {
        let used = |limits: Limits| limits.windows.iter().map(|w| w.used).collect::<Vec<_>>();
        let limits = |windows: &[LimitWindow]| Limits {
            plan: Some("max".into()),
            windows: windows.to_vec(),
            at: Some(1),
            ..Default::default()
        };
        let mut short = window(None, 300, 12);
        short.resets = Some(100);
        let last = limits(&[short, window(None, 10_080, 6)]);
        let asks = Limits {
            asking: true,
            ..Default::default()
        };
        let shown = latest(&asks, Some(&last), 99);
        assert_eq!((shown.asking, shown.at), (true, Some(1)));
        assert_eq!(used(shown), [12, 6]);
        assert_eq!(used(latest(&asks, Some(&last), 100)), [6], "it has reset");
        assert_eq!(used(latest(&last, None, 100)), [6]);
        let failed = Limits {
            problem: Some(LimitsProblem::Failed),
            ..Default::default()
        };
        assert_eq!(used(latest(&failed, Some(&last), 0)), [12, 6]);
        // New ones, no limits any more, and another plan.
        let none = Limits {
            problem: Some(LimitsProblem::NoLimits),
            ..Default::default()
        };
        let other = Limits {
            plan: Some("pro".into()),
            ..Default::default()
        };
        let new = limits(&[window(None, 300, 1)]);
        assert_eq!(used(latest(&new, Some(&last), 0)), [1]);
        assert!(used(latest(&none, Some(&last), 0)).is_empty());
        assert!(used(latest(&other, Some(&last), 0)).is_empty());

        let mut chat = Watch::default();
        chat.follow(false, Some("claude"));
        chat.keep(Some(&last));
        chat.keep(Some(&asks));
        // Its session is unknown for a moment.
        chat.follow(false, None);
        assert!(chat.last.is_some());
        chat.follow(false, Some("codex"));
        assert!(chat.last.is_none(), "it has limits of its own");
    }

    #[test]
    fn a_window_is_named_by_its_length() {
        let names = [30, 60, 1_440, 4_320].map(|minutes| name(&window(None, minutes, 0)));
        assert_eq!(names, ["30 min", "1h", "Day", "3 days"]);
        let mut unknown = window(Some("Demo"), 0, 0);
        unknown.minutes = None;
        assert_eq!(name(&unknown), "Demo limit");
        unknown.scope = None;
        assert_eq!(name(&unknown), "Limit");
    }

    #[test]
    fn a_time_names_the_day_unless_it_is_today() {
        let at = 1_766_600_000;
        let local = worker::local_time(OffsetDateTime::from_unix_timestamp(at).unwrap());
        assert_eq!(moment(at, local.date()), Some(clock(local)));
        let other = moment(at, local.date().next_day().unwrap()).unwrap();
        assert!(
            other.ends_with(&format!(" Dec, {}", clock(local))),
            "{other}"
        );
        assert_eq!(moment(i64::MAX, local.date()), None);
    }

    #[test]
    fn each_occasion_in_sight_reaches_the_host_once() {
        let told = |chat: &mut Watch| std::mem::take(&mut chat.due);
        let mut chat = Watch::default();
        chat.follow(false, Some("claude"));
        assert!(!told(&mut chat), "nobody sees it");
        chat.see(true);
        assert!(told(&mut chat));
        chat.see(true);
        // It works, then asks something, then its session is unknown for a moment.
        for provider in [Some("claude"), Some("claude"), None] {
            chat.follow(true, provider);
        }
        assert!(!told(&mut chat));
        chat.follow(false, Some("claude"));
        assert!(told(&mut chat));
        chat.follow(false, Some("codex"));
        assert!(told(&mut chat));
        // Out of sight before the host could be told, and a turn that ends there.
        chat.follow(true, Some("codex"));
        chat.follow(false, Some("codex"));
        chat.see(false);
        chat.follow(true, Some("codex"));
        chat.follow(false, Some("codex"));
        assert!(!told(&mut chat));
        chat.see(true);
        assert!(told(&mut chat));
    }
}

#[cfg(all(test, feature = "ui-test-support"))]
mod view_tests {
    use super::{mpsc, Arc, Entity, Frame, Panel, Request, Status, Workspace};
    use super::{LimitWindow, Limits, LimitsProblem};
    use crate::workspace::chrome::view_tests::{click, with_view};
    use crate::workspace::command_tests::{attached_model, open_chat, pass, setup, update, Cli};
    use gpui_kit::{VisualTestContext, WindowVisibility};
    use splitty_client_core::appearance::test_support::{settings_snapshot, Availability};

    /// Open a chat in an active window, before the settings have arrived.
    fn with_chat(
        run: impl FnOnce(
            &mut VisualTestContext,
            Entity<Workspace>,
            Entity<Panel>,
            mpsc::Receiver<Request>,
        ),
    ) {
        with_view(|window, view| {
            let mut receiver = setup(window, &view, attached_model());
            let mut cli = Cli::default();
            let (panel, _, requests) = open_chat(window, &view, &mut receiver, &mut cli);
            active(window, true);
            run(window, view, panel, requests);
        });
    }

    fn active(window: &mut VisualTestContext, active: bool) {
        window.simulate_visibility_change(WindowVisibility::Visible);
        if active {
            window.update(|window, _| window.activate_window());
        } else {
            window.deactivate_window();
        }
        pass(window, 0);
    }

    fn allow(window: &mut VisualTestContext, view: &Entity<Workspace>, on: bool) {
        update(window, view, |workspace, _, cx| {
            workspace.tab_prefs.agent_limits = on;
            workspace.sync_chat_settings(cx);
        });
        pass(window, 0);
    }

    /// The next frame of the host, if the panel takes it.
    fn host(
        window: &mut VisualTestContext,
        panel: &Entity<Panel>,
        change: impl FnOnce(&mut Frame),
    ) {
        window.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                let mut next = (*panel.frame).clone();
                change(&mut next);
                if panel.accepts(&next) {
                    panel.receive(Arc::new(next), window, cx);
                }
            })
        });
        pass(window, 0);
    }

    fn status(window: &mut VisualTestContext, panel: &Entity<Panel>, status: Status) {
        host(window, panel, |frame| {
            frame.sessions[0].state.status = status;
        });
    }

    /// The terminal tells on its own what the agent does.
    fn report(window: &mut VisualTestContext, view: &Entity<Workspace>, state: &str, at: u64) {
        let event = serde_json::json!({"type":"program_status.changed","id":format!("status-{at}"),
            "timestamp":at,"sessionId":"s0","paneId":"p0","screenId":"work",
            "status":{"state":state,"updatedAt":1_700_000_000_000_u64 + at},"notify":false});
        update(window, view, |workspace, window, cx| {
            let mut model = workspace.model.clone().unwrap();
            let source = model.lifecycle_token().source_id();
            assert!(model.ui_test_program_status(source, &event).unwrap());
            workspace.reconcile(model, window, cx);
        });
        pass(window, 0);
    }

    fn asked(requests: &mut mpsc::Receiver<Request>) -> Vec<bool> {
        let requests = std::iter::from_fn(|| requests.try_recv().ok());
        requests
            .filter_map(|request| match request {
                Request::Limits(refresh) => Some(refresh),
                _ => None,
            })
            .collect()
    }

    fn numbers() -> Option<Limits> {
        let window = |minutes, used| LimitWindow {
            minutes: Some(minutes),
            used,
            ..Default::default()
        };
        Some(Limits {
            plan: Some("pro".into()),
            windows: vec![window(300, 12), window(10_080, 6)],
            at: Some(1_766_600_000),
            ..Default::default()
        })
    }

    #[test]
    fn a_chat_asks_for_limits_in_sight_and_after_its_turns() {
        with_chat(|window, view, panel, mut requests| {
            // Until the settings are there, nothing is asked or shown.
            host(window, &panel, |frame| frame.limits = numbers());
            pass(window, 2000);
            assert!(asked(&mut requests).is_empty());
            assert!(window.debug_bounds("agent-limits").is_none());
            // A host that announces none does not hear of them.
            host(window, &panel, |frame| frame.limits = None);
            update(window, &view, |workspace, window, cx| {
                let owner = workspace.lifecycle_token().unwrap().connection_id();
                let settings = settings_snapshot(owner, 1, Availability::Full);
                workspace.apply_appearance(&settings, window, cx);
            });
            pass(window, 2000);
            status(window, &panel, Status::Busy);
            status(window, &panel, Status::Idle);
            assert!(asked(&mut requests).is_empty());
            // The wish waits for the first frame with limits.
            host(window, &panel, |frame| frame.limits = numbers());
            assert_eq!(asked(&mut requests), [false]);
            assert!(window.debug_bounds("agent-limits").is_some());

            // Neither news nor time asks again, only the end of a turn does.
            host(window, &panel, |frame| frame.waiting_for_background = true);
            pass(window, 10_000);
            status(window, &panel, Status::Busy);
            status(window, &panel, Status::Waiting);
            status(window, &panel, Status::Busy);
            assert!(asked(&mut requests).is_empty());
            status(window, &panel, Status::Idle);
            assert_eq!(asked(&mut requests), [false]);

            // In another window the turn ends unseen.
            active(window, false);
            status(window, &panel, Status::Busy);
            status(window, &panel, Status::Idle);
            pass(window, 2000);
            assert!(asked(&mut requests).is_empty());
            active(window, true);
            pass(window, 900);
            assert!(asked(&mut requests).is_empty());
            pass(window, 200);
            assert_eq!(asked(&mut requests), [false]);
            // The return is an occasion of its own, also without a turn.
            active(window, false);
            active(window, true);
            pass(window, 1100);
            assert_eq!(asked(&mut requests), [false]);

            report(window, &view, "working", 1);
            report(window, &view, "blocked", 2);
            report(window, &view, "working", 3);
            assert!(asked(&mut requests).is_empty());
            report(window, &view, "done", 4);
            assert_eq!(asked(&mut requests), [false]);
        });
    }

    /// Out of sight it rests, whatever its agent does meanwhile.
    #[test]
    fn a_chat_that_returns_waits_for_its_host() {
        for terminal in [true, false] {
            with_chat(|window, view, panel, mut requests| {
                pass(window, 2000);
                allow(window, &view, true);
                host(window, &panel, |frame| {
                    frame.limits = numbers();
                    frame.resume_sequence = Some(0);
                    frame.manual_resume = true;
                });
                assert_eq!(asked(&mut requests), [false]);
                let turn = |window: &mut VisualTestContext, away: bool| {
                    update(window, &view, |workspace, window, cx| match away {
                        _ if terminal => workspace.toggle_focused_agent(window, cx),
                        true => workspace.show_settings(window, cx),
                        false => workspace.close_settings(window, cx),
                    });
                    pass(window, 2000);
                };
                turn(window, true);
                assert!(matches!(requests.try_recv(), Ok(Request::Suspend(_))));
                report(window, &view, "working", 1);
                report(window, &view, "done", 2);
                pass(window, 2000);
                turn(window, false);
                // What it still shows is from before.
                assert!(asked(&mut requests).is_empty());
                assert!(window.debug_bounds("agent-limits").is_none());
                host(window, &panel, |_| {});
                assert!(asked(&mut requests).is_empty());
                host(window, &panel, |frame| frame.resume_sequence = Some(1));
                assert_eq!(asked(&mut requests), [false]);
                assert!(window.debug_bounds("agent-limits").is_some());
                pass(window, 10_000);
                host(window, &panel, |_| {});
                assert!(asked(&mut requests).is_empty());
            });
        }
    }

    #[test]
    fn a_click_shows_every_limit_and_a_way_to_refresh_them() {
        with_chat(|window, view, panel, mut requests| {
            pass(window, 2000);
            allow(window, &view, true);
            host(window, &panel, |frame| frame.limits = numbers());
            asked(&mut requests);
            assert!(window.debug_bounds("agent-limits-details").is_none());
            click(window, "agent-limits");
            pass(window, 0);
            click(window, "agent-limits-refresh");
            assert_eq!(asked(&mut requests), [true]);
            // Nothing to click while the host asks.
            host(window, &panel, |frame| {
                frame.limits.as_mut().unwrap().asking = true;
            });
            click(window, "agent-limits-refresh");
            assert!(asked(&mut requests).is_empty());
            // A failure keeps the numbers.
            host(window, &panel, |frame| {
                frame.limits = numbers();
                frame.limits.as_mut().unwrap().problem = Some(LimitsProblem::Failed);
            });
            assert!(window.debug_bounds("agent-limits").is_some());
            assert!(window.debug_bounds("agent-limits-details").is_some());

            // Without any, the reason stands in the activity.
            for problem in [LimitsProblem::NoLimits, LimitsProblem::Failed] {
                host(window, &panel, |frame| {
                    frame.limits = Some(Limits {
                        problem: Some(problem),
                        ..Default::default()
                    })
                });
                assert!(window.debug_bounds("agent-limits").is_none());
                assert!(window.debug_bounds("agent-limits-details").is_none());
                click(window, "agent-activity");
                pass(window, 0);
                assert!(window.debug_bounds("agent-limits-details").is_some());
                click(window, "agent-limits-refresh");
                assert_eq!(asked(&mut requests), [true]);
                click(window, "agent-activity");
                pass(window, 0);
            }

            // Off, nothing of it is left. On again counts like coming into sight.
            allow(window, &view, false);
            host(window, &panel, |frame| frame.limits = numbers());
            status(window, &panel, Status::Busy);
            status(window, &panel, Status::Idle);
            assert!(window.debug_bounds("agent-limits").is_none());
            assert!(asked(&mut requests).is_empty());
            allow(window, &view, true);
            assert!(window.debug_bounds("agent-limits").is_some());
            assert_eq!(asked(&mut requests), [false]);
        });
    }
}
