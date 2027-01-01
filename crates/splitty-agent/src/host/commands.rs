//! The commands and skills that a CLI itself knows. What `skills` finds in the
//! files stands in for them where the CLI does not say.
use super::*;
use std::path::{Path, PathBuf};
use tokio::time::Instant;

/// For how long the answer of a process counts, unless files change it. An
/// update of Claude Code shows only after this time.
const RECENT: Duration = Duration::from_secs(10 * 60);
/// How many folders are remembered.
const FOLDERS: usize = 32;
/// How many commands a frame carries.
pub(super) const MOST: usize = 256;

/// Claude Code starts a process for each answer. So there is one for all
/// panels, and one process at a time.
pub(super) struct Store {
    answers: tokio::sync::Mutex<BTreeMap<PathBuf, Answer>>,
    /// The folder of Claude Code's own files.
    config: Option<PathBuf>,
}

impl Default for Store {
    fn default() -> Self {
        Self {
            answers: Default::default(),
            config: libagentctl::ClaudeOptions::default().config_dir,
        }
    }
}

/// A hash of the content of a file. None without the file.
type Content = Option<u64>;

/// Which plugins there are and which of them are on. Claude Code alone knows
/// how to read that. A change is reason enough to ask it. The time of a file
/// is too coarse to tell two versions apart.
fn plugins(config: Option<&Path>) -> [Content; 2] {
    use std::{
        hash::{DefaultHasher, Hash, Hasher},
        io::Read,
    };
    ["plugins/installed_plugins.json", "settings.json"].map(|name| {
        let path = config?.join(name);
        // Opening anything else can wait for ever.
        path.metadata().ok()?.is_file().then_some(())?;
        let mut content = Vec::new();
        let file = std::fs::File::open(path).ok()?;
        file.take(1024 * 1024).read_to_end(&mut content).ok()?;
        let mut hash = DefaultHasher::new();
        content.hash(&mut hash);
        Some(hash.finish())
    })
}

struct Answer {
    /// What the files had to offer then.
    found: Vec<Skill>,
    plugins: [Content; 2],
    at: Instant,
    /// None for a failure, which is as recent as an answer.
    skills: Option<Vec<Skill>>,
}

impl Store {
    async fn ask(
        &self,
        backend: &dyn Backend,
        session: &Session,
        cwd: &Path,
        found: &[Skill],
        folder: impl FnOnce() -> Option<PathBuf> + Send + 'static,
    ) -> Option<Vec<Skill>> {
        let mut answers = self.answers.lock().await;
        answers.retain(|_, answer| answer.at.elapsed() < RECENT);
        // From before the question: a change during it is a reason to ask again.
        let config = self.config.clone();
        let plugins = tokio::task::spawn_blocking(move || plugins(config.as_deref()));
        let plugins = plugins.await.ok()?;
        let same = |answer: &&Answer| answer.found == found && answer.plugins == plugins;
        if let Some(answer) = answers.get(cwd).filter(same) {
            return answer.skills.clone();
        }
        // Another query can have taken a while. By now the process can have
        // ended, and another folder can have this path.
        let now = tokio::task::spawn_blocking(folder).await.ok()?;
        if now.as_deref() != Some(cwd) {
            return None;
        }
        let mut session = session.clone();
        // Where the process is, not what a record says.
        session.cwd = Some(cwd.to_str()?.to_owned());
        let skills = backend.skills(&session).await.ok();
        let skills = skills.map(|list| list.iter().filter_map(skills::slash).collect());
        // Claude Code always has commands of its own.
        let skills = skills.filter(|list: &Vec<_>| !list.is_empty());
        while answers.len() >= FOLDERS {
            let oldest = answers.iter().min_by_key(|(_, answer)| answer.at);
            let oldest = oldest.map(|(folder, _)| folder.clone())?;
            answers.remove(&oldest);
        }
        let answer = Answer {
            found: found.to_owned(),
            plugins,
            at: Instant::now(),
            skills: skills.clone(),
        };
        answers.insert(cwd.to_owned(), answer);
        skills
    }
}

/// `cwd` is the folder of a verified process of this conversation, and `found`
/// what the files have to offer there. Claude Code lists a session only after
/// the user has trusted its folder, so asking there loads nothing new. `folder`
/// looks for that folder once more.
pub(super) async fn list(
    host: &Arc<Host>,
    session: &Session,
    cwd: Option<&Path>,
    mut found: Vec<Skill>,
    folder: impl FnOnce() -> Option<PathBuf> + Send + 'static,
) -> Vec<Skill> {
    let direct = session.state.source == Some(StateSource::Direct);
    if let Some(backend) = host.adapter(&session.backend) {
        let service = || tokio::time::timeout(Duration::from_secs(2), backend.skills(session));
        match session.backend.as_str() {
            "claude" => {
                if let Some(cwd) = cwd.map(Path::to_owned) {
                    let (host, session, files) = (host.clone(), session.clone(), found.clone());
                    // On its own: it goes on without the chat that wanted it. A
                    // Claude that is killed leaves the record of its session.
                    let answer = tokio::spawn(async move {
                        let backend = host.adapter(&session.backend)?;
                        let commands = &host.commands;
                        commands.ask(backend, &session, &cwd, &files, folder).await
                    });
                    found = answer.await.ok().flatten().unwrap_or(found);
                }
            }
            // Codex can make /proc/<pid>/cwd unreadable. Ask its own service about
            // its verified thread directory. Never use that value for a file scan.
            "codex" if direct => {
                if let Ok(Ok(native)) = service().await {
                    // A supported provider is authoritative even for an empty list.
                    found.retain(|hint| !hint.token.starts_with('$'));
                    found.extend(
                        native
                            .iter()
                            .filter_map(|row| skills::codex(&row.name, &row.description, false)),
                    );
                }
            }
            // Its service reads the files of a folder only after the first
            // question about it, and does not say when it is done.
            "opencode" if direct => {
                if let Ok(Ok(native)) = service().await {
                    found.extend(native.iter().filter_map(skills::slash));
                }
            }
            _ => {}
        }
    }
    let mut seen = BTreeSet::new();
    found.retain(|hint| seen.insert(hint.token.clone()));
    found.truncate(MOST);
    found
}

#[cfg(test)]
mod tests {
    use super::{super::tests::stand_in, *};
    use libagentctl::backends::fake::FakeBackend;
    use serde_json::{json, Value};

    fn session(backend: &str, cwd: Option<&Path>) -> Session {
        let mut state = SessionState::new(Status::Idle);
        state.source = Some(StateSource::Direct);
        let mut session = Session::new(Address::new(backend, "one").unwrap(), state);
        session.cwd = cwd.map(|cwd| cwd.to_str().unwrap().to_owned());
        session
    }

    fn found(token: &str) -> Skill {
        Skill {
            token: token.into(),
            description: "From a file".into(),
            project: true,
        }
    }

    fn host(backend: impl Backend + 'static) -> Arc<Host> {
        host_with(backend, None)
    }

    fn host_with(backend: impl Backend + 'static, config: Option<&Path>) -> Arc<Host> {
        let mut host = Host::new(vec![Arc::new(backend)], receipts::Store(None)).unwrap();
        host.commands.config = config.map(Path::to_owned);
        Arc::new(host)
    }

    fn tokens(list: &[Skill]) -> Vec<&str> {
        list.iter().map(|skill| &*skill.token).collect()
    }

    #[tokio::test]
    async fn claude_code_lists_its_commands_without_a_turn() {
        let home = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        let project = project.path().canonicalize().unwrap();
        let read = |name: &str| std::fs::read_to_string(home.path().join(name)).unwrap();
        let mut options = libagentctl::ClaudeOptions::default();
        options.config_dir = Some(home.path().to_owned());
        options.executable = stand_in(
            home.path(),
            r#"printf '%s\n' "$@" > "$here/args"; env > "$here/env"; pwd > "$here/cwd"
            read -r question; echo "$question" > "$here/question"; cat "$here/answer""#,
        );
        let claude = libagentctl::ClaudeBackend::new(options);
        let ask = async |response: Value| {
            let answer = json!({"type":"control_response",
                "response":{"subtype":"success","request_id":"commands","response":response}});
            let lines = format!("{}\n{answer}\n", json!({"type":"system"}));
            std::fs::write(home.path().join("answer"), lines).unwrap();
            claude.skills(&session("claude", Some(&project))).await
        };
        let list = ask(json!({"account":{"email":"PRIVATE"},"commands":[
            {"name":"tidy","description":"Tidy\n up","source":"project"},
            {"name":"tools:review","description":"Long","menuDescription":"Short"},
            {"name":"__internal","description":""},
            {"name":"bad name","description":""},
            {"description":"no name"}]}))
        .await
        .unwrap();
        let list: Vec<_> = list.iter().filter_map(skills::slash).collect();
        let shown = |skill: &Skill| {
            let text = format!("{} {}", skill.token, skill.description);
            (text, skill.project)
        };
        assert_eq!(
            list.iter().map(shown).collect::<Vec<_>>(),
            [
                ("/tidy Tidy up".into(), true),
                ("/tools:review Short".into(), false)
            ]
        );

        let args = read("args");
        assert!(args.contains("--session-id\n73706c69-7474-4979-8"));
        for part in [
            "--print\n--no-session-persistence\n",
            "--strict-mcp-config\n--settings\n{\"disableAllHooks\":true}\n--tools\n\n",
        ] {
            assert!(args.contains(part), "{args}");
        }
        assert_eq!(read("cwd").trim_end(), project.to_str().unwrap());
        let asked: Value = serde_json::from_str(&read("question")).unwrap();
        assert_eq!(asked["request"], json!({"subtype":"initialize"}));
        assert!(read("env").contains("DISABLE_AUTOUPDATER=1"));

        // An older one answers without a list.
        assert!(ask(json!({})).await.is_err());
        assert!(claude.skills(&session("claude", None)).await.is_err());
    }

    #[tokio::test(start_paused = true)]
    async fn a_process_is_asked_again_only_for_a_reason() {
        let fake = FakeBackend::new("claude");
        fake.set_skills(Some(&["exit", "tidy"]));
        let host = host(fake.clone());
        // What its record says does not count.
        let session = session("claude", Some(Path::new("/elsewhere")));
        let (one, two) = (Path::new("/one"), Path::new("/two"));
        let files = vec![found("/old")];
        let ask = async |cwd: Option<&Path>, files: &Vec<Skill>| {
            let now = cwd.map(Path::to_owned);
            tokens(&list(&host, &session, cwd, files.clone(), || now).await).join(" ")
        };
        assert_eq!(ask(None, &files).await, "/old");
        assert!(fake.skill_queries().is_empty());
        for _ in 0..3 {
            assert_eq!(ask(Some(one), &files).await, "/exit /tidy");
        }
        assert_eq!(fake.skill_queries().len(), 1);
        ask(Some(two), &files).await;
        let folders: Vec<_> = fake.skill_queries().into_iter().flatten().collect();
        assert_eq!(folders, ["/one", "/two"]);

        // A new file is a reason, and so is the time.
        let more = vec![found("/new"), found("/old")];
        ask(Some(one), &more).await;
        ask(Some(one), &more).await;
        assert_eq!(fake.skill_queries().len(), 3);
        tokio::time::advance(RECENT).await;
        // Without an answer there are the files. That is not tried all the time.
        for (round, none) in [None, Some(&[][..])].into_iter().enumerate() {
            fake.set_skills(none);
            for _ in 0..3 {
                assert_eq!(ask(Some(one), &more).await, "/new /old");
            }
            assert_eq!(fake.skill_queries().len(), 4 + round);
            tokio::time::advance(RECENT).await;
        }

        // The process has moved on or ended while another query ran.
        for now in [Some(two.to_owned()), None] {
            let all = list(&host, &session, Some(one), more.clone(), || now).await;
            assert_eq!(all, more);
        }
        assert_eq!(fake.skill_queries().len(), 5);

        for folder in 0..2 * FOLDERS {
            ask(Some(&PathBuf::from(format!("/{folder}"))), &files).await;
        }
        assert_eq!(host.commands.answers.lock().await.len(), FOLDERS);
    }

    #[tokio::test]
    async fn a_changed_plugin_is_a_reason_to_ask_again() {
        let config = tempfile::tempdir().unwrap();
        let fake = FakeBackend::new("claude");
        fake.set_skills(Some(&["exit"]));
        let host = host_with(fake.clone(), Some(config.path()));
        let session = session("claude", None);
        let asked = async || {
            for _ in 0..2 {
                let folder = || Some(PathBuf::from("/one"));
                list(&host, &session, Some(Path::new("/one")), vec![], folder).await;
            }
            fake.skill_queries().len()
        };
        assert_eq!(asked().await, 1);
        std::fs::create_dir(config.path().join("plugins")).unwrap();
        for (round, (name, text)) in [
            ("plugins/installed_plugins.json", "{}"),
            // The size is the same, and the time can be.
            ("plugins/installed_plugins.json", "[]"),
            ("settings.json", "{}"),
            ("settings.json", "{}"),
            ("history.jsonl", "{}"),
        ]
        .into_iter()
        .enumerate()
        {
            std::fs::write(config.path().join(name), text).unwrap();
            // Nothing else in that folder counts.
            assert_eq!(asked().await, 2 + round.min(2), "{name} {text}");
        }
    }

    #[tokio::test]
    async fn a_closed_chat_does_not_interrupt_the_process() {
        let home = tempfile::tempdir().unwrap();
        let mut options = libagentctl::ClaudeOptions::default();
        options.config_dir = Some(home.path().to_owned());
        options.executable = stand_in(
            home.path(),
            r#"echo > "$here/started"; read -r question
            while [ ! -e "$here/go" ]; do sleep 0.02; done
            echo '{"type":"control_response","response":{"request_id":"commands","response":{"commands":[{"name":"exit"}]}}}'
            cat; echo > "$here/ended""#,
        );
        let host = host(libagentctl::ClaudeBackend::new(options));
        let session = session("claude", None);
        let until = async |name: &str| {
            for _ in 0..250 {
                if home.path().join(name).exists() {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            panic!("{name}");
        };
        let cwd = Path::new("/");
        let folder = || Some(PathBuf::from("/"));
        tokio::select! {
            _ = list(&host, &session, Some(cwd), vec![], folder) => panic!("no answer yet"),
            () = until("started") => {}
        }
        std::fs::write(home.path().join("go"), "").unwrap();
        until("ended").await;
        // The next chat gets the answer without a look at the folder.
        let all = list(&host, &session, Some(cwd), vec![], || None).await;
        assert_eq!(tokens(&all), ["/exit"]);
    }

    #[tokio::test]
    async fn a_service_replaces_or_completes_what_the_files_say() {
        let files = || vec![found("/prompts:demo"), found("$old"), found("/tidy")];
        for (cli, expected) in [
            ("codex", "/prompts:demo /tidy $tidy $report"),
            ("opencode", "/prompts:demo $old /tidy /report"),
            ("agy", "/prompts:demo $old /tidy"),
        ] {
            let fake = FakeBackend::new(cli);
            fake.set_skills(Some(&["tidy", "report"]));
            let host = host(fake.clone());
            let mut session = session(cli, Some(Path::new("/one")));
            let all = list(&host, &session, None, files(), || None).await;
            assert_eq!(tokens(&all).join(" "), expected);
            // The file says more about the same command.
            let tidy = all.iter().find(|skill| skill.token == "/tidy");
            assert!(tidy.unwrap().project);
            let queries = fake.skill_queries().len();
            session.state.source = Some(StateSource::Cached);
            let all = list(&host, &session, None, files(), || None).await;
            assert_eq!(all, files());
            assert_eq!(fake.skill_queries().len(), queries);
        }
        let fake = FakeBackend::new("opencode");
        let many: Vec<_> = (0..2 * MOST).map(|i| format!("c{i}")).collect();
        fake.set_skills(Some(&many.iter().map(|name| &**name).collect::<Vec<_>>()));
        let session = session("opencode", None);
        let all = list(&host(fake), &session, None, files(), || None).await;
        assert_eq!(all.len(), MOST);
    }

    /// Answers requests by their path until the test ends.
    async fn serve(answers: impl Fn(&str) -> Value + Send + 'static) -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let mut head = Vec::new();
                while !head.ends_with(b"\r\n\r\n") {
                    head.push(stream.read_u8().await.unwrap());
                }
                let head = String::from_utf8(head).unwrap();
                let body = answers(head.split(' ').nth(1).unwrap()).to_string();
                let answer = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\n\
                     content-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                stream.write_all(answer.as_bytes()).await.unwrap();
            }
        });
        format!("http://{address}/")
    }

    #[tokio::test]
    async fn opencode_lists_the_commands_and_skills_of_a_folder() {
        let url = serve(|path| {
            let (path, query) = path.split_once('?').unwrap_or((path, ""));
            let folder = if query == "location%5Bdirectory%5D=%2Fwork%2Fapp" {
                "/work/app"
            } else {
                "/other"
            };
            let data = match path {
                "/api/info" => return json!({"pid":1,"version":"2.0.0"}),
                "/api/command" => json!([{"name":"init","description":"Set up"},
                    {"name":"team/review"}, {"name":"../up"}]),
                "/api/skill" => json!([{"id":"tidy","name":"Tidy up","path":"/x",
                    "description":"Tidy","content":"PRIVATE"}]),
                _ => panic!("{path}"),
            };
            json!({"location":{"directory":folder},"data":data})
        })
        .await;
        let mut options = libagentctl::OpenCodeOptions::default();
        options.endpoint = Some(libagentctl::OpenCodeEndpoint::new(url));
        let backend = libagentctl::OpenCodeBackend::new(options);
        let native = backend
            .skills(&session("opencode", Some(Path::new("/work/app"))))
            .await
            .unwrap();
        let list: Vec<_> = native.iter().filter_map(skills::slash).collect();
        assert_eq!(tokens(&list), ["/init", "/team/review", "/tidy"]);
        assert_eq!(list[0].description, "Set up");
        // An answer about another folder is none.
        let elsewhere = session("opencode", Some(Path::new("/work")));
        assert!(backend.skills(&elsewhere).await.is_err());
    }
}
