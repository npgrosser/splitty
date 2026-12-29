<h1><img src="icon.png" alt="" width="40" align="top"> Splitty</h1>

**A graphical multiplexer for terminals and coding agents.**

Splitty groups terminals by project, locally and over SSH. You can work on
one project and still see when an agent in another needs your input.

[**Download for Linux, macOS or Windows**](https://github.com/npgrosser/splitty/releases/latest) · [Android preview](https://github.com/npgrosser/splitty/releases/tag/android-preview) · [User guide](docs/guide.md)

<picture>
  <source media="(prefers-reduced-motion: reduce)" srcset="https://raw.githubusercontent.com/npgrosser/splitty/9333673f1c40e1c00183d5155da7e33ad4080c25/workspace-still.webp">
  <img src="https://raw.githubusercontent.com/npgrosser/splitty/9333673f1c40e1c00183d5155da7e33ad4080c25/workspace.webp" width="100%" alt="Switching between a local Codex session and an SSH host, then splitting a new screen to run tests alongside Claude Code.">
</picture>

[Full resolution · 1920 × 1080](https://raw.githubusercontent.com/npgrosser/splitty/9333673f1c40e1c00183d5155da7e33ad4080c25/workspace.webp) · Splitty 0.7.18 on Linux · 19.7 s

## Features

### Terminal multiplexing

Each screen groups terminals into splits and tabs. You can switch between
entire projects while their shells, servers and tests keep running.
[Templates](docs/guide.md#templates) save a layout and its startup commands
for reuse.

### Remote development

Splitty connects to [remote machines](docs/remote.md) over SSH. Your sessions
keep running on the host if you lose the connection or close the app.
Reconnecting brings back the same terminals and layout.

Local sessions normally end when you quit. For persistent local sessions,
start a separate [daemon](docs/cli.md#splitty-daemon) with `splitty daemon start`.

### Parallel coding agents

Claude Code, Codex and Antigravity run alongside your shells. You can follow
several sessions from the sidebar and switch between the terminal and a
native chat view of any session.

Agents can also [run commands in Splitty](docs/cli-jobs.md). For example,
when an agent starts a development server, you can follow its output and
take over in the same terminal.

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

## Documentation

[Shortcuts](docs/keyboard.md) · [Remote development](docs/remote.md) · [Files and editors](docs/files-and-editors.md) · [CLI reference](docs/cli.md) · [Known issues](docs/known-issues.md)

Splitty is written in Rust with [GPUI](https://www.gpui.rs) and
[libghostty](https://ghostty.org). The project is in active development.

[Architecture](docs/architecture.md) · [Networking](docs/networking.md) · [Security](SECURITY.md) · [Development](docs/development.md) · [Issues](https://github.com/npgrosser/splitty/issues) · [MIT license](LICENSE)
