//! `git.summary` and `git.choices`: questions about a checkout, which need no
//! pane (`mux-protocol`, Questions About A Checkout).
use super::sender::ClientSender;
use super::viewer::Code;
use crate::git;
use serde::Deserialize;
use serde_json::Value;
use splitty_core::protocol::checkout::{Answer, Question};
use std::sync::Arc;
use tokio::sync::Semaphore;

/// Questions of one connection at once; `busy` beyond. They are counted apart
/// from the reads of what somebody has opened.
const MAX_ASKED: usize = 2;

pub(super) struct Questions {
    sender: Arc<ClientSender>,
    asked: Arc<Semaphore>,
}

impl Questions {
    pub(super) fn new(sender: Arc<ClientSender>) -> Self {
        Self {
            sender,
            asked: Arc::new(Semaphore::new(MAX_ASKED)),
        }
    }

    /// Answer off the message loop.
    pub(super) fn ask(&self, value: &Value) {
        let question = match Question::deserialize(value) {
            Ok(question) if question.is_valid() => question,
            _ => {
                let request_id = value["requestId"].as_str().unwrap_or_default();
                let request_id = request_id.chars().take(128).collect();
                return send(&self.sender, &failed(request_id, Code::Invalid));
            }
        };
        let request_id = question.request_id().to_owned();
        let Ok(permit) = self.asked.clone().try_acquire_owned() else {
            return send(&self.sender, &failed(request_id, Code::Busy));
        };
        let sender = self.sender.clone();
        tokio::spawn(async move {
            let budget = sender.context().budget;
            let work = tokio::task::spawn_blocking(move || {
                let output = usize::try_from(git::OUTPUT_BYTES).map_err(|_| Code::Busy)?;
                let _output = budget.reserve(output, false).map_err(|_| Code::Busy)?;
                answer(question)
            });
            let answer = work.await.unwrap_or(Err(Code::Git));
            send(
                &sender,
                &answer.unwrap_or_else(|code| failed(request_id, code)),
            );
            drop(permit);
        });
    }
}

fn answer(question: Question) -> Result<Answer<Code>, Code> {
    Ok(match question {
        Question::Summary {
            request_id,
            directory,
            base,
        } => Answer::Summary {
            request_id,
            summary: git::summary(&directory, base.as_deref())?,
        },
        Question::Choices {
            request_id,
            directory,
        } => Answer::Choices {
            request_id,
            choices: git::choices(&directory)?,
        },
    })
}

fn failed(request_id: String, code: Code) -> Answer<Code> {
    Answer::Failed {
        request_id,
        code,
        error: code.message().to_owned(),
    }
}

fn send(sender: &ClientSender, answer: &Answer<Code>) {
    if let Err(error) = sender.try_send_json(answer) {
        tracing::debug!(%error, "an answer about a checkout was not queued");
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::client_session::Message;
    use crate::git::testing::Repo;
    use serde_json::json;
    use splitty_transport::queue::Receiver;

    async fn answer(answers: &mut Receiver<Message>) -> Value {
        let limit = std::time::Duration::from_secs(20);
        let message = tokio::time::timeout(limit, answers.recv()).await;
        let Message::Text(text) = message.expect("an answer in time").expect("open").value else {
            panic!("text frame")
        };
        serde_json::from_str(&text).expect("JSON")
    }

    /// mux-protocol, Questions About A Checkout.
    #[tokio::test]
    async fn a_checkout_is_asked_about_without_a_pane() {
        let repo = Repo::new();
        repo.git(&["checkout", "-q", "-b", "fix"]);
        for name in ["a", "b", "src/c"] {
            repo.commit(name, "1\n2\n");
        }
        repo.write("new", "1\n");
        let linked = repo.beside("linked");
        let path = linked.to_str().unwrap();
        repo.git(&["worktree", "add", "-q", "-b", "side", path, "main"]);
        let (sender, mut answers) = ClientSender::channel();
        let questions = Questions::new(Arc::new(sender));
        let directory = repo.root.join("src");

        let asked = json!({"type":"git.summary","requestId":"s","directory":directory});
        questions.ask(&asked);
        let summary = answer(&mut answers).await;
        let expected = json!({"type":"git.summarized","requestId":"s","branch":"fix",
            "since":{"name":"main","commit":repo.git(&["rev-parse","main"]),"ahead":3,"behind":0},
            "files":4,"added":7,"removed":0});
        assert_eq!(summary, expected);
        questions.ask(&json!({"type":"git.choices","requestId":"c","directory":directory}));
        let choices = answer(&mut answers).await;
        assert_eq!(choices["type"], "git.listed", "{choices}");
        assert_eq!(
            choices["worktrees"],
            json!([{"path":linked,"branch":"side"}])
        );
        assert_eq!(choices["branches"][0], "fix");

        for (field, value, code) in [
            ("base", json!("--exec=x"), "invalid"),
            ("directory", json!("src"), "invalid"),
            ("directory", json!(7), "invalid"),
            ("base", json!("gone"), "revision"),
            ("directory", json!(repo.beside("")), "not_a_repository"),
            ("directory", json!(repo.beside("gone")), "not_found"),
        ] {
            let mut wrong = asked.clone();
            wrong[field] = value;
            questions.ask(&wrong);
            let failed = answer(&mut answers).await;
            let found = (&failed["type"], &failed["requestId"], &failed["code"]);
            assert_eq!(found, (&json!("git.failed"), &json!("s"), &json!(code)));
        }

        // A third one does not wait for the two before it.
        for id in ["1", "2", "3"] {
            questions.ask(&json!({"type":"git.choices","requestId":id,"directory":directory}));
        }
        let first = answer(&mut answers).await;
        assert_eq!(
            (&first["requestId"], &first["code"]),
            (&json!("3"), &json!("busy"))
        );
        for _ in 0..2 {
            assert_eq!(answer(&mut answers).await["type"], "git.listed");
        }
    }
}
