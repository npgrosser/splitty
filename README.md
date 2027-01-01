<h1><img src="icon.png" alt="" width="40" align="top"> Splitty</h1>

**A graphical multiplexer for terminals and coding agents.**

[**Download for Linux, macOS or Windows**](https://github.com/npgrosser/splitty/releases/latest) · [Android preview](https://github.com/npgrosser/splitty/releases/tag/android-preview) · [User guide](docs/guide.md)

<a href="https://raw.githubusercontent.com/npgrosser/splitty/9333673f1c40e1c00183d5155da7e33ad4080c25/workspace.webp" title="Open the animation at full resolution (1920 × 1080)">
  <picture>
    <source media="(prefers-reduced-motion: reduce)" srcset="https://raw.githubusercontent.com/npgrosser/splitty/9333673f1c40e1c00183d5155da7e33ad4080c25/workspace-still.webp">
    <img src="https://raw.githubusercontent.com/npgrosser/splitty/9333673f1c40e1c00183d5155da7e33ad4080c25/workspace.webp" width="100%" alt="Switching between a local Codex session and an SSH host, then splitting a new screen to run tests alongside Claude Code.">
  </picture>
</a>

## Features

- [**Workspace**](docs/guide.md) — Screens, tabs, split panes, layout templates
- [**Remote development**](docs/remote.md) — Persistent SSH sessions, port forwarding, file transfers
- [**Coding agents**](docs/agent-sessions.md) — Terminal and chat views, agent inbox, background jobs
- [**Files and reviews**](docs/files-and-editors.md) — File explorer, document previews, Git diffs, inline comments

## Install

| Platform | Package and requirements |
| --- | --- |
| [Windows](docs/install.md#windows) | x64 installer for Windows 10 and 11 with WSL 2 |
| [macOS](docs/install.md#macos) | Disk image for Apple silicon (`aarch64`) or Intel (`x64`) |
| [Debian / Ubuntu](docs/install.md#debian-ubuntu) | `.deb` for Debian 12+ or Ubuntu 22.04+, x86_64 |
| [Fedora / openSUSE](docs/install.md#fedora-opensuse) | `.rpm` for x86_64 |
| [Other Linux](docs/install.md#any-other-linux) | `.tar.gz` for x86_64 with glibc 2.35+ |
| [Nix / NixOS](docs/install.md#nix) | Flake for x86_64 Linux |

Windows and macOS builds are unsigned. [Windows Smart App Control](docs/install.md#windows)
may block Splitty. On [macOS](docs/install.md#macos), you may need to approve
the first launch in **System Settings → Privacy & Security**.

The standalone Linux installer downloads the latest release, checks its
SHA-256 and installs it under `~/.local`.

```sh
curl -fsSL https://raw.githubusercontent.com/npgrosser/splitty/main/packaging/linux/native/install.sh | sh
```

On Nix, `nix run github:npgrosser/splitty` runs the packaged release.

[Installation and updates](docs/install.md) · [Build from source](docs/install.md#building-from-source)

The [Android client](packaging/android/README.md) connects to Splitty hosts
over SSH. It requires Android 9 or later on ARM64.

## Tell your agent when to use Splitty

Agents keep to their usual tools until you say otherwise. Write what you want
into the `AGENTS.md` or `CLAUDE.md` of your project. This keeps the page of a
frontend open beside the agent, with one dev server for all sessions:

```markdown
When you work on the frontend, keep its dev server running in Splitty and the page
open beside your terminal:

- Look in `splitty jobs --json` for a running job named `frontend`. Only if there is
  none, run `splitty run --tab --background --name frontend --json -- npm run dev`.
- Show the page with `splitty open --split http://localhost:5173`.
- Leave both open when you are done.

For anything else, use your usual tools. `splitty agent guide` explains the commands.
```

[More examples](docs/agent-instructions.md), such as approving a plan before the
work starts

## Documentation

[Shortcuts](docs/keyboard.md) · [Agent sessions](docs/agent-sessions.md) · [Remote development](docs/remote.md) · [Files and editors](docs/files-and-editors.md) · [CLI reference](docs/cli.md) · [Known issues](docs/known-issues.md)

Splitty is under active development. It is written in Rust with
[GPUI](https://www.gpui.rs) and [libghostty](https://ghostty.org).

[Architecture](docs/architecture.md) · [Networking](docs/networking.md) · [Security](SECURITY.md) · [Development](docs/development.md) · [Issues](https://github.com/npgrosser/splitty/issues) · [MIT license](LICENSE)
