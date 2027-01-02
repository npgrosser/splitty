//! Whether a newer release of the app exists, and what the user wants to hear
//! of it. `updates.json` in the configuration directory of the computer the app
//! runs on keeps that. Nothing here opens a connection.
use serde::{Deserialize, Serialize};
use splitty_remote::tunnel::older;
use std::path::{Path, PathBuf};

/// GitHub answers with the last release that is no prerelease.
const LATEST: &str = "https://api.github.com/repos/npgrosser/splitty/releases/latest";
/// The newest releases, prereleases among them. Each takes some 20 KB, and an
/// answer may have 256 KB.
const NEWEST: &str = "https://api.github.com/repos/npgrosser/splitty/releases?per_page=5";
const PAGES: &str = "https://github.com/npgrosser/splitty/releases/tag/";
const FILE_NAME: &str = "updates.json";

/// Whoever runs a prerelease wants to hear of later ones as well.
fn is_prerelease(version: &str) -> bool {
    let (version, _) = version.split_once('+').unwrap_or((version, ""));
    version.contains('-')
}

/// What this app asks for releases.
pub fn address(app: &str) -> &'static str {
    match is_prerelease(app) {
        true => NEWEST,
        false => LATEST,
    }
}

/// The versions in the answer to `address` that this app may tell of, without
/// their `v`. Only a prerelease is told of prereleases.
pub fn versions_in(answer: &[u8], app: &str) -> Vec<String> {
    #[derive(Deserialize)]
    struct Release {
        tag_name: String,
        #[serde(default)]
        draft: bool,
        #[serde(default)]
        prerelease: bool,
    }
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Answer {
        Newest(Vec<Release>),
        Latest(Release),
    }
    let releases = match serde_json::from_slice(answer) {
        Ok(Answer::Newest(releases)) => releases,
        Ok(Answer::Latest(release)) => vec![release],
        Err(_) => Vec::new(),
    };
    let versions = releases.into_iter().filter_map(|release| {
        let version = release.tag_name.strip_prefix('v')?;
        let counts = match is_prerelease(app) {
            true => is_finished(version) || is_readable_prerelease(version),
            false => is_finished(version) && !release.prerelease,
        };
        (counts && !release.draft).then(|| version.to_owned())
    });
    versions.collect()
}

fn is_readable_prerelease(version: &str) -> bool {
    // Nothing is older than a version that cannot be read.
    is_prerelease(version) && !version.starts_with('v') && older("0.0.0-0", version)
}

/// Three numbers, without what marks a prerelease.
fn is_finished(version: &str) -> bool {
    let parts: Vec<_> = version.split('.').collect();
    let is_number = |part: &&str| {
        part.bytes().all(|byte| byte.is_ascii_digit())
            && part.parse::<u64>().is_ok()
            && (*part == "0" || !part.starts_with('0'))
    };
    parts.len() == 3 && parts.iter().all(is_number)
}

/// Where the user reads about a release and downloads it.
pub fn page(version: &str) -> String {
    format!("{PAGES}v{version}")
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateSettings {
    /// Whether the app asks for releases by itself. A file has to say so.
    pub check: bool,
    /// The release that the user does not want to hear of.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skipped: Option<String>,
}

impl Default for UpdateSettings {
    fn default() -> Self {
        Self {
            check: true,
            skipped: None,
        }
    }
}

impl UpdateSettings {
    /// The one of `versions` to tell the user of while `app` runs. It is newer,
    /// by the order of versions, than the app and than the skipped one. A
    /// finished release goes before any prerelease, then the newest counts.
    pub fn news<'a>(&self, app: &str, versions: &'a [String]) -> Option<&'a str> {
        let skipped = self.skipped.as_deref();
        let is_news = |version: &&str| {
            older(app, version) && skipped.is_none_or(|skipped| older(skipped, version))
        };
        let news = versions.iter().map(String::as_str).filter(is_news);
        news.reduce(|best, next| {
            let is_better = match (is_prerelease(best), is_prerelease(next)) {
                (true, false) => true,
                (false, true) => false,
                _ => older(best, next),
            };
            if is_better {
                next
            } else {
                best
            }
        })
    }
}

/// The file and what it holds.
#[derive(Debug)]
pub struct UpdateFile {
    path: PathBuf,
    settings: UpdateSettings,
}

impl UpdateFile {
    pub fn default_path() -> PathBuf {
        splitty_core::config::config_dir().join(FILE_NAME)
    }

    /// Without a file the app checks. With one that cannot be read it does not:
    /// the user may have turned it off there.
    pub fn open(path: PathBuf) -> Self {
        let settings = match std::fs::read(&path) {
            Ok(text) => serde_json::from_slice(&text).ok(),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Some(UpdateSettings::default())
            }
            Err(_) => None,
        };
        let settings = settings.unwrap_or(UpdateSettings {
            check: false,
            skipped: None,
        });
        Self { path, settings }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn settings(&self) -> &UpdateSettings {
        &self.settings
    }

    /// Change what the file holds by now; another process may have written it.
    /// A failed write leaves the file and the settings as they were.
    pub fn change(&mut self, change: impl FnOnce(&mut UpdateSettings)) -> std::io::Result<()> {
        let path = self.path.clone();
        let settings = splitty_core::config::with_lock(&path, || {
            let mut settings = Self::open(path.clone()).settings;
            change(&mut settings);
            let text = serde_json::to_string_pretty(&settings)? + "\n";
            splitty_core::config::write_private_file(&path, text.as_bytes())?;
            Ok(settings)
        })?;
        self.settings = settings;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn news(settings: &UpdateSettings, app: &str, versions: &[&str]) -> Option<String> {
        let versions: Vec<_> = versions.iter().map(|&it| it.to_owned()).collect();
        settings.news(app, &versions).map(str::to_owned)
    }

    #[test]
    fn only_a_newer_release_is_news_and_a_finished_one_goes_first() {
        let settings = UpdateSettings::default();
        for (app, versions, expected) in [
            ("0.7.18", &["0.7.19"][..], Some("0.7.19")),
            ("0.7.9", &["0.7.10"], Some("0.7.10")),
            ("0.8.0-rc.3", &["0.8.0"], Some("0.8.0")),
            ("0.8.0-rc.1", &["0.7.19"], None),
            ("0.8.0", &["0.8.0"], None),
            ("0.8.0+local", &["0.8.0"], None),
            ("0.9.0", &["0.8.0"], None),
            ("0.8.0", &["latest"], None),
            ("unknown", &["0.8.0"], None),
            ("0.8.0", &[], None),
            ("0.8.0-rc.3", &["0.8.0-rc.3", "0.7.19"], None),
            (
                "0.8.0-rc.3",
                &["0.8.0-rc.4", "0.8.0-rc.10"],
                Some("0.8.0-rc.10"),
            ),
            ("0.8.0-rc.3", &["0.9.0-rc.1", "0.8.0"], Some("0.8.0")),
            ("0.8.0-rc.3", &["0.8.0", "0.9.0-rc.1"], Some("0.8.0")),
            ("0.8.0-rc.3", &["0.9.0-rc.1", "0.7.20"], Some("0.9.0-rc.1")),
        ] {
            let found = news(&settings, app, versions);
            assert_eq!(found.as_deref(), expected, "{app} {versions:?}");
        }
    }

    #[test]
    fn a_skipped_release_is_no_news_until_a_newer_one() {
        let settings = UpdateSettings {
            skipped: Some("0.8.1".into()),
            ..UpdateSettings::default()
        };
        assert_eq!(news(&settings, "0.7.0", &["0.8.0"]), None);
        assert_eq!(news(&settings, "0.7.0", &["0.8.1"]), None);
        assert!(news(&settings, "0.7.0", &["0.8.2"]).is_some());
        let after = news(&settings, "0.8.0-rc.3", &["0.9.0-rc.1", "0.8.1"]);
        assert_eq!(after.as_deref(), Some("0.9.0-rc.1"));
    }

    #[test]
    fn only_a_prerelease_asks_for_prereleases_and_hears_of_them() {
        assert_eq!(address("0.8.0"), LATEST);
        assert_eq!(address("0.8.0+build-1"), LATEST);
        assert_eq!(address("0.8.0-rc.3"), NEWEST);
        let list = r#"[{"tag_name":"v0.8.0-rc.4","prerelease":true},
            {"tag_name":"v0.9.0","draft":true}, {"tag_name":"android-preview","prerelease":true},
            {"tag_name":"vv0.8.0-rc.5"}, {"tag_name":"v0.8-rc.5"}, {"tag_name":"v0.7.19"}]"#;
        let versions = |app| versions_in(list.as_bytes(), app);
        assert_eq!(versions("0.8.0-rc.3"), ["0.8.0-rc.4", "0.7.19"]);
        assert_eq!(versions("0.7.18"), ["0.7.19"]);
    }

    #[test]
    fn an_answer_names_a_finished_release_or_nothing() {
        let versions = |answer: &str| versions_in(answer.as_bytes(), "0.7.0");
        let finished = r#"{"tag_name":"v0.8.0","draft":false,"prerelease":false,"assets":[]}"#;
        assert_eq!(versions(finished), ["0.8.0"]);
        assert_eq!(page("0.8.0"), format!("{PAGES}v0.8.0"));
        for answer in [
            r#"{"tag_name":"v0.8.0-rc.3","prerelease":true}"#,
            r#"{"tag_name":"v0.8.0","prerelease":true}"#,
            r#"{"tag_name":"v0.8.0","draft":true}"#,
            r#"{"tag_name":"v0.8.0-rc.2","prerelease":false}"#,
            r#"{"tag_name":"v0.8"}"#,
            r#"{"tag_name":"v0.08.0"}"#,
            r#"{"tag_name":"vgarbage"}"#,
            r#"{"tag_name":"android-preview"}"#,
            r#"{"message":"API rate limit exceeded"}"#,
            "<html>",
        ] {
            assert!(versions(answer).is_empty(), "{answer}");
        }
    }

    #[test]
    fn a_change_keeps_what_another_process_has_written() {
        // `UpdateFile` needs a private directory of its own to lock in.
        let name = format!("splitty-updates-{}", uuid::Uuid::new_v4());
        let directory = std::env::temp_dir().join(name);
        let path = directory.join(FILE_NAME);
        let mut file = UpdateFile::open(path.clone());
        assert_eq!(*file.settings(), UpdateSettings::default());
        assert!(!path.exists());
        let mut other = UpdateFile::open(path.clone());
        other.change(|settings| settings.check = false).unwrap();
        file.change(|settings| settings.skipped = Some("0.8.0".into()))
            .unwrap();
        let expected = UpdateSettings {
            check: false,
            skipped: Some("0.8.0".into()),
        };
        assert_eq!(*file.settings(), expected);
        assert_eq!(*UpdateFile::open(path.clone()).settings(), expected);
        // Not readable: no connection without a clear yes.
        for text in ["{\"check\": tr", "{}", "[]", "{\"skipped\": \"0.8.0\"}"] {
            std::fs::write(&path, text).unwrap();
            let file = UpdateFile::open(path.clone());
            assert!(!file.settings().check, "{text}");
        }
        std::fs::remove_dir_all(directory).unwrap();
    }
}
