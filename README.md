<h1><img src="icon.png" alt="" width="40" align="top"> Splitty</h1>

**A graphical multiplexer for terminals and coding agents.**

Splitty combines terminal splits and tabs with persistent SSH sessions,
port forwarding and live file previews. Claude Code, Codex and Antigravity
sessions have both a terminal and a native chat view.

[**Download for Linux, macOS or Windows**](https://github.com/npgrosser/splitty/releases/latest) · [Android preview](https://github.com/npgrosser/splitty/releases/tag/android-preview) · [User guide](docs/guide.md)

<picture>
  <source media="(prefers-reduced-motion: reduce)" srcset="https://raw.githubusercontent.com/npgrosser/splitty/d295690fbcef762d9a99afb89631908c1c219b8d/workspace-still.webp">
  <img src="https://raw.githubusercontent.com/npgrosser/splitty/d295690fbcef762d9a99afb89631908c1c219b8d/workspace.webp" width="100%" alt="Splitty on Linux with Codex beside a Markdown file, a Git diff in another tab and a second screen with Claude Code and tests.">
</picture>

[Full resolution · 1920 × 1080](https://raw.githubusercontent.com/npgrosser/splitty/d295690fbcef762d9a99afb89631908c1c219b8d/workspace.webp) · Splitty 0.7.18 on Linux · 24 s

## Install

| Platform | Package and requirements |
| --- | --- |
| [Windows](docs/install.md#windows) | x64 installer for Windows 10 and 11 with WSL 2 |
| [macOS](docs/install.md#macos) | Disk image for Apple silicon (`aarch64`) or Intel (`x64`) |
| [Debian / Ubuntu](docs/install.md#debian-ubuntu) | `.deb` for Debian 12+ or Ubuntu 22.04+, x86_64 |
| [Fedora / openSUSE](docs/install.md#fedora-opensuse) | `.rpm` for x86_64 |
| [Other Linux](docs/install.md#any-other-linux) | `.tar.gz` for x86_64 with glibc 2.35+ |
| [Nix / NixOS](docs/install.md#nix) | Flake for x86_64 Linux |

The standalone Linux installer downloads the latest release, checks its
SHA-256 and installs it under `~/.local`.

```sh
curl -fsSL https://raw.githubusercontent.com/npgrosser/splitty/main/packaging/linux/native/install.sh | sh
```

On Nix, `nix run github:npgrosser/splitty` runs the packaged release.

[Installation and updates](docs/install.md) · [Build from source](docs/install.md#building-from-source)

The [Android client](packaging/android/README.md) connects to Splitty hosts
over SSH. It requires Android 9 or later on ARM64.

## Features

- **Screens, splits and tabs.** Each project can have its own screen. Every
  split can hold several tabs. Drag a tab to an edge to split, or double-click
  to maximize a group. [Templates](docs/guide.md#templates) save layouts and startup commands.
- **[SSH](docs/remote.md).** Local and remote screens appear together in the
  sidebar. Splitty uses your SSH configuration and installs its server over
  SSH. Remote processes keep running after you close the app.
- **[Ports](docs/remote.md#ports).** Splitty detects listening ports on a host.
  Forward individual services, enable automatic forwarding or share a local
  port with the host.
- **Coding agents.** The sidebar shows which sessions are working or waiting
  for input. Chat shows messages and tool calls from the running CLI. Each
  session has its own scratchpad for drafting prompts.
- **[Files and previews](docs/files-and-editors.md).** Source code, Markdown,
  images and PDFs open beside the shell. Dragging a file into a remote terminal
  uploads it and inserts its path. This also works with pasted screenshots.
- **Web and media.** Windows and macOS support audio and video playback and
  [web previews](docs/files-and-editors.md#show-a-web-page-in-a-pane) with hot reload,
  including development servers running on SSH hosts.
- **[Keyboard](docs/keyboard.md) and [themes](docs/themes.md).** Configurable
  shortcuts, UI themes and terminal color palettes.

## CLI

The desktop packages include `splitty`. These commands work from a Splitty pane
on either side of an SSH connection.

```sh
splitty open --split README.md       # Preview beside the shell
splitty download build/report.pdf    # Save to this computer
splitty run --tab -- npm run dev     # Start a job in a new tab
splitty jobs --json                  # List jobs and their status
```

[Managed jobs](docs/cli-jobs.md) let scripts and agents start a program in a
visible terminal and read its output. `splitty agent guide` prints the commands
for the installed version.

## Session lifetime

Local shells normally exit with the desktop app. For persistent local sessions,
`splitty daemon start` starts a separate server. `splitty attach` connects from
a plain terminal. Screens created over SSH are also available
[directly on the host](docs/remote.md#back-at-the-computer).

## Documentation

[Shortcuts](docs/keyboard.md) · [Remote development](docs/remote.md) · [Files and editors](docs/files-and-editors.md) · [CLI reference](docs/cli.md) · [Known issues](docs/known-issues.md)

Splitty is written in Rust with [GPUI](https://www.gpui.rs) and
[libghostty](https://ghostty.org). The project is in active development.

[Architecture](docs/architecture.md) · [Networking](docs/networking.md) · [Security](SECURITY.md) · [Development](docs/development.md) · [Issues](https://github.com/npgrosser/splitty/issues) · [MIT license](LICENSE)
