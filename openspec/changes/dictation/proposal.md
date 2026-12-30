# Proposal

## Why

Most of what is typed into Splitty is prose for agents: tasks, corrections, questions. Speaking it is faster. The dictation of an operating system does not know the names of screens, sessions and tools, and Linux has none. Splitty can write what is spoken into the place that has the keyboard, and it knows the names.

The microphone, the speech service, the key and the state of a recording can also be the base of a later assistant that acts on what is said. Roadmap: [131](../../../roadmap/README.md).

## What Changes

- **A command for dictation**: `voice.dictate`, by default `Alt+Shift+S` on Linux and Windows and `⇧⌘S` on macOS. Held, it records until it is released. Tapped, it records until the next tap. The composer of a chat gets a microphone button.
- **Text where the keyboard is**: a chat, a scratchpad, any other text field or a terminal. The words appear there while the user speaks and are final a moment after the end.
- **Nothing is sent by itself**: dictation inserts text. A message goes out and a command runs only when the user sends it. In a chat, one Enter ends the recording and sends.
- **OpenAI as the first speech service**, with the user's own key. Without a key nothing is recorded and nothing leaves the computer. The key lives in the credential store of the operating system.
- **Names as hints**: screens, hosts and agent sessions of the window help the recognition. A setting turns this off.
- **A page Voice in the settings**: key, languages, microphone, hints.
- **Key releases on X11**: two releases in a row no longer lose the first one ([backlog](../../../docs/issues/openspec-baseline-findings.md), "X11 can drop a key release"). A held key combination needs both.

Out of scope:

- An assistant that acts on speech, and a spoken wake phrase.
- Recognition on the computer itself. It follows as a second engine behind the same boundary; design.md records what is known about it.
- Other speech services.
- The microphone for programs on a host (`remote-microphone`). It can use the same capture later.
- Dictation into other applications, spoken output, and the Android app.

## Capabilities

### New Capabilities

- `dictation`: when the microphone is open, where spoken text goes, how provisional text behaves, the speech service and its key, hints, and what is kept.

### Modified Capabilities

- `access-control`: which connection to a speech service is allowed and what it carries, where its key lives, and that programs cannot listen.
- `key-bindings`: commands that act while their key is held.

## Impact

- **New crate `splitty-voice`**, free of UI: capture, conversion and the session with the speech service.
- **Native app**: the command, recording state, text targets, the microphone button, the settings page and the credential store.
- **New dependencies**: `cpal` on Windows and macOS, `pulseaudio` (a Rust implementation of the protocol) on Linux, a WebSocket client with TLS over the certificates of the system, `earshot` (a small detector of speech in Rust) and `sys-locale`. No new system library on any platform.
- **Packaging**: the macOS bundle states why it uses the microphone.
- **Network**: the app opens its first connection to a third party. `SECURITY.md` and `docs/networking.md` describe it.
- The terminal service, the protocol, hosts and stored workspaces do not change.
