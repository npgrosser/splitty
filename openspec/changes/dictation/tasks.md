# Tasks

## 1. Capture and settings

- [x] 1.1 Add the crate `splitty-voice` with its components to the workspace and to `architecture/*.c4`; `cargo test -p splitty-architecture` passes.
- [x] 1.2 Record from the default or a chosen microphone on Windows, macOS and Linux and convert to 24 kHz mono 16-bit PCM. Report a refused, missing or lost device as a value of its own. Unit tests with a generated source cover 44.1 and 48 kHz, stereo, and a device that ends in the middle.
- [x] 1.3 Read and write `voice.json`. Unit tests over a temporary directory cover defaults, a missing and an unreadable file, and that no key is in it.
- [ ] 1.4 State the use of the microphone in the bundle of `packaging/macos/native/build.sh`; `plutil -lint` and the bundle job of CI pass.
  - The text is there. Open: `plutil` and the job, which need macOS.

## 2. Session with the speech service

- [x] 2.1 Stream a recording to the service and report provisional and final text, a long one in pieces that end at pauses. In-process tests against a fake service on the loopback cover a slow connection (first word kept), provisional before final text, the commit at the end, pieces whose texts come out of order, and a verified certificate before the key is sent. One recording of 105 s goes through the real service whole.
- [x] 2.2 Keep a failed recording and send it again, by itself at the end of a recording whose connection broke before. In-process tests cover a break while speaking, no final text within ten seconds, a refused key and another one after it, and that discard drops the audio, also what waits to be sent. Unit tests cover a rate limit.
- [x] 2.3 Build the hints: order, at most 100, one line, 60 characters, no `<` or `>`, none with the setting off. Unit tests cover a title with a line break and markup.
- [x] 2.4 Remove the key from every text of the service before it is shown or logged. Unit tests cover an error that quotes it.

## 3. Key and page

- [x] 3.1 Store, replace, check and remove the key through the credential store, with the fallback in memory. View tests cover entering, refusing and removing, and that the stored key is never shown. A run in a desktop session without a credential store covers the fallback.
- [x] 3.2 Add the page Voice: what is sent and to whom, key, languages, microphone, hints. A view test covers that a change reaches a second window.
- [x] 3.3 Describe dictation in `docs/guide.md`, the connection in `docs/networking.md` and `SECURITY.md`; the links resolve.

## 4. Dictation in the window

- [x] 4.1 Deliver both releases in a row on X11. Extend the tests of `X11EventBatch`. Mark the backlog entry as fixed.
- [x] 4.2 Add the held and the tapped form of a command and `voice.dictate` with its default keys. Unit tests of the state machine cover hold, tap, both orders of release, lost focus, five minutes and Escape. A view test covers that repeats and releases reach neither a terminal nor a field. Update `docs/keyboard.md`.
- [x] 4.3 Insert into the focused text field at a place that is kept while the user edits around it: provisional words in a composer and beside every other field, the final text, undo, and Enter, typing, Backspace and a paste during a recording. Unit tests cover the place. View tests cover the composer, the scratchpad with a save that is due, the field of the palette, and a hidden field that is refused.
- [x] 4.4 Insert into a terminal: composition while speaking, one paste at the end, filtered text, and then what was entered meanwhile. View tests with the terminal harness cover both paste modes, control characters, that the program receives nothing before the end, the order of text and input, an Enter without its text, one behind a pasted file, Ctrl+C with two texts on their way, a paste that is not taken, and a terminal inside a chat.
- [x] 4.5 Keep the target when the keyboard moves on, end the recording when the target is gone, and offer the text then. Write the texts of two dictations in their order. View tests cover another screen, another conversation in the same chat, a closed pane, a lost host, and a second text that is there first.
- [x] 4.6 Add the microphone button to the composer, the mark of an open microphone and the notices of the failure table. View tests cover that one Enter ends the recording and sends the message with its final text, that it only ends the recording in a terminal and in other fields, that it counts once while it is down, that neither words that never became final nor a changed message are sent, a message with a picture, that a second window takes over, and that nothing is recorded without a key or behind another window.
- [ ] 4.7 Try real microphones on Windows, macOS and Linux (X11, Wayland, WSLg), with a Bluetooth headset once. Record times and wrong words beside this task.
  - Open: macOS, Wayland, WSLg and a Bluetooth headset, and numbers from real rooms. Windows records from a real microphone. X11 was tried with recordings that a PulseAudio source plays, also one that goes away in the middle.
- [x] 4.8 Update `docs/architecture.md` and `docs/native-ui-handoff.md`.

## 5. Completion

- [x] 5.1 Independent review of the integrated change by a non-builder from a different model family. Record the independent probe, result and lead decisions, then recheck confirmed blockers.
  - The reviewer is a GPT model and did not build the change, whose builder is a Claude model. It reviewed `main...` at `de7a90a2`, all 60 changed files, in a copy with synthetic sound, a service on the loopback and the GPUI harness.
  - It chose its probes itself. One dictated into conversation A, clicked Send, and went to B, which has a draft of its own, before the text was final. Expected: B's draft stays. Observed: it was sent. Eight probes of eleven findings failed like that, three were read from the code.
  - Lead decisions: all eleven blockers were confirmed and fixed now, a hint that named the account of a host alongside.
  - Focused rechecks at `473ba056`, `a59df415` and `9c5b400c` confirmed the corrections and found more cases of one kind: an Enter that waits behind the words in a terminal runs a line in which something is missing. After the second one the cause was corrected instead of the cases. The terminal keeps the gaps of its line, and an Enter that had to wait does not go behind one (D13).
  - The last recheck at `155e19e0` found all of them fixed and no blocker to a merge. It dictated, typed, pasted and pressed Enter in a terminal, a chat and a field, and all 56 tests of speech passed.
- [x] 5.2 Run the full checks of `AGENTS.md` once, including the GPUI view tests, and `openspec validate --specs`.
  - They ran after the rebase onto the current `main`: formatting, strict Clippy for all targets, all 882 GPUI tests with their feature, the workspace, and 25 valid specs.
  - The architecture check missed two relationships in the model, which are there now. One test of the core outside of this change ran into its time limit under load and passed three times alone ([backlog](../../../docs/issues/openspec-baseline-findings.md#flaky-tests)).
  - A view test that failed once under load showed that an Enter right after the end of a recording could count as another end and was lost. The window now remembers that the user has ended it, and does not wait for the recording to tell so. After that the tests of speech, terminals, files, windows and X11 key events passed again.
