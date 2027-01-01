//! Web pages in viewer panes (`page-panes`). The service checks an address and
//! keeps it, and never requests it. Also how `open_viewer` names documents.
//!
//! In a record a page is a `text` that is its address, so a version that knows
//! no pages still reads the record. `open_viewer` names a page as a kind of
//! its own, which such a version refuses. So it does with several pictures.
use super::state::{TextFormat, ViewerSource, VIEWER_PATH_LIMIT, VIEWER_TITLE_LIMIT};
use super::validate::is_invisible;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// The host with its port, and what follows it, of an address over HTTP.
fn parts(address: &str) -> Option<(&str, &str)> {
    let rest = address
        .strip_prefix("http://")
        .or_else(|| address.strip_prefix("https://"))?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    Some(rest.split_at(end))
}

/// The name or number of a host, and its port.
fn name_and_port(host: &str) -> (&str, Option<&str>) {
    match host.rfind(':').filter(|_| !host.ends_with(']')) {
        Some(at) => (&host[..at], Some(&host[at + 1..])),
        None => (host, None),
    }
}

/// Whether `host` is a name or an IP address, with a port or without one.
fn is_host(host: &str) -> bool {
    let (name, port) = name_and_port(host);
    let is_number = |text: &str| text.bytes().all(|byte| byte.is_ascii_digit());
    let is_port = |port: &str| is_number(port) && port.parse::<u16>().is_ok_and(|port| port > 0);
    if !port.is_none_or(is_port) {
        return false;
    }
    if let Some(name) = name.strip_prefix('[') {
        let number = name.strip_suffix(']');
        return number.is_some_and(|number| number.parse::<Ipv6Addr>().is_ok());
    }
    let is_letter = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.');
    // Browsers read a name that ends in a number as an address.
    let last = name.rsplit('.').next().unwrap_or_default();
    let is_named = !last.is_empty() && !is_number(last) && !last.starts_with("0x");
    name.chars().all(is_letter) && (is_named || name.parse::<Ipv4Addr>().is_ok())
}

/// Whether a page pane may name `address`: absolute, over `http` or `https`,
/// with the name or IP address of a host, without user name and password, at
/// most [`VIEWER_PATH_LIMIT`] bytes long, and without spaces, backslashes,
/// control characters and invisible formatting characters.
pub fn page_address_is_valid(address: &str) -> bool {
    parts(address).is_some_and(|(host, _)| is_host(host))
        && address.len() <= VIEWER_PATH_LIMIT
        && !address
            .chars()
            .any(|c| c == '\\' || c.is_whitespace() || c.is_control() || is_invisible(c))
}

/// `address` with `localhost` for the machine's own addresses, or nothing where
/// it names another machine. A name below `localhost` stays, since a server may
/// tell its sites apart by it.
pub fn page_of_this_machine(address: &str) -> Option<String> {
    let (host, rest) = parts(address).filter(|_| page_address_is_valid(address))?;
    let (name, _) = name_and_port(host);
    let port = &host[name.len()..];
    let name = name.to_ascii_lowercase();
    let number = name.trim_start_matches('[').trim_end_matches(']');
    let is_own_number = number
        .parse::<IpAddr>()
        .is_ok_and(|address| address.is_loopback() || address.is_unspecified());
    let name = if is_own_number { "localhost" } else { &name };
    let scheme = &address[..address.len() - host.len() - rest.len()];
    (name == "localhost" || name.ends_with(".localhost"))
        .then(|| format!("{scheme}{name}{port}{rest}"))
}

impl ViewerSource {
    /// The page at `address`, titled with its host and path. Without a path it
    /// is the root, as for a browser, so that both ways to write it are one page.
    pub fn page(address: impl Into<String>) -> Self {
        let mut text = address.into();
        let end_of_host = parts(&text)
            .filter(|(_, rest)| !rest.starts_with('/'))
            .map(|(_, rest)| text.len() - rest.len());
        if let Some(end) = end_of_host {
            text.insert(end, '/');
        }
        let (host, rest) = parts(&text).unwrap_or((&text, ""));
        let path = rest.split(['?', '#']).next().unwrap_or_default();
        let title = format!("{host}{}", path.trim_end_matches('/'));
        Self::Text {
            title: title.chars().take(VIEWER_TITLE_LIMIT).collect(),
            text,
            format: None,
            diff: None,
            page: true,
        }
    }

    /// The address of the page that this names.
    pub fn page_address(&self) -> Option<&str> {
        match self {
            Self::Text {
                text, page: true, ..
            } => Some(text),
            _ => None,
        }
    }
}

/// A document as `open_viewer` names it.
#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Opened {
    File {
        path: String,
    },
    Pictures {
        paths: Vec<String>,
    },
    Text {
        title: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        format: Option<TextFormat>,
    },
    Diff(super::diff::Comparison),
    Page {
        address: String,
    },
}

pub(super) fn serialize<S: Serializer>(
    source: &ViewerSource,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    match source.clone() {
        ViewerSource::File { path, more } if more.is_empty() => Opened::File { path },
        ViewerSource::File { path, mut more } => {
            more.insert(0, path);
            Opened::Pictures { paths: more }
        }
        ViewerSource::Text {
            diff: Some(diff), ..
        } => Opened::Diff(diff),
        ViewerSource::Text {
            text: address,
            page: true,
            ..
        } => Opened::Page { address },
        ViewerSource::Text {
            title,
            text,
            format,
            diff: None,
            page: false,
        } => Opened::Text {
            title,
            text,
            format,
        },
    }
    .serialize(serializer)
}

pub(super) fn deserialize<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<ViewerSource, D::Error> {
    Ok(match Opened::deserialize(deserializer)? {
        Opened::File { path } => ViewerSource::file(path),
        Opened::Pictures { mut paths } if paths.len() > 1 => ViewerSource::File {
            path: paths.remove(0),
            more: paths,
        },
        Opened::Pictures { .. } => {
            return Err(serde::de::Error::custom("pictures are two or more"));
        }
        Opened::Text {
            title,
            text,
            format,
        } => ViewerSource::Text {
            title,
            text,
            format,
            diff: None,
            page: false,
        },
        Opened::Diff(diff) => diff.source(),
        Opened::Page { address } => ViewerSource::page(address),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mux::ScreenOp;
    use serde_json::json;

    /// page-panes, Page Panes (An address of another scheme).
    #[test]
    fn a_page_has_an_address_over_http_and_nothing_hidden_in_it() {
        for address in [
            "http://localhost:5173/",
            "https://localhost",
            "http://[::1]:8080/a?b=c#d",
            "https://example.com/a%20b?mail=me@example.com",
            "http://my_shop.dev-1:65535",
            "http://192.168.0.1/",
        ] {
            assert!(page_address_is_valid(address), "{address}");
        }
        let long = format!("http://localhost/{}", "a".repeat(VIEWER_PATH_LIMIT));
        for address in [
            "",
            "localhost:5173",
            "HTTP://localhost/",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "http://",
            "http:///path",
            "https://:80/",
            "http://localhost:99999/",
            "http://localhost:0/",
            "http://localhost:+80/",
            "http://localhost:",
            "http://localhost:port/",
            "http://localhost:80:80/",
            "http://[nobody]/",
            "http://[::1/",
            "http://::1/",
            "http://1.2.3.4.5/",
            "http://256.0.0.1/",
            "http://0x7f000001/",
            "http://localhos%74/",
            "http://user:secret@localhost/",
            "http://localhost\\@example.com/",
            "http://localhost/a b",
            "http://localhost/\n",
            "http://localhost/\u{202e}",
            &long,
        ] {
            assert!(!page_address_is_valid(address), "{address}");
            assert_eq!(page_of_this_machine(address), None, "{address}");
        }
    }

    /// cli, Open A Page In A Pane (An address elsewhere).
    #[test]
    fn every_name_of_this_machine_becomes_localhost() {
        for (address, named) in [
            ("http://localhost:5173/a?b#c", "http://localhost:5173/a?b#c"),
            ("https://LOCALHOST", "https://localhost"),
            ("http://127.0.0.1:80/", "http://localhost:80/"),
            ("http://127.1.2.3", "http://localhost"),
            ("http://0.0.0.0:3000?a", "http://localhost:3000?a"),
            ("http://[::1]:8080/", "http://localhost:8080/"),
            ("http://[::]/", "http://localhost/"),
            ("http://Shop.localhost:80/", "http://shop.localhost:80/"),
        ] {
            assert_eq!(page_of_this_machine(address).as_deref(), Some(named));
        }
        for address in [
            "https://example.com/",
            "http://localhost.example.com/",
            "http://example.com/?http://localhost/",
            "http://192.168.0.1:8080/",
            "http://localhost:80:80/",
        ] {
            let named = page_of_this_machine(address);
            assert!(named.is_none(), "{address}: {named:?}");
        }
    }

    /// page-panes, Page Panes: what a version without pages reads of a record,
    /// and what it refuses.
    #[test]
    fn a_record_shows_a_page_as_the_text_of_its_address_and_an_op_does_not() {
        let page = ViewerSource::page("http://localhost:5173/admin/?tab=2");
        let record = json!({
            "kind": "text", "title": "localhost:5173/admin",
            "text": "http://localhost:5173/admin/?tab=2", "page": true,
        });
        assert_eq!(serde_json::to_value(&page).unwrap(), record);
        assert_eq!(
            serde_json::from_value::<ViewerSource>(record).unwrap(),
            page
        );
        assert_eq!(
            page.page_address(),
            Some("http://localhost:5173/admin/?tab=2")
        );

        let op = json!({
            "type": "open_viewer",
            "source": {"kind": "page", "address": "http://localhost:5173/admin/?tab=2"},
        });
        let read: ScreenOp = serde_json::from_value(op.clone()).unwrap();
        assert!(matches!(&read, ScreenOp::OpenViewer { source, .. } if *source == page));
        assert_eq!(serde_json::to_value(&read).unwrap(), op);

        // So it is with several pictures.
        let pictures = ViewerSource::File {
            path: "/w/a.png".into(),
            more: vec!["/w/b.png".into()],
        };
        let record = json!({"kind": "file", "path": "/w/a.png", "more": ["/w/b.png"]});
        assert_eq!(serde_json::to_value(&pictures).unwrap(), record);
        let op = json!({
            "type": "open_viewer",
            "source": {"kind": "pictures", "paths": ["/w/a.png", "/w/b.png"]},
        });
        let read: ScreenOp = serde_json::from_value(op.clone()).unwrap();
        assert!(matches!(&read, ScreenOp::OpenViewer { source, .. } if *source == pictures));
        assert_eq!(serde_json::to_value(&read).unwrap(), op);
        for paths in [json!([]), json!(["/w/a.png"])] {
            let source = json!({"kind": "pictures", "paths": paths});
            let op = json!({"type": "open_viewer", "source": source});
            assert!(serde_json::from_value::<ScreenOp>(op).is_err());
        }

        let text = json!({"kind": "text", "title": "Plan", "text": "1.", "format": "markdown"});
        let op = json!({"type": "open_viewer", "source": text});
        let read: ScreenOp = serde_json::from_value(op.clone()).unwrap();
        assert_eq!(serde_json::to_value(&read).unwrap(), op);
        let ScreenOp::OpenViewer { source, .. } = read else {
            unreachable!()
        };
        assert_eq!(serde_json::to_value(&source).unwrap(), text);
        assert_eq!(source.page_address(), None);
    }
}
