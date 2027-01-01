//! Which conversation does this terminal show? A CLI may display a session
//! that another process hosts, so a PID alone cannot answer that. Combine
//! what the CLI states about its process with what the terminal itself reports.
//!
//! An answer selects a history to read. Input always goes to the terminal, so
//! a wrong answer can never send a message to another conversation.
use super::*;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::time::Instant;

/// A renamed session keeps its link until the native list has the new name.
const RENAME: Duration = Duration::from_secs(10);
/// The CLI writes its registry and the terminal report for one state change
/// within a millisecond. Another session rarely changes in the same window.
const SAME_CHANGE_MS: i128 = 40;
const MAX_COMPARED: usize = 24;
/// Shared word sequences that identify a conversation on the screen.
const MIN_MATCHES: usize = 4;

/// A foreground process that shows sessions hosted elsewhere.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Viewer {
    pub attached: bool,
    /// Job ID, session ID or name the process was started or parked with.
    pub start: Option<String>,
}

#[derive(Clone)]
struct Link {
    address: Address,
    title: String,
    at: Instant,
    /// Its text was on the screen under this title.
    seen: bool,
}

/// What earlier looks at the same foreground process established.
#[derive(Default)]
pub(super) struct Memory {
    pub client: Option<Identity>,
    link: Option<Link>,
    /// The process has shown something other than its start.
    moved: bool,
    /// The last comparison and the text it used.
    compared: Option<(u64, Option<Address>)>,
    /// Title and report that already had a comparison.
    checked: Option<(String, Option<u64>)>,
}

#[derive(Default)]
pub(super) struct Look {
    pub cli: Option<&'static str>,
    pub shown: Shown,
    pub target: Option<Target>,
    /// Visible text would settle or confirm the answer.
    pub compare: bool,
    /// Good enough for an older desktop, which sends to the linked session.
    pub sure: bool,
}

#[derive(Debug, PartialEq, Eq)]
enum Verdict {
    /// Named by the terminal, or the same state change on both sides.
    Sure(Address),
    /// Established earlier or the only candidate. Confirm it on the screen.
    Likely(Address),
    /// The only session on display that fits this terminal at the moment.
    Displayed(Address),
    List,
    New,
    Open,
}

struct Scene<'a> {
    cli: &'a str,
    title: &'a str,
    status: Option<&'a Report>,
    pool: Vec<&'a Session>,
    viewer: Option<&'a Viewer>,
    /// The title carries only the project, so the thread has no name yet.
    unnamed: bool,
    /// Sessions that Claude shows in some terminal, one of them in this one.
    /// Empty where nothing is known about it.
    displayed: Vec<&'a Session>,
    /// Those in a terminal as large as this one.
    fitting: Vec<&'a Session>,
}

/// Drop activity marks such as `✳ ` and Codex's blinking action prefix.
pub(super) fn plain_title(title: &str) -> &str {
    let mut title = title.trim();
    for prefix in ["[ ! ] Action Required", "[ . ] Action Required"] {
        if let Some(rest) = title.strip_prefix(prefix) {
            title = rest.trim_start_matches([' ', '|']);
        }
    }
    let mut chars = title.chars();
    match (chars.next(), chars.next()) {
        (Some(mark), Some(' ')) if !mark.is_ascii() && !mark.is_alphanumeric() => {
            chars.as_str().trim()
        }
        _ => title,
    }
}

fn is_list(cli: &str, title: &str) -> bool {
    cli == "claude" && (title == "claude agents" || title.ends_with(" · claude agents"))
}

fn same_text(a: &str, b: &str) -> bool {
    a.split_whitespace().eq(b.split_whitespace())
}

/// Codex shows the first words of the task until the thread has a name, without
/// the marks of Markdown: `<words> | <project>`.
fn begins(title: &str, task: &str, s: &Session) -> bool {
    let (words, project) = match title.rsplit_once(" | ") {
        Some((words, project)) => (words, Some(project)),
        None => (title, None),
    };
    let dir = s.cwd.as_deref().map(std::path::Path::new);
    if project.is_some_and(|project| !only_project(project, dir)) {
        return false;
    }
    let plain = |text: &str| -> String { text.chars().filter(|c| c.is_alphanumeric()).collect() };
    let task = plain(task);
    match words.strip_suffix("...") {
        // Without its marks it can have few words left, which fit many tasks.
        Some(cut) if cut.chars().count() >= 24 => {
            let cut = plain(cut);
            cut.chars().count() >= 12 && task.starts_with(&cut)
        }
        _ => !task.is_empty() && task == plain(words),
    }
}

fn named(cli: &str, title: &str, status: Option<&Report>, s: &Session) -> bool {
    // The task of a session that has no name yet.
    let task = s.ext.get("intent").and_then(|v| v.as_str());
    if cli == "claude" && task.is_some_and(|task| same_text(title, task)) {
        return true;
    }
    let Some(name) = s.name.as_deref().map(str::trim).filter(|n| !n.is_empty()) else {
        return cli == "codex" && task.is_some_and(|task| begins(title, task, s));
    };
    match cli {
        // `<name> | <project>`. A long name ends in three dots.
        "codex" => {
            let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
            let rest = match title.find("...") {
                Some(cut) if cut >= 24 && name.starts_with(&title[..cut]) => &title[cut + 3..],
                _ => match title.strip_prefix(name.as_str()) {
                    Some(rest) => rest,
                    None => return false,
                },
            };
            rest.is_empty() || rest.starts_with(" | ")
        }
        "agy" => status
            .and_then(|r| r.title.as_deref())
            .is_some_and(|title| same_text(title, name)),
        _ => same_text(title, name),
    }
}

fn milliseconds(at: Option<&str>) -> Option<i128> {
    let at = OffsetDateTime::parse(at?, &Rfc3339).ok()?;
    Some(at.unix_timestamp_nanos() / 1_000_000)
}

fn unique<'a>(mut found: impl Iterator<Item = &'a Session>) -> Option<&'a Session> {
    let first = found.next()?;
    found.next().is_none().then_some(first)
}

fn started_as(s: &Session, start: &str) -> bool {
    s.id == start
        || s.name.as_deref() == Some(start)
        || s.ext.get("background_id").and_then(|v| v.as_str()) == Some(start)
}

fn judge<'a>(scene: &Scene<'a>, memory: &Memory, now: Instant) -> Verdict {
    let Scene {
        cli, title, status, ..
    } = *scene;
    if is_list(cli, title) {
        return Verdict::List;
    }
    let names = scene
        .pool
        .iter()
        .copied()
        .filter(|s| named(cli, title, status, s))
        .collect::<Vec<_>>();
    if let [one] = names[..] {
        return Verdict::Sure(one.address.clone());
    }
    let nameless = names.is_empty();
    let unnamed = nameless && scene.unnamed;
    let fresh = scene.pool.iter().copied().filter(|s| s.name.is_none());
    let fresh = fresh.collect::<Vec<_>>();
    let pool = match (unnamed, nameless) {
        (true, _) => &fresh,
        (_, true) => &scene.pool,
        _ => &names,
    };
    let among = |list: &[&'a Session]| {
        let listed = |s: &&Session| list.iter().any(|d| d.address == s.address);
        pool.iter().copied().filter(listed).collect::<Vec<_>>()
    };
    let (displayed, fitting) = (among(&scene.displayed), among(&scene.fitting));
    let pool = if displayed.is_empty() {
        pool
    } else {
        &displayed
    };
    // Only Claude keeps the exact instant.
    if let Some(report) = status.filter(|r| cli == "claude" && r.state != "idle") {
        let at = i128::from(report.updated_at);
        let same = |s: &&Session| {
            let changed = milliseconds(s.state.updated_at.as_deref());
            changed.is_some_and(|t| (t - at).abs() <= SAME_CHANGE_MS)
        };
        if let Some(s) = unique(pool.iter().copied().filter(same)) {
            return Verdict::Sure(s.address.clone());
        }
    }
    // Codex dates its threads to the second. Two of the same name rarely have
    // a turn that begins or ends in the same one.
    let read = memory
        .link
        .as_ref()
        .is_some_and(|l| l.seen && l.title == title);
    if let Some(report) = status.filter(|_| cli == "codex" && pool.len() > 1 && !read) {
        let second = i128::from(report.updated_at) / 1000;
        for apart in 0..=1 {
            let same = |s: &&Session| {
                let changed = milliseconds(s.updated_at.as_deref());
                changed.is_some_and(|t| (t / 1000 - second).abs() <= apart)
            };
            if let Some(s) = unique(pool.iter().copied().filter(same)) {
                return Verdict::Likely(s.address.clone());
            }
        }
    }
    if nameless && scene.viewer.is_some_and(|v| !v.attached) {
        return Verdict::List;
    }
    let held = |address: &Address| pool.iter().any(|s| s.address == *address);
    if let Some(link) = memory.link.as_ref().filter(|l| held(&l.address)) {
        let renamed = nameless && !unnamed && now.duration_since(link.at) < RENAME;
        if link.title == title && link.seen {
            return Verdict::Likely(link.address.clone());
        }
        if let Some(s) = unique(fitting.iter().copied()) {
            return Verdict::Displayed(s.address.clone());
        }
        if link.title == title || renamed {
            return Verdict::Likely(link.address.clone());
        }
    }
    if let Some(s) = unique(fitting.iter().copied()) {
        return Verdict::Displayed(s.address.clone());
    }
    if !memory.moved && !unnamed {
        let start = scene.viewer.and_then(|v| v.start.as_deref());
        if let Some(start) = start {
            let exact = unique(pool.iter().copied().filter(|s| started_as(s, start)));
            // `claude attach` also takes a part of the name.
            let part = || {
                unique(
                    pool.iter()
                        .copied()
                        .filter(|s| s.name.as_deref().is_some_and(|n| n.contains(start))),
                )
            };
            if let Some(s) = exact.or_else(part) {
                return Verdict::Likely(s.address.clone());
            }
        }
    }
    match pool[..] {
        [] => Verdict::New,
        [only] if !displayed.is_empty() => Verdict::Displayed(only.address.clone()),
        [only] => Verdict::Likely(only.address.clone()),
        _ => Verdict::Open,
    }
}

type Sequences = BTreeSet<[u64; 3]>;

fn sequences(text: &str) -> Sequences {
    let words = text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut hash = DefaultHasher::new();
            w.to_lowercase().hash(&mut hash);
            hash.finish()
        })
        .collect::<Vec<_>>();
    words.windows(3).map(|w| [w[0], w[1], w[2]]).collect()
}

/// The one candidate whose recent messages are on the screen. Text that
/// several conversations share says nothing about any of them.
fn on_screen(screen: &str, texts: &[String], needed: usize) -> Option<usize> {
    let screen = sequences(screen);
    let texts = texts.iter().map(|t| sequences(t)).collect::<Vec<_>>();
    let mut scores = texts
        .iter()
        .enumerate()
        .map(|(i, own)| {
            let others = |seq: &&[u64; 3]| {
                !texts
                    .iter()
                    .enumerate()
                    .any(|(j, t)| i != j && t.contains(*seq))
            };
            (own.intersection(&screen).filter(others).count(), i)
        })
        .collect::<Vec<_>>();
    scores.sort_unstable_by(|a, b| b.cmp(a));
    let (best, index) = *scores.first()?;
    let next = scores.get(1).map_or(0, |(n, _)| *n);
    (best >= needed && best >= next * 3).then_some(index)
}

/// `closed`: the screen shows one of these sessions, not some other one.
async fn compare(host: &Host, pool: &[&Session], closed: bool, screen: &str) -> Option<Address> {
    let mut recent = pool.iter().filter(|s| s.can_read).collect::<Vec<_>>();
    recent.sort_by_key(|s| std::cmp::Reverse(s.updated_at.clone()));
    recent.truncate(MAX_COMPARED);
    let mut texts = Vec::with_capacity(recent.len());
    let mut missing = recent.len() < pool.len();
    for s in &recent {
        let mut query = ReadQuery::default();
        query.recent = true;
        query.last = Some(12);
        let page = match host.adapter(&s.backend) {
            Some(backend) => backend.read(s, &query).await.ok(),
            None => None,
        };
        missing |= page.is_none();
        let mut text = String::new();
        for entry in page.iter().flat_map(|p| &p.entries) {
            text.push_str(&entry.text);
            text.push('\n');
        }
        texts.push(text);
    }
    // The screen may show a conversation that is missing here. It can share a
    // few phrases with another one.
    let needed = match (closed, missing) {
        (true, false) => 1,
        (false, true) => MIN_MATCHES * 4,
        _ => MIN_MATCHES,
    };
    on_screen(screen, &texts, needed).map(|i| recent[i].address.clone())
}

/// `project-name` is the directory of the repository or the working directory.
/// A long one ends in three dots.
fn only_project(title: &str, cwd: Option<&std::path::Path>) -> bool {
    let cut = title.strip_suffix("...").filter(|cut| cut.len() >= 21);
    !title.is_empty()
        && cwd.is_some_and(|dir| {
            dir.ancestors()
                .filter_map(|p| p.file_name()?.to_str())
                .any(|name| same_text(name, title) || cut.is_some_and(|cut| name.starts_with(cut)))
        })
}

impl Memory {
    fn meet(&mut self, client: &Identity) {
        if self.client.as_ref() != Some(client) {
            *self = Self {
                client: Some(client.clone()),
                ..Self::default()
            };
        }
    }

    fn keep(&mut self, address: &Address, title: &str, seen: bool) {
        self.link = Some(Link {
            address: address.clone(),
            title: title.to_owned(),
            at: Instant::now(),
            seen,
        });
    }
}

pub(super) async fn look(
    host: &Host,
    shell: Option<&Identity>,
    facts: &Facts,
    sessions: &[Session],
    manual: Option<&Target>,
    memory: &mut Memory,
) -> Look {
    let Some(shell) = shell else {
        return Look::chosen(None, manual);
    };
    let own = automatic(shell, sessions).await;
    let frontend = index::frontend(Some(shell)).await;
    // A Node launcher keeps its own process name. The registered PID counts.
    let client = frontend.as_ref().map(|(_, owner)| owner.clone());
    let client = client.or_else(|| own.as_ref()?.process.clone());
    let cli = frontend
        .map(|(cli, _)| cli)
        .or_else(|| index::cli(own.as_ref()?.address.backend()));
    let Some((cli, client)) = cli.zip(client) else {
        *memory = Memory::default();
        return Look::chosen(None, manual);
    };
    memory.meet(&client);
    let raw = facts.title.as_deref().unwrap_or_default();
    let title = plain_title(raw);
    let link = |address: Address| Target {
        address,
        process: Some(client.clone()),
        client: None,
    };
    let sure = |address| Look {
        cli: Some(cli),
        shown: Shown::Session,
        target: Some(link(address)),
        compare: false,
        sure: true,
    };
    let plain = |shown| Look {
        cli: Some(cli),
        shown,
        ..Look::default()
    };
    let mut cwd = None;
    let mut viewer = None;
    let pool = match cli {
        "claude" => {
            let owner = client.clone();
            viewer = tokio::task::spawn_blocking(move || claude::viewer(&owner))
                .await
                .ok()
                .flatten();
            if viewer.is_none() {
                if is_list(cli, title) {
                    memory.moved = true;
                    memory.link = None;
                    return plain(Shown::List);
                }
                return match own {
                    Some(own) => sure(own.address),
                    None => Look::chosen(Some(cli), manual).or_new(),
                };
            }
            sessions
                .iter()
                .filter(|s| background(s) && listed(s))
                .collect::<Vec<_>>()
        }
        _ => {
            if let Some(own) = own {
                return sure(own.address);
            }
            let owner = client.clone();
            cwd = tokio::task::spawn_blocking(move || platform::cwd(&owner))
                .await
                .ok()
                .flatten();
            let live = |s: &&Session| {
                s.backend == cli && root(s) && s.state.source != Some(StateSource::Cached)
            };
            sessions.iter().filter(live).collect()
        }
    };
    let mut pool = pool;
    let mut unnamed = false;
    match cli {
        "codex" => {
            if let Some(notice) = CodexResume::read(Some(shell)).await {
                if let Some(target) = notice.target(sessions) {
                    return sure(target.address);
                }
            }
            // Codex protects its process, so its directory may be unreadable.
            // Its threads carry theirs.
            unnamed = only_project(title, cwd.as_deref())
                || pool.iter().any(|s| {
                    let dir = s.cwd.as_deref().map(std::path::Path::new);
                    s.name.is_none() && only_project(title, dir)
                });
            let owner = client.clone();
            let start = tokio::task::spawn_blocking(move || platform::arguments(&owner))
                .await
                .ok()
                .flatten()
                .and_then(|args| resumed_thread(&args));
            viewer = Some(Viewer {
                attached: true,
                start,
            });
        }
        // No conversation title means no conversation yet.
        "agy" => unnamed = facts.status.as_ref().is_some_and(|r| r.title.is_none()),
        "opencode" => {
            let dir = cwd.as_deref().and_then(|p| p.to_str());
            let here = pool.iter().filter(|s| s.cwd.as_deref() == dir);
            pool = here.copied().collect();
        }
        _ => {}
    }
    let (mut displayed, mut fitting) = (Vec::new(), Vec::new());
    if cli == "claude" && viewer.as_ref().is_some_and(|v| v.attached) {
        let workers = pool.iter().map(|s| (s.pid, s.id.clone()));
        let workers = workers.collect::<Vec<claude::Worker>>();
        let pid = client.pid;
        let shown = tokio::task::spawn_blocking(move || claude::displayed(pid, &workers)).await;
        for (s, fits) in pool.iter().copied().zip(shown.unwrap_or_default()) {
            displayed.extend(fits.map(|_| s));
            fitting.extend(fits.filter(|fits| *fits).map(|_| s));
        }
    }
    let scene = Scene {
        cli,
        title,
        status: facts.status.as_ref(),
        pool,
        viewer: viewer.as_ref(),
        unnamed,
        displayed,
        fitting,
    };
    let verdict = judge(&scene, memory, Instant::now());
    let report = facts.status.as_ref().map(|r| r.updated_at);
    let mut keep = true;
    let likely = match verdict {
        Verdict::Sure(address) => {
            let start = viewer.as_ref().and_then(|v| v.start.as_deref());
            memory.moved |= !scene
                .pool
                .iter()
                .any(|s| s.address == address && start.is_some_and(|start| started_as(s, start)));
            memory.keep(&address, title, false);
            return sure(address);
        }
        Verdict::List => {
            memory.moved = true;
            memory.link = None;
            return plain(Shown::List);
        }
        Verdict::New => {
            memory.moved = true;
            memory.link = None;
            return Look::chosen(Some(cli), manual).or_new();
        }
        Verdict::Likely(address) => Some(address),
        // Other terminals open and close sessions too. Look again each time.
        Verdict::Displayed(address) => {
            keep = false;
            Some(address)
        }
        Verdict::Open => None,
    };
    let key = (title.to_owned(), report);
    let mut found = None;
    if let Some(screen) = &facts.screen {
        let mut hash = DefaultHasher::new();
        (screen, title, report).hash(&mut hash);
        for s in &scene.pool {
            s.updated_at.hash(&mut hash);
        }
        let hash = hash.finish();
        found = match &memory.compared {
            Some((old, found)) if *old == hash => found.clone(),
            _ => {
                let closed = !scene.displayed.is_empty();
                let pool = match closed {
                    true => &scene.displayed,
                    false => &scene.pool,
                };
                let found = compare(host, pool, closed, screen).await;
                memory.compared = Some((hash, found.clone()));
                found
            }
        };
        memory.checked = Some(key.clone());
    }
    let confirmed = memory.checked.as_ref() == Some(&key);
    let seen = found.is_some();
    if let Some(address) = found.or(likely) {
        let seen = seen
            || memory
                .link
                .as_ref()
                .is_some_and(|l| l.seen && l.address == address);
        if manual.is_some() && !seen {
            // The user knows better than a guess.
            return Look {
                compare: !confirmed,
                ..Look::chosen(Some(cli), manual)
            };
        }
        if keep || seen {
            memory.keep(&address, title, seen);
        }
        return Look {
            compare: !confirmed,
            sure: false,
            ..sure(address)
        };
    }
    let open = Look::chosen(Some(cli), manual);
    Look {
        compare: !(scene.unnamed && confirmed),
        // Several new threads without a message look the same.
        ..if scene.unnamed { open.or_new() } else { open }
    }
}

impl Look {
    /// An explicit choice only picks the history on display.
    fn chosen(cli: Option<&'static str>, manual: Option<&Target>) -> Self {
        Self {
            cli,
            shown: match (manual, cli) {
                (Some(_), _) => Shown::Session,
                (None, Some(_)) => Shown::Unclear,
                (None, None) => Shown::Nothing,
            },
            target: manual.cloned(),
            compare: false,
            sure: manual.is_some(),
        }
    }

    fn or_new(mut self) -> Self {
        if self.shown == Shown::Unclear {
            self.shown = Shown::New;
        }
        self
    }
}

/// `codex resume <thread>`, with options in any place.
fn resumed_thread(args: &[String]) -> Option<String> {
    let mut args = args.iter().skip(1).skip_while(|a| *a != "resume").skip(1);
    args.find(|a| a.len() == 36 && a.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-'))
        .cloned()
}

#[cfg(test)]
mod tests;
