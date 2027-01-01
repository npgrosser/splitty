//! What the application understands of the words of the user by itself.

/// Words from the keyboard as the model gets them. Nobody goes on with them,
/// and nobody else is meant.
pub fn typed(text: &str) -> String {
    format!("[typed] {text}")
}

/// A yes or a no to a question of the application, and what else was said with
/// it. This is decided here, where no model can put it into the mouth of the
/// user. A stop is more than a no.
pub fn reply(text: &str) -> Option<(bool, &str)> {
    const YES: [&str; 42] = [
        "ja",
        "ja ja",
        "ja okay",
        "ja ok",
        "ja gerne",
        "ja bitte",
        "ja mach",
        "ja mach das",
        "ja genau",
        "ja senden",
        "jo",
        "jap",
        "jawohl",
        "genau",
        "okay",
        "ok",
        "passt",
        "passt so",
        "mach",
        "mach das",
        "mach mal",
        "los",
        "senden",
        "sende",
        "abschicken",
        "schick ab",
        "schick es ab",
        "schicken",
        "starten",
        "bestätigen",
        "erlauben",
        "yes",
        "yes please",
        "yeah",
        "yep",
        "sure",
        "send",
        "send it",
        "go",
        "go ahead",
        "do it",
        "allow",
    ];
    const NO: [&str; 18] = [
        "nein",
        "nein danke",
        "nee",
        "ne",
        "nö",
        "abbrechen",
        "abbruch",
        "lass",
        "lass es",
        "lass mal",
        "vergiss es",
        "doch nicht",
        "no",
        "nope",
        "cancel",
        "never mind",
        "forget it",
        "dont",
    ];
    let text = text.trim();
    // `--yes` is no answer.
    if !text.starts_with(char::is_alphanumeric) {
        return None;
    }
    // "Yes, and then open api" is a yes as well, and "go.mod" is none.
    let ends = text.match_indices([',', '.', '!', ';', ':']);
    let ends = ends.map(|(at, sign)| (at, at + sign.len()));
    let is_end = |rest: &str| rest.is_empty() || rest.starts_with(char::is_whitespace);
    let ends = ends.filter(|(_, rest)| is_end(&text[*rest..]));
    let ends = ends.chain(text.match_indices(" und ").map(|(at, _)| (at, at)));
    let ends = ends.chain(text.match_indices(" and ").map(|(at, _)| (at, at)));
    let mut ends: Vec<_> = ends.chain([(text.len(), text.len())]).collect();
    ends.sort_unstable();
    // The longest first: "ja, genau" is one answer.
    ends.iter().rev().find_map(|(end, rest)| {
        let words = plain(&text[..*end]);
        let is = |all: &[&str]| all.contains(&words.as_str());
        let answer = is(&YES).then_some(true).or(is(&NO).then_some(false))?;
        let is_apart = text[..*rest].ends_with(['.', '!', ';']);
        let rest = text[*rest..].trim();
        (!answer || rest.is_empty() || follows(rest, is_apart)).then_some((answer, rest))
    })
}

/// Whether something else comes after a yes. "Yes, but …" and "yes, to Codex"
/// change what was asked, and that is no yes to it.
fn follows(rest: &str, is_apart: bool) -> bool {
    const CHANGES: [&str; 16] = [
        "aber", "but", "nur", "only", "außer", "except", "doch", "statt", "warte", "wait",
        "moment", "nicht", "not", "oder", "or", "erst",
    ];
    let words = plain(rest);
    let first = words.split(' ').next().unwrap_or_default();
    let goes_on = matches!(first, "und" | "and" | "dann" | "then" | "danach");
    goes_on || (is_apart && !CHANGES.contains(&first))
}

/// The words in lower case without signs.
fn plain(text: &str) -> String {
    let plain = |c: char| (c.is_alphanumeric() || c.is_whitespace()).then_some(c);
    let words: String = text.chars().filter_map(plain).collect();
    let words = words.to_lowercase();
    words.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Whether the user wants everything to stop at once. What they say after it
/// is for the model.
pub fn is_stop(text: &str) -> bool {
    const STOP: [&str; 14] = [
        "stopp",
        "stop",
        "halt",
        "halt stopp",
        "stopp stopp",
        "stop stop",
        "stopp mal",
        "stop it",
        "abbrechen",
        "brich ab",
        "abbruch",
        "cancel",
        "hör auf",
        "alles stopp",
    ];
    let ends = text.match_indices([',', '.', '!', ';', ':']);
    let mut ends = ends.map(|(at, _)| at).chain([text.len()]);
    ends.any(|end| {
        let words = plain(&text[..end]);
        // Some say the name of the app first.
        let words = words.strip_prefix("hey ").unwrap_or(&words);
        STOP.contains(&words.strip_prefix("splitty ").unwrap_or(words))
    })
}
