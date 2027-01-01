//! What the assistant is working on. The model names a goal with each of its
//! calls, and a goal stays until it has an end.
use std::fmt::Write as _;

/// How a goal has ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Reached,
    Failed,
    Stopped,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Works,
    /// Something has to end first, such as a program.
    Waits,
    /// The user has to say something.
    Asks,
    Over(Outcome),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Goal {
    pub title: String,
    pub stage: Stage,
    /// The question, the answer, or why it has failed.
    pub said: Option<String>,
    /// How often the model was reminded of it.
    reminders: usize,
    /// So much the user has said since this asked something.
    heard: usize,
    /// One of that can be the answer to it, and to nothing else.
    is_answered: bool,
    /// The number of what it has told the user with its end.
    told: Option<usize>,
    /// The addresses of the pages that were looked up for it.
    links: Vec<String>,
}

/// What the user was told with the end of a goal: an answer, or why nothing
/// came of it. It outlasts the goal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Told {
    /// They are counted from one, and a later one has a higher number.
    pub number: usize,
    /// What it is the answer to. Empty where nobody knows.
    pub title: String,
    pub text: String,
    pub outcome: Outcome,
    /// The pages that it was found on.
    pub links: Vec<String>,
}

/// The model may rest so often before the end of a goal. Then it has failed.
const MOST_REMINDERS: usize = 2;
/// Whoever has said so much since a question has come back to it, or does not
/// want to.
const MOST_HEARD: usize = 5;
/// More goals than anybody has at once.
const MOST: usize = 12;
/// More than anybody looks through.
const MOST_TOLD: usize = 100;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Goals {
    goals: Vec<Goal>,
    /// The oldest one comes first.
    told: Vec<Told>,
    /// How often the user was told something.
    count: usize,
}

/// Whether two titles mean the same, however they are written.
pub fn is_same(a: &str, b: &str) -> bool {
    let plain = |text: &str| -> String {
        let letters = text.chars().filter(|c| c.is_alphanumeric());
        letters.flat_map(char::to_lowercase).collect()
    };
    plain(a) == plain(b)
}

/// Whether a text of the model wants an answer.
pub fn asks_something(text: &str) -> bool {
    text.contains(['?', '？', '؟'])
}

/// Whether one of these is this title.
pub fn is_among(titles: &[String], title: &str) -> bool {
    titles.iter().any(|other| is_same(other, title))
}

impl Goals {
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &Goal> {
        self.goals.iter()
    }

    /// No goal is left. What the user was told stays.
    pub fn ended(mut self) -> Self {
        self.goals.clear();
        self
    }

    /// What the user was told, the oldest first.
    pub fn told(&self) -> &[Told] {
        &self.told
    }

    /// The number of the last one.
    pub fn last_told(&self) -> usize {
        self.count
    }

    /// The user has read all of it.
    pub fn clear_told(&mut self) {
        self.told.clear();
    }

    /// Whether this one still waits for an answer.
    pub fn is_open_question(&self, number: usize) -> bool {
        let mut goals = self.goals.iter();
        goals.any(|goal| goal.told == Some(number) && goal.shows_question())
    }

    pub fn is_empty(&self) -> bool {
        self.goals.is_empty()
    }

    /// Whether something is still to come.
    pub fn is_open(&self) -> bool {
        self.goals.iter().any(|goal| !goal.is_over())
    }

    /// The open goal of this title, which is a new one where none has it.
    /// Without a title the only open one is meant.
    fn at(&mut self, title: &str) -> &mut Goal {
        let goals = self.goals.iter().enumerate();
        let mut open = goals.filter(|(_, goal)| !goal.is_over());
        let found = match title.is_empty() {
            true => open.next().filter(|_| open.next().is_none()),
            false => open.find(|(_, goal)| is_same(&goal.title, title)),
        };
        match found.map(|(at, _)| at) {
            Some(at) => &mut self.goals[at],
            None => self.at_new(title),
        }
    }

    fn at_new(&mut self, title: &str) -> &mut Goal {
        // Whoever comes back to a goal goes on with it.
        self.goals.retain(|goal| !is_same(&goal.title, title));
        if self.goals.len() >= MOST {
            let over = self.goals.iter().position(Goal::is_over);
            self.goals.remove(over.unwrap_or(0));
        }
        self.goals.push(Goal {
            title: title.to_owned(),
            stage: Stage::Works,
            said: None,
            reminders: 0,
            heard: 0,
            is_answered: false,
            told: None,
            links: Vec::new(),
        });
        let at = self.goals.len() - 1;
        &mut self.goals[at]
    }

    /// These pages were looked up for it. The user sees them with the answer.
    pub fn found(&mut self, title: &str, links: Vec<String>) {
        let goal = self.at(title);
        for link in links {
            if !goal.links.contains(&link) {
                goal.links.push(link);
            }
        }
    }

    /// Something happens for it. The answer is the title that it has.
    pub fn works(&mut self, title: &str) -> String {
        let goal = self.at(title);
        (goal.stage, goal.said, goal.reminders) = (Stage::Works, None, 0);
        goal.told = None;
        goal.title.clone()
    }

    pub fn waits(&mut self, title: &str) {
        self.at(title).stage = Stage::Waits;
    }

    /// Something else was done for it meanwhile, and it still waits.
    pub fn waits_on(&mut self, title: &str) {
        let mut goals = self.goals.iter_mut();
        let at_work = goals.find(|goal| goal.stage == Stage::Works && is_same(&goal.title, title));
        if let Some(goal) = at_work {
            goal.stage = Stage::Waits;
        }
    }

    pub fn asks(&mut self, title: &str, question: Option<String>) {
        let goal = self.at(title);
        (goal.stage, goal.said) = (Stage::Asks, question);
        (goal.heard, goal.is_answered, goal.reminders) = (0, false, 0);
    }

    /// Whether a question of the model is in view. Its goal goes on once the
    /// model has the answer, so words can be for it until then.
    pub fn has_question(&self) -> bool {
        self.goals.iter().any(Goal::shows_question)
    }

    /// The user has said something. That can answer a question of the model
    /// where there is only one. Of several nobody knows which one it was for.
    /// They have read what was over by then, and that goes, except for `keeps`
    /// and for a question that ended a goal and may have no answer.
    pub fn hears(&mut self, keeps: impl FnMut(&Goal) -> bool) {
        let is_only = self
            .goals
            .iter()
            .filter(|goal| goal.shows_question())
            .count()
            == 1;
        for goal in self.goals.iter_mut().filter(|goal| goal.shows_question()) {
            goal.heard += 1;
            goal.is_answered = is_only || goal.heard >= MOST_HEARD;
        }
        self.forget(keeps);
    }

    /// It has come to its end, as the window sees. What the model has said to
    /// one that is over stays, unless it was wrong that it is reached.
    pub fn ends(&mut self, title: &str, outcome: Outcome, said: &str) {
        let mut goals = self.goals.iter_mut();
        let Some(goal) = goals.find(|goal| is_same(&goal.title, title)) else {
            return;
        };
        let reached = Stage::Over(Outcome::Reached);
        if goal.is_over() && (outcome == Outcome::Reached || goal.stage != reached) {
            return;
        }
        goal.has_ended(outcome, said);
        self.tells();
    }

    /// Keep what goals say with their end. One that says something else by now
    /// was wrong before.
    fn tells(&mut self) {
        for goal in &mut self.goals {
            let (Stage::Over(outcome), Some(said)) = (goal.stage, &goal.said) else {
                continue;
            };
            let before = self.told.iter_mut().find(|it| Some(it.number) == goal.told);
            match before {
                Some(told) if told.text == *said && told.outcome == outcome => {}
                Some(told) => (told.text, told.outcome) = (said.clone(), outcome),
                None if goal.told.is_some() => {}
                None => {
                    self.count += 1;
                    goal.told = Some(self.count);
                    self.told.push(Told {
                        number: self.count,
                        title: goal.title.clone(),
                        text: said.clone(),
                        outcome,
                        links: std::mem::take(&mut goal.links),
                    });
                }
            }
        }
        let over = self.told.len().saturating_sub(MOST_TOLD);
        self.told.drain(..over);
    }

    /// The model says that a goal is over. Another title is another goal: that
    /// is the answer to something else, while this one goes on. Only a stop has
    /// to find what the user means under any title. That is the only goal for
    /// which something is still to come. `busy` are those that the window has
    /// something to do for. The answer is the title that the goal has, or what
    /// the model hears where it can be one of several.
    pub fn is_told(
        &mut self,
        title: &str,
        outcome: Outcome,
        said: &str,
        busy: &[String],
    ) -> Result<String, String> {
        let is_known = is_among(busy, title);
        let is_known = is_known || self.goals.iter().any(|goal| is_same(&goal.title, title));
        let mut title = title.to_owned();
        if outcome == Outcome::Stopped && !is_known {
            let mut left = Vec::<String>::new();
            let open = self.goals.iter().filter(|goal| !goal.is_over());
            for goal in open.map(|goal| &goal.title).chain(busy) {
                if !is_among(&left, goal) {
                    left.push(goal.clone());
                }
            }
            if left.len() > 1 {
                return Err(format!(
                    "No goal is called “{title}”, so nothing has stopped. These are open:\n- {}",
                    left.join("\n- ")
                ));
            }
            title = left.pop().unwrap_or(title);
        }
        let goal = match title.is_empty() {
            true => self.at_new(&title),
            false => self.at(&title),
        };
        goal.has_ended(outcome, said);
        let title = goal.title.clone();
        self.tells();
        Ok(title)
    }

    /// The user wants nothing of it any more.
    pub fn stop(&mut self) {
        for goal in self.goals.iter_mut().filter(|goal| !goal.is_over()) {
            (goal.stage, goal.said) = (Stage::Over(Outcome::Stopped), None);
        }
    }

    /// Nothing more comes of what the model was doing. The window says why. It
    /// goes on with those that it is busy with.
    pub fn fail(&mut self, busy: &[String]) {
        for goal in self.goals.iter_mut() {
            if goal.stage == Stage::Works && !is_among(busy, &goal.title) {
                goal.has_ended(Outcome::Failed, "");
            }
        }
    }

    /// The model rests. What it has to hear if a goal has no end yet. It may
    /// have gone on under another title with the answer to a question, and
    /// nobody else can tell. So it hears of that once.
    pub fn remind(&mut self) -> Option<String> {
        let mut text = String::new();
        for goal in self.goals.iter_mut() {
            let is_asked = goal.is_question() && goal.is_answered && goal.reminders == 0;
            if goal.stage != Stage::Works && !is_asked {
                continue;
            }
            goal.reminders += 1;
            if is_asked {
                let question = goal.said.as_deref().unwrap_or_default();
                let _ = write!(
                    text,
                    "\n- {}. You have asked “{question}” for it. If they have not answered that \
                     yet, leave it open and call `nothing`.",
                    goal.title
                );
            } else if goal.reminders > MOST_REMINDERS {
                goal.stage = Stage::Over(Outcome::Failed);
                goal.said = Some("It has stopped without a result.".into());
            } else {
                let _ = write!(text, "\n- {}", goal.title);
            }
        }
        self.tells();
        (!text.is_empty()).then(|| {
            format!(
                "[Splitty] These goals are still open. Look whether each is reached, go on with \
                 it, or call `done`:{text}"
            )
        })
    }

    /// Forget those that are over. `keeps` are those that still say something.
    pub fn forget(&mut self, mut keeps: impl FnMut(&Goal) -> bool) {
        let is_open = |goal: &Goal| goal.shows_question() && !goal.is_answered;
        self.goals
            .retain(|goal| !goal.is_over() || is_open(goal) || keeps(goal));
    }
}

impl Goal {
    pub fn is_over(&self) -> bool {
        matches!(self.stage, Stage::Over(_))
    }

    /// The model waits for an answer. Where the window asks whether something
    /// may happen, there is no question here.
    fn is_question(&self) -> bool {
        self.stage == Stage::Asks && self.said.is_some()
    }

    /// The model can ask something with the end of a goal as well.
    fn shows_question(&self) -> bool {
        let said = self.said.as_deref().unwrap_or_default();
        self.is_question() || (self.is_over() && asks_something(said))
    }

    fn has_ended(&mut self, outcome: Outcome, said: &str) {
        self.stage = Stage::Over(outcome);
        self.said = (!said.is_empty()).then(|| said.to_owned());
        (self.heard, self.is_answered) = (0, false);
    }
}
