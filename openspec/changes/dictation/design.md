# Design

## Context

- A text field of the toolkit and a terminal both take text from input methods: provisional text that is shown and replaced, then a final commit. In a field, provisional text emits no change event and one undo removes it. A terminal shows it at the cursor and sends nothing to the program.
- The toolkit records which text field has the focus. GPUI does not expose the platform's active input handler.
- The app stores no secret today. GPUI offers the credential stores of Windows, macOS and Linux desktops, and Splitty does not use them yet.
- The app handles no key release. On X11 the event batch keeps one pending release, and a second one in a row replaces it (backlog, "X11 can drop a key release"). Releasing a combination produces exactly that.
- On Windows the app runs natively and the terminal service in WSL. Hosts are reached over SSH. Only the app is sure to run where the microphone is.

Measured on 2026-12-30 against the live service, with 3 recordings of synthetic German speech with English terms, 8 to 12 s long. Each was sent with and without hints, at the speed of speech:

| | |
| --- | --- |
| Connection, configured and ready | 1.0 s (median of 104 assistant sessions of the same service) |
| First words after the start of speech | 0.8 to 1.0 s |
| Final text after the end of speech | 0.5 to 0.9 s |
| Wrong words with names as hints | 1 of 82 |
| Wrong words without | 4 of 82, all in names and technical terms |

Synthetic speech is clean. Real voices, microphones and rooms are still to be tried (task 4.7).

## Goals / Non-Goals

**Goals:**

- One path for every place that takes text, so that a new text field needs nothing of its own.
- No lost words: at the start, on a slow connection or when the service fails.
- A boundary behind which recognition on the computer itself can replace the service.

**Non-Goals:**

- Understanding what was said, formatting by command ("new paragraph"), or rewriting it.
- Recording while the window is in the background.

## Decisions

**D1. A crate `splitty-voice` without UI.** It holds the capture, the conversion to 24 kHz mono 16-bit PCM, the session with the service, the state of a recording and `voice.json`. `splitty-gpui` holds targets, marks, the page and the credential store. A module in `splitty-client-core` would bring audio into the Android app and every headless test.

**D2. Capture per platform.** `cpal` on Windows (WASAPI) and macOS (Core Audio). On Linux a Rust client of the PulseAudio protocol, which PulseAudio, PipeWire and WSLg answer. `cpal` always links ALSA on Linux. That would add a system library to the build, the packages and the flake, and WSLg would need an extra ALSA plug-in. A Linux system with neither server gets the message of a missing microphone.

**D3. Record first, connect alongside.** Opening the device and the connection start with the key. Sound goes into a buffer that the session empties once it is configured. The whole recording stays in memory until the final text has arrived: at most five minutes, 14.4 MB. After the end the client commits and waits up to ten seconds for the final text. A failure keeps the buffer. One that comes while the user speaks is told, and the end of the recording is the next attempt. One after the end offers another attempt, with the key that is stored by then. Each attempt sends everything as fast as the connection allows. Connecting again while the user still speaks would send and bill the whole recording each time. A connection held open between recordings would save nothing the user notices, since speech lasts longer than the connection takes.

**D4. One state machine for hold and tap.** A press starts at once. A release within 300 ms turns the recording into a tapped one, a later release ends it. The end counts when the key or one of its modifiers goes up. macOS reports no release of a letter while ⌘ is down, so there the modifier ends it. After a modifier has gone up first, repeats of the letter are swallowed until its release. X11 keeps both releases: a pending one is delivered before the next takes its place. Losing the focus is an end of its own, because no release arrives then.

**D5. The path of an input method.** The target is a weak reference to the focused text field, or a terminal with its generation. Provisional text goes in as marked text. The final text replaces the marked range of a field; a terminal drops the composition and gets one paste. A composition of a real input method is committed before the recording starts. The final text goes through one filter for terminals: control characters out, line breaks to spaces. Writing through the platform's input handler would follow the focus and could hit another field than the one the user spoke to. Whoever types on finds the cursor behind the words, and it stays there when the final text takes their place. Dictations stand in a row: the text of one waits until those before it are written, so that two in quick succession keep their order. One that has failed holds up nobody.

**D6. OpenAI's `gpt-live-transcribe`, behind one boundary.** The boundary takes sound and options and reports provisional text, final text or a failure. The service gives provisional text during speech and accepts languages and keywords. `gpt-transcribe` costs a quarter but begins after the end.

**D7. Hints from what the window already knows.** Shown screen first, then the others, hosts and titles of agent sessions. A title is set by a program, so it is cut to one line of 60 characters without `<` and `>`, which the service refuses. A hint can only bias the recognition. It is never an instruction.

**D8. The key.** Written to the credential store under the address of the service. After entry the app opens one session to check it and closes it again. Texts from the service pass a filter that removes the key and anything that looks like one before they are shown or logged. If the store is missing or refuses, the key stays in memory and the page says so. An environment variable was considered and dropped: on Linux and macOS terminals inherit the environment of the app.

**D9. TLS with the certificates the system trusts**, so that networks with an authority of their own work. No proxy settings in this change.

**D10. The state shows where the words appear.** In a composer it takes the place of the lower row, with a square on the microphone button and the way to throw the recording away. In a terminal it stands beside the cursor. Other text fields and a target out of sight get a small panel above the window. A state that is always in one corner is not seen by somebody who looks at their words.

**D11. The send button means what it says.** During a dictation it ends the recording and sends the message once the text is final. Enter only ends the recording, since it is also the key to finish speaking.

**D12. A long recording goes out in pieces.** The service can stop writing in a long item and not tell, and the end of the text is missing then. That was reported for items above 35 s. So a piece ends after 15 s at a pause of 700 ms, which is mostly the end of a sentence, and after 25 s at one of 300 ms. A small detector of speech on the computer finds the pauses. The texts come in any order and are joined in that of the pieces. A pause within a sentence can leave a full stop there. Four recordings of 98 s also came back whole in one piece, so this is a precaution.

### Failures

| What happens | What the user gets |
| --- | --- |
| No key | The page Voice; no recording |
| Key refused, no credit, rate limit | The reason in plain words, the recording kept, another attempt |
| Connection lost while speaking | A notice; the recording goes on and is sent again at its end |
| No connection after the end, or no final text in 10 s | The words so far stay provisional, another attempt or discard |
| Microphone refused or missing | Where the system allows it; no recording |
| The chosen microphone is missing | A recording with the one of the system, and a notice |
| Microphone gone during a recording | The end of the recording |
| Target gone or closed to input | The end of the recording, the text for copying |
| Window closed during a recording | Recording and text dropped |

### Recognition on the computer itself

For the later engine: Parakeet TDT 0.6B v3 (CC BY 4.0) as 8-bit ONNX is a download of about 490 MB and needs 0.84 GB of memory. On a busy desktop processor with four threads it took 0.3 s for 3 s of speech and 2.2 s for 25 s, so long recordings have to be recognized in pieces while the user speaks. It gives no provisional text of its own and needs a native library on every platform.

## Risks / Trade-offs

- [Speech and names of sessions go to a third party] → Off until the user enters a key; the page says what is sent; hints can be turned off; no connection without a recording.
- [A terminal asks for a password without the app knowing] → Dictation cannot see that echo is off. The guide names the risk. Fields of the app that hide text are excluded.
- [Bluetooth headsets switch to a worse sound while the microphone is open] → The microphone is open only during a recording.
- [A toggle forgotten in the background] → Losing the focus ends every recording, and so do five minutes.
- [The end of a long text is missing without a word] → D12. Whoever speaks for minutes without any pause is not covered.
- [The service changes or ends the model] → The model name lives in one place, and the boundary allows another engine.
- [A terminal program treats a paste in its own way] → The same path as an ordinary paste, which programs already handle.

## Migration Plan

Nothing is migrated. Without a key the only visible change is the microphone button and the command. An older version ignores `voice.json` and the stored key.

## Architecture impact

- New container `splitty-voice` with the components of `architecture/voice.c4`. `voice_dictation` is one recording and uses the microphone (`voice_capture`), the form of its sound (`voice_pcm`) and the connection (`voice_service`).
- New external system: the speech service. Only `voice_service` reaches it.
- New component `gpui_voice`: the settings and the key for all windows. `gpui_workspace` records and shows the page.
- `docs/architecture.md`: a section on voice (sound, service, targets) and the crate in the module map. `docs/networking.md` and `SECURITY.md`: the connection from the app to the speech service.

## Provisional decisions

- **DIC-1** (2026-12-30, provisional, tbd) Default keys `Alt+Shift+S` and `⇧⌘S`; `Alt+S` and `⌥⌘S` stay free for an assistant.
- **DIC-2** (2026-12-30, provisional, tbd) Voice settings live in `voice.json` beside `keybindings.json`, because they belong to the computer with the microphone. Alternative: the settings of the terminal service, which on Windows live in WSL.
- **DIC-3** (2026-12-30, provisional, tbd) Names as hints are on by default. Alternative: off, with more wrong names.
- **DIC-4** (2026-12-30, provisional, tbd) Losing the focus ends a recording, and so do five minutes. Alternative: a tapped recording goes on in the background.
- **DIC-5** (2026-12-30, provisional, tbd) Linux records through the PulseAudio protocol only. Alternative: ALSA as well, with a new system library.
- **DIC-6** (2026-12-30, provisional, tbd) Without a credential store the key lasts until the application ends. Alternative: an owner-only file.
