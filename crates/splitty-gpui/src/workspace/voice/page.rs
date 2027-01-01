//! The Voice page of the settings: the key of the service, what is sent to it,
//! and how speech is heard.
use super::key::KeyField;
use super::*;
use crate::voice::Voice;
use gpui_kit::component::{
    form::{Field, Form},
    input::Input,
    select::{SearchableVec, Select, SelectEvent, SelectState},
    switch::Switch,
    IndexPath,
};
use splitty_voice::capture::{microphones, Microphone};
use splitty_voice::costs::{Cost, Item};
use splitty_voice::settings::VoiceSettings;

const SYSTEM: &str = "System default";
const DASHBOARD: &str = "https://platform.openai.com/usage";

type Choice = Entity<SelectState<SearchableVec<String>>>;

pub(in crate::workspace) struct VoicePage {
    focus: FocusHandle,
    key: Entity<KeyField>,
    languages: Entity<InputState>,
    microphone: Choice,
    microphones: Vec<Microphone>,
    /// Why the last change was not taken.
    problem: Option<String>,
    _subscriptions: [Subscription; 2],
}

impl VoicePage {
    pub(in crate::workspace) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let key = cx.new(|cx| KeyField::new(window, cx));
        let languages = cx.new(|cx| InputState::new(window, cx));
        let microphone = cx
            .new(|cx| SelectState::new(SearchableVec::new(Vec::<String>::new()), None, window, cx));
        let entered = |event: &InputEvent| matches!(event, InputEvent::PressEnter { .. });
        let subscriptions = [
            cx.subscribe_in(&languages, window, move |this, _, event, _, cx| {
                if entered(event) || matches!(event, InputEvent::Blur) {
                    this.keep_languages(cx);
                }
            }),
            cx.subscribe_in(
                &microphone,
                window,
                |this, _, event: &SelectEvent<SearchableVec<String>>, _, cx| {
                    if let SelectEvent::Confirm(Some(name)) = event {
                        let mut all = this.microphones.iter();
                        let chosen = all.find(|microphone| microphone.name == *name);
                        let chosen = chosen.map(|microphone| microphone.id.clone());
                        this.change(|settings| settings.microphone = chosen, cx);
                    }
                },
            ),
        ];
        Self {
            focus: cx.focus_handle(),
            key,
            languages,
            microphone,
            microphones: Vec::new(),
            problem: None,
            _subscriptions: subscriptions,
        }
    }

    /// The page comes into view. Only now the system is asked for its
    /// microphones and for the key.
    pub(in crate::workspace) fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.problem = None;
        Voice::costs(cx).read_again();
        self.show_languages(window, cx);
        cx.spawn_in(window, async move |this, cx| {
            Voice::find_key(cx).await;
            let found = cx
                .background_executor()
                .spawn(async { microphones() })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.microphones = found;
                this.show_microphone(window, cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(in crate::workspace) fn focus_key(&self, window: &mut Window, cx: &mut App) {
        self.key.update(cx, |key, cx| key.focus(window, cx));
    }

    /// The chosen languages, or behind them those that count without any.
    fn show_languages(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = Voice::settings(cx).languages.join(", ");
        let expected = match Voice::languages(cx) {
            all if all.is_empty() => "Any".to_owned(),
            all => all.join(", "),
        };
        self.languages.update(cx, |input, cx| {
            input.set_value(chosen, window, cx);
            input.set_placeholder(expected, window, cx);
        });
    }

    fn show_microphone(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = Voice::settings(cx).microphone;
        let names = self
            .microphones
            .iter()
            .map(|microphone| microphone.name.clone());
        let names = std::iter::once(SYSTEM.to_owned()).chain(names);
        let mut all = self.microphones.iter();
        let at = all.position(|microphone| Some(&microphone.id) == chosen.as_ref());
        let at = IndexPath::default().row(at.map_or(0, |at| at + 1));
        self.microphone.update(cx, |select, cx| {
            select.set_items(SearchableVec::new(names.collect::<Vec<_>>()), window, cx);
            select.set_selected_index(Some(at), window, cx);
        });
    }

    fn change(&mut self, change: impl FnOnce(&mut VoiceSettings), cx: &mut Context<Self>) {
        self.problem = Voice::change(change, cx)
            .err()
            .map(|error| format!("The change was not saved: {error}"));
        cx.notify();
    }

    fn keep_languages(&mut self, cx: &mut Context<Self>) {
        match VoiceSettings::parse_languages(&self.languages.read(cx).value()) {
            Ok(languages) => {
                self.problem = None;
                self.change(|settings| settings.languages = languages, cx);
            }
            Err(problem) => self.problem = Some(problem),
        }
        cx.notify();
    }
}

/// What it was used for, in the words of the page. All but the first belong to
/// the assistant.
fn purpose(item: Item) -> &'static str {
    match item {
        Item::Dictation => "Dictation",
        Item::Listening => "Listening",
        Item::Tasks => "Tasks",
        Item::Checks => "Safety checks",
        Item::Search => "Web searches",
    }
}

/// All purposes together, for each of the times.
fn sum(rows: &[(&str, [Cost; 3])]) -> [Cost; 3] {
    let mut sums = [Cost::default(); 3];
    for (_, costs) in rows {
        for (sum, cost) in sums.iter_mut().zip(costs) {
            sum.dollars += cost.dollars;
            sum.is_more |= cost.is_more;
        }
    }
    sums
}

/// An amount of dollars. The sign behind it says that there is more.
fn amount(cost: Cost) -> String {
    let more = if cost.is_more { " + ?" } else { "" };
    match cost.dollars {
        0. if cost.is_more => "?".into(),
        0. => "–".into(),
        dollars if dollars < 0.01 => format!("<$0.01{more}"),
        dollars => format!("${dollars:.2}{more}"),
    }
}

/// A page that shows what speech and the assistant have cost.
pub(super) trait ShowsCosts: Sized + 'static {
    fn changes(&mut self, change: impl FnOnce(&mut VoiceSettings), cx: &mut Context<Self>);
    fn fails(&mut self, problem: Option<String>);

    /// The switch for it. Nothing is added up before the user turns it on.
    fn costs_field(&self, is_on: bool, cx: &mut Context<Self>) -> Field {
        let switch = Switch::new("voice-costs")
            .checked(is_on)
            .on_change(cx.listener(|this, on: &bool, _, cx| {
                let on = *on;
                this.changes(|settings| settings.costs = on, cx);
            }));
        Field::new()
            .label("Track costs")
            .description("It adds up what OpenAI reports as used, on this computer only: how much on which day, and what for. No words, names or times.")
            .child(div().debug_selector(|| "voice-costs".into()).child(switch))
    }

    /// What speech and the assistant have cost: today, this month and in all.
    fn render_costs(&self, is_on: bool, cx: &mut Context<Self>) -> Option<Div> {
        let muted = cx.theme().muted_foreground;
        let today = crate::voice::today();
        let file = Voice::costs(cx);
        if let Some(problem) = file.problem().filter(|_| is_on) {
            let problem = problem.to_owned();
            let row = div().text_sm().text_color(cx.theme().danger).child(problem);
            return Some(row.child(self.render_reset(cx)));
        }
        if file.is_empty() {
            let note = "Nothing was used since you have turned it on.";
            return is_on.then(|| div().text_sm().text_color(muted).child(note));
        }
        let unwritten = file.unwritten().map(str::to_owned);
        let times = [&today[..], &today[..7], ""];
        let rows = Item::ALL.map(|item| (purpose(item), times.map(|date| file.cost(item, date))));
        let on_plan =
            Item::ALL.map(|item| (purpose(item), times.map(|date| file.on_plan(item, date))));
        let on_plan: Vec<_> = on_plan.into_iter().filter(|(_, it)| it[2] > 0).collect();
        let sums = sum(&rows);
        let is_used = |costs: &[Cost; 3]| costs[2] != Cost::default();
        let line = |name: &'static str, cells: [String; 3]| {
            let cells = cells.map(|cell| div().w(px(58.)).flex_none().text_right().child(cell));
            let name = div().flex_1().min_w_0().truncate().child(name);
            div().flex().gap_2().child(name).children(cells)
        };
        let head = ["Today", "Month", "All"].map(str::to_owned);
        let [dictation, assistant @ ..] = rows;
        let dictation = Some(dictation).filter(|(_, costs)| is_used(costs));
        let assistant: Vec<_> = assistant
            .into_iter()
            .filter(|(_, costs)| is_used(costs))
            .collect();
        let has_plan = !on_plan.is_empty();
        let has_costs = is_used(&sums) || !has_plan;
        let mut notes = Vec::new();
        if has_costs {
            let more = match sums[2].is_more {
                true => " No price is known for “?”.",
                false => "",
            };
            notes.push(format!(
                "An estimate from usage and OpenAI's prices of {}.{more} Your OpenAI dashboard \
                 has the exact amount.",
                splitty_voice::costs::PRICES_OF
            ));
        }
        if has_plan {
            notes.push(
                "Your plan is counted in requests: OpenAI does not say how much of it they take."
                    .into(),
            );
        }
        let total = |name, cells: [String; 3]| {
            line(name, cells)
                .pt_1()
                .border_t_1()
                .border_color(cx.theme().border)
                .font_weight(FontWeight::SEMIBOLD)
        };
        let table = div()
            .debug_selector(|| "voice-costs-table".into())
            .flex()
            .flex_col()
            .gap_1()
            .text_sm()
            .child(div().font_weight(FontWeight::MEDIUM).child(if has_costs {
                "Estimated cost"
            } else {
                "Used"
            }))
            .child(line("", head).text_color(muted))
            .children(dictation.map(|(name, costs)| line(name, costs.map(amount))))
            .when(!assistant.is_empty(), |table| {
                let rows = assistant.into_iter();
                table
                    .child(div().pt_1().text_color(muted).child("Assistant"))
                    .children(rows.map(|(name, costs)| line(name, costs.map(amount)).pl_2()))
            })
            .when(has_costs, |table| {
                let name = if has_plan { "Paid by key" } else { "Total" };
                table.child(total(name, sums.map(amount)))
            })
            .when(has_plan, |table| {
                let counts = [0, 1, 2].map(|time| on_plan.iter().map(|(_, it)| it[time]).sum());
                let text = |counts: [u64; 3]| counts.map(|count| count.to_string());
                let rows = on_plan.into_iter();
                let plan = div()
                    .debug_selector(|| "voice-costs-plan".into())
                    .flex()
                    .flex_col()
                    .gap_1()
                    .pt_2()
                    .child(div().text_color(muted).child("ChatGPT plan, requests"))
                    .children(rows.map(|(name, counts)| line(name, text(counts)).pl_2()))
                    .child(total("Paid by plan", text(counts)));
                table.child(plan)
            })
            .child(
                div()
                    .w_full()
                    .pt_1()
                    .text_xs()
                    .text_color(muted)
                    .child(notes.join(" ")),
            )
            .when(has_costs, |table| {
                let dashboard = Button::new("voice-costs-dashboard")
                    .label("OpenAI dashboard")
                    .link()
                    .xsmall()
                    .on_click(|_, _, cx| cx.open_url(DASHBOARD));
                table.child(div().flex().child(dashboard))
            })
            .children(unwritten.map(|why| div().text_color(cx.theme().danger).child(why)))
            .child(self.render_reset(cx));
        Some(table)
    }

    fn render_reset(&self, cx: &mut Context<Self>) -> Div {
        let reset = Button::new("voice-costs-reset")
            .debug_selector(|| "voice-costs-reset".into())
            .label("Reset costs")
            .outline()
            .xsmall()
            .on_click(cx.listener(|this, _, _, cx| {
                let cleared = Voice::costs(cx).clear();
                let problem = cleared.err();
                this.fails(problem.map(|error| format!("The costs were not reset: {error}")));
                cx.notify();
            }));
        div().flex().pt_1().child(reset)
    }
}

impl ShowsCosts for VoicePage {
    fn changes(&mut self, change: impl FnOnce(&mut VoiceSettings), cx: &mut Context<Self>) {
        self.change(change, cx);
    }

    fn fails(&mut self, problem: Option<String>) {
        self.problem = problem;
    }
}

impl Render for VoicePage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let settings = Voice::settings(cx);
        let muted = cx.theme().muted_foreground;
        let form = Form::new()
            .child(Field::new().label("OpenAI API key").child(self.key.clone()))
            .child(
                Field::new()
                    .label("Languages")
                    .description("Codes of the languages you speak, such as “de, en”. Empty: those of the system.")
                    .child(Input::new(&self.languages).aria_label("Languages")),
            )
            .child(
                Field::new().label("Microphone").child(
                    Select::new(&self.microphone)
                        .id("voice-microphone")
                        .accessibility_label("Microphone")
                        .placeholder(SYSTEM)
                        .w_full(),
                ),
            )
            .child(
                Field::new()
                    .label("Recognize names")
                    .description("It sends the names of screens, hosts and sessions along, so that they are written right.")
                    .child(
                        div().debug_selector(|| "voice-names".into()).child(
                            Switch::new("voice-names")
                                .checked(settings.names)
                                .on_change(cx.listener(|this, on: &bool, _, cx| {
                                    let on = *on;
                                    this.change(|settings| settings.names = on, cx);
                                })),
                        ),
                    ),
            )
            .child(self.costs_field(settings.costs, cx));
        let costs = self.render_costs(settings.costs, cx);
        let problem = self.problem.clone().or_else(|| Voice::problem(cx));
        div()
            .debug_selector(|| "voice-page".into())
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .gap_3()
            .child(use_of(
                KeyCommand::Dictate,
                "Dictation, in chats, text fields and terminals. Tap the key to begin and to \
                 end, or hold it while you speak.",
                cx,
            ))
            .when_some(problem, |page, problem| {
                page.child(div().text_sm().text_color(cx.theme().danger).child(problem))
            })
            .child(form)
            .children(costs)
            .child(div().text_sm().text_color(muted).child(
                "What you say goes to OpenAI while Splitty shows that it listens, and your \
                 account there pays for it.",
            ))
    }
}

/// A key of the window and what it is for.
pub(super) fn use_of(command: KeyCommand, what: &'static str, cx: &App) -> Div {
    let key = crate::keys::label(command, cx);
    let key = key.unwrap_or_else(|| "no key".into());
    let key = div()
        .flex_none()
        .min_w(px(96.))
        .px_2()
        .rounded(px(4.))
        .border_1()
        .border_color(cx.theme().border)
        .text_center()
        .child(key);
    let what = div()
        .min_w_0()
        .text_color(cx.theme().muted_foreground)
        .child(what);
    let row = div().flex().items_center().gap_3().text_sm();
    row.child(key).child(what)
}
