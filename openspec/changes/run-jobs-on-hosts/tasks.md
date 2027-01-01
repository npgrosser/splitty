# Tasks

## 1. Reaching the host

- [ ] 1.1 `splitty-remote`: run one command on a host with values that survive every login shell, its output collected up to a limit without a deadline, its error output kept at the end, its standard input optionally that of the caller. Unit tests for the encoding with quotes, backslashes, line breaks and leading dashes through the real shells present, and for the limit; a test with a scripted `ssh` for status, output and the end of the child.
- [ ] 1.2 `--host` for `run`, `jobs`, `inspect`, `wait`, `logs`, `input`, `stop` and `forget`: the host's server, the daemon for `run`, folder and home, the command from the parsed options. Unit test that parses the built command again for every option.

## 2. Behavior

- [ ] 2.1 Errors with host, code and hint: no login, no Splitty, unknown command, no daemon, a lost connection with the request ID. `scope_denied` under a grant and the refusal of `@this-computer` and option-like targets before `ssh` starts.
- [ ] 2.2 `wait` over a broken connection, its timeout, and its end on an interrupt or without a reader.
- [ ] 2.3 In-process tests with a scripted `ssh` in place of a host for every scenario of the command line, including the home directory, `~/`, piped input and the daemon that `run` starts while the others do not.
- [ ] 2.4 Extend the remote smoke test with a job on a host: start, wait, logs and a repeated launch. Only two real processes show that output, status and the daemon outlast the connection.

## 3. Documentation and verification

- [ ] 3.1 The guides, `docs/cli.md`, `docs/cli-jobs.md`, `docs/remote.md`, `docs/architecture.md`, `architecture/server.c4`, `openspec/open-decisions.md`, `roadmap/README.md`. Extend the tests of the guide's content.
- [ ] 3.2 Independent review of the integrated change by a non-builder from a different model family. Record the independent probe, result and lead decisions, then recheck confirmed blockers.
- [ ] 3.3 Full check before the merge as listed in AGENTS.md under Checks.
