//! Whether a newer release of the app exists, and what the user wants to hear
//! of it. `updates.json` in the configuration directory of the computer the app
//! runs on keeps that. Nothing here opens a connection.
use serde::{Deserialize, Serialize};
use splitty_remote::tunnel::older;
use std::path::{Path, PathBuf};

/// GitHub answers with the last release that is no prerelease.
pub const LATEST: &str = "https://api.github.com/repos/npgrosser/splitty/releases/latest";
const PAGES: &str = "https://github.com/npgrosser/splitty/releases/tag/";
const FILE_NAME: &str = "updates.json";

/// The version in the answer to `LATEST`, without its `v`. None for anything
/// that is no finished release.
pub fn version_in(answer: &[u8]) -> Option<String> {
    #[derive(Deserialize)]
    struct Release {
        tag_name: String,
        #[serde(default)]
        draft: bool,
        #[serde(default)]
        prerelease: bool,
    }
    let release: Release = serde_json::from_slice(answer).ok()?;
    let version = release.tag_name.strip_prefix('v')?;
    let is_finished = !release.draft && !release.prerelease && is_finished(version);
    is_finished.then(|| version.to_owned())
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
    /// Whether to tell the user of `latest` while `app` runs: only if it is
    /// newer, by the order of versions, than the app and than the skipped one.
    /// So a prerelease hears of its finished release and of no earlier one, and
    /// a version that cannot be read is never news.
    pub fn is_news(&self, app: &str, latest: &str) -> bool {
        let skipped = self.skipped.as_deref();
        older(app, latest) && skipped.is_none_or(|skipped| older(skipped, latest))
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

    #[test]
    fn only_a_newer_release_is_news() {
        let settings = UpdateSettings::default();
        for (app, latest, expected) in [
            ("0.7.18", "0.7.19", true),
            ("0.7.9", "0.7.10", true),
            ("0.8.0-rc.3", "0.8.0", true),
            ("0.8.0-rc.1", "0.7.19", false),
            ("0.8.0", "0.8.0", false),
            ("0.8.0+local", "0.8.0", false),
            ("0.9.0", "0.8.0", false),
            ("0.8.0", "latest", false),
            ("unknown", "0.8.0", false),
        ] {
            assert_eq!(settings.is_news(app, latest), expected, "{app} {latest}");
        }
    }

    #[test]
    fn a_skipped_release_is_no_news_until_a_newer_one() {
        let settings = UpdateSettings {
            skipped: Some("0.8.1".into()),
            ..UpdateSettings::default()
        };
        assert!(!settings.is_news("0.7.0", "0.8.0"));
        assert!(!settings.is_news("0.7.0", "0.8.1"));
        assert!(settings.is_news("0.7.0", "0.8.2"));
    }

    #[test]
    fn an_answer_names_a_finished_release_or_nothing() {
        let version = |answer: &str| version_in(answer.as_bytes());
        let finished = r#"{"tag_name":"v0.8.0","draft":false,"prerelease":false,"assets":[]}"#;
        assert_eq!(version(finished).as_deref(), Some("0.8.0"));
        assert_eq!(page("0.8.0"), format!("{PAGES}v0.8.0"));
        for answer in [
            r#"{"tag_name":"v0.8.0-rc.3","prerelease":true}"#,
            r#"{"tag_name":"v0.8.0","draft":true}"#,
            r#"{"tag_name":"v0.8.0-rc.2","prerelease":false}"#,
            r#"{"tag_name":"v0.8"}"#,
            r#"{"tag_name":"v0.08.0"}"#,
            r#"{"tag_name":"vgarbage"}"#,
            r#"{"tag_name":"android-preview"}"#,
            r#"{"message":"API rate limit exceeded"}"#,
            "<html>",
        ] {
            assert_eq!(version(answer), None, "{answer}");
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
