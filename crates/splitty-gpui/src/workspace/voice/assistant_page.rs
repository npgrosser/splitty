//! The Assistant page of the settings: what it can do and what the user takes
//! upon them with it, and once it is on, how it works.
use super::key::KeyField;
use super::page::ShowsCosts;
use super::plan::PlanField;
use super::*;
use crate::voice::Voice;
use gpui_kit::base::Selectable as _;
use gpui_kit::component::{
    button::ButtonGroup,
    form::{Field, Form},
    switch::Switch,
};
use splitty_voice::settings::{Asks, Place, VoiceSettings};

/// For whoever thinks about turning it on.
const CAN: [&str; 6] = [
    "open, split, rename and close screens and terminals",
    "run commands and press keys in terminals, also on your hosts",
    "write to your agents, such as Codex and Claude Code",
    "connect to your hosts",
    "read chats and terminals and look at them, once you allow it",
    "look something up on the web, unless you turn that off",
];

pub(in crate::workspace) struct AssistantPage {
    focus: FocusHandle,
    workspace: WeakEntity<Workspace>,
    key: Entity<KeyField>,
    plan: Entity<PlanField>,
    /// Why the last change was not taken.
    problem: Option<String>,
}

impl AssistantPage {
    pub(in crate::workspace) fn new(
        workspace: WeakEntity<Workspace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            focus: cx.focus_handle(),
            workspace,
            key: cx.new(|cx| KeyField::new(window, cx)),
            plan: cx.new(|_| PlanField::new()),
            problem: None,
        }
    }

    /// The page comes into view. Only now the system is asked for the key.
    pub(in crate::workspace) fn open(&mut self, cx: &mut Context<Self>) {
        self.problem = None;
        Voice::costs(cx).read_again();
        cx.spawn(async move |this, cx| {
            Voice::find_membership(cx).await;
            Voice::find_key(cx).await;
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
        // The window is opening this page right now.
        let workspace = self.workspace.clone();
        cx.defer(move |cx| {
            let _ = workspace.update(cx, |workspace, cx| workspace.read_skills(cx).detach());
        });
        cx.notify();
    }

    /// What is there, and what is wrong with the rest.
    fn render_skills(&self, cx: &mut Context<Self>) -> Div {
        let (muted, warning) = (cx.theme().muted_foreground, cx.theme().warning);
        let line = |name: String, about: String, color: Hsla| {
            div()
                .flex()
                .gap_2()
                .text_sm()
                .child(div().flex_none().child(name))
                .child(div().min_w_0().truncate().text_color(color).child(about))
        };
        let mut lines = Vec::new();
        let workspace = self.workspace.upgrade();
        let workspace = workspace.as_ref().map(|workspace| workspace.read(cx));
        match workspace.and_then(|workspace| workspace.voice.library.skills()) {
            None => {}
            Some(Err(problem)) => {
                lines.push(div().text_sm().text_color(warning).child(problem.clone()));
            }
            Some(Ok(all)) => {
                let skills = all.skills.iter();
                lines.extend(skills.map(|it| line(it.name.clone(), it.description.clone(), muted)));
                let problems = all.problems.iter();
                lines
                    .extend(problems.map(|it| line(it.folder.clone(), it.reason.clone(), warning)));
            }
        }
        div()
            .debug_selector(|| "assistant-skills".into())
            .flex()
            .flex_col()
            .gap_1()
            .children(lines)
            .child(
                div().flex().child(
                    Button::new("assistant-skills-folder")
                        .debug_selector(|| "assistant-skills-folder".into())
                        .label("Open skills folder")
                        .small()
                        .outline()
                        .on_click(cx.listener(|this, _, window, cx| {
                            let workspace = this.workspace.clone();
                            window.defer(cx, move |window, cx| {
                                let _ = workspace.update(cx, |workspace, cx| {
                                    workspace.show_skills(window, cx);
                                });
                            });
                        })),
                ),
            )
    }

    pub(in crate::workspace) fn focus_key(&self, window: &mut Window, cx: &mut App) {
        self.key.update(cx, |key, cx| key.focus(window, cx));
    }

    fn change(&mut self, change: impl FnOnce(&mut VoiceSettings), cx: &mut Context<Self>) {
        self.problem = Voice::change(change, cx)
            .err()
            .map(|error| format!("The change was not saved: {error}"));
        cx.notify();
    }

    /// Before it is on.
    fn render_offer(&self, cx: &mut Context<Self>) -> Div {
        let muted = cx.theme().muted_foreground;
        let text = || div().text_sm().text_color(muted);
        let can = CAN.map(|what| {
            div()
                .flex()
                .gap_2()
                .child(div().flex_none().child("•"))
                .child(div().min_w_0().child(what))
        });
        div()
            .debug_selector(|| "assistant-offer".into())
            .flex()
            .flex_col()
            .gap_2()
            .child(
                text().child(
                    "You say or type what you want, and it goes on until that is done. It can:",
                ),
            )
            .child(text().flex().flex_col().gap_1().children(can))
            .child(div().text_sm().text_color(cx.theme().warning).child(
                "It is experimental and makes mistakes. It can misunderstand you, run a wrong \
                 command, or take a harmful step for a harmless one and not ask. Use it at your \
                 own risk.",
            ))
            .child(text().child(
                "It needs your OpenAI key or your ChatGPT plan, which pay for it. What you say to \
                 it goes to OpenAI, and so do the names of your screens, hosts and folders and \
                 the states of your agents.",
            ))
            .child(
                div().flex().pt_1().child(
                    Button::new("assistant-on")
                        .debug_selector(|| "assistant-on".into())
                        .label("Turn on the assistant")
                        .small()
                        .outline()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.change(|settings| settings.assistant = true, cx);
                        })),
                ),
            )
    }

    /// It is on. This reminds of what was said before that.
    fn render_warning(&self, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_sm()
                    .text_color(cx.theme().warning)
                    .child("It is experimental and makes mistakes. Use it at your own risk."),
            )
            .child(
                Button::new("assistant-off")
                    .debug_selector(|| "assistant-off".into())
                    .label("Turn off")
                    .small()
                    .outline()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.change(|settings| settings.assistant = false, cx);
                    })),
            )
    }

    fn render_settings(&self, cx: &mut Context<Self>) -> Form {
        let settings = Voice::settings(cx);
        let page = cx.entity().downgrade();
        let switch = move |id: &'static str,
                           on: bool,
                           is_free: bool,
                           change: fn(&mut VoiceSettings, bool)| {
            let page = page.clone();
            let switch =
                Switch::new(id)
                    .checked(on)
                    .disabled(!is_free)
                    .on_change(move |on, _, cx| {
                        let on = *on;
                        let _ = page.update(cx, |page, cx| {
                            page.change(|settings| change(settings, on), cx);
                        });
                    });
            div().debug_selector(move || id.into()).child(switch)
        };
        let mut asks = ButtonGroup::new("assistant-asks-first").small();
        for choice in Asks::ALL {
            let (id, label) = match choice {
                Asks::Auto => ("assistant-auto", "Auto"),
                Asks::Messages => ("assistant-messages", "Review messages"),
                Asks::Always => ("assistant-always-ask", "Ask every time"),
            };
            let page = cx.entity().downgrade();
            asks = asks.child(
                Button::new(id)
                    .debug_selector(move || id.into())
                    .label(label)
                    .selected(settings.asks == choice)
                    .on_click(move |_, _, cx| {
                        let _ = page.update(cx, |page, cx| {
                            page.change(|settings| settings.asks = choice, cx);
                        });
                    }),
            );
        }
        let asks_about = match settings.asks {
            Asks::Auto => "It asks only where something could do harm, such as deleting, publishing or giving an agent a permission. A second model decides where the rules cannot tell.",
            Asks::Messages => "You read each message before it goes to an agent, and can change it. A key that answers an agent, and a command that starts one with a task, wait for your “yes” as well. Everything else as with Auto.",
            Asks::Always => "It waits for your “yes” before every command, key, message, web page and copied text.",
        };
        let mut places = ButtonGroup::new("assistant-places").small();
        for (place, id, label) in [
            (Place::Island, "assistant-island", "Island"),
            (Place::Sidebar, "assistant-sidebar", "Sidebar"),
        ] {
            let page = cx.entity().downgrade();
            places = places.child(
                Button::new(id)
                    .debug_selector(move || id.into())
                    .label(label)
                    .selected(settings.place == place)
                    .on_click(move |_, _, cx| {
                        let _ = page.update(cx, |page, cx| {
                            page.change(|settings| settings.place = place, cx);
                        });
                    }),
            );
        }
        let stands = match settings.place {
            Place::Island => "A small pill above your terminals. Drag it where you like. It opens when there is something to read or to write, and gives way while you type.",
            Place::Sidebar => "In the pinned sidebar, where it covers nothing. While that is hidden it is an island.",
        };
        let mut speeds = ButtonGroup::new("assistant-speeds").small();
        for (is_fast, id, label) in [
            (true, "assistant-fast", "Fast"),
            (false, "assistant-standard", "Standard"),
        ] {
            let page = cx.entity().downgrade();
            speeds = speeds.child(
                Button::new(id)
                    .debug_selector(move || id.into())
                    .label(label)
                    .selected(settings.fast == is_fast)
                    .on_click(move |_, _, cx| {
                        let _ = page.update(cx, |page, cx| {
                            page.change(|settings| settings.fast = is_fast, cx);
                        });
                    }),
            );
        }
        let speed = match settings.fast {
            true => "Each step takes about half a second, or a little more with a ChatGPT plan. With a key, OpenAI charges twice as much for its tasks and checks as with Standard. The model is the same.",
            false => "Half the price for its tasks and checks with a key. Each step takes about a second, or more with a ChatGPT plan, where Fast takes half of that. The model is the same.",
        };
        let speed = format!("{speed} A change holds from its next conversation.");
        Form::new()
            .child(Field::new().label("ChatGPT plan").child(self.plan.clone()))
            .child(Field::new().label("OpenAI API key").child(self.key.clone()))
            .child(Field::new().label("Speed").description(speed).child(speeds))
            .child(Field::new().label("Place").description(stands).child(places))
            .child(
                Field::new()
                    .label("List its tasks")
                    .description("The island lists what it works on until that is done, you type on, or you put the list away. Otherwise the pill only counts.")
                    .child(switch("assistant-tasks", settings.tasks, true, |settings, on| {
                        settings.tasks = on
                    })),
            )
            .child(
                Field::new()
                    .label("Listen when it opens")
                    .description("Otherwise it opens for typing, and listens only while you hold its key. The microphone in its panel turns this on and off as well. The page Voice has the languages and the microphone.")
                    .child(switch("assistant-listen", settings.listen, true, |settings, on| {
                        settings.listen = on
                    })),
            )
            .child(
                Field::new()
                    .label("Before it acts")
                    .description(asks_about)
                    .child(asks),
            )
            .child(
                Field::new()
                    .label("Allow reading")
                    .description("It sees what became of its commands, and reads chats and terminals, or looks at a picture of them, when a goal needs it. That goes to OpenAI. Otherwise it asks each time.")
                    .child(switch("assistant-contents", settings.contents, true, |settings, on| {
                        settings.contents = on
                    })),
            )
            .child(
                Field::new()
                    .label("Search the web")
                    .description("It looks up what may have changed, such as a version or how to install something, and shows the pages. OpenAI searches, for about 3 cents each time. A change holds from its next conversation.")
                    .child(switch("assistant-web", settings.web, true, |settings, on| {
                        settings.web = on
                    })),
            )
            .child(
                Field::new()
                    .label("Skills")
                    .description("What it knows about your own tools, such as how to read your mail. Say “remember that …”, or write a folder with a SKILL.md as coding agents have them. Names and descriptions go to OpenAI, and the rest of a skill when it is used.")
                    .child(self.render_skills(cx)),
            )
            .child(
                Field::new()
                    .label("Show what it hears")
                    .description("Each word as it is recognized. Otherwise the panel shows only what it makes of them.")
                    .child(switch("assistant-shows-words", settings.shows_words, true, |settings, on| {
                        settings.shows_words = on
                    })),
            )
            .child(self.costs_field(settings.costs, cx))
    }
}

impl ShowsCosts for AssistantPage {
    fn changes(&mut self, change: impl FnOnce(&mut VoiceSettings), cx: &mut Context<Self>) {
        self.change(change, cx);
    }

    fn fails(&mut self, problem: Option<String>) {
        self.problem = problem;
    }
}

impl Render for AssistantPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let problem = self.problem.clone().or_else(|| Voice::problem(cx));
        let page = div()
            .debug_selector(|| "assistant-page".into())
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .gap_3();
        let page = page.when_some(problem, |page, problem| {
            page.child(div().text_sm().text_color(cx.theme().danger).child(problem))
        });
        if !Voice::has_assistant(cx) {
            return page.child(self.render_offer(cx));
        }
        let tracks = Voice::settings(cx).costs;
        let costs = self.render_costs(tracks, cx);
        page.child(page::use_of(
            KeyCommand::Assistant,
            "Opens it. Then say or type, for example: “Start Codex in three screens, and ask the \
             one in api how far it is.”",
            cx,
        ))
        .child(self.render_warning(cx))
        .child(self.render_settings(cx))
        .children(costs)
        .child(div().text_sm().text_color(muted).child(
            "What you say to it goes to OpenAI, with the names of screens and hosts, titles, \
             folders and the states of your agents. Your plan or your account there pays for \
             it.",
        ))
    }
}
