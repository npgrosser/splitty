use super::super::tests::command;
use super::*;
use clap::CommandFactory;
use std::fs;

/// A machine behind a scripted `ssh`: what would be its login shell runs here,
/// with a home and programs of its own.
struct Machine {
    dir: tempfile::TempDir,
}

const DAEMON: &str = r#"{"handshake":2,"server":{"version":"0.1.30","protocol":1,"path":"/x/splitty","transportVersions":[1]},"daemon":{"running":true,"pid":4711,"instance":"0123456789abcdef0123456789abcdef","transportVersion":1,"version":"0.1.30","protocol":1,"startedAt":"1760","keepsSessions":true,"started":true,"legacy":false},"screens":[]}"#;

const JOB: &str = r#"for a do case $a in --request-id=*) id=${a#*=};; esac; done
job="\"jobId\":\"j1\",\"requestId\":\"$id\",\"state\":\"running\"""#;

impl Machine {
    /// `answer` is what its `splitty` does with a job command, in `sh`, where
    /// `$job` has the fields of the job that the command is about.
    fn new(answer: &str) -> Self {
        let machine = Self {
            dir: tempfile::tempdir().expect("fixture"),
        };
        for name in ["home", "bin", "calls"] {
            fs::create_dir(machine.path(name)).expect("folder");
        }
        let root = machine.dir.path().display();
        machine.program(
            "ssh",
            &format!(
                "while [ \"$1\" != -- ]; do shift; done\nshift\n\
                 if [ -f '{root}/refuses' ]; then cat '{root}/refuses' >&2; exit 255; fi\n\
                 cd '{root}/home'\n\
                 exec env -i HOME='{root}/home' PATH='{root}/bin:/usr/bin:/bin' sh -c \"$1\""
            ),
        );
        let splitty = format!(
            "calls='{root}/calls'\ncount=$(ls \"$calls\" | wc -l)\n\
             for a do printf '%s\\0' \"$a\"; done > \"$calls/$((count))\"\n\
             if [ \"$1\" = remote-handshake ]; then echo '{DAEMON}'; exit; fi\n\
             cd '{root}'\n{JOB}\n{answer}"
        );
        machine.program("bin/splitty", &splitty);
        machine
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    /// Another process writes it. What other tests start at the same moment
    /// would hold a file of this process open, and nobody can run it then.
    fn program(&self, name: &str, script: &str) {
        let path = self.path(name);
        fs::create_dir_all(path.parent().expect("parent")).expect("folder");
        let write = r#"printf '#!/bin/sh\n%s\n' "$2" > "$1" && chmod 755 "$1""#;
        let written = std::process::Command::new("sh")
            .args(["-c", write, "sh"])
            .arg(path)
            .arg(script)
            .status();
        assert!(written.expect("sh").success());
    }

    /// What its `splitty` was called with so far.
    fn calls(&self) -> Vec<Vec<String>> {
        let read = |index: usize| fs::read(self.path("calls").join(index.to_string())).ok();
        let calls = (0..).map_while(read).map(|call| {
            let text = String::from_utf8(call).expect("UTF-8");
            text.split_terminator('\0').map(str::to_owned).collect()
        });
        calls.collect()
    }

    async fn run(&self, args: &[&str]) -> Result<Outcome, Failure> {
        self.with(args, None).await
    }

    async fn with(&self, args: &[&str], input: Option<&[u8]>) -> Result<Outcome, Failure> {
        let ssh = Ssh::stdio_only(target("me@vm1").expect("target"));
        let ssh = ssh.with_program(self.path("ssh"));
        execute(&ssh, command(args), input.map(<[u8]>::to_vec)).await
    }
}

/// The value of an option in a call.
fn given<'a>(call: &'a [String], name: &str) -> Option<&'a str> {
    let name = format!("--{name}=");
    call.iter().find_map(|word| word.strip_prefix(&name))
}

/// cli, Jobs On A Host: the host gets every option, also one that is new.
#[test]
fn a_command_for_a_host_loses_no_option() {
    #[derive(clap::Parser)]
    struct Cli {
        #[command(subcommand)]
        _command: Commands,
    }
    let commands = [
        &["run", "--tab", "--background", "--name=-x", "--cwd=/w/a b"][..],
        &["run", "--split=left", "--screen=s", "--pane=p", "--cwd=~"],
        &["run", "--new-screen", "--request-id=r", "--cwd=/"],
        &["jobs"],
        &["inspect", "id"],
        &["wait", "id", "--since=-c", "--timeout=90s"],
        &["logs", "id", "--tail=0", "--limit=9", "--wait=2s"],
        &["logs", "id", "--since=c", "--format=raw"],
        &["input", "id"],
        &["stop", "id"],
        &["forget", "id"],
    ];
    let mut sent = std::collections::BTreeSet::new();
    for line in commands {
        let mut line = line.to_vec();
        if line[0] == "run" {
            line.extend(["--", "sh", "-c", "--name=y; --", "--", ""]);
        }
        let words = arguments(&command(&line)).expect("words");
        assert_eq!(words[1], "--json");
        // The host understands what was meant.
        let again = words.iter().map(String::as_str).collect::<Vec<_>>();
        assert_eq!(arguments(&command(&again)).expect("words"), words);
        for word in words[1..].iter().take_while(|word| *word != "--") {
            let name = word.trim_start_matches("--").split('=').next();
            sent.insert((words[0].clone(), name.expect("name").to_owned()));
        }
        if line[0] == "run" {
            assert!(words.ends_with(&["--", "sh", "-c", "--name=y; --", "--", ""].map(Into::into)));
        }
    }
    for command in Cli::command().get_subcommands() {
        for option in command.get_arguments().filter_map(|arg| arg.get_long()) {
            let name = command.get_name().to_owned();
            let known = name == "agent" || ["host", "help"].contains(&option);
            assert!(
                known || sent.contains(&(name.clone(), option.to_owned())),
                "{name} --{option}"
            );
        }
    }
}

/// cli, Jobs On A Host (Start, wait and read) and Folder And Daemon Of A Host
/// (No folder given, First job on a host).
#[tokio::test]
async fn a_launch_on_a_host_has_its_folder_its_daemon_and_these_arguments() {
    let machine = Machine::new(r#"echo "{$job}""#);
    let home = machine.path("home").to_str().expect("path").to_owned();
    let hostile = "Fix the \"export\" test:\n$(touch ran) `touch ran` 'it' !! \\n %s\n";
    let program = ["--", "codex", hostile, "-x", ""];
    let mut ids = Vec::new();
    for (cwd, expected) in [
        (None, home.clone()),
        (Some("~"), home.clone()),
        (Some("~/app"), format!("{home}/app")),
        (Some("app/x"), format!("{home}/app/x")),
        (Some("/srv"), "/srv".into()),
    ] {
        let before = machine.calls().len();
        let mut args = vec!["run", "--name", "a task"];
        args.extend(cwd.into_iter().flat_map(|cwd| ["--cwd", cwd]));
        args.extend(program);
        let (job, exit, text) = machine.run(&args).await.expect("job");
        assert_eq!((&job["jobId"], exit, text), (&json!("j1"), 0, None));
        let calls = machine.calls();
        let [daemon, launch] = &calls[before..] else {
            panic!("{calls:?}");
        };
        assert_eq!(
            daemon,
            &["remote-handshake", "--json", "--ensure-daemon"].map(String::from)
        );
        assert_eq!(given(launch, "cwd"), Some(expected.as_str()));
        assert_eq!(given(launch, "name"), Some("a task"));
        assert!(launch.ends_with(&program.map(String::from)), "{launch:?}");
        ids.push(given(launch, "request-id").expect("ID").to_owned());
    }
    // However an ID is written, a server names the attempt like this.
    let spelled = ids[0].to_uppercase();
    let again = ["run", "--request-id", &spelled, "--", "true"];
    let (job, _, _) = machine.run(&again).await.expect("job");
    assert_eq!(job["requestId"], json!(ids[0]));
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), 5, "each launch is an attempt of its own");
    assert!(!machine.path("home/ran").exists());
}

/// remote-hosts, Host Server Apart From The Desktop App (A job on a macOS
/// host) and the daemon of a version that the window has installed.
#[tokio::test]
async fn the_server_of_the_running_daemon_does_the_work() {
    let machine = Machine::new("exit 9");
    machine.program(
        "bin/uname",
        "case $1 in -s) echo Darwin;; *) echo arm64;; esac",
    );
    let installed = "home/.local/share/splitty/remote/0.0.9";
    let log = machine.path("environment");
    machine.program(
        &format!("{installed}/splitty"),
        &format!(
            "if [ \"$1\" = daemon ]; then sleep 60; exit; fi\n\
             echo \"$SPLITTY_CONFIG_DIR $*\" >> '{}'\n{JOB}\necho \"{{\\\"jobs\\\":[],$job}}\"",
            log.display()
        ),
    );
    fs::write(machine.path(installed).join(".payload-sha256"), "x").expect("marker");
    let mut daemon = tokio::process::Command::new(machine.path(installed).join("splitty"))
        .args(["daemon", "run"])
        .kill_on_drop(true)
        .spawn()
        .expect("daemon");
    machine.run(&["jobs"]).await.expect("jobs");
    machine.run(&["run", "--", "true"]).await.expect("run");
    let calls = fs::read_to_string(log).expect("calls");
    let config = machine.path("home/.config/splitty");
    let calls = calls.lines().collect::<Vec<_>>();
    assert_eq!(calls[0], format!("{} jobs --json", config.display()));
    assert!(calls[1].contains(" run --json "), "no handshake: {calls:?}");
    assert_eq!(calls.len(), 2);
    assert_eq!(machine.calls().len(), 0, "the one in the PATH is another");
    daemon.kill().await.expect("kill");
}

/// cli, Folder And Daemon Of A Host (Nothing runs there).
#[tokio::test]
async fn only_a_launch_starts_the_daemon_of_a_host() {
    let none = r#"echo '{"code":"request_failed","error":"no running Splitty server found (tried SPLITTY_SOCK, daemon.json)"}'; exit 1"#;
    let machine = Machine::new(none);
    for args in [
        &["jobs"][..],
        &["inspect", "j1"],
        &["wait", "j1"],
        &["stop", "j1"],
    ] {
        let failure = machine.run(args).await.expect_err("no daemon");
        assert_eq!(failure.exit, 1);
        assert_eq!(failure.value["code"], "daemon");
        let error = failure.value["error"].as_str().expect("error");
        assert!(error.contains("me@vm1"), "{error}");
        assert!(failure.value.get("outcome").is_none());
    }
    let calls = machine.calls();
    assert_eq!(calls.len(), 4);
    assert!(calls.iter().all(|call| call[0] != "remote-handshake"));
}

/// cli, Jobs On A Host (Start, wait and read, Input): what the host answers
/// comes back as it is.
#[tokio::test]
async fn answers_keep_their_status_their_text_and_their_errors() {
    let machine = Machine::new(
        r#"case $1 in
wait) echo "{$job,\"outcome\":\"blocked\",\"error\":null}"; exit 3;;
logs) printf '%s\n' '{"data":"two\nlines","nextCursor":"c","state":"running"}';;
input) cat > typed; echo '{"ok":true}';;
stop) echo '{"code":"not_found","error":"job or grant not found"}'; exit 1;;
esac"#,
    );
    let (job, exit, text) = machine.run(&["wait", "j1"]).await.expect("wait");
    assert_eq!((&job["outcome"], exit, text), (&json!("blocked"), 3, None));
    let (logs, exit, text) = machine.run(&["logs", "j1"]).await.expect("logs");
    assert_eq!((exit, text.as_deref()), (0, Some("two\nlines")));
    assert_eq!(logs["nextCursor"], "c");
    let typed = "\x1b[200~ö\n\x1b[201~\r".as_bytes();
    machine
        .with(&["input", "j1"], Some(typed))
        .await
        .expect("input");
    assert_eq!(fs::read(machine.path("typed")).expect("typed"), typed);
    let failure = machine.run(&["stop", "j1"]).await.expect_err("stop");
    assert_eq!(failure.exit, 1);
    assert_eq!(
        failure.value,
        json!({"code":"not_found","error":"me@vm1: job or grant not found","host":"me@vm1"})
    );
}

/// cli, Jobs On A Host (Connection lost during a wait).
#[tokio::test]
async fn a_wait_outlasts_a_lost_connection_and_its_time_goes_on() {
    let machine = Machine::new(
        r#"if [ ! -f again ]; then : > again; sleep 0.3; exit 255; fi
echo "{$job,\"outcome\":\"done\"}""#,
    );
    let args = ["wait", "j1", "--since", "c+/=", "--timeout", "1h"];
    let (job, exit, _) = machine.run(&args).await.expect("wait");
    assert_eq!((&job["outcome"], exit), (&json!("done"), 0));
    let calls = machine.calls();
    assert_eq!(calls.len(), 2);
    let left = calls.iter().map(|call| {
        assert_eq!(given(call, "since"), Some("c+/="));
        let left = given(call, "timeout").expect("timeout");
        let left = left.strip_suffix("ms").expect("unit");
        left.parse::<u64>().expect("number")
    });
    let left = left.collect::<Vec<_>>();
    assert!(left[0] <= 3_600_000 && left[1] + 300 <= left[0], "{left:?}");

    // It does not go on for ever, and says what it is about.
    let machine = Machine::new("exit 255");
    let started = Instant::now();
    let failure = machine.run(&["wait", "j1", "--timeout", "2s"]).await;
    let failure = failure.expect_err("lost");
    assert_eq!(failure.value["code"], "connection_lost");
    assert!(failure.value.get("outcome").is_none());
    assert!(started.elapsed() < Outage::LONGEST);
    assert!(machine.calls().len() > 1);
}

/// cli, Jobs On A Host (Connection lost during a wait): 30 seconds for each
/// outage, and attempts that reach nobody belong to the same one.
#[tokio::test(start_paused = true)]
async fn a_wait_looks_for_its_host_for_half_a_minute() {
    let mut outage = Outage::default();
    for _ in 0..3 {
        assert!(outage.goes_on(Duration::from_secs(3600)), "it was there");
        for _ in 0..2 {
            tokio::time::advance(Duration::from_secs(14)).await;
            assert!(outage.goes_on(Duration::ZERO));
        }
        tokio::time::advance(Duration::from_secs(2)).await;
        assert!(!outage.goes_on(Duration::from_secs(2)));
    }
}

/// cli, A Host That Cannot Be Used (Connection lost during a launch).
#[tokio::test]
async fn a_launch_whose_answer_is_lost_can_be_repeated() {
    let machine = Machine::new(
        r#"if [ ! -f again ]; then : > again; exit 255; fi
echo "{$job}""#,
    );
    let launch = machine.run(&["run", "--", "true"]).await;
    let failure = launch.expect_err("lost");
    assert_eq!(failure.value["code"], "connection_lost");
    assert_eq!(failure.value["outcome"], "unknown");
    let id = failure.value["requestId"].as_str().expect("request ID");
    let again = ["run", "--request-id", id, "--", "true"];
    machine.run(&again).await.expect("job");
    let calls = machine.calls();
    let ids = calls.iter().filter_map(|call| given(call, "request-id"));
    assert_eq!(ids.collect::<Vec<_>>(), [id, id], "one launch each time");
    let other = Machine::new("exit 255");
    let failure = other.run(&["stop", "j1"]).await.expect_err("lost");
    assert_eq!(failure.value["outcome"], "unknown");
}

/// cli, A Host That Cannot Be Used (An answer that is none): it says nothing
/// about a launch, which can have happened.
#[tokio::test]
async fn an_answer_that_is_none_is_no_success() {
    for said in [
        "",
        "null",
        "{}",
        "[]",
        r#"{"foo":1}"#,
        r#"{"jobId":"#,
        r#"{"jobs":{},"jobId":1}"#,
        r#"{"ok":false,"data":null}"#,
    ] {
        let machine = Machine::new(&format!("printf '%s' '{said}'"));
        for args in [
            &["jobs"][..],
            &["inspect", "j1"],
            &["wait", "j1"],
            &["logs", "j1"],
            &["run", "--", "true"],
            &["input", "j1"],
            &["stop", "j1"],
            &["forget", "j1"],
        ] {
            let failure = machine.run(args).await.expect_err(said);
            let value = &failure.value;
            assert_eq!(
                (&value["code"], failure.exit),
                (&json!("invalid_answer"), 1)
            );
            let changes = ["run", "input", "stop", "forget"].contains(&args[0]);
            let unknown = value["outcome"] == "unknown";
            assert_eq!(unknown, changes, "{args:?}: {value}");
            assert_eq!(value["requestId"].is_string(), args[0] == "run", "{value}");
        }
    }
}

/// cli, A Host That Cannot Be Used (An answer that is none): every form with
/// every status. Only the answer of the command itself is a success, and no
/// failure ends with the status of one.
#[test]
fn only_the_answer_of_the_command_is_a_success() {
    use std::os::unix::process::ExitStatusExt;
    let job = |id: &str, outcome: Option<&str>| {
        let request = if id == "j1" { "r" } else { "r2" };
        json!({"jobId":id,"requestId":request,"state":"running","outcome":outcome}).to_string()
    };
    let forms = [
        ("list", json!({"jobs":[]}).to_string()),
        ("text", json!({"data":"x","state":"running"}).to_string()),
        ("only text", json!({"data":"x"}).to_string()),
        ("receipt", json!({"ok":true,"jobId":"j1"}).to_string()),
        ("other receipt", json!({"ok":true,"jobId":"j2"}).to_string()),
        ("only ok", json!({"ok":true}).to_string()),
        ("job", job("j1", None)),
        ("done", job("j1", Some("done"))),
        ("blocked", job("j1", Some("blocked"))),
        // A later version can know more, and its status says what it means.
        ("later", job("j1", Some("later"))),
        ("other job", job("j2", Some("done"))),
        (
            "no state",
            json!({"jobId":"j1","requestId":"r","outcome":"done"}).to_string(),
        ),
        ("failure", json!({"code":"x","error":"y"}).to_string()),
        ("only a code", json!({"code":"success"}).to_string()),
        (
            "other types",
            json!({"ok":1,"jobs":{},"data":1,"jobId":1,"code":1}).to_string(),
        ),
        ("null", "null".into()),
        ("cut off", r#"{"jobId":"j1","requestId":"r","#.into()),
        ("nothing", String::new()),
    ];
    for args in [
        &["run", "--request-id=r", "--", "true"][..],
        &["jobs"],
        &["inspect", "j1"],
        &["wait", "j1"],
        &["logs", "j1"],
        &["input", "j1"],
        &["stop", "j1"],
        &["forget", "j1"],
    ] {
        let command = command(args);
        let cases = forms.iter().flat_map(|(form, said)| {
            let statuses = [0, 1, 2, 3, 4, 124];
            statuses.map(|status| (*form, said.clone(), status))
        });
        for (form, said, status) in cases {
            let right = match args[0] {
                "jobs" => (form, status) == ("list", 0),
                "logs" => (form, status) == ("text", 0),
                "forget" => (form, status) == ("receipt", 0),
                "input" => status == 0 && ["receipt", "only ok"].contains(&form),
                "wait" => [("done", 0), ("blocked", 3), ("later", 4)].contains(&(form, status)),
                _ => status == 0 && ["job", "done", "blocked", "later"].contains(&form),
            };
            let case = format!("{} {form} {status}", args[0]);
            let answer = Answer {
                status: std::process::ExitStatus::from_raw(status << 8),
                stdout: said.into_bytes(),
                stderr: String::new(),
            };
            let (sure, failure) = match read("vm1", &command, answer) {
                Ok((_, exit)) => {
                    assert!(right && exit == status, "{case}");
                    continue;
                }
                Err(Gap::Final(failure)) => (true, failure),
                Err(Gap::Lost(failure) | Gap::Unclear(failure)) => (false, failure),
            };
            assert!(!right, "{case}");
            assert_ne!(failure.exit, 0, "{case}");
            // Of anything else nobody knows whether the command did its work.
            let says_so = status != 0 && ["failure", "only a code"].contains(&form);
            assert_eq!(sure, says_so, "{case}");
        }
    }
}

/// access-control, Jobs On A Host Through The CLI (Hostile answers).
#[tokio::test]
async fn a_host_writes_nothing_that_a_terminal_acts_on() {
    let odd = r"\u001b]0;title\u0007one\r\n\ttwo\u009b31m";
    let machine = Machine::new(&format!(
        "case $1 in\nlogs) printf '%s\\n' '{{\"data\":\"{odd}\",\"state\":\"running\"}}';;\n\
         *) printf '%s\\n' '{{\"code\":\"{odd}\",\"error\":\"{odd}\",\"requestId\":\"{odd}\"}}'; exit 1;;\nesac"
    ));
    let acts = |c: char| c.is_control() && !matches!(c, '\n' | '\t');
    let printed = async |args: &[&str], json| {
        let (output, errors, _) = super::super::printed(machine.run(args).await, json);
        let all = output + &errors;
        assert!(!all.contains(acts), "{all:?}");
        all
    };
    assert_eq!(
        printed(&["logs", "j1"], false).await,
        "]0;titleone\n\ttwo31m"
    );
    let error = printed(&["stop", "j1"], false).await;
    assert_eq!(error.matches("]0;titleone").count(), 2, "{error}");
    // JSON keeps it, in writing.
    let json = printed(&["stop", "j1"], true).await;
    assert!(json.contains(r"\u001b]0;") && json.contains(r"\u009b31m"));
    fs::write(
        machine.path("refuses"),
        "\u{1b}[2JPermission denied\u{7} (publickey).",
    )
    .expect("script");
    assert!(printed(&["jobs"], false)
        .await
        .contains("Permission denied"));
}

/// cli, A Host That Cannot Be Used (No login without a question, No Splitty
/// there).
#[tokio::test]
async fn a_host_that_cannot_be_used_says_what_to_do() {
    let machine = Machine::new("exit 9");
    for (says, code, hint) in [
        (
            "me@vm1: Permission denied (publickey,password).",
            "auth",
            "logs in with a key",
        ),
        (
            "Host key verification failed.",
            "host_key",
            "check the fingerprint",
        ),
        (
            "ssh: connect to host vm1 port 22: No route to host",
            "unreachable",
            "with `ssh me@vm1`",
        ),
    ] {
        fs::write(machine.path("refuses"), says).expect("script");
        let started = Instant::now();
        for args in [&["wait", "j1"][..], &["run", "--", "true"]] {
            let failure = machine.run(args).await.expect_err("refused");
            let value = &failure.value;
            assert_eq!((&value["code"], failure.exit), (&json!(code), 1));
            assert_eq!(value["host"], "me@vm1");
            assert!(value["error"].as_str().expect("error").contains(says));
            assert!(
                value["hint"]
                    .as_str()
                    .is_some_and(|given| given.contains(hint)),
                "{value}"
            );
            assert!(value.get("outcome").is_none(), "nothing was sent: {value}");
        }
        assert!(
            started.elapsed() < Outage::LONGEST,
            "a first connection is no outage"
        );
    }
    fs::remove_file(machine.path("refuses")).expect("script");
    assert!(machine.calls().is_empty());

    fs::remove_file(machine.path("bin/splitty")).expect("program");
    for args in [&["jobs"][..], &["run", "--", "true"]] {
        let failure = machine.run(args).await.expect_err("no Splitty");
        assert_eq!(failure.value["code"], "not_installed");
        let hint = failure.value["hint"].as_str().expect("hint");
        assert!(hint.contains("Open me@vm1 in Splitty"), "{hint}");
    }

    // With `--json` an older program and an older server say it like this.
    let parser = r#"printf '%s\n' '{"code":"usage","error":"error: unrecognized subcommand '"'$1'"'\n\nUsage: splitty <COMMAND>\n"}'; exit 2"#;
    let server = r#"echo '{"code":"unsupported","error":"server does not support waiting for jobs"}'; exit 1"#;
    for old in [parser, server] {
        let failure = Machine::new(old).run(&["wait", "j1"]).await;
        let failure = failure.expect_err("old");
        assert_eq!(
            (&failure.value["code"], failure.exit),
            (&json!("unsupported"), 1)
        );
        let hint = failure.value["hint"].as_str().expect("hint");
        assert!(hint.contains("Open me@vm1 in Splitty"), "{hint}");
    }
    let talks = Machine::new("echo 'Welcome!'; exit 0").run(&["jobs"]).await;
    let failure = talks.expect_err("no answer");
    assert_eq!(failure.value["code"], "invalid_answer");
    let error = failure.value["error"].as_str().expect("error");
    assert!(error.ends_with("Welcome!"), "{error}");

    // An account that may not run commands. Nobody tried to install anything.
    let closed = Machine::new("exit 9");
    closed.program("ssh", "echo 'This account is not available.' >&2; exit 1");
    let failure = closed.run(&["jobs"]).await.expect_err("closed");
    assert_eq!(failure.value["code"], "invalid_answer");
    let error = failure.value["error"].as_str().expect("error");
    assert!(error.contains("This account is not available."), "{error}");
    assert!(!error.contains("install"), "{error}");
}

/// access-control, Jobs On A Host Through The CLI (Option-like target) and
/// cli, A Host That Cannot Be Used.
#[tokio::test]
async fn odd_targets_and_lines_reach_no_host() {
    for odd in ["-oProxyCommand=x", "", "a b", "me@", "@this-computer"] {
        let failure = target(odd).expect_err(odd);
        assert_eq!((&failure.value["code"], failure.exit), (&json!("usage"), 2));
    }
    let machine = Machine::new("exit 9");
    let long = "x".repeat(130 * 1024);
    let failure = machine.run(&["inspect", &long]).await.expect_err("long");
    assert_eq!((&failure.value["code"], failure.exit), (&json!("usage"), 2));
    assert!(machine.calls().is_empty());
}

#[test]
fn folders_below_the_home_directory() {
    let home = Path::new("/home/me");
    for (path, expected) in [
        ("~", "/home/me"),
        ("~/", "/home/me"),
        ("~/a/b", "/home/me/a/b"),
        ("a/~", "/home/me/a/~"),
        ("~you/a", "/home/me/~you/a"),
        ("/w/~", "/w/~"),
    ] {
        assert_eq!(
            at_home(Path::new(path), home),
            Path::new(expected),
            "{path}"
        );
    }
}
