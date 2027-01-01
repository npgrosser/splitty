//! The settings of speech in `voice.json`, in the configuration directory of
//! the computer the application runs on: its microphone is there. The key of
//! the service is never in this file.
use serde::{Deserialize, Serialize};
use std::io::Read as _;
use std::path::{Path, PathBuf};

const FILE_NAME: &str = "voice.json";
const MAX_BYTES: u64 = 64 * 1024;
const MAX_LANGUAGES: usize = 12;

/// What the assistant asks about before it does it. What could do harm waits
/// with each of them. A later one asks more.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Asks {
    /// Nothing else.
    #[default]
    Auto,
    /// Whatever it writes to an agent.
    Messages,
    /// Everything that it types, sends or runs.
    Always,
}

impl Asks {
    pub const ALL: [Self; 3] = [Self::Auto, Self::Messages, Self::Always];
}

/// Where the assistant stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Place {
    /// A small island above the panes, where the user puts it.
    #[default]
    Island,
    /// Above the destinations of the drawer. An island while that is hidden.
    Sidebar,
}

/// Where the island is, in thousandths of the room that it leaves. So it stays
/// at an edge in a window of any size, and grows away from that.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Spot {
    pub x: u16,
    pub y: u16,
}

impl Default for Spot {
    /// At the top right, where mostly the ends of old lines are.
    fn default() -> Self {
        Self { x: 1000, y: 0 }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct VoiceSettings {
    /// The languages to expect, by their codes. Empty for those of the system.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub languages: Vec<String>,
    /// Whether there is an assistant. It is experimental, so only the user
    /// turns it on.
    pub assistant: bool,
    /// Whether the assistant listens as soon as it is open.
    pub listen: bool,
    /// The ID of a microphone. None for the one the system prefers.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub microphone: Option<String>,
    /// Names of screens, hosts and sessions help to recognize them.
    pub names: bool,
    pub asks: Asks,
    /// Whether the assistant answers sooner, for twice the price.
    pub fast: bool,
    /// Whether the ChatGPT plan of the user pays for the assistant, and nothing
    /// else does, also while nobody is signed in. Otherwise the account of
    /// their key does.
    pub plan: bool,
    pub place: Place,
    pub island: Spot,
    /// Whether the island lists what the assistant works on. Otherwise it only
    /// counts that.
    pub tasks: bool,
    /// Whether the assistant may read what chats and terminals show.
    pub contents: bool,
    /// Whether what the service reports as used is added up on this computer.
    pub costs: bool,
    /// Whether the assistant may look something up on the web.
    pub web: bool,
    /// Whether the assistant shows each word that it hears, and not only what
    /// it makes of them.
    pub shows_words: bool,
}

impl Default for VoiceSettings {
    fn default() -> Self {
        Self {
            languages: Vec::new(),
            assistant: false,
            listen: true,
            microphone: None,
            names: true,
            asks: Asks::Auto,
            fast: true,
            plan: false,
            place: Place::Island,
            island: Spot::default(),
            tasks: true,
            contents: false,
            costs: false,
            web: true,
            shows_words: false,
        }
    }
}

impl VoiceSettings {
    /// What the user wrote as a list of languages, such as `de, en`. An error
    /// names the first that is no code of a language.
    pub fn parse_languages(text: &str) -> Result<Vec<String>, String> {
        let mut languages = Vec::new();
        for word in text.split([',', ';', ' ']).filter(|word| !word.is_empty()) {
            let code = word.to_lowercase();
            let is_code =
                (2..=3).contains(&code.len()) && code.bytes().all(|b| b.is_ascii_lowercase());
            if !is_code {
                return Err(format!("{word} is no language code, such as de or en"));
            }
            if !languages.contains(&code) {
                languages.push(code);
            }
        }
        if languages.len() > MAX_LANGUAGES {
            return Err(format!("At most {MAX_LANGUAGES} languages"));
        }
        Ok(languages)
    }

    /// The languages to expect: the chosen ones, or those of the system and
    /// English, in which most names of tools are. None where the system knows
    /// English alone. Many use it that way and speak another language, which
    /// the service would write down as English then.
    pub fn expected_languages(&self, system: impl IntoIterator<Item = String>) -> Vec<String> {
        if !self.languages.is_empty() {
            return self.languages.clone();
        }
        let mut languages = Vec::new();
        for locale in system {
            let code = locale.split(['-', '_', '.', '@']).next();
            let code = Self::parse_languages(code.unwrap_or_default()).unwrap_or_default();
            languages.extend(code);
        }
        languages.push("en".into());
        let mut seen = std::collections::HashSet::new();
        languages.retain(|language| seen.insert(language.clone()));
        if languages.len() == 1 {
            languages.clear();
        }
        languages.truncate(MAX_LANGUAGES);
        languages
    }
}

/// The file and what it holds.
#[derive(Debug)]
pub struct VoiceFile {
    path: PathBuf,
    settings: VoiceSettings,
    problem: Option<String>,
}

impl VoiceFile {
    pub fn default_path() -> PathBuf {
        splitty_core::config::config_dir().join(FILE_NAME)
    }

    /// A missing file holds the defaults. An unreadable one does so as well
    /// and says why; it stays as it is until the user changes a setting.
    pub fn open(path: PathBuf) -> Self {
        let (settings, problem) = match read(&path) {
            Ok(settings) => (settings, None),
            Err(problem) => (VoiceSettings::default(), Some(problem)),
        };
        Self {
            path,
            settings,
            problem,
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn settings(&self) -> &VoiceSettings {
        &self.settings
    }

    pub fn problem(&self) -> Option<&str> {
        self.problem.as_deref()
    }

    /// Change what the file holds by now. Another process may have written it
    /// since, and what the user has chosen there stays.
    pub fn change(&mut self, change: impl FnOnce(&mut VoiceSettings)) -> std::io::Result<()> {
        let path = self.path.clone();
        splitty_core::config::with_lock(&path, || {
            let mut settings = read(&path).unwrap_or_else(|_| self.settings.clone());
            change(&mut settings);
            self.save(settings)
        })
    }

    /// A failed write leaves the file and the settings as they were.
    pub fn save(&mut self, settings: VoiceSettings) -> std::io::Result<()> {
        let text = serde_json::to_string_pretty(&settings)? + "\n";
        splitty_core::config::write_private_file(&self.path, text.as_bytes())?;
        self.settings = settings;
        self.problem = None;
        Ok(())
    }
}

fn read(path: &Path) -> Result<VoiceSettings, String> {
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(VoiceSettings::default());
        }
        Err(error) => return Err(format!("The voice settings cannot be read: {error}")),
    };
    let mut text = String::new();
    file.take(MAX_BYTES)
        .read_to_string(&mut text)
        .map_err(|error| format!("The voice settings cannot be read: {error}"))?;
    serde_json::from_str(&text)
        .map_err(|error| format!("The voice settings are not valid, the defaults apply: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_file_has_the_defaults_and_a_change_is_read_again() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("splitty").join(FILE_NAME);
        let mut file = VoiceFile::open(path.clone());
        assert_eq!(*file.settings(), VoiceSettings::default());
        assert_eq!(file.problem(), None);
        assert!(!path.exists());
        let changed = VoiceSettings {
            languages: vec!["de".into(), "en".into()],
            names: false,
            ..file.settings().clone()
        };
        file.save(changed.clone()).unwrap();
        assert_eq!(*VoiceFile::open(path).settings(), changed);
    }

    #[test]
    fn a_change_keeps_what_another_process_has_written() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(FILE_NAME);
        let mut file = VoiceFile::open(path.clone());
        file.change(|settings| settings.contents = true).unwrap();
        let mut other = VoiceFile::open(path.clone());
        other.change(|settings| settings.contents = false).unwrap();
        let island = Spot { x: 1, y: 2 };
        file.change(|settings| settings.island = island).unwrap();
        assert!(!file.settings().contents);
        let kept = VoiceFile::open(path);
        assert!(!kept.settings().contents);
        assert_eq!(kept.settings().island, island);
        // Nobody writes between what another one reads and writes.
        let held = std::fs::File::open(file.path().with_extension("lock")).unwrap();
        held.lock().unwrap();
        assert!(file.change(|settings| settings.names = false).is_err());
        assert!(file.settings().names);
    }

    #[test]
    fn an_unreadable_file_is_named_and_stays_until_a_change() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(FILE_NAME);
        std::fs::write(&path, "{\"names\": false,").unwrap();
        let mut file = VoiceFile::open(path.clone());
        assert_eq!(*file.settings(), VoiceSettings::default());
        assert!(file.problem().unwrap().contains("not valid"));
        assert_eq!(std::fs::read(&path).unwrap(), b"{\"names\": false,");
        file.save(VoiceSettings::default()).unwrap();
        assert_eq!(file.problem(), None);
        assert_eq!(VoiceFile::open(path).problem(), None);
    }

    #[test]
    fn languages_are_codes_and_default_to_the_system_and_english() {
        let parse = VoiceSettings::parse_languages;
        assert_eq!(parse(" DE, en;de ").unwrap(), ["de", "en"]);
        assert!(parse("Deutsch").unwrap_err().contains("Deutsch"));
        let expected = |settings: &VoiceSettings, system: &[&str]| {
            settings.expected_languages(system.iter().map(|&locale| locale.to_owned()))
        };
        let settings = VoiceSettings::default();
        assert_eq!(expected(&settings, &["de-DE"]), ["de", "en"]);
        assert_eq!(expected(&settings, &["en-DE", "de-DE"]), ["en", "de"]);
        for english in [&["en_US.UTF-8", "en-GB"][..], &["C"], &[]] {
            assert!(expected(&settings, english).is_empty(), "{english:?}");
        }
        let french = VoiceSettings {
            languages: vec!["fr".into()],
            ..settings
        };
        assert_eq!(expected(&french, &["de-DE"]), ["fr"]);
    }
}
