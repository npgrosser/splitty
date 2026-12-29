<h1><img src="icon.png" alt="" width="40" align="top"> Splitty</h1>

A terminal multiplexer for **Linux, macOS and Windows** (WSL 2).
Give each project a screen. Keep shells, coding agents and SSH sessions in
one window, with tabs in every split.

[**Download Splitty**](https://github.com/npgrosser/splitty/releases/latest) ·
[Install](docs/install.md) · [First steps](docs/guide.md)

<picture>
  <source media="(prefers-reduced-motion: reduce)" srcset="https://raw.githubusercontent.com/npgrosser/splitty/dfb6bb2100db54ec0a7ffab56cc6e98afe614d2c/session-still.webp">
  <img src="https://raw.githubusercontent.com/npgrosser/splitty/dfb6bb2100db54ec0a7ffab56cc6e98afe614d2c/session.webp" width="100%" alt="A Codex session switches from Terminal to Chat. The homepage updates in the next pane, and Claude Code reports that the tests passed.">
</picture>

## One session, two views

Run **Claude Code**, **Codex** or **Antigravity** in a terminal. Switch to
**Chat** to read the conversation and reply. Switch back to **Terminal**
and you’re still in the same session.

While one agent edits the homepage, another can run the tests. The drawer
shows which tabs need your attention, even on another screen.

**Toggle chat** with `Alt+Shift+A` on Linux and Windows or `⇧⌘A` on macOS.

## See what changed

Open this README beside your shell. Edit the file and the preview updates.

```sh
splitty open --split README.md
```

On Windows and macOS, you can also [open a dev server in a pane](docs/files-and-editors.md#show-a-web-page-in-a-pane)
with hot reload. Run this on an SSH host and Splitty forwards the port for you.

```sh
splitty open http://localhost:5173
```

## Take your screens with you

[Remote screens](docs/remote.md) keep running when you close your laptop.
Reconnect to the same tabs, shells and running jobs. The experimental
[Android preview](https://github.com/npgrosser/splitty/releases/tag/android-preview)
can open those screens too. It needs Android 9 or later on ARM64.

Back at your desk, double-click a tab to give one terminal the whole screen.
Double-click again to bring the rest back.

---

[Keyboard](docs/keyboard.md) · [Files and editors](docs/files-and-editors.md) · [Themes](docs/themes.md) ·
[CLI](docs/cli.md) · [Managed jobs](docs/cli-jobs.md) ·
[Known issues](docs/known-issues.md) · [Security](SECURITY.md) ·
[Architecture](docs/architecture.md) · [Networking](docs/networking.md) ·
[Development](docs/development.md)

Built in Rust with [GPUI](https://www.gpui.rs) and [libghostty](https://ghostty.org).
Splitty is in active development. [Report an issue](https://github.com/npgrosser/splitty/issues) · [MIT license](LICENSE)
