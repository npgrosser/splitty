//! Where dictated words are in a text that its user goes on changing.
use std::ops::Range;

/// What has become of the words in the text.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Words {
    /// None is there. They will take the place of the range.
    Awaited,
    /// They are the range. As a composition, whatever an input method enters
    /// takes their place.
    Shown { is_composition: bool },
    /// The user has changed them. They were this before.
    Changed(String),
    /// The user has deleted them.
    Deleted,
}

/// The place of the words of one dictation in a text field.
#[derive(Clone, Debug)]
pub(super) struct Place {
    /// The text that the rest is about.
    text: String,
    range: Range<usize>,
    /// What was selected there before the words.
    before: String,
    words: Words,
    /// What is selected now, or the cursor.
    selected: Range<usize>,
}

/// This part of a text has become so many bytes.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Edit {
    pub(super) gone: Range<usize>,
    pub(super) came: usize,
}

impl Edit {
    /// What makes the one text of the other. Mostly it takes the place of what
    /// was `selected`, up to the `cursor`. Otherwise it is the smallest one,
    /// and among equal letters the cursor tells which one is new.
    fn between(old: &str, new: &str, selected: &Range<usize>, cursor: usize) -> Option<Self> {
        let (before, after) = (&old[..selected.start], &old[selected.end..]);
        let end = new.len().checked_sub(after.len());
        if end == Some(cursor)
            && cursor >= selected.start
            && new.starts_with(before)
            && new.ends_with(after)
        {
            return Some(Self {
                gone: selected.clone(),
                came: cursor - selected.start,
            });
        }
        if old == new {
            return None;
        }
        let same = old.chars().zip(new.chars()).take_while(|(a, b)| a == b);
        let mut start: usize = same.map(|(c, _)| c.len_utf8()).sum();
        let (gone, came) = (old[start..].chars(), new[start..].chars());
        let same = gone.rev().zip(came.rev()).take_while(|(a, b)| a == b);
        let end: usize = same.map(|(c, _)| c.len_utf8()).sum();
        let (gone, came) = (old.len() - end - start, new.len() - end - start);
        let (text, len) = if gone == 0 { (new, came) } else { (old, gone) };
        while (gone == 0 || came == 0) && start + came > cursor {
            let last = text[..start + len].chars().next_back();
            let Some(before) = text[..start].chars().next_back() else {
                break;
            };
            if last != Some(before) {
                break;
            }
            start -= before.len_utf8();
        }
        let gone = start..start + gone;
        Some(Self { gone, came })
    }

    /// Where something behind the change is now.
    fn shifts(&self, at: usize) -> usize {
        at - self.gone.end + self.gone.start + self.came
    }
}

/// Two words need a blank between them, also where one was there before.
pub(super) fn joined(before: Option<char>, text: &str, after: Option<char>) -> String {
    let opens = |c: char| c.is_whitespace() || "([{<\"'`„‚“‘«/@#$".contains(c);
    let begins = text.chars().next().is_some_and(char::is_alphanumeric);
    let front = begins && before.is_some_and(|c| !opens(c));
    let back = !text.is_empty() && after.is_some_and(char::is_alphanumeric);
    let blank = |is_needed| if is_needed { " " } else { "" };
    format!("{}{text}{}", blank(front), blank(back))
}

impl Place {
    /// Words will take the place of what is `selected`.
    pub(super) fn new(text: &str, selected: Range<usize>) -> Self {
        Self {
            text: text.to_owned(),
            before: text[selected.clone()].to_owned(),
            range: selected.clone(),
            words: Words::Awaited,
            selected,
        }
    }

    pub(super) fn text(&self) -> &str {
        &self.text
    }

    pub(super) fn words(&self) -> &Words {
        &self.words
    }

    pub(super) fn range(&self) -> Range<usize> {
        self.range.clone()
    }

    pub(super) fn selected(&self) -> Range<usize> {
        self.selected.clone()
    }

    /// The range without the words.
    pub(super) fn before(&self) -> &str {
        &self.before
    }

    /// The words with the blanks that they need here.
    pub(super) fn spaced(&self, words: &str) -> String {
        let before = self.text[..self.range.start].chars().next_back();
        let after = self.text[self.range.end..].chars().next();
        joined(before, words, after)
    }

    /// The composition is ordinary text from now on. False where there is none.
    pub(super) fn settle(&mut self) -> bool {
        match &mut self.words {
            Words::Shown { is_composition } => std::mem::take(is_composition),
            _ => false,
        }
    }

    /// The user has selected something else, or gone somewhere else.
    pub(super) fn select(&mut self, text: &str, selected: Range<usize>) {
        if self.text == text {
            self.selected = selected;
        }
    }

    /// The text is `now` this one. True where somebody else has changed it.
    /// The same text can have been entered again over what was selected.
    pub(super) fn follow(&mut self, now: &str, selected: Range<usize>, is_edit: bool) -> bool {
        let before = std::mem::replace(&mut self.selected, selected);
        if self.text == now && (!is_edit || before == self.selected) {
            return false;
        }
        let Some(edit) = Edit::between(&self.text, now, &before, self.selected.end) else {
            return false;
        };
        let Range { start, end } = self.range;
        let Range {
            start: from,
            end: to,
        } = edit.gone;
        if from >= end {
            // Behind the words, or behind the place where they will be.
        } else if to <= start {
            self.range = edit.shifts(start)..edit.shifts(end);
        } else {
            let is_whole = from <= start && to >= end;
            self.words = match &self.words {
                // What was selected there is changed or gone.
                Words::Awaited => Words::Awaited,
                Words::Shown { is_composition } if is_whole => match edit.came {
                    1.. if *is_composition => Words::Awaited,
                    _ => Words::Deleted,
                },
                Words::Shown { .. } => Words::Changed(self.text[start..end].to_owned()),
                other => other.clone(),
            };
            self.range = from.min(start)..from.min(start);
            self.before = String::new();
        }
        self.text = now.to_owned();
        true
    }

    /// This dictation has written its range anew, and the text is `now` this
    /// one. For the other dictations there, see [`Self::give_way`].
    pub(super) fn write(
        &mut self,
        now: &str,
        came: usize,
        words: Words,
        selected: Range<usize>,
    ) -> Edit {
        let gone = self.range.clone();
        self.selected = selected;
        self.range = gone.start..gone.start + came;
        self.text = now.to_owned();
        self.words = words;
        Edit { gone, came }
    }

    /// Another dictation has written into the same text. What was spoken after
    /// it stays behind it.
    pub(super) fn give_way(
        &mut self,
        edit: &Edit,
        now: &str,
        is_after: bool,
        selected: Range<usize>,
    ) {
        self.selected = selected;
        let Range { start, end } = self.range;
        if start >= edit.gone.end && (is_after || start > edit.gone.start) {
            self.range = edit.shifts(start)..edit.shifts(end);
        } else if end > edit.gone.start {
            let at = edit.gone.start + if is_after { edit.came } else { 0 };
            self.range = at..at;
            self.before = String::new();
        }
        self.text = now.to_owned();
    }
}

/// Whether both have the same words, whatever stands between them.
pub(super) fn same_words(one: &str, other: &str) -> bool {
    let words = |text: &str| {
        let words = text.split(|c: char| !c.is_alphanumeric());
        let words = words.filter(|word| !word.is_empty());
        words.map(str::to_lowercase).collect::<Vec<_>>()
    };
    words(one) == words(other)
}

/// The end of a text that is too long to show all of it.
pub(super) fn end_of(text: &str, most: usize) -> String {
    let text = text.trim();
    let Some((from, _)) = text.char_indices().rev().nth(most) else {
        return text.to_owned();
    };
    let rest = &text[from..];
    // No half word at the beginning, unless there is only one.
    let rest = rest.split_once(char::is_whitespace);
    let rest = rest.map_or(&text[from..], |(_, rest)| rest);
    format!("…{}", rest.trim_start())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A field with `|` on both sides of its selection, or once for a cursor.
    fn field(text: &str) -> (String, Range<usize>) {
        let start = text.find('|').unwrap();
        let end = text.rfind('|').unwrap().max(start + 1) - 1;
        (text.replace('|', ""), start..end.max(start))
    }

    fn place(text: &str) -> Place {
        let (text, selected) = field(text);
        Place::new(&text, selected)
    }

    /// The words are what stands between the bars.
    fn shown(text: &str, is_composition: bool) -> Place {
        let (text, range) = field(text);
        let mut place = Place::new(&text, range.clone());
        let end = range.end..range.end;
        place.write(&text, range.len(), Words::Shown { is_composition }, end);
        place
    }

    /// The user changes the text to this one and has the cursor at the bar.
    fn change(place: &mut Place, text: &str) {
        let (text, selected) = field(text);
        assert!(place.follow(&text, selected, true), "{text}");
    }

    /// The user selects something, or goes somewhere else.
    fn select(place: &mut Place, text: &str) {
        let (text, selected) = field(text);
        place.select(&text, selected);
    }

    fn at(place: &Place) -> &str {
        &place.text[place.range()]
    }

    #[test]
    fn words_come_before_what_was_typed_after_their_beginning() {
        let mut empty = place("|");
        change(&mut empty, "!|");
        assert_eq!(empty.range(), 0..0);

        let mut amid = place("a |b");
        change(&mut amid, "a x|b");
        assert_eq!(amid.range(), 2..2);
        change(&mut amid, "Ha| xb");
        assert_eq!(amid.range(), 3..3);
        assert!(!amid.follow("Ha xb", 0..0, false), "nothing has changed");
    }

    #[test]
    fn a_selection_is_replaced_only_while_it_is_there() {
        let mut selected = place("run |all| tests");
        assert_eq!(selected.before(), "all");
        change(&mut selected, "Please| run all tests");
        assert_eq!(at(&selected), "all");
        change(&mut selected, "Please run x| tests");
        assert_eq!((selected.range(), selected.before()), (11..11, ""));
        assert_eq!(selected.words(), &Words::Awaited);
    }

    /// The new text can begin or end like the old one, or be the same.
    #[test]
    fn what_takes_the_place_of_a_selection_comes_after_the_words() {
        for entered in ["a testing| b", "a attest| b", "a test| b", "a t| b"] {
            let mut selected = place("a |test| b");
            change(&mut selected, entered);
            assert_eq!((selected.range(), selected.before()), (2..2, ""));
        }
        // The user had selected something else by then.
        let mut other = place("a |test| b");
        select(&mut other, "a test |b|");
        change(&mut other, "a test best|");
        assert_eq!((other.range(), other.before()), (2..6, "test"));
        // A look at the text is no edit, and neither is a way to the end.
        select(&mut other, "a |test| best");
        assert!(!other.follow("a test best", 6..6, false));
        let mut entered = shown("|hello|", false);
        select(&mut entered, "|hello|");
        change(&mut entered, "hello|");
        assert_eq!(entered.words(), &Words::Deleted);
    }

    #[test]
    fn words_stay_the_words_whatever_happens_around_them() {
        let mut words = shown("say |hello|", false);
        change(&mut words, "say hello!|");
        assert_eq!(at(&words), "hello");
        change(&mut words, "Now| say hello!");
        assert_eq!(at(&words), "hello");
        change(&mut words, "Now| hello!");
        assert_eq!(at(&words), "hello");
        assert_eq!(
            words.words(),
            &Words::Shown {
                is_composition: false
            }
        );
    }

    /// The same letter before, behind or within the words.
    #[test]
    fn the_cursor_tells_equal_letters_apart() {
        for (typed, range, is_changed) in [
            ("h|hello", 1..6, false),
            ("helloo|", 0..5, false),
            ("hell|llo", 0..0, true),
        ] {
            let mut words = shown("|hello|", false);
            change(&mut words, typed);
            assert_eq!(words.range(), range, "{typed}");
            let changed = matches!(words.words(), Words::Changed(_));
            assert_eq!(changed, is_changed, "{typed}");
        }
        let mut behind = shown("|aa|aaa", false);
        change(&mut behind, "aa|aa");
        assert_eq!(at(&behind), "aa");
    }

    #[test]
    fn the_user_can_change_and_delete_the_words() {
        let mut changed = shown("say |hello|", true);
        changed.settle();
        change(&mut changed, "say hell|");
        assert_eq!(changed.words(), &Words::Changed("hello".into()));
        change(&mut changed, "say help|");
        assert_eq!(changed.words(), &Words::Changed("hello".into()));

        let mut deleted = shown("say |hello|", false);
        change(&mut deleted, "|");
        assert_eq!(deleted.words(), &Words::Deleted);

        // An input method knows only of its own composition.
        let mut entered = shown("say |hello|", true);
        change(&mut entered, "say 你好|");
        assert_eq!((entered.words(), entered.range()), (&Words::Awaited, 4..4));
    }

    #[test]
    fn dictations_into_one_text_keep_their_order() {
        let mut first = place("a |");
        let mut second = first.clone();
        let edit = first.write("a one", 3, Words::Awaited, 5..5);
        second.give_way(&edit, "a one", true, 5..5);
        assert_eq!(second.range(), 5..5);
        let edit = second.write("a one two", 4, Words::Awaited, 9..9);
        first.give_way(&edit, "a one two", false, 9..9);
        assert_eq!(at(&first), "one");

        // Both were to replace the same selection.
        let mut first = place("|all|");
        let mut second = first.clone();
        let edit = first.write("one", 3, Words::Awaited, 3..3);
        second.give_way(&edit, "one", true, 3..3);
        assert_eq!((second.range(), second.before()), (3..3, ""));

        // One that has failed is written later, before what came after it.
        let failed = place("|");
        let mut later = failed.clone();
        let mut failed = failed;
        let edit = later.write("two", 3, Words::Awaited, 3..3);
        failed.give_way(&edit, "two", false, 3..3);
        assert_eq!(failed.range(), 0..0);
    }

    #[test]
    fn words_keep_a_blank_between_them() {
        assert_eq!(joined(None, "Hallo", None), "Hallo");
        assert_eq!(joined(Some('t'), "Hallo", None), " Hallo");
        assert_eq!(joined(Some(' '), "Hallo", Some('w')), "Hallo ");
        assert_eq!(joined(Some('('), "Hallo", Some(')')), "Hallo");
        assert_eq!(joined(Some('t'), ", und", None), ", und");
        assert_eq!(joined(Some('t'), "", Some('t')), "");
        assert_eq!(place("mach |x|").spaced("Tests"), "Tests");
    }

    #[test]
    fn words_are_the_same_without_what_stands_between_them() {
        assert!(same_words("mach weiter", " Mach weiter."));
        assert!(!same_words("mach", "Mach weiter."));
        assert!(same_words("Über 3,5", "über 3.5"));
    }

    #[test]
    fn of_a_long_text_the_end_is_shown() {
        assert_eq!(end_of(" kurz ", 10), "kurz");
        assert_eq!(end_of("eins zwei drei", 9), "…zwei drei");
        assert_eq!(end_of("Grundstücksverkehr", 6), "…verkehr");
    }
}
