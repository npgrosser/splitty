# Tasks

## 1. Reaching the host

- [x] 1.1 `splitty-remote`: run one command on a host with values that survive every login shell, its output collected up to a limit without a deadline, its error output kept at the end, and optionally some input. Unit tests for the encoding with quotes, backslashes, line breaks and leading dashes through the real shells present, and for the limit; a test with a scripted `ssh` for status, output and the end of the child.
- [x] 1.2 `--host` for `run`, `jobs`, `inspect`, `wait`, `logs`, `input`, `stop` and `forget`: the host's server, the daemon for `run`, folder and home, the command from the parsed options. Unit test that parses the built command again for every option.

## 2. Behavior

- [x] 2.1 Errors with host, code and hint: no login, no Splitty, unknown command, no daemon, a lost connection with the request ID. `scope_denied` under a grant and the refusal of `@this-computer` and option-like targets before `ssh` starts.
- [x] 2.2 `wait` over a broken connection, its timeout, and its end on an interrupt or without a reader.
- [x] 2.3 In-process tests with a scripted `ssh` in place of a host for every scenario of the command line, including the home directory, `~/`, piped input and the daemon that `run` starts while the others do not.
- [x] 2.4 Extend the remote smoke test with a job on a host: start, wait, logs and a repeated launch. Only two real processes show that output, status and the daemon outlast the connection.

## 3. Documentation and verification

- [x] 3.1 The guides, `docs/cli.md`, `docs/cli-jobs.md`, `docs/remote.md`, `docs/architecture.md`, `architecture/server.c4`, `openspec/open-decisions.md`, `roadmap/README.md`. Extend the tests of the guide's content.
- [x] 3.2 Independent review of the integrated change by a non-builder from a different model family. Record the independent probe, result and lead decisions, then recheck confirmed blockers.
  - The reviewer is a GPT model and did not build the change, whose builder is a Claude model. It reviewed all three changes of this branch together (`main...`): the built binary in disposable homes, real terminals, and OpenSSH in a namespace of its own. Each round of corrections had a recheck. The last one, of `fix(jobs): take no answer of a host about another job`, approved the whole branch.
  - Its own probes. The SSH configuration sends `SPLITTY_*` and the token of the terminal. Expected: nothing of the caller's terminal reaches the host. Observed: socket, pane and token arrived, and the host's command looked for the caller's socket. The answer to a launch is cut off after 11 bytes. Expected: the request ID and an unknown outcome. Observed: no word about the outcome, and `null` as an answer ended with status 0. A log holds escape sequences. Expected: their text. Observed: the sequences.
  - Lead decisions. Fixed now: all three, and the error of an older host, which comes as JSON on its standard output. The test had assumed otherwise.
  - The first recheck closed the older host and found one more case of each of the three: another agent's variable, control characters in `requestId`, and the receipt of another command as the answer to a launch. The cause was the same, lists of single cases. A rule names the variables now, one function prints everything, and an answer has to be about its request.
  - The second recheck closed the variables and the output. A failure with status 0 still ended the command with a success, because the form of an answer decided and its status was passed on. Both have to say the same now. A table runs 15 forms with 6 statuses through all 8 commands. It found one more case in the old code, a wait that took a job without an outcome.
  - The third recheck confirmed that and found that `forget` took the receipt of another job. The rule had been written down per command, and one was left out. It holds for all of them in one place now: a job that an answer names has to be the requested one.
  - The fourth recheck closed it. Over real SSH it asked a host to forget one job and answered with the receipt of another. Expected and observed: `invalid_answer`, an unknown outcome, and a job that is still there.
- [ ] 3.3 Full check before the merge as listed in AGENTS.md under Checks.
