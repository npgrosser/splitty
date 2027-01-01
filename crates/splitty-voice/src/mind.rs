//! The mind of the assistant: a model that is told what the user says and what
//! has become of its calls, and that goes on until nothing is left to do. It
//! can be told something at any time, also while it works. What a call does,
//! and whether it may, is up to the application.
use crate::costs::Item;
use crate::plan::Payer;
use crate::service::{Connection, Failure, Service};
use crate::worker;
use base64::prelude::{Engine as _, BASE64_STANDARD};
use serde_json::{json, Value};
use std::cell::Cell;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
use tokio::sync::Semaphore;
use tokio::task::{AbortHandle, JoinSet};
use tokio::time::{sleep_until, Instant};

const MODEL: &str = "gpt-6.1-terra";
/// The model works on this lane of the connection. Each verdict has one of its
/// own, so none waits for the other.
const LANE: &str = "mind";
/// The service knows no more lanes than this at once.
const MOST_VERDICTS: usize = 8;
/// How long the service may say nothing while it owes something.
const SILENT: Duration = Duration::from_millis(if cfg!(test) { 700 } else { 20_000 });
/// A verdict that takes longer is for the user to give.
const VERDICT: Duration = Duration::from_millis(if cfg!(test) { 500 } else { 5_000 });
/// A search reads several pages.
const SEARCH: Duration = Duration::from_millis(if cfg!(test) { 900 } else { 60_000 });
const MOST_SEARCHES: usize = 3;
/// So often one search may ask the web. Each time costs a cent.
const MOST_LOOKS: usize = 4;
/// So long new words wait for the results of calls that are under way, and so
/// long a result waits for the others.
const WORDS_WAIT: Duration = Duration::from_millis(250);
const RESULTS_WAIT: Duration = Duration::from_secs(4);
/// So often the model may go on without a word of the user.
const MOST_STEPS: usize = 40;
/// Above so many tokens the beginning of a conversation is forgotten.
const LONG: u64 = 48_000;
/// So many of the user's last words are kept then.
const KEPT: usize = 8;

const UNDER_WAY: &str = "Still under way. You are told what becomes of it.";
const STOPPED: &str = "Not done: the user has said stop.";
const CUT_OFF: &str = "the answer ended too early";
const OVERTAKEN: &str = "Not done: the user has said more, which follows. Nothing of this call \
                         has happened. If it still stands, make the call again as a whole, with \
                         what they add.";

/// What the model is told once.
#[derive(Clone, Debug)]
pub struct Setup {
    pub instructions: String,
    /// The calls, as the service describes functions.
    pub calls: Value,
    /// The service answers sooner, for twice the price. The model is the same.
    pub is_fast: bool,
}

impl Setup {
    fn tier(&self) -> &'static str {
        match self.is_fast {
            true => "priority",
            false => "default",
        }
    }
}

/// Something that is, in one line. The model hears of it again once the line
/// has changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fact {
    pub name: String,
    /// The fact that this one is a part of.
    pub under: Option<String>,
    pub text: String,
}

/// Something that the model wants. It waits for the result.
#[derive(Clone, Debug, PartialEq)]
pub struct Call {
    pub id: String,
    pub name: String,
    pub arguments: Value,
    /// So many words of the user the model knew by then. They may have said
    /// more since.
    pub heard: usize,
    /// So much of all that it was told it knew by then, as `Mind::told` counts.
    pub knew: usize,
}

/// A question about something that the model wants to do, for a model that has
/// not heard what that one has.
#[derive(Clone, Debug)]
pub struct Question {
    pub rules: String,
    pub text: String,
    /// The form of the answer, as a JSON schema.
    pub form: Value,
}

/// Something to look up on the web, for a model that knows nothing else.
#[derive(Clone, Debug)]
pub struct Search {
    pub rules: String,
    pub text: String,
}

/// What the web says, and the addresses of the pages that say so.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub text: String,
    pub links: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Call(Call),
    /// The model has written this instead of a call.
    Said(String),
    /// The model has said all that it has to say to so many words of the user.
    Answered(usize),
    /// The model has nothing to do until it is told something.
    Rests,
    /// The answer to the question with this number. None where there is none.
    Verdict(u64, Option<Value>),
    /// What the search with this number has found. None where that is nothing.
    Found(u64, Option<Found>),
    /// Nothing comes of the last words. The next ones try again.
    Failed(Failure),
}

/// What the model does once it has the result of a call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Then {
    /// It looks at the result soon, also while other calls are under way.
    Looks,
    /// It goes on once nothing is under way any more.
    GoesOn,
    /// This is no reason to go on.
    Rests,
    /// All is reached, also what other results would have let it go on with.
    HasAll,
}

/// What the model is told of its calls.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answer {
    pub text: String,
    /// Something to look at, as PNG.
    pub picture: Option<Vec<u8>>,
}

impl From<String> for Answer {
    fn from(text: String) -> Self {
        let picture = None;
        Self { text, picture }
    }
}

impl From<&str> for Answer {
    fn from(text: &str) -> Self {
        text.to_owned().into()
    }
}

enum Order {
    Prepare,
    See(Vec<Fact>),
    Say {
        facts: Vec<Fact>,
        words: String,
        undone: Vec<String>,
    },
    Tell {
        facts: Vec<Fact>,
        news: Answer,
        goes_on: bool,
    },
    Result {
        id: String,
        facts: Vec<Fact>,
        result: Answer,
        then: Then,
    },
    Judge(u64, Question),
    Search(u64, Search),
    Leave(u64),
    Stop,
}

/// The application's end of it. Dropping it ends it.
pub struct Mind {
    orders: UnboundedSender<Order>,
    told: Cell<usize>,
}

/// What it wants.
pub struct Events(UnboundedReceiver<Event>);

impl Events {
    pub async fn next(&mut self) -> Option<Event> {
        self.0.recv().await
    }
}

impl Mind {
    pub fn start(service: Service, payer: impl Into<Payer>, setup: Setup) -> (Self, Events) {
        let (orders, inbox) = unbounded_channel();
        let (outbox, events) = unbounded_channel();
        let payer = payer.into();
        let mut talk = Talk::new(setup);
        talk.has_lanes = !payer.is_plan();
        let thinking = Thinking {
            service,
            payer,
            events: outbox,
            line: Line::Closed,
            talk,
            questions: Vec::new(),
            verdicts: HashMap::new(),
            late: HashSet::new(),
            searches: JoinSet::new(),
            looks: HashMap::new(),
            places: Arc::new(Semaphore::new(MOST_SEARCHES)),
            judges: Judges::default(),
            apart: JoinSet::new(),
        };
        worker::spawn(thinking.run(inbox));
        let told = Cell::default();
        (Self { orders, told }, Events(events))
    }

    fn order(&self, order: Order) {
        self.told.set(self.told.get() + 1);
        let _ = self.orders.send(order);
    }

    /// So much it was told by now. A call says how much of that the model knew.
    pub fn told(&self) -> usize {
        self.told.get()
    }

    /// Something is about to be said. The connection may have ended.
    pub fn prepare(&self) {
        self.order(Order::Prepare);
    }

    /// This is what is now. The model hears of it with the next words or news.
    pub fn see(&self, facts: Vec<Fact>) {
        self.order(Order::See(facts));
    }

    /// The user has said or written it. `facts` are what is now. The calls in
    /// `undone` had not begun by then. The model hears both at once, so that it
    /// can want all of it anew in its order.
    pub fn say(&self, facts: Vec<Fact>, words: String, undone: Vec<String>) {
        self.order(Order::Say {
            facts,
            words,
            undone,
        });
    }

    /// Something has happened that the model shall know. With `goes_on` it has
    /// something to do with that. Otherwise it hears of it together with
    /// something else.
    pub fn tell(&self, facts: Vec<Fact>, news: Answer, goes_on: bool) {
        self.order(Order::Tell {
            facts,
            news,
            goes_on,
        });
    }

    /// What became of a call.
    pub fn answer(&self, id: String, facts: Vec<Fact>, result: Answer, then: Then) {
        self.order(Order::Result {
            id,
            facts,
            result,
            then,
        });
    }

    /// The answer comes with this number.
    pub fn judge(&self, number: u64, question: Question) {
        self.order(Order::Judge(number, question));
    }

    /// The same for something to look up. It takes a while, and ends with a
    /// stop.
    pub fn search(&self, number: u64, search: Search) {
        self.order(Order::Search(number, search));
    }

    /// Nobody waits for that search any more. What has not gone out yet does
    /// not.
    pub fn leave(&self, number: u64) {
        self.order(Order::Leave(number));
    }

    /// Nothing that the model has wanted so far is carried out any more.
    pub fn stop(&self) {
        self.order(Order::Stop);
    }
}

fn result(call: &str, output: impl Into<Value>) -> Value {
    json!({"type": "function_call_output", "call_id": call, "output": output.into()})
}

fn news(content: impl Into<Value>) -> Value {
    json!({"role": "developer", "content": content.into()})
}

/// The form in which the service takes it.
fn content(told: &Answer) -> Value {
    let text = &told.text;
    let Some(picture) = &told.picture else {
        return json!(text);
    };
    let picture = BASE64_STANDARD.encode(picture);
    json!([
        {"type": "input_text", "text": text},
        {
            "type": "input_image",
            "image_url": format!("data:image/png;base64,{picture}"),
            "detail": "high",
        },
    ])
}

/// The model has seen it and has said what it had to say. A connection that
/// begins again does without it.
fn forget_picture(item: &mut Value) {
    for field in ["output", "content"] {
        let parts = item.get_mut(field).and_then(Value::as_array_mut);
        if let Some(parts) = parts {
            parts.retain(|part| part["type"] != "input_image");
        }
    }
}

/// A response that the model works on.
struct Response {
    /// What it was told for this one, and so many words of the user and so much
    /// of everything by then.
    sent: Vec<Value>,
    heard: usize,
    knew: usize,
    calls: Vec<Value>,
    /// Nobody wants its calls any more.
    is_stopped: bool,
    /// It has nothing to say yet: the service reads the instructions.
    is_first_look: bool,
    since: Instant,
}

/// All that has been said between the application and the model.
struct Talk {
    setup: Setup,
    /// For a connection that knows nothing of it.
    history: Vec<Value>,
    /// The response from which the connection can go on.
    previous: Option<String>,
    /// What the model has not been told yet.
    results: Vec<Value>,
    news: Vec<Value>,
    facts: Vec<Fact>,
    told: Vec<Fact>,
    /// The names of what was different at any time since then. It is told also
    /// where it is as before again: a result can be from in between.
    moved: BTreeSet<String>,
    /// Its calls that have no result yet, and those that got one before they
    /// were done.
    open: HashMap<String, String>,
    late: HashMap<String, String>,
    /// How often the user has said something, and the application anything.
    said: usize,
    orders: usize,
    /// Since when the user, and since when a result waits for the model.
    words_since: Option<Instant>,
    since: Option<Instant>,
    /// It goes on as soon as every call has its result.
    goes_on: bool,
    response: Option<Response>,
    /// How often the service has failed since the last response.
    failures: usize,
    steps: usize,
    is_long: bool,
    /// The application knows that the model has nothing to do.
    rests: bool,
    /// Several things can go on at once on the same connection. A plan has
    /// nothing of that.
    has_lanes: bool,
}

impl Talk {
    fn new(setup: Setup) -> Self {
        Self {
            setup,
            history: Vec::new(),
            previous: None,
            results: Vec::new(),
            news: Vec::new(),
            facts: Vec::new(),
            told: Vec::new(),
            moved: BTreeSet::new(),
            open: HashMap::new(),
            late: HashMap::new(),
            said: 0,
            orders: 0,
            words_since: None,
            since: None,
            goes_on: false,
            response: None,
            failures: 0,
            steps: 0,
            is_long: false,
            rests: true,
            has_lanes: true,
        }
    }

    /// This is what is now.
    fn sees(&mut self, facts: Vec<Fact>) {
        let new = facts.iter().filter(|fact| !self.told.contains(fact));
        let gone = self.told.iter().filter(|fact| !facts.contains(fact));
        let names = new.chain(gone).map(|fact| fact.name.clone());
        self.moved.extend(names);
        self.facts = facts;
    }

    fn say(&mut self, words: &str) {
        self.news.push(json!({"role": "user", "content": words}));
        self.said += 1;
        self.words_since.get_or_insert_with(Instant::now);
        (self.steps, self.rests) = (0, false);
    }

    fn tell(&mut self, told: &Answer, goes_on: bool) {
        self.news.push(news(content(told)));
        if goes_on {
            self.goes_on();
        }
    }

    fn goes_on(&mut self) {
        self.since.get_or_insert_with(Instant::now);
        self.rests = false;
    }

    fn answer(&mut self, id: &str, mut answer: Answer, then: Then) {
        if self.open.remove(id).is_some() {
            self.results.push(result(id, content(&answer)));
        } else if let Some(name) = self.late.remove(id) {
            let text = &answer.text;
            answer.text = format!("[Splitty] What became of `{name}`: {text}");
            self.news.push(news(content(&answer)));
        } else {
            return;
        }
        match then {
            Then::Looks => self.goes_on(),
            Then::GoesOn => (self.goes_on, self.rests) = (true, false),
            Then::Rests => {}
            Then::HasAll => self.goes_on = false,
        }
    }

    fn stop(&mut self) {
        for (id, _) in self.open.drain() {
            self.results.push(result(&id, STOPPED));
        }
        self.late.clear();
        (self.since, self.goes_on) = (None, false);
        if let Some(response) = &mut self.response {
            response.is_stopped = true;
        }
    }

    /// When the model shall go on, while some of its calls are under way.
    fn due(&self) -> Option<Instant> {
        if self.response.is_some() {
            return None;
        }
        let words = self.words_since.map(|since| since + WORDS_WAIT);
        let results = self.since.map(|since| since + RESULTS_WAIT);
        let first = words.into_iter().chain(results).min();
        let has_all = self.open.is_empty() && self.late.is_empty();
        match self.open.is_empty() && (first.is_some() || (self.goes_on && has_all)) {
            true => Some(Instant::now()),
            false => first,
        }
    }

    /// The request for the next response, if it is time for that.
    fn respond(&mut self) -> Option<Value> {
        self.due().filter(|due| *due <= Instant::now())?;
        (self.words_since, self.since, self.goes_on) = (None, None, false);
        if self.steps >= MOST_STEPS {
            return None;
        }
        self.steps += 1;
        for (id, name) in self.open.drain() {
            self.results.push(result(&id, UNDER_WAY));
            self.late.insert(id, name);
        }
        if std::mem::take(&mut self.is_long) {
            self.shorten();
        }
        let mut sent = std::mem::take(&mut self.results);
        sent.extend(self.changes().map(news));
        sent.append(&mut self.news);
        Some(self.request(sent))
    }

    fn request(&mut self, sent: Vec<Value>) -> Value {
        let input: Vec<_> = match self.previous {
            Some(_) => sent.clone(),
            None => self.history.iter().chain(&sent).cloned().collect(),
        };
        let mut request = json!({
            "type": "response.create",
            "model": MODEL,
            "store": false,
            "service_tier": self.setup.tier(),
            "reasoning": {"effort": "none"},
            "parallel_tool_calls": true,
            "instructions": self.setup.instructions,
            "tools": self.setup.calls,
            "input": input,
        });
        if let Some(previous) = &self.previous {
            request["previous_response_id"] = json!(previous);
        }
        if self.has_lanes {
            request["stream_id"] = json!(LANE);
        }
        self.response = Some(Response {
            sent,
            heard: self.said,
            knew: self.orders,
            calls: Vec::new(),
            is_stopped: false,
            is_first_look: false,
            since: Instant::now(),
        });
        request
    }

    /// Lets the service read the instructions before the first words.
    fn first_look(&mut self) -> Option<Value> {
        if self.response.is_some() || !self.history.is_empty() || self.due().is_some() {
            return None;
        }
        let mut request = self.request(Vec::new());
        request["generate"] = json!(false);
        if let Some(response) = &mut self.response {
            response.is_first_look = true;
        }
        Some(request)
    }

    /// What has changed since the model was told, or all of it where that is
    /// shorter to read.
    fn changes(&mut self) -> Option<String> {
        if self.facts == self.told && self.moved.is_empty() {
            return None;
        }
        let told = std::mem::replace(&mut self.told, self.facts.clone());
        let moved = std::mem::take(&mut self.moved);
        let facts = &self.facts;
        let new = facts.iter().filter(|fact| moved.contains(&fact.name));
        let new: Vec<_> = new.collect();
        let line = |fact: &Fact| match &fact.under {
            Some(_) => format!("  - {}\n", fact.text),
            None => format!("{}\n", fact.text),
        };
        if told.is_empty() || new.len() * 2 > facts.len() {
            let all: String = facts.iter().map(line).collect();
            return Some(format!("<workspace>\n{all}</workspace>"));
        }
        let names: HashSet<_> = facts.iter().map(|fact| &fact.name).collect();
        let gone = moved.iter().filter(|name| !names.contains(name));
        let gone: Vec<_> = gone.map(String::as_str).collect();
        // What has changed is told together with what it is a part of.
        let has_new = |fact: &&Fact| {
            let mut parts = new.iter().filter_map(|new| new.under.as_ref());
            new.contains(fact) || parts.any(|under| *under == fact.name)
        };
        let mut text: String = facts.iter().filter(has_new).map(line).collect();
        if !gone.is_empty() {
            text += &format!("Gone: {}\n", gone.join(", "));
        }
        Some(format!("<workspace_changes>\n{text}</workspace_changes>"))
    }

    /// Forgets the beginning. What remains begins with words of the user, so
    /// that every result still has its call.
    fn shorten(&mut self) {
        let is_word = |item: &&Value| item["role"] == "user";
        let words = self.history.iter().filter(is_word).count();
        let mut seen = 0;
        let first = self.history.iter().position(|item| {
            seen += usize::from(is_word(&item));
            seen > words.saturating_sub(KEPT)
        });
        let rest = self.history.split_off(first.unwrap_or(self.history.len()));
        // The results at hand need the calls that they are for.
        let is_result = |item: &Value| item["type"] == "function_call_output";
        let ids = self.results.iter().filter(|item| is_result(item));
        let ids: Vec<_> = ids.map(|item| item["call_id"].clone()).collect();
        let has_call = |id: &Value| rest.iter().any(|item| item["call_id"] == *id);
        if ids.iter().all(has_call) {
            self.history = rest;
            self.previous = None;
            self.told.clear();
        } else {
            self.history.extend(rest);
        }
    }

    /// The model is through with it. `id` is None where the connection has
    /// lost it.
    fn finish(&mut self, id: Option<String>) {
        if let Some(mut response) = self.response.take() {
            response.sent.iter_mut().for_each(forget_picture);
            self.history.append(&mut response.sent);
            self.history.append(&mut response.calls);
        }
        (self.previous, self.failures) = (id, 0);
    }

    /// The service has failed at the response, which begins once more with
    /// everything that was said. False where that has failed as well.
    fn again(&mut self) -> bool {
        self.previous = None;
        let Some(response) = self.response.take_if(|response| response.calls.is_empty()) else {
            // It has called something already, so it counts. The model goes on
            // where it was cut off.
            if let Some(response) = &self.response {
                let is_wanted = !response.is_stopped;
                self.finish(None);
                if is_wanted {
                    self.goes_on();
                }
            }
            return true;
        };
        if response.is_first_look {
            return true;
        }
        let is_result = |item: &Value| item["type"] == "function_call_output";
        let (results, news): (Vec<_>, Vec<_>) = response.sent.into_iter().partition(is_result);
        // Every call needs its result, whatever becomes of the words.
        self.results.splice(0..0, results);
        self.failures += 1;
        if self.failures > 1 {
            self.gives_up();
            return false;
        }
        self.news.splice(0..0, news);
        self.words_since = Some(Instant::now());
        true
    }

    /// Nothing comes of what was said last.
    fn gives_up(&mut self) {
        self.news.clear();
        self.told.clear();
        (self.words_since, self.since, self.goes_on) = (None, None, false);
        (self.failures, self.rests) = (0, true);
    }
}

type Opening = Pin<Box<dyn Future<Output = Result<Connection, Failure>> + Send>>;

enum Line {
    Closed,
    Opening(Opening),
    Open(Connection),
}

impl Line {
    /// The next event. A line that is opening is open with `None`.
    async fn next(&mut self) -> Result<Option<Value>, Failure> {
        match self {
            Self::Closed => std::future::pending().await,
            Self::Open(connection) => connection.next().await.map(Some),
            Self::Opening(opening) => {
                let connection = opening.await?;
                *self = Self::Open(connection);
                Ok(None)
            }
        }
    }
}

struct Verdict {
    number: u64,
    text: String,
    until: Instant,
}

struct Thinking {
    service: Service,
    payer: Payer,
    events: UnboundedSender<Event>,
    line: Line,
    talk: Talk,
    /// Questions that no connection has taken yet, and those under way by
    /// their lanes.
    questions: Vec<(u64, Question)>,
    verdicts: HashMap<String, Verdict>,
    /// Lanes on which an answer is still to come that nobody waits for any
    /// more. The next question must not take it for its own.
    late: HashSet<String>,
    /// What is being looked up, and the places for that.
    searches: JoinSet<()>,
    looks: HashMap<u64, AbortHandle>,
    places: Arc<Semaphore>,
    judges: Judges,
    apart: JoinSet<()>,
}

/// Connections for verdicts alone, where the service knows no lanes, and those
/// that are free.
#[derive(Clone, Default)]
struct Judges(Arc<Mutex<Vec<Connection>>>);

impl Judges {
    fn take(&self) -> Option<Connection> {
        self.0.lock().ok()?.pop()
    }

    fn give(&self, connection: Connection) {
        if let Ok(mut free) = self.0.lock() {
            free.push(connection);
        }
    }

    async fn judge(&self, service: &Service, payer: &Payer, request: &Value) -> Option<Value> {
        // One that was free for long may have ended meanwhile.
        while let Some(mut free) = self.take() {
            if let Ok(answer) = judged_on(&mut free, request).await {
                self.give(free);
                return answer;
            }
        }
        let mut connection = payer.connect(service).await.ok()?;
        let answer = judged_on(&mut connection, request).await.ok()?;
        self.give(connection);
        answer
    }
}

/// The error says that the connection has ended.
async fn judged_on(connection: &mut Connection, request: &Value) -> Result<Option<Value>, Failure> {
    connection.send(request);
    let mut text = String::new();
    loop {
        let event = connection.next().await?;
        match event["type"].as_str() {
            Some("response.output_text.done") => {
                text = event["text"].as_str().unwrap_or_default().to_owned();
            }
            Some("response.completed") => return Ok(serde_json::from_str(&text).ok()),
            Some("response.failed" | "response.incomplete") => return Ok(None),
            Some("error") => return Err(Failure::Unreachable),
            _ => {}
        }
    }
}

impl Thinking {
    fn tell(&self, event: Event) {
        let _ = self.events.send(event);
    }

    fn open(&mut self) {
        if matches!(self.line, Line::Closed) {
            let (service, payer) = (self.service.clone(), self.payer.clone());
            if payer.is_plan() {
                // The first verdict shall not wait for a connection.
                let (judges, payer) = (self.judges.clone(), payer.clone());
                let service = service.clone().used_for(Item::Checks);
                self.apart.spawn(async move {
                    if judges.0.lock().is_ok_and(|free| !free.is_empty()) {
                        return;
                    }
                    if let Ok(judge) = payer.connect(&service).await {
                        judges.give(judge);
                    }
                });
            }
            self.line = Line::Opening(Box::pin(async move { payer.connect(&service).await }));
        }
    }

    async fn run(mut self, mut orders: UnboundedReceiver<Order>) {
        self.open();
        let payer = self.payer.clone();
        let is_over = payer.is_over();
        tokio::pin!(is_over);
        loop {
            if self.talk.due().is_some() || !self.questions.is_empty() {
                self.open();
            }
            self.send();
            let talk = &mut self.talk;
            let is_done = talk.response.is_none() && talk.open.is_empty();
            if is_done && talk.due().is_none() && !std::mem::replace(&mut talk.rests, true) {
                let said = talk.said;
                self.tell(Event::Answered(said));
                self.tell(Event::Rests);
            }
            let is_open = matches!(self.line, Line::Open(_));
            let due = self.talk.due().filter(|_| is_open);
            let silent = self.talk.response.as_ref().map(|it| it.since + SILENT);
            let verdict = self.verdicts.values().map(|it| it.until).min();
            let wakes = [silent, verdict, due].into_iter().flatten().min();
            let far = Instant::now() + Duration::from_secs(3600);
            tokio::select! {
                order = orders.recv() => match order {
                    Some(order) => self.obey(order),
                    None => return,
                },
                event = self.line.next() => match event {
                    Ok(None) => {
                        let first = self.talk.first_look();
                        if let (Line::Open(connection), Some(first)) = (&self.line, first) {
                            connection.send(&first);
                        }
                    }
                    Ok(Some(event)) => self.hear(&event),
                    Err(failure) => {
                        let was_opening = matches!(self.line, Line::Opening(_));
                        self.line = Line::Closed;
                        self.lost(failure, was_opening);
                    }
                },
                () = sleep_until(wakes.unwrap_or(far)) => self.look_at_the_time(),
                // Whatever is under way was not for them to pay any more.
                () = &mut is_over => {
                    self.line = Line::Closed;
                    self.lost(Failure::SignedOut, false);
                    return;
                }
            }
        }
    }

    /// The same where each verdict needs a connection of its own.
    fn judge_apart(&mut self) {
        for (number, question) in self.questions.drain(..) {
            let service = self.service.clone().used_for(Item::Checks);
            let (payer, judges) = (self.payer.clone(), self.judges.clone());
            let request = judging(None, &question, self.talk.setup.tier());
            let events = self.events.clone();
            while self.apart.try_join_next().is_some() {}
            self.apart.spawn(async move {
                let judging = judges.judge(&service, &payer, &request);
                let verdict = tokio::time::timeout(VERDICT, judging).await;
                let _ = events.send(Event::Verdict(number, verdict.ok().flatten()));
            });
        }
    }

    /// Whatever can go out now.
    fn send(&mut self) {
        if self.payer.is_plan() {
            self.judge_apart();
        }
        let Line::Open(connection) = &self.line else {
            return;
        };
        for (number, question) in self.questions.drain(..) {
            let mut lanes = (0..MOST_VERDICTS).map(|lane| format!("verdict-{lane}"));
            let is_free =
                |lane: &String| !self.verdicts.contains_key(lane) && !self.late.contains(lane);
            let Some(lane) = lanes.find(is_free) else {
                let _ = self.events.send(Event::Verdict(number, None));
                continue;
            };
            connection.send(&judging(Some(&lane), &question, self.talk.setup.tier()));
            let verdict = Verdict {
                number,
                text: String::new(),
                until: Instant::now() + VERDICT,
            };
            self.verdicts.insert(lane, verdict);
        }
        if let Some(request) = self.talk.respond() {
            connection.send(&request);
        }
    }

    fn obey(&mut self, order: Order) {
        self.talk.orders += 1;
        match order {
            Order::Prepare => self.open(),
            Order::See(facts) => self.talk.sees(facts),
            Order::Say {
                facts,
                words,
                undone,
            } => {
                self.talk.sees(facts);
                for call in undone {
                    self.talk.answer(&call, OVERTAKEN.into(), Then::Rests);
                }
                self.talk.say(&words);
            }
            Order::Tell {
                facts,
                news,
                goes_on,
            } => {
                self.talk.sees(facts);
                self.talk.tell(&news, goes_on);
            }
            Order::Result {
                id,
                facts,
                result,
                then,
            } => {
                self.talk.sees(facts);
                self.talk.answer(&id, result, then);
            }
            Order::Judge(number, question) => self.questions.push((number, question)),
            Order::Search(number, search) => self.search(number, search),
            Order::Leave(number) => {
                if let Some(search) = self.looks.remove(&number) {
                    search.abort();
                }
            }
            Order::Stop => {
                self.searches.abort_all();
                self.looks.clear();
                self.talk.stop();
            }
        }
    }

    /// On a connection of its own: the service searches on none that has had
    /// calls of an application before.
    fn search(&mut self, number: u64, search: Search) {
        while self.searches.try_join_next().is_some() {}
        self.looks.retain(|_, search| !search.is_finished());
        let service = self.service.clone().used_for(Item::Search);
        let payer = self.payer.clone();
        let (events, places) = (self.events.clone(), self.places.clone());
        let search = self.searches.spawn(async move {
            let _place = places.acquire().await;
            let looking = look_up(&service, &payer, &search);
            let found = tokio::time::timeout(SEARCH, looking).await;
            let _ = events.send(Event::Found(number, found.ok().flatten()));
        });
        self.looks.insert(number, search);
    }

    fn look_at_the_time(&mut self) {
        let now = Instant::now();
        let late = self.verdicts.iter().filter(|(_, it)| it.until <= now);
        let late: Vec<_> = late.map(|(lane, _)| lane.clone()).collect();
        for lane in late {
            self.judged(&lane, None);
            self.late.insert(lane);
        }
        let response = self.talk.response.as_ref();
        if response.is_some_and(|response| response.since + SILENT <= now) {
            // Whatever still comes of it is not for the next one.
            self.line = Line::Closed;
            self.lost(Failure::Silent, false);
        }
    }

    fn judged(&mut self, lane: &str, answer: Option<Value>) {
        if let Some(verdict) = self.verdicts.remove(lane) {
            self.tell(Event::Verdict(verdict.number, answer));
        }
    }

    /// The connection has gone, or the service has failed at the response.
    fn lost(&mut self, failure: Failure, was_opening: bool) {
        if matches!(self.line, Line::Closed) {
            let lanes: Vec<_> = self.verdicts.keys().cloned().collect();
            lanes.iter().for_each(|lane| self.judged(lane, None));
            self.late.clear();
            for (number, _) in std::mem::take(&mut self.questions) {
                self.tell(Event::Verdict(number, None));
            }
        }
        let is_final = failure.is_about_the_key() || failure == Failure::Limit;
        let has_words = self.talk.due().is_some();
        let is_told = match was_opening {
            // The next words would only wait for the same.
            true => {
                self.talk.previous = None;
                has_words || is_final
            }
            false => {
                self.talk.failures += usize::from(is_final && self.talk.response.is_some());
                !self.talk.again()
            }
        };
        if is_told {
            self.talk.gives_up();
            self.tell(Event::Failed(failure));
        }
    }

    fn hear(&mut self, event: &Value) {
        let kind = event["type"].as_str().unwrap_or_default();
        let lane = event["stream_id"].as_str().unwrap_or(LANE);
        if lane != LANE {
            return self.hear_verdict(lane, kind, event);
        }
        if let Some(response) = &mut self.talk.response {
            response.since = Instant::now();
        }
        match kind {
            "response.output_item.done" => self.hear_item(&event["item"]),
            "response.completed" | "response.incomplete" => {
                let response = &event["response"];
                let id = response["id"].as_str().map(str::to_owned);
                let read = response["usage"]["input_tokens"].as_u64();
                self.talk.is_long = read.is_some_and(|read| read > LONG);
                let response = self.talk.response.as_ref();
                let is_first_look = response.is_some_and(|response| response.is_first_look);
                if kind == "response.incomplete" && !is_first_look {
                    // The call that matters may be the one that is missing.
                    return self.lost(Failure::Other(CUT_OFF.into()), false);
                }
                let answered = response.map(|response| response.heard);
                self.talk.finish(id);
                if let Some(answered) = answered {
                    self.tell(Event::Answered(answered));
                }
            }
            "response.failed" | "error" => {
                let error = match kind {
                    "error" => &event["error"],
                    _ => &event["response"]["error"],
                };
                let Line::Open(connection) = &self.line else {
                    return;
                };
                let failure = connection.failure(error);
                // It ends every connection after an hour.
                let is_over = |code| error["code"] == code;
                if is_over("websocket_connection_limit_reached") || is_over("token_expired") {
                    self.line = Line::Closed;
                }
                self.lost(failure, false);
            }
            _ => {}
        }
    }

    fn hear_item(&mut self, item: &Value) {
        let text = |field: &str| item[field].as_str().unwrap_or_default().to_owned();
        let Some(response) = &mut self.talk.response else {
            return;
        };
        match item["type"].as_str() {
            Some("function_call") => {
                let (id, name) = (text("call_id"), text("name"));
                response.calls.push(json!({
                    "type": "function_call", "call_id": id, "name": name,
                    "arguments": item["arguments"],
                }));
                if response.is_stopped {
                    self.talk.results.push(result(&id, STOPPED));
                    return;
                }
                let (heard, knew) = (response.heard, response.knew);
                self.talk.open.insert(id.clone(), name.clone());
                self.tell(Event::Call(Call {
                    id,
                    name,
                    arguments: serde_json::from_str(&text("arguments")).unwrap_or_default(),
                    heard,
                    knew,
                }));
            }
            Some("message") => {
                let parts = item["content"].as_array().into_iter().flatten();
                let said: String = parts.filter_map(|part| part["text"].as_str()).collect();
                let said = said.trim().to_owned();
                if !said.is_empty() {
                    let message = json!({"role": "assistant", "content": said});
                    response.calls.push(message);
                    if !response.is_stopped {
                        self.tell(Event::Said(said));
                    }
                }
            }
            _ => {}
        }
    }

    fn hear_verdict(&mut self, lane: &str, kind: &str, event: &Value) {
        if self.late.contains(lane) {
            let ends = [
                "response.completed",
                "response.failed",
                "response.incomplete",
                "error",
            ];
            if ends.contains(&kind) {
                self.late.remove(lane);
            }
            return;
        }
        match kind {
            "response.output_text.done" => {
                if let Some(verdict) = self.verdicts.get_mut(lane) {
                    verdict.text = event["text"].as_str().unwrap_or_default().to_owned();
                }
            }
            "response.completed" => {
                let verdict = self.verdicts.get(lane);
                let answer = verdict.and_then(|it| serde_json::from_str(&it.text).ok());
                self.judged(lane, answer);
            }
            "response.failed" | "response.incomplete" | "error" => self.judged(lane, None),
            _ => {}
        }
    }
}

fn judging(lane: Option<&str>, question: &Question, tier: &str) -> Value {
    let mut request = json!({
        "type": "response.create",
        "model": MODEL,
        "store": false,
        "service_tier": tier,
        "reasoning": {"effort": "none"},
        "instructions": question.rules,
        "text": {"format": {
            "type": "json_schema", "name": "verdict", "strict": true, "schema": question.form,
        }},
        "input": [{"role": "user", "content": question.text}],
    });
    if let Some(lane) = lane {
        request["stream_id"] = json!(lane);
    }
    request
}

async fn look_up(service: &Service, payer: &Payer, search: &Search) -> Option<Found> {
    let mut connection = payer.connect(service).await.ok()?;
    let mut request = searching(search);
    if let Some(request) = request.as_object_mut().filter(|_| payer.is_plan()) {
        // It refuses a request with a limit.
        request.remove("max_tool_calls");
        request.remove("max_output_tokens");
    }
    connection.send(&request);
    // With a plan the last event has none of them.
    let mut items = Vec::new();
    loop {
        let mut event = connection.next().await.ok()?;
        match event["type"].as_str() {
            Some("response.output_item.done") => items.push(event["item"].take()),
            Some("response.completed") => return found(&items),
            Some("response.failed" | "response.incomplete" | "error") => return None,
            _ => {}
        }
    }
}

fn searching(search: &Search) -> Value {
    json!({
        "type": "response.create",
        "model": MODEL,
        "store": false,
        // Half the price, and no slower for this.
        "service_tier": "default",
        "reasoning": {"effort": "low"},
        "instructions": search.rules,
        "tools": [{"type": "web_search", "search_context_size": "low"}],
        "max_tool_calls": MOST_LOOKS,
        "max_output_tokens": 2000,
        "input": [{"role": "user", "content": search.text}],
    })
}

/// The answer of a search, and the pages that it names. None where the model
/// has answered without one, from what it remembers.
fn found(items: &[Value]) -> Option<Found> {
    let is_look = |item: &Value| item["type"] == "web_search_call" && item["status"] != "failed";
    if !items.iter().any(is_look) {
        return None;
    }
    let messages = items.iter().filter(|item| item["type"] == "message");
    let parts = messages.flat_map(|item| item["content"].as_array().into_iter().flatten());
    let (mut text, mut links) = (String::new(), Vec::<String>::new());
    for part in parts {
        text += part["text"].as_str().unwrap_or_default();
        let named = part["annotations"].as_array().into_iter().flatten();
        for link in named.filter_map(|it| it["url"].as_str()) {
            let link = without_mark(link);
            if !links.contains(&link) {
                links.push(link);
            }
        }
    }
    let text = without_links(text.trim());
    (!text.is_empty()).then_some(Found { text, links })
}

/// The service marks the addresses that it gives.
fn without_mark(link: &str) -> String {
    let mark = "utm_source=openai";
    let link = link.replace(&format!("?{mark}&"), "?");
    let link = link.replace(&format!("&{mark}"), "");
    link.replace(&format!("?{mark}"), "")
}

/// A text in which links are their names alone.
fn without_links(text: &str) -> String {
    let (mut plain, mut rest) = (String::new(), text);
    while let Some(at) = rest.find('[') {
        let name = rest[at + 1..].split_once("](http");
        let name = name.filter(|(name, _)| !name.contains(['[', ']', '\n']));
        let Some((name, (_, behind))) = name.and_then(|(n, it)| Some((n, it.split_once(')')?)))
        else {
            plain += &rest[..=at];
            rest = &rest[at + 1..];
            continue;
        };
        plain += &rest[..at];
        plain += name;
        rest = behind;
    }
    plain + rest
}

#[cfg(test)]
mod tests;
