# Tasks

## 1. Ear, scribe and mind

- [x] 1.1 Cut what is said into pieces on the computer. Unit tests cover a conversation in pieces, whoever speaks at once, silence and a piece without an end.
- [x] 1.2 Write the pieces down over one connection. In-process tests against a fake service cover their order, a piece that is too short, a broken connection and a service that says nothing.
- [x] 1.3 Hold a conversation with the model that can be told something at any time. In-process tests cover results in steps, words while a call takes long, words that make a call outdated, a stop, a broken connection, a verdict beside a response, and a long conversation.

## 2. What the assistant knows and may do

- [x] 2.1 Describe the workspace and the hosts with short references, and turn calls into checked actions. Unit tests cover titles that try to leave their line, targets that are gone, hosts that are away and screens that ran there.
- [x] 2.2 Decide what begins, what is judged, what waits for the user, what has to be in view, and what counts as a yes, a no or a stop. Unit tests list commands of each kind, harm behind another command, and harmless names in front of something else.
- [x] 2.3 Keep the goals until they have an end. Unit tests cover a new wording of the same goal, reminders and a stop.

## 3. The window

- [x] 3.1 The mode with its ways in and its end, listening and typing side by side. View tests cover a tap, a held key, a conversation while the user types elsewhere, the window in the background, and Tab that stays down.
- [x] 3.2 Carry out actions one after the other, held back while the user speaks. View tests cover a message in two halves, a new screen whose purpose is still being said, screens in a row, a close that asks, and a stop.
- [x] 3.3 Tell the model what became of a command. Unit tests cover prompts of several kinds, a program that goes on, an agent, a failure, the status that a shell reports and a far host. View tests cover a command that is put right, one that fails only later, and what does not happen after a step that came to nothing.
- [x] 3.4 Questions with target and wording. View tests cover a changed message, one that does not get through, answers by voice, a yes from before the question, words that can be for the model, and what waits behind a question.
- [x] 3.5 Go to the place before typing or closing, and find the way back. View tests cover a message, a close, a user who types elsewhere or in the panel, a line that they have begun, and dictated words on their way.
- [x] 3.6 Connect a host first. View tests cover a new screen, a screen that ran there, and a host that cannot be reached.
- [x] 3.7 The panel with its goals, movable, and its sign in the drawer; the marks where it works; the settings. View tests cover moving it, a tap on it, the settings of the microphone, one that the user has closed, and one that rests while they dictate.
- [x] 3.8 Do what the user can do by hand: templates, moving, showing files and pages, notes, the clipboard, settings and the window. Unit tests cover checked calls and who decides on them; view tests cover a template that is saved and opened, a file, the list of screens, and a setting by its name.
- [x] 3.9 Leave time between steps. An in-process test covers results that do not wake the model; view tests cover one screen after the other, a reminder, and a goal that is over before its steps.
- [x] 3.10 Leave it off until the user turns it on, with what it can do and its risk beside the button. A view test covers its key, sign and command before and after, and turning it off while it is open.
- [x] 3.11 Take screenshots of the window and of a pane as commands, let the assistant look at one and send one along. Unit tests cover the part of a frame, its background and a picture that is told once; view tests cover copying, a pane that is not drawn, and a message with a picture. Tried on Windows and X11.

- [x] 3.12 Keep the assistant out of the way: as an island that is small and can be moved, or in the drawer. Keep answers apart from goals. View tests cover both places, moving the island, typing below it, a question meanwhile, and answers after the next question; a unit test covers answers that outlast their goal.
- [x] 3.17 Let the pill stay where it is and open only what was said or is asked beside it, the field and the controls only for who writes. Let answers and problems go by themselves, and smoothly. View tests cover an answer without controls, a pill that does not move, a click after everything was read, a problem, an answer with a question mark, a question that was put away, and what is half gone.
- [x] 3.18 List beside the pill what it works on, and let the user turn that off. A view test covers the list, its end, typing on, putting it away, the next goal and the setting.
- [x] 3.20 Let a click on the microphone in the pill and a tap of the key pause only the listening. View tests cover the pill at both edges, work that goes on, the key tapped and held during a pause, a dictation meanwhile, the setting, and those who only type.
- [x] 3.21 Tell it the inbox of agents from the same list as the Agents menu, and let it go to the next one. A unit test covers the line of the list and its order; view tests cover that it agrees with the count of the menu, and one agent that finished out of sight beside one that was seen.
- [x] 3.22 Let answers and problems fade once they were read, and come back below the pointer. View tests cover the time before, the fading, the pointer on it and after it, a problem, the drawer and less motion.
- [x] 3.19 Let the user choose between fast and standard. A unit test covers the tier of tasks and checks, a view test the setting. Measure both with the service.
- [x] 3.13 Let the user choose how much it asks. Unit tests cover each form in which an agent is told something; view tests cover a message that waits beside a command that does not, a change in the same breath, and a model that wants to ask less.
- [x] 3.14 Let it look something up on the web. Unit tests cover the request, the answer without the marks of the service, more searches than there is room for, the setting and the gate; a view test covers another goal meanwhile, a step that was wanted too early, and a link below the answer. Try it with the service.
- [x] 3.15 Add up what the service costs, where the user wants that. Unit tests cover the events of the service, days, purposes, prices and an unreadable file; a view test covers a dictation with the setting on and off.
- [x] 3.16 Let the user write down how their own tools are used. Unit tests cover reading folders that are skills and those that are none, the example, writing and names that lead elsewhere, and who decides; an in-process test covers both operations; view tests cover a skill that is read when it is needed, one that is written after a change, and the settings.
- [x] 3.23 Let it work with files in an explorer, and compare with a branch that the user names. Unit tests cover the calls, why they are refused, what is judged, paths, and the names of branches and worktrees; view tests cover what is chosen in an explorer, a move that is taken back, downloads, comparisons, a question about files and an upload that the user chooses. The service names the home of its user when a connection begins, and with the skills each link on the way to them; an in-process and a unit test cover that.
- [ ] 3.24 Try the sentences about files and branches in `docs/assistant-sentences.md` with the service.

## 4. Documents

- [x] 4.1 Describe the assistant in `docs/assistant.md` and `docs/guide.md`, the connections in `docs/networking.md`, and the microphone and the gate in `SECURITY.md`.
- [x] 4.2 Update `docs/architecture.md`, `docs/native-ui-handoff.md` and `architecture/*.c4`; `cargo test -p splitty-architecture` passes.
- [x] 4.3 Add a list of sentences with expected ends that is run by hand against the service before the instructions, the actions or the model change.

## 5. Completion

- [x] 5.1 Independent review of the integrated change by a non-builder from a different model family. Record the independent probe, result and lead decisions, then recheck confirmed blockers.
  - The builder is a Claude model. A GPT model and a Gemini model, neither of which had built any of it, reviewed `main...` at `f4ef457e` independently of each other. The first built it and probed in the GPUI harness with a service on the loopback, the second could only read.
  - The first chose this probe: ask for a message with a picture, and close the panel while the picture is under way. Expected: nothing is stored or typed. Observed: the agent got the message.
  - Lead decisions: 20 of 24 findings were confirmed and fixed. The gravest were keys that went past the rules for commands, a late verdict that counted for the next question, an Enter held down that agreed to a question, a picture taken without the permission to read, and steps that could not be taken back while they were judged.
  - Nine focused rechecks followed, since corrections brought up new cases of a few causes. There the rule was replaced instead of the case: a yes to a key holds for what was in view, a goal and a question end under their own title only, the steps of a goal and of a terminal build on each other, the status of a command comes from its shell, and all words are for the model as long as a question of it is in view.
  - The last recheck, at `25b216a1`, left two blockers: another answer of the model hid its question, so that words for that agreed to a push, and a prompt that was only guessed ended a `wait`. Both are fixed. Since then the 20 probes that the reviewer had written in the last three rounds pass, as do all tests of speech. The lead ran them, and there was no further round.
  - The lead then tried the built window with the real service and found two more, both fixed with tests: the panel closed by itself between two typed requests, so that the second one ran in the terminal, and the model took a program for running that had ended before the next request.
  - Unusual forms of harmful commands that no fixed rule knows go to the judging model (H6).
- [x] 5.3 Independent review of 3.12 to 3.16 by a non-builder from a different model family, and the full checks after it.
  A GPT model read each part and then its corrections. Kept as it is: a second yes holds once the question has said that something is covered, what the user has pasted themselves need not be read again, and a save of a skill that is not answered holds the worker's place until its time is over. In the full checks three tests of `splitty-client-core` ran out of time under load, and passed three times alone.
- [x] 5.4 Independent review of 3.20 by a non-builder from a different model family.
  - The builder is a Claude model. A GPT model read the uncommitted change on `d22392b2` and could build nothing, so its probe was a trace through the code: open the field with the pointer while the key is held to talk, and let the key go. Expected: the pause is back. Found: nobody noticed the release, and the microphone stayed open.
  - Lead decisions: all seven findings were confirmed and fixed. Besides that one: the key opened the microphone for those who only type after ten minutes of silence, a tap opened what the model had closed while the key was down, the ways beside the pill hid text that a yes to a key counts for, the field stayed beside a question, the assistant left during a pause of those who only type, and a key took the ways away below the pointer. View tests cover them.
  - The focused recheck of all seven by the same reviewer found them fixed and no new blocker.
- [x] 5.5 Run `scripts/check.py` for 3.20. It passed.
- [x] 5.6 Independent review of 3.21 by a non-builder from a different model family.
  - The builder is a Claude model. A GPT model reviewed the uncommitted change on `54cc450c`. Its probe: a hidden agent finishes twice between two turns. Expected: the line of the inbox goes out again. Observed: it did not, since an answer about agents alone told the model nothing.
  - Lead decision: confirmed and fixed, each such answer is noticed now. The view test covers it and fails without the fix. The focused recheck by the same reviewer found it fixed.
- [x] 5.7 Run `scripts/check.py` for 3.21. It passed.
- [x] 5.8 Try the two sentences about the inbox in `docs/assistant-sentences.md` with the service.
  - Tried without a window: the real instructions, calls and list with the service, on an invented workspace whose panes only a script moved. Seven cases, five times each: what is in the inbox, in German and English, the next one and the one after it, in both languages, an empty inbox, a focused entry, and an agent that finished again. All 35 came out as expected.
- [x] 5.9 Independent review of 3.22 by a non-builder from a different model family.
  - The builder is a Claude model. A GPT model reviewed the uncommitted change on `54cc450c` and probed it with a view test: let an answer fade to its end, and let the next one come 16 ms later. Expected: the first one stays gone. Found: it was back at 89 % while its row closed.
  - Lead decisions: all three findings were confirmed and fixed. Besides that one: the links of a row on its way out still took clicks, and each time the pointer left a problem one more timer was started. `an_answer_that_has_faded_does_not_flash` covers the first and fails without its fix.
  - The focused recheck of all three by the same model found them fixed and no new defect.
- [x] 5.10 Run `scripts/check.py` for 3.22. It passed.
- [x] 5.11 Independent review of 3.23 by a non-builder from a different model family, and the full checks after it.
  - The builder is a Claude model. A GPT model reviewed the change at `32d12562` on Linux, with view tests of its own against a stand-in for the speech service and a simulated host. Its probe: hold back the judgement about a new name for `a.md`, go to another folder that has an `a.md` too, and let the judgement come. Expected: the first file has the new name, or none. Observed: the other one had it.
  - Lead decisions: confirmed. A call becomes whole paths at once, from what the model had been told of by then, and the judgement, the question and the step are about those. Likewise confirmed and fixed: a yes to *Undo* could take back another move, names that differ in spaces looked the same to the judge, a chosen file called `~` stood for the home folder, moves of the skills were only judged, a name of a file could speak as the application, and `export` opened one of two branches that end so.
  - The rechecks found what was left of that in rarer cases, most of it about two things: which home is `~`, and by which paths the skills can be reached. To guess them from paths, or to hear of the home with the first list of a folder, never closed all of it. So the design was changed: the service names its home when a connection begins, and with the skills each link on the way to them. Without a named home only the user changes files there, and a step holds only for the connection that it was wanted on.
  - Lead decisions against a change: a link from elsewhere that leads to the skills is judged like any other step, since a command in a terminal could go through it too, and a service with `/` as its home is told whole paths.
  - The last recheck by the same reviewer at `a90535c6` found all of it fixed and no blocker. Move, rename, download and *Undo* passed on this computer and on the simulated host.
  - `scripts/check.py` passed, with all 3726 tests of the workspace.
- [x] 5.2 Run the full checks of `AGENTS.md` once, including the GPUI view tests, and `openspec validate --specs`.
  - The last run passed. In the one before, `tunnel::reverse::tests::failed_setup_preserves_ssh_diagnostics_after_cleanup` in `splitty-remote` failed, which this change does not touch. It fails now and then.
