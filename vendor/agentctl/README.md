# Agent Control libraries

Snapshot of the 0.1.0 workspace (`libagentctl` and `agentctl-protocol`, protocol v1, 2026-12-19), including the post-b4973fe receipt and watch changes. Distributed under the included MIT or Apache 2.0 licenses. Only these two crates are workspace members here. Backend test modules requiring upstream transcript fixtures are omitted. Refresh the pair together, including the licenses. Run backend fixture tests upstream and Splitty integration tests here.

Splitty carries an opt-in local extension to `ReadQuery` and `ReadPage` for
native image references in the Claude, Codex and OpenCode adapters.
Assistant and tool results accept embedded image data only. The Claude
adapter also excludes synthetic context recaps flagged by the CLI. Keep it when
refreshing until it is available upstream. Public v1 outputs are unchanged.
The Codex adapter also identifies internal title-generation threads so the
local session catalog can exclude them from user conversations. A thread
without a name carries the beginning of its first message as `intent`, like
a background session of Claude: the terminal title shows it until then.

Keep the Codex reader's incoming thread messages in both full and paged
history. A native delegation from `codex_tui.send_message_to_thread` carries
the sender and body together. The adapter marks it as unverified peer
input and leaves the wrapper intact for the desktop, as with Claude peers.

Splitty also opts into selected-session context observations. Preserve the
bounded Codex rollout reader, Claude task descriptions and per-provider
model and token fields when updating. They are local library extensions
and grant no delivery or control capability.

The embedded library also carries the optional selected-session observations
from the agentctl working tree for native goals, enabled Codex skills, active
background waits and Claude foreground completion. Keep the child transcript
handling for trailing prompt snapshots. These Rust-only additions leave the
public agentctl v1 protocol unchanged.

Preserve numbered Claude image metadata and filtering of tagged image-source
companions. The embedded Rust backend also includes the optional model
catalog and thread-scoped setter from agentctl. Only the explicit setter
opens an experimental Codex connection to change settings. Keep its
provider checks, isolated connection and no-retry tests when updating.

The desktop reads through this library and types into the terminal. Older
desktops and the separate `splitty agentctl` CLI use the inbox and queue.
Preserve the CLI's opt-in `with_exact_addresses` for all lookups including
waits, and keep submission evidence on observation errors after an ask.
Retain the v1 envelope so standalone readers still identify the sender.
Keep these additions when refreshing:

- `ReadQuery.recent`: the Codex adapter pages the end of a thread
  (`thread/items/list`, `thread/turns/list`, up to 600 items) and falls back to
  `thread/read`. Overlapping pages keep the newest copy per turn and item.
  Reading a long thread as a whole exceeds the request limit.
- Preserve Codex collaboration messages from the selected thread to a single
  other thread as bounded `Agent message` activities. Keep only the operation,
  recipient and prompt in the detail. Omit agent states and reasoning.
- The Codex listener keeps up to 256 notifications and 256 KiB of early
  answer text while joining a loaded thread. It checks the thread identity
  before passing on any of them and never replies to a service request.
- `Backend::earlier` reads a bounded text page before a record ID on demand.
  Keep the backward Claude scan with origin cutoffs and the Codex item
  pagination across tool bursts. With `ReadQuery.text_tail`, Codex and
  OpenCode keep recent messages and activity from the same read. They set
  `ReadPage.earlier` to say whether there may be earlier messages even on a
  short page. Other adapters can keep separate reads and use the forward
  cursor. These additions leave public v1 outputs unchanged.
- Claude sessions come from Claude's records on Linux and never wait for
  `claude agents --json`, which can take seconds. The registry asks for the
  printed names in the background, for at most 400 ms per listing, and shows
  known names meanwhile. Names still appear only as the command printed them.
- `ext.intent` carries the task of a background session without a name.
- A session that moved to the background shows the history of its predecessor
  until it has messages of its own. Claude creates its transcript earlier, with
  a title and settings only. The origin is `movedFromSessionId` of the job or,
  once Claude drops that, a `compact` entry of `derived-from` in the transcript.
  Without the time of the move or compaction nothing of the origin is shown.
- A session that moved after a compaction starts its transcript there. A page
  takes the older messages from the predecessor.
- Thinking that Claude Code marks for display (`thinkingDisplay: "updates"`) is
  read in the phase `summary`. All other thinking stays out.
- A torn line in a transcript is skipped. The upstream reader rejects the file.
- `Error::is_unrecorded` tells a conversation that surely has no transcript yet
  from one whose transcript the Claude or Antigravity adapter cannot reach. A
  Claude job state that cannot be read counts as out of reach too, because it
  could name an earlier session.
- The observed effort and model follow `/effort` and `/model` as soon as Claude
  records their result.
- The Antigravity adapter reads its metadata cache into memory before parsing.
  Parsing the file directly cost one system call per byte, about a third of a
  processor core.
- It also reads the kernel's lock table once per listing and not for each
  presence file, of which the CLI keeps one per session it ever had. Only the
  owner of a held lock is checked against a second reading. While no session
  runs, a listing without offline sessions reads nothing else.
- A session whose record says `shell` is listed as `busy`, as the command does,
  and keeps the reader from declining. Where only the command can list the
  sessions, its answer is reused for nine times as long as it took, 30 seconds
  at most.
- Queued Claude messages may carry blocks with images. Records with `isMeta`
  and without an origin, and the placeholder after an interrupted turn, are no
  messages.
- `Backend::limits` asks a CLI once for the usage limits of its account
  (`backends/limits.rs`). Claude and Antigravity run a process for the question
  and end it with everything it has started, also when the question is dropped.
  Codex is asked over its running service, on a connection of its own, and
  `NativeContext.limits` carries what its session file recorded. Sessions whose
  ID begins like that of a Claude query are never listed. Nothing that names an
  account leaves the module, and names pass a filter there.
- `Backend::skills` also answers for Claude and OpenCode, with commands besides
  skills. Claude is started for one `initialize` question, with the process
  handling and the session ID of a query for limits, but in the directory of
  the session and with the user's plugins. OpenCode's service names the
  directory it answers for. `NativeSkill.project` carries Claude's own word.
- `Backend::live_text` streams the text of an answer while it is written. Codex
  rejoins a loaded thread as a further client and never answers a request on
  that connection. OpenCode reads its event stream. `Debug` never prints text.

On macOS, keep the command-local interpreter search path in the Claude
and Codex adapters. Finder launches the desktop without a login shell.
The adapters can invoke an installed Node shim without modifying the parent
environment or loading shell profiles.
The typed clipboard image filter also recognizes the app’s own Darwin
temporary folder. The host still checks each private file before decoding.

Preserve the local subagent results on recent activity reads for Claude
task notifications and Codex subagent events. OpenCode also carries the
latest dated child execution result in memory through session watches.
These observations exclude answers and are separate from v1 turn completion.

The same reads also return dated chat events. Preserve the separation of
personal decisions from automatic rules, command results from subagent
answers, and native turn failures from unsuccessful tool calls. Do not copy
shell commands, review text or tool output into these records.
