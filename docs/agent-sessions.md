# Agent sessions

On Linux, macOS or Windows with WSL, start an agent as usual in an attached local terminal.
When Splitty recognizes it, a strip above the terminal shows the agent name,
available status and a **Terminal / Chat** switch. Select **Chat** to view
the conversation or choose a session. Regular shell tabs stay free of chat icons.
Use the keyboard shortcut to open the picker when the strip is absent.

The same session keeps its draft. These shortcuts work even with the drawer
collapsed. Rebind them in **Settings → Keyboard**.

| Action | macOS | Linux and Windows |
| --- | --- | --- |
| Toggle Terminal and Chat in the focused pane | **⇧⌘A** | **Alt+Shift+A** |
| Open this window’s Agents overview | **⌥⌘A** | **Alt+A** |

The original terminal stays alive. **Terminal** returns to the same pane,
including output produced while reading. No launcher or agent hooks are
required. Chat focuses its input when the selected pane is ready.
Returning to a verified conversation preserves its recent page, scroll position
and expanded items while the host checks the session again. Sending stays
disabled until the check finishes. A different thread gets its own view.
On older hosts Splitty keeps a live subscription where suspending would
lose the link or leave the result of a wake uncertain.

## SSH screens

Open a Linux host through **Hosts** with a current Splitty service and
host bridge. The host supplies its own detected agents, history and launchers.
The remote menu offers normal launches. Each link belongs to the current
connection. After disconnecting, verify the conversation again before sending.
A Mac desktop can use this bridge to a Linux host. Older services and remote macOS hosts keep their regular terminal behavior. Typing
`ssh` in a local shell provides no separate Splitty host connection.

On Windows the adapter runs inside the WSL distribution selected at startup.
Install agents there. A separate private pipe connects the desktop to the
bundled adapter. There is no daemon to configure. A manually selected older
backend may lack this adapter. If the connection fails, use **Terminal**.
Check the native conversation before manually retrying an unconfirmed send.
Restart the desktop to establish a new adapter connection.

## Start in Chat

Open the arrow next to **+** in a supported terminal group. Choose Claude Code,
Codex or Antigravity under **Agents**. Splitty starts the installed CLI in
a new terminal tab and opens Chat on attachment. Select **Terminal** for
sign-in, workspace trust, interactive prompts or live output. If Splitty
cannot verify the session, Chat continues checking while you work.

- **Claude Code** can accept a first prompt in Chat once its inbox is ready,
  even before the transcript exists.
- **Codex** can identify a saved thread automatically. If it is missing, use
  `/rename` or send the first prompt in Terminal. In the CLI, open `/status`
  and look under **Session**. Search for that ID in Chat and confirm **Link**.
  A matching folder or recent timestamp alone cannot identify your tab.
- **Antigravity** can report a session before it writes a transcript.
  Renaming a session alone may leave it empty. Send messages in Terminal.
  Chat follows the transcript as soon as the CLI makes it available.

Each service checks absolute PATH entries and then `~/.local/bin` at first use.
On macOS it also checks `/opt/homebrew/bin` and `/usr/local/bin`, so apps
opened from Finder can discover Homebrew installations. Restart the service
to pick up a new installation. Shell aliases and
startup files are not evaluated. The agent runs as the terminal's root
process, so quitting it ends that terminal session. The usual **+** still
opens a shell. Existing services without launcher support show shells only.

For a **single local expert launch**, hold **Alt+Shift** (**⌥⇧** on a Mac) while clicking an agent.
Release the keys and choose **Start once** in the warning. Escape cancels.
Enter cannot confirm. The launching window marks this tab **YOLO**. This
is a reminder of the requested launch mode, not a live permission probe.
Use only in an isolated environment. [Codex](https://developers.openai.com/codex/cli/reference/)
bypasses approvals and sandboxing. [Claude Code](https://code.claude.com/docs/en/cli-reference)
and [Antigravity](https://antigravity.google/docs/cli/reference/) skip
permission prompts. An ordinary launch leaves each CLI's own settings in
effect. Splitty never saves the bypass as a default or a restore command.

## Finding agent terminals

Open **Agents** above **Hosts** to find agents in attached tabs of this window,
including hidden tabs and other screens. No prior chat visit is necessary.
Each provider has a shared status subscription per host for terminals with
shell identity or explicit links. A slow provider only delays its own rows.
Foreground CLI detection also checks the owning process group periodically. When sessions are waiting, the count
shows those waits. Message previews are requested for linked sessions only
while the menu is open. The preview budget covers up to 24 readable sessions
per refresh and can expire before all rows have text.

**Needs you** opens the terminal for permission or input. Other linked
sessions open their chat. The terminal icon always selects the original tab.
**Terminal only** means a foreground process name suggests a supported CLI.
This shortcut opens just the terminal. Use **Chat** on that tab to link the
native session. Process names can be misleading or hidden by wrappers.
Detached processes and terminals without a shell PID can be missing from the
list. Splitty drops a manual choice tied to a recognized foreground program
when that program changes. Choices made without a recognized program have
no such guard. Check the address before relying on a manual link.

## Linking a session

| Agent | Association | Native input when available |
| --- | --- | --- |
| Claude Code | Foreground owner, or a verified background attachment on Linux | Inbox |
| Codex | Live resume ID, preview or explicit choice | Queue |
| Antigravity | Verified Linux presence lock or manual selection on macOS | Read only |
| OpenCode | Preview a unique match or choose a session | Queue |

**Claude Code** works with a new conversation, `--continue` and `--resume`.
On a Mac, Splitty uses Claude’s live list and checks the foreground process of
the terminal. Use Terminal for background attachments on macOS.

On Linux, including WSL and compatible SSH hosts, use `claude attach <id>` with the eight-character ID
from Claude. Splitty checks the live attachment and its worker again on
send. The `claude agents` chooser can be associated when a single live
attachment and a single watched worker agree. When several chooser clients
are open, use the direct ID form. Attaching by name, missing native records
or a version with different attachment metadata can leave Chat unlinked.
Return to Terminal for the agent list or to detach.

**Codex** can follow `codex resume` and `/resume` in a newly opened
Splitty terminal when the CLI reports its saved thread and the same host's
agent service sees it loaded. A new conversation can take until the first
turn finishes. After upgrading, old retained terminals keep their original
environment. Open a fresh tab for automatic resume detection. Older clients
without a resume report can still show the switch and use a manual link
when the Codex app server provides the thread.
Some launch options including `--remote`, configuration overrides and YOLO,
as well as SSH environment variables, can suppress Codex's resume notice.
If it is missing, copy the ID from `/status` → Session and paste it into
search. An exact tab title can bring one candidate to the top of the list.
Check the ID before linking. The chosen destination stays pinned across view
changes. A verified switch or clear takes precedence. If the CLI changes
threads silently, use **Change** to select the new target before sending or
applying settings. Updating a daemon alone cannot supply a missing report.

**Preview** requires an eligible Codex or OpenCode conversation in the
foreground program's working directory. For Codex, a single thread created
near the CLI launch can narrow a list with several matches. The view briefly
waits for registration before suggesting an older conversation. Another
terminal can share that directory and start at a similar time. Check the displayed address, then choose **Link session**
or **Link & send** with the first draft. Enter alone keeps the draft in a
preview. **Change session** returns to the picker. Preview alone never
establishes an Agents menu link.

Check the address in the session details before sending. **Pinned manually** means the link is a
choice, without proof of which process is in the pane. A shared directory,
similar titles and service PIDs cannot establish that link. An older Splitty
service without a shell PID also requires selection. Use **Change** to pick
another session. Codex title-generation threads are excluded when identified by the server. Unsent drafts stay in memory with their respective session
addresses. A replaced terminal or connection discards the panel and its drafts.
While the agent view is open, clipboard actions from the command palette or
forwarded pane commands cannot paste into the hidden terminal.
While a chat is open, following a different Claude conversation in the same
process requires a current registration, attachment or native continuation
record. Reopening Chat checks the foreground process again.

## Reading and sending

The chat follows native conversation order and shows local days and times
when the agent supplies timestamps. Open **Prompts** for recent prompts,
newest first, or search for a phrase. **In chat** jumps to the message in
context. Use the arrows above the composer or Alt+Up and Alt+Down to step
between prompts in the recent page. From the end, Alt+Up selects the newest
prompt. A brief highlight and the position help locate the selection.
**Latest** returns to the end and resumes following updates. It is disabled at
the bottom. Long messages show an ellipsis and an expansion control where
the preview ends. **Copy** takes the full message even in a shortened preview.
Drag across text and use Ctrl+C or right-click to copy a passage. The context
menu also offers the complete message. Formatted responses include tables.
Links and image references in Markdown stay inert. Drag the scrollbar to read
older messages. In chat and the text and Markdown viewers, middle-click a
scrollable area and move away from the marker to scroll. Moving further
increases the speed. Click again or press Escape to stop.

The user's avatar marks prompts on the right. A moving indicator means a
turn is in progress. A blocking wait reported by Claude Code or Codex gets
a separate clock. Claude can finish its main reply while a background shell
or subagent continues. Splitty shows that distinction when the current
transcript and background observations agree. Idle parents stay idle.
The composer reports whether a message can enter an inbox or queue during a
turn. Delivery can precede processing. Claude's
automatic context recaps are excluded from prompts. Paired paste markers are
hidden in the displayed Claude prompt.

### Goals and commands

Codex can report an active goal directly. Claude Code supplies goal events
in the transcript. The transcript label reflects the latest observed event
and can miss pauses or older goals. An absent indicator is inconclusive.
Splitty does not display goal contents.

Type `/` at the start of the draft to search commands and skills by name or
description. Codex also accepts `$` for skill suggestions. Use the arrow keys
and Tab or Enter, or click a suggestion to edit it. Escape dismisses the list.
For an automatically linked terminal, **Copy & open** copies a single line
and switches to Terminal. Check the prompt and paste it there to run it.
Pressing Enter in Chat never runs a suggested command. Commands cannot
include image attachments.

Built-in suggestions cover common commands and can vary by CLI version.
An automatically verified link also allows skill discovery on the session
host. Splitty prefers enabled skills from the Codex service when available.
File discovery reads bounded metadata from supported user and project
directories. Symlinks, unsafe permissions and an unavailable working directory
can limit discovery. For a manually linked Codex thread the native service
can still supply enabled skills. A manual link can copy a command without
switching views. Check the terminal before pasting. A preview has no control
destination. Type a space after `/model` or `/effort` for available argument
hints. Command suggestions edit the draft and never apply settings.

### Images

Claude image numbers appear on their associated thumbnails when the transcript
provides a one-to-one mapping. Separate native image-path metadata adds no
prompt. A path in plain text is never loaded as an image. SSH uses smaller
previews to leave room for conversation text.

Paste a screenshot with **Ctrl+V**, drop image files on the composer or use
**Image**. Click a preview to enlarge it, or remove it before sending.
PNG, JPEG and WebP files are supported. Windows clipboard bitmaps are
converted to PNG. Up to four images and 10 MiB fit in a draft. The pane
keeps at most twelve staged images and 30 MiB of staged files across drafts.
An image can be sent without text.

Sending stores copies on the machine running the agent, including WSL
or the connected SSH host. The agent receives their paths in the message.
Reading them requires a compatible tool and may need approval in Terminal.
Use the terminal for native multimodal input or a read-only conversation.
Stored copies follow normal paste cache cleanup, even if delivery fails after
storage. Changing the destination or editing during upload cancels the send.
Check history before manually retrying an uncertain send.

The pane keeps up to twelve recently sent previews in memory. Reopening a
session can show paths for those messages. Claude Code and Codex can also
supply native input images, generated results and tool images. OpenCode can
supply inline image data. Chat never follows paths or URLs in text. A typed
Codex clipboard PNG can be previewed while the private file still exists.
Missing files, opaque IDs and unsupported images may leave placeholders.
Native previews are limited to eight images per page with up to 8 MiB per
source and 4 MiB total thumbnail data. Larger groups use smaller previews.

Tool groups summarize recent commands or paths. Expand a group and select
a call to inspect available input, output, errors and exit status. Copy buttons
include the full retained field. The adapter marks truncated details.
Antigravity may supply only arguments. Native turn
IDs take precedence. Chronological placement alone does not establish a
causal link. Unplaced activity follows the conversation. Expand **Activity**
above the composer for the full address, recent receipts, usage and the
current observations for this conversation.

## Activity and settings

Open the model control beside the send button. For a live Codex thread on a
capable host, choose a model and a supported reasoning level, then **Apply**.
The control uses the experimental Codex app-server interface tested with CLI
0.179.0. It affects subsequent turns in this thread. The current turn and
global defaults stay unchanged. If confirmation is lost, check `/status`
before trying again. A manual pin directs changes to that exact address.

With other agents or older helpers the control prepares CLI commands for
the clipboard. Verify the destination and paste in Terminal. Available aliases
and effort levels vary by installed CLI and model. The activity panel shows
what the transcript reported for the last turn.

Subagents follow native parent links, including nested delegations. A fork,
a tool name or a mention in a reply cannot establish this relationship.
Working and waiting counts exclude stale, cached and unknown states.
Claude Code child status comes from transcripts and can lag the terminal.
Antigravity can expose a relationship even when the execution state is unknown.
The list shows up to 100 children, with waiting and working agents first.

For automatically linked Claude Code and Antigravity sessions the host samples
up to 128 current child processes, including helpers. Process names come from
the kernel. Start times, memory and cumulative CPU seconds describe each
process individually. A completed Bash tool call may have launched a background
shell. On Linux, Splitty groups Claude processes with the same session-scoped task output
stream into a single observed shell and adds a recent task description when
available. Closed streams, short-lived or reparented jobs can escape observation.
Use the terminal for the agent's complete task manager.

Shared services such as Codex and OpenCode have no verified per-thread process
tree. Activity can show up to twelve recent native command records on the
current page. Antigravity may report a command without its final result.

Model, effort, mode, sandbox and token figures are last observations where
available. Last input includes Claude cache reads and writes. A model window
is shown only when reported. This does not measure remaining context, account
quota or a future turn's settings. A native command button copies a fixed
command and returns to the automatically linked terminal. Check the prompt,
paste and run it there. Splitty never submits it or answers permission requests.
Commands depend on the installed CLI version.

A tool without an observed result may have finished already.
A message role alone cannot establish authorship.

Live, transcript, cached and unknown describe status evidence. Stale means
the last observation could not be refreshed. Waiting time starts when the
view observes the wait. Return to the terminal for token streaming, questions,
permissions and interrupts. Native histories can lag behind the terminal.

In a linked chat press Enter to send, Shift+Enter for a line break, or use
the up arrow. A local bubble shows the attempt immediately. Acceptance can
precede native history. Splitty matches by message or receipt identity, so
identical prompts remain separate. A newer draft survives a failed send.
After an error the same draft requires a deliberate click to retry.
Sending uses the selected address and agentctl's external sender envelope.
A native inbox or queue can accept a request before the agent reads it.
The receipt shows transport, queue evidence, history, turn attribution and
outcome. Shared or ambiguous turns cannot establish an exclusive reply.
If delivery is uncertain, Splitty keeps the draft. Check the terminal in
that case or after an invalid history cursor before manually sending anything
again. Splitty never resubmits automatically.

Each agent host writes text-free receipts under
`$XDG_STATE_HOME/splitty/agent-receipts` (default
`~/.local/state/splitty/agent-receipts`). They contain session identifiers,
timestamps and opaque cursors. The three newest attempts per address are
inspected when viewing the session. Removing these files while the app is
closed removes local tracking. It has no effect on native delivery or history.
