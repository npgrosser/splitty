//! What the service has cost, as an estimate: it reports how much of it was
//! used, and no price. So the use is kept, by day and by what it was for, and
//! the prices are in here with the day from which they hold. Nothing that was
//! said, written or found is part of it. The file is on the computer that the
//! application runs on.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::io::Read as _;
use std::path::{Path, PathBuf};

const FILE_NAME: &str = "voice-costs.json";
const MAX_BYTES: u64 = 8 * 1024 * 1024;

/// What something was used for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Item {
    Dictation,
    /// The assistant writes down what is said.
    Listening,
    /// It understands that, and acts.
    Tasks,
    /// A second model judges what it wants to do.
    Checks,
    Search,
}

impl Item {
    pub const ALL: [Self; 5] = [
        Self::Dictation,
        Self::Listening,
        Self::Tasks,
        Self::Checks,
        Self::Search,
    ];
}

/// So much of a model. All tokens that are read are in `input`, also those that
/// cost less or more.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Amount {
    /// How many requests, or pieces of sound.
    pub count: u64,
    pub input: u64,
    pub cached: u64,
    /// Kept by the service for the next requests, for a short or a long time.
    pub kept: u64,
    pub kept_long: u64,
    pub output: u64,
    pub searches: u64,
    pub seconds: f64,
}

impl Amount {
    fn add(&mut self, more: &Self) {
        self.count += more.count;
        self.input += more.input;
        self.cached += more.cached;
        self.kept += more.kept;
        self.kept_long += more.kept_long;
        self.output += more.output;
        self.searches += more.searches;
        self.seconds += more.seconds;
    }
}

/// What the service says that one request has used.
#[derive(Clone, Debug, PartialEq)]
pub struct Usage {
    pub item: Item,
    pub model: String,
    pub tier: String,
    pub amount: Amount,
}

impl Usage {
    /// What an event of the service says of it. `model` is the one that writes
    /// down what is said, which those events do not name.
    pub(crate) fn of(event: &Value, item: Item, model: &str) -> Option<Self> {
        let response = &event["response"];
        let number = |value: &Value| value.as_u64().unwrap_or_default();
        let count = 1;
        if let Some(seconds) = event["usage"]["seconds"].as_f64() {
            return Some(Self {
                item,
                model: model.into(),
                tier: String::new(),
                amount: Amount {
                    count,
                    seconds,
                    ..Amount::default()
                },
            });
        }
        let usage = response["usage"].as_object()?;
        let read = &response["usage"]["input_tokens_details"];
        let kept = &read["cache_write_tokens_details"];
        let is_judge = event["stream_id"]
            .as_str()
            .is_some_and(|lane| lane.starts_with("verdict"));
        Some(Self {
            item: if is_judge { Item::Checks } else { item },
            model: response["model"].as_str()?.to_owned(),
            tier: response["service_tier"].as_str().unwrap_or_default().into(),
            amount: Amount {
                count,
                input: number(usage.get("input_tokens")?),
                cached: number(&read["cached_tokens"]),
                kept: number(&kept["ttl_30m_tokens"]),
                kept_long: number(&kept["ttl_12h_tokens"]),
                output: number(usage.get("output_tokens")?),
                searches: number(&response["tool_usage"]["web_search"]["num_requests"]),
                seconds: 0.,
            },
        })
    }
}

/// Dollars for a million tokens, a search and a minute.
struct Price {
    model: &'static str,
    /// The tiers that it is for. None for those that have no tier.
    tiers: &'static [&'static str],
    /// The first day on which it held, or was looked up. Days before the first
    /// price are counted with that one.
    from: &'static str,
    input: f64,
    cached: f64,
    kept: f64,
    kept_long: f64,
    output: f64,
    search: f64,
    minute: f64,
}

/// The day on which the prices were last compared with those of the service.
pub const PRICES_OF: &str = "2027-01-01";

/// The tier of what the plan of the user pays for. Nobody bills that.
pub const PLAN: &str = "plan";

const FREE: Price = Price {
    model: "",
    tiers: &[],
    from: PRICES_OF,
    input: 0.,
    cached: 0.,
    kept: 0.,
    kept_long: 0.,
    output: 0.,
    search: 0.01,
    minute: 0.,
};

/// A new price is a new line with its day, below the one it replaces. That also
/// puts days right that were counted before it was known here.
const PRICES: [Price; 3] = [
    Price {
        model: "gpt-6.1-terra",
        tiers: &["fast", "priority"],
        input: 2.,
        cached: 0.1,
        kept: 2.5,
        kept_long: 5.,
        output: 10.,
        ..FREE
    },
    Price {
        model: "gpt-6.1-terra",
        tiers: &["default", "standard"],
        input: 1.,
        cached: 0.05,
        kept: 1.25,
        kept_long: 2.5,
        output: 5.,
        ..FREE
    },
    Price {
        model: "gpt-live-transcribe",
        tiers: &[""],
        minute: 0.017,
        ..FREE
    },
];

/// None where nobody knows a price.
fn dollars(row: &Row, day: &str) -> Option<f64> {
    let is_its =
        |price: &&Price| price.model == row.model && price.tiers.contains(&row.tier.as_str());
    let mut prices = PRICES.iter().filter(is_its);
    let first = prices.clone().next();
    let price = prices.rfind(|price| price.from <= day).or(first)?;
    let it = &row.amount;
    let apart = it.cached + it.kept + it.kept_long;
    let tokens = [
        (it.input.saturating_sub(apart), price.input),
        (it.cached, price.cached),
        (it.kept, price.kept),
        (it.kept_long, price.kept_long),
        (it.output, price.output),
    ];
    let tokens: f64 = tokens.iter().map(|(n, price)| *n as f64 * price).sum();
    Some(tokens / 1e6 + it.searches as f64 * price.search + it.seconds / 60. * price.minute)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Row {
    item: Item,
    model: String,
    #[serde(default)]
    tier: String,
    #[serde(flatten)]
    amount: Amount,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Days {
    /// By their dates, such as `2027-01-31`.
    days: BTreeMap<String, Vec<Row>>,
}

impl Days {
    fn add(&mut self, day: &str, usage: &Usage) {
        let rows = self.days.entry(day.to_owned()).or_default();
        let is_same = |row: &&mut Row| {
            (row.item, &row.model, &row.tier) == (usage.item, &usage.model, &usage.tier)
        };
        match rows.iter_mut().find(is_same) {
            Some(row) => row.amount.add(&usage.amount),
            None => rows.push(Row {
                item: usage.item,
                model: usage.model.clone(),
                tier: usage.tier.clone(),
                amount: usage.amount,
            }),
        }
    }
}

/// What something has cost in some time.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Cost {
    pub dollars: f64,
    /// There is more, for which no price is known.
    pub is_more: bool,
}

/// The file and what it holds. Other applications of this user add to the same
/// one, so each change is made to what is in it by then.
#[derive(Debug)]
pub struct CostFile {
    path: PathBuf,
    all: Days,
    problem: Option<String>,
    /// What could not be written yet.
    left: Vec<(String, Usage)>,
    /// Why the last change is not in the file.
    unwritten: Option<String>,
}

impl CostFile {
    /// Beside the settings of speech.
    pub fn beside(settings: &Path) -> Self {
        Self::open(settings.with_file_name(FILE_NAME))
    }

    /// An unreadable file says why, and stays as it is until the user clears it.
    pub fn open(path: PathBuf) -> Self {
        let mut file = Self {
            path,
            all: Days::default(),
            problem: None,
            left: Vec::new(),
            unwritten: None,
        };
        file.read_again();
        file
    }

    /// What others have added or cleared meanwhile.
    pub fn read_again(&mut self) {
        (self.all, self.problem) = match read(&self.path) {
            Ok(all) => (all, None),
            Err(problem) => (Days::default(), Some(problem)),
        };
        for (day, usage) in &self.left {
            self.all.add(day, usage);
        }
    }

    pub fn problem(&self) -> Option<&str> {
        self.problem.as_deref()
    }

    pub fn unwritten(&self) -> Option<&str> {
        self.unwritten.as_deref()
    }

    pub fn is_empty(&self) -> bool {
        self.all.days.is_empty()
    }

    /// `day` is the date of the user, such as `2027-01-31`. What cannot be
    /// written goes out with the next.
    pub fn add(&mut self, day: &str, usage: &Usage) {
        if self.problem.is_some() {
            return;
        }
        self.left.push((day.to_owned(), usage.clone()));
        let written = self.locked(|file| {
            file.read_again();
            match &file.problem {
                Some(problem) => Err(std::io::Error::other(problem.clone())),
                None => file.write(),
            }
        });
        match written {
            Ok(()) => {
                self.left.clear();
                self.unwritten = None;
            }
            Err(error) => self.unwritten = Some(format!("The costs were not saved: {error}")),
        }
    }

    pub fn clear(&mut self) -> std::io::Result<()> {
        self.locked(|file| {
            (file.all, file.problem, file.unwritten) = (Days::default(), None, None);
            file.left.clear();
            file.write()
        })
    }

    /// Nobody else changes the file meanwhile.
    fn locked<T>(
        &mut self,
        change: impl FnOnce(&mut Self) -> std::io::Result<T>,
    ) -> std::io::Result<T> {
        let path = self.path.clone();
        splitty_core::config::with_lock(&path, || change(self))
    }

    fn write(&self) -> std::io::Result<()> {
        let text = serde_json::to_string_pretty(&self.all)? + "\n";
        splitty_core::config::write_private_file(&self.path, text.as_bytes())
    }

    /// What it has cost on the days whose dates begin like this.
    pub fn cost(&self, item: Item, date: &str) -> Cost {
        let mut cost = Cost::default();
        for (day, row) in self.rows(item, date).filter(|(_, row)| row.tier != PLAN) {
            match dollars(row, day) {
                Some(dollars) => cost.dollars += dollars,
                None => cost.is_more = true,
            }
        }
        cost
    }

    /// How many requests the plan of the user has paid for on these days. The
    /// service does not say what they take from it.
    pub fn on_plan(&self, item: Item, date: &str) -> u64 {
        let rows = self.rows(item, date).filter(|(_, row)| row.tier == PLAN);
        rows.map(|(_, row)| row.amount.count).sum()
    }

    fn rows<'a>(&'a self, item: Item, date: &'a str) -> impl Iterator<Item = (&'a str, &'a Row)> {
        let days = self.all.days.iter();
        let days = days.filter(move |(day, _)| day.starts_with(date));
        let rows = days.flat_map(|(day, rows)| rows.iter().map(move |row| (day.as_str(), row)));
        rows.filter(move |(_, row)| row.item == item)
    }
}

fn read(path: &Path) -> Result<Days, String> {
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Days::default()),
        Err(error) => return Err(format!("The costs so far cannot be read: {error}")),
    };
    let mut text = String::new();
    file.take(MAX_BYTES)
        .read_to_string(&mut text)
        .map_err(|error| format!("The costs so far cannot be read: {error}"))?;
    serde_json::from_str(&text).map_err(|error| format!("The costs so far are not valid: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn answer(lane: &str, tier: &str) -> Value {
        json!({"type": "response.completed", "stream_id": lane, "response": {
            "model": "gpt-6.1-terra", "service_tier": tier,
            "usage": {
                "input_tokens": 1_000_000, "output_tokens": 100_000,
                "input_tokens_details": {"cached_tokens": 400_000, "cache_write_tokens_details":
                    {"ttl_30m_tokens": 100_000, "ttl_12h_tokens": 0}},
            },
            "tool_usage": {"web_search": {"num_requests": 2}},
        }})
    }

    fn close(cost: Cost, dollars: f64) -> bool {
        (cost.dollars - dollars).abs() < 1e-9 && !cost.is_more
    }

    #[test]
    fn what_the_service_reports_is_added_up_by_day_and_purpose() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("splitty").join(FILE_NAME);
        let mut file = CostFile::open(path.clone());
        assert!(file.is_empty());
        let task = Usage::of(&answer("mind", "fast"), Item::Tasks, "").unwrap();
        let check = Usage::of(&answer("verdict-1", "fast"), Item::Tasks, "").unwrap();
        assert_eq!((task.item, check.item), (Item::Tasks, Item::Checks));
        let search = Usage::of(&answer("", "default"), Item::Search, "").unwrap();
        let sound = json!({"transcript": "secret", "usage": {"type": "duration", "seconds": 30}});
        let said = Usage::of(&sound, Item::Dictation, "gpt-live-transcribe").unwrap();
        for (day, usage) in [
            ("2026-12-31", &task),
            ("2027-01-01", &task),
            ("2027-01-02", &search),
            ("2027-01-02", &said),
            ("2027-01-02", &said),
        ] {
            file.add(day, usage);
        }
        let file = CostFile::open(path.clone());
        // 0.5 M as usual, 0.4 M cached, 0.1 M kept, 0.1 M written, two searches.
        let fast = 1. + 0.04 + 0.25 + 1. + 0.02;
        assert!(close(file.cost(Item::Tasks, "2027-01-01"), fast));
        assert!(close(file.cost(Item::Tasks, "2027-01"), fast));
        assert!(close(file.cost(Item::Tasks, ""), 2. * fast));
        let slow = (fast - 0.02) / 2. + 0.02;
        assert!(close(file.cost(Item::Search, "2027"), slow));
        assert!(close(file.cost(Item::Dictation, ""), 0.017));
        assert!(close(file.cost(Item::Checks, ""), 0.));
        let text = std::fs::read_to_string(path).unwrap();
        assert!(!text.contains("secret"), "{text}");
    }

    #[test]
    fn what_a_plan_pays_for_is_counted_and_costs_nothing() {
        let directory = tempfile::tempdir().unwrap();
        let mut file = CostFile::open(directory.path().join(FILE_NAME));
        let by_key = Usage::of(&answer("mind", "default"), Item::Tasks, "").unwrap();
        let by_plan = Usage {
            tier: PLAN.into(),
            ..by_key.clone()
        };
        for day in ["2027-01-01", "2027-01-01", "2027-01-02"] {
            file.add(day, &by_plan);
        }
        assert!(close(file.cost(Item::Tasks, ""), 0.));
        let counts = ["2027-01-01", "2027-01", ""].map(|date| file.on_plan(Item::Tasks, date));
        assert_eq!(counts, [2, 3, 3]);
        assert_eq!(file.on_plan(Item::Checks, ""), 0);
        file.add("2027-01-01", &by_key);
        assert!(file.cost(Item::Tasks, "").dollars > 0.);
        assert_eq!(file.on_plan(Item::Tasks, ""), 3);
    }

    #[test]
    fn two_applications_add_to_one_file_and_cleared_costs_stay_away() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(FILE_NAME);
        let (mut one, mut other) = (CostFile::open(path.clone()), CostFile::open(path.clone()));
        let usage = Usage::of(&answer("mind", "fast"), Item::Tasks, "").unwrap();
        let count = |file: &CostFile| {
            let rows = file.all.days.values().flatten();
            rows.map(|row| row.amount.count).sum::<u64>()
        };
        one.add("2027-01-01", &usage);
        other.add("2027-01-01", &usage);
        one.add("2027-01-02", &usage);
        assert_eq!(count(&CostFile::open(path.clone())), 3);
        one.clear().unwrap();
        other.add("2027-01-02", &usage);
        assert_eq!((count(&other), count(&CostFile::open(path))), (1, 1));
        one.read_again();
        assert_eq!(count(&one), 1);
        // One that holds the file for long stops nobody, and nothing is lost.
        let held = std::fs::File::open(one.path.with_extension("lock")).unwrap();
        held.lock().unwrap();
        one.add("2027-01-03", &usage);
        assert!(one.unwritten().is_some() && count(&one) == 1);
        drop(held);
        one.add("2027-01-03", &usage);
        assert!(one.unwritten().is_none() && count(&one) == 3);
    }

    #[test]
    fn a_model_without_a_price_says_so() {
        let directory = tempfile::tempdir().unwrap();
        let mut file = CostFile::open(directory.path().join(FILE_NAME));
        let mut event = answer("mind", "fast");
        event["response"]["model"] = "gpt-9".into();
        let usage = Usage::of(&event, Item::Tasks, "").unwrap();
        file.add("2027-01-01", &usage);
        let cost = file.cost(Item::Tasks, "");
        assert!(cost.is_more && cost.dollars == 0.);
    }

    #[test]
    fn events_without_a_use_count_nothing_and_an_unreadable_file_stays() {
        for event in [
            json!({"type": "response.created", "response": {"model": "a", "usage": null}}),
            json!({"type": "session.updated"}),
        ] {
            assert_eq!(Usage::of(&event, Item::Tasks, ""), None);
        }
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(FILE_NAME);
        std::fs::write(&path, "{").unwrap();
        let mut file = CostFile::open(path.clone());
        assert!(file.problem().is_some());
        let usage = Usage::of(&answer("mind", "fast"), Item::Tasks, "").unwrap();
        file.add("2027-01-01", &usage);
        assert_eq!(std::fs::read(&path).unwrap(), b"{");
        file.clear().unwrap();
        file.add("2027-01-01", &usage);
        assert!(!CostFile::open(path).is_empty());
    }
}
