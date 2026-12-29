//! Replace literal references in the engine's copy only. A second, bounded
//! request can include images and fonts named by a linked stylesheet.
use super::*;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use html_assets::Kind;
use regex::Regex;
use std::ops::Range;

const MAX_USES: usize = 256;
const MAX_ADDED: usize = 2 * html_assets::TOTAL;

struct Reference {
    range: Range<usize>,
    source: String,
}

fn local(source: &str) -> Option<Kind> {
    if source.len() > html_assets::SRC_LIMIT
        || source.starts_with('/')
        || source.contains([':', '\\'])
        || source.chars().any(char::is_control)
    {
        return None;
    }
    html_assets::kind(source)
}

fn css_references(css: &str, offset: usize, sheet: &str, found: &mut Vec<Reference>) {
    static URL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?is)/\*.*?\*/|\burl\(\s*(?:"([^"]+)"|'([^']+)'|([^\s"')]+))\s*\)"#).unwrap()
    });
    let parent = sheet
        .split(['?', '#'])
        .next()
        .and_then(|path| path.rsplit_once('/'));
    for matched in URL.captures_iter(css) {
        if found.len() >= MAX_USES {
            break;
        }
        let Some(value) = (1..=3).find_map(|i| matched.get(i)) else {
            continue;
        };
        let src = value.as_str().trim();
        if !matches!(local(src), Some(Kind::Image | Kind::Font)) {
            continue;
        }
        let source = match parent {
            Some((dir, _)) => format!("{dir}/{src}"),
            None => src.to_owned(),
        };
        if source.len() <= html_assets::SRC_LIMIT {
            found.push(Reference {
                range: offset + value.start()..offset + value.end(),
                source,
            });
        }
    }
}

fn references(html: &str, engine: bool) -> Vec<Reference> {
    static TAG: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?is)<!--.*?-->|<([a-z][a-z0-9:-]*)\b(?:[^<>"']|"[^"]*"|'[^']*')*>"#).unwrap()
    });
    static ATTR: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?i)\s+([^\s=/>]+)\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'=<>\x60]+))"#).unwrap()
    });
    static END_SCRIPT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)</script\s*>").unwrap());
    static END_STYLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)</style\s*>").unwrap());
    let mut found = Vec::new();
    let mut cursor = 0;
    while let Some(tag) = TAG.captures_at(html, cursor) {
        let span = tag.get(0).unwrap();
        cursor = span.end();
        let Some(name) = tag.get(1) else { continue };
        let name = name.as_str().to_ascii_lowercase();
        let mut link = None;
        let mut stylesheet = false;
        for attr in ATTR.captures_iter(span.as_str()) {
            let Some(value) = (2..=4).find_map(|i| attr.get(i)) else {
                continue;
            };
            let attr_name = attr[1].to_ascii_lowercase();
            if attr_name == "style" && engine {
                css_references(value.as_str(), span.start() + value.start(), "", &mut found);
            } else if attr_name == "rel" {
                stylesheet = value
                    .as_str()
                    .split_ascii_whitespace()
                    .any(|s| s.eq_ignore_ascii_case("stylesheet"));
            } else if link.is_none()
                && matches!(
                    (name.as_str(), attr_name.as_str()),
                    ("img" | "script", "src") | ("link", "href")
                )
            {
                link = Some(value);
            }
        }
        if let Some(value) = link {
            let src = value.as_str().trim();
            let wanted = match name.as_str() {
                "img" => Some(Kind::Image),
                "script" if engine => Some(Kind::Script),
                "link" if engine && stylesheet => Some(Kind::Style),
                _ => None,
            };
            if wanted.is_some() && local(src) == wanted && found.len() < MAX_USES {
                found.push(Reference {
                    range: span.start() + value.start()..span.start() + value.end(),
                    source: src.into(),
                });
            }
        }
        if found.len() >= MAX_USES {
            break;
        }
        // Never interpret strings in scripts as extra file requests.
        let end = match name.as_str() {
            "script" => &END_SCRIPT,
            "style" => &END_STYLE,
            _ => continue,
        };
        let Some(close) = end.find_at(html, cursor) else {
            break;
        };
        if name == "style" && engine {
            css_references(&html[cursor..close.start()], cursor, "", &mut found);
        }
        cursor = close.end();
    }
    found.sort_unstable_by_key(|r| r.range.start);
    found
}

fn extend(sources: &mut Vec<String>, refs: Vec<Reference>) {
    for reference in refs {
        if sources.len() == html_assets::COUNT {
            break;
        }
        if !sources.contains(&reference.source) {
            sources.push(reference.source);
        }
    }
}

pub(super) fn sources(html: &str, engine: bool) -> Vec<String> {
    let mut sources = Vec::new();
    extend(&mut sources, references(html, engine));
    sources
}

fn replace(
    text: &str,
    references: Vec<Reference>,
    urls: &HashMap<String, String>,
    left: &mut usize,
) -> Option<String> {
    let mut copy = String::new();
    let mut cursor = 0;
    for Reference { range, source } in references {
        let Some(url) = urls.get(&source).filter(|url| url.len() <= *left) else {
            continue;
        };
        *left -= url.len();
        copy.push_str(&text[cursor..range.start]);
        copy.push_str(url);
        cursor = range.end;
    }
    if cursor == 0 {
        return None;
    }
    copy.push_str(&text[cursor..]);
    Some(copy)
}

pub(super) enum ResultSet {
    Follow(Vec<String>),
    Ready {
        images: HashMap<String, Arc<Image>>,
        embedded: Option<Arc<str>>,
        loaded: usize,
    },
}

pub(super) fn prepare(
    html: &str,
    sources: &[String],
    reply: &[u8],
    follow: bool,
) -> Option<ResultSet> {
    let mut data = serde_json::from_slice::<HashMap<String, String>>(reply).ok()?;
    let mut remaining = html_assets::TOTAL;
    let mut images = HashMap::new();
    let mut urls = HashMap::new();
    let mut sheets = Vec::new();
    let mut next = sources.to_vec();
    for src in sources {
        let Some(encoded) = data
            .remove(src)
            .filter(|s| s.len() <= 2 * html_assets::SINGLE)
        else {
            continue;
        };
        let Ok(bytes) = STANDARD.decode(&encoded) else {
            continue;
        };
        if bytes.len() > remaining.min(html_assets::SINGLE) {
            continue;
        }
        let Some(mime) = html_assets::mime(src, &bytes) else {
            continue;
        };
        remaining -= bytes.len();
        if mime == "text/css" {
            let css = String::from_utf8(bytes).ok()?;
            let mut refs = Vec::new();
            css_references(&css, 0, src, &mut refs);
            if follow {
                extend(&mut next, refs);
            }
            sheets.push((src, css));
            continue;
        }
        let format = match mime {
            "image/png" => Some(ImageFormat::Png),
            "image/jpeg" => Some(ImageFormat::Jpeg),
            "image/gif" => Some(ImageFormat::Gif),
            "image/webp" => Some(ImageFormat::Webp),
            _ => None,
        };
        if let Some(format) = format {
            images.insert(src.clone(), Arc::new(Image::from_bytes(format, bytes)));
        }
        urls.insert(src.clone(), format!("data:{mime};base64,{encoded}"));
    }
    if next.len() > sources.len() {
        return Some(ResultSet::Follow(next));
    }
    let mut css_left = MAX_ADDED;
    for (src, css) in sheets {
        let mut refs = Vec::new();
        css_references(&css, 0, src, &mut refs);
        let css = replace(&css, refs, &urls, &mut css_left).unwrap_or(css);
        urls.insert(
            src.clone(),
            format!("data:text/css;base64,{}", STANDARD.encode(css)),
        );
    }
    let mut left = MAX_ADDED;
    let embedded = if crate::web_view::WebView::is_available() {
        replace(html, references(html, true), &urls, &mut left).map(Arc::from)
    } else {
        None
    };
    Some(ResultSet::Ready {
        images,
        embedded,
        loaded: urls.len(),
    })
}

#[cfg(test)]
mod tests {
    use super::{prepare, references, replace, sources, HashMap, ResultSet};
    #[test]
    fn only_literal_references_of_the_right_kind_are_requested() {
        let html = r#"<img src='a.png'><IMG alt="src='fake'" SRC = ../b.webp>
          <img data-src="skip"><img src="https://host/c.gif"><img src="/etc/passwd">
          <!-- <img src='comment.png'> --><script>let x="<img src='script.png'>"</script>
          <script src="lib.js?v=3"></script><script src='bad.png'></script>
          <link href="theme/base.css" rel="stylesheet"><link href="ignored.css">
          <style>/*url(skip.png)*/ @font-face {src:url('fonts/a.woff2')}</style>
          <div style="background:url(art.jpg)"></div>"#;
        assert_eq!(
            sources(html, true),
            [
                "a.png",
                "../b.webp",
                "lib.js?v=3",
                "theme/base.css",
                "fonts/a.woff2",
                "art.jpg"
            ]
        );
        assert_eq!(sources(html, false), ["a.png", "../b.webp"]);
    }

    #[test]
    fn repeated_assets_are_bounded_and_typed() {
        let mut urls = HashMap::new();
        urls.insert("x.js".into(), "data:abc".to_string());
        let html = "<script src='x.js'></script>".repeat(300);
        let mut left = 20;
        assert_eq!(
            replace(&html, references(&html, true), &urls, &mut left)
                .unwrap()
                .matches("data:abc")
                .count(),
            2
        );
        let result = prepare(
            &html,
            &["x.js".into()],
            br#"{"x.js":"/w==","extra.js":"YQ=="}"#,
            true,
        )
        .unwrap();
        assert!(matches!(
            result,
            ResultSet::Ready {
                loaded: 0,
                embedded: None,
                ..
            }
        ));
    }
}
