# Agent sessions

On Linux or Windows with WSL, start an agent as usual in an attached local terminal.
When Splitty recognizes it, a strip above the terminal shows the agent name,
available status and a **Terminal / Chat** switch. Select **Chat** to view
the conversation or choose a session. If the strip is absent, use the chat
icon on the active tab to open the picker.

The original terminal stays alive. **Terminal** returns to the same pane,
including output produced while reading. No launcher or agent hooks are
required. Remote Hosts and macOS have no switch yet.

On Windows the adapter runs inside the WSL distribution selected at startup.
Install agents there. A separate private pipe connects the desktop to the
bundled adapter. There is no daemon to configure. A manually selected older
backend may lack this adapter. If the connection fails, use **Terminal**.
Check the native conversation before manually retrying an unconfirmed send.
Restart the desktop to establish a new adapter connection.

## Start in Chat

Open the arrow next to **+** in a local terminal group. Choose Claude Code,
Codex or Antigravity under **Agents**. Splitty starts the installed CLI in
a new terminal tab and opens Chat on attachment. Select **Terminal** for
sign-in, workspace trust, interactive prompts or live output. If Splitty
cannot verify the session, choose it manually. Codex may need an initial
prompt in Terminal before a thread appears.

The Linux service checks absolute PATH entries and then `~/.local/bin`
once. Restart the service to pick up a new installation. Shell aliases and
startup files are not evaluated. The agent runs as the terminal's root
process, so quitting it ends that terminal session. The usual **+** still
opens a shell. Existing services without launcher support show shells only.

For a **single expert launch**, hold **Alt+Shift** while clicking an agent.
Release the keys and choose **Start once** in the warning. Escape cancels.
Enter cannot confirm. The launching window marks this tab **YOLO**. This
is a reminder of the requested launch mode, not a live permission probe.
Use only in an isolated environment. [Codex](https://developers.openai.com/codex/cli/reference/)
bypasses approvals and sandboxing. [Claude Code](https://code.claude.com/docs/en/cli-reference)
and [Antigravity](https://antigravity.google/docs/cli/reference/) skip
permission prompts. An ordinary launch leaves each CLI's own settings in
effect. Splitty never saves the bypass as a default or a restore command.

## Finding agent terminals

Open **Agents** above **Hosts** to find agents in local tabs of this window,
including hidden tabs and other screens. No prior chat visit is necessary.
A shared status subscription starts automatically for local terminals with
shell identity or explicit links. It keeps the strip and drawer count current.
Foreground CLI detection also checks the local process group periodically. When sessions are waiting, the count
shows those waits. Message previews are requested for linked sessions only
while the menu is open. The preview budget covers up to 24 readable sessions
per refresh and can expire before all rows have text.

**Needs you** opens the terminal for permission or input. Other linked
sessions open their chat. The terminal icon always selects the original tab.
**Terminal only** means a foreground process name suggests a supported CLI.
This shortcut opens just the terminal. Use **Chat** on that tab to link the
native session. Process names can be misleading or hidden by wrappers.
Background jobs, detached processes and terminals without a shell PID can
be missing from the list. An explicit link can remain after a CLI exits.
Check the terminal and the address before relying on a manual link.

## Linking a session

| Agent | Association | Native input when available |
| --- | --- | --- |
| Claude Code | Unique process under the terminal shell | Inbox |
| Codex | Choose a thread by its full address | Queue |
| Antigravity | Linux presence process, if verifiable | Read only |
| OpenCode | Choose a session by its full address | Queue |

Check the address in the session details before sending. **Linked manually** means the link is a
choice, without proof of which process is in the pane. A shared directory,
similar titles and service PIDs cannot establish that link. An older Splitty
service without a shell PID also requires selection. Use **Change** to pick
another session. Unsent drafts stay in memory with their respective session
addresses. A replaced terminal or connection discards the panel and its drafts.
While the agent view is open, clipboard actions from the command palette or
forwarded pane commands cannot paste into the hidden terminal.
While a chat is open, following Claude Code across `/clear` requires the same
process identity and a native continuation record. On explicitly opening chat
again from a terminal, Splitty checks for a new process. Manual choices persist.

## Reading and sending

The chat follows native conversation order and shows local days and times
when the agent supplies timestamps. Open **Prompts** for recent prompts,
newest first, or search for a phrase. **In chat** jumps to the message in
context. Use the arrows above the composer or Alt+Up and Alt+Down to step
between prompts in the recent page. From the end, Alt+Up selects the newest
prompt. A brief highlight and the position help locate the selection.
**Latest** returns to the end and resumes following updates. **Copy** takes the
full native text even if the preview is shortened or formatted.

Expand tool groups to inspect names, times and reported results. Native turn
IDs take precedence. Chronological placement alone does not establish a
causal link. Unplaced activity follows the conversation. Expand the details
or subagent count to see direct subagents, the full address, recent receipts
and the last available token usage. Counts describe the recent page.
A tool without an observed result may have finished already.
A message role alone cannot establish authorship.

Live, transcript, cached and unknown describe status evidence. Stale means
the last observation could not be refreshed. Waiting time starts when the
view observes the wait. Return to the terminal for token streaming, questions,
permissions and interrupts. Native histories can lag behind the terminal.

Press Enter to send, Shift+Enter for a line break, or use the up arrow.
After an error the same draft requires a deliberate click to retry.
Sending uses the selected address and agentctl's external sender envelope.
A native inbox or queue can accept a request before the agent reads it.
The receipt shows transport, queue evidence, history, turn attribution and
outcome. Shared or ambiguous turns cannot establish an exclusive reply.
If delivery is uncertain, Splitty keeps the draft. Check the terminal in
that case or after an invalid history cursor before manually sending anything
again. Splitty never resubmits automatically.

The Linux adapter writes text-free receipts under
`$XDG_STATE_HOME/splitty/agent-receipts` (default
`~/.local/state/splitty/agent-receipts`). They contain session identifiers,
timestamps and opaque cursors. The three newest attempts per address are
inspected when viewing the session. Removing these files while the app is
closed removes local tracking. It has no effect on native delivery or history.
