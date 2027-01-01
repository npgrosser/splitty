# Tasks

## 1. Folder of the shell

- [x] 1.1 Find the innermost shell from the program in the foreground upwards. Unit test over real processes: a shell in a shell, a program in another folder, a terminal without a shell, a program that is gone.
- [x] 1.2 Record the folder with the session, at first the one it was started in, and refresh it with the other observed values. Extend the unit test of the metadata op and the one of a job's record.
- [x] 1.3 Start splits, new tabs, agent tabs and what is opened from a page there. Unit test of the reducer for all four.

## 2. Real terminals

- [x] 2.1 In-process test with an interactive shell: a program that goes to another folder, its end, a `cd`, a shell in the shell, and a program in that.
- [x] 2.2 Extend the in-process test of a split beside a job: one whose shell moves and one without a shell, each also after the folder is deleted.

## 3. Documentation and verification

- [x] 3.1 `docs/architecture.md`, `docs/protocol.ts`, the description of a split for the voice assistant.
- [x] 3.2 Independent review of the integrated change by a non-builder from a different model family. Record the independent probe, result and lead decisions, then recheck confirmed blockers.
  - The reviewer is a GPT model and did not build the change, whose builder is a Claude model. It reviewed the whole branch against `main` at `4cffb493`, on Linux with real terminals, macOS by reading.
  - Its own probes. A job started in `app` whose shell goes to `app/tree` and then becomes `cat`. Expected: a split starts in `app`. Observed: in `app/tree` if the shell had been seen there. A job's record without the new field. Expected: the launch folder. Observed: that of the program. A shell in a shell whose folder has a name that is not UTF-8. Expected: its last known folder. Observed: that of the outer shell.
  - Lead decisions. Fixed now: all three, in `fab6b46b`. The recheck closed the last two and found the first still open for a program in a folder that cannot be read. Its cause was that a missing shell and an unreadable folder were reported alike. `e9eb3cd2` separates them, and the second recheck closed all three and found no new blocker.
- [x] 3.3 Full check before the merge as listed in AGENTS.md under Checks.
  - At `e9eb3cd2`: format, 25 valid specs, the architecture check, Clippy for the workspace and all 3428 tests of the workspace, with the view tests.
