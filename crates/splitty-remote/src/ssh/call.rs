//! One command with values of any content, for as long as it takes, such as a
//! job command that a caller sends to a host.
//!
//! [`quote`] is enough for a path or a version. A login shell of the csh family
//! cannot hold a line break in quotes, though, and expands `!` even there. The
//! task for an agent has many of both. Values therefore travel as `printf %b`
//! reads them, in characters that every shell leaves alone within single quotes,
//! and a constant script restores them.

use super::*;

/// Restores its arguments and runs them. The dot saves the line breaks at the
/// end of a value, which a command substitution would cut off.
const RESTORE: &str =
    r#"for a do shift; a=$(printf "%b." "$a"); set -- "$@" "${a%.}"; done; exec "$@""#;

/// The host's login shell gets the whole line as one argument, and Linux allows
/// 128 KiB for one.
const LONGEST: usize = 120 * 1024;

/// What a command has left behind. 255 is the status of `ssh` itself, which
/// says that the command was not reached or that the connection is gone.
#[derive(Debug)]
pub struct Answer {
    pub status: ExitStatus,
    pub stdout: Vec<u8>,
    /// The end of its error output.
    pub stderr: String,
}

/// `value` in the form of `printf %b`.
fn encode(value: &str) -> String {
    let mut text = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'\'' | b'\\' | b'!' => text.push_str(&format!("\\0{byte:03o}")),
            b' '..=b'~' => text.push(char::from(byte)),
            _ => text.push_str(&format!("\\0{byte:03o}")),
        }
    }
    text
}

fn line(words: &[String]) -> io::Result<CommandLine> {
    let restore = CommandLine::new("sh")
        .word("-c")
        .value(RESTORE)
        .word("splitty-call");
    let line = words
        .iter()
        .fold(restore, |line, word| line.value(&encode(word)));
    if line.as_str().len() > LONGEST {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the command is too long for a host: with its quotes it may have 120 KiB",
        ));
    }
    Ok(line)
}

impl Ssh {
    /// Run a program of the host with these arguments, feed it `input` and
    /// collect its output, up to `limit` bytes. There is no deadline. Dropping
    /// the future ends `ssh`.
    pub async fn call(
        &self,
        words: &[String],
        input: Option<Vec<u8>>,
        limit: usize,
    ) -> io::Result<Answer> {
        let mut command = self.run_line(&line(words)?);
        command
            .stdin(match input {
                Some(_) => Stdio::piped(),
                None => Stdio::null(),
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let storage = diagnostic_budget(&self.budget())?;
        let mut child = Worker::spawn(&mut command, &Admission::global())?;
        let missing = || io::Error::other("missing SSH pipe");
        let stdin = child.stdin();
        let stdout = child.stdout().ok_or_else(missing)?;
        let stderr = child.stderr().ok_or_else(missing)?;
        let stderr = tokio::spawn(keep_end(stderr, storage));
        let feed = async {
            if let Some((mut stdin, input)) = stdin.zip(input) {
                // Of a command that stops reading, the status says more.
                let _ = stdin.write_all(&input).await;
            }
            Ok(())
        };
        let read = async {
            let mut output = Vec::new();
            let more = u64::try_from(limit).map_err(io::Error::other)?;
            let mut stdout = stdout.take(more.saturating_add(1));
            stdout.read_to_end(&mut output).await?;
            match output.len() > limit {
                true => Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "the answer of the host is too long",
                )),
                false => Ok(output),
            }
        };
        let ((), stdout, status) = tokio::try_join!(feed, read, child.wait())?;
        Ok(Answer {
            status,
            stdout,
            stderr: kept_end(Some(stderr)).await.to_string(),
        })
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::fs;
    use std::time::Instant;

    fn words(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| (*word).to_owned()).collect()
    }

    /// cli, Jobs On A Host and access-control, Jobs On A Host Through The CLI
    /// (Hostile arguments): whatever login shell parses the line.
    #[test]
    fn every_login_shell_hands_over_any_value() {
        let home = tempfile::tempdir().unwrap();
        let mut values = words(&[
            "",
            " ",
            "-n",
            "--",
            "--host=x",
            "it's \"here\"",
            "\\",
            "\\n",
            "\\0101",
            "a\\",
            "$(touch ran)",
            "`touch ran`",
            "$HOME ${HOME}",
            "; touch ran; #",
            "!! !x a!b",
            "^a^b",
            "%s %d %%",
            "* ? [a] {a,b} ~ ~/x",
            "one\ntwo\n\nthree",
            "\n",
            "ends with breaks\n\n",
            "\ttab\r\n",
            "ümläut 🙂 \u{202e}",
        ]);
        values.extend((1u8..128).map(|byte| format!("<{}1>", char::from(byte))));
        let mut call = words(&["printf", "%s\\0"]);
        call.extend(values.iter().cloned());
        let line = line(&call).unwrap();
        let mut tried = Vec::new();
        for shell in [
            "sh", "dash", "bash", "zsh", "fish", "csh", "tcsh", "ksh", "mksh", "busybox",
        ] {
            let mut command = std::process::Command::new(shell);
            if shell == "busybox" {
                command.arg("sh");
            }
            let output = command
                .args(["-c", line.as_str()])
                .current_dir(home.path())
                .env("HOME", home.path())
                .output();
            let Ok(output) = output else {
                continue;
            };
            let given = String::from_utf8(output.stdout).unwrap();
            let given = given.split_terminator('\0').collect::<Vec<_>>();
            assert_eq!(given, values, "{shell}");
            assert!(!home.path().join("ran").exists(), "{shell}");
            tried.push(shell);
        }
        assert!(tried.contains(&"sh"));
    }

    #[test]
    fn a_line_that_linux_would_refuse_is_refused_here() {
        assert!(line(&["x".repeat(119 * 1024)]).is_ok());
        for long in ["x".repeat(121 * 1024), "\n".repeat(25 * 1024)] {
            let error = line(&[long]).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        }
    }

    /// `ssh` that runs the line here, in a folder that is the host. Another
    /// process writes it: what other tests start at the same moment would hold a
    /// file of this process open, and nobody can run it then.
    fn ssh(home: &Path, script: &str) -> Ssh {
        let program = home.join("ssh");
        let text = format!(
            "#!/bin/sh\ncd '{}' || exit 9\nwhile [ \"$1\" != -- ]; do shift; done\nshift\n{script}\n",
            home.display()
        );
        let written = std::process::Command::new("sh")
            .args(["-c", r#"printf %s "$2" > "$1" && chmod 755 "$1""#, "sh"])
            .arg(&program)
            .arg(text)
            .status();
        assert!(written.unwrap().success());
        Ssh::stdio_only(SshTarget::parse("vm1").unwrap()).with_program(program)
    }

    #[tokio::test]
    async fn an_answer_has_output_status_and_the_end_of_the_errors() {
        let home = tempfile::tempdir().unwrap();
        let ssh = ssh(home.path(), "exec sh -c \"$1\"");
        let script = "cat; seq 9000 >&2; echo last >&2; exit 7";
        let call = words(&["sh", "-c", script]);
        let input = "ö\0\n".as_bytes().to_vec();
        let answer = ssh.call(&call, Some(input.clone()), 1024).await.unwrap();
        assert_eq!((answer.status.code(), answer.stdout), (Some(7), input));
        assert!(answer.stderr.ends_with("9000\nlast") && answer.stderr.len() <= STDERR_KEPT);
        // Without input there is none to wait for.
        let answer = ssh.call(&words(&["cat"]), None, 0).await.unwrap();
        assert!(answer.status.success() && answer.stdout.is_empty());
        // A command that does not read still answers.
        let large = Some(vec![b'x'; 1 << 20]);
        let answer = ssh.call(&words(&["echo", "ok"]), large, 3).await.unwrap();
        assert_eq!(answer.stdout, b"ok\n");
        let error = ssh.call(&words(&["echo", "long"]), None, 3).await;
        assert_eq!(error.unwrap_err().kind(), io::ErrorKind::InvalidData);
    }

    /// cli, Jobs On A Host (Wait interrupted by the caller).
    #[tokio::test]
    async fn a_call_that_is_given_up_ends_its_ssh() {
        let home = tempfile::tempdir().unwrap();
        let ssh = ssh(home.path(), "echo $$ > pid; exec sleep 100");
        let call = words(&["true"]);
        let started = Instant::now();
        let given_up = tokio::time::timeout(Duration::from_secs(20), async {
            tokio::select! {
                answer = ssh.call(&call, None, 1) => panic!("{answer:?}"),
                pid = async {
                    loop {
                        let pid = fs::read_to_string(home.path().join("pid"));
                        if let Some(pid) = pid.ok().filter(|pid| pid.ends_with('\n')) {
                            break pid;
                        }
                        tokio::time::sleep(Duration::from_millis(10)).await;
                    }
                } => pid,
            }
        });
        let pid = given_up.await.expect("ssh").trim().parse::<i32>().unwrap();
        let pid = nix::unistd::Pid::from_raw(pid);
        while nix::sys::signal::kill(pid, None).is_ok() {
            assert!(started.elapsed() < Duration::from_secs(30), "ssh stays");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }
}
