## 1. Queries

- [x] 1.1 `Backend::skills` for Claude Code (a process for one question, in the folder of the conversation) and for OpenCode (its running service)
- [x] 1.2 `host/commands.rs`: whom to ask, one answer per folder, the files where there is none
- [x] 1.3 In-process tests in `host/commands.rs`: the question to a stand-in for Claude Code and its answer, an older one without a list, an unknown folder; one query per folder, a new one after a changed file, a changed plugin or ten minutes, none after a failure or in a changed folder; a chat closed during the query; replacing (Codex), completing (OpenCode) and keeping (Antigravity) what the files say; a stand-in for the service of OpenCode

## 2. Desktop

- [x] 2.1 Complete the lists of built-in commands of the four agents
- [x] 2.2 Recognize a reported command whose name looks like a path
- [x] 2.3 Unit tests in `chat/completion.rs`: built-in commands that the agent does not report, and reported names beside ordinary paths

## 3. Completion

- [x] 3.1 `docs/architecture.md`, `vendor/agentctl/README.md` and `openspec/open-decisions.md`
- [x] 3.2 Tried with the installed agents (2027-01-01, Linux): Claude Code 2.1.358 reports 103 commands instead of the 14 from files in one second, and from memory afterwards, with plugins, linked folders and bundled skills, and leaves no session or process behind. OpenCode 2.0.29 completes its list after the first question. Codex 0.180 reports its skills as before. Antigravity stays with the files. macOS was not tried.
- [x] 3.3 Independent review of the integrated change by a non-builder from a different model family.
  - Scope and reviewer: the whole change, then a focused recheck of the corrections, both by a GPT model that built none of it (the builder is a Claude model).
  - Probes of the reviewer: a folder replaced while its query waits, a query cancelled while Claude Code starts, an empty answer, a CLI that ignores signals; in the recheck a folder replaced right after the last look at it.
  - Fixed and confirmed by the recheck: a closed chat killed the query and left the record of its session; an empty answer removed what the files offer; three built-in commands were missing.
  - Fixed in part: a query that had waited could start in a replaced folder. The host now looks again right before the start. The reviewer still counts the instant between this look and the start of the process as a blocker. Lead decision: backlog. Replacing the folder in that instant takes write access to its parent folder as the user, who could then change what the running Claude Code reads by the same path.
  - A third round covered the look at plugins and settings alone. Its probe replaced a file by one of the same size and time, which went unnoticed, and it found that the files were read on the thread of all chats. Both are fixed: the content is compared, on a thread for blocking work, with a test for the same size. The reviewer confirmed the second. Lead decision on the rest of the first, a change beyond the first MiB of such a file: no change, such files have a few kilobytes and the answer is renewed after ten minutes anyway.
  - Decided without a change of the code, accepted by the reviewer: hooks that an administrator enforces run, and a CLI has two seconds to end after the 15 for its answer. The spec says both.
- [x] 3.4 `scripts/check.py` passed in full
