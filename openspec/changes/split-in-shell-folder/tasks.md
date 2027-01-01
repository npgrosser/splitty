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
- [ ] 3.2 Independent review of the integrated change by a non-builder from a different model family. Record the independent probe, result and lead decisions, then recheck confirmed blockers.
- [ ] 3.3 Full check before the merge as listed in AGENTS.md under Checks.
