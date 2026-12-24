## Context

The agent host sends the desktop a snapshot of each open chat, a frame. A frame already carries observations of the selected session, such as the tokens in its context, and announces abilities of the host with optional fields (`pictures`, `shell_output`, `models`). One host process serves all chats of a desktop on one machine: inside the desktop on Linux and macOS, as a helper in WSL, and one process per SSH connection. It reads the records of exactly one configuration directory per CLI, the one of its own environment.

Read and measured with Claude Code 2.1.358, Codex 0.179.0 and Antigravity 1.6.4. One run each on a busy machine, so only the magnitude counts:

| Source | Answer after | Processor time | Memory |
| --- | --- | --- | --- |
| Claude Code, `get_usage` to a process of its own | 3.8 s | 4.6 s | 190 MB |
| The same with `skip_behaviors` | 1.8 s | 1.2 s | 174 MB |
| Codex, `account/rateLimits/read` to a process of its own | 1.9 s | 0.6 s | 120 MB |
| Codex, the same over a running service | 0.8 s | no process | no process |
| Codex, `token_count` in the session file | read already | none | none |
| Antigravity, `agy --no-server usage --json` | 3.1 s | 3.8 s | 323 MB |

**Claude Code**

- The CLI describes `get_usage` as the data of `/usage` and as experimental. It names `skip_behaviors` for callers such as a usage meter: without it the CLI scans every transcript of the last seven days.
- The rows in `rate_limits.limits` have a documented form ([`SDKUsageReport`](https://code.claude.com/docs/en/agent-sdk/typescript#sdkusagereport)), which is marked experimental too. `rate_limits_available` is false where plan limits do not apply, as with an API key.
- Every process of the CLI enters itself in `sessions/<pid>.json` as an interactive session, also with `--print`. Two runs did so after 0.6 and 1.2 s. The host would list the query as a session. Because its name is new, the host would also run `claude agents --json`, one more full process. `--session-id` sets the ID in that entry.
- The process ended 0.1 s after its input was closed. The entry was gone and there was no transcript, and the answer reported no use of a model. Meanwhile it had started helpers: `sh`, and in WSL `reg.exe`.
- With `CLAUDE_CONFIG_DIR` set, even to the default directory, the CLI keeps `.claude.json` inside that directory and [uses another Keychain entry](https://code.claude.com/docs/en/authentication#credential-management) on macOS.
- Its transcripts and the documented inputs of its hooks contain no limits.

**Codex**

- The host knows Codex sessions only through the shared Codex service, and already holds a read-only connection to it. `account/rateLimits/read` is a documented method of that service. A new connection to a running service was ready after 0.05 s.
- In 12 recent session files every `token_count` record carried the limits, next to the context size that the host reads there.

**Antigravity**

- `agy usage --json` is documented for scripts. Local commands may attach to a shared server or start one that stays, unless `--no-server` is given (1.6.0 and later). With it, no server, process or file stayed behind.

## Goals / Non-Goals

**Goals:** the chat shows current limits at little cost, never those of another machine, and never at the expense of the terminal, the history or the user's login. Older hosts and desktops keep working.

**Non-Goals:** exact numbers at every moment, naming the account, credits and money, limits outside the chat.

## Decisions

### The host decides when, the adapters know how

Each adapter in `vendor/agentctl` gets one optional operation, `limits`, next to `models` and `skills`. It asks its CLI or service once and returns plain numbers. `reports_limits` says whether the adapter has a source at all: not for OpenCode, and not for Antigravity without its CLI. A new module `host/limits.rs` in `splitty-agent` keeps the result per provider in memory and is the only place that decides whether a query starts.

The operation belongs to the adapters for two reasons. The connection to the Codex service is private to its adapter. And only the adapter that lists Claude's sessions can leave out the entry of its own query before the entry causes the extra process.

*Alternative:* all queries in `splitty-agent`. That needs a second client for the Codex service and a way to tell the Claude adapter what to ignore.

### Where the numbers come from

**Claude Code** gets a process for one question:

```
claude --safe-mode --print --no-session-persistence --session-id <id> --verbose
       --input-format stream-json --output-format stream-json --strict-mcp-config --tools ""

{"type":"control_request","request_id":"limits","request":{"subtype":"get_usage","skip_behaviors":true}}
```

The answer is the line with `type: "control_response"` and this `request_id`. The CLI prints other lines before it.

- Plan: `subscription_type`, such as `max`. The tier (`max_20x`) would need `claude auth status`, a second process whose answer names the account.
- Windows: the rows of `rate_limits.limits` with `percent` and `resets_at`. Group `session` is the window of five hours, `weekly` the week. `scope.model.display_name` or `scope.surface.display_name` says what a row applies to. A row that names neither applies to all models, whatever its group is. A row of another group has no known length.
- Servers without rows: `five_hour` and `seven_day` with `utilization` and `resets_at`.
- `rate_limits_available: false`: the account has no limits. `rate_limits: null` in any other answer: the query failed.

**Codex** is asked over its running service, with `account/rateLimits/read` on a short connection of its own, once and without a retry, within the same 15 s as below. The method joins the adapter's list of read-only methods. It is sent without parameters: `excludeResetCreditDetails` would save the service one lookup, but it is not known since when it is accepted. The windows are `primary` and `secondary` of each entry in `rateLimitsByLimitId`, or of `rateLimits` without it. The limit with the ID `codex` is that of the plan itself and applies to all models. Any other has its name in `limitName`, or else its ID. `planType` is the plan. The service refuses the question for an API key with a text of its own, which means no limits.

In addition, the reader of the session file takes `payload.rate_limits` from `token_count`, with the time of the record. So the share follows the agent while it works, without a query. A record names one limit and a session can use several, so of one session the last record of each limit counts. A record whose time is ahead of the clock is left out before the records are put together, because it would replace a valid one.

The host keeps two statements per provider: the last answer, and the newest record of any session since then. Each replaces its predecessor as a whole, so nothing of an earlier account adds up. A limit that both name has the numbers of the record. A record with another plan than the last one that was named belongs to another account. The host then deletes the answer as well, so nothing of it can return with a later record that names no plan, and a query is due. This costs accuracy in one case: with two chats on models that have limits of their own, the limit that the newest record does not name goes back to the last answer, until a query is due.

**Antigravity** is asked with `agy --no-server usage --json`. In `command.data.groups[].buckets[]` a bucket has `window` (`5h` or `weekly`), `remaining_fraction` and `reset_time`. Buckets whose ID begins with `3p-` are small quotas for models of other providers and are left out. The name of a group is shown only if several remain. "No quota summary is available" means no limits.

A share is a whole percent from 0 to 100, as the provider states it, so the chat agrees with the CLI's own view. Fractions are rounded, more than 100 counts as 100. A row without a readable share is left out. An answer in which no row can be read is a failure. At most 16 limits, rows or groups are read, and of each at most 16 windows.

Every name, of a plan, a model or a group, passes one filter where it enters the adapter: at most 40 letters, digits, spaces and `.-_+()/`, and no eight or more hexadecimal digits in a row with a decimal digit among them. Anything else could be more than a name, like the address or the identifier of an account, or turn around the text beside it. Without a proper name a plan is unknown and a window is left out as a whole, because it would look like one for all models. The names known today pass: the plans in Codex's protocol, and models and groups such as `Opus`, `GPT-5.3-Codex-Spark` and `Claude and GPT models`. A name with a date like `20251101` would not. The filter cannot tell a name of the provider from a plain word or a short token in its place. The first protection is that only these fields are read.

*Alternatives.*

- **An own `codex app-server`:** another 120 MB per query. It would also work without the service, but then the host knows no Codex session.
- **The notification `account/rateLimits/updated`:** it covers all sessions of the service, but says nothing until the next turn, and it needs a new path from the adapter's watch to the host. The session file is read anyway.
- **The copy that Claude Code keeps in `~/.claude.json`:** undocumented, and running sessions do not seem to renew it. The file also holds account details and the configuration of MCP servers, which can contain tokens.
- **Claude Code's status line:** its input carries documented limits, but it is an entry in the user's settings and would displace the user's own.
- **`claude --print "/usage"`:** its message carries the documented `usage_report` with the same rows. No way to skip the scan of the transcripts is documented for it.
- **A Claude process that stays and answers every query:** 174 MB all the time and a permanent entry among the sessions.
- **The provider's API with the CLI's token:** reads credentials.

### A query leaves nothing behind

One helper in the adapter library runs a CLI for one question:

- **Program:** the one that the host has already found for the session list, for `agy` by the same search. `AGENTCTL_CLAUDE_BIN` and the new `AGENTCTL_AGY_BIN` take precedence.
- **Environment:** that of the host. For Claude Code `DISABLE_AUTOUPDATER`, `DISABLE_TELEMETRY` and `DISABLE_ERROR_REPORTING` are added. `CLAUDE_CONFIG_DIR` is set only if the adapter was given another directory than the default. On macOS the search path is extended as for the other commands.
- **Working directory:** `/`. It is fixed because a CLI may keep a record per directory. `--safe-mode` keeps the user's hooks, plugins, MCP servers and instructions out. That matters with `--print`, which trusts every folder. Hooks that an administrator enforces still apply.
- **Time limit:** 15 s from the start to the answer. It is part of the adapter, because an operation that is dropped from outside could not wait for its process.
- **End:** the process leads its own group. After the answer or the time limit its input is closed. If it is still there after 1 s, the group gets SIGTERM. SIGKILL follows after another second, or as soon as the process has ended, for what it has started. Only then the adapter reaps the process, so the number of the group cannot belong to another one. This order gives the CLI the chance to finish renewing its login.
- **End of the host:** a guard holds the group and sends SIGKILL when it is dropped. So a query that is cut off leaves nothing either, whether its runtime ends or something panics. A process drops nothing when it exits. Therefore the SSH bridge, the WSL helper and the app on Linux and macOS first wait until their agent host has ended, normally some milliseconds, at most two seconds and in the app 200 ms.
- **Output:** at most 256 KB are looked at, and nothing is logged. A real answer has a few kilobytes, and what is read is parsed in the thread that serves all chats. Antigravity refuses on stderr, so its stderr is read too, with a limit of its own. It is read at the same time and to its end, because a CLI whose errors nobody takes stops in the middle of its answer. That of Claude Code is discarded.
- **Not a session:** the ID is a valid UUID that begins with `73706c69-7474-4979-8` and ends at random. The Claude adapter leaves out every session with that beginning, both when it reads the entries and when it takes the output of `claude agents --json`. The beginning is the same for all hosts, so two hosts on one machine do not list each other's queries either.

### When a query starts

The desktop knows what the user sees, the host knows how old the numbers are. The desktop reports, the host decides.

| On the desktop | Request |
| --- | --- |
| The chat comes into sight: its pane has been displayed for one second in the active, visible window, or the chat opens in such a pane, or another provider appears there. The return to the window counts too | `Limits(false)` |
| A turn ends while the chat is in sight: the agent worked or waited for the user, and now it rests | `Limits(false)` |
| The user refreshes | `Limits(true)` |

"In sight" is the existing rule for unread notices (`ViewWatch::seen` in `workspace/unread.rs`), together with an open chat and the setting. The panel keeps one outstanding wish and sends it once a frame of the woken panel carries `limits`. So nothing goes to a sleeping panel or an older host. A chat that leaves the sight drops its wish and gets a new one when it returns.

The host takes the provider of the session on display. It starts a query for `Limits(true)` unless one is running for this provider. For `Limits(false)` it also requires one of these:

- There are no numbers and there was no query yet.
- Five minutes have passed since the last query ended, and the oldest number is five minutes old.
- A window has reset since then.
- A session has recorded another plan since the last query began. Only Codex has such records, and asking its service starts no process.

A failed query and the answer "no limits" count like any other, so an unsuitable CLI is not started after every turn. With Codex the records keep the numbers fresh, so a turn normally needs no query. The time is the host's wall clock, because a monotonic clock stands still while a machine sleeps. After the clock was set back, what is known counts as new.

A query that runs is finished even if the chat closes. The panels of the host look at the result in their normal rhythm, at most one second later.

*Alternative:* a flag "in sight" in the reports that the desktop already sends about a terminal, with the host watching for the end of a turn. That needs a request for the refresh anyway, and two ways for one purpose.

### What crosses between host and desktop

```rust
// Frame, absent without a verified conversation, for OpenCode and from older hosts
pub limits: Option<Limits>,

pub struct Limits {
    pub plan: Option<String>,
    pub windows: Vec<LimitWindow>,
    pub at: Option<i64>,       // Unix seconds, the oldest of the windows
    pub asking: bool,          // a query runs
    pub problem: Option<LimitsProblem>,
}
pub struct LimitWindow {
    pub scope: Option<String>, // a model or a group of models
    pub minutes: Option<u32>,  // 300, 10080
    pub used: u8,              // percent
    pub resets: Option<i64>,   // Unix seconds
}
pub enum LimitsProblem { NoLimits, Failed } // "no_limits", "failed"; unknown values count as failed

Request::Limits(bool)  // to the panel, true for a refresh
Input::Limits(bool)    // over the pipe, only to hosts whose frames carry `limits`
```

Every field of `Limits` and `LimitWindow` has a default. The host builds these types from the fields named above and never passes on an answer. It sends at most 16 windows, those for all models first, and short ones before long ones and those of unknown length.

The host leaves a window out of the frame when its reset has passed, or, without a known reset, when the number is older than the window is long.

A request for limits is not essential: like the one for a picture, it is dropped when the queue of a busy panel is nearly full. The SSH bridge in `splitty-server` lets only listed requests pass and disables itself on any other, so `Limits` has to join that list in the same change.

*Alternative:* an answer of its own, as for pictures. The result belongs to all chats of a provider, and frames reach them all.

### One configuration directory per host

The numbers belong to the account in the configuration directory of the host. An agent that was started with another `CLAUDE_CONFIG_DIR` or `CODEX_HOME` does not appear in the host's records. But the host can take a conversation from its records for that of the terminal, for example when it is the only candidate. It would then show the numbers of the wrong account.

So a frame carries limits only for a conversation that the host is sure of: the process in the terminal, its report or its unique name shows it, or the user has chosen it. This is the existing rule for settings that must not reach another thread. A likely conversation has no limits, even if its text is on the screen, and a request for them is ignored. A new Codex thread gets them with its name. The limits follow the conversation that the chat shows, and which one that is belongs to `host/identity.rs`: a thread of another configuration directory is taken for one in the host's records if both have the same name, and its chat then shows the limits of that one too.

### The chat

The new file `workspace/agent/chat/limits.rs` holds the wish, the texts and both views. Elsewhere there are only short hooks:

| Place | Hook |
| --- | --- |
| `chat/activity.rs`, `activity()` | the shares after the context size, and the details inside those of Activity when the composer shows none |
| `chat/activity.rs`, `fill_view()` | its color from 75 % and 90 % and its small bar become functions that both use |
| `chat.rs`, `footer()` | the open details, next to the text of a goal |
| `agent.rs`, `receive()` | `Panel::follow_limits`: look for the end of a turn and send the wish |
| `agent.rs`, `Endpoint::hub()` | on Linux and macOS: when the app quits, wait for the host in its process |
| `unread.rs`, `refresh_notification_watch()`, `agent.rs`, `toggle_agent_surface()`, and the place where settings arrive | `Workspace::follow_limits`: tell each panel whether it is in sight, and do the same. The first of them runs with every update of the workspace, so it also notices a turn that the terminal reports |

The composer shows every window that applies to all models, usually two: `5h 12% · Week 6%`, each share with its own color. The window of a single model or group joins them only from 75 % on, with its name. Below that it would be a false alarm for a chat with another model. A narrow pane (`Panel::compact`) shows only the one with the highest share among these, the longer one if two are equal. A click opens the details: a line per window with share and reset in local time, the plan, the time of the numbers and **Refresh**. While a query runs, the details say so. If the composer shows no share, the details of **Activity** hold them, with the reason and the refresh. A chat that returns after a pause shows nothing of its old frame here, because a window can have reset meanwhile.

### The setting

`agents.showLimits` (`show_limits` in the file) takes the way of `agents.openInChat` and is on by default. It belongs to the local service and applies to all chats of the desktop, also to those of other hosts. The host does not learn of it, because it asks nothing by itself. Until the settings have arrived, it counts as off.

## Failure modes

| Case | Result |
| --- | --- |
| The CLI is missing, too old, signed out, offline or prints another form | No new numbers. Earlier ones stay until their windows reset. The details name the failure, and the next automatic attempt is due after five minutes |
| No answer within 15 s | The process group is ended and the slot is free after at most 17 s |
| The provider refuses to state the limits for a while | The CLI answers without windows, which counts as a failure |
| The host ends during a query: the connection closes or the app quits | The process group is killed before the host process exits |
| The host process has no time to end its query: it crashes or is killed, the app quits and its host needs more than 200 ms, or a control that breaks the protocol arrives just before the connection closes | Accepted. The CLI has lost its input and output, prints its answer and ends by itself within seconds. A CLI that hangs in that moment stays |
| The user signs in with another account | With another plan, the first answer or record of it deletes the old numbers. After a record the next occasion also starts a query. With the same plan a record replaces those of its limit, and an answer all. That answer comes with a refresh, or with the first occasion that is at least five minutes after the last query. A chat that is left open and untouched has no occasion, so there they can stay until their windows reset. The details name their time |
| The clock of the host is wrong | A window can leave the chat too early or too late. A jump forward makes a query due |
| A request is lost in a full queue | Nothing is shown as running. The next occasion or click asks again |
| Several desktops or SSH connections reach the same host | Each host process asks for itself |

## Compatibility

| Desktop | Host | Result |
| --- | --- | --- |
| new | new | as described |
| new | older | Frames carry no `limits`, so the desktop shows nothing and sends no `Limits`, which would end the stream |
| older | new | The desktop ignores the field and never asks. The host starts no query |
| new, older local service | any | The service does not know the setting. Limits are shown and the switch is missing in the settings |

The SSH bridge and the host behind it are the same program, so a host that announces `limits` also admits the request. The Windows app ships with its WSL helper.

## Risks / Trade-offs

- **Claude's request can change.** The CLI calls it experimental. Every field is optional for the reader, and a change shows as a failure in the details, not as a wrong number.
- **The query is visible elsewhere.** For about a second Claude's own agent list, and an older Splitty on the same machine, show it as a session. The CLI offers no documented way to avoid it.
- **An agent with its own credentials in its terminal**, such as an API key, still shows the limits of the account in the configuration directory. The host cannot tell. The user guide says so.
- **The Keychain on macOS** could ask for permission when a background process of the CLI reads its login. This has to be tried on a Mac before the release (task 7.3).
- **The limits of an old Codex session file** can belong to an account that was signed in before. They are shown with their time until the service has answered.

## Verification

The rule for asking is tested with given times. The panel of the host runs with a fake adapter that counts its queries. Stand-in programs take the place of the CLIs: one answers, one is silent and has a child, others print without end, names that are none, or more errors than a pipe holds. Every process of a stand-in holds a pipe open, whose end shows that all are gone. That a host process ends its query is shown by a real SSH bridge and a real WSL helper, because the process of a test does not end. The desktop is tested in its real views with the activation of the window and a controlled clock. The real CLIs are tried by hand and recorded in the tasks, because the suite cannot contain them.

## Architecture impact

No new component and no new relationship. `host::limits` belongs to `splitty_agent::host`, whose relationships to `splitty.core.effect_runner` (search for installed programs) and `splitty.core.mux` exist. `architecture/agent.c4`: the description of `agent_host` names the usage limits. `docs/architecture.md`, "Agent session view": a paragraph on the limits and a sentence under "Older versions".

## Provisional decisions

All 2026-12-24, provisional, tbd.

- **AL-1** The Codex numbers come from the running Codex service and from its session records. Alternative: a `codex app-server` of its own for each query.
- **AL-2** Coming back to a chat counts like opening it: after a change of tab, Screen or window, once the pane has been in view for a second. Alternative: only opening the chat.
- **AL-3** The composer shows every window that applies to all models, and the window of a single model or group only from 75 % on, with its name. Alternatives: the window with the highest share whatever it applies to, only limits for the model of the chat, or the row that Claude's server marks for a single indicator.
- **AL-4** The plan has the short name from the answer about the limits. Alternative: a second Claude process that knows the tier and whose answer names the account.
- **AL-5** The quotas of Antigravity for models of other providers are left out. Alternative: show them in the details.
- **AL-6** The setting is called `agents.showLimits`. Alternative: another name. It is stored in the user's configuration, so it should be settled before a release.
