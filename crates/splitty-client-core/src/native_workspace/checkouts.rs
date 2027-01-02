//! Questions about the repository around a folder (`protocol::checkout`): how
//! much the branch there has changed, and what else there is to compare with.
//! They need no pane. The answer goes to the channel of the question; where
//! none comes, because the connection has ended, that channel closes.
use super::MessageType;
use crate::{Client, Event};
use splitty_core::protocol::checkout::{Answer, Choices, Question, Summary};
use std::collections::VecDeque;
use std::io;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use uuid::Uuid;

/// The service takes no more of them from a connection at once.
const AT_ONCE: usize = 2;
/// The most that wait for their turn.
const MAX_WAITING: usize = 64;
/// After this long a question counts as lost.
const TIMEOUT: Duration = Duration::from_secs(30);

/// Takes the answer, or the code of a failure.
pub type Reply<T> = mpsc::Sender<Result<T, String>>;

#[derive(Clone, Debug)]
pub enum CheckoutQuestion {
    /// How much has changed since the branch in `directory` left `base`, or the
    /// nearest main branch.
    Summary {
        directory: String,
        base: Option<String>,
        reply: Reply<Summary>,
    },
    /// The branches of the repository and its other worktrees.
    Choices {
        directory: String,
        reply: Reply<Choices>,
    },
}

impl CheckoutQuestion {
    fn is_forgotten(&self) -> bool {
        match self {
            Self::Summary { reply, .. } => reply.is_closed(),
            Self::Choices { reply, .. } => reply.is_closed(),
        }
    }

    fn fail(&self, code: &str) {
        match self {
            Self::Summary { reply, .. } => drop(reply.try_send(Err(code.into()))),
            Self::Choices { reply, .. } => drop(reply.try_send(Err(code.into()))),
        }
    }

    fn send(&self, client: &Client) -> io::Result<String> {
        let request_id = Uuid::new_v4().to_string();
        let (question, size) = match self {
            Self::Summary {
                directory, base, ..
            } => {
                let size = directory.len() + base.as_ref().map_or(0, String::len);
                let question = Question::Summary {
                    request_id: request_id.clone(),
                    directory: directory.clone(),
                    base: base.clone(),
                };
                (question, size)
            }
            Self::Choices { directory, .. } => {
                let question = Question::Choices {
                    request_id: request_id.clone(),
                    directory: directory.clone(),
                };
                (question, directory.len())
            }
        };
        if !question.is_valid() {
            return Err(crate::connection::invalid("invalid folder or branch"));
        }
        client.command(size, || serde_json::json!(question))?;
        Ok(request_id)
    }

    fn take(&self, answer: Option<Answer>) {
        match (self, answer) {
            (Self::Summary { reply, .. }, Some(Answer::Summary { summary, .. }))
                if summary.standing.is_valid() =>
            {
                drop(reply.try_send(Ok(summary)))
            }
            (Self::Choices { reply, .. }, Some(Answer::Choices { choices, .. }))
                if choices.is_valid() =>
            {
                drop(reply.try_send(Ok(choices)))
            }
            (_, Some(Answer::Failed { code, .. })) => {
                let code = code.chars().filter(|c| !c.is_control()).take(64);
                self.fail(&code.collect::<String>())
            }
            _ => self.fail("invalid"),
        }
    }
}

/// The questions of one connection.
#[derive(Default)]
pub(super) struct Checkouts {
    asked: Vec<(String, Instant, CheckoutQuestion)>,
    waiting: VecDeque<CheckoutQuestion>,
}

impl Checkouts {
    pub(super) fn ask(&mut self, client: &Client, question: CheckoutQuestion) {
        if self.waiting.len() >= MAX_WAITING {
            return question.fail("not_sent");
        }
        self.waiting.push_back(question);
        self.go_on(client);
    }

    /// Asks what waits, as far as there is room. The service can have lost an
    /// answer, so this is also due when nothing comes.
    pub(super) fn go_on(&mut self, client: &Client) {
        self.asked.retain(|(_, sent, _)| sent.elapsed() < TIMEOUT);
        while self.asked.len() < AT_ONCE {
            let Some(question) = self.waiting.pop_front() else {
                return;
            };
            if question.is_forgotten() {
                continue;
            }
            match question.send(client) {
                Ok(id) => self.asked.push((id, Instant::now(), question)),
                Err(_) => question.fail("not_sent"),
            }
        }
    }

    /// As if the answers to all that is asked had been lost long ago.
    #[cfg(test)]
    pub(super) fn lose_answers(&mut self) {
        for (id, sent, _) in &mut self.asked {
            id.clear();
            *sent = sent.checked_sub(TIMEOUT).expect("a machine up for longer");
        }
    }

    /// Takes the answer to one of them. Other events pass through.
    pub(super) fn event(&mut self, client: &Client, event: &Event) {
        let Some(value) = event.json().filter(|value| {
            matches!(
                MessageType::of(value),
                MessageType::GitSummarized | MessageType::GitListed | MessageType::GitFailed
            )
        }) else {
            return;
        };
        let mut asked = self.asked.iter();
        if let Some(at) = asked.position(|(id, ..)| value["requestId"] == id.as_str()) {
            let (_, _, question) = self.asked.remove(at);
            question.take(serde_json::from_value(value.clone()).ok());
            self.go_on(client);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs Git without the settings of whoever runs the tests.
    fn git(folder: &std::path::Path, args: &[&str]) {
        let mut git = std::process::Command::new("git");
        git.env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .args(["-c", "user.name=test"])
            .args(["-c", "user.email=test@example.invalid"])
            .current_dir(folder);
        assert!(git.args(args).status().unwrap().success(), "{args:?}");
    }

    /// mux-protocol, Questions About A Checkout: more of them than the service
    /// takes at once, and each gets its own answer.
    #[tokio::test]
    async fn questions_take_turns_and_get_their_answers() {
        let (runtime, path) = crate::appearance::local::tests::fixture();
        let folder = path.join("repository");
        std::fs::create_dir_all(&folder).unwrap();
        git(&folder, &["init", "-q", "-b", "main"]);
        git(&folder, &["commit", "-q", "--allow-empty", "-m", "one"]);
        git(&folder, &["checkout", "-q", "-b", "fix"]);
        std::fs::write(folder.join("new"), "1\n2\n").unwrap();
        let service = crate::EmbeddedService::from_runtime(runtime);
        let mut client = service.connect().await.unwrap();
        let mut checkouts = Checkouts::default();
        let (reply, mut summaries) = mpsc::channel(8);
        let (choices, mut found) = mpsc::channel(1);
        let (gone, _) = mpsc::channel(1);
        let inside = folder.to_str().unwrap();
        let summary = |directory: &str, base: Option<&str>, reply: &Reply<Summary>| {
            CheckoutQuestion::Summary {
                directory: directory.into(),
                base: base.map(Into::into),
                reply: reply.clone(),
            }
        };
        for question in [
            summary(inside, None, &reply),
            summary(inside, Some("main"), &reply),
            summary(inside, None, &gone),
            summary("relative", None, &reply),
            summary(path.to_str().unwrap(), None, &reply),
            CheckoutQuestion::Choices {
                directory: inside.into(),
                reply: choices,
            },
        ] {
            checkouts.ask(&client, question);
        }
        assert_eq!((checkouts.asked.len(), checkouts.waiting.len()), (2, 4));
        let work = async {
            while !checkouts.asked.is_empty() {
                let event = client.next_event().await.unwrap().unwrap();
                checkouts.event(&client, &event);
                assert!(checkouts.asked.len() <= AT_ONCE);
            }
        };
        tokio::time::timeout(TIMEOUT, work).await.unwrap();
        drop(reply);
        let (mut files, mut failures) = (Vec::new(), Vec::new());
        while let Some(answer) = summaries.recv().await {
            match answer {
                Ok(summary) => files.push((summary.files, summary.added)),
                Err(code) => failures.push(code),
            }
        }
        failures.sort();
        assert_eq!(files, [(1, 2), (1, 2)]);
        assert_eq!(failures, ["not_a_repository", "not_sent"]);
        let choices = found.try_recv().unwrap().unwrap();
        assert_eq!(choices.branches.len(), 2);
        service.close().await.unwrap();
        let _ = std::fs::remove_dir_all(path);
    }
}
