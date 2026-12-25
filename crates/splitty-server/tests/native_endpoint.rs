//! OS smoke: a genuinely different user, rather than mocked credentials, must
//! be rejected by both filesystem permissions and the server's credential gate.
#![cfg(unix)]
use splitty_server::native::endpoint;
use std::{os::unix::fs::PermissionsExt, path::Path, process::Stdio, time::Duration};
use tokio::process::Command;

fn other_user(script: &str, path: &Path) -> Command {
    let mut command = if let Ok(distribution) = std::env::var("WSL_DISTRO_NAME") {
        let mut command = Command::new("wsl.exe");
        command.args([
            "--distribution",
            &distribution,
            "--user",
            "nobody",
            "--cd",
            "/tmp",
            "--exec",
        ]);
        command
    } else {
        let mut command = Command::new("sudo");
        command.args(["-n", "-u", "nobody", "--"]);
        command
    };
    command
        .args(["/usr/bin/python3", "-c", script])
        .arg(path)
        .current_dir("/tmp")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    command
}

#[tokio::test]
async fn another_os_user_cannot_reach_application_data_even_after_modes_are_loosened() {
    // macOS $TMPDIR has private ancestors that would defeat the second,
    // deliberately loosened-mode probe before peer credentials are tested.
    let dir = tempfile::tempdir_in("/tmp").unwrap();
    let root = dir.path().canonicalize().unwrap();
    std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o775)).unwrap();
    let private = root.join("private");
    let path = private.join(endpoint::SOCKET_NAME);
    let cwd = std::env::current_dir().unwrap();
    let bound = endpoint::bind(&path).await.unwrap();
    let client = endpoint::connect(&path).await.unwrap();
    let (peer, _) = bound.listener.accept().await.unwrap();
    endpoint::verify_peer(&client).unwrap();
    endpoint::verify_peer(&peer).unwrap();
    drop((client, peer));
    assert_eq!(std::env::current_dir().unwrap(), cwd);
    assert_eq!(
        std::fs::metadata(&root).unwrap().permissions().mode() & 0o777,
        0o775
    );
    let probe = tokio::time::timeout(
        Duration::from_secs(20),
        other_user("import os; print(os.geteuid())", &path).output(),
    )
    .await;
    let Ok(Ok(probe)) = probe else {
        eprintln!("native endpoint alternate-user smoke unavailable: configure passwordless sudo or WSL interop");
        return;
    };
    if !probe.status.success() {
        eprintln!(
            "native endpoint alternate-user smoke unavailable: {}",
            String::from_utf8_lossy(&probe.stderr)
        );
        return;
    }
    let uid = String::from_utf8(probe.stdout)
        .unwrap()
        .trim()
        .parse::<u32>()
        .unwrap();
    assert_ne!(
        uid,
        nix::unistd::geteuid().as_raw(),
        "the smoke must actually use another OS user"
    );
    let denied = tokio::time::timeout(
        Duration::from_secs(20),
        other_user(
            r#"
import socket, sys
s = socket.socket(socket.AF_UNIX)
try: s.connect(sys.argv[1])
except PermissionError: sys.exit(0)
sys.exit(17)
"#,
            &path,
        )
        .output(),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(
        denied.status.success(),
        "private directory/socket allowed another user: {:?}",
        denied.status
    );

    // Deliberately damage only this temporary fixture's modes to test the
    // independent credential check. No application frame may be returned.
    std::fs::set_permissions(&private, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o666)).unwrap();
    let mut command = other_user(
        r#"
import socket, sys
s = socket.socket(socket.AF_UNIX)
s.settimeout(5)
s.connect(sys.argv[1])
try:
 s.sendall(b'SPLITTY\x01')
 data = s.recv(1)
except socket.timeout: sys.exit(18)
# macOS has several errors for a socket whose other side is just closing.
except OSError as error: print(error, file=sys.stderr); data = b''
sys.exit(0 if data == b'' else 19)
"#,
        &path,
    );
    let (child, rejected) = tokio::time::timeout(Duration::from_secs(20), async {
        tokio::join!(command.output(), async {
            let (stream, _) = bound.listener.accept().await.unwrap();
            let rejected = endpoint::verify_peer(&stream).is_err();
            drop(stream);
            rejected
        })
    })
    .await
    .unwrap();
    assert!(rejected, "peer credentials accepted another OS user");
    // 19 is the script's word for bytes, and 18 for a connection left open.
    let child = child.unwrap();
    assert!(
        child.status.success(),
        "other user was not cut off: {:?}, {}",
        child.status,
        String::from_utf8_lossy(&child.stderr)
    );
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
}

// A new process is necessary to isolate HOME, PATH and process-wide launcher
// discovery. Exercise the same private stdin/stdout endpoint used from Windows.
#[cfg(all(feature = "wsl-agents", target_os = "linux"))]
#[tokio::test]
async fn agent_helper_finds_user_local_clis_and_follows_the_first_transcript() {
    use serde_json::json;
    use std::fs;

    let home = tempfile::tempdir().unwrap();
    let bin = home.path().join(".local/bin");
    let registry = home.path().join(".claude/sessions");
    let project = home.path().join(".claude/projects/project");
    for dir in [&bin, &registry, &project] {
        fs::create_dir_all(dir).unwrap();
    }
    let pid = std::process::id();
    let id = "44ccc99d-3001-4ad3-8800-6a576bf56ec9";
    let stat = fs::read_to_string("/proc/self/stat").unwrap();
    let start = stat
        .rsplit_once(") ")
        .unwrap()
        .1
        .split_whitespace()
        .nth(19)
        .unwrap();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    let record = json!({"pid":pid,"sessionId":id,"kind":"interactive","cwd":"/project",
        "startedAt":now,"procStart":start,"status":"idle","version":"2.1.353","updatedAt":now});
    fs::write(registry.join(format!("{pid}.json")), record.to_string()).unwrap();
    for (name, version) in [("claude", "2.1.353"), ("codex", "codex-cli 0.179.0")] {
        let path = bin.join(name);
        // A pending Codex discovery must not block Claude. Release the
        // version probe only once the other provider has linked.
        let barrier = if name == "codex" {
            r#"while [ ! -e "$HOME/release" ]; do sleep 0.05; done"#
        } else {
            ":"
        };
        let script = format!(
            r#"#!/bin/sh
if [ "$1" = --version ]; then
  {barrier}
  echo ok > "$HOME/{name}.seen"
  echo '{version}'
elif [ "$1" = agents ]; then
  echo '[{record}]'
else
  trap '' TERM; sleep 60 &
  echo "$$ $!" > "$HOME/asked"
  wait
fi
"#
        );
        fs::write(&path, script).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_splitty"));
    command
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", home.path())
        .arg("desktop-agents");
    let hub = splitty_agent::Hub::start_wsl(command);
    let mut panel = hub.connect(Some(pid));
    let frames = &mut panel.frames;
    let asked = tokio::time::timeout(Duration::from_secs(15),async {
        frames.wait_for(|f| f.ready && f.target.is_some()).await.unwrap();
        {
            let frame = frames.borrow();
            assert!(frame.problem.is_none());
            assert!(frame.target.as_ref().is_some_and(|t|t.automatic()));
            let session=frame.selected().unwrap();
            assert_eq!(session.id,id);
            assert!(!session.can_read);
            assert!(frame.entries.is_empty());
            assert!(home.path().join("claude.seen").exists());
            assert!(!home.path().join("codex.seen").exists());
            assert!(!frame.unavailable.iter().any(|a|a=="codex"));
        }
        fs::write(home.path().join("release"), "").unwrap();
        frames.wait_for(|f| f.unavailable.iter().any(|a| a=="codex")).await.unwrap();
        assert!(home.path().join("codex.seen").exists());
        assert_eq!(frames.borrow().selected().unwrap().id,id);
        let prompt = json!({"type":"user","uuid":"p","sessionId":id,"message":{"role":"user","content":"Hello"}});
        fs::write(project.join(format!("{id}.jsonl")),format!("{prompt}\n")).unwrap();
        frames.wait_for(|f|!f.entries.is_empty()).await.unwrap();
        assert_eq!(frames.borrow().entries[0].text,"Hello");
        panel.requests.send(splitty_agent::Request::Limits(true)).await.unwrap();
        loop {
            let asked = fs::read_to_string(home.path().join("asked")).unwrap_or_default();
            if asked.ends_with('\n') { break asked; }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }).await.expect("helper must link and discover a transcript without reopening");
    // The desktop quits while the CLI hangs in its answer about usage limits.
    drop((panel, hub));
    tokio::time::timeout(Duration::from_secs(15), async {
        for pid in asked.split_whitespace() {
            while std::path::Path::new("/proc").join(pid).exists() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }
    })
    .await
    .expect("the asked CLI ends with the helper");
}
