//! The addresses of page panes (`page-panes`).
//!
//! `localhost` in a page's address is the machine of its pane. A window loads
//! such a page of a host through the host's forward of that port, which is a
//! port of the window's own computer.
use crate::external_links::{is_own_machine, WebUrl};
use url::Url;

/// Where this computer reaches a port of a host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Way {
    port: u16,
    host: String,
    local: u16,
}

impl Way {
    /// The way to the host's `port` through a forward that listens on `local`
    /// at the address `bind`.
    pub fn new(port: u16, bind: std::net::IpAddr, local: u16) -> Self {
        let host = splitty_core::native_api::forwards::browser_host(bind);
        Self { port, host, local }
    }

    /// The port at the host.
    pub fn port(&self) -> u16 {
        self.port
    }

    /// Where this computer loads the host's `address` from, if the way leads
    /// there.
    pub fn here(&self, address: &WebUrl) -> Option<WebUrl> {
        (own_port(address)? == self.port).then(|| at(address, &self.host, self.local))?
    }

    /// The host's address of what this computer has loaded from `address`.
    pub fn there(&self, address: &WebUrl) -> WebUrl {
        Url::parse(address.as_str())
            .ok()
            .filter(|url| self.is_used_by(url))
            .and_then(|_| at(address, "localhost", self.port))
            .unwrap_or_else(|| address.clone())
    }

    /// Whether an address of this computer leads through it.
    fn is_used_by(&self, url: &Url) -> bool {
        let is_host = url.host_str().is_some_and(|host| {
            host == self.host || is_localhost(&self.host) && is_below_localhost(host)
        });
        is_host && url.port_or_known_default() == Some(self.local)
    }
}

/// The ways to its host's ports that a pane has used, the latest last, each
/// with whether its forward is still there.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Ways(Vec<(Way, bool)>);

impl FromIterator<Way> for Ways {
    fn from_iter<I: IntoIterator<Item = Way>>(ways: I) -> Self {
        Self(ways.into_iter().map(|way| (way, true)).collect())
    }
}

impl Ways {
    /// The pane goes through `way` from now on.
    pub fn take(&mut self, way: Way) {
        self.0.retain(|(used, _)| *used != way);
        self.0.push((way, true));
    }

    /// Notes which forwards are still there, and returns the host's ports of
    /// those that have ended. Anything can listen at their local ports now.
    pub fn note_ended(&mut self, is_there: impl Fn(&Way) -> bool) -> Vec<u16> {
        let ways = self.0.iter_mut();
        let ended = ways.filter(|(way, is_open)| *is_open && !is_there(way));
        ended
            .map(|(way, is_open)| {
                *is_open = false;
                way.port
            })
            .collect()
    }

    /// Whether the forward that the pane has used last for the host's `port`
    /// has ended.
    pub fn has_ended(&self, port: u16) -> bool {
        self.latest(port).is_some_and(|(_, is_open)| !is_open)
    }

    fn latest(&self, port: u16) -> Option<&(Way, bool)> {
        self.0.iter().rev().find(|(way, _)| way.port == port)
    }

    /// The way that an address of this computer leads through.
    fn of(&self, url: &Url) -> Option<&Way> {
        let mut ways = self.0.iter().rev().map(|(way, _)| way);
        ways.find(|way| way.is_used_by(url))
    }

    /// Whether `way` still leads to the host, and is the latest to its port.
    fn is_open(&self, way: &Way) -> bool {
        matches!(self.latest(way.port), Some((latest, true)) if latest == way)
    }
}

/// Whether it is how this computer's browsers name the computer itself.
fn is_localhost(host: &str) -> bool {
    matches!(host, "localhost" | "[::1]")
}

/// Whether it is a name like `shop.localhost`. Every system leads it to itself,
/// and a server may tell its sites apart by it.
fn is_below_localhost(host: &str) -> bool {
    host.ends_with(".localhost")
}

/// The same address at another host and port. A name below `localhost` stays,
/// unless `host` is an address that the name does not lead to.
fn at(address: &WebUrl, host: &str, port: u16) -> Option<WebUrl> {
    let mut url = Url::parse(address.as_str()).ok()?;
    if !is_localhost(host) || !url.host_str().is_some_and(is_below_localhost) {
        url.set_host(Some(host)).ok()?;
    }
    url.set_port(Some(port)).ok()?;
    WebUrl::parse(url.as_str())
}

/// The port of the pane's own machine that an address leads to, if it does.
pub fn own_port(address: &WebUrl) -> Option<u16> {
    address
        .is_loopback_or_unspecified()
        .then(|| address.port_or_known_default())?
}

/// The server of an address, the same for each name of the pane's machine and
/// for each protocol.
pub fn server(address: &WebUrl) -> String {
    let port = address.port_or_known_default().unwrap_or_default();
    let url = Url::parse(address.as_str()).ok();
    match url.as_ref().and_then(Url::host_str) {
        Some(host) if own_port(address).is_none() => format!("{host}:{port}"),
        _ => own_server(port),
    }
}

/// The name that [`server`] has for a port of the pane's own machine.
pub fn own_server(port: u16) -> String {
    format!("localhost:{port}")
}

/// The machine whose `localhost` the page of a pane means.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Home {
    /// The window's own computer.
    Here,
    /// A host, with the ways that the pane has used.
    Host(Ways),
}

/// What a window does with an address that a page goes to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Next {
    /// The engine loads it.
    Load,
    /// It is the host's, and no way that the pane has used leads there now.
    Host(WebUrl),
    /// No page has it.
    Refuse,
}

impl Home {
    /// Decides about an address as an engine names it.
    pub fn next(&self, address: &str) -> Next {
        let Ok(url) = Url::parse(address) else {
            return Next::Refuse;
        };
        if !matches!(url.scheme(), "http" | "https") {
            return Next::Refuse;
        }
        let Self::Host(ways) = self else {
            return Next::Load;
        };
        let way = ways.of(&url);
        // Any other port of `localhost` would be one of the user's computer.
        let is_elsewhere = way.is_none() && !is_own_machine(&url);
        if is_elsewhere || way.is_some_and(|way| ways.is_open(way)) {
            return Next::Load;
        }
        match WebUrl::parse(url.as_str()) {
            Some(address) => Next::Host(match way {
                Some(way) => way.there(&address),
                None => address,
            }),
            None => Next::Refuse,
        }
    }

    /// The pane's address of what the engine has loaded from `address`.
    pub fn address(&self, address: &str) -> Option<WebUrl> {
        let address = WebUrl::parse(address)?;
        let url = Url::parse(address.as_str()).ok()?;
        let way = match self {
            Self::Here => None,
            Self::Host(ways) => ways.of(&url),
        };
        Some(way.map_or_else(|| address.clone(), |way| way.there(&address)))
    }
}

/// The address that a user means by `text` while the pane shows `current`: a
/// whole one, a path or port of the same server, or one without its protocol.
pub fn entered(text: &str, current: &WebUrl) -> Option<WebUrl> {
    let text = text.trim();
    if text.contains("://") {
        return WebUrl::parse(text);
    }
    if text.starts_with(['/', '?', '#']) && !text.starts_with("//") {
        let joined = Url::parse(current.as_str()).ok()?.join(text).ok()?;
        return WebUrl::parse(joined.as_str());
    }
    let port = text.strip_prefix(':').unwrap_or(text);
    let port = &port[..port.find(['/', '?', '#']).unwrap_or(port.len())];
    if port.parse::<u16>().is_ok() {
        return WebUrl::parse(&format!(
            "http://localhost:{}",
            text.trim_start_matches(':')
        ));
    }
    // Development servers seldom have a certificate, others always do.
    let plain = WebUrl::parse(&format!("http://{text}"))?;
    let has_port = Url::parse(plain.as_str()).ok()?.port().is_some();
    if own_port(&plain).is_some() || has_port {
        return Some(plain);
    }
    WebUrl::parse(&format!("https://{text}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::IpAddr;

    fn url(address: &str) -> WebUrl {
        WebUrl::parse(address).unwrap_or_else(|| panic!("{address}"))
    }

    fn way(port: u16, bind: &str, local: u16) -> Way {
        Way::new(port, bind.parse::<IpAddr>().unwrap(), local)
    }

    /// page-panes, The Address Belongs To The Pane's Machine (The local port is
    /// taken).
    #[test]
    fn a_page_of_a_host_is_loaded_through_its_forward_and_keeps_its_address() {
        for (bind, address, here) in [
            (
                "127.0.0.1",
                "http://localhost:5173/admin?a=b#c",
                "http://localhost:5174/admin?a=b#c",
            ),
            (
                "0.0.0.0",
                "https://localhost:5173/",
                "https://localhost:5174/",
            ),
            ("::1", "http://localhost:5173/", "http://[::1]:5174/"),
            (
                "::1",
                "https://shop.localhost:5173/a?b#c",
                "https://shop.localhost:5174/a?b#c",
            ),
            (
                "192.168.0.7",
                "http://localhost:5173/a",
                "http://192.168.0.7:5174/a",
            ),
            (
                "127.0.0.1",
                "http://shop.localhost:5173/a",
                "http://shop.localhost:5174/a",
            ),
        ] {
            let way = way(5173, bind, 5174);
            assert_eq!(way.here(&url(address)), Some(url(here)));
            assert_eq!(way.there(&url(here)), url(address));
        }
        // Every name of the host's own machine is the same.
        let way = way(80, "127.0.0.1", 8080);
        for address in ["http://127.0.0.1/", "http://[::1]/", "http://0.0.0.0/"] {
            assert_eq!(way.here(&url(address)), Some(url("http://localhost:8080/")));
        }
        assert_eq!(
            way.there(&url("http://localhost:8080/")),
            url("http://localhost/")
        );
        for elsewhere in ["http://localhost:8080/", "http://example.com/"] {
            assert_eq!(way.here(&url(elsewhere)), None, "{elsewhere}");
        }
        let elsewhere = url("https://example.com:8080/");
        assert_eq!(way.there(&elsewhere), elsewhere);
    }

    /// page-panes, The Address Belongs To The Pane's Machine (A link to another
    /// service of the host); access-control, Pages Get Nothing Of Splitty.
    #[test]
    fn a_page_of_a_host_never_goes_to_a_port_of_this_computer() {
        let host = Home::Host(Ways::from_iter([way(5173, "127.0.0.1", 5174)]));
        for (address, next) in [
            ("http://localhost:5174/next", Next::Load),
            ("http://shop.localhost:5174/", Next::Load),
            ("https://example.com/login", Next::Load),
            (
                "http://localhost:8080/docs",
                Next::Host(url("http://localhost:8080/docs")),
            ),
            // Its own port at the host, as a page may write it out.
            (
                "http://localhost:5173/",
                Next::Host(url("http://localhost:5173/")),
            ),
            (
                "http://127.0.0.1:5174/",
                Next::Host(url("http://127.0.0.1:5174/")),
            ),
            ("http://[::1]/", Next::Host(url("http://[::1]/"))),
            ("file:///etc/passwd", Next::Refuse),
            ("javascript:alert(1)", Next::Refuse),
            ("data:text/html,a", Next::Refuse),
            ("ms-settings:", Next::Refuse),
            ("", Next::Refuse),
        ] {
            assert_eq!(host.next(address), next, "{address}");
        }
        assert_eq!(
            Home::Host(Ways::default()).next("http://localhost:5174/"),
            Next::Host(url("http://localhost:5174/"))
        );
        assert_eq!(Home::Here.next("http://localhost:8080/"), Next::Load);
        assert_eq!(Home::Here.next("file:///etc/passwd"), Next::Refuse);
        assert_eq!(
            host.address("http://localhost:5174/a"),
            Some(url("http://localhost:5173/a"))
        );
        assert_eq!(
            Home::Here.address("http://localhost:5174/a"),
            Some(url("http://localhost:5174/a"))
        );
    }

    /// The engine's way back leads to what the pane has loaded before: through
    /// another way, or through one that has got another port meanwhile.
    #[test]
    fn a_page_goes_back_to_where_it_came_from() {
        let shop = way(5173, "127.0.0.1", 5174);
        let docs = way(8080, "127.0.0.1", 8080);
        let mut ways = Ways::from_iter([shop, docs]);
        let host = Home::Host(ways.clone());
        assert_eq!(host.next("http://localhost:5174/cart"), Next::Load);
        assert_eq!(
            host.address("http://localhost:5174/cart"),
            Some(url("http://localhost:5173/cart"))
        );
        ways.take(way(5173, "127.0.0.1", 6000));
        let host = Home::Host(ways);
        assert_eq!(
            host.next("http://localhost:5174/cart"),
            Next::Host(url("http://localhost:5173/cart"))
        );
        assert_eq!(host.next("http://localhost:6000/cart"), Next::Load);
    }

    /// page-panes, The Address Belongs To The Pane's Machine (The forward is
    /// stopped).
    #[test]
    fn a_way_that_has_ended_leads_nowhere_until_it_is_taken_again() {
        let shop = way(5173, "127.0.0.1", 5174);
        let docs = way(8080, "192.168.0.7", 8080);
        let mut ways = Ways::from_iter([shop.clone(), docs.clone()]);
        assert!(ways.note_ended(|_| true).is_empty());
        assert_eq!(ways.note_ended(|way| *way == docs), [5173]);
        assert!(ways.note_ended(|way| *way == docs).is_empty(), "known");
        assert_eq!((ways.has_ended(5173), ways.has_ended(8080)), (true, false));
        let host = Home::Host(ways.clone());
        for (here, there) in [
            ("http://localhost:5174/cart", "http://localhost:5173/cart"),
            ("http://a.localhost:5174/", "http://a.localhost:5173/"),
        ] {
            assert_eq!(host.next(here), Next::Host(url(there)));
            assert_eq!(host.address(here), Some(url(there)), "the pane names it");
        }
        assert_eq!(host.next("http://192.168.0.7:8080/"), Next::Load);
        assert_eq!(ways.note_ended(|_| false), [8080]);
        assert_eq!(
            Home::Host(ways.clone()).next("http://192.168.0.7:8080/"),
            Next::Host(url("http://localhost:8080/"))
        );

        ways.take(shop);
        assert!(!ways.has_ended(5173));
        let host = Home::Host(ways);
        assert_eq!(host.next("http://localhost:5174/cart"), Next::Load);
    }

    /// page-panes, Pages That Programs Open: what one answer holds for.
    #[test]
    fn a_server_is_one_port_whatever_its_machine_is_called() {
        for address in [
            "http://localhost:5173/admin",
            "https://127.0.0.1:5173",
            "http://[::1]:5173/?a",
        ] {
            assert_eq!(server(&url(address)), "localhost:5173");
        }
        assert_eq!(server(&url("https://localhost")), "localhost:443");
        assert_eq!(server(&url("https://example.com/a")), "example.com:443");
    }

    #[test]
    fn an_entered_address_may_leave_out_what_is_clear() {
        let current = url("http://localhost:5173/admin/users?page=2");
        for (text, meant) in [
            (" http://localhost:3000/a ", "http://localhost:3000/a"),
            ("https://example.com", "https://example.com/"),
            ("/login?next=a", "http://localhost:5173/login?next=a"),
            ("?page=3", "http://localhost:5173/admin/users?page=3"),
            ("3000", "http://localhost:3000/"),
            (":3000/a", "http://localhost:3000/a"),
            ("localhost", "http://localhost/"),
            ("localhost:8080/a", "http://localhost:8080/a"),
            ("127.0.0.1:8080", "http://127.0.0.1:8080/"),
            ("nas:8080", "http://nas:8080/"),
            ("example.com/a", "https://example.com/a"),
        ] {
            assert_eq!(entered(text, &current), Some(url(meant)), "{text}");
        }
        for text in ["", "file:///etc/passwd", "//example.com", "a b", ":99999"] {
            assert_eq!(entered(text, &current), None, "{text}");
        }
    }
}
