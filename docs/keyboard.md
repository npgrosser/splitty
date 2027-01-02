# Keyboard

Every action of the window that a key can start is a command. Commands have
default keys, can be given other keys, and are all in the command palette,
with or without a key.

## Changing keys

Settings, Keyboard lists every command with its keys. A row records a new
key, removes the key or returns to the default; a change applies at once.

The same bindings live in `keybindings.json` in the configuration directory
(`~/.config/splitty/`, macOS `~/Library/Application Support/splitty/`,
Windows `%APPDATA%\splitty\`), on the computer the app runs on. The file holds
only what differs from the defaults:

```json
{
  "bindings": {
    "screen.next": ["alt+n"],
    "tab.new": ["ctrl+shift+t", "alt+t"],
    "drawer.toggle": []
  }
}
```

- A command's list replaces its default keys; an empty list leaves it without
  a key.
- A key is modifier names and one key name joined by `+`: `ctrl`, `alt`,
  `shift`, and `cmd` on macOS or `super` (the Windows key) elsewhere; then a
  letter, a digit, a punctuation character (`plus` for `+`), `space`, `tab`,
  `enter`, `escape`, `backspace`, `delete`, `home`, `end`, `pageup`,
  `pagedown`, `left`, `right`, `up`, `down` or `f1` to `f12`.
- A key given to one command no longer starts the command that has it by
  default.
- A key that is plain typing (a character, Enter, Tab, Escape or a navigation
  key without Ctrl, Alt or the platform key) is refused; Shift with PageUp,
  PageDown, Home or End is allowed. Keys that terminal programs commonly use,
  such as Ctrl with a letter, are allowed; the settings page marks them.
- Entries the app cannot read are skipped and named on the settings page. A
  command whose list holds no usable key keeps its default keys.

A key bound to a command does not reach the terminal. Every other key does.

## Option on macOS

In Settings → Keyboard, **Use Option as Alt in terminals** applies to both
Option keys in every window. Splitty shortcuts still take priority.
An active input method can consume a key before it reaches Splitty.

- **Automatic** (default) uses Alt on U.S. and U.S. International. Other
  layouts keep Option for typing, including dead keys.
- **Never** keeps Option for typing on every layout. On German, `⌥7` types
  `|` and `⌥N` followed by Space types `~`.
- **Always** sends Alt to terminal programs on every layout. For example,
  `⌥B` and `⌥F` move by word in Readline. This takes over combinations
  such as `⌥7` on German.

The optional `macosOptionAsAlt` field sits beside `bindings` in
`keybindings.json` and accepts `"auto"`, `"never"` or `"always"`.
Reset All restores the shortcuts and keeps this choice.

## Find and file paths

Find in Pane follows the active terminal, chat or document. In a file explorer it filters the list. In a chat or a text viewer on Linux and Windows, `Ctrl+F` also starts find with the default bindings. In a terminal, `Ctrl+F` stays with the program. Chat results include the answer currently being written. Use `Enter` and `Shift+Enter` to navigate and `Esc` to leave. In a file pane, `Ctrl+L` (`⌘L` on macOS) selects the file path, and `Ctrl+S` (`⌘S`) saves a copy on this computer. While you edit a file, `Ctrl+S` saves it, and all other keys without a shortcut of Splitty go to the text.

## Recent tabs and files

Recent Tabs (`Alt+E`, `⌘E` on macOS) lists the tabs of all Screens of the
window, the one you used last first. The one before it is chosen already, so
`Alt+E` and `Enter` go back and forth between two tabs. Press `Alt+E` again to go
further down, or type a part of the title, the Screen or the host.

Recent Files lists the files that the window has shown on the machine you work
on. It has no default key, but in a file pane and in the file explorer `Ctrl+E`
opens it, on macOS too. A program in a terminal, a chat, a text field and a file
that you edit keep `Ctrl+E`. In the open list, `Tab` switches between the tabs and
the files.

## File explorer

These keys work while the list of a file explorer has the focus. On macOS `⌘` takes the place of `Ctrl`.

| Key | Effect |
|---|---|
| `↑`, `↓`, `Home`, `End` | Go through the entries and preview files |
| `Enter`, `→` | Enter the folder, or open the file in a tab |
| `Backspace`, `←` | Parent folder |
| `Alt+←`, `Alt+→` | Back and forward |
| `Shift+↑`, `Shift+↓` | Choose several entries |
| `Ctrl+A` | Choose all entries. Where the preview shows text it selects that, unless several entries are chosen |
| `F2` | Rename |
| `Ctrl+F` | Filter the list, and show all of it again |
| `Ctrl+V` | Upload the files that were copied in another program |
| `Ctrl+E`, on macOS as well | Recent files |
| `F5` | Refresh |
| `Esc` | Let go of what is chosen, then close the preview |

The commands of the group *Files* below do most of this and more from any pane, in the
explorer beside it. They have no default keys. [Files and
editors](files-and-editors.md#with-the-command-palette) describes them.

## Arrange mode

Arrange Panes puts the focused pane into a mode for the keyboard: the arrow
keys move the nearest edge of its split, Shift with an arrow moves the pane
into the neighboring group, and Escape or Enter ends the mode.

Make Group Wider, Narrower, Taller and Shorter do it without the mode, a tenth of
the room at a time. All groups beside it give or take their part. Make Groups
Equal gives all groups beside each other the same size.

## Default keys

The defaults leave typing keys and Ctrl with a letter to the programs in the
terminal; F11 for full screen is the one function key they take. Scrolling the history with Shift and PageUp, PageDown, Home or
End applies while the terminal shows its normal screen; a full-screen program
receives those keys.

<!-- keys:begin -->

### Screens

| Command | Identifier | Linux, Windows | macOS |
|---|---|---|---|
| New Screen | `screen.new` | `Ctrl+Shift+Space` | `⌃⇧Space` |
| Next Screen | `screen.next` | `Ctrl+Tab` | `⌃Tab` |
| Previous Screen | `screen.previous` | `Ctrl+Shift+Tab` | `⌃⇧Tab` |
| Switch to Screen 1 | `screen.select.1` | `Alt+1`, `Alt+Shift+1` | `⌘1` |
| Switch to Screen 2 | `screen.select.2` | `Alt+2`, `Alt+Shift+2` | `⌘2` |
| Switch to Screen 3 | `screen.select.3` | `Alt+3`, `Alt+Shift+3` | `⌘3` |
| Switch to Screen 4 | `screen.select.4` | `Alt+4`, `Alt+Shift+4` | `⌘4` |
| Switch to Screen 5 | `screen.select.5` | `Alt+5`, `Alt+Shift+5` | `⌘5` |
| Switch to Screen 6 | `screen.select.6` | `Alt+6`, `Alt+Shift+6` | `⌘6` |
| Switch to Screen 7 | `screen.select.7` | `Alt+7`, `Alt+Shift+7` | `⌘7` |
| Switch to Screen 8 | `screen.select.8` | `Alt+8`, `Alt+Shift+8` | `⌘8` |
| Switch to Screen 9 | `screen.select.9` | `Alt+9`, `Alt+Shift+9` | `⌘9` |
| Close Screen | `screen.close` | `Alt+Shift+W` | `⇧⌘W` |
| Rename Screen | `screen.rename` | `Alt+Shift+R` | `⇧⌘R` |
| Move Screen Up | `screen.move-up` | none | none |
| Move Screen Down | `screen.move-down` | none | none |
| Move Screen to New Window | `screen.move-to-new-window` | none | none |
| Move Screen to Next Window | `screen.move-to-next-window` | none | none |
| Move Screen Group to New Window | `screen.move-group-to-new-window` | none | none |
| Move Screen Group to Next Window | `screen.move-group-to-next-window` | none | none |

### Tabs

| Command | Identifier | Linux, Windows | macOS |
|---|---|---|---|
| New Tab | `tab.new` | `Alt+T` | `⌘T` |
| New Tab with Profile… | `tab.new-with-profile` | `Alt+Shift+T` | `⇧⌘T` |
| Close Tab | `tab.close` | `Alt+W` | `⌘W` |
| Close Other Tabs | `tab.close-others` | none | none |
| Next Tab | `tab.next` | `Alt+PageDown` | `⌘PageDown` |
| Previous Tab | `tab.previous` | `Alt+PageUp` | `⌘PageUp` |
| Recent Tabs | `tab.recent` | `Alt+E` | `⌘E` |
| Move Tab Right | `tab.move-right` | `Alt+Shift+PageDown` | `⇧⌘PageDown` |
| Move Tab Left | `tab.move-left` | `Alt+Shift+PageUp` | `⇧⌘PageUp` |
| Move Tab to Screen… | `tab.move-to-screen` | `Alt+Shift+M` | `⇧⌘M` |

### Panes

| Command | Identifier | Linux, Windows | macOS |
|---|---|---|---|
| Split Right | `pane.split-right` | `Alt+D` | `⌘D` |
| Split Down | `pane.split-down` | `Alt+Shift+D` | `⇧⌘D` |
| Focus Pane Left | `pane.focus-left` | `Alt+Shift+←` | `⇧⌘←` |
| Focus Pane Right | `pane.focus-right` | `Alt+Shift+→` | `⇧⌘→` |
| Focus Pane Above | `pane.focus-up` | `Alt+Shift+↑` | `⇧⌘↑` |
| Focus Pane Below | `pane.focus-down` | `Alt+Shift+↓` | `⇧⌘↓` |
| Maximize Group | `pane.maximize` | `Alt+M` | `⌘M` |
| Minimize Group | `pane.minimize` | none | none |
| Restore Minimized Group | `pane.restore-minimized` | none | none |
| Float or Dock Pane | `pane.float` | `Alt+Shift+F` | `⇧⌘F` |
| Arrange Panes | `pane.arrange` | `Alt+R` | `⌘R` |
| Make Group Wider | `pane.widen` | none | none |
| Make Group Narrower | `pane.narrow` | none | none |
| Make Group Taller | `pane.heighten` | none | none |
| Make Group Shorter | `pane.shorten` | none | none |
| Make Groups Equal | `pane.equalize` | none | none |
| Toggle Scratchpad | `pane.scratchpad` | `Alt+J` | `⌘J` |
| Make Scratchpad Taller | `pane.heighten-scratchpad` | none | none |
| Make Scratchpad Shorter | `pane.shorten-scratchpad` | none | none |
| Toggle Agent Chat | `pane.toggle-agent-chat` | `Alt+Shift+A` | `⇧⌘A` |
| Open Terminal in Agent's Folder | `pane.terminal-in-agent-folder` | none | none |
| Copy Screenshot of Pane | `pane.copy-screenshot` | none | none |
| Save Screenshot of Pane… | `pane.save-screenshot` | none | none |

### Terminal

| Command | Identifier | Linux, Windows | macOS |
|---|---|---|---|
| Find in Pane | `terminal.find` | `Ctrl+Shift+F` | `⌘F` |
| Copy | `terminal.copy` | `Ctrl+Shift+C`, `Super+C` | `⌘C` |
| Paste | `terminal.paste` | `Ctrl+Shift+V`, `Super+V` | `⌘V` |
| Clear Buffer | `terminal.clear` | `Alt+K` | `⌘K` |
| Scroll Page Up | `terminal.scroll-page-up` | `Shift+PageUp` | `⇧PageUp` |
| Scroll Page Down | `terminal.scroll-page-down` | `Shift+PageDown` | `⇧PageDown` |
| Scroll to Top | `terminal.scroll-top` | `Shift+Home` | `⇧Home` |
| Scroll to Bottom | `terminal.scroll-bottom` | `Shift+End` | `⇧End` |
| Copy Working Directory | `terminal.copy-directory` | none | none |
| Open Selection in Viewer | `terminal.open-viewer` | none | none |

### Files

| Command | Identifier | Linux, Windows | macOS |
|---|---|---|---|
| File Explorer | `file.explorer` | none | none |
| Recent Files | `file.recent` | none | none |
| New File… | `file.new` | none | none |
| New Folder… | `file.new-folder` | none | none |
| Rename File or Folder… | `file.rename` | none | none |
| Download | `file.download` | none | none |
| Upload Files… | `file.upload` | none | none |
| Upload Folder… | `file.upload-folder` | none | none |
| Undo Move or Rename | `file.undo` | none | none |
| Review Changes | `terminal.review-changes` | none | none |
| Compare with Branch or Worktree… | `file.compare-branch` | none | none |
| Toggle Changed Files Only | `file.changed-only` | none | none |

### Voice

| Command | Identifier | Linux, Windows | macOS |
|---|---|---|---|
| Assistant | `voice.assistant` | `Alt+S` | `⌥⌘S` |
| Assistant: Auto | `voice.ask-when-risky` | none | none |
| Assistant: Review Messages | `voice.review-messages` | none | none |
| Assistant: Ask Every Time | `voice.ask-every-time` | none | none |
| Dictate | `voice.dictate` | `Alt+Shift+S` | `⇧⌘S` |

### View

| Command | Identifier | Linux, Windows | macOS |
|---|---|---|---|
| Toggle Drawer | `drawer.toggle` | `Alt+Shift+B` | `⇧⌘B` |
| Focus Drawer | `drawer.focus` | `Alt+Shift+E` | `⇧⌘E` |
| Agents Overview | `view.agents` | `Alt+A` | `⌥⌘A` |
| Hosts and Ports | `view.hosts` | `Alt+H` | `⇧⌘H` |
| Templates… | `view.templates` | `Alt+P` | `⌘P` |
| Save Screen as Template… | `template.save` | none | none |
| Settings | `view.settings` | `Ctrl+,` | `⌘,` |
| Command Palette | `view.palette` | `Alt+Shift+P` | `⇧⌘P` |
| Keyboard Shortcuts | `view.keyboard` | `Alt+Shift+K` | `⇧⌘K` |
| Connect to Host… | `host.connect` | none | none |

### Window

| Command | Identifier | Linux, Windows | macOS |
|---|---|---|---|
| Zoom In | `zoom.in` | `Ctrl+=`, `Ctrl++` | `⌘=`, `⌘+` |
| Zoom Out | `zoom.out` | `Ctrl+-` | `⌘-` |
| Reset Zoom | `zoom.reset` | `Ctrl+0` | `⌘0` |
| Toggle Full Screen | `window.fullscreen` | `F11` | `⌃⌘F` |
| Maximize Window | `window.maximize` | none | none |
| Minimize Window | `window.minimize` | none | none |
| Restore Window | `window.restore` | none | none |
| Copy Screenshot of Window | `window.copy-screenshot` | none | none |
| Save Screenshot of Window… | `window.save-screenshot` | none | none |
| New Window | `window.new` | `Ctrl+Shift+N` | `⌘N` |
| Close Window | `window.close` | none | none |
| Quit | `window.quit` | none | `⌘Q` |

<!-- keys:end -->
