//! What a running document may do, the same for each engine.

/// What the document may do, as its response says it. Everything it is made of
/// has to be in it, inline or as `data:` and `blob:` addresses, or a file that
/// the app has read for it. Those are at the document's own origin, which only
/// the app answers for. Its scripts cannot fetch them.
///
/// Its own origin stays, so that `localStorage` works while the document is
/// open. Every opened document has an address of its own and the engine
/// forgets what it stored. Forms may be submitted to the document's own script,
/// which `form-action` keeps from going anywhere.
const CONTENT_SECURITY_POLICY: &str = "\
default-src 'none'; \
script-src 'self' 'unsafe-inline' 'unsafe-eval' data: blob:; \
style-src 'self' 'unsafe-inline' data: blob:; \
img-src 'self' data: blob:; \
font-src 'self' data: blob:; \
media-src data: blob:; \
worker-src data: blob:; \
connect-src data: blob:; \
frame-src 'none'; \
object-src 'none'; \
base-uri 'none'; \
form-action 'none'; \
sandbox allow-scripts allow-same-origin allow-forms";

/// Runs in the document and each of its frames before their own scripts, and
/// takes out what no policy covers: WebRTC, which talks to any address on its
/// own, the dialogs that let a document write files and keep access to folders,
/// and the color picker, which covers the whole screen. The gamepad is closed
/// by the policy as well, but libraries ask whether the function is there and
/// do not expect it to fail.
pub(super) const REMOVE_INTERFACES: &str = "\
for (const name of ['RTCPeerConnection', 'webkitRTCPeerConnection', \
'showOpenFilePicker', 'showSaveFilePicker', 'showDirectoryPicker', \
'EyeDropper']) delete window[name]; \
delete Navigator.prototype.getGamepads;";

/// Device, system and browser features a page could ask for. It may write to
/// the clipboard, which engines allow at a click only: a document's button for
/// copying is worth having, and the older way to copy knows no policy.
///
/// An engine allows what is not named here. `document.featurePolicy` lists that
/// in Chromium, and `tests/web_view.rs` prints what an update has added.
const PERMISSIONS_POLICY: &str = "\
accelerometer=(), ambient-light-sensor=(), attribution-reporting=(), \
bluetooth=(), browsing-topics=(), camera=(), captured-surface-control=(), \
clipboard-read=(), compute-pressure=(), deferred-fetch=(), \
deferred-fetch-minimal=(), digital-credentials-create=(), \
digital-credentials-get=(), direct-sockets=(), display-capture=(), \
encrypted-media=(), fullscreen=(), gamepad=(), geolocation=(), gyroscope=(), \
hid=(), identity-credentials-get=(), idle-detection=(), \
join-ad-interest-group=(), keyboard-map=(), language-detector=(), \
language-model=(), local-fonts=(), local-network=(), local-network-access=(), \
loopback-network=(), magnetometer=(), microphone=(), midi=(), \
on-device-speech-recognition=(), otp-credentials=(), payment=(), \
picture-in-picture=(), private-state-token-issuance=(), \
private-state-token-redemption=(), proofreader=(), \
publickey-credentials-create=(), publickey-credentials-get=(), rewriter=(), \
run-ad-auction=(), screen-wake-lock=(), serial=(), shared-storage=(), \
speaker-selection=(), storage-access=(), summarizer=(), translator=(), usb=(), \
web-app-installation=(), web-share=(), window-management=(), writer=(), \
xr-spatial-tracking=()";

/// The headers of the responses to a document: itself, and its files.
pub(super) fn headers(mime: &'static str) -> [(&'static str, &'static str); 7] {
    [
        ("Content-Type", mime),
        ("Content-Security-Policy", CONTENT_SECURITY_POLICY),
        ("Permissions-Policy", PERMISSIONS_POLICY),
        ("Referrer-Policy", "no-referrer"),
        ("X-DNS-Prefetch-Control", "off"),
        ("Cache-Control", "no-store"),
        ("X-Content-Type-Options", "nosniff"),
    ]
}

/// Only built-in playback markup receives a same-origin media resource.
/// Its scripts cannot make arbitrary requests or load host-supplied HTML.
pub(super) fn player_headers() -> [(&'static str, &'static str); 7] {
    let mut fields = headers("text/html; charset=utf-8");
    fields[1] = ("Content-Security-Policy", "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; media-src 'self'; base-uri 'none'; form-action 'none'; sandbox allow-scripts allow-same-origin");
    fields
}

/// Whether the document at `own` may be loaded from this address. A document
/// can give itself any address of its origin, and is loaded there `again`: in
/// place, or on a way back. Any other way there is a link to something that does
/// not exist.
pub(super) fn may_load(address: &str, origin: &str, own: &str, again: bool) -> bool {
    if again {
        is_own_address(address, origin)
    } else {
        address.split(['?', '#']).next() == Some(own)
    }
}

/// Whether an address belongs to the document, whose origin ends with a slash.
pub(super) fn is_own_address(address: &str, origin: &str) -> bool {
    address.starts_with(origin)
}

/// Whether a frame may show this. Its content comes from the document then.
pub(super) fn is_part_of_document(address: &str) -> bool {
    matches!(address, "about:blank" | "about:srcdoc")
}

#[cfg(test)]
mod tests {
    use super::{headers, is_own_address, is_part_of_document, may_load, CONTENT_SECURITY_POLICY};

    /// The directive's sources, or `None` where the policy does not name it.
    fn directive(name: &str) -> Option<Vec<&'static str>> {
        CONTENT_SECURITY_POLICY
            .split(';')
            .map(|directive| directive.split_whitespace().collect::<Vec<_>>())
            .find(|words| words.first() == Some(&name))
            .map(|words| words[1..].to_vec())
    }

    #[test]
    fn a_document_is_told_of_no_address_but_its_own_content() {
        assert_eq!(directive("default-src"), Some(vec!["'none'"]));
        for policy in CONTENT_SECURITY_POLICY.split(';') {
            let mut words = policy.split_whitespace();
            let name = words.next().unwrap();
            if name == "sandbox" {
                continue;
            }
            let has_files = ["script-src", "style-src", "img-src", "font-src"].contains(&name);
            for source in words {
                if source == "'self'" && has_files {
                    continue;
                }
                assert!(
                    [
                        "'none'",
                        "'unsafe-inline'",
                        "'unsafe-eval'",
                        "data:",
                        "blob:"
                    ]
                    .contains(&source),
                    "{name} allows {source}"
                );
            }
        }
        for closed in ["frame-src", "object-src", "base-uri", "form-action"] {
            assert_eq!(directive(closed), Some(vec!["'none'"]), "{closed}");
        }
        let sandbox = directive("sandbox").unwrap();
        for way_out in [
            "allow-popups",
            "allow-top-navigation",
            "allow-top-navigation-by-user-activation",
            "allow-downloads",
            "allow-modals",
            "allow-pointer-lock",
        ] {
            assert!(!sandbox.contains(&way_out), "{way_out}");
        }
        // A header that breaks a line would end the headers early.
        for (name, value) in headers("text/css") {
            assert!(!name.contains(['\r', '\n']) && !value.contains(['\r', '\n']));
        }
    }

    #[test]
    fn only_a_builtin_player_can_read_its_media_resource() {
        assert!(super::player_headers()[1].1.contains("media-src 'self'"));
        let document = headers("text/html")[1].1;
        assert!(!document.contains("media-src 'self'"));
        assert!(document.contains("media-src data: blob:"));
    }

    #[test]
    fn a_document_is_loaded_from_its_own_address_only() {
        let origin = "https://0123.invalid/";
        let own = "https://0123.invalid/docs/a%20b.html";
        for place in ["", "#part", "?tab=2", "?tab=2#part"] {
            let address = format!("{own}{place}");
            assert!(may_load(&address, origin, own, false));
            assert!(may_load(&address, origin, own, true));
        }
        // Where the document has moved itself to.
        for place in ["", "chapter/2", "elsewhere?tab=2", "docs/other.html"] {
            let address = format!("{origin}{place}");
            assert!(!may_load(&address, origin, own, false));
            assert!(may_load(&address, origin, own, true));
        }
        for other in [
            "https://example.com/?https://0123.invalid/",
            "http://0123.invalid/",
            "https://4567.invalid/",
            "https://0123.invalid.example/",
            "file:///c:/",
            "about:blank",
            "",
        ] {
            assert!(!is_own_address(other, origin), "{other}");
            assert!(!may_load(other, origin, own, false) && !may_load(other, origin, own, true));
        }
    }

    #[test]
    fn a_frame_shows_only_what_the_document_holds() {
        assert!(is_part_of_document("about:srcdoc"));
        assert!(!is_part_of_document("https://example.com/"));
        assert!(!is_part_of_document("data:text/html,x"));
    }
}
