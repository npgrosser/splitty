# Agent sessions

Start Claude Code, Codex, Antigravity or OpenCode in any terminal, the way you
always do. A strip above the terminal then offers **Terminal** and **Chat**.
Chat shows the same agent as a conversation. It is a second view of this
terminal, so both always belong together. Nothing has to be set up, and your
agents' settings stay as they are.

| Action | macOS | Linux and Windows |
| --- | --- | --- |
| Switch between Terminal and Chat in the focused pane | **⇧⌘A** | **Alt+Shift+A** |
| Open the Agents overview of this window | **⌥⌘A** | **Alt+A** |

Rebind both in **Settings → Keyboard**.

## Sending

Splitty types your message into the agent's input line in this terminal and
presses Enter. The conversation on the terminal's screen receives it, whatever
history the chat displays at that moment.

- **Enter** sends, **Shift+Enter** starts a new line, and the button turns into
  **Stop** while the agent works. A message that cannot go out yet waits in the
  chat and says so. **Edit** below it takes it back into the composer.
- A message to a working agent waits there for its turn, as in the terminal.
- Commands work the same way. Type `/` for commands and skills, or `$` for
  Codex skills. Choosing a suggestion only edits the text. Sending `/model`
  opens the agent's own picker inside the chat.
- A message that begins with `!` runs as a shell command, and the composer says
  so. The output of Antigravity and OpenCode is in the terminal only.
- Text that you left unsent in the terminal is put aside first. Claude Code
  brings it back after the next message, Codex keeps it in its history (**↑**).
  Other agents have no such key, so Splitty sends nothing and tells you.
  You can send the same words as a dim suggestion. If the program gives
  no way to tell its hint from a draft, check the line in the terminal
  before continuing.
- Nothing is typed while the terminal shows something other than the input
  line. If a message comes back to the composer, check the terminal and the
  history before sending it again. **Hide terminal** closes the check. When
  delivery is uncertain, only a click on the arrow can resend the message.
  If the history confirms it shortly after Enter, Splitty can clear the
  returned text. Later edits and pictures stay in the composer.
- Splitty presses Enter once. If a completion menu took it, check the
  command in the terminal before pressing Enter there.

Paste a screenshot with **Ctrl+V**, drop image files on the composer or use
**Image**. PNG, JPEG and WebP are supported, up to four images and 10 MiB per
message, with or without text. Splitty stores copies on the machine that runs
the agent. The message is in the chat at once and says **Sending…** until they
are there. If they cannot be stored, it returns to the composer. Claude Code and Codex receive them as attachments, other agents as
paths in the message.

An image goes where the cursor is. `[Image #1]` marks its place in the text and
can be moved like any word. Delete the mark and the image is gone too; undo
brings both back. An image that never had a mark goes in front of the text.
Claude Code and Codex receive an attachment there, Antigravity and OpenCode the
path of the stored file.

## Questions, pickers and sessions

Codex can queue questions while it keeps working. Click **Open question**
in the chat to open the question in Codex. The button sends the offered
shortcut once. You can keep editing your draft while you wait. Sending
stays off until the screen changes. If the question does not appear,
check the terminal or click **Stop waiting** to resume sending. Neither
action sends your draft. In the terminal, use **Shift+Left** when Codex
offers it.

When Codex records your answer, chat shows the answer alone. For several
questions it pairs each question with your answer. Copy and search use that
text too. The original conversation in Codex stays intact.

When the agent asks for approval, has a question or shows a picker, the live
terminal appears inside the chat. Answer there. The composer returns
afterwards. If you were writing when the question appeared, your words stay in
the composer and never answer it. What you enter just after a question has ended
goes into the composer too, and nothing is sent.

If Splitty loses sight of the input line without recognizing a dialog,
**Back to chat** lets you read and draft. Use **Show terminal** to see
what the program is doing. Sending becomes available again when the
input line returns.

**Sessions** opens the agent's own list: the session list of Claude Code and
Codex, or `/resume` elsewhere. Pick or start a session there and the chat
follows. It also follows `/resume`, `/new`, `/clear`, `claude attach` and
sessions that you move to the background.

## Which conversation the chat shows

Splitty compares what the agent records about its sessions with what the
terminal reports: its title, its status, its size and, if these leave a doubt,
its visible text. Several terminals with `claude agents` or `claude attach`
are told apart this way.

If Splitty cannot tell, the chat says so and lists recent conversations. **Show
history** only picks what you read. Messages go to the terminal either way.

A message appears in the history when the agent records it. While the agent
works, a message can wait for its turn. If it has no record after a minute and
the agent has finished, for example because Splitty cannot tell which
conversation this is, the message says that the history has not confirmed it. The
terminal shows whether it has arrived. The chat keeps up to 32 messages without
a record.

## Answers while they are written

The chat shows an answer of Claude Code, Codex and OpenCode while it is written.
From Claude Code the text comes line by line. Antigravity has no interface for
it, so its answers appear block by block, when each is complete. "…" at the top
of a growing answer means that Splitty joined later and lacks the beginning.
When the agent records the answer, it takes the place of the growing text.

Codex and OpenCode offer the text themselves. Claude Code (2.1.280 or later)
hands it over through a small plugin that comes with Splitty:

- Splitty's terminals name it in `CLAUDE_CODE_PLUGIN_DIRS`, after folders that you
  have there. Your settings are not touched, and `claude` in other terminals does
  not load it. A shell profile that sets the variable itself should keep its
  value: `export CLAUDE_CODE_PLUGIN_DIRS="$CLAUDE_CODE_PLUGIN_DIRS:/home/me/plugin"`.
- It passes the displayed text to Splitty on the same machine, over a socket that
  only your user can open. Splitty keeps it in memory until the history has it.
- A managed job has it only if the job names Claude Code itself by its full path. A
  job that starts `claude` through a script shows its answers block by block.
- Terminals that were open before an update of Splitty do not have it. Open a new
  one.
- An organization can forbid such plugins (`disableSideloadFlags`). Splitty asks
  Claude Code first and then leaves the plugin out. If the policy arrives while a
  terminal is open, `claude` refuses to start there and names the variable. Open a
  new terminal, or run `unset CLAUDE_CODE_PLUGIN_DIRS`.

Without the plugin, answers appear block by block.

## Reading

**Prompts** lists loaded prompts, newest first. The magnifier searches the
loaded messages. The arrows above the composer and **Alt+Up**/**Alt+Down** step
from prompt to prompt, **Latest** returns to the end.
While you read further up, the chat keeps your place as the window changes
size, including in an answer that is still growing.

Drag across text and use **Ctrl+C** or the right mouse button to copy a
passage. **Copy** takes a whole message, even if the chat shows a shortened
one. A click on a link opens the web page in the browser, as in the terminal.
Other links, such as files, are copied. Image references stay inert. Middle-click
a scrollable area and move away from the marker to scroll.

Tool calls are grouped. Expand a group and select a call for its input, output,
errors and exit status. The adapter marks details that it had to shorten.
A failed step is counted next to the group, because agents often try something
and go on.

The short summaries that Claude Code prints between its steps are part of the
history and marked as **summary**. Claude Code does not record the full thinking
as text, so the chat cannot show it.

A chat out of sight loads nothing. When you come back, it shows what it had, and
what the agent wrote meanwhile follows a moment later. You can write at once:
Enter sends as soon as Splitty has checked that the terminal still shows this
conversation. If it shows another one, if the agent asks something, if you go to
the terminal first or if the check takes longer than a minute, the message is
not sent. The chat says so, and your text is in the composer again. If the
composer already holds a draft for another conversation by then, the message is a
draft in its own conversation, and the chat says that too.

When you move a Screen to another window, its chats keep what you have written,
with the images. A message that was still waiting is in the composer there: press
Enter again. Where you had gone back to the terminal, you see it there as well.

Images appear when the agent recorded them as attachments or results. Images
the agent only looked at stay folded behind the image button of their group.
Click an image to open it over the window. The wheel zooms at the pointer,
dragging moves the image, a click switches between the whole image and its
details, and **Esc** closes it. **+**, **-** and **0** work as well. Over SSH a
very large image arrives smaller. Chat never follows a path or URL in a text.

The chat starts with recent messages. Use **Load earlier messages** at the
top to read further back. The passage in view stays in place. Earlier pages
contain text, with tools, pictures and dated events on the recent page only. A single
message too large for a page shows a marked preview. As you read
further back, **Load newer messages** brings intervening pages back.
**Latest** returns to the live conversation. Older hosts offer only the
recent page.

Reminders and other records that an agent writes for its model are left out.
After a compaction or a move to the background, the chat can follow earlier
transcripts where the agent identifies their origin and when they split.

## What goes on without Splitty

**Keeps running** in the bar of an agent marks a session that goes on when the
tab closes or Splitty quits. Claude Code sessions do so after `/background` and
open again from `claude agents`. Opening one in a tab does not bind it to that
tab. Codex finishes a reply in its own service, and `codex resume` returns to
the thread.

Without that mark a session ends with its tab: Claude Code as you start it, and
Antigravity. Commands and subagents that an agent started and that still run
after its reply are something else: the bar then says **Tasks running**.

OpenCode ends with its tab too, unless it is connected to a server of its own.

## Activity and settings

When Claude Code or Codex reports an active goal, **Goal active** appears
beside **Activity**. Click it to read the goal. Splitty has no active goal
report for Antigravity or OpenCode.

In Codex sessions that support **Persistent**, send `/goal` on its own,
then send your task as a separate message. In those sessions `/goal` followed
by task text can go through as an ordinary message. Chat shows **∞ Persistent**
while Codex reports the mode. It can be on without a saved goal.
Use `/persistent` to toggle it.

While something on the task list of Claude Code is open, **Tasks** stands there
too, with the number of tasks that are done. A click lists them.

Next to the composer the chat shows the tokens in the context of the model.
Codex also records the size of its window, so there a bar shows how full it is.

At the other end of that line, beside **Activity**, stands the Git branch on which the
agent works. It tells agents in several worktrees apart. In a worktree without a branch
it is the name of the folder. Rest the pointer on it to see the full path.

Beside the branch stand the lines added and removed on it since it left the main branch,
whether or not they are committed. They are counted anew after each turn of the agent.

Click the branch to open a terminal in that folder, beside the agent or in a new tab, to
[review the changes](files-and-editors.md#review-changes) of the branch or to copy the path. **Open Terminal in Agent's Folder** in the
command palette opens one beside the agent, and you can give it a key. When the chat is
closed, or does not know the folder, it takes the one of the program in the terminal.

An ordinary split or new tab beside an agent opens where the agent was started, not in
the worktree it has moved to.

Above the composer the chat says how many subagents work and how many need you,
and names some of them. A click on a name opens the history of that subagent,
**Back** returns to the conversation. A subagent takes no messages, so there is
no composer. Its model and effort stand below its history. Where nobody knows
what subagents do, as with Antigravity, the chat only says how many there are.

When a subagent finishes, fails or stops, the chat can show a short line
at that point in the recent conversation. Click the line to open its history
when available. Three or more successes within a minute appear together
if nothing came between them. Expand the group to see each result.

A line describes one run. The same subagent can finish again after another
request. Claude Code can report the duration. Codex records completed and
interrupted runs. OpenCode supplies the latest dated outcome per child. Antigravity
reports individual steps, so the chat leaves out this line there. To hide
the lines in all chats, turn off **Settings → Agents → Subagent results**.

**Settings → Agents → Chat events** controls the other short lines. Both
settings start on. Which events appear depends on what the agent dates.

- Claude Code reports the outcome of background commands, interruptions
  and context compaction. A background command can finish several messages
  after the tool that launched it. Its result can include a short description
  and, on failure, an exit code. Bursts of successful commands fold like
  subagent results.
- Codex can show failed and interrupted turns, context compaction and the
  start and end of review mode.
- OpenCode supplies failed and interrupted turns. Antigravity currently
  supplies no dated events for these lines.

Tool approvals, refusals and declined commands add no separate line.
Expand the tool group to see the available details. Live permission prompts
still appear in the terminal.

The chat leaves these lines out of message searches and prompt lists.
Current task lists and process samples have no history to replay.

**Activity** above the composer shows all subagents, child processes, recent
commands and the last settings that the agent recorded. A click on **finished**
lists the subagents that are over. These are observations.
Process details need a session that runs on this host with a verified process,
so shared services such as Codex and OpenCode show recent commands instead.

A shell that Claude Code left running, such as a development server, stands
there too. A click shows the end of what it has printed, and the text stays
readable when the shell ends. A shell alone does not count as work: the agent
is ready for the next message, and no sign turns. The output of shells on a
macOS host cannot be read.

A click on a picture opens it over the window. The preview takes the final size
at once and gets sharp when the picture has arrived. Over SSH it travels
compressed without loss where that suffices. Opened pictures stay at hand while
the pane is open.

The bar below an open picture saves it (`Ctrl+S`, `⌘S`) or copies it (`Ctrl+C`,
`⌘C`). A right-click on a picture in the chat offers the same. It is saved on
the computer in front of you, also over SSH. From another machine a picture of
more than 1.4 MB can arrive as a JPEG or, if that is still too large, smaller.
On Linux Splitty can save pictures but not copy them.

**Model** beside the send button changes model and effort. For a Codex thread
that its service has loaded, Splitty asks the service, and the change applies
from the next turn. Everywhere else the button runs the agent's command, for
example `/effort high`.

The line above the composer names the model and effort in use. In a new Claude
conversation they come from Claude's start screen, so the effort is missing
there if Claude does not name it.

A message of another session names that session. One of a subagent names its
task, and **Open** beside it shows the history of that subagent.

When Codex delivers a message from another thread, it appears in the
receiving chat with the thread name or, if unknown, its ID. Copy and search
use the message text. These messages stay out of **Recent prompts**.

In the sending chat, **Message to** marks an outgoing message among the
recent steps. Click the row to read or copy the recorded text. **Tool details**
shows the original evidence. **Sent** means the call succeeded. **Queued**
means the message is waiting. **Delivered** requires a delivery receipt.
**Unconfirmed** means Splitty saw the request but cannot verify the send.
A failed or interrupted call can still have sent a message before it stopped.

This works for direct, literal `agentctl send` and `agentctl ask` commands,
including the [bundled commands](cli.md#messages-between-agent-tools)
`splitty agentctl send` and `splitty agentctl ask`, in Claude Code, Codex,
OpenCode and Antigravity, and for native Claude Code
and Codex messages to other agents. Antigravity records only the request.
Splitty leaves scripts in the ordinary tool list and never opens a file to
recover a message. **Open** is available for a native recipient that matches
a readable subagent of this conversation. **Back** returns to the sender.

An agent can also start another one in a terminal of its own with `splitty run` and learn
with [`splitty wait`](cli-jobs.md#wait-for-a-program) when that one is done or asks
something. Both are ordinary sessions, so you can read along and answer in either.

## Usage limits

After the tokens in the context stands how much of the subscription's usage
limits is used, for example `5h 12% · Week 6%`, for Claude Code, Codex and
Antigravity. A share has a warning color from 75 % and a critical one from 90 %.
The limit of a single model appears there only from 75 % on, with its name. A
narrow pane shows the highest share only.

A click lists every limit with its share and its reset, the plan, the time of
the numbers and **Refresh**. When there are no numbers, for example because the
CLI is signed in with an API key, the reason stands in **Activity**.

Splitty asks for the numbers only while you look at the chat: when it comes into
sight, when a reply is done, and when you refresh. Without **Refresh** it asks
at most every five minutes, unless a limit has reset or Codex has recorded
another plan. The machine that runs the agent asks the installed CLI. No message
goes to a model, and Splitty reads no sign-in data. For Claude Code and
Antigravity a second process of the CLI runs for a few seconds, without your
hooks and plugins, and leaves no session behind. Claude Code itself lists this
process as a session for about a second, for example in `claude agents`. Codex
answers through its service and records its limits with every step.

The numbers appear once Splitty is sure which conversation the terminal shows. A
new Codex chat has them as soon as it has a name. After a change of the account,
refresh them.

**Usage limits** (Settings, Agents, `agents.showLimits`, on by default) turns
this off. Splitty then asks for nothing and shows nothing of it.

## Agents overview

**Agents** in the drawer counts requests and new outcomes in this window.
**Inbox** puts questions, approvals and sign-ins first, followed by failures
and finished work. Seeing the pane clears an outcome. A request stays until
the agent moves on. Opening the list leaves both alone. Where a terminal has
no status reports, Splitty can notice an agent finish if it saw the same
conversation working. An idle chat on startup adds nothing.

**All** also lists working and quiet agents, including hidden tabs and other
Screens. Hover over a row for the full title and the latest available text.
Detached processes and terminals of older services can be missing.

Use **Left** and **Right** or **Tab** to switch lists, **Up** and **Down**
to choose an agent and **Enter** to visit it. A linked conversation opens in
Chat, where the agent can show its terminal for a question. The terminal icon
or **Shift+Enter** goes straight to the terminal. An unlinked agent always
opens in its terminal. **Escape** closes the list. No jump answers a question.

## Start and leave in Chat

With **Open agents in chat** (Settings, Agents, `agents.openInChat`, on by
default) the chat opens by itself when an agent starts in a terminal, also
when you type `claude` there. It is there at once and says that the agent is
starting. You can write your first message meanwhile: Enter sends it as soon as
the agent is ready. Commands that only print something, such as
`claude --version`, stay in the terminal. Go back to **Terminal**, and it stays
there until the next start.

An agent that was running before, for example when you start Splitty, shows its
terminal until the chat has its history, and then the chat takes its place. If
you have typed, clicked or scrolled in the terminal by then, it stays. It also
stays when the history takes longer than 15 seconds. The strip above it then
offers **Chat**.

**Agent integration** (`agents.enabled`) turns all of this off: Splitty then
looks for no agents and shows no chat, no **Agents** entry and no agents in the
menu for new tabs, and new terminals do not name the plugin for Claude Code.
Agents in your terminals go on as before.

While Claude Code works, further messages wait for their turn. **Edit** below one
of them takes all that still wait back into the composer, with their pictures.
**Send now** below the last one interrupts Claude Code, which then takes up all of
them at once.

To leave an agent, send `/exit`. The pane then shows its terminal again, with
the shell that the agent was started from.

Open the arrow next to **+** and choose an agent under **Agents**. Splitty
starts the installed CLI in a new tab and opens its chat. If it asks for a
sign-in or for trust in the folder, that question appears in the chat.

Each service looks for the CLIs in the absolute PATH entries and `~/.local/bin`,
on macOS also in `/opt/homebrew/bin` and `/usr/local/bin`. Restart the service
after a new installation. Shell aliases and startup files are not evaluated.
The agent is the root process of such a tab, so quitting it ends the tab.

For a single launch without permission prompts, hold **Alt+Shift** (**⌥⇧** on a
Mac) while clicking an agent, release the keys and choose **Start once**. Enter
cannot confirm the warning. The tab is marked **YOLO** as a reminder of how it
was started. Use this only in an isolated environment. Splitty never saves it
as a default or a restore command. See the references of
[Codex](https://developers.openai.com/codex/cli/reference/),
[Claude Code](https://code.claude.com/docs/en/cli-reference) and
[Antigravity](https://antigravity.google/docs/cli/reference/).

## Windows and SSH

On Windows the agents run in the WSL distribution selected at startup, and a
private helper of the bundled backend reads their records there.

Open a Linux host through **Hosts** to get the chat for its terminals. The
host's own service identifies the conversations. An older service still takes
your messages and may ask you to pick the history. `ssh` typed into a local
shell gives no access to the records of the other machine. Remote macOS hosts
have no chat yet.

When the connection to a host is lost, its chats keep their page and everything
you have written. You can go on reading and writing. A message that you send
meanwhile goes out once the host is back with the same conversation, for up to a
minute. After that, or if anything has changed, it is in the composer again. If
the connection ends while a message is on its way, Splitty finds out after the
return whether it has arrived. Where that is not possible, the message comes back
with a note: check the history before you send it again. A question of the agent
stays on display, but takes no answer until the host is back.

If only the helper fails, the terminals keep working. Splitty starts it again,
and the chats go on with it. After five failed attempts they offer **Try again**.
On an SSH host the history returns with the next connection.

## Limits

- The chat reads the input line from the screen. If a new version of a CLI
  looks different, the chat shows the terminal instead of the composer.
- The vim mode of an input line is not supported. Use the terminal for it.
- Two sessions with the same name, the same terminal size and the same recent
  text cannot be told apart until one of them changes.
- Usage limits are those of the account that the CLI is signed in with on the
  machine. An agent that got other credentials in its terminal, such as an API
  key, still shows them.
