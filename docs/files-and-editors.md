# Files and editors

A terminal on a remote host is only useful if files get in and out easily.
Everything below works the same for local terminals and for terminals on an SSH
host; a host needs a current version of Splitty for it (see **Update…** in
[Remote development](remote.md#remote-screens)).

## Drop files onto a terminal

Drop files onto a terminal (or its scratchpad) to put them on that terminal's server, local or SSH host. A notice asks first and sends nothing before you choose: **Send** stores the files in Splitty's paste cache (normally `~/.cache/splitty/paste/`) and inserts their paths; **Keep in folder**, offered when the terminal's working directory is known, stores them there instead and inserts those paths. Existing files are never replaced, and filenames are sanitized (spaces and special characters become underscores). **Cancel**, or no answer within a minute, drops the request.

A larger transfer shows its progress in a notice, with **Cancel**. Cancelling removes the unfinished file and stops the remaining files; completed files stay, and no paths are inserted for a cancelled or failed batch. Temporary files are cleaned up on later uploads after 24 hours or beyond the newest 100. Up to 512 MB per file; archive folders before dropping them. Older hosts need updating to keep files in a folder.

This is how Claude Code on a host reads a PDF or a log from your computer: drop it, and the agent gets a path it can open.

## Paste screenshots

Ctrl+V (Cmd+V on macOS) or Ctrl+Shift+V with an image or copied files in the clipboard stores them on that pane's server, in `~/.cache/splitty/paste/` for 24 hours, and pastes their paths. Claude Code takes a pasted image path as the image, so screenshots work in Claude Code on a host, where its own Ctrl+V finds no clipboard. The same works in a session's scratchpad, where the path lands in the text at the cursor. Text in the clipboard pastes as before, and Ctrl+V then still reaches the program as `^V`. PNG, JPEG, GIF and WebP up to 10 MB.

## Download a file from a terminal

```sh
splitty download build/report.pdf
splitty download build/            # a folder goes as build.zip
```

Splitty shows the offer with **Save** and **Dismiss** in the windows that show this terminal. The app saves the file into your Downloads folder and then offers **Show in folder**. The command waits until the file is saved, dismissed or the offer expires after 60 seconds. A folder is packed into a zip first (in `~/.cache/splitty/download/`, removed when the command ends) with everything below it except symbolic links and special files; up to 512 MB per file or packed folder.

## Browse a folder in the desktop app

Choose **File explorer** from the arrow beside **+** in a tab group, or run *File
Explorer* from the command palette. It opens a tab in the current folder on that
terminal’s host. In the chat of an agent that is the folder in which the agent
works, such as a worktree. If the shell has yet to report a working directory, the
explorer starts at `/`. Opening a directory
path in a viewer also shows the explorer. The command `splitty open` still
sends directory arguments to the configured external editor.

- Click a folder or enter its path in the location bar. A file preview stays
  open as you browse or filter, even in another folder with a file of the
  same name. The path above the preview identifies the open file.
- Click another file or use the arrow keys to change the preview. In a narrow
  split use the list or file button to switch views. Escape closes the preview.
  Double-click a file or choose **Open in tab** to keep it in a separate tab.
- Right-click a file, a folder or the empty area for what can be done there.
  Ctrl+click (⌘+click on macOS) or Shift+click chooses several.
- **+** makes a file or a folder here, or uploads something into it. A new
  file opens for editing in a tab. **Edit** above a preview opens that file in
  the same way.
- Use the search button to filter the current list and the eye to include
  hidden names. Backspace goes to the parent folder. Alt+Left and Alt+Right
  move through history. A partial list means the scan reached a limit
  (at most 2,048 entries) or skipped unsupported names.
- In a Git repository a letter marks what differs from the last commit: **M**
  modified, **N** new, **!** a merge conflict. A dot marks folders that hold
  such files. The button with the number of changed files lists only these,
  from all subfolders and with deleted ones (**D**). There, a file opens with
  its diff.
- The line at the bottom names the branch of that folder and what the letters
  compare with. Click **since the last commit** there to have them begin where
  the branch left the main one or another branch, so that committed work is
  marked too. The choice stays with this explorer. **Review** opens the
  [review](#review-changes) of the whole branch.
- F5 refreshes the list and the marks and checks the open file at its original path. If
  the file has changed, the new content appears in place. If it disappeared
  or is unreadable, a warning marks the last loaded copy. You can still
  save it before closing the preview or selecting another file.
- **Open in terminal** starts a new terminal tab in the displayed folder on
  the same host. Navigation and previews are private to the window. Reopening
  the workspace starts at the original folder.
- **Save a copy…** saves the displayed file to a new path on this computer,
  including when viewing a file over SSH or from WSL. Choose a new name if
  the destination exists. Document previews and copies are limited to 8 MiB.
- With a current host, select an audio or video file and press **Play**
  when ready. Browsing and refreshing check the recording's size and
  version without transferring its contents. Switching tabs stops playback.
- **Download…** saves a recording or a larger folder entry up to 512 MiB.
  Choose a new local file to start. Click the progress indicator to cancel.
  A partial file is discarded if the transfer fails or the source changes.
  On older hosts, use `splitty download` in the terminal.

### Move, rename and create

Drag entries onto a folder, onto the button for the parent folder or into
another explorer of the same machine. A folder that you rest on during a drag
opens. F2 gives an entry another name. Nothing is ever replaced: an entry whose
name is taken stays where it is, and the notice says so. **Undo** in the notice
takes a move or a new name back. After that the command *Undo Move or Rename* still
does it for the last one, as long as the window is open. Run a second time, it moves
the entries again.

Drop an entry onto a terminal of the same machine to insert its path there.

The explorer deletes nothing, and it does not move between disks. Use a
terminal for both.

### Download and upload

- **Download** in the context menu saves files and whole folders to the
  download folder of your computer. Symbolic links and special files are left
  out.
- Drop files or folders from your system onto the explorer to upload them into
  the folder under the pointer. The explorer names it before you let go. Ctrl+V
  with copied files (not under X11 yet) and **Upload Files…** do the same.
- Uploaded files keep their names and permissions. If some of them are there
  already, the explorer asks once: **Replace**, **Skip** or **Keep Both**. A file
  that changes after the question is not replaced. Above 500 files or 500 MiB it
  asks before it starts.
- Drag entries out of the window into your file manager or another program to
  copy them there. For files of a host this works on Windows and macOS: they are
  read from the host once you let go. To stop that, use **Cancel** in the
  explorer. The one of the file manager waits for the next answer of the host.
- A line at the bottom shows the progress, with **Cancel**. Closing the explorer
  ends its transfers. Files above 512 MiB are not transferred.

A host needs a current Splitty for both, and for moving and renaming.

### With the command palette

*New File…*, *New Folder…*, *Rename File or Folder…*, *Download*, *Upload Files…*,
*Upload Folder…*, *Undo Move or Rename* and *Toggle Changed Files Only* do what the
buttons and the context menu do. They also work from a terminal beside the explorer. With
several explorers in view, click into the one that you mean first. None has a key at
first, and you can [give them one](keyboard.md#changing-keys). With an explorer in
focus, *Find in Pane* filters its list. The [assistant](assistant.md) can do this too.

## View files in Splitty: `splitty open`

From a Splitty terminal, `splitty open <file>` shows the file in a viewer pane, as a tab next to that terminal and in front of it:

```sh
splitty open PLAN.md              # rendered Markdown, switchable to its source
splitty open report.html          # inert preview until you trust the file or folder
splitty open src/main.rs          # source with syntax highlighting
splitty open --split build.log    # beside the terminal instead of in front of it
splitty open shots/*.png          # several pictures in one pane, one at a time
splitty open brief.pdf            # read one page at a time
splitty open --split demo.mp4     # player on Windows and macOS
splitty open take.wav             # audio with a live spectrum
```

Markdown and HTML are rendered, other text files are shown as source with line numbers and highlighting, and images as images. The viewer reads the file from the terminal's server, so a file on an SSH host is shown from that host. While the pane is visible it follows changes to the file within a couple of seconds, and running `splitty open` again for the same file brings its pane to the front instead of opening another one, so an agent can show its plan or report and update it as it goes. Nothing needs confirming, since only the file is shown. The usual file limit is 8 MiB.

**Copy text.** Drag across the text and press `Ctrl+C`. Use `Ctrl+A` to select the entire source, including lines outside the pane. On macOS use `⌘C` and `⌘A`. Tabs and blank lines are preserved. Line numbers stay out of the clipboard and remain available for comments.

**File paths.** Click the copy icon for the full path, including the current file in an image series. Click the path or press `Ctrl+L` (`⌘L` on macOS) to select it. Enter an absolute path or a path relative to the file's directory. `Tab` completes a known path on that host. `Enter` opens the file in the same tab group and `Esc` cancels. The host resolves the path. Shell variables and commands are never expanded.

**Links.** Click a link in rendered Markdown or HTML: a web address opens in your browser, a file or folder in a tab next to the document, and a heading of the same Markdown document comes to the top. A link to another file can name a heading or lines too, as in `plan.md#the-goal`, `main.rs:12` or `main.rs#L12-L20`: the file opens there, and its source has the lines chosen. On an SSH host files and `localhost` are those of the host. Point at a link to see where it leads. A file that is open already comes to the front where it is. HTML files open at their beginning.

**Edit.** **Edit** in the pane's bar turns a text file of up to 1 MiB into a field with line numbers, colors, undo and search (`Ctrl+F`). `Ctrl+S` (`⌘S` on macOS) or **Save** writes it, also on an SSH host, and **View** ends editing and shows the document again. Nothing is saved by itself, and **View** asks where something is not. Until then the pane, its tab and its row in the drawer have a mark.

- If something else changes the file meanwhile, such as an agent, your text stays as it is and the pane says so. **Discard mine** takes the file as it is now, **Save mine over it** replaces it. A save never replaces a version that you were not told of.
- Closing the pane, its Screen or Splitty asks first: **Save** writes the files and then closes, and everything stays open if one cannot be written. If a command closes the pane, or its Screen goes to another window, your text is back as soon as you open the file again. It is only in memory, so it ends with Splitty.
- The file keeps its line ends, its permissions and its place behind a link. Files that are not UTF-8 or have a line of more than 20,000 bytes are only shown.
- The host needs a current Splitty. Without it there is no **Edit**.

**Find.** Press `Ctrl+F` (`⌘F` on macOS). Static documents show matches in their source, including Markdown links. Use `Enter` and `Shift+Enter` to move between matches and `Esc` to return. Running HTML and web pages use the system engine's own find service where available.

**PDF.** Use the page arrows beside the path. The preview renders the page as an image. Forms, scripts and text search are unavailable.

**Recordings.** Windows and macOS use their embedded web engine. In both the explorer and a file tab, playback starts only when you choose **Play**. The player fetches sections as it buffers or seeks. Changing tabs stops playback. MP4, M4V, MOV, WebM, OGV, MP3, M4A, AAC, WAV, FLAC, Ogg and Opus are recognized. Codec support depends on the system. With an older host, use **Open in tab**. Those hosts limit recordings to 96 MiB or 8 MiB and can send an initial chunk when opening the tab. Linux shows a notice because the desktop has no embedded web engine there.

To read beside the terminal, drag the tab to one of its sides or use `--split`. Further files from this terminal then open there as tabs too. A file does not cover what you are doing: while you type, and while another terminal or a document that waits for your review is in front, it waits behind, and its tab has a dot. Closing a file brings its terminal back to the front, or the folder or document that you opened it from.

**An image** is fitted into its pane. Click it to open it over the window: the wheel zooms at the pointer, dragging moves the image, a click switches between the whole image and its details, and `Esc` closes it. `+`, `-` and `0` work as well. The large image follows changes to its file too.

**HTML trust.** HTML opens without JavaScript or local resources. Choose **Trust…** and check the host and path. Only trust files and folders whose contents you control. A trusted document can run JavaScript from the file and its local libraries and see its embedded resources. Network access stays blocked.

- **Trust file** covers just this HTML file. It can load resources from its own directory and subdirectories.
- **Trust folder** covers all HTML files and resources under the selected folder. For `reports/page.html` referencing `../images/chart.png`, use **Parent folder** to choose their common directory. The filesystem root is unavailable.
- The choice covers future edits and new files in scope in this window until disconnection or window close. Choose **Trusted** and **Revoke** to stop affected scripts and clear the resources across the window. An older service without support for file verification provides only the inert preview.

**Local resources.** Splitty uses static relative paths on the document's host. It supports PNG, JPEG, GIF and WebP in `<img src>`. On Windows and macOS the running page can also use local JS and MJS files in `<script src>`, CSS in `<link rel="stylesheet">`, and raster images and WOFF, WOFF2, TTF and OTF fonts in CSS `url()`. A linked stylesheet resolves those paths from its own directory. Inline code and data URLs work in the running page. Dynamic file requests, nested imports and network URLs do not load. On Linux the rendered preview can display trusted local images and runs no scripts.

Splitty skips symbolic links, absolute paths and paths leaving the granted tree. A linked HTML file stays inert. One page may use 128 files, 8 MiB each and 32 MiB together. With an older Splitty on the document's host the limits are 32 files, 2 MiB each and 4 MiB together. The button reads **Trusted · 2 missing** when files are missing; choose it to see which ones and why. Revoke and grant again to refresh resources that changed without an edit to the HTML.

A page with a content security policy of its own needs `'self'` in it for local files, for example `img-src 'self'`.

**Running HTML.** A verified trusted document starts when its pane is in sight, keeps the keyboard where you left it and follows changes to its file while keeping its scroll position. Its links do nothing. What it stores is gone when it stops.

**Stop scripts** in the pane's bar shows the rendered text instead, **Run scripts** starts the document again, and **Source** shows its text. At most eight documents run by themselves in a window; the one that you have not looked at for longest stops for the next one and starts from its beginning when you come back. To run a document only when you ask for it, turn off **Auto-run trusted HTML files** in the Workspace section of the Settings. On Windows this needs the [WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/), version 144 or later, which Windows 11 and current versions of Windows 10 include and keep up to date.

**A file that an agent names in its chat** opens with a click, in the same place and also from an SSH host. File names in code font, such as `docs/plan.md`, have the color of a link; a name without a leading `/` counts from the folder in which the agent works. With a line in the name, as in `docs/plan.md:12` or `src/main.rs:12-20`, the file opens there.

**A terminal selection** opens the same way: select text in a terminal, for example a long answer of an agent, right-click and choose **Open Selection in Viewer**. The pane keeps the selected text, on a daemon also through a restart; processes in panes cannot read it through `splitty`.

A viewer pane splits, stacks, floats and moves like a terminal. Splitting it opens a terminal in the file's folder.

Several pictures share one pane: the arrows in its bar and the Left and Right keys lead from one to the next, also in the large view that a click on the picture opens. It takes up to 100 PNG, JPEG, GIF, WebP and SVG files.

A right-click on a picture saves it on the computer in front of you or copies it.
In a picture over the whole window `Ctrl+S` and `Ctrl+C` (`⌘S`, `⌘C`) do that.
On Linux every picture, and elsewhere an SVG, can only be saved.

## Show a web page in a pane

On Windows and macOS a pane can show a web page, above all the running application of your development server:

```sh
splitty open http://localhost:5173
splitty open localhost:5173/admin
splitty open https://example.com/docs
```

Or right-click a link in a terminal and choose **Open Link in Pane**, right-click an answer of an agent that names a web address, choose the globe beside a port of the host you are looking at, or type or paste an address in the command palette. The page opens as a tab in front of its terminal; drag it to a side to have both in view.

It is the page itself, loaded from its server, so its hot reload works as in a browser. When the server does not listen yet, or restarts, the pane says so and shows the page as soon as it answers. The pane's bar goes back and forward, loads the page again, takes another address and opens the page in your browser.

**On an SSH host** `localhost` means that host. The pane forwards the port by itself, also when you follow a link to another port of the host. A page that a program on a host opens is loaded only after you choose **Open page**: it runs on your computer and can reach what your browser can. That holds for the port until you stop forwarding it or close the app. The same question comes when a page goes to another port by itself, on macOS also after a click. For a page on the web that a program on a host opens the pane asks once for each server until you close the app. When you stop forwarding a port, the pages that came through it end. One thing works only where the port has the same number on your computer, which Splitty tries first: requests that a page makes to *another* port of `localhost` by itself, for example to an API.

The page gets nothing of Splitty: no files except those that you pick for it, no terminals, no camera, microphone, location or notifications. Links that ask for a window open in your browser, and files are not saved. Logins last, in a store of its own for each host, and are not those of your browser. On Windows the browser's developer tools are in the page's context menu; on macOS use those of Safari. A page's `alert`, `confirm` and `prompt` do not appear on macOS, and a file input opens no dialog there.

On Linux the pane shows the address and opens it in your browser.

## Changes since the last commit

A file in a Git repository shows what you have not committed yet, whether or
not it is staged. In the source, a green bar marks added lines, a blue one
changed lines, and a red dash the place of removed ones. Click a mark to see
what was there before.

**Diff** beside **Source** shows the changes of this file alone, unified or
side by side. In a file's own tab, click a line number there to comment on that
line of the file. The marks follow edits and commits within a few seconds. A
renamed file counts as deleted and new, and ignored files have no marks. Hosts
need a current Splitty daemon and Git.

In the explorer the marks of a file begin where those of its list do, which can be
the start of the branch.

## Review changes

Open a unified diff or a Git patch like any other file with `splitty open fix.diff` or
`splitty open fix.patch`. Use `splitty review fix.patch` to wait for a verdict.
The paths in the patch are labels. Splitty never applies the patch or reads the files it names.

In a Git working tree choose **Review Changes** in the terminal menu or the command palette. On a
branch it shows everything since the branch left the main one: its commits, what is not committed,
and new files. On the main branch itself it shows everything since the last commit. The same and
other comparisons open with these commands.

| Command | Comparison |
| --- | --- |
| `splitty diff --branch` | Everything since this branch left the main branch |
| `splitty diff --branch develop` | Everything since it left `develop` |
| `splitty diff` | Unstaged changes |
| `splitty diff --staged` | Staged changes against HEAD |
| `splitty diff HEAD~1` | Working tree against a commit |

The bar of the review of a branch names the branch and what it is compared with, such as **since
main**. Click that to compare with another branch, to see only what is not committed, or to open the
review of another worktree of the repository in a tab of its own. Your comments stay. *Compare with
Branch or Worktree…* in the command palette does the same. From a terminal, a file or the chat of an
agent it opens the review, and in an explorer it changes what the marks are about. Above the list of
files stands how many commits the branch has and how far the other one has gone on. Those later
changes are not in the review. When your local `main` has everything already, the review says so
and offers `origin/main`.

Tick off a file once you have seen it. The tick goes when the changes of that file change, so after
the agent's next round you see where to look again. Ticks belong to the window and go with the tab.

Add `--split` to place the viewer beside the terminal. **Refresh** reads Git again.
With `--branch` new files come with their content, otherwise only with their names. A
file with more than 2 MiB of changes is named without them, and so are files that
no longer fit into the 8 MiB and 200,000 lines of a comparison. The line above the
files says how many those are, and how many folders cannot be read, such as the data
of a container. Git must be installed on the terminal's machine.
The viewer compares a private copy of the index (up to 64 MiB). It shows changes to
submodule commits and skips edits inside submodules. Repository ignore files and
`.git/info/exclude` apply. Global excludes, configured filters and config includes are skipped.

Select a file, switch between **Side by side** and **Unified**, or use **Source** to
see the full patch including mail headers. Click an old or new line number to comment.
Shift-click extends the selection along consecutive lines on that side. The review
covers all files and names the file, side and line for each such comment.

## Review a document

**Comments** in the viewer pane's bar opens its annotation panel. Select a passage, rendered or as source, and write a remark or a question in the panel; **Suggest change** adds a replacement for the passage (empty it to suggest deleting the passage), and **Comment only** takes it away again. `Ctrl+Enter` (`Cmd+Enter` on macOS) saves. Without a selection, the comment is a general comment on the whole document. An HTML page that runs is covered by its rendered text meanwhile; **Show page** leads back to it as you left it. If the words that you select occur more than once in the HTML file, select a few more. In a large file, or one that Splitty cannot match with its rendered text word for word, choose the lines under **Source** instead.

The panel lists each annotation with its number, its lines and its thread of replies, the open ones first and the resolved ones after them. Choosing an entry, or a marked passage in the document, selects its thread. When the file changes, annotations find their passage again by its text; a reworded passage is marked as changed where it most likely is now, and one that is gone stays in the list, marked as not found. **Move to selection** gives an annotation the passage selected in the document. **Resolve** keeps an annotation with its thread but leaves it out of reviews and marks; **Reopen** brings it back. **Hide marks** hides the marks in the document, except for the annotation chosen in the list; **Mark resolved too** marks the resolved ones as well. Both change only what this window shows. Annotations are kept with the pane, also on a daemon through a restart.

**Copy review** copies the review as Markdown. **Send to terminal** pastes it into the terminal the document was opened from, without Enter, so you can read it and add to it before submitting. **Send to…** lists the other ways for each terminal of the screen: pasted into it, as a file whose path is inserted at its prompt, or into its scratchpad. The review is Markdown: the document's path, then each annotation with its number and lines, the quoted passage, your remark, a suggested replacement and the replies of its thread, and a last line naming the command an agent replies with. It holds what you have not sent yet: new and edited annotations, and threads with a new reply of yours. Sending keeps the annotations and marks what the review held as sent; copying marks nothing.

An agent in a pane of the same screen reads what you sent and replies in a thread:

```sh
splitty comments PLAN.md                  # the sent annotations of PLAN.md with their threads
splitty comments reply PLAN.md 2 'Switched to on-demand computation.'
```

The reply appears in the thread as plain text, with the title of the agent's pane; answer it in the thread and send again. `splitty comments` shows an agent only what you sent, and an agent adds nothing but replies. That keeps drafts out of an agent's context; it is no boundary against your own programs, which can still read the workspace file, close the pane or type into a terminal. `splitty comments` lists the open annotations, `--all` the resolved ones as well, and `--json` prints the server's answer. An agent names the document by its path or by the viewer pane's ID, which the review's last line uses; a terminal selection shown in a viewer has only the ID.

An agent can also wait for your verdict on a file, or on a text it pipes in:

```sh
splitty review PLAN.md
splitty review --text --title Plan < plan.md
```

The pane's bar then reads **Review waiting**, and its annotation panel starts with `<title> waits for your review` and two verdicts:

- **Approve** lets the command go on with status 0. Comments not yet sent go along as notes, and the command prints them as a review; with none it prints nothing.
- **Request changes** answers with the review, which the command prints, and ends it with status 3. It also works without any comment, as a plain rejection.

Where the document covers the terminal that asked, your answer brings that terminal back to the front. A general comment written before the verdict goes along with the answer. The review starts with its verdict (`Verdict: approved` or `Verdict: changes requested`) and lists the general comments before the comments on passages; it notes when the file changed while the command waited. The answered annotations are marked as sent. `--json` prints the outcome as JSON with the same status. Closing the pane first ends the command with status 1. A text piped in is rendered as Markdown, or shown as plain text with `--format text`. Piped in again from the same pane with the same title, it replaces the text of its viewer pane, which keeps its annotations; while a command still waits for that pane, a second one fails and changes nothing. Two commands started at once cannot take each other's answer: the one whose text the other replaced before it waited fails.

### Plans of Claude Code

As a hook of Claude Code, `splitty review` takes over the approval of a plan when Claude Code leaves plan mode. Add this to Claude Code's settings (`~/.claude/settings.json`, or `.claude/settings.json` of a project):

```json
{
  "hooks": {
    "PermissionRequest": [
      {
        "matcher": "ExitPlanMode",
        "hooks": [
          { "type": "command", "command": "splitty review --hook claude-code", "timeout": 86400 }
        ]
      }
    ]
  }
}
```

When Claude Code in a Splitty terminal asks to approve its plan, the plan opens in a viewer pane as `splitty open` opens a file, titled `Plan`, instead of Claude Code's own dialog:

- **Approve** leaves plan mode. Comments not yet sent go along as notes: Claude Code gets the plan followed by a rule and the review.
- **Request changes** keeps Claude Code in plan mode with the review as the reason; its next plan replaces the text of the same pane, which keeps the annotations and their threads.

Wherever the hook cannot review, it decides nothing, and Claude Code shows its own dialog: outside a Splitty terminal, for another event or tool, when the server is too old, when the pane is closed before an answer or the connection ends. The hook never approves on its own. The `timeout`, in seconds, is how long Claude Code waits for your verdict before it falls back to its dialog. `PreToolUse` works as the event as well; it runs on every call of the tool, also where Claude Code's permission mode would not ask. The plan is taken from the tool's input, or from the plan file it names.

Terminal selections opened in a viewer can be annotated the same way, for example to answer a long reply of an agent point by point.

## Open files in your editor: `splitty open --editor`

From a Splitty terminal, open folders, or files with `--editor` or `--with`, in VS Code or Zed on your computer:

```sh
splitty open                      # current directory
splitty open ../another-project
splitty open --editor src/main.rs
splitty open --with zed .
```

Confirm the request with **Open** in the notice that appears; it expires after at most 30 seconds. For remote screens, the path stays on the SSH host and your local editor connects there. If the same terminal is attached in several capable clients, detach the others before retrying. Old host versions need updating.

The `editors` settings in `config.toml` choose the editor: file and folder defaults (`vscode` initially), extension rules and project rules. The two defaults are also under Settings → Workspace, as **Editor for files** and **Editor for folders**; edit `config.toml` for the rules. Project connections are `local` or `host:<exact SSH target>`, for example `host:me@192.0.2.10`; paths are absolute directories on that connection. Selection order is `--with`, the longest matching project directory, extension, then file/folder default. Every request still asks for confirmation. Settings belong to the local hub.

Install the selected editor locally; VS Code needs Remote - SSH or its WSL extension as applicable. Zed handoff for local WSL paths is unavailable. SSH targets with explicit ports/IPv6 need an alias in the local editor's SSH config. Files containing colons cannot be handed off unambiguously. Only existing regular files and folders are supported; no downloads or arbitrary app commands run. CLI success means the handoff was dispatched, not that the editor connected.

## Open the current folder: the terminal's context menu

Right-click a terminal and choose **Open Folder in → VS Code / Zed**. This works for local and remote terminals, in the app. Splitty uses that terminal's current directory and, for remote terminals, its owning SSH target. Without a known working directory, Splitty says so instead of opening anything. Install the chosen editor locally and allow the system's prompt to open it; handing off the request does not confirm that the editor opened or connected. VS Code remote folders need [Remote - SSH](https://code.visualstudio.com/docs/remote/ssh); [Zed has built-in SSH support](https://zed.dev/docs/remote-development). Windows editors use SSH configuration separate from WSL. For explicit SSH ports or IPv6 literals, configure the same SSH alias locally and in Splitty, then reconnect using it. VS Code also needs aliases to contain a non-hex character.

Local WSL folders open through the server's distribution in VS Code (requires its WSL extension). Zed’s URL handler cannot open a WSL connection yet, so that entry is disabled with guidance to use Zed’s Remote Projects.

**SFTP:** in a remote terminal's menu, **Open Folder in → SFTP Client** opens its folder as `sftp://user@host:port/path/` in whatever opens `sftp:` links on this computer: [WinSCP](https://winscp.net) or [Cyberduck](https://cyberduck.io) on Windows, Cyberduck on macOS, the file manager on Linux. Ports and IPv6 addresses go into the link as they are. An SSH alias stays an alias, so the client has to resolve it itself, which clients that read the SSH configuration do (on Windows the Windows one, not WSL's); otherwise connect Splitty to `user@host`. Splitty only hands the link over and cannot tell whether a client opened it.

**Copy SSH Path** in a remote terminal's menu copies its folder as `user@host:/path` (or `ssh://user@host:port/path`), the form `scp`, `rsync` and `sshfs` take; an SSH alias stays an alias.
