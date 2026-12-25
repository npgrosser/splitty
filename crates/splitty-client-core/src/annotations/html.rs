//! The source of a passage that is selected in a rendered HTML document
//! (`viewer-annotations`). The rendering keeps no positions of its source, so
//! the passage is looked for by its text. A wrong place is worse than none:
//! there is one only where the source, read here, has the same text as the
//! rendering, character by character, and where the passage is in it once.
//! White space does not count, which the rendering sets as it likes.
use std::ops::Range;

/// The largest source that is searched: that happens between two frames.
const LARGEST: usize = 256 * 1024;

/// Why a selected passage has no place in the source.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoPassage {
    /// Its text is there more than once, and nothing tells which one is meant.
    Ambiguous,
    /// Nobody can tell where it comes from.
    Unknown,
}

/// The place in the `source` of the `selected` part of the text that it is
/// `rendered` as.
pub fn passage(source: &str, rendered: &str, selected: &str) -> Result<Range<usize>, NoPassage> {
    if source.len() > LARGEST {
        return Err(NoPassage::Unknown);
    }
    let bare = |text: &str| text.chars().filter(|it| !it.is_whitespace()).collect();
    let (rendered, selected): (String, String) = (bare(rendered), bare(selected));
    if selected.is_empty() {
        return Err(NoPassage::Unknown);
    }
    let (text, places) = read(source)
        .filter(|(text, _)| *text == rendered)
        .ok_or(NoPassage::Unknown)?;
    let start = text.find(&selected).ok_or(NoPassage::Unknown)?;
    let step = selected.chars().next().map_or(0, char::len_utf8);
    if text[start + step..].contains(&selected) {
        return Err(NoPassage::Ambiguous);
    }
    let place = |at: usize| {
        let index = places.partition_point(|(begin, _)| *begin <= at);
        places[index.saturating_sub(1)].1.clone()
    };
    Ok(place(start).start..place(start + selected.len() - 1).end)
}

/// Where each character begins in a text and lies in its source.
type Places = Vec<(usize, Range<usize>)>;

/// The text of a document between its tags without white space, and where each
/// of its characters begins there and lies in the source. None for one with
/// parts that a parser reads by rules which are not followed here.
fn read(source: &str) -> Option<(String, Places)> {
    let (mut text, mut places) = (String::new(), Vec::new());
    let mut at = 0;
    let mut open = Open::default();
    while let Some(next) = source[at..].chars().next() {
        let rest = &source[at..];
        let (shown, length) = match next {
            '<' => (None, markup(rest, &mut open)?),
            '&' => entity(rest).map(|(shown, length)| (Some(shown), length))?,
            _ => (Some(next), next.len_utf8()),
        };
        if let Some(shown) = shown.filter(|shown| !shown.is_whitespace()) {
            places.push((text.len(), at..at + length));
            text.push(shown);
        }
        at += length;
    }
    Some((text, places))
}

/// Elements that have no end tag.
const VOID: [&str; 13] = [
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "track",
    "wbr",
];

/// Elements that leave a drawing one. Any other may end it.
const DRAWING: [&str; 25] = [
    "svg",
    "g",
    "defs",
    "symbol",
    "use",
    "path",
    "rect",
    "circle",
    "ellipse",
    "line",
    "polyline",
    "polygon",
    "text",
    "tspan",
    "textpath",
    "image",
    "marker",
    "mask",
    "pattern",
    "clippath",
    "lineargradient",
    "radialgradient",
    "stop",
    "filter",
    "animate",
];

/// What encloses a place in a document, as far as its tags say so. More can be
/// in it than a parser has open there, but never less.
#[derive(Default)]
struct Open {
    names: Vec<String>,
    /// The tags do not belong together, so nobody knows.
    is_unclear: bool,
}

impl Open {
    fn tag(&mut self, name: String, is_end: bool, is_closed: bool) {
        if matches!(name.as_str(), "html" | "head" | "body" | "!doctype") {
            return;
        }
        let is_drawing = name == "svg" || self.names.iter().any(|open| open == "svg");
        self.is_unclear |= is_drawing && !DRAWING.contains(&name.as_str());
        if is_end {
            // The end of a list or of a table is also the one of what is in it.
            while matches!(name.as_str(), "ul" | "ol" | "dl" | "table")
                && self.names.last().is_some_and(|last| {
                    let ends = ["li", "dt", "dd", "p", "tbody", "thead", "tr", "th", "td"];
                    ends.contains(&last.as_str())
                })
            {
                self.names.pop();
            }
            self.is_unclear |= self.names.pop() != Some(name);
        } else if !VOID.contains(&name.as_str()) && !(is_drawing && is_closed) {
            self.names.push(name);
        }
    }

    /// Whether that is nothing but the document itself.
    fn is_document(&self) -> bool {
        self.names.is_empty() && !self.is_unclear
    }
}

/// How far the tag or comment at the beginning of `rest` goes, with what is
/// never shown of its element. None for anything unusual.
///
/// Whatever the rendering shows has to be part of the text that is read here:
/// then the two are only the same where each character is the same one. So
/// there is none for a document with text that the rendering may show and that
/// is left out here.
fn markup(rest: &str, open: &mut Open) -> Option<usize> {
    if let Some(comment) = rest.strip_prefix("<!--") {
        let end = comment.find("-->")?;
        let is_plain = !comment.starts_with(['>', '-']) && !comment[..end].contains("--!>");
        return is_plain.then_some("<!--".len() + end + "-->".len());
    }
    let is_end = rest.starts_with("</");
    let from = if is_end { 2 } else { 1 };
    let name: String = rest[from..]
        .chars()
        .take_while(|it| !it.is_whitespace() && !matches!(it, '/' | '>'))
        .map(|it| it.to_ascii_lowercase())
        .collect();
    let is_known = name.starts_with(|first: char| first.is_ascii_alphabetic());
    if !is_known && name != "!doctype" {
        return None;
    }
    let end = tag_end(rest)?;
    match name.as_str() {
        // Each of them has its own way to hold text, or to leave it out. The
        // rendering adds marks to a quote, and leaves out a caption.
        "textarea" | "xmp" | "iframe" | "noembed" | "noframes" | "noscript" | "plaintext"
        | "math" | "select" | "frameset" | "template" | "q" | "caption" => None,
        "script" | "style" | "title" if is_end => None,
        "title" => {
            // Exactly those whose words are taken out before the rendering.
            let words = &rest[end..];
            let length = words.find('<')?;
            let is_plain = rest["<title".len()..].starts_with(['>', ' ', '\t', '\r', '\n'])
                && rest.find('>') == Some(end - 1)
                && words[length..].to_ascii_lowercase().starts_with("</title");
            let closed = tag_end(&words[length..])?;
            is_plain.then_some(end + length + closed)
        }
        "script" | "style" => {
            let close = format!("</{name}");
            let inside = &rest[end..];
            let length = inside
                .to_ascii_lowercase()
                .match_indices(&close)
                .map(|(at, _)| at)
                .find(|at| {
                    let after = inside[at + close.len()..].chars().next();
                    after.is_some_and(|it| it.is_whitespace() || matches!(it, '/' | '>'))
                })?;
            // The rendering shows what is in them where they are in something
            // else. A script can hide its own end in a comment.
            let is_plain = open.is_document() && !inside[..length].contains("<!--");
            let closed = tag_end(&inside[length..])?;
            is_plain.then_some(end + length + closed)
        }
        _ => {
            open.tag(name, is_end, rest[..end].ends_with("/>"));
            Some(end)
        }
    }
}

/// Where the tag at the beginning of `rest` ends.
fn tag_end(rest: &str) -> Option<usize> {
    let mut quote = None;
    let mut before = b' ';
    for (at, byte) in rest.bytes().enumerate() {
        match (quote, byte) {
            // Elsewhere a quotation mark is a part of a name or a value.
            (None, b'"' | b'\'') if before == b'=' => quote = Some(byte),
            (None, b'"' | b'\'') => return None,
            (None, b'>') => return Some(at + 1),
            (Some(open), _) if open == byte => quote = None,
            _ => {}
        }
        if !byte.is_ascii_whitespace() || before != b'=' {
            before = byte;
        }
    }
    None
}

/// The character that an entity at the beginning of `rest` stands for, and its
/// length. An `&` in front of a space is one itself. The names are those that
/// documents use although they are UTF-8; none for others.
fn entity(rest: &str) -> Option<(char, usize)> {
    if rest[1..].starts_with(|next: char| next.is_ascii_whitespace()) {
        return Some(('&', 1));
    }
    let end = rest.bytes().take(12).position(|byte| byte == b';')?;
    let name = &rest[1..end];
    if let Some(number) = name.strip_prefix('#') {
        let code = match number.strip_prefix(['x', 'X']) {
            Some(hex) => u32::from_str_radix(hex, 16),
            None => number.parse(),
        };
        return Some((char::from_u32(code.ok()?)?, end + 1));
    }
    let shown = match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => '\u{a0}',
        "ndash" => '–',
        "mdash" => '—',
        "hellip" => '…',
        "bull" => '•',
        "middot" => '·',
        "lsquo" => '‘',
        "rsquo" => '’',
        "ldquo" => '“',
        "rdquo" => '”',
        "laquo" => '«',
        "raquo" => '»',
        "larr" => '←',
        "rarr" => '→',
        "times" => '×',
        "deg" => '°',
        "euro" => '€',
        "copy" => '©',
        "auml" => 'ä',
        "ouml" => 'ö',
        "uuml" => 'ü',
        "Auml" => 'Ä',
        "Ouml" => 'Ö',
        "Uuml" => 'Ü',
        "szlig" => 'ß',
        _ => return None,
    };
    Some((shown, end + 1))
}

#[cfg(test)]
mod tests {
    use super::{passage, NoPassage, LARGEST};

    /// viewer-annotations, Passages Of A Rendered HTML File.
    #[test]
    fn a_passage_is_found_between_the_tags_of_the_source() {
        let source = "<!doctype html><title>Slow editor</title>\n\
            <style>b > i { color: red }</style><script>'the slowest </scripture>'</script>\n\
            <h1 title='a > b' class=\"x\">Sales</h1>\n<!-- The slowest -->\n\
            <p>The slowest one\n   is <b>edi</b>tor &amp; co&#46;</p>\n\
            <table><tr><td>core<td>713</table> R & D Gr&ouml;&szlig;e";
        let rendered = "Sales\nThe slowest one is editor & co.\ncore 713\nR & D Größe\n";
        for (selected, quote) in [
            (
                "The slowest one is editor",
                "The slowest one\n   is <b>edi</b>tor",
            ),
            ("slowest", "slowest"),
            ("editor & co.", "edi</b>tor &amp; co&#46;"),
            ("Sales\n\nThe", "Sales</h1>\n<!-- The slowest -->\n<p>The"),
            ("core 713", "core<td>713"),
            ("R & D", "R & D"),
            (" Größe ", "Gr&ouml;&szlig;e"),
        ] {
            let range = passage(source, rendered, selected).unwrap();
            assert_eq!(&source[range.clone()], quote, "{selected}");
            assert!(range.start > source.find("<h1").unwrap());
        }
    }

    #[test]
    fn a_passage_that_cannot_be_told_has_no_place() {
        let twice = "<p>one two</p><p>one two</p><p>aaa</p>";
        let rendered = "one two\none two\naaa\n";
        let find = |selected| passage(twice, rendered, selected);
        assert_eq!(find("one"), Err(NoPassage::Ambiguous));
        assert_eq!(find("aa"), Err(NoPassage::Ambiguous));
        assert!(find("two one").is_ok());
        for nothing in ["", " \n", "three", "<p>"] {
            assert_eq!(find(nothing), Err(NoPassage::Unknown));
        }
        // Whatever the rendering has read otherwise.
        let other = passage(twice, "one two\none two\n", "aaa");
        assert_eq!(other, Err(NoPassage::Unknown));
        let large = format!("<p>word</p>{}", " ".repeat(LARGEST));
        assert_eq!(passage(&large, "word", "word"), Err(NoPassage::Unknown));
    }

    /// Though the text would be the same, by chance or on purpose.
    #[test]
    fn a_document_with_unusual_parts_has_no_passages() {
        for part in [
            "&frac12;",
            "&copy",
            "&eacute;",
            "<!-->",
            "<!--->",
            "<!-- a --!> b -->",
            "<!-- a",
            "<![CDATA[a]]>",
            "<?php a ?>",
            "</ a>",
            "< a",
            "<",
            "<a",
            "<a b\"c>",
            "<textarea><!--</textarea>",
            "<noscript>a</noscript>",
            "<template>a</template>",
            "<plaintext>",
            "<script>a",
            "<script><!-- <script> </script> --></script>",
            "</title>",
            "<svg><style>a</style></svg>",
            "<title/>a</title>",
            "<title a='>'>a</title>",
            "<title>a <b>b</b></title>",
            "<q>a</q>",
            // The caption is not shown, and the script is.
            "<table><caption>a</caption><tr><td><script>a</script></table>",
            "<table><caption>a</caption></table>",
            "<table><tr><td><script>a</script></table>",
            "<pre><style>a</style></pre>",
            "<p><script type='application/json'>a</script></p>",
            "<p/><script>a</script>",
            "<p>b<script>a</script>",
            "<b><p></b><script>a</script>",
            "<p></ul><script>a</script>",
            "<ul><li><table></ul><script>a</script>",
            "</p><script>a</script>",
            "<svg><p></p><path/></svg><script>a</script>",
        ] {
            let source = format!("<p>word</p>{part}");
            let found = passage(&source, "word", "word");
            assert_eq!(found, Err(NoPassage::Unknown), "{part}");
        }
        // Also where the words of the source happen to be those that are shown.
        for part in ["<q>a</q>", "<table><caption>a</caption></table>"] {
            let source = format!("<p>word</p>{part}");
            let found = passage(&source, "word\na\n", "word");
            assert_eq!(found, Err(NoPassage::Unknown), "{part}");
        }
        for part in [
            "<svg><path d='M0 0'/></svg><style>a</style>",
            "<br/><script>a</script>",
            "<a b = 'c>'>",
            "<ul><li><p><li></ul><table><tr><td><dl><dt><dd></dl></table><script>a</script>",
            "<div><p></p></div></body><script>a</script></html>",
        ] {
            let source = format!("<p>word</p>{part}");
            assert_eq!(passage(&source, "word", "word"), Ok(3..7), "{part}");
        }
    }
}
