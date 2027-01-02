# Security

Splitty is a terminal: whoever controls it runs commands as you. This document
describes what Splitty protects against, what it does not, and how to report a
problem. Every guarantee names the test or the code that enforces it; the
history of individual findings is in
[`docs/security/findings.md`](docs/security/findings.md).

## Reporting a vulnerability

Please report vulnerabilities privately through
[GitHub's private vulnerability reporting](https://github.com/npgrosser/splitty/security/advisories/new),
not in public issues. Include what you did, what happened and which version
you used. Fixes go into the latest release only.

## Threat model

Splitty defends against:

- **Web pages and the network.** The terminal service has no TCP listener;
  its local sockets and owned pipes are not reachable by web pages.
- **Other users on the same machine**, as far as file permissions and loopback
  networking allow.
- **Untrusted terminal output**: escape sequences and links printed by build
  tools, remote hosts or package scripts.
- **Shared templates** that carry commands.

Splitty does **not** defend against:

- **Processes running as your user.** They can drive the multiplexer through the
  control socket or edit Splitty's configuration directly, just as they can
  edit `~/.bashrc`. Separating them needs an OS sandbox.
- **Tampered downloads** beyond what checksums and build provenance can show.
  The binaries are not code-signed (see [Releases](#releases)).

## Network boundary

The [connection diagrams](docs/networking.md) show the runtime paths, listeners
and lifetime boundaries summarized here.

- The app's local connections use in-process channels (Linux, macOS) or the
  pipes of its own `wsl.exe` child (Windows). They start no terminal-service TCP listener
  and never adopt an independently started daemon
  or its keeper sessions.
- The app of a release asks GitHub once a day for the newest release, and
  downloads nothing ([what is sent](docs/networking.md#the-check-for-a-newer-release)).
- Explicit daemons accept UI clients on a private owner-only Unix socket.
  Endpoint paths reject symlinks, stale cleanup checks identity, and both ends
  verify peer ownership (`crates/splitty-server/src/native/endpoint.rs`).
  Owned group-writable ancestors such as `~/.local` with mode `0775` are
  supported without changing their permissions. Native endpoint operations
  and daemon discovery/log access use retained private directory handles;
  the final directory stays `0700`, and socket/lock files stay `0600`.
  Symlinks, foreign-owned directories and non-sticky world-writable ancestors
  are refused. A group writer can still disrupt path availability.
- While the desktop app is open, the private socket of its backend admits
  clients of the same account beside the app, above all one that has logged in
  over SSH: they see and use its Screens
  ([Your open Screens on another device](docs/open-screens.md)). The checks are
  those of a daemon's socket. Such a client reads and writes terminals,
  scratchpads and viewer documents. It gets nothing of the app's hosts, forwards,
  SSH questions and skills, and changes no settings
  (`crates/splitty-server/src/service/catalog.rs`, `Role::Device`).
  `remote.reachOpenScreens` turns this off for running apps as well. That is a
  choice and no boundary, since every process of the account can change the
  settings. People who share an account see each other's open Screens.
- Remote connections use SSH exec stdio to the host's private native socket.
  Validated targets cannot inject SSH options. Native negotiation verifies
  the expected daemon instance and protocol before application input.
- The Android app has an SSH client of its own
  (`crates/splitty-mobile/src/ssh.rs`). It sends no login before the host's key
  matches its pin or the user confirmed it, and a changed key ends the attempt.
  Passwords and one-time codes are asked for each connection and not stored.
  It reads no SSH configuration and rejects every channel a host opens. The
  device's key is a P-256 key made in the Android key store, which signs logins
  and does not hand the private half out. The app's directory has its public
  half only. A key the key store has lost is replaced at the user's request,
  not silently. It signs only for 15 minutes after a fingerprint or the device's
  PIN, pattern or password, and the app itself locks at its start and after five
  minutes in the background. Within these times, whoever holds the unlocked
  device can use the hosts that accept it.

Reverse-share admissions coordinate through a private
per-user reservation registry across configuration directories. Ambiguous
worker identity, corrupt records and unsupported namespace views fail closed.
Linux requires the initial PID/user namespaces, a matching root mount view and
verified persistent filesystem semantics for the account-home registry. Unsupported container/mount/filesystem
views fail before binding; an isolated network namespace alone does not establish
shared reservation authority among all processes that can reach its loopback.
Native desktop and daemon transports do not require this registry.
Live internal-listener claims from older processes of the same user remain
reserved against sharing; this version creates only share reservations.
The registry is rooted in the OS account's persistent home, independently of
`HOME`, XDG and Splitty configuration overrides: `.local/state/splitty/exposure`
on Linux or `Library/Application Support/Splitty/exposure` on macOS. Its ancestor
walk rejects symlinks, foreign owners and non-sticky group/world-write bits; the
owned final directory is `0700` and its single-link regular files are `0600`.
Consequently, a `0775` `.local` can be valid for a native client endpoint while
being refused for reverse sharing. Splitty does not change
shared parent modes. Pinning a directory for one process cannot establish that
a later process uses the same registry after an ancestor is renamed; relaxing
this rule requires a shared authority across those processes, not only safer
individual file operations.
A positively different immutable process birth identity in the same verified
machine/boot/PID view permits release of the old worker generation. UID changes,
unknown publication state and elapsed time do not. Cleanup bookkeeping exhaustion
keeps admission closed rather than forgetting unresolved persisted claims.
Windows and WSL refuse reverse sharing until a shared localhost reservation
authority exists; forward-to-local development ports remain supported. This registry does not constrain
other forwarding tools run by the same OS user.

Legacy daemon migration requires an explicit update confirmation. On Linux,
the installed backend verifies the private owner socket, process generation and
compatible keeper coverage before offering migration, then repeats those checks
before signalling a retained pidfd. Daemon-owned PTY masters block migration,
including terminals absent from the workspace snapshot. It never sends a
session-ending command or escalates to a forced kill. This is a bounded preflight,
not a freeze of other clients: the preservation promise covers the checked
keeper-backed sessions. Unsupported identity checks or platforms refuse the
operation; an ambiguous SSH result never automatically replays it. The proof
stays in native code and grants no renderer-selected process or endpoint access.
Implementation and regressions: `crates/splitty-server/src/host/migration.rs`,
`crates/splitty-server/tests/daemon_lifecycle.rs` and
`crates/splitty-remote/src/tunnel/supervisor.rs`.

The owner control router and grant routers require JSON `Content-Type` for JSON
request bodies; other content types are rejected with 415 before mutation
(`crates/splitty-server/src/control/operation.rs` and `control/jobs.rs`). The owner router excludes
host-directory, settings, build and command-dispatch catalog routes; native
operations use their assigned connection role.

## Desktop app

The desktop draws its own interface. Code from a host or pane never runs as
part of that interface. Web pages and trusted HTML files use separate engines.

- **Editing a file** in a viewer pane writes only the file that the pane names,
  or a new one in a folder that it names, and only on the save of the user in
  that window. The control socket, agent grants and programs in a pane have no
  way to it. A save names the version that the user has seen, and another one is
  refused. The new text is never in a log, and a temporary file has the
  permissions of the old one before it holds any of it. Unsaved text stays in the
  memory of the app.
- **Arranging files** in an explorer takes the same way: only the window that
  shows the folder can move, rename or create entries, and only the user's drop,
  name, choice or command makes it ask, or the assistant of that window once its
  gate has let the step through. Nothing is replaced or deleted by it, except that
  on a file system without an exclusive rename another program can take the name
  in the moment between the look and the rename.
- **Transfers of an explorer** start with a drop, a paste or a choice of the user
  in it. The assistant can start a download, and never names what is uploaded: it
  only opens the dialog of the system. An upload goes to the machine of that
  explorer alone and replaces only the files that the user was asked about, in the
  version that they had then. Links are not followed. A download writes a new file or folder into the download
  folder; the names in it come from the host and are made safe for this computer
  first, so that none of them leads out of it.
- **Drags out of the window** offer a copy and nothing else, and only of what the
  user drags. Nothing of a host is read before the user has let go over a program
  that takes it. That program gets the files under the same safe names, each in the
  one version that was promised, or an error.
- **Viewer panes** open HTML and Markdown without scripts or local file loads.
  A file or folder grant in the window allows static local resources for HTML.
  A file grant uses its parent tree. A directory grant covers all HTML files
  and resources under it, including future writes. The owning service checks
  the file version and walks the directory tree without following symlinks.
  It can supply bounded raster images, stylesheets, fonts and scripts. The
  engine receives embedded data. It has no direct access to the directory.
  On Linux only local raster images are shown.
- **Running documents** require an explicit grant in this window and on this
  connection. A program writing a trusted file or a library it loads can run
  JavaScript on Windows and macOS. **Auto-run trusted HTML files** starts
  verified files in sight by default. When off, use **Run scripts** after
  trusting the document. Revocation and disconnect stop affected documents.
  The document runs in the system's web engine, in processes of its
  own, without network, windows, devices or any way to the app, whatever its
  content asks for. One policy (`crates/splitty-gpui/src/web_view/policy.rs`)
  is sent as the document's headers, and each engine (`windows.rs`, `macos.rs`
  beside it) refuses the same again. `crates/splitty-gpui/tests/web_view.rs`
  runs a hostile document in the real engine against listeners on the host.
  What remains: a document can use the processor, can show anything in its pane, may put text on the
  clipboard when the user clicks in it, reads files that the user picks for it
  (on Windows only), and relies on the engine, which the system updates.
- **Speech** goes to OpenAI, with a key that is in the credential store of the
  computer and never in a file, a log or the environment of a pane. The
  microphone opens for a recording that the user starts, and for as long as
  the assistant listens in their window. A detector of speech on the computer
  leaves out the silence. Everything that is said meanwhile goes to the
  service, also what was meant for somebody else. It closes while another
  window is in front and during a dictation. The assistant can close it, but
  only the user opens it (`crates/splitty-voice/src/ear.rs`). No program,
  agent, page or host can start a recording or address the assistant.
- **A sign-in with ChatGPT** is in the same place as the key, and like that in no
  file, log or environment. The user signs in on the pages of OpenAI in their
  browser. The answer comes to a port of `127.0.0.1` that is open only meanwhile,
  and counts only from the browser that the app has opened, with the secret of
  this sign-in, the proof of who has begun it (PKCE) and an identity that OpenAI
  has signed for it
  (`crates/splitty-voice/src/plan.rs`). What is kept is good for the model on the
  plan of the user and for nothing else in their account. It is used only for the
  assistant and only by this app. Signing out ends it at OpenAI, and so does
  disconnecting Splitty in the settings of ChatGPT.
- **The assistant is experimental and off** until the user turns it on in the
  settings, which say what it can do and what can go wrong.
- **The assistant acts through a fixed list.**
  `crates/splitty-client-core/src/assistant/` decides without a model which
  actions exist, what has to be in view first and what counts as a yes. Its
  gate (`gate.rs`) sorts every command, key and message. What only shows
  something begins. What is known to do harm waits for the user, also behind
  another program or in quotes: it deletes, publishes, deploys, needs
  administrator rights, interrupts an agent or takes its safeguards. A second
  model judges the rest, such as all that runs the code of a project. It gets
  the user's own words, the action and its place, each apart from the others,
  but nothing that the first one has read. What keys write is looked at like a
  command, and a shell at its prompt gets none of it. A key such as Enter means
  what the terminal shows: that text goes along only where the user has allowed
  reading for all times, and otherwise they decide. The key is judged when it is
  next. A judgement and a yes hold only while the terminal shows the same, and
  a yes only for what the user had before them by then. Where that keeps
  changing the question says so, and that the key goes to whatever is there.
  Only an action that was asked for and can be undone begins then, and without
  an answer the user decides. What remains: a judgement can be wrong, so can a
  command whose harm no rule knows, text in a terminal can mislead the one
  about a key, a user can agree to something they have not read, and what they
  allowed it to read is at the service. That can be a picture of the window or
  a pane, which shows all that is in view there, also a draft. The window's own
  renderer draws it
  (`crates/splitty-gpui/src/workspace/screenshot.rs`), so it holds nothing of
  other programs. What it looks up on the web is a question of its own to the
  service, which reads the pages. The question is judged like a command, since it
  could carry something away. The answer is data: what follows from it passes the
  same gate, where the judge does not see it and knows only the user's words. A
  page can still mislead the assistant about a version or a command that looks
  harmless. A setting turns the search off. A skill is a file with which the user
  tells the assistant how a tool of theirs is used. Only the configuration folder
  counts, never a project or a host, and links in it are not followed. The service
  gives skills to windows on this computer, and not to the control socket, grants
  or relays. What a skill leads to passes the same gate. The assistant writes one
  only after the user has had its whole text in view, and a command that names the
  folder and does more than read waits for them, as does a file that would be moved
  into it or out of it. A program with
  the rights of the user can write one as well, as it can change any other file of
  theirs. What a tool shows, such as a mail, can mislead the assistant like any
  text in a terminal. *Ask every time* in the settings leaves every decision to
  the user.
- **Links in terminals** open only as bounded absolute `http(s)` URLs, and only
  on a click; every other scheme is dropped
  (`crates/splitty-client-core/src/external_links.rs`, with unit tests).
- **Links in rendered documents** are followed only by a click of the user: an
  absolute `http(s)` URL to the browser, a path to a viewer pane, which runs
  nothing, and a heading to its place. Every other scheme is dropped, and a
  tooltip shows the target (`document_link` in the same file;
  `crates/splitty-gpui/src/workspace/viewer/links.rs`).
- **Editor and folder hand-offs** that a process in a pane requests open only
  after **Open** in the window's notice; preferences choose an editor but never
  allow a launch (`crates/splitty-client-core/src/native_workspace/editors.rs`).
- **WSL** on Windows (`crates/splitty-gpui/src/startup/wsl.rs`). A distribution
  whose default user is root is refused
  (`root_other_architectures_and_other_distributions_are_refused`). The backend's
  traffic uses the owned `wsl.exe` pipes with no port or bootstrap text parsing;
  on exit the app ends only its own bridge, never the distribution or unrelated
  WSL work.

## Terminal output

- **Clipboard (OSC 52).** Reads are always denied; writes are allowed by default and can be disabled with
  `terminal.allowOsc52Write=false`; payloads over 64 KiB are dropped. In
  the app: `crates/splitty-gpui/src/terminal_engine.rs` (tests
  `clipboard_writes_are_refused_until_allowed_and_reads_always`,
  `clipboard_writes_are_bounded_valid_live_and_for_the_standard_clipboard`).
- **Links** are scheme-checked: in the app by
  `crates/splitty-client-core/src/external_links.rs`.
- **Templates** that carry commands show them and need confirmation before
  anything runs: in the app **Run displayed commands**
  (`crates/splitty-gpui/src/workspace/templates.rs`).

## Local files and the control socket

### Managed-job agent scopes

`splitty agent create` provisions a separate private Unix socket whose listener
identifies an agent grant. It exposes job operations only, filters every read by
current ownership, and authorizes writes at execution time. An anchor permits adding
a tab/split beside a terminal, never reading or typing into that terminal. Grants do
not inspect `sudo` prompts or infer authority from process names, pane IDs or cwd.
Reclaim a job before privileged manual use; revoke/transfer closes the previous
grant's access, including pending readers and queued input, without killing the job.

This boundary does not isolate processes of the same OS user from owner sockets,
peer grants or configuration files. Launched programs execute as the server user,
outside any sandbox imposed only on the invoking agent process. Granting a generic
launch tool is therefore command-execution authority. Scoped CLI discovery fails
closed, and agent-owned jobs inherit their grant socket rather than the owner socket;
neither carries a reusable network credential. The UI remains a trusted-user client.
See [managed terminal jobs](docs/cli-jobs.md) for setup and lifetime semantics.

- The configuration directory is 0700, private files 0600, written
  atomically (`ensure_private_dir_creates_and_repairs_0700`,
  `write_private_file_is_0600_in_a_0700_directory`).
- Shells get the path of a Unix control socket, never a credential
  (`spawn_session_calls_create_with_env_vars`). The socket is 0600 inside a 0700
  directory, checks the peer's user id, and offers the owner control route set only
  (`control_socket_is_private_to_the_owner`,
  `control_socket_cannot_reach_privileged_endpoints`). As described in the
  threat model, this keeps credentials out of environments and logs; it is not
  a boundary against your own processes. A daemon's control socket is
  `daemon.sock` in its run directory (`$SPLITTY_CONFIG_DIR/run` or
  `<user data dir>/splitty/run`), every other server's `<pid>.sock`.
- In daemon mode each session runs in a keeper process with one Unix socket in
  `keepers/` below the run directory, under the control socket's rules: a 0700
  directory, a 0600 socket, the peer's user id checked by the keeper and by its
  controllers (`the_directory_is_private`,
  `peers_of_another_or_an_unknown_user_are_refused`). A keeper socket carries the
  authority of the owner socket over its terminal (input, output, hang-up);
  like the owner socket it is outside the scoped agent
  boundary, and any process of the same user can claim a keeper. Keepers open
  no network socket and hold no credential; no
  session's environment names a keeper socket
  (`a_shell_outlives_stop_restart_update_and_crash_of_its_daemon`).

## Releases

- Release binaries are **not code-signed**; macOS builds are ad-hoc signed.
  Each release ships `SHA256SUMS` and GitHub build provenance attestations:

  ```sh
  sha256sum -c SHA256SUMS --ignore-missing   # macOS: shasum -a 256 <file>
  gh attestation verify <file> --repo npgrosser/splitty
  ```

- CI checks dependencies on every push and weekly (`cargo deny`, plus `pnpm audit` for architecture tooling),
  and Dependabot proposes updates. Exceptions are documented with a reason in
  `deny.toml` and `architecture/pnpm-workspace.yaml`.

## Known limitations

- Processes of your own user are not isolated from Splitty (see the threat
  model).
