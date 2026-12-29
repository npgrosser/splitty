<h1><img src="icon.png" alt="" width="40" align="top"> Splitty</h1>

Splitty is a graphical terminal multiplexer for **Linux, macOS and Windows**.
It groups local and remote terminals into named screens with splits and tabs.
Each pane can display a terminal, an agent conversation or a file preview.

[Download](https://github.com/npgrosser/splitty/releases/latest) · [Install](#install) · [Features](#features) · [Shortcuts](#shortcuts) · [CLI](#cli) · [Documentation](#documentation)

<picture>
  <source media="(prefers-reduced-motion: reduce)" srcset="https://raw.githubusercontent.com/npgrosser/splitty/d295690fbcef762d9a99afb89631908c1c219b8d/workspace-still.webp">
  <img src="https://raw.githubusercontent.com/npgrosser/splitty/d295690fbcef762d9a99afb89631908c1c219b8d/workspace.webp" width="100%" alt="Splitty on Linux with Codex beside a Markdown file, a Git diff in another tab and a second screen with Claude Code and tests.">
</picture>

[Full resolution · 1920 × 1080](https://raw.githubusercontent.com/npgrosser/splitty/d295690fbcef762d9a99afb89631908c1c219b8d/workspace.webp) · Splitty 0.7.18 on Linux · 24 s

## Install

The [latest desktop release](https://github.com/npgrosser/splitty/releases/latest)
includes the app, the `splitty` CLI and the servers for SSH hosts.

| Platform | Package and requirements |
| --- | --- |
| [Windows](docs/install.md#windows) | x64 installer for Windows 10 and 11 with WSL 2 |
| [macOS](docs/install.md#macos) | Disk image for Apple silicon (`aarch64`) or Intel (`x64`) |
| [Debian / Ubuntu](docs/install.md#debian-ubuntu) | `.deb` for Debian 12+ or Ubuntu 22.04+, x86_64 |
| [Fedora / openSUSE](docs/install.md#fedora-opensuse) | `.rpm` for x86_64 |
| [Other Linux](docs/install.md#any-other-linux) | `.tar.gz` for x86_64 with glibc 2.35+ |
| [Nix / NixOS](docs/install.md#nix) | Flake for x86_64 Linux |

On Windows the desktop app runs natively. Shells, SSH keys and SSH configuration
come from the default WSL 2 distribution. Linux builds use Vulkan on X11 or Wayland.

The Linux installer downloads the latest release, verifies its checksum and
installs it under `~/.local` for the current user.

```sh
curl -fsSL https://raw.githubusercontent.com/npgrosser/splitty/main/packaging/linux/native/install.sh | sh
```

On Nix, `nix run github:npgrosser/splitty` runs the packaged release.

[Installation and updates](docs/install.md) · [Build from source](docs/install.md#building-from-source)

The **Android** client is a separate [experimental APK](https://github.com/npgrosser/splitty/releases/tag/android-preview)
for ARM64 devices running Android 9 or later. It connects to existing Splitty
hosts over SSH and has no local shell. [Android requirements](packaging/android/README.md)

## Features

### Terminal and layout

- Each **screen** has its own layout. A split can hold multiple tabs. Tabs can
  be dragged between groups or dropped on an edge to create a new split.
- A group can be maximized or put aside while its programs keep running.
  [Templates](docs/guide.md#templates) save a layout with optional startup commands.
- The drawer groups screens by host and lists the tabs on each screen.
  Screens can move between windows without stopping their processes.
- [Key bindings](docs/keyboard.md) and [UI themes and terminal palettes](docs/themes.md)
  are configurable independently.

### SSH and persistent sessions

Splitty uses the system SSH client, including aliases and jump hosts in
`~/.ssh/config`. It installs its server over SSH on [Linux and macOS hosts](docs/remote.md#host-requirements).
For a new host, verify the host key with `ssh` before connecting in Splitty.

| Session | When the desktop app quits |
| --- | --- |
| Local terminal opened by the app | The session ends. |
| Screen on an SSH host | The layout and processes stay on the host. |
| Screen from a separate local daemon | The daemon keeps the session running. |

The [Background group](docs/remote.md#back-at-the-computer) opens the local
Splitty daemon’s screens directly, including sessions started over SSH.
The [ports menu](docs/remote.md#ports)
lists listening services, forwards remote ports and can share a local port
with a host.

### Coding agents

**Claude Code**, **Codex** and **Antigravity** run in ordinary terminal tabs.
The optional chat view displays messages and tool calls from the same
session. Both views share the same process and working directory.

- Tabs and screens show which agents are working or waiting for input.
- Each terminal has a scratchpad for notes and draft prompts.
- Files referenced in a reply can open in another pane. Pasting a screenshot
  into a remote terminal transfers it to that host.

### Files and previews

`splitty open` displays local or remote files in a tab or split. Supported
formats include source code, Markdown, HTML, images and PDFs. Text and
Markdown previews follow changes on disk.

Windows and macOS also support audio and video playback and a web view with
hot reload. For a development server on an SSH host, the web view forwards
the port automatically. [Viewer details and limits](docs/files-and-editors.md)

## Shortcuts

| Action | Linux / Windows | macOS |
| --- | --- | --- |
| New tab | `Alt+T` | `⌘T` |
| Split right | `Alt+D` | `⌘D` |
| Split down | `Alt+Shift+D` | `⇧⌘D` |
| Maximize or restore group | `Alt+M` | `⌘M` |
| New screen | `Ctrl + Shift + Space` | `⌃⇧Space` |
| Next screen | `Ctrl+Tab` | `⌃Tab` |
| Toggle agent chat | `Alt+Shift+A` | `⇧⌘A` |
| Find in pane | `Ctrl+Shift+F` | `⌘F` |
| Command palette | `Alt+Shift+P` | `⇧⌘P` |

`Ctrl+F` also works in chat and text previews on Linux and Windows.
In a terminal it goes to the foreground program. [All shortcuts](docs/keyboard.md)

## CLI

The `splitty` command is available inside local and remote terminals.

```sh
# Preview a file beside the shell
splitty open --split README.md

# Open a web pane on Windows or macOS
splitty open http://localhost:5173

# Copy a remote file to Downloads
splitty download build/report.pdf

# Start a job in a separate tab
splitty run --tab --background \
  --name dev -- npm run dev
splitty jobs --json
```

[Managed jobs](docs/cli-jobs.md) have a job ID, output and exit status.
A script or coding agent can start a process and inspect its output while
the terminal stays accessible in the app. `splitty agent guide` prints the
workflow for the installed version.

## Documentation

[User guide](docs/guide.md) · [Remote development](docs/remote.md) · [Files and editors](docs/files-and-editors.md) · [CLI reference](docs/cli.md) · [Known issues](docs/known-issues.md)

Splitty is written in Rust with [GPUI](https://www.gpui.rs) and
[libghostty](https://ghostty.org). The project is in active development.

[Architecture](docs/architecture.md) · [Networking](docs/networking.md) · [Security](SECURITY.md) · [Development](docs/development.md) · [Issues](https://github.com/npgrosser/splitty/issues) · [MIT license](LICENSE)
