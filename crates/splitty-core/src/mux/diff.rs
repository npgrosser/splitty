//! Unified patches. Names in a patch are display text, never filesystem inputs.
//! Both the window and the service count lines of the normalized source.
use super::{
    review_safe_text, viewer_path_is_valid, Anchorer, AnnotationTarget, Passage, ViewerAnnotation,
    ViewerSource, ANNOTATION_LINE_LIMIT, VIEWER_PATH_LIMIT,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Comparison {
    pub directory: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub staged: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
}

impl Comparison {
    pub fn is_valid(&self) -> bool {
        viewer_path_is_valid(&self.directory)
            && self.base.as_deref().is_none_or(|base| {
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

    pub fn title(&self) -> String {
        match &self.base {
            Some(base) => format!("Changes since {base}"),
            None if self.staged => "Staged changes".into(),
            None => "Unstaged changes".into(),
        }
    }

    pub(super) fn source(self) -> ViewerSource {
        ViewerSource::Text {
            title: self.title(),
            text: String::new(),
            page: false,
            format: None,
            diff: Some(self),
        }
    }
}

impl ViewerSource {
    pub fn is_diff(&self) -> bool {
        match self {
            Self::Text { diff, .. } => diff.is_some(),
            Self::File { path, .. } => path.rsplit_once('.').is_some_and(|(_, ext)| {
                ext.eq_ignore_ascii_case("patch") || ext.eq_ignore_ascii_case("diff")
            }),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    Old,
    New,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Location {
    pub path: String,
    pub side: Side,
    pub line: u32,
}

impl Location {
    pub(super) fn is_valid(&self) -> bool {
        !self.path.is_empty()
            && self.path.len() <= VIEWER_PATH_LIMIT
            && !self
                .path
                .chars()
                .any(|c| c.is_control() || super::validate::is_invisible(c))
            && (1..=ANNOTATION_LINE_LIMIT).contains(&self.line)
    }

    pub fn label(&self, span: u32) -> String {
        let side = match self.side {
            Side::Old => "old",
            Side::New => "new",
        };
        let mut label = format!("{}:{}", review_safe_text(&self.path), self.line);
        if span > 0 {
            label.push_str(&format!("-{}", self.line.saturating_add(span)));
        }
        format!("{label} ({side})")
    }
}

/// Zero is a missing side. Two zeros are metadata or a hunk header.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Numbers {
    pub old: u32,
    pub new: u32,
}

impl Numbers {
    pub fn on(self, side: Side) -> u32 {
        match side {
            Side::Old => self.old,
            Side::New => self.new,
        }
    }
}

#[derive(Debug)]
pub struct File {
    pub old: String,
    pub new: String,
    /// Zero-based index of the header in the patch.
    pub first: usize,
    pub rows: Vec<Numbers>,
    pub added: usize,
    pub removed: usize,
}

impl File {
    pub fn name(&self) -> &str {
        if self.new == "/dev/null" {
            &self.old
        } else {
            &self.new
        }
    }

    fn path(&self, side: Side) -> &str {
        match side {
            Side::Old => &self.old,
            Side::New => &self.new,
        }
    }
}

#[derive(Debug, Default)]
pub struct Patch {
    pub files: Vec<File>,
}

fn name(raw: &str) -> Option<String> {
    let path = raw.split('\t').next()?;
    // Keep Git's escapes visible, especially quoted newlines in filenames.
    let path = path
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(path);
    if path.is_empty() || path.len() > VIEWER_PATH_LIMIT || path.chars().any(char::is_control) {
        return None;
    }
    Some(review_safe_text(path))
}

fn names(old: &str, new: &str) -> Option<(String, String)> {
    let (mut old, mut new) = (name(old)?, name(new)?);
    if (old.starts_with("a/") || old == "/dev/null")
        && (new.starts_with("b/") || new == "/dev/null")
    {
        if old.starts_with("a/") {
            old.drain(..2);
        }
        if new.starts_with("b/") {
            new.drain(..2);
        }
    }
    Some((old, new))
}

fn extent(s: &str) -> Option<(u32, u32)> {
    let (line, count) = s.split_once(',').unwrap_or((s, "1"));
    let (line, count) = (line.parse::<u32>().ok()?, count.parse::<u32>().ok()?);
    ((count == 0 || line > 0) && line.checked_add(count)? <= ANNOTATION_LINE_LIMIT + 1)
        .then_some((line, count))
}

fn hunk(line: &str) -> Option<(Numbers, Numbers)> {
    let (ranges, _) = line.strip_prefix("@@ -")?.split_once(" @@")?;
    let (old, new) = ranges.split_once(" +")?;
    let (old, deletions) = extent(old)?;
    let (new, additions) = extent(new)?;
    Some((
        Numbers { old, new },
        Numbers {
            old: deletions,
            new: additions,
        },
    ))
}

impl Patch {
    /// Count both sides of each hunk before interpreting another header.
    /// In particular lines starting with --- or +++ can themselves be edits.
    pub fn parse(text: &str) -> Option<Self> {
        const MAX_LINES: usize = 200_000;
        const MAX_FILES: usize = 5000;
        let lines: Vec<_> = text.lines().take(MAX_LINES + 1).collect();
        if lines.len() > MAX_LINES {
            return None;
        }
        let mut files: Vec<File> = Vec::new();
        let mut git_header = false;
        let mut i = 0;
        while i < lines.len() {
            let line = lines[i];
            let pair = line
                .strip_prefix("--- ")
                .zip(lines.get(i + 1).and_then(|l| l.strip_prefix("+++ ")));
            let git = line.strip_prefix("diff --git ");
            let untracked = line.strip_prefix("Untracked: ");
            if git.is_some() || untracked.is_some() || (pair.is_some() && !git_header) {
                if files.len() == MAX_FILES {
                    return None;
                }
                let (old, new) = if let Some(paths) = git {
                    let at = paths.find(" b/").or_else(|| paths.find(" \"b/"))?;
                    names(&paths[..at], &paths[at + 1..])?
                } else if let Some(path) = untracked {
                    ("/dev/null".into(), name(path)?)
                } else {
                    let (old, new) = pair?;
                    names(old, new)?
                };
                git_header = git.is_some();
                files.push(File {
                    old,
                    new,
                    first: i,
                    rows: Vec::new(),
                    added: 0,
                    removed: 0,
                });
            }
            let Some(file) = files.last_mut() else {
                i += 1;
                continue;
            };
            if let Some((old, new)) = pair {
                (file.old, file.new) = names(old, new)?;
                git_header = false;
                file.rows.extend([Numbers::default(); 2]);
                i += 2;
                if !lines.get(i).is_some_and(|l| l.starts_with("@@ ")) {
                    return None;
                }
                continue;
            }
            if let Some(path) = line
                .strip_prefix("rename from ")
                .or_else(|| line.strip_prefix("copy from "))
            {
                file.old = name(path)?;
            }
            if let Some(path) = line
                .strip_prefix("rename to ")
                .or_else(|| line.strip_prefix("copy to "))
            {
                file.new = name(path)?;
            }
            file.rows.push(Numbers::default());
            i += 1;
            if !line.starts_with("@@") {
                continue;
            }
            let (mut at, mut left) = hunk(line)?;
            git_header = false;
            while left != Numbers::default() {
                let mut row = Numbers::default();
                let prefix = *lines.get(i)?.as_bytes().first()?;
                if !matches!(prefix, b' ' | b'-' | b'+' | b'\\') {
                    return None;
                }
                if matches!(prefix, b' ' | b'-') {
                    left.old = left.old.checked_sub(1)?;
                    row.old = at.old;
                    at.old += 1;
                    file.removed += usize::from(prefix == b'-');
                }
                if matches!(prefix, b' ' | b'+') {
                    left.new = left.new.checked_sub(1)?;
                    row.new = at.new;
                    at.new += 1;
                    file.added += usize::from(prefix == b'+');
                }
                file.rows.push(row);
                i += 1;
            }
        }
        (!files.is_empty()).then_some(Self { files })
    }

    pub fn for_annotations(text: &str, annotations: &[ViewerAnnotation]) -> Option<Self> {
        if annotations
            .iter()
            .any(|a| a.target.as_ref().is_some_and(|t| t.diff.is_some()))
        {
            Self::parse(text)
        } else {
            None
        }
    }

    pub fn file_at(&self, index: usize) -> Option<usize> {
        self.files
            .partition_point(|f| f.first <= index)
            .checked_sub(1)
    }

    /// The selection must fit a contiguous run on a single side.
    pub fn location(&self, start: u32, end: u32, side: Side) -> Option<Location> {
        let first = usize::try_from(start.checked_sub(1)?).ok()?;
        let file = self.files.get(self.file_at(first)?)?;
        let last = usize::try_from(end).ok()?;
        let rows = file
            .rows
            .get(first - file.first..last.checked_sub(file.first)?)?;
        let line = rows.first()?.on(side);
        if rows.iter().any(|n| n.on(side) == 0) {
            return None;
        }
        Some(Location {
            path: file.path(side).to_owned(),
            side,
            line,
        })
    }
}

/// Diff selections are whole source rows including their patch prefixes.
/// Match complete rows on the recorded side, never a similar line in another file.
pub fn passages(
    text: &str,
    annotations: &[ViewerAnnotation],
    patch: Option<&Patch>,
) -> Vec<Passage> {
    let mut anchorer = Anchorer::new(text);
    annotations
        .iter()
        .map(|a| {
            let Some(target) = a.target.as_ref().filter(|t| t.diff.is_some()) else {
                return anchorer.anchor(a.target.as_ref());
            };
            patch
                .and_then(|p| p.anchor(text, target, &anchorer))
                .unwrap_or(Passage::Lost)
        })
        .collect()
}

impl Patch {
    fn anchor(
        &self,
        text: &str,
        target: &AnnotationTarget,
        anchorer: &Anchorer<'_>,
    ) -> Option<Passage> {
        let location = target.diff.as_ref()?;
        let span = target.end_line.checked_sub(target.start_line)?;
        // Whole-line targets must account for exactly the selected rows.
        // Bound repeated comparisons on malicious patches with many identical
        // multi-line passages. Prefer the original line on an unchanged file.
        if target.quote.bytes().filter(|b| *b == b'\n').count() != span as usize {
            return None;
        }
        let original = anchorer.line_start(target.start_line);
        let end = original.checked_add(target.quote.len())?;
        if text.get(original..end) == Some(&target.quote)
            && matches!(text.as_bytes().get(end), None | Some(b'\n'))
            && self
                .location(target.start_line, target.end_line, location.side)
                .as_ref()
                == Some(location)
        {
            return Some(Passage::Found {
                range: original..end,
                start_line: target.start_line,
                end_line: target.end_line,
                changed: false,
            });
        }
        let mut budget = 32 * 1024 * 1024usize;
        let mut best = None;
        for file in self
            .files
            .iter()
            .filter(|f| f.path(location.side) == location.path)
        {
            for (row, numbers) in file.rows.iter().enumerate() {
                let line = numbers.on(location.side);
                if line == 0 {
                    continue;
                }
                let start_line = u32::try_from(file.first + row + 1).ok()?;
                let rank = (
                    line.abs_diff(location.line),
                    start_line.abs_diff(target.start_line),
                );
                if best.as_ref().is_some_and(|(previous, _)| rank >= *previous) {
                    continue;
                }
                let end_line = start_line.checked_add(span)?;
                let start = anchorer.line_start(start_line);
                if text
                    .as_bytes()
                    .get(start..start + target.quote.len().min(32))
                    != target.quote.as_bytes().get(..target.quote.len().min(32))
                {
                    continue;
                }
                if budget < target.quote.len() {
                    return None;
                }
                budget -= target.quote.len();
                let end = start.checked_add(target.quote.len())?;
                if text.get(start..end) != Some(&target.quote)
                    || !matches!(text.as_bytes().get(end), None | Some(b'\n'))
                {
                    continue;
                }
                let Some(rows) = file.rows.get(row..=row + span as usize) else {
                    continue;
                };
                if rows.iter().any(|r| r.on(location.side) == 0) {
                    continue;
                }
                let found = Passage::Found {
                    range: start..end,
                    start_line,
                    end_line,
                    changed: false,
                };
                if rank == (0, 0) {
                    return Some(found);
                }
                best = Some((rank, found));
            }
        }
        best.map(|(_, passage)| passage)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mux::{build_review, ReviewRequest, ScreenOp};
    use serde_json::json;

    const MAIL: &str = "Subject: patch\n\n--- a/one\n+++ b/one\n@@ -12 +30 @@\n--- old\n+++ new\n\\ No newline at end of file\n--- a/two\tdate\n+++ b/two\tdate\n@@ -0,0 +7 @@\n+++ new\n";

    #[test]
    fn unified_ranges_and_metadata() {
        let p = Patch::parse(MAIL).unwrap();
        assert_eq!(p.files.len(), 2);
        assert_eq!(p.files[0].name(), "one");
        assert_eq!(p.location(6, 6, Side::Old).unwrap().line, 12);
        assert_eq!(p.location(7, 7, Side::New).unwrap().line, 30);
        assert_eq!(p.location(12, 12, Side::New).unwrap().path, "two");
        assert_eq!(p.location(6, 7, Side::New), None);
        assert!(Patch::parse(&MAIL.replace("-12 ", "-12,9 ")).is_none());
        assert!(Patch::parse("--- a/x\n+++ b/x\n@@ -4294967295 +1 @@").is_none());
        let meta = Patch::parse("diff --git a/old file b/new file\nsimilarity index 100%\nrename from old file\nrename to new file\ndiff --git a/pic b/pic\nBinary files a/pic and b/pic differ\nUntracked: hello there\n").unwrap();
        assert_eq!(meta.files.len(), 3);
        assert_eq!(meta.files[0].name(), "new file");
        assert_eq!(meta.files[2].name(), "hello there");
        let p = Patch::parse("--- /etc/example\n+++ ../other\n@@ -1 +1 @@\n-a\n+b").unwrap();
        assert_eq!(p.files[0].name(), "../other");
    }

    #[test]
    fn comments_follow_their_own_side_and_file() {
        let patch = Patch::parse(MAIL).unwrap();
        let comments = [(6,Side::Old,"--- old"),(7,Side::New,"+++ new"),(12,Side::New,"+++ new")].into_iter().map(|(line,side,quote)| {
            serde_json::from_value(json!({"id":format!("ann-{line:016x}"),"number":line,"kind":"comment","body":"why?",
                "target":{"view":"source","quote":quote,"prefix":"","suffix":"","startLine":line,"endLine":line,
                "diff":patch.location(line,line,side)}})).unwrap()
        }).collect::<Vec<ViewerAnnotation>>();
        let edited = MAIL.replace("+30 ", "+40 ").replace("+7 ", "+8 ");
        let patch = Patch::parse(&edited);
        let anchors = passages(&edited, &comments, patch.as_ref());
        let review = build_review(
            &ViewerSource::file("/w/file.patch"),
            "p1",
            &comments,
            &anchors,
            ReviewRequest {
                patch: patch.as_ref(),
                ..Default::default()
            },
        );
        for expected in ["one:12 (old)", "one:40 (new)", "two:8 (new)"] {
            assert!(review.text.contains(expected), "{}", review.text);
        }
        let deleted = MAIL.replacen("+++ new", "+++ changed", 1);
        assert_eq!(
            passages(&deleted, &comments, Patch::parse(&deleted).as_ref())[1],
            Passage::Lost
        );
    }

    #[test]
    fn comparison_is_a_distinct_request_and_a_compatible_record() {
        let op =
            json!({"type":"open_viewer","source":{"kind":"diff","directory":"/w","base":"HEAD~1"}});
        let read: ScreenOp = serde_json::from_value(op).unwrap();
        assert_eq!(
            serde_json::to_value(&read).unwrap()["source"]["kind"],
            "diff"
        );
        let ScreenOp::OpenViewer { source, .. } = read else {
            panic!()
        };
        assert_eq!(serde_json::to_value(source).unwrap()["kind"], "text");
        for base in ["--help", "HEAD:secret", "a..b", "a b", ""] {
            assert!(!Comparison {
                directory: "/w".into(),
                staged: false,
                base: Some(base.into())
            }
            .is_valid());
        }
    }
}
