//! Pure policy for generic external browser targets and for the files that a
//! message names. Terminal output is untrusted; only an explicit UI gesture may
//! dispatch an accepted target.
use percent_encoding::percent_decode_str;
use splitty_core::mux::viewer_path_is_valid;

const MAX_URL_BYTES: usize = 16 * 1024;

/// A bounded absolute HTTP(S) URL, normalized for a platform browser opener.
/// Parsing does not perform I/O or authorize an activation gesture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebUrl(String);

impl WebUrl {
    pub fn parse(raw: &str) -> Option<Self> {
        if raw.len() > MAX_URL_BYTES || raw.trim() != raw || raw.chars().any(char::is_control) {
            return None;
        }
        // Require an explicit authority. Unlike a web document, a native
        // terminal has no base origin for relative or abbreviated URLs.
        let (scheme, authority) = raw.split_once("://")?;
        if !(scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https"))
            || authority.is_empty()
            || authority.starts_with(['/', '\\'])
        {
            return None;
        }
        let parsed = url::Url::parse(raw).ok()?;
        if !matches!(parsed.scheme(), "http" | "https")
            || parsed.host_str().is_none()
            || parsed.as_str().len() > MAX_URL_BYTES
        {
            return None;
        }
        Some(Self(parsed.into()))
    }

    pub fn port_or_known_default(&self) -> Option<u16> {
        url::Url::parse(&self.0).ok()?.port_or_known_default()
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Whether this URL addresses the viewer's own loopback or wildcard interface.
    /// A remote terminal needs an explicit forward before opening such a link.
    pub fn is_loopback_or_unspecified(&self) -> bool {
        url::Url::parse(&self.0).is_ok_and(|url| is_own_machine(&url))
    }
}

/// The web addresses that a message names, each once: first those of the machine
/// itself, then all others, both in the message's order. A development server is
/// often named without a scheme.
pub fn named_addresses(text: &str) -> Vec<WebUrl> {
    let mut found = Vec::new();
    let ends_word = |c: char| c.is_whitespace() || "<>()[]{}\"'`*|".contains(c);
    for word in text.split(ends_word) {
        let word = word.trim_end_matches(['.', ',', ';', ':', '!', '?', '…']);
        let address = WebUrl::parse(word).or_else(|| {
            let names_port = |host| {
                word.strip_prefix(host)
                    .is_some_and(|port| port.starts_with(|c: char| c.is_ascii_digit()))
            };
            (names_port("localhost:") || names_port("127.0.0.1:"))
                .then(|| WebUrl::parse(&format!("http://{word}")))?
        });
        found.extend(address.filter(|address| !found.contains(address)));
    }
    found.sort_by_key(|address| !address.is_loopback_or_unspecified());
    found
}

/// What a pane shows and an agent writes about. A word with a dot is often no
/// file, such as `self.drag` or `example.com`.
const EXTENSIONS: &str = " adoc astro bash bat bib c c4 cc cfg cjs clj cmake cmd conf cpp cs css \
    csv cts cxx d2 dart diff erl ex exs fish fs gif glsl go gql gradle graphql h hcl hh hlsl hpp \
    hs htm html ini ipynb java jl jpeg jpg js json json5 jsonl jsx kt kts less lock log lua m \
    markdown md mdown mdx mjs mk ml mm mmd mts nim nix patch php pl plist png proto ps1 py pyi r rb rs rst sass \
    scala scss service sh sql svelte svg swift tex tf toml ts tsv tsx txt vue webp wgsl xml yaml \
    yml zig zsh ";
/// Names of files without an extension that says so.
const FILES: &str =
    " .bashrc .dockerignore .editorconfig .env .gitattributes .gitignore .gitmodules \
    .npmrc .profile .zshrc Containerfile Dockerfile Gemfile Justfile LICENSE Makefile Procfile \
    Rakefile justfile ";
/// Words of programs and products that end like a file.
const NO_FILES: &str =
    " chart.js console.log d3.js docs.rs express.js logger.log math.log next.js \
    node.js nuxt.js p5.js react.js req.json request.json res.json response.json three.js vue.js ";

/// Whether a word that a message sets in code font is the name of a file, with
/// or without a place in it such as `:12`.
pub fn names_file(word: &str) -> bool {
    let (path, _) = split_place(word);
    let is_listed = |list: &str, word: &str| list.contains(&format!(" {word} "));
    let name = path.rsplit('/').next().unwrap_or_default();
    let has_extension = name.rsplit_once('.').is_some_and(|(stem, extension)| {
        !stem.is_empty() && is_listed(EXTENSIONS, &extension.to_ascii_lowercase())
    });
    let is_plain = |c: char| !c.is_whitespace() && !"*?<>|{}$\"'`\\,;=".contains(c);
    path.chars().all(is_plain)
        && !path.contains("://")
        && (has_extension || is_listed(FILES, name))
        && !is_listed(NO_FILES, &path.to_ascii_lowercase())
}

/// A place in a file that a link names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    /// The first and the last line, from 1.
    Lines(usize, usize),
    /// A heading by its name in links. An empty one is the beginning.
    Heading(String),
}

/// A file or folder by its absolute path, and the place in it that was named.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkedFile {
    pub path: String,
    pub place: Option<Place>,
}

/// The file that the target of a link in a message stands for, on the machine
/// of its agent, which works in `folder`.
pub fn linked_file(target: &str, folder: Option<&str>) -> Option<LinkedFile> {
    let target = match target.strip_prefix("file://") {
        // The file is on the agent's machine, whatever name that has.
        Some(path) if !path.starts_with('/') => return None,
        Some(path) => path,
        None => target,
    };
    let (mut file, mut place) = split_place(target);
    // A `#` can be part of a name. It begins a heading only after a whole one.
    let parts = file.split_once('#');
    if let Some((named, heading)) = parts.filter(|it| names_file(it.0) && !it.1.contains('/')) {
        let heading = percent_decode_str(heading).decode_utf8().ok()?;
        (file, place) = (named, Some(Place::Heading(heading.into_owned())));
    }
    let decoded = percent_decode_str(file).decode_utf8().ok()?;
    let path = located(&decoded, folder)?;
    Some(LinkedFile { path, place })
}

/// Where a link in a document leads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DocumentLink {
    Web(WebUrl),
    /// On the machine of the document.
    File(LinkedFile),
    /// In the document itself.
    Place(Place),
}

/// Where a link in a document leads that stands in `folder`. Unlike a message a
/// document has addresses in its links: `#` begins a place in the target.
pub fn document_link(target: &str, folder: Option<&str>) -> Option<DocumentLink> {
    if let Some(address) = WebUrl::parse(target) {
        return Some(DocumentLink::Web(address));
    }
    let (file, place) = match target.split_once('#') {
        Some((file, place)) => (file, Some(place)),
        None => (target, None),
    };
    let place = match place.map(|place| percent_decode_str(place).decode_utf8()) {
        Some(place) => {
            let place = place.ok()?.into_owned();
            let lines = place.strip_prefix('L').and_then(lines);
            Some(lines.unwrap_or(Place::Heading(place)))
        }
        None => None,
    };
    if target.starts_with('#') {
        return place.map(DocumentLink::Place);
    }
    let mut file = document_file(file.split('?').next()?, folder)?;
    file.place = place.or(file.place);
    Some(DocumentLink::File(file))
}

/// The file or folder that the address of a link in a document names.
fn document_file(address: &str, folder: Option<&str>) -> Option<LinkedFile> {
    const FILE: &str = "file:";
    let scheme = address.get(..FILE.len());
    let address = match scheme.filter(|scheme| scheme.eq_ignore_ascii_case(FILE)) {
        Some(_) => {
            let rest = &address[FILE.len()..];
            let path = match rest.strip_prefix("//") {
                // The file is on the machine of the document.
                Some(rest) => {
                    let (host, path) = rest.split_at(rest.find('/')?);
                    let is_own = host.is_empty() || host.eq_ignore_ascii_case("localhost");
                    is_own.then_some(path)?
                }
                None => rest,
            };
            path.starts_with('/').then_some(path)?
        }
        None => address,
    };
    // `//` begins a server elsewhere.
    if address.is_empty() || address.starts_with("//") {
        return None;
    }
    // Another scheme, unless it is a file with a place in it.
    let first = address.split('/').next()?;
    if first.contains(':') && !names_file(first) {
        return None;
    }
    let (file, place) = split_place(address);
    let decoded = percent_decode_str(file).decode_utf8().ok()?;
    let path = resolved(&decoded, folder)?;
    Some(LinkedFile { path, place })
}

/// The file that a name in a message stands for, as [`linked_file`]. A name is
/// no address: it means the characters that the reader sees.
pub fn named_file(name: &str, folder: Option<&str>) -> Option<LinkedFile> {
    let (file, place) = split_place(name);
    let path = located(file, folder)?;
    Some(LinkedFile { path, place })
}

fn located(name: &str, folder: Option<&str>) -> Option<String> {
    // Another scheme, or a place in the message itself.
    if name.starts_with(['#', '?']) || name.split('/').next()?.contains(':') {
        return None;
    }
    if matches!(name.rsplit('/').next(), None | Some("" | "." | "..")) {
        return None;
    }
    resolved(name, folder)
}

/// The home of the user on a computer, for somebody who is not told their name:
/// they know it as `~`, as in a shell there.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UserHome {
    /// Each path of it, the last one without links.
    paths: Vec<String>,
    /// The service there has named it. Otherwise it is a guess, which is enough
    /// to show something.
    pub is_known: bool,
}

impl UserHome {
    /// As the service names it, with each path of it. Where it names none, it
    /// is the one that `folder` seems to be in.
    pub fn new(named: &[String], folder: Option<&str>) -> Self {
        let likely = || folder.and_then(home_of).map(str::to_owned);
        Self {
            paths: match named.is_empty() {
                true => likely().into_iter().collect(),
                false => named.to_vec(),
            },
            is_known: !named.is_empty(),
        }
    }

    /// A path as they are told it. Where nobody knows which home is that of the
    /// user, each one can be, and is told as if it were.
    pub fn short(&self, path: &str) -> String {
        let below = |home: &str| {
            let rest = path.strip_prefix(home)?;
            (rest.is_empty() || rest.starts_with('/')).then_some(rest)
        };
        let rest = match self.is_known {
            true => self.paths.iter().find_map(|home| below(home)),
            false => home_of(path).and_then(below),
        };
        match rest {
            Some(rest) => format!("~{rest}"),
            None => path.to_owned(),
        }
    }

    /// The absolute path that they mean in `folder`.
    pub fn whole(&self, name: &str, folder: Option<&str>) -> Option<String> {
        match below_home(name) {
            Some(rest) => resolved(&format!("{}{rest}", self.paths.last()?), None),
            None => resolved(name, folder),
        }
    }

    /// The file or folder that they want to see there, and the lines in it.
    /// Only what they say can name lines: a folder may be called like a file
    /// with some.
    pub fn file(&self, named: &str, folder: Option<&str>) -> Option<LinkedFile> {
        let (path, place) = split_place(named);
        let path = self.whole(path, folder)?;
        Some(LinkedFile { path, place })
    }
}

/// What a path names below the home, where it begins with that.
pub(crate) fn below_home(path: &str) -> Option<&str> {
    let rest = path.strip_prefix('~')?;
    (rest.is_empty() || rest.starts_with('/')).then_some(rest)
}

/// The home of some user that this path is in: `/root`, `/home/me`, `/Users/me`,
/// and the same below one more folder, as `/var/home/me`.
fn home_of(path: &str) -> Option<&str> {
    let parts: Vec<_> = path.split('/').collect();
    let has_homes = |part: &&str| matches!(part.to_ascii_lowercase().as_str(), "home" | "users");
    let end = match *parts.get(1).filter(|_| path.starts_with('/'))? {
        "root" => 2,
        _ => parts.iter().skip(1).take(2).position(has_homes)? + 3,
    };
    let home = parts.get(..end)?;
    let is_named = home.last().is_some_and(|user| !user.is_empty());
    is_named.then(|| &path[..home.join("/").len()])
}

/// A path as an absolute one, from `folder` where it is relative.
fn resolved(name: &str, folder: Option<&str>) -> Option<String> {
    let folder = folder.filter(|folder| folder.starts_with('/'));
    let (base, path) = match name.strip_prefix("~/") {
        Some(path) => (home_of(folder?)?, path),
        None if name.starts_with('/') => ("", name),
        None => (folder?, name),
    };
    let mut parts = Vec::new();
    for part in base.split('/').chain(path.split('/')) {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            part => parts.push(part),
        }
    }
    let path = format!("/{}", parts.join("/"));
    viewer_path_is_valid(&path).then_some(path)
}

/// `name` without the lines at its end, and those: `:12`, `:12:5`, `:12-20` or
/// `#L12-L20`.
pub(crate) fn split_place(name: &str) -> (&str, Option<Place>) {
    let is_place = |place: &str, others: &str| {
        place.starts_with(|c: char| c.is_ascii_digit())
            && place
                .chars()
                .all(|c| c.is_ascii_digit() || others.contains(c))
    };
    if let Some((file, place)) = name.split_once("#L") {
        if is_place(place, "-LC") {
            return (file, lines(place));
        }
    }
    let shorter = |name| match str::rsplit_once(name, ':') {
        Some((file, place)) if is_place(place, "-") => Some((file, place)),
        _ => None,
    };
    // Of two the second one is the column.
    let Some((file, place)) = shorter(name) else {
        return (name, None);
    };
    let (file, place) = shorter(file).unwrap_or((file, place));
    (file, lines(place))
}

/// The lines that `12`, `12-20`, `12C5` or `12C5-L20C1` names, the smaller one
/// first. Nothing else is a place, and there is no line 0.
fn lines(place: &str) -> Option<Place> {
    let line = |end: &str| {
        let (line, column) = end.split_once('C').unwrap_or((end, "0"));
        let is_number = |it: &str| !it.is_empty() && it.chars().all(|c| c.is_ascii_digit());
        let named = (is_number(line) && is_number(column)).then_some(line)?;
        named.parse::<usize>().ok().filter(|line| *line > 0)
    };
    let (first, last) = match place.split_once('-') {
        Some((first, last)) => (line(first)?, line(last.strip_prefix('L').unwrap_or(last))?),
        None => (line(place)?, line(place)?),
    };
    Some(Place::Lines(first.min(last), first.max(last)))
}

/// Whether a URL names the machine that opens it.
pub(crate) fn is_own_machine(url: &url::Url) -> bool {
    match url.host() {
        Some(url::Host::Domain(domain)) => {
            let domain = domain.trim_end_matches('.');
            domain == "localhost" || domain.ends_with(".localhost")
        }
        Some(url::Host::Ipv4(ip)) => ip.is_unspecified() || ip.octets()[0] == 127,
        Some(url::Host::Ipv6(ip)) => {
            ip.is_unspecified()
                || ip.is_loopback()
                || ip
                    .to_ipv4_mapped()
                    .is_some_and(|mapped| mapped.is_unspecified() || mapped.octets()[0] == 127)
        }
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_word_in_code_font_names_a_file_by_its_end() {
        for word in [
            "/home/me/app/before-after.png",
            "docs/plan.md",
            "crates/app/src/main.rs:120",
            "src/a.ts:12:5",
            "Cargo.toml",
            "../notes.txt#L12-L20",
            "~/.bashrc",
            "Makefile",
            "app/[slug]/page.tsx",
            "IMAGE.PNG",
        ] {
            assert!(names_file(word), "{word}");
        }
        for word in [
            "",
            "/",
            "/release",
            "/home/me/app",
            "docs/",
            "fix/chat-resize",
            "self.drag",
            "example.com",
            "console.log",
            "v0.7.15",
            ".md",
            "cat notes.md",
            "src/*.rs",
            "https://example.com/a.md",
            "{name}.json",
            "a=b.py",
        ] {
            assert!(!names_file(word), "{word}");
        }
    }

    #[test]
    fn a_linked_file_is_one_on_the_machine_of_the_agent() {
        let folder = Some("/home/me/app");
        let file = |path: &str, place: Option<Place>| {
            let path = path.to_owned();
            Some(LinkedFile { path, place })
        };
        let heading = |name: &str| Some(Place::Heading(name.into()));
        for (target, path, place) in [
            ("/w/a.png", "/w/a.png", None),
            (
                "docs/plan.md:12",
                "/home/me/app/docs/plan.md",
                Some(Place::Lines(12, 12)),
            ),
            ("./a.md#L3", "/home/me/app/a.md", Some(Place::Lines(3, 3))),
            (
                "../b/a.ts:12:5",
                "/home/me/b/a.ts",
                Some(Place::Lines(12, 12)),
            ),
            ("~/.config/x.toml", "/home/me/.config/x.toml", None),
            ("file:///w/two%20words.md", "/w/two words.md", None),
            ("/w/a:b/c.md", "/w/a:b/c.md", None),
            ("LICENSE", "/home/me/app/LICENSE", None),
            (
                "a.md#gr%C3%B6%C3%9Fe",
                "/home/me/app/a.md",
                heading("größe"),
            ),
            (
                "a.markdown#goal",
                "/home/me/app/a.markdown",
                heading("goal"),
            ),
            ("/w/C#/a.md", "/w/C#/a.md", None),
            ("/w/b.md#1/a.md", "/w/b.md#1/a.md", None),
        ] {
            assert_eq!(linked_file(target, folder), file(path, place), "{target}");
        }
        for target in [
            "",
            "/",
            "/w/",
            "..",
            "#section",
            "mailto:me@example.com",
            "https://example.com/a.md",
            "file://host/w/a.md",
            "../../../../a.md",
            "/w/a\\b.md",
            "/w/%00.md",
            "/w/a\u{202e}dm.md",
        ] {
            assert_eq!(linked_file(target, folder), None, "{target}");
        }
        // A name has no codes in it, so another file never opens than the one
        // that the reader sees.
        for (name, path) in [
            ("/w/%2e%2e/a.md", "/w/%2e%2e/a.md"),
            ("/w/a.md#goal", "/w/a.md#goal"),
            ("one%20two.md:12", "/home/me/app/one%20two.md"),
            ("../b/a.ts", "/home/me/b/a.ts"),
        ] {
            let named = named_file(name, folder).unwrap();
            assert_eq!(named.path, path, "{name}");
        }
        assert_eq!(linked_file("docs/plan.md", None), None);
        assert_eq!(linked_file("~/a.md", Some("/srv/app")), None);
        assert_eq!(
            linked_file("~/a.md", Some("/root")),
            file("/root/a.md", None)
        );
        assert_eq!(linked_file("/w/a.md", None), file("/w/a.md", None));
    }

    fn home(paths: &[&str]) -> UserHome {
        let paths: Vec<_> = paths.iter().map(|path| (*path).to_owned()).collect();
        UserHome::new(&paths, None)
    }

    #[test]
    fn a_path_is_meant_from_a_folder() {
        let (mine, folder) = (home(&["/home/me"]), "/home/me/app");
        for (name, path) in [
            ("a.md", Some("/home/me/app/a.md")),
            ("a b:12", Some("/home/me/app/a b:12")),
            (".", Some(folder)),
            ("docs/", Some("/home/me/app/docs")),
            ("..", Some("/home/me")),
            ("../../../x", Some("/x")),
            ("~", Some("/home/me")),
            ("~/x", Some("/home/me/x")),
            ("~me/x", Some("/home/me/app/~me/x")),
            ("/", Some("/")),
            ("/w/a.md", Some("/w/a.md")),
            ("../../../../x", None),
            ("a\\b", None),
            ("a\u{202e}b", None),
        ] {
            let whole = mine.whole(name, Some(folder));
            assert_eq!(whole.as_deref(), path, "{name}");
        }
        assert_eq!(mine.whole("a.md", None), None);
    }

    #[test]
    fn only_a_name_has_lines_of_a_file() {
        let (odd, folder) = (home(&["/home/name:12"]), Some("/srv/version:12"));
        for (name, path, place) in [
            (".", "/srv/version:12", None),
            ("..", "/srv", None),
            ("~", "/home/name:12", None),
            ("~/a.md", "/home/name:12/a.md", None),
            ("~/a.md:7", "/home/name:12/a.md", Some(Place::Lines(7, 7))),
            ("a.md:7", "/srv/version:12/a.md", Some(Place::Lines(7, 7))),
        ] {
            let path = path.to_owned();
            assert_eq!(
                odd.file(name, folder),
                Some(LinkedFile { path, place }),
                "{name}"
            );
        }
    }

    #[test]
    fn a_home_is_told_apart_from_another_one() {
        // `/home` can be a link. Each path of a home is hidden, and the last one
        // is where it is.
        let mine = home(&["/home/me", "/var/home/me"]);
        assert!(mine.is_known);
        for (path, told) in [
            ("/home/me", "~"),
            ("/home/me/app/~", "~/app/~"),
            ("/var/home/me/app", "~/app"),
            ("/home/meow/app", "/home/meow/app"),
            ("/home/you/app", "/home/you/app"),
            ("/srv/home/me", "/srv/home/me"),
        ] {
            assert_eq!(mine.short(path), told);
        }
        assert_eq!(
            mine.whole("~/app", None).as_deref(),
            Some("/var/home/me/app")
        );

        for (folder, home) in [
            ("/home/me/app/a.md", Some("/home/me")),
            ("/home/me", Some("/home/me")),
            ("/Users/me/Library", Some("/Users/me")),
            ("/var/home/me/app", Some("/var/home/me")),
            ("/root/app", Some("/root")),
            ("/home", None),
            ("/home/", None),
            ("/srv/app/home/me", None),
            ("/rooted/app", None),
            ("home/me", None),
            ("/", None),
            ("", None),
        ] {
            let likely = UserHome::new(&[], Some(folder));
            assert!(!likely.is_known);
            assert_eq!(likely.whole("~", None).as_deref(), home, "{folder}");
            assert_eq!(
                likely.short(folder).starts_with('~'),
                home.is_some(),
                "{folder}"
            );
        }
    }

    #[test]
    fn a_place_is_one_line_or_several() {
        for (name, place) in [
            ("a.rs:12", Some((12, 12))),
            ("a.rs:12:5", Some((12, 12))),
            ("a.rs:12-20", Some((12, 20))),
            ("a.rs:20-12", Some((12, 20))),
            ("a.rs:12:5-9", Some((12, 12))),
            ("a.rs#L12", Some((12, 12))),
            ("a.rs#L12-L20", Some((12, 20))),
            ("a.rs#L12-20", Some((12, 20))),
            ("a.rs#L12C5-L20C1", Some((12, 20))),
            // The file all the same.
            ("a.rs", None),
            ("a.rs:0", None),
            ("a.rs:12-", None),
            ("a.rs:1-2-3", None),
            ("a.rs:99999999999999999999999", None),
            ("a.rs#L12C", None),
        ] {
            let place = place.map(|(first, last)| Place::Lines(first, last));
            assert_eq!(split_place(name), ("a.rs", place), "{name}");
        }
    }

    #[test]
    fn a_link_in_a_document_leads_to_the_web_to_a_file_or_to_a_place() {
        let link = |target: &str| document_link(target, Some("/home/me/app/docs"));
        let file = |path: &str, place: Option<Place>| {
            let path = path.to_owned();
            Some(DocumentLink::File(LinkedFile { path, place }))
        };
        let heading = |name: &str| Place::Heading(name.into());
        let lines = Some(Place::Lines(12, 12));
        for (target, path, place) in [
            ("plan.md", "/home/me/app/docs/plan.md", None),
            (
                "plan.md#the-goal",
                "/home/me/app/docs/plan.md",
                Some(heading("the-goal")),
            ),
            (
                "../src/main.rs#L12",
                "/home/me/app/src/main.rs",
                lines.clone(),
            ),
            (
                "../src/main.rs:12",
                "/home/me/app/src/main.rs",
                lines.clone(),
            ),
            (
                "a.md:12#L2-cache",
                "/home/me/app/docs/a.md",
                Some(heading("L2-cache")),
            ),
            ("a%20b%23c.md", "/home/me/app/docs/a b#c.md", None),
            ("shot.png?raw=true", "/home/me/app/docs/shot.png", None),
            ("examples/", "/home/me/app/docs/examples", None),
            ("./", "/home/me/app/docs", None),
            ("..", "/home/me/app", None),
            ("../", "/home/me/app", None),
            ("Makefile:12", "/home/me/app/docs/Makefile", lines.clone()),
            ("a%3Ab.md", "/home/me/app/docs/a:b.md", None),
            ("/srv/a.md", "/srv/a.md", None),
            ("file:///srv/a.md", "/srv/a.md", None),
            ("FILE:///srv/a.md", "/srv/a.md", None),
            ("file:/srv/a.md", "/srv/a.md", None),
            ("file://localhost/srv/a.md", "/srv/a.md", None),
            ("~/notes.md", "/home/me/notes.md", None),
        ] {
            assert_eq!(link(target), file(path, place), "{target}");
        }
        let place = |name: &str| Some(DocumentLink::Place(heading(name)));
        assert_eq!(link("#gr%C3%B6%C3%9Fe"), place("größe"));
        assert_eq!(link("#"), place(""));
        assert_eq!(link("#L12"), lines.map(DocumentLink::Place));
        assert_eq!(link("#LL12"), place("LL12"));
        let web = WebUrl::parse("https://example.com/a.md#b").unwrap();
        assert_eq!(link(web.as_str()), Some(DocumentLink::Web(web)));
        for target in [
            "",
            "?a=b",
            "//example.com/a.md",
            "file:////example.com/a.md",
            "file:",
            "file://",
            "tel:12345",
            "sms:12345#a",
            "javascript:alert(1)",
            "data:text/html,x",
            "mailto:me@example.com",
            "vscode://file/etc/passwd",
            "file://host/a.md",
            "file:relative.md",
            "../../../../../etc/passwd",
            "a%00.md",
            "#%ff",
        ] {
            assert_eq!(link(target), None, "{target}");
        }
        assert_eq!(document_link("plan.md", None), None);
        assert_eq!(document_link("#a", None), place("a"));
    }

    #[test]
    fn a_message_names_addresses_and_those_of_its_machine_first() {
        let text = "Like https://example.com/docs, it runs at **http://localhost:5173/**, see \
            [the shop](http://localhost:5173/shop?a=1#top) and `localhost:8080`.\n\
            It is http://localhost:5173/ again, https://example.com/docs too, not \
            localhost:next, example.com, or file:///etc/passwd. \
            http://[::1]:3000 and 127.0.0.1:9000/a!";
        let found = named_addresses(text);
        let found: Vec<_> = found.iter().map(WebUrl::as_str).collect();
        assert_eq!(
            found,
            [
                "http://localhost:5173/",
                "http://localhost:5173/shop?a=1#top",
                "http://localhost:8080/",
                "http://127.0.0.1:9000/a",
                "https://example.com/docs",
            ]
        );
    }

    #[test]
    fn normalizes_complete_http_targets_without_dispatch() {
        for (raw, expected) in [
            (
                "HTTPS://Example.COM:443/a/../b?q=one#two",
                "https://example.com/b?q=one#two",
            ),
            ("http://localhost:3000", "http://localhost:3000/"),
            ("http://[::1]:8080/path", "http://[::1]:8080/path"),
            ("https://example.com/界", "https://example.com/%E7%95%8C"),
            ("https://example.com/%0a", "https://example.com/%0a"),
        ] {
            assert_eq!(
                WebUrl::parse(raw).as_ref().map(WebUrl::as_str),
                Some(expected),
                "{raw}"
            );
        }
    }

    #[test]
    fn rejects_non_web_relative_abbreviated_and_hostless_targets() {
        for raw in [
            "",
            "/path",
            "//example.com/path",
            "www.example.com",
            "https:example.com",
            "https:/example.com",
            "https:///example.com",
            "https://\\example.com",
            "https://",
            "https://?q=x",
            "https://#anchor",
            "https://:80/path",
            "https://[invalid]/",
            "https://example.com:99999/",
            "javascript:alert(1)",
            "file:///tmp/example",
            "vscode://file/tmp/example",
            "zed://file/tmp/example",
            "sftp://example.com/path",
            "mailto:a@example.com",
            "data:text/plain,https://example.com",
            "--help",
        ] {
            assert!(WebUrl::parse(raw).is_none(), "accepted {raw:?}");
        }
    }

    #[test]
    fn rejects_controls_and_implicit_whitespace_trimming() {
        for raw in [
            " https://example.com",
            "https://example.com ",
            "\nhttps://example.com",
            "https://exa\tmple.com",
            "https://example.com/a\0b",
            "https://example.com/\u{7f}",
            "https://example.com/\u{85}",
        ] {
            assert!(WebUrl::parse(raw).is_none(), "accepted {raw:?}");
        }
    }

    #[test]
    fn bounds_both_input_and_percent_encoded_output() {
        let prefix = "https://example.com/";
        let at_limit = format!("{prefix}{}", "a".repeat(MAX_URL_BYTES - prefix.len()));
        assert_eq!(
            WebUrl::parse(&at_limit).unwrap().as_str().len(),
            MAX_URL_BYTES
        );
        assert!(WebUrl::parse(&(at_limit + "a")).is_none());
        let expands = format!("{prefix}{}", "界".repeat(MAX_URL_BYTES / 4));
        assert!(expands.len() < MAX_URL_BYTES);
        assert!(WebUrl::parse(&expands).is_none());
    }

    #[test]
    fn normalized_loopback_and_wildcard_hosts_need_remote_forwarding() {
        for raw in [
            "http://localhost/",
            "http://LOCALHOST./",
            "https://dev.localhost:8443/a",
            "http://one.two.localhost./",
            "http://127.0.0.1/",
            "http://127.255.2.3/",
            "http://2130706433/",
            "http://0x7f000001/",
            "http://0.0.0.0/",
            "http://[::1]/",
            "http://[::]/",
            "http://[::ffff:127.0.0.1]/",
            "http://[::ffff:0.0.0.0]/",
            "http://public.example@127.1/",
        ] {
            assert!(
                WebUrl::parse(raw).unwrap().is_loopback_or_unspecified(),
                "{raw}"
            );
        }
        for raw in [
            "http://example.com/localhost",
            "https://localhost.example/",
            "http://notlocalhost/",
            "http://localhost.evil/",
            "http://127.0.0.1.example/",
            "http://localhost@public.example/",
            "http://127.0.0.2@public.example/",
            "http://0.0.0.1/",
            "http://128.0.0.1/",
            "http://[::2]/",
            "http://[::ffff:192.168.1.2]/",
            "http://192.168.1.2/",
        ] {
            assert!(
                !WebUrl::parse(raw).unwrap().is_loopback_or_unspecified(),
                "{raw}"
            );
        }
    }
}
