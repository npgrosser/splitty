//! An HTML document with the local files that it may use, the same for each
//! engine. The app has read them, and answers from here whatever the document
//! requests of its own address.
use super::policy;
use gpui_kit::{Image, ImageFormat};
use splitty_client_core::document::html_assets::{self, Kind, Unresolved};
use std::{collections::BTreeMap, sync::Arc};

/// The files by their paths below the granted folder.
pub(crate) type Files = BTreeMap<String, File>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct File {
    mime: &'static str,
    body: Body,
}

/// The rendered view shows the same images, so they are held only once.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Body {
    Image(Arc<Image>),
    Other(Arc<[u8]>),
}

impl File {
    /// Takes over what is in the file at `path`, if it is what its name says.
    pub(crate) fn new(path: &str, bytes: &[u8]) -> Option<Self> {
        let mime = html_assets::mime(path, bytes)?;
        let format = match mime {
            "image/png" => Some(ImageFormat::Png),
            "image/jpeg" => Some(ImageFormat::Jpeg),
            "image/gif" => Some(ImageFormat::Gif),
            "image/webp" => Some(ImageFormat::Webp),
            _ => None,
        };
        let body = match format {
            Some(format) => Body::Image(Arc::new(Image::from_bytes(format, bytes.to_vec()))),
            None => Body::Other(bytes.into()),
        };
        Some(Self { mime, body })
    }

    pub(crate) fn bytes(&self) -> &[u8] {
        match &self.body {
            Body::Image(image) => &image.bytes,
            Body::Other(bytes) => bytes,
        }
    }

    pub(crate) fn image(&self) -> Option<&Arc<Image>> {
        match &self.body {
            Body::Image(image) => Some(image),
            Body::Other(_) => None,
        }
    }

    /// The text of a stylesheet.
    pub(crate) fn stylesheet(&self) -> Option<&str> {
        match self.mime {
            "text/css" => std::str::from_utf8(self.bytes()).ok(),
            _ => None,
        }
    }
}

/// A document as its file has it, and what it may use. Cheap to clone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct HtmlDocument {
    pub text: Arc<str>,
    /// Where it lies below the granted folder. Its references start there.
    pub path: Arc<str>,
    pub files: Arc<Files>,
}

/// A document that stands by itself.
impl<T: Into<Arc<str>>> From<T> for HtmlDocument {
    fn from(text: T) -> Self {
        Self {
            text: text.into(),
            path: "".into(),
            files: Arc::default(),
        }
    }
}

/// The answer to a request for an address.
#[cfg_attr(
    any(
        not(any(target_os = "macos", target_os = "windows")),
        all(test, feature = "ui-test-support")
    ),
    allow(dead_code, reason = "this build has no engine that asks")
)]
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Answer<'a> {
    pub status: u16,
    pub reason: &'static str,
    /// What the body is. Without it there is none.
    pub mime: Option<&'static str>,
    pub body: &'a [u8],
}

#[cfg_attr(
    any(
        not(any(target_os = "macos", target_os = "windows")),
        all(test, feature = "ui-test-support")
    ),
    allow(dead_code, reason = "this build has no engine that asks")
)]
impl HtmlDocument {
    /// The document's address below its `origin`, which ends with a slash.
    pub(super) fn address(&self, origin: &str) -> String {
        format!("{origin}{}", html_assets::address(&self.path))
    }

    /// What there is at `address`: a file that was read for the document, or
    /// the document, which can give itself any other address of its origin. A
    /// file that was not read is missing there, and nothing is anywhere else.
    pub(super) fn answer(&self, address: &str, origin: &str) -> Answer<'_> {
        let refusal = |status, reason| Answer {
            status,
            reason,
            mime: None,
            body: &[],
        };
        if !policy::is_own_address(address, origin) {
            return refusal(403, "Forbidden");
        }
        let path = html_assets::requested(&address[origin.len()..]).unwrap_or_default();
        let (mime, body) = match self.files.get(&path) {
            Some(file) => (file.mime, file.bytes()),
            None if html_assets::kind(&path).is_some() => return refusal(404, "Not Found"),
            None => ("text/html; charset=utf-8", self.text.as_bytes()),
        };
        Answer {
            status: 200,
            reason: "OK",
            mime: Some(mime),
            body,
        }
    }
}

/// A file that a document names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Reference {
    /// As the document names it, from its own place.
    pub source: String,
    /// Below the granted folder.
    pub path: String,
}

/// Where a reference leads from the document at `document`, if it is to a file
/// of this kind.
pub(crate) fn refer(document: &str, source: &str, kind: Kind) -> Result<Reference, Unresolved> {
    let source = source.trim();
    let path = html_assets::locate(document, source)?;
    if html_assets::kind(&path) != Some(kind) || source.len() > html_assets::SRC_LIMIT {
        return Err(Unresolved::Unsupported);
    }
    Ok(Reference {
        source: source.to_owned(),
        path,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";

    #[test]
    fn a_document_gets_itself_and_the_files_that_were_read_for_it() {
        let origin = "https://0123.invalid/";
        let files = [
            ("art/a b.png", PNG),
            ("site/main.css", b"p{}"),
            ("lib.js#1/c.png", PNG),
        ];
        let document = HtmlDocument {
            text: "<p>report".into(),
            path: "site/pages/\u{dc}bersicht 1.html".into(),
            files: Arc::new(
                files
                    .iter()
                    .map(|(path, bytes)| (path.to_string(), File::new(path, bytes).unwrap()))
                    .collect(),
            ),
        };
        let own = document.address(origin);
        assert_eq!(own, format!("{origin}site/pages/%C3%9Cbersicht%201.html"));
        let answer = |address: &str| {
            let answer = document.answer(address, origin);
            (answer.status, answer.mime, answer.body.to_vec())
        };
        let page = (200, Some("text/html; charset=utf-8"), b"<p>report".to_vec());
        for address in [&own, origin, "https://0123.invalid/moved?tab=2"] {
            assert_eq!(answer(address), page, "{address}");
        }
        let image = (200, Some("image/png"), PNG.to_vec());
        for address in ["art/a%20b.png", "art/a%20b.png?v=2", "lib.js%231/c.png"] {
            assert_eq!(answer(&format!("{origin}{address}")), image, "{address}");
        }
        let sheet = (200, Some("text/css"), b"p{}".to_vec());
        assert_eq!(answer(&format!("{origin}site/main.css")), sheet);
        for address in ["art/other.png", "site/pages/main.css", "lib.js"] {
            let missing = (404, None, Vec::new());
            assert_eq!(answer(&format!("{origin}{address}")), missing, "{address}");
        }
        for address in ["https://example.com/art/a%20b.png", "about:blank", ""] {
            assert_eq!(answer(address), (403, None, Vec::new()), "{address}");
        }
    }

    #[test]
    fn a_file_is_what_its_name_says() {
        assert!(File::new("a.png", b"<svg>").is_none());
        assert!(File::new("a.js", &[0xff]).is_none());
        let image = File::new("a.png", PNG).unwrap();
        assert!(image.image().is_some() && image.stylesheet().is_none());
        let sheet = File::new("a.css", b"p{}").unwrap();
        assert!(sheet.image().is_none());
        assert_eq!(sheet.stylesheet(), Some("p{}"));
    }

    #[test]
    fn a_reference_is_to_a_file_of_its_kind() {
        let refer = |source, kind| refer("pages/a.html", source, kind).map(|it| it.path);
        assert_eq!(refer(" ../a.png ", Kind::Image).as_deref(), Ok("a.png"));
        assert_eq!(refer("a.png", Kind::Script), Err(Unresolved::Unsupported));
        assert_eq!(refer("../../a.png", Kind::Image), Err(Unresolved::Outside));
    }
}
