use super::*;

fn session(backend: &str, id: &str, name: Option<&str>) -> Session {
    let mut s = Session::new(
        Address::new(backend, id).unwrap(),
        SessionState::new(Status::Idle),
    );
    s.name = name.map(str::to_owned);
    s.can_read = true;
    if backend == "claude" {
        s.ext.insert("kind".into(), "background".into());
        s.ext.insert("background_id".into(), id[..8].into());
    }
    s
}

fn report(state: &str, at: u64) -> Report {
    Report {
        state: state.into(),
        title: None,
        updated_at: at,
    }
}

fn at(ms: i64) -> Option<String> {
    let nanos = i128::from(ms) * 1_000_000;
    let time = OffsetDateTime::from_unix_timestamp_nanos(nanos).unwrap();
    Some(time.format(&Rfc3339).unwrap())
}

const ATTACHED: Viewer = Viewer {
    attached: true,
    start: None,
};

fn scene<'a>(cli: &'a str, title: &'a str, pool: &'a [Session]) -> Scene<'a> {
    Scene {
        cli,
        title: plain_title(title),
        status: None,
        pool: pool.iter().collect(),
        viewer: (cli == "claude").then_some(&ATTACHED),
        unnamed: false,
        displayed: Vec::new(),
        fitting: Vec::new(),
    }
}

fn sure(s: &Session) -> Verdict {
    Verdict::Sure(s.address.clone())
}

fn likely(s: &Session) -> Verdict {
    Verdict::Likely(s.address.clone())
}

#[test]
fn activity_marks_do_not_belong_to_a_title() {
    for (raw, plain) in [
        ("✳ Fix the export", "Fix the export"),
        ("⠐ Fix the export", "Fix the export"),
        ("[ ! ] Action Required | Fix it | app", "Fix it | app"),
        ("[ . ] Action Required | app", "app"),
        ("Ü ber", "Ü ber"),
        ("next", "next"),
        ("", ""),
    ] {
        assert_eq!(plain_title(raw), plain, "{raw}");
    }
}

#[test]
fn several_clients_and_sessions_are_told_apart_by_the_title_on_screen() {
    let pool = [
        session("claude", "aaaaaaaa-1", Some("alpha question one")),
        session("claude", "bbbbbbbb-2", Some("beta-session")),
        session("claude", "cccccccc-3", None),
    ];
    let memory = Memory::default();
    let now = Instant::now();
    let look = |title| judge(&scene("claude", title, &pool), &memory, now);
    assert_eq!(look("✳ beta-session"), sure(&pool[1]));
    assert_eq!(look("alpha question one"), sure(&pool[0]));
    assert_eq!(look("claude agents"), Verdict::List);
    assert_eq!(look("1 awaiting input · claude agents"), Verdict::List);
    assert_eq!(look("Claude Code"), Verdict::Open);
}

#[test]
fn an_unnamed_session_is_found_by_the_instant_of_its_last_change() {
    let mut pool = [
        session("claude", "aaaaaaaa-1", None),
        session("claude", "bbbbbbbb-2", None),
    ];
    pool[0].state.updated_at = at(1_700_000_000_632);
    pool[1].state.updated_at = at(1_700_000_000_190);
    let memory = Memory::default();
    let now = Instant::now();
    let done = report("done", 1_700_000_000_633);
    let mut open = scene("claude", "Claude Code", &pool);
    open.status = Some(&done);
    assert_eq!(judge(&open, &memory, now), sure(&pool[0]));
    // Attaching reports `idle` at an instant no session knows.
    let idle = report("idle", 1_700_000_000_190);
    open.status = Some(&idle);
    assert_eq!(judge(&open, &memory, now), Verdict::Open);
    let between = report("done", 1_700_000_000_400);
    open.status = Some(&between);
    assert_eq!(judge(&open, &memory, now), Verdict::Open);
}

#[test]
fn the_start_of_a_client_counts_until_it_shows_something_else() {
    let pool = [
        session("claude", "aaaaaaaa-1", None),
        session("claude", "bbbbbbbb-2", Some("beta-session")),
    ];
    let now = Instant::now();
    let mut memory = Memory::default();
    for start in ["aaaaaaaa", "aaaaaaaa-1"] {
        let viewer = Viewer {
            attached: true,
            start: Some(start.into()),
        };
        let mut scene = scene("claude", "Claude Code", &pool);
        scene.viewer = Some(&viewer);
        assert_eq!(judge(&scene, &memory, now), likely(&pool[0]));
        // `claude attach beta` takes a part of the name.
        let part = Viewer {
            start: Some("beta".into()),
            ..viewer.clone()
        };
        scene.viewer = Some(&part);
        assert_eq!(judge(&scene, &memory, now), likely(&pool[1]));
        // Without an attachment the same process shows its list.
        let parked = Viewer {
            attached: false,
            ..viewer.clone()
        };
        scene.viewer = Some(&parked);
        assert_eq!(judge(&scene, &memory, now), Verdict::List);
    }
    memory.moved = true;
    assert_eq!(
        judge(&scene("claude", "Claude Code", &pool), &memory, now),
        Verdict::Open
    );
}

#[test]
fn a_session_on_display_is_found_without_a_name() {
    let pool = [
        session("claude", "aaaaaaaa-1", None),
        session("claude", "bbbbbbbb-2", None),
        session("claude", "cccccccc-3", None),
        session("claude", "dddddddd-4", Some("named")),
    ];
    let now = Instant::now();
    let mut memory = Memory::default();
    let look = |memory: &Memory, displayed: &[usize], fitting: &[usize]| {
        let mut scene = scene("claude", "Claude Code", &pool);
        scene.displayed = displayed.iter().map(|i| &pool[*i]).collect();
        scene.fitting = fitting.iter().map(|i| &pool[*i]).collect();
        judge(&scene, memory, now)
    };
    let displayed = |i: usize| Verdict::Displayed(pool[i].address.clone());
    assert_eq!(look(&memory, &[], &[]), Verdict::Open);
    assert_eq!(look(&memory, &[1, 2], &[2]), displayed(2));
    // Two terminals show it. The other one gave it its size.
    assert_eq!(look(&memory, &[1], &[]), displayed(1));
    assert_eq!(look(&memory, &[1, 2], &[1, 2]), Verdict::Open);
    assert_eq!(look(&memory, &[1, 2], &[]), Verdict::Open);
    // What is on display now counts more than an earlier guess, and less than
    // the text on the screen.
    memory.keep(&pool[1].address, "Claude Code", false);
    assert_eq!(look(&memory, &[1, 2], &[2]), displayed(2));
    assert_eq!(look(&memory, &[1, 2], &[1, 2]), likely(&pool[1]));
    memory.keep(&pool[1].address, "Claude Code", true);
    assert_eq!(look(&memory, &[1, 2], &[2]), likely(&pool[1]));
    assert_eq!(look(&memory, &[0, 2], &[2]), displayed(2), "closed since");
    // The title on the screen needs no such help.
    let mut titled = scene("claude", "named", &pool);
    titled.displayed = vec![&pool[1]];
    titled.fitting = vec![&pool[1]];
    assert_eq!(judge(&titled, &memory, now), sure(&pool[3]));
}

#[test]
fn a_link_survives_a_rename_but_not_a_different_title() {
    let mut pool = [
        session("claude", "aaaaaaaa-1", Some("first")),
        session("claude", "bbbbbbbb-2", Some("second")),
    ];
    let mut memory = Memory::default();
    memory.keep(&pool[0].address, "first", false);
    let start = Instant::now();
    let look = |pool: &[Session], title: &str, after: Duration| {
        judge(&scene("claude", title, pool), &memory, start + after)
    };
    // The terminal knows the new name before the native list does.
    assert_eq!(
        look(&pool, "fresh name", Duration::from_secs(2)),
        likely(&pool[0])
    );
    assert_eq!(
        look(&pool, "fresh name", RENAME + Duration::from_secs(1)),
        Verdict::Open
    );
    assert_eq!(look(&pool, "second", Duration::ZERO), sure(&pool[1]));
    pool[0].name = Some("fresh name".into());
    assert_eq!(look(&pool, "fresh name", Duration::ZERO), sure(&pool[0]));
}

#[test]
fn codex_threads_of_the_same_name_differ_in_the_time_of_their_turns() {
    let mut pool = [
        session("codex", "old", Some("run it")),
        session("codex", "new", Some("run it")),
    ];
    let ended = 1_797_981_205_865;
    pool[0].updated_at = at(ended as i64 - 60_000);
    pool[1].updated_at = at(1_797_981_205_000);
    let turn = report("done", ended);
    let mut memory = Memory::default();
    let now = Instant::now();
    let mut scene = scene("codex", "run it | shop", &pool);
    assert_eq!(judge(&scene, &memory, now), Verdict::Open);
    scene.status = Some(&turn);
    // The older one was the only one of this name before.
    memory.keep(&pool[0].address, scene.title, false);
    assert_eq!(
        judge(&scene, &memory, now),
        Verdict::Likely(pool[1].address.clone())
    );
    // Its text was on this screen, which says more.
    memory.keep(&pool[0].address, scene.title, true);
    assert_eq!(
        judge(&scene, &memory, now),
        Verdict::Likely(pool[0].address.clone())
    );
    // Both had a turn, the older one in the second before.
    pool[0].updated_at = at(1_797_981_204_000);
    let mut scene = self::scene("codex", "run it | shop", &pool);
    scene.status = Some(&turn);
    assert_eq!(
        judge(&scene, &Memory::default(), now),
        Verdict::Likely(pool[1].address.clone())
    );
}

#[test]
fn codex_titles_name_the_thread_even_when_they_are_cut() {
    let long = "Investigate why the exporter buffers the complete file in memory";
    let pool = [
        session("codex", "one", Some("alpha question one")),
        session("codex", "two", Some("alpha question")),
        session("codex", "three", Some(long)),
        session("codex", "four", None),
    ];
    let memory = Memory::default();
    let now = Instant::now();
    let look = |title| judge(&scene("codex", title, &pool), &memory, now);
    assert_eq!(look("⠸ alpha question one | app"), sure(&pool[0]));
    assert_eq!(look("alpha question | app"), sure(&pool[1]));
    assert_eq!(
        look("Investigate why the exporter buffers the comp... | app"),
        sure(&pool[2])
    );
    assert_eq!(look("app"), Verdict::Open, "a custom title");
    // Only the project: a new thread, whatever this terminal showed before.
    let mut before = Memory::default();
    before.keep(&pool[1].address, "alpha question | app", false);
    let fresh = |pool: &[Session]| {
        let mut new = scene("codex", "app", pool);
        new.unnamed = true;
        judge(&new, &before, now)
    };
    assert_eq!(fresh(&pool[..3]), Verdict::New);
    assert_eq!(fresh(&pool), likely(&pool[3]));
    let several = [pool[3].clone(), session("codex", "five", None)];
    assert_eq!(fresh(&several), Verdict::Open);
    let cwd = std::path::Path::new("/home/me/app/src");
    assert!(only_project("app", Some(cwd)) && only_project("src", Some(cwd)));
    assert!(!only_project("alpha | app", Some(cwd)) && !only_project("", Some(cwd)));
    let cwd = std::path::Path::new("/home/me/a-project-with-a-long-name");
    assert!(only_project("a-project-with-a-long...", Some(cwd)));
    assert!(!only_project("a-project-with-a-list...", Some(cwd)));
    assert!(!only_project("a-project...", Some(cwd)));
}

/// A new thread has no name for some seconds, and sometimes none at all.
#[test]
fn codex_titles_begin_with_the_task_of_a_thread_without_a_name() {
    let thread = |id: &str, name: Option<&str>, task: &str, cwd: &str| {
        let mut s = session("codex", id, name);
        s.ext.insert("intent".into(), task.into());
        s.cwd = Some(cwd.into());
        s
    };
    let long = "Run `cargo test` in *every* crate, then tell me what fails\n\nand why";
    let mut pool = [
        thread("one", None, long, "/home/me/app"),
        thread("two", None, long, "/home/me/shop"),
        thread("three", None, "Fix the build", "/home/me/app"),
        thread("four", Some("Repair"), "Fix the docs", "/home/me/app"),
    ];
    let memory = Memory::default();
    let look =
        |pool: &[Session], title| judge(&scene("codex", title, pool), &memory, Instant::now());
    let cut = "⠸ Run cargo test in every crate, then tell me w... | app";
    assert_eq!(look(&pool, cut), sure(&pool[0]));
    assert_eq!(look(&pool, "Fix the build | app"), sure(&pool[2]));
    for other in [
        "Fix the build | shop",
        "Fix the | app",
        "Fix the... | app",
        "Fix the docs | app",
        "app",
    ] {
        assert_eq!(look(&pool, other), Verdict::Open, "{other}");
    }
    pool[1].cwd = pool[0].cwd.clone();
    assert_eq!(look(&pool, cut), Verdict::Open, "the same task twice");
    // Marks alone begin every task, and one word begins many.
    for title in [
        "------------------------... | app",
        "Fix ========================... | app",
    ] {
        assert_eq!(look(&pool[2..], title), Verdict::Open, "{title}");
    }
}

#[test]
fn equal_names_need_the_text_on_the_screen() {
    let pool = [
        session("codex", "one", Some("continue")),
        session("codex", "two", Some("continue")),
    ];
    let now = Instant::now();
    let mut memory = Memory::default();
    let same = scene("codex", "continue | app", &pool);
    assert_eq!(judge(&same, &memory, now), Verdict::Open);
    memory.keep(&pool[1].address, "continue | app", false);
    assert_eq!(judge(&same, &memory, now), likely(&pool[1]));

    let hello = "Hello! How can I help you today with this project?".to_owned();
    let alpha = format!("{hello}\nRows keep a stable identifier, so the selection survives.");
    let beta = format!("{hello}\nThe exporter now streams chunks instead of buffering the file.");
    let texts = [alpha.clone(), beta];
    let screen = "│ • The exporter now streams\n│   chunks instead of buffering the file. │";
    assert_eq!(on_screen(screen, &texts, MIN_MATCHES), Some(1));
    assert_eq!(on_screen(&hello, &texts, MIN_MATCHES), None, "shared text");
    assert_eq!(
        on_screen("The exporter now streams", &texts, MIN_MATCHES),
        None,
        "too little"
    );
    assert_eq!(
        on_screen(&texts.concat(), &texts, MIN_MATCHES),
        None,
        "both are visible"
    );
    assert_eq!(on_screen(screen, &[alpha], MIN_MATCHES), None);
    assert_eq!(on_screen(screen, &[], MIN_MATCHES), None);
    // Some conversation has no readable text. A few shared phrases then prove
    // nothing.
    assert_eq!(on_screen(screen, &texts, MIN_MATCHES * 4), None);
}

#[test]
fn antigravity_reports_the_conversation_title_with_its_status() {
    let pool = [
        session("agy", "one", Some("Exporter streams")),
        session("agy", "two", Some("Parser rows")),
    ];
    let memory = Memory::default();
    let mut status = report("idle", 1);
    status.title = Some("Parser rows".into());
    let mut open = scene("agy", "w", &pool);
    open.status = Some(&status);
    assert_eq!(judge(&open, &memory, Instant::now()), sure(&pool[1]));
}

#[test]
fn a_resumed_thread_is_read_from_any_place_in_the_command() {
    let id = "01a28a64-22fa-7e13-9a7b-9fefab24d68a";
    let args = |line: &[&str]| line.iter().map(|a| (*a).to_owned()).collect::<Vec<_>>();
    for line in [
        &["codex", "resume", id][..],
        &["codex", "--yolo", "resume", "--all", id],
    ] {
        assert_eq!(resumed_thread(&args(line)).as_deref(), Some(id));
    }
    for line in [
        &["codex", id][..],
        &["codex", "resume", "--last"],
        &["resume", "x", "y"],
    ] {
        assert_eq!(resumed_thread(&args(line)), None);
    }
}
