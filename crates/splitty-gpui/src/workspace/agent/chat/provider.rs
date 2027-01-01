//! Native conventions for presenting one CLI in chat. The host supplies the
//! observations and the terminal still owns command execution.
mod agy;
mod claude;
mod codex;
mod opencode;

use super::*;

/// One row of native settings. The picker and the composer build exactly
/// the same commands from the labels shown in the picker.
pub(super) struct Setting {
    pub command: &'static str,
    pub description: &'static str,
    prefix: &'static str,
    values: &'static [&'static str],
    pub catalog: bool,
}

impl Setting {
    pub fn choices(&self) -> impl Iterator<Item = (String, &'static str)> + '_ {
        self.values
            .iter()
            .map(|&value| (format!("{} {}{value}", self.command, self.prefix), value))
    }

    pub fn has_arguments(&self) -> bool {
        self.catalog || !self.values.is_empty()
    }
}

pub(super) struct Provider {
    pub name: &'static str,
    /// What a CLI does not report itself, the most useful ones first. A menu
    /// prefers these descriptions to those of the host.
    pub commands: &'static [(&'static str, &'static str)],
    pub shortcuts: &'static [&'static str],
    pub settings: &'static [Setting],
    pub sessions: bool,
    pub permissions: &'static str,
    /// An effort value that represents a distinct operating mode.
    pub effort_mode: Option<(&'static str, &'static str)>,
    pub draft_hint: fn(&str) -> Option<&'static str>,
    pub lifetime: fn(&Session) -> Option<(bool, &'static str)>,
    /// Paste boundaries added to the original input, also used to match delivery.
    pub input: fn(&str) -> Cow<'_, str>,
    /// A substitution for reading only. Never used to compare message bodies.
    pub record: fn(&Entry) -> Record<'_>,
}

const DEFAULT: Provider = Provider {
    name: "Agent",
    commands: &[],
    shortcuts: &[],
    settings: &[],
    sessions: false,
    permissions: "Mode",
    effort_mode: None,
    draft_hint: |_| None,
    lifetime: |_| None,
    input: |text| text.into(),
    record: |_| Record::Message,
};

pub(super) fn get(backend: &str) -> &'static Provider {
    match backend {
        "claude" => &claude::CHAT,
        "codex" => &codex::CHAT,
        "agy" => &agy::CHAT,
        "opencode" => &opencode::CHAT,
        _ => &DEFAULT,
    }
}

impl Provider {
    pub fn setting(&self, command: &str) -> Option<&Setting> {
        self.settings
            .iter()
            .find(|setting| setting.command == command)
    }

    pub fn mode(&self, effort: Option<&str>) -> Option<&'static str> {
        let (value, label) = self.effort_mode?;
        (effort? == value).then_some(label)
    }
}

#[cfg(test)]
mod tests {
    use super::get;

    #[test]
    fn native_commands_and_their_uses_stay_together() {
        for cli in ["claude", "codex", "agy", "opencode"] {
            let provider = get(cli);
            let known = |token: &str| {
                provider
                    .commands
                    .iter()
                    .filter(|(cmd, _)| *cmd == token)
                    .count()
                    == 1
            };
            assert!(!provider.commands.is_empty());
            assert!(provider.shortcuts.iter().all(|cmd| known(cmd)));
            assert!(provider
                .settings
                .iter()
                .all(|setting| known(setting.command)));
        }
        let unknown = get("unknown");
        assert!(
            unknown.commands.is_empty()
                && unknown.shortcuts.is_empty()
                && unknown.settings.is_empty()
        );
    }

    #[test]
    fn only_codex_interprets_persistent_and_explains_goal() {
        let codex = get("codex");
        for cli in ["claude", "agy", "opencode", "unknown"] {
            assert_eq!(get(cli).mode(Some("persistent")), None);
            assert_eq!((get(cli).draft_hint)("/goal"), None);
        }
        assert_eq!(codex.mode(None), None);
        assert_eq!(codex.mode(Some("high")), None);
        assert_eq!(codex.mode(Some("persistent")), Some("∞ Persistent"));
        let hint = codex.draft_hint;
        assert!(hint("/goal ").unwrap().contains("by itself"));
        assert!(hint("/goal finish the export")
            .unwrap()
            .contains("regular message"));
        for verb in ["clear", "pause", "resume", "edit"] {
            assert_eq!(hint(&format!("/goal {verb} ")), None);
            assert!(hint(&format!("/goal {verb} the queue")).is_some());
        }
        for text in ["/goalkeeper", "Use /goal"] {
            assert_eq!(hint(text), None);
        }
    }
}
