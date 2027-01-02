//! Questions about a checkout, which need no pane (`mux-protocol`, Questions
//! About A Checkout).
use crate::mux::diff::{branch_name_is_valid, Standing};
use crate::mux::viewer_path_is_valid;
use serde::{Deserialize, Serialize};

/// How much a comparison with `branch` would show (`Comparison`).
pub const MSG_SUMMARY: &str = "git.summary";
/// What there is to compare with.
pub const MSG_CHOICES: &str = "git.choices";

/// The most branches and the most worktrees of one answer.
pub const MAX_CHOICES: usize = 200;
/// The longest `requestId`.
const MAX_REQUEST_ID: usize = 128;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum Question {
    #[serde(rename = "git.summary", rename_all = "camelCase")]
    Summary {
        request_id: String,
        directory: String,
        /// As in a comparison with `branch`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        base: Option<String>,
    },
    #[serde(rename = "git.choices", rename_all = "camelCase")]
    Choices {
        request_id: String,
        directory: String,
    },
}

impl Question {
    pub fn request_id(&self) -> &str {
        match self {
            Self::Summary { request_id, .. } | Self::Choices { request_id, .. } => request_id,
        }
    }

    pub fn is_valid(&self) -> bool {
        let (directory, base) = match self {
            Self::Summary {
                directory, base, ..
            } => (directory, base.as_deref()),
            Self::Choices { directory, .. } => (directory, None),
        };
        self.request_id().len() <= MAX_REQUEST_ID
            && viewer_path_is_valid(directory)
            && base.is_none_or(branch_name_is_valid)
    }
}

/// `C` is the code of a failure, one of those of `viewer.failed`. A client takes
/// whatever a service of another version sends.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum Answer<C = String> {
    #[serde(rename = "git.summarized", rename_all = "camelCase")]
    Summary {
        request_id: String,
        #[serde(flatten)]
        summary: Summary,
    },
    #[serde(rename = "git.listed", rename_all = "camelCase")]
    Choices {
        request_id: String,
        #[serde(flatten)]
        choices: Choices,
    },
    #[serde(rename = "git.failed", rename_all = "camelCase")]
    Failed {
        request_id: String,
        code: C,
        error: String,
    },
}

/// What a branch has changed.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Summary {
    #[serde(flatten)]
    pub standing: Standing,
    pub files: usize,
    pub added: usize,
    pub removed: usize,
    /// There can be more: not every folder could be read.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub incomplete: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Choices {
    /// The branches, local and of remotes, with the most recent commit first.
    pub branches: Vec<String>,
    /// The other worktrees of the repository.
    pub worktrees: Vec<Worktree>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Worktree {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
}

impl Choices {
    /// Whether the names are what they have to be. An answer can come from a
    /// host.
    pub fn is_valid(&self) -> bool {
        self.branches.len() <= MAX_CHOICES
            && self.branches.iter().all(|name| branch_name_is_valid(name))
            && self.worktrees.len() <= MAX_CHOICES
            && self.worktrees.iter().all(|worktree| {
                viewer_path_is_valid(&worktree.path)
                    && worktree.branch.as_deref().is_none_or(branch_name_is_valid)
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn questions_name_a_directory_and_a_branch() {
        let read = |value| serde_json::from_value::<Question>(value);
        let asked = json!({"type": MSG_SUMMARY, "requestId": "r1", "directory": "/w/app",
            "base": "develop"});
        let question = read(asked.clone()).unwrap();
        assert!(question.is_valid());
        assert_eq!(serde_json::to_value(&question).unwrap(), asked);
        let listed = json!({"type": MSG_CHOICES, "requestId": "r1", "directory": "/w/app"});
        assert!(read(listed).unwrap().is_valid());
        for (field, value) in [
            ("directory", "relative"),
            ("directory", "/w/../etc"),
            ("base", "--exec=x"),
            ("base", "a\u{202e}b"),
            ("requestId", &"r".repeat(MAX_REQUEST_ID + 1)),
        ] {
            let mut wrong = asked.clone();
            wrong[field] = json!(value);
            assert!(!read(wrong).unwrap().is_valid(), "{field} {value}");
        }
    }

    #[test]
    fn answers_are_flat_and_checked() {
        let choices = Choices {
            branches: vec!["main".into(), "origin/main".into()],
            worktrees: vec![Worktree {
                path: "/w/app".into(),
                branch: Some("main".into()),
            }],
        };
        assert!(choices.is_valid());
        let answer = Answer::Choices {
            request_id: "r1".into(),
            choices: choices.clone(),
        };
        let wire = json!({"type": "git.listed", "requestId": "r1",
            "branches": ["main", "origin/main"],
            "worktrees": [{"path": "/w/app", "branch": "main"}]});
        assert_eq!(serde_json::to_value(&answer).unwrap(), wire);
        assert_eq!(serde_json::from_value::<Answer>(wire).unwrap(), answer);

        let hostile = [
            Choices {
                branches: vec!["a\nb".into()],
                ..choices.clone()
            },
            Choices {
                branches: vec!["a".into(); MAX_CHOICES + 1],
                ..choices.clone()
            },
            Choices {
                worktrees: vec![Worktree {
                    path: "../x".into(),
                    branch: None,
                }],
                ..choices
            },
        ];
        assert!(hostile.iter().all(|choices| !choices.is_valid()));
    }
}
