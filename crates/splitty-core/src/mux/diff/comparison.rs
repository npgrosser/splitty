//! What a comparison pane compares, how its record keeps that, and what the
//! first lines of its patch say about it.
use crate::mux::validate::is_invisible;
use crate::mux::{viewer_path_is_valid, ViewerSource, VIEWER_TITLE_LIMIT};
use serde::{Deserialize, Serialize};

/// The longest name of a branch that is taken, in bytes.
pub const BRANCH_NAME_LIMIT: usize = 255;

/// As the base of a branch's changes: begin at the last commit.
pub const LAST_COMMIT: &str = "HEAD";

/// A comparison as operations name it. Its record is another ([`record`]).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Comparison {
    pub directory: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub staged: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    /// Begin where the branch left another one: the one that `base` names, or
    /// without it the nearest main branch. New files count with their content.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub branch: bool,
}

impl Comparison {
    pub fn is_valid(&self) -> bool {
        let is_named = |base: &str| match self.branch {
            true => branch_name_is_valid(base),
            false => commit_name_is_valid(base),
        };
        viewer_path_is_valid(&self.directory)
            && !(self.staged && (self.branch || self.base.is_some()))
            && self.base.as_deref().is_none_or(is_named)
    }

    pub fn title(&self) -> String {
        let folder = self.directory.trim_end_matches('/');
        let folder = folder.rsplit('/').next().filter(|name| !name.is_empty());
        let folder = folder.unwrap_or("/");
        let title = match self.base.as_deref() {
            None if self.branch => format!("Branch changes ({folder})"),
            Some(LAST_COMMIT) if self.branch => format!("Uncommitted changes ({folder})"),
            Some(base) if self.branch => format!("Changes since {base} ({folder})"),
            Some(base) => format!("Changes since {base}"),
            None if self.staged => "Staged changes".into(),
            None => "Unstaged changes".into(),
        };
        title.chars().take(VIEWER_TITLE_LIMIT).collect()
    }

    pub(in crate::mux) fn source(self) -> ViewerSource {
        ViewerSource::Text {
            title: self.title(),
            text: String::new(),
            page: false,
            format: None,
            diff: Some(self),
        }
    }
}

fn commit_name_is_valid(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && !name.starts_with(['-', '/'])
        && !name.contains("..")
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_./~^".contains(&c))
}

/// Whether `name` can be that of a branch, as Git's own rule has it, and is
/// safe to show: short, and without invisible formatting characters. Names come
/// from repositories, which others may have written.
pub fn branch_name_is_valid(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= BRANCH_NAME_LIMIT
        && name != "@"
        && !name.starts_with('-')
        && !name.ends_with('.')
        && !name.contains("..")
        && !name.contains("@{")
        && name
            .split('/')
            .all(|part| !part.is_empty() && !part.starts_with('.') && !part.ends_with(".lock"))
        && !name.chars().any(|c| {
            c.is_whitespace() || c.is_control() || is_invisible(c) || "~^:?*[\\".contains(c)
        })
}

/// The comparison of a record: `diff`, and `branch` beside it. Services and
/// clients that do not know `branch` refuse unknown fields within `diff`, and
/// with them the record and the whole workspace. This way they read it, and
/// show an ordinary comparison. They also refuse to compare with a base that is
/// no name of a commit, so a branch of another name is beside `diff` too.
pub(in crate::mux) mod record {
    use super::{commit_name_is_valid, Comparison};
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    /// A later version may add to this without the same trouble.
    #[derive(Serialize, Deserialize)]
    struct Diff {
        directory: String,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        staged: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        base: Option<String>,
    }

    #[derive(Default, Serialize, Deserialize)]
    struct Recorded {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        diff: Option<Diff>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        branch: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        base: Option<String>,
    }

    pub(in crate::mux) fn serialize<S: Serializer>(
        diff: &Option<Comparison>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        let mut record = Recorded::default();
        if let Some(diff) = diff.clone() {
            let (inside, beside) = match diff.base {
                Some(name) if !commit_name_is_valid(&name) => (None, Some(name)),
                name => (name, None),
            };
            record = Recorded {
                diff: Some(Diff {
                    directory: diff.directory,
                    staged: diff.staged,
                    base: inside,
                }),
                branch: diff.branch,
                base: beside,
            };
        }
        record.serialize(serializer)
    }

    pub(in crate::mux) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<Comparison>, D::Error> {
        let Recorded { diff, branch, base } = Recorded::deserialize(deserializer)?;
        Ok(diff.map(|diff| Comparison {
            directory: diff.directory,
            staged: diff.staged,
            base: base.or(diff.base),
            branch,
        }))
    }
}

/// Where a checkout stands.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Standing {
    /// The branch that is checked out, if one is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// Where it left another branch. None where the last commit is what a
    /// comparison begins with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<Since>,
    /// Further main branches that a comparison could begin with, such as
    /// `origin/main` beside `main`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub others: Vec<String>,
}

/// The commit at which a branch left another one.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Since {
    /// The other branch, as the base of a comparison names it.
    pub name: String,
    /// The ID of the last commit that both have.
    pub commit: String,
    /// The commits that only the branch has.
    pub ahead: u32,
    /// The commits that only the other one has.
    pub behind: u32,
}

/// The most main branches beside the nearest one.
const MAX_OTHERS: usize = 4;

impl Standing {
    /// Whether the names and the ID are what they have to be. An answer can
    /// come from a host.
    pub fn is_valid(&self) -> bool {
        self.branch.as_deref().is_none_or(branch_name_is_valid)
            && self.since.as_ref().is_none_or(|since| {
                branch_name_is_valid(&since.name) && commit_id_is_valid(&since.commit)
            })
            && self.others.len() <= MAX_OTHERS
            && self.others.iter().all(|name| branch_name_is_valid(name))
    }
}

/// Whether `id` is the full ID of a commit.
pub fn commit_id_is_valid(id: &str) -> bool {
    matches!(id.len(), 40 | 64) && id.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// The lines before the first file of a comparison. They come with the patch, so
/// what a window says about it always fits what it shows. Clients that do not
/// know them pass over them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Heading {
    pub standing: Standing,
    /// Changed files that the patch has no room to name.
    pub unlisted: usize,
    /// Folders that could not be read. What is new in them is missing.
    pub unreadable: usize,
}

const BRANCH: &str = "Branch: ";
const SINCE: &str = "Since: ";
const COMMITS: &str = "Commits: ";
const BEHIND: &str = "Behind: ";
const OTHER: &str = "Other: ";
const UNLISTED: &str = "Unlisted: ";
const UNREADABLE: &str = "Unreadable: ";

impl Heading {
    pub fn write(&self) -> String {
        let mut text = String::new();
        let mut line = |name: &str, value: &dyn std::fmt::Display| {
            text.push_str(&format!("{name}{value}\n"));
        };
        if let Some(branch) = &self.standing.branch {
            line(BRANCH, branch);
        }
        if let Some(since) = &self.standing.since {
            line(SINCE, &format_args!("{} {}", since.name, since.commit));
            line(COMMITS, &since.ahead);
            line(BEHIND, &since.behind);
        }
        for other in &self.standing.others {
            line(OTHER, other);
        }
        for (name, count) in [(UNLISTED, self.unlisted), (UNREADABLE, self.unreadable)] {
            if count > 0 {
                line(name, &count);
            }
        }
        text
    }

    /// The heading of the comparison `patch`, and whether that is all of it.
    /// What is not as it has to be is left out.
    pub fn read(patch: &str) -> (Self, bool) {
        let mut found = Self::default();
        let mut lines = patch.lines().peekable();
        while let Some(line) = lines.peek() {
            let since = &mut found.standing.since;
            if let Some(name) = line.strip_prefix(BRANCH) {
                found.standing.branch = branch_name_is_valid(name).then(|| name.to_owned());
            } else if let Some(fork) = line.strip_prefix(SINCE) {
                *since = fork
                    .split_once(' ')
                    .filter(|(name, id)| branch_name_is_valid(name) && commit_id_is_valid(id))
                    .map(|(name, id)| Since {
                        name: name.to_owned(),
                        commit: id.to_owned(),
                        ahead: 0,
                        behind: 0,
                    });
            } else if let Some(count) = line.strip_prefix(COMMITS) {
                if let Some(since) = since {
                    since.ahead = count.parse().unwrap_or_default();
                }
            } else if let Some(count) = line.strip_prefix(BEHIND) {
                if let Some(since) = since {
                    since.behind = count.parse().unwrap_or_default();
                }
            } else if let Some(name) = line.strip_prefix(OTHER) {
                let others = &mut found.standing.others;
                if others.len() < MAX_OTHERS && branch_name_is_valid(name) {
                    others.push(name.to_owned());
                }
            } else if let Some(count) = line.strip_prefix(UNLISTED) {
                found.unlisted = count.parse().unwrap_or_default();
            } else if let Some(count) = line.strip_prefix(UNREADABLE) {
                found.unreadable = count.parse().unwrap_or_default();
            } else {
                break;
            }
            lines.next();
        }
        let is_all = lines.peek().is_none();
        (found, is_all)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn branch(base: Option<&str>) -> Comparison {
        Comparison {
            directory: "/w/app/.worktrees/fix".into(),
            base: base.map(str::to_owned),
            branch: true,
            ..Default::default()
        }
    }

    #[test]
    fn a_base_is_a_commit_or_with_branch_the_name_of_one() {
        for base in [
            "main",
            "origin/main",
            "HEAD",
            "fix/#12-Übung",
            "a@b",
            "v1+2",
        ] {
            assert!(branch(Some(base)).is_valid(), "{base}");
        }
        let long = "a".repeat(BRANCH_NAME_LIMIT + 1);
        for base in [
            "",
            "-x",
            "--upload-pack=x",
            "/x",
            "x/",
            "a//b",
            "a..b",
            "a b",
            "a\nb",
            "a\u{202e}b",
            "a\u{200b}b",
            "a\u{61c}b",
            ".a",
            "a/.b",
            "a.lock",
            "a.lock/b",
            "a.",
            "a~1",
            "a^",
            "a:b",
            "a*",
            "a?",
            "a[b",
            "a\\b",
            "@",
            "a@{1}",
            &long,
        ] {
            assert!(!branch(Some(base)).is_valid(), "{base:?}");
        }
        assert!(branch(None).is_valid());
        let staged = Comparison {
            staged: true,
            ..branch(None)
        };
        assert!(!staged.is_valid());
        // A commit may be named by its distance, and only then.
        let commit = Comparison {
            branch: false,
            ..branch(Some("main~1"))
        };
        assert!(commit.is_valid());
    }

    #[test]
    fn the_title_tells_reviews_of_several_worktrees_apart() {
        assert_eq!(branch(None).title(), "Branch changes (fix)");
        assert_eq!(
            branch(Some("develop")).title(),
            "Changes since develop (fix)"
        );
        assert_eq!(branch(Some("HEAD")).title(), "Uncommitted changes (fix)");
        let root = Comparison {
            directory: "/".into(),
            ..branch(None)
        };
        assert_eq!(root.title(), "Branch changes (/)");
        let long = branch(Some(&"a".repeat(BRANCH_NAME_LIMIT)));
        assert_eq!(long.title().chars().count(), VIEWER_TITLE_LIMIT);
    }

    /// What services and clients without `branch-changes-v1` read a record
    /// with, as they have it.
    mod earlier {
        use serde::Deserialize;

        #[derive(Debug, Deserialize, PartialEq)]
        #[serde(deny_unknown_fields)]
        pub struct Comparison {
            pub directory: String,
            #[serde(default)]
            pub staged: bool,
            #[serde(default)]
            pub base: Option<String>,
        }

        impl Comparison {
            /// What such a service compares with. It refuses the rest.
            pub fn is_valid(&self) -> bool {
                self.base.as_deref().is_none_or(|base| {
                    !self.staged
                        && !base.is_empty()
                        && base.len() <= 128
                        && !base.starts_with(['-', '/'])
                        && !base.contains("..")
                        && base
                            .bytes()
                            .all(|c| c.is_ascii_alphanumeric() || b"-_./~^".contains(&c))
                })
            }
        }

        #[derive(Debug, Deserialize, PartialEq)]
        #[serde(tag = "kind", rename_all = "snake_case")]
        pub enum ViewerSource {
            File {
                path: String,
                #[serde(default)]
                more: Vec<String>,
            },
            Text {
                title: String,
                #[serde(default)]
                text: String,
                #[serde(default)]
                page: bool,
                #[serde(default)]
                diff: Option<Comparison>,
            },
        }

        #[derive(Debug, Deserialize)]
        #[serde(tag = "kind", rename_all = "snake_case")]
        pub enum Opened {
            Diff(#[expect(dead_code, reason = "only whether it is read counts")] Comparison),
        }
    }

    /// viewer-panes, Comparisons From A Branch (An earlier version reads the
    /// workspace).
    #[test]
    fn earlier_versions_read_the_record_as_an_ordinary_comparison() {
        let long = "a".repeat(129);
        // They compare with a branch whose name they take, else with the index.
        for (base, known) in [
            (None, None),
            (Some("develop"), Some("develop")),
            (Some("fix/#12"), None),
            (Some("Übung"), None),
            (Some(long.as_str()), None),
        ] {
            let comparison = branch(base);
            assert!(comparison.is_valid());
            let record = serde_json::to_value(comparison.clone().source()).unwrap();
            let read: earlier::ViewerSource = serde_json::from_value(record.clone()).unwrap();
            let expected = earlier::Comparison {
                directory: comparison.directory.clone(),
                staged: false,
                base: known.map(str::to_owned),
            };
            assert!(expected.is_valid());
            assert_eq!(
                read,
                earlier::ViewerSource::Text {
                    title: comparison.title(),
                    text: String::new(),
                    page: false,
                    diff: Some(expected),
                }
            );
            // The record itself loses nothing.
            let same: ViewerSource = serde_json::from_value(record).unwrap();
            assert_eq!(same, comparison.source());
        }
        // An operation is refused instead: nobody gets another comparison than
        // the one that was asked for.
        let mut asked = serde_json::to_value(branch(None)).unwrap();
        asked["kind"] = json!("diff");
        assert!(serde_json::from_value::<earlier::Opened>(asked).is_err());
    }

    #[test]
    fn records_without_a_branch_are_as_before() {
        let plain = json!({"kind": "text", "title": "Changes since main",
            "diff": {"directory": "/w", "base": "main"}});
        let read: ViewerSource = serde_json::from_value(plain.clone()).unwrap();
        assert_eq!(serde_json::to_value(&read).unwrap(), plain);
        let text = json!({"kind": "text", "title": "Note", "text": "x", "format": "markdown"});
        let read: ViewerSource = serde_json::from_value(text.clone()).unwrap();
        assert_eq!(serde_json::to_value(&read).unwrap(), text);
        // What a later version adds does not cost the workspace either.
        let later = json!({"kind": "text", "title": "x", "later": 1,
            "diff": {"directory": "/w", "later": 1}});
        assert!(serde_json::from_value::<ViewerSource>(later).is_ok());
    }

    #[test]
    fn a_heading_is_read_as_it_was_written() {
        let commit = "0123456789abcdef0123456789abcdef01234567";
        let whole = Heading {
            standing: Standing {
                branch: Some("fix/#12-Übung".into()),
                since: Some(Since {
                    name: "main".into(),
                    commit: commit.into(),
                    ahead: 3,
                    behind: 12,
                }),
                others: vec!["origin/main".into()],
            },
            unlisted: 7,
            unreadable: 2,
        };
        assert!(whole.standing.is_valid());
        assert_eq!(Heading::read(&whole.write()), (whole.clone(), true));
        let patch = format!("{}diff --git a/x b/x\nBranch: other\n", whole.write());
        assert_eq!(Heading::read(&patch), (whole, false));
        assert_eq!(Heading::read(""), (Heading::default(), true));
        assert_eq!(Heading::default().write(), "");
        // A host can write anything there.
        let hostile = format!(
            "Branch: a\u{202e}b\nSince: main {commit}x\nCommits: 9\nOther: -x\nUnlisted: -1\n\
             Unreadable: x\n"
        );
        assert_eq!(Heading::read(&hostile), (Heading::default(), true));
        let many = "Other: b\n".repeat(MAX_OTHERS + 1);
        let (found, _) = Heading::read(&format!("Branch: a\nOther: -x\n{many}"));
        assert_eq!(found.standing.others, ["b"; MAX_OTHERS]);
        assert!(found.standing.is_valid());
    }
}
