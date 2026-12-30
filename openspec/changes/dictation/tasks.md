# Tasks

## 1. Capture and settings

- [ ] 1.1 Add the crate `splitty-voice` with its components to the workspace and to `architecture/*.c4`; `cargo test -p splitty-architecture` passes.
- [ ] 1.2 Record from the default or a chosen microphone on Windows, macOS and Linux and convert to 24 kHz mono 16-bit PCM. Report a refused, missing or lost device as a value of its own. Unit tests with a generated source cover 44.1 and 48 kHz, stereo, and a device that ends in the middle.
- [ ] 1.3 Read and write `voice.json`. Unit tests over a temporary directory cover defaults, a missing and an unreadable file, and that no key is in it.
- [ ] 1.4 State the use of the microphone in the bundle of `packaging/macos/native/build.sh`; `plutil -lint` and the bundle job of CI pass.

## 2. Session with the speech service

- [ ] 2.1 Stream a recording to the service and report provisional and final text, a long one in pieces that end at pauses. In-process tests against a fake service on the loopback cover a slow connection (first word kept), provisional before final text, the commit at the end, pieces whose texts come out of order, and a verified certificate before the key is sent. One recording of 105 s goes through the real service whole.
- [ ] 2.2 Keep a failed recording and send it again, by itself at the end of a recording whose connection broke before. In-process tests cover a break while speaking, no final text within ten seconds, a refused key and another one after it, and that discard drops the audio. Unit tests cover a rate limit.
- [ ] 2.3 Build the hints: order, at most 100, one line, 60 characters, no `<` or `>`, none with the setting off. Unit tests cover a title with a line break and markup.
- [ ] 2.4 Remove the key from every text of the service before it is shown or logged. Unit tests cover an error that quotes it.

## 3. Key and page

- [ ] 3.1 Store, replace, check and remove the key through the credential store, with the fallback in memory. View tests cover entering, refusing and removing, and that the stored key is never shown. A run in a desktop session without a credential store covers the fallback.
- [ ] 3.2 Add the page Voice: what is sent and to whom, key, languages, microphone, hints. A view test covers that a change reaches a second window.
- [ ] 3.3 Describe dictation in `docs/guide.md`, the connection in `docs/networking.md` and `SECURITY.md`; the links resolve.

## 4. Dictation in the window

- [ ] 4.1 Deliver both releases in a row on X11. Extend the tests of `X11EventBatch`. Mark the backlog entry as fixed.
- [ ] 4.2 Add the held and the tapped form of a command and `voice.dictate` with its default keys. Unit tests of the state machine cover hold, tap, both orders of release, lost focus, five minutes and Escape. A view test covers that repeats and releases reach neither a terminal nor a field. Update `docs/keyboard.md`.
- [ ] 4.3 Insert into the focused text field: provisional, final, undo, and Enter, typing, Backspace and a paste during a recording, before the field acts on them itself. View tests cover the composer, the scratchpad, the field of the palette, and a hidden field that is refused.
- [ ] 4.4 Insert into a terminal: composition while speaking, one paste at the end, filtered text. View tests with the terminal harness cover both paste modes, control characters, and that the program receives nothing before the end.
- [ ] 4.5 Keep the target when the keyboard moves on, end the recording when the target is gone, and offer the text then. Write the texts of two dictations in their order. View tests cover another screen, a closed pane, a lost host, and a second text that is there first.
- [ ] 4.6 Add the microphone button to the composer, the mark of an open microphone and the notices of the failure table. View tests cover that Enter sends nothing during a recording, that a second window takes over, and that nothing is recorded without a key.
- [ ] 4.7 Try real microphones on Windows, macOS and Linux (X11, Wayland, WSLg), with a Bluetooth headset once. Record times and wrong words beside this task.
- [ ] 4.8 Update `docs/architecture.md` and `docs/native-ui-handoff.md`.

## 5. Completion

- [ ] 5.1 Independent review of the integrated change by a non-builder from a different model family. Record the independent probe, result and lead decisions, then recheck confirmed blockers.
- [ ] 5.2 Run the full checks of `AGENTS.md` once, including the GPUI view tests, and `openspec validate --specs`.
