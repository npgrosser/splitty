//! Which entries of a list are chosen, beside the one that the preview follows.
//! Entries are known by their names, so that they stay chosen when a refresh
//! moves their rows.
use std::collections::HashSet;

/// Empty while the row of the preview is the only one.
#[derive(Debug, Default)]
pub(super) struct Chosen {
    names: HashSet<String>,
    /// Where a range begins, and where it ends so far.
    anchor: Option<String>,
    head: Option<String>,
}

impl Chosen {
    /// A plain click: from now on the row of the preview is the only one.
    pub(super) fn start_at(&mut self, name: Option<&str>) {
        self.names.clear();
        self.anchor = name.map(str::to_owned);
        self.head = None;
    }

    pub(super) fn is_empty(&self) -> bool {
        self.names.is_empty()
    }

    pub(super) fn has(&self, name: &str) -> bool {
        self.names.contains(name)
    }

    /// What the keys go on from: the end of the range, or what was clicked last.
    pub(super) fn at(&self) -> Option<&str> {
        self.head.as_deref().or(self.anchor.as_deref())
    }

    /// Add an entry or take it out again. `shown` is the row of the preview.
    pub(super) fn toggle(&mut self, name: &str, shown: Option<&str>) {
        self.take_in(shown);
        if !self.names.remove(name) {
            self.names.insert(name.to_owned());
        }
        self.anchor = Some(name.to_owned());
        self.head = None;
    }

    /// Choose the entries from the last one that was clicked up to `name`, in
    /// the order of `rows`.
    pub(super) fn extend(&mut self, name: &str, shown: Option<&str>, rows: &[&str]) {
        let place = |name: &str| rows.iter().position(|row| *row == name);
        let anchor = self.anchor.as_deref().or(shown);
        let from = anchor.and_then(place);
        let Some((from, to)) = from.or(Some(0)).zip(place(name)) else {
            return;
        };
        self.anchor = Some(rows[from].to_owned());
        self.head = Some(name.to_owned());
        let range = &rows[from.min(to)..=from.max(to)];
        self.names = range.iter().map(|row| (*row).to_owned()).collect();
    }

    pub(super) fn all(&mut self, rows: &[&str]) {
        self.names = rows.iter().map(|row| (*row).to_owned()).collect();
        self.head = None;
    }

    pub(super) fn these<'a>(&mut self, names: impl Iterator<Item = &'a str>) {
        let names: Vec<_> = names.collect();
        self.start_at(names.last().copied());
        self.names = names.into_iter().map(str::to_owned).collect();
    }

    /// Forget what the list no longer has.
    pub(super) fn keep(&mut self, rows: &[&str]) {
        let is_there = |name: &String| rows.contains(&name.as_str());
        self.names.retain(is_there);
        self.anchor = self.anchor.take().filter(is_there);
        self.head = self.head.take().filter(is_there);
    }

    fn take_in(&mut self, shown: Option<&str>) {
        if self.names.is_empty() {
            self.names.extend(shown.map(str::to_owned));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROWS: [&str; 5] = ["a", "b", "c", "d", "e"];

    fn names(chosen: &Chosen) -> String {
        ROWS.into_iter().filter(|name| chosen.has(name)).collect()
    }

    #[test]
    fn clicks_choose_single_entries_and_ranges() {
        let mut chosen = Chosen::default();
        chosen.start_at(Some("b"));
        assert!(chosen.is_empty());
        // The row of the preview is the first of several.
        chosen.toggle("d", Some("b"));
        assert_eq!(names(&chosen), "bd");
        chosen.toggle("b", Some("b"));
        assert_eq!(names(&chosen), "d");
        chosen.start_at(Some("b"));
        for (to, expected) in [("d", "bcd"), ("a", "ab"), ("b", "b")] {
            chosen.extend(to, Some("b"), &ROWS);
            assert_eq!(names(&chosen), expected);
            assert_eq!(chosen.at(), Some(to));
        }
        chosen.toggle("e", None);
        assert_eq!(chosen.at(), Some("e"));
        chosen.extend("d", None, &ROWS);
        assert_eq!(names(&chosen), "de");
        chosen.all(&ROWS);
        assert_eq!(names(&chosen), "abcde");
    }

    #[test]
    fn a_choice_outlives_a_refresh_as_far_as_its_entries_do() {
        let mut chosen = Chosen::default();
        chosen.start_at(Some("a"));
        chosen.extend("c", None, &ROWS);
        chosen.keep(&["0", "b", "c", "d"]);
        assert_eq!(names(&chosen), "bc");
        // The range had begun at an entry that has gone.
        chosen.extend("d", Some("c"), &["0", "b", "c", "d"]);
        assert_eq!(names(&chosen), "cd");
        chosen.extend("gone", None, &ROWS);
        assert_eq!(names(&chosen), "cd");
    }
}
