# Guide

Splitty brings terminals from your own machine and from SSH hosts into one
window. They are arranged in splits and tabs on named screens. Remote sessions
keep running when you close the app or lose the connection, so you reconnect
and continue where you left off.

Working with coding agents shaped it: keeping track of many agent sessions
running in parallel, sometimes across several projects, with dev servers and
tests beside them, locally or on remote machines.

## First steps

1. Start the app. It opens one screen with one terminal and the drawer pinned
   beside it. The pin button hides the drawer; your choice is remembered.
2. Split with **Mod+D** and **Mod+Shift+D**, open a tab with **Mod+T** and a
   screen with **Ctrl+Shift+Space**. **Ctrl+Tab** goes to the next screen,
   **Mod+1** to **Mod+9** to a screen by number. The mouse wheel over the drawer
   goes from screen to screen as well. When there are more screens than fit, it
   scrolls the list, and the wheel with **Shift** changes the screen.
3. Double-click a tab, or the empty part of a tab bar, to see that group alone;
   the next double click brings the layout back. **Mod+M** does the same. The
   minus button in a tab bar puts a group aside: its programs run on, and it
   waits in a row under the layout until you click it there. Drag a single tab to
   the lower edge, or choose **Minimize Tab** in its menu, to put only that one
   aside.
4. For a remote screen, open **Hosts** at the bottom of the drawer (or
   **Connect to Host…** in the command palette), pick a host and choose
   **New Screen**. Connect to a new host once with plain `ssh` first to accept
   its key.
5. **Mod+Shift+P** opens the command palette with every command, and
   **Ctrl+,** (macOS: **Cmd+,**) the settings.

`Mod` is Cmd on macOS and Alt on Linux and Windows. Every command, its key
and how to change it are in [Keyboard](keyboard.md).

## Windows

**Ctrl+Shift+N** (macOS: **Cmd+N**) opens another window of the same
application, with a new screen. Every screen is in exactly one window, and
each window lists its own screens in its drawer. A screen's menu in the drawer
moves it to another window or to a new one, as do **Move Screen to New
Window** and **Move Screen to Next Window** in the command palette; its
terminals keep running and keep their history. A host's panel moves all its
screens at once, and **Move Screen Group to New Window** or **to Next
Window** does that for the group of the shown screen, the local screens
included. Closing a window while another one is open closes what it holds:
its local screens close, and a host's screens are detached and keep running
on the host. When a program still runs in one of them, the window asks first
and also offers **Move to Other Window**, which hands its screens to the
window you used last before it and ends nothing. Closing the last window, or
**Quit**, ends the application.

Settings, theme, zoom and key bindings are the application's and apply in
every window. Pinning or unpinning the drawer applies to that window; the
saved default updates when every open window agrees, or when changed in
Settings. Starting the app a second time is something else: that is a
second, independent application with screens of its own.

## Recent tabs and files

**Mod+E** lists the tabs of all screens and hosts in the window, the last used
first. **Mod+E**, **Enter** goes back to the tab you came from, wherever it is.
**Tab** shows the files you have looked at on the machine you work on. In the
file explorer and in a file, **Ctrl+E** opens that list at once, and the explorer
shows the file you choose in its preview. Both lists are forgotten when you quit.
More in [Keyboard](keyboard.md#recent-tabs-and-files).

## From another device

Leave the app open, and every Splitty that connects to this computer over SSH
also offers the screens that are open in it. See [Your open Screens on another
device](open-screens.md).

## Voice

**Alt+Shift+S** (macOS: **⇧⌘S**) writes down what you say, in chats, text
fields and terminals. That needs a key for OpenAI. See [Voice](voice.md).

[The assistant](assistant.md) is experimental. It does what you say or type: go
to a screen, write to agents, start programs, connect a host. It is off until
you turn it on under Settings → Assistant.

## Templates

**Templates** (Mod+P) opens the library of saved layouts. Saving the current
screen, there or with the command **Save Screen as Template…**, shows its
extracted layout and lets you choose which commands to keep.
Loading a template creates a new screen or replaces the current one.
Replacing ends that screen's terminals, also with **Layout only**; use **Run
displayed commands** only after reading the exact command list.

## Screenshots

**Copy Screenshot of Window** and **Copy Screenshot of Pane** in the command
palette (Mod+Shift+P) put a picture into the clipboard, for a chat or any other
program. **Save Screenshot of Window…** and **Save Screenshot of Pane…** write a
PNG file. Splitty draws the picture itself, so nothing of your other programs is
in it. A web page in a pane is missing, because the engine of the system draws
that. On Linux a screenshot can be saved but not copied, and on macOS there are
none yet.

## For coding agents

- **Chat and inbox.** An agent that you start in a terminal also shows as a
  [chat](agent-sessions.md). **Agents** in the drawer (Alt+A, macOS: ⌥⌘A) lists those
  that wait for you or are done.
- **Let an agent use Splitty.** Name the task and ask it to read the installed
  guide, for example “Read `splitty agent guide` and start the dev server in
  a Splitty tab.” For every session, write it into your
  [agent's instructions](agent-instructions.md), or save the small skill that
  `splitty agent skill` prints.

- **Viewer panes.** `splitty open PLAN.md` shows a file as a tab of the
  terminal, Markdown and HTML rendered, and follows its changes, so an agent
  can show you its plan or report. Several pictures open as one gallery. Drag the tab to a side to read it beside
  the terminal. **Edit** in its bar changes a text file. Use **Trust…** for local images and, on Windows and macOS,
  scripts, stylesheets and fonts. Network access stays blocked.
- **Diffs.** Open a `.diff` or `.patch` file the same way. Choose **Review Changes**
  in a terminal, or run `splitty diff --branch`, to see everything that its branch has
  changed, whether or not it is committed.
- **Files in a chat.** Click the name of a file in an agent's answer to see the
  file in a pane, as with `splitty open`.
- **Web pages.** `splitty open http://localhost:5173` shows a development server's
  page in a pane, with its hot reload, also from an SSH host (Windows and macOS).
  Any other web address opens the same way.
- **Status.** A program can report whether it works, waits for you or is
  done; tabs, screens and host groups show it.
- **Scratchpad.** Each terminal has one (Mod+J) for drafting the next prompt
  while the agent works. It stays with the session, and the agent cannot read
  it.

More in [Files and editors](files-and-editors.md) and
[Managed terminal jobs](cli-jobs.md).

## Files between machines

- Drop files onto a terminal to copy them to its machine, local or remote,
  and insert their paths.
- Paste a screenshot with Ctrl+V (macOS: Cmd+V). It is stored on the
  terminal's machine, so an agent on a remote host can read it.
- In the [file explorer](files-and-editors.md#browse-a-folder-in-the-desktop-app),
  drag files and folders in from your computer and out to it, or move them
  between folders. Its context menu does the same.
- `splitty download <file>` in a terminal offers the file to save on your
  computer.
- A terminal's context menu opens its folder in VS Code or Zed on your
  computer, remote folders included.

## How it works

| Connection | Transport | Session lifetime |
|---|---|---|
| Desktop, local terminals | Private desktop helper, in WSL on Windows | End when the app quits |
| The same on [another device](open-screens.md) | SSH data channel to that helper's private socket | The same: as long as the app is open |
| Explicit local daemon | Private Unix socket | Independent of the app |
| SSH host | SSH data channel to the host's private socket | Survive disconnects and app exit |

- The server holds the layout and the terminals, so several windows can show
  the same screens and stay in sync.
- The desktop app starts a private backend of its own, whose screens end when it
  quits. While it is open, [other devices reach them](open-screens.md) over SSH.
  A separately started daemon runs independently, and the app offers its
  screens. On an SSH host,
  Splitty runs as a daemon and keeps each session in a small keeper process,
  so sessions survive disconnects and daemon restarts or updates.
- For remote screens, the local server is a hub: it installs and starts
  Splitty on the host and relays it over SSH.
- The server and the desktop app are Rust. The server uses Tokio, Axum and
  portable-pty; the desktop app is built with [GPUI](https://www.gpui.rs) and
  parses terminal output with libghostty-vt, Ghostty's terminal library. On
  Windows the server runs in WSL 2.

More in [Architecture](architecture.md).

## Security

Whoever controls Splitty gets a shell with your rights. Desktop connections
use owned pipes and private sockets. Daemons use private Unix sockets, and
remote connections travel over SSH. The terminal service has no TCP listener.
Owner, grant and keeper sockets use private paths and peer checks. Deliberate
application forwards and reverse shares have separate admission rules.
Processes running as your own user are not isolated from Splitty.

The full model is in [`SECURITY.md`](../SECURITY.md). Please report
vulnerabilities privately through
[GitHub security advisories](https://github.com/npgrosser/splitty/security/advisories/new).

## Limitations

- The binaries are not code-signed (see [Install](install.md)).
- On Windows, local terminals need WSL 2. Without a supported distribution
  the app says so and does not start.
- On a Mac host, Splitty does not detect listening ports yet; forward them by
  number.
