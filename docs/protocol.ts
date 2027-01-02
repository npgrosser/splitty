/**
 * Splitty wire reference for native clients, the CLI and the terminal service.
 * Rust protocol types are authoritative where this reference differs.
 * Each client connection carries JSON session/mux messages and binary terminal
 * output in native transport frames. The owner control socket carries its
 * restricted operation set with HTTP framing over a private Unix socket.
 * The server owns workspace state and PTY lifetime. Connections have independent
 * attachments; several clients may observe and modify the same Screen.
 */

// ============================================================================
// 0. GLOSSARY
//
// These terms have precise meanings in Splitty. Do not use them interchangeably.
//
// Session    A PTY process (shell, nvim, htop). Lives on the server.
// Pane       A UI viewport in the layout. References a Session.
// Slot       Leaf node in the layout tree. Contains 1..n Panes (stack).
// Split      Branch node in the layout tree (horizontal or vertical).
// Screen     Top-level container. Own layout tree + ownership. ATTACH TARGET.
// Workspace  All Screens together. The complete server-side state.
//
// "Attach" always means attaching a client to a SCREEN, never to a Session.
// A Session is an implementation detail inside a Pane.
// ============================================================================

// ============================================================================
// 1. DOMAIN MODEL
//
// The domain model describes the server-side state. The client renders it
// from server state; the server owns persistence.
// ============================================================================

// --- Ownership ---

/**
 * Legacy per-Screen ownership labels retained in the wire reference.
 * Session lifetime follows the service mode: embedded sessions end with the
 * service; daemon sessions survive client disconnects in keepers.
 */
type OwnershipMode = "client-owned" | "server-owned";

/**
 * The private socket of a desktop app's helper, run/d/<instance>/s, for
 * processes of the same account. A 4-byte big-endian byte count precedes the
 * one JSON request of a connection (up to 4096 bytes) and its reply (up to
 * 1 MiB). describe asks which Screens are open and ends there. After enter the
 * connection is that of a client on another device (role Device: what a client
 * at a host may do, without changes of settings), and after resume that of an
 * application, which takes over a desktop whose own one was lost. A desktop
 * that admits no devices (remote.reachOpenScreens) refuses the first two, and
 * one of an earlier version does not know them.
 */
type DesktopRequest =
  | { op: "describe" }
  | { op: "enter"; instance: string; device: string }
  | { op: "resume"; instance: string; lost?: true };

interface DesktopReply {
  instance: string | null;
  error: string | null;
  /** Always empty. An application of an earlier version reads it. */
  screens: [];
  desktop?: OpenDesktop;
}

/** A desktop app that is open on a computer, as remote-handshake names it in
 * `desktops`, oldest first. Untrusted data of that host. */
interface OpenDesktop {
  instance: string; // 32 lowercase hex characters
  version: string;
  protocol: number;
  transportVersion: number;
  pid: number;
  startedAt: string;
  screens: { id: string; name?: string; panes: number }[];
}

// --- Layout Tree ---

/**
 * A node in the layout tree. Either a Split (branch) or a Slot (leaf).
 *
 * ```
 * Screen "dev"
 *   └── Split H [0.5, 0.5]
 *       ├── Slot [pane-editor]
 *       └── Split V [0.6, 0.4]
 *           ├── Slot [pane-backend, pane-logs]   ← stack (multiple panes)
 *           └── Slot [pane-shell]
 * ```
 */
type LayoutNode = SplitNode | SlotNode;

interface SplitNode {
  type: "split";
  id: string;
  /** Split direction. "horizontal" = children side by side, "vertical" = stacked top/bottom. */
  axis: "horizontal" | "vertical";
  children: LayoutNode[];
  /** Relative sizes, must sum to 1.0. Length matches children. */
  sizes: number[];
}

interface SlotNode {
  type: "slot";
  id: string;
  /** Pane IDs in this slot. Multiple = tabbed stack. At least 1. */
  paneIds: string[];
  /** Which pane is visible in the stack. Defaults to first. */
  activePaneId?: string;
}

// --- Floating ---

/**
 * A floating window overlay. Contains its own layout tree (can be a
 * single Slot or a full Split tree).
 */
interface FloatingEntry {
  id: string;
  root: LayoutNode;
  /** Viewport units: all components finite, w/h positive. Negative origins
   * and sizes above 1 are valid; clients may clamp only their presentation. */
  bounds: { x: number; y: number; w: number; h: number };
}

// --- Pane & Session ---

/**
 * A Pane is a UI viewport in the layout. It references a Session (the
 * underlying PTY process). Pane ≠ Session: a Pane is layout, a Session
 * is a process. This separation enables future features like session
 * reuse and detached sessions.
 */
interface PaneState {
  id: string;
  jobId?: string;
  sessionId?: string;
  title?: string;
  cwd?: string;
  /** A host of an earlier release may still send the removed "webview"; windows read it as "terminal". */
  role?: "terminal" | "viewer";
  /** Only on a pane of the role "viewer", which has no sessionId. */
  viewer?: ViewerState;
}

/**
 * The document of a viewer pane (servers with "viewer-v1", see `viewer-panes`).
 * The pane's title is the file's name or the text's title, its cwd the file's
 * directory or the text's `cwd`. Windows give the viewer panes they create IDs
 * of the form `viewer-<16 hex>`. The content is read with `viewer.read`.
 */
interface ViewerState {
  source: ViewerSource;
  /**
   * The terminal pane it was opened from, or that showed it again last; kept
   * when that pane closes.
   */
  originPaneId?: string;
  /**
   * The viewer pane it was opened from, or that showed it again last, such as
   * a folder. Absent when a terminal did, or for a new tab without `beside`;
   * kept when that pane closes. When the document leaves its slot as the
   * active pane, this pane becomes active if it is there, else the origin.
   */
  openerPaneId?: string;
  /**
   * Starts at 1; rises when `open_viewer` shows the same file again or gives
   * the pane a new text with `replace`.
   */
  revision: number;
  /**
   * The pane's annotations with their threads, in creation order, absent
   * while there are none (servers with "viewer-annotations-v1", see
   * `viewer-annotations`). Snapshots carry them; GET /api/mux/state and
   * GET /api/mux/screen/{id} leave them out, with the two fields below; an
   * agent reads what the user handed over with GET /api/viewer/comments.
   * They live and end with the pane, and stay when the pane gets a new text.
   */
  annotations?: ViewerAnnotation[];
  /**
   * The highest number the server gave an annotation of the pane, absent
   * while 0; a number is never given twice in a pane.
   */
  lastAnnotationNumber?: number;
  /**
   * The process waiting for the user's verdict on the document (`splitty
   * review`), absent while none waits. Set and cleared by the server alone,
   * never in state.json.
   */
  reviewWait?: ReviewWait;
}

/**
 * A remark a window made on a viewer pane's document, with its thread. The
 * server stores the window's fields as they came and never interprets their
 * text. A pane holds at most 100, with at most 262,144 bytes of quote,
 * prefix, suffix, body, replacement, replies and reply titles over all. The
 * kinds "question" and "delete" of earlier builds are read as "comment" and
 * as "change" with an empty replacement, and never written.
 */
interface ViewerAnnotation {
  /** "ann-" and 16 lowercase hex characters, chosen by the window; unique within the pane. */
  id: string;
  /**
   * Given by the server when it adds the annotation, lastAnnotationNumber + 1,
   * and kept when a window replaces it; never in put_annotations.
   */
  number?: number;
  /** "change" suggests a replacement of the passage; an empty one, its deletion. */
  kind: "comment" | "change";
  /** The remark, at most 16,384 bytes of UTF-8; a comment needs one that is not only whitespace. */
  body?: string;
  /** The suggested text of a "change": required, at most 16,384 bytes; "" suggests deleting the passage. */
  replacement?: string;
  /** The passage; absent for a general comment, which is a comment. */
  target?: AnnotationTarget;
  /** Absent while open ("open" is read as absent); only a window resolves or reopens. */
  status?: "resolved";
  /**
   * The user handed the annotation over; only mark_sent sets it. A window that
   * changes it puts it without, and the server drops it from a changed or new one.
   */
  sent?: true;
  /**
   * The thread in the order its replies were added, at most 50, absent while
   * empty. Kept by the server: never in put_annotations, kept when a window
   * replaces the annotation, gone with it.
   */
  replies?: AnnotationReply[];
}

/** A reply in an annotation's thread. */
interface AnnotationReply {
  /** "rep-" and 16 lowercase hex characters: the window's for the user's, the server's for an agent's. */
  id: string;
  /**
   * A window writes the user's replies only (put_replies); an agent's come
   * through POST /api/viewer/comments/reply and stay as written.
   */
  author: "user" | "agent";
  /** At most 16,384 bytes of UTF-8, not only whitespace. */
  body: string;
  /** The user handed the reply over, by mark_sent alone; the user's replies only. */
  sent?: true;
  /**
   * An agent's reply only: the caller's pane and the title the server knew
   * for it, at most 256 bytes (the pane's title, else its process's, else its
   * OSC title, else "agent").
   */
  from?: { paneId: string; title: string };
}

/** A process waiting for the user's review of a viewer pane's document. */
interface ReviewWait {
  /** "wait-" and 16 lowercase hex characters, chosen by the server. */
  id: string;
  /** The pane of the waiting process. */
  paneId: string;
  /** That pane's title, chosen as an agent reply's `from.title`. */
  title: string;
}

/** A passage, found again by its quote; the lines only order and label it. */
interface AnnotationTarget {
  /** viewer-diffs-v1. startLine and endLine still index the patch source. */
  diff?: { path: string; side: "old" | "new"; line: number };
  /** Which text the quote was taken from. */
  view: "source" | "rendered";
  /** The selected text: not empty, at most 16,384 bytes. */
  quote: string;
  /** Context before and after the quote in that text, each at most 256 bytes ("" for none). */
  prefix: string;
  suffix: string;
  /** 1-based source lines when annotated: 1 <= startLine <= endLine <= 10,000,000. */
  startLine: number;
  endLine: number;
}

/** viewer-diffs-v1. With neither staged nor base, compare worktree to index.
 * A base is a commit name or ID, mutually exclusive with staged. */
interface GitComparison {
  directory: string;
  staged?: boolean;
  base?: string | null;
  /** branch-changes-v1, excludes staged. Compare the working tree with the
   * commit at which its branch left another one: the branch that `base` names
   * (local, then of a remote), or without it the nearest main branch. Those are
   * the one that refs/remotes/origin/HEAD names, local and of origin, else main
   * and master, else in a linked worktree the branch of the main checkout. On
   * one of them, without any, and with base "HEAD", compare with the last
   * commit. New files count with their content. The record then names the top
   * folder of the checkout. Only operations have `branch` here: in a record it
   * is beside `diff` (ViewerSource). */
  branch?: boolean;
}

/** branch-changes-v1. Where a checkout stands. */
interface CheckoutStanding {
  /** The branch that is checked out, if one is. */
  branch?: string;
  /** The commit at which it left the branch `name`, with the commits that only
   * it (`ahead`) and only the other one (`behind`) has since. Absent where the
   * last commit is what a comparison begins with. */
  since?: { name: string; commit: string; ahead: number; behind: number };
  /** Further main branches to compare with, such as origin/main beside main. */
  others?: string[];
}

type ViewerSource =
  /**
   * A file on the server's machine, read when a window shows it. `more` holds
   * the other pictures of a pane with several, of which `path` is the first; a
   * client that does not know it shows that one.
   */
  | { kind: "file"; path: string; more?: string[] }
  /**
   * A text the server keeps in the pane record (and state.json). Snapshots,
   * GET /api/mux/state and GET /api/mux/screen/{id} leave `text` out.
   * `format` "markdown" renders it as a Markdown document; plain text without
   * it. `splitty review --text` sets it unless `--format text`; terminal
   * selections never do. Any other value rejects the op.
   *
   * With `page`, which servers with `viewer-pages-v1` write, the pane shows
   * the web page at the address `text`; then `text` stays in snapshots, and
   * `format` is absent. A client that does not know `page` shows the address.
   */
  | { kind: "text"; title: string; text?: string; format?: "markdown"; page?: true;
      diff?: Omit<GitComparison, "branch">;
      /** GitComparison.branch. It is beside `diff` because earlier versions
       * refuse a record with a field there that they do not know. They ignore
       * it here and show an ordinary comparison. */
      branch?: true;
      /** GitComparison.base instead of the one in `diff`, for a name that
       * earlier versions do not compare with: longer than 128 bytes, or with
       * other characters than ASCII letters, digits and - . _ / ~ ^. */
      base?: string };

/**
 * A document as `open_viewer` names it: as in the record, but a page is a kind
 * of its own, which servers without `viewer-pages-v1` refuse, and so are 2 to
 * 100 different pictures (png, jpg, jpeg, gif, webp, svg), which earlier servers
 * refuse too. The server makes
 * the record's title from the address: an absolute http or https URL with a
 * host, without user name and password, at most 4096 bytes, and without
 * spaces, backslashes and the characters that a file path must not have.
 */
type OpenedDocument =
  | ({ kind: "diff" } & GitComparison)
  | { kind: "file"; path: string }
  | { kind: "pictures"; paths: string[] }
  | { kind: "text"; title: string; text?: string; format?: "markdown" }
  | { kind: "page"; address: string };

/**
 * A Session is a PTY process managed by the server.
 */
/** Session launch environment (not client-supplied protocol fields):
 * TERM=xterm-256color, COLORTERM=truecolor, SPLITTY_SESSION_ID and, when bound,
 * SPLITTY_PANE_ID/SPLITTY_SCREEN_ID. Ordinary sessions get SPLITTY_SOCK; agent jobs
 * get only SPLITTY_AGENT_SOCK, never reusable credentials. If an installation-local
 * CLI is available, PATH includes its directory and SPLITTY_CLI_DIR names that
 * non-secret directory for supported shell startup. Inherited hints are replaced
 * or removed; no shell config/global install or already-running shell is modified.
 */
interface SessionState {
  /** Server-derived display text. */
  displayTitle?: string;
  /** For the server: the process that set the display title itself, 0 if none did. */
  titleProcess?: number;
  /** Known non-base-shell foreground process; false after exit. */
  busy?: boolean;
  restoreMode?: "replay" | "shell" | "close";
  id: string;
  jobId?: string;
  restartPolicy?: "shell" | "never";
  /** An interactive agent owns the PTY root. Contains no restart instructions. */
  agentRoot?: boolean;
  shellProfileId?: string;
  command?: string;
  /** The folder of the program in the foreground. */
  cwd?: string;
  /** Where a split or tab beside it starts: the folder of its shell, or without
   * one the folder it was started in. Absent from an older server. */
  shellCwd?: string;
  shell?: string;
  status: "starting" | "running" | "exited";
  exitCode?: number;
  /**
   * The session's scratchpad (session-scratchpad), at most 64 KiB of UTF-8;
   * absent while empty. Only screen snapshots over a client connection carry it:
   * GET /api/mux/state and /api/mux/screen/{id} leave it out.
   */
  scratchpad?: string;
  /**
   * Raised by every accepted set_scratchpad, also an emptying one
   * ("scratchpad-versions-v1"); absent while 0, and left out where
   * `scratchpad` is.
   */
  scratchpadVersion?: number;
  /**
   * The session's root program status record (ProgramStatusRecord), absent
   * while it holds none. Only GET /api/mux/state and /api/mux/screen/{id}
   * carry it; screen snapshots over a client connection leave it out, where
   * ProgramStatusChanged carries the records.
   */
  programStatus?: ProgramStatusRecord;
  /** The process at the root of the terminal while it runs; carried like
   * `programStatus`, by the two replies only. */
  processId?: number;
}

// --- Screen (top-level) ---

/**
 * Complete state of a single Screen. The server holds one ScreenState
 * per screen. This is sent as a snapshot on mux.resync.
 */
interface ScreenState {
  id: string;
  name?: string;
  revision: number;

  root: LayoutNode;
  floating: FloatingEntry[];

  panes: Record<string, PaneState>;
  sessions: Record<string, SessionState>;
  /** Snapshot-only projection; persisted authoritative jobs are workspace-wide. */
  jobs?: Record<string, Pick<ManagedJobRecord, "jobId" | "state" | "error" | "result">>;
}

/**
 * Top-level server state: multiple screens, one active.
 */
interface WorkspaceState {
  screens: Record<string, ScreenState>;
  activeScreenId?: string;
  screenOrder: string[];
  /** Absent in workspaces written before managed jobs. */
  jobs?: Record<string, ManagedJobRecord>;
}

interface JobLaunch {
  requestId: string;
  argv: string[];
  cwd: string;
  name?: string;
  placement:
    | { kind: "screen" }
    | { kind: "tab"; screenId?: string; paneId?: string }
    | { kind: "split"; screenId?: string; paneId?: string; direction: "left" | "right" | "above" | "below" };
  newScreenId?: string;
  newPaneId?: string;
  background?: true;
}

/** Where a launch comes from, as its client says: a label that proves nothing and
 * grants nothing. At least one of the two; `agent` is "<tool>:<id>". */
interface JobStarter {
  paneId?: string;
  agent?: string;
}

/** Public intent; the server adds trusted principal metadata before reduction.
 * Lifecycle facts and owner changes cannot be submitted as arbitrary mux ops. */
type ManagedJobOp =
  | ({ type: "create_job" } & JobLaunch)
  | { type: "stop_job" | "forget_job"; jobId: string };

/** Persisted metadata only: no running process handles, output or grant sockets. */
interface ManagedJobRecord {
  jobId: string;
  launch: JobLaunch;
  screenId: string;
  paneId: string;
  sessionId: string;
  createdBy: string | null;
  owner: string | null;
  startedFrom?: JobStarter;
  createdAt: number;
  startedAt: number | null;
  endedAt: number | null;
  state: "starting" | "running" | "stopping" | "exited" | "failed" | "interrupted";
  result: { exitCode: number | null; signal: string | null };
  error: string | null;
  forgotten: boolean;
}

/** POST /api/jobs takes JobLaunch & {startedFrom?: JobStarter} ("job-wait-v1", never
 * from an agent socket) -> 201 after a spawn, 200 for successful idempotent replay,
 * whichever starter the replay names.
 * GET /api/jobs -> {capabilities: ["managed-jobs-v1", "job-wait-v1"], jobs: ManagedJob[]}.
 * GET /api/jobs/{jobId}; POST .../stop return ManagedJob.
 * POST .../input takes {data: string}, at most 16 KiB; POST .../forget takes {}.
 * All are available on trusted TCP/owner sockets and filtered agent sockets. */
interface ManagedJob {
  jobId: string; requestId: string; screenId: string; paneId: string; sessionId: string;
  argv: string[]; cwd: string; name: string | null;
  createdBy: string | null; owner: string | null;
  /** Always null on an agent socket. */
  startedFrom: JobStarter | null;
  createdAt: number; startedAt: number | null; endedAt: number | null;
  state: ManagedJobRecord["state"];
  exitCode: number | null; signal: string | null; error: string | null;
  /** What the terminal knows about the program: its process while it runs, the last
   * title it set and its root status record. */
  processId: number | null; title: string | null; programStatus: ProgramStatusRecord | null;
}

/** GET /api/jobs/{jobId}/wait?waitMs=0..30000&since=... ("job-wait-v1"). Answers as soon
 * as the job has an outcome that `since` does not know, else after `waitMs` with null.
 * `done`, `error` and `blocked` count once they have stood for 1 s, `idle` after 15 s. */
interface JobWait extends ManagedJob {
  outcome: "ended" | "done" | "error" | "blocked" | "idle" | null;
  /** The status of this answer, for `since` of a later wait for the same job. Opaque. */
  cursor: string;
  /** With "blocked" the blocked record, also that of a part of the program. */
  programStatus: ProgramStatusRecord | null;
}

/** GET /api/jobs/{jobId}/logs?cursor=...|tail=...&limit=...&waitMs=...&format=text|raw */
interface JobLogs {
  data: string; encoding: "utf8" | "base64";
  nextCursor: string | null; oldestCursor: string | null; endCursor: string | null;
  lostBytes: number; hasMore: boolean; state: ManagedJobRecord["state"];
  outputComplete: boolean; outputAvailable: boolean;
}

/** Owner Unix socket only: POST /api/agents {name, anchor?}; GET /api/agents
 * returns {agents: AgentGrant[]}; GET /api/agents/{agentId}; POST .../revoke {}.
 * POST /api/jobs/{jobId}/owner {agentId: string|null} transfers/reclaims a job. */
interface AgentGrant {
  agentId: string; name: string; socket: string;
  anchor: {screenId: string; paneId: string} | null; revoked: boolean;
}

interface JobControlError {
  code: string; error: string;
  requestId?: string; jobId?: string; screenId?: string; paneId?: string; sessionId?: string;
}

// ============================================================================
// 2. CLIENT → SERVER MESSAGES
//
// Sent by the client over a client connection. Two categories:
// - Session messages: PTY I/O (attach, detach, input, resize)
// - Mux messages: Layout operations (split, move, etc.)
// ============================================================================

// --- Session Messages ---

/** Attach to an existing PTY session (resubscribe to output). */
interface SessionAttach {
  type: "attach";
  /** Opt into ordered sizes and snapshots if welcome includes terminal-state-v1.
   * Without a snapshot before attached, treat the initial bytes as legacy replay. */
  terminalState?: boolean;
  id: string;
  cols?: number;
  rows?: number;
}

/** Request replacement on an opted-in stream. No resize or new attached event.
 * When state cannot be represented the existing stream simply continues. */
interface TerminalResync {
  type: "terminal.resync";
  id: string;
}

/** Detach from a PTY session (stop receiving output, keep session alive). */
interface SessionDetach {
  type: "detach";
  id: string;
}

/** Send the UTF-8 bytes of data unchanged to a PTY session. */
interface SessionInput {
  type: "input";
  id: string;
  data: string;
}

/**
 * Byte-preserving input, available with terminal-input-bytes-v1. Standard padded
 * base64, at most 64 KiB decoded (87,384 encoded bytes). Malformed/oversized
 * data produces a session-scoped error and no write. Session authority, ordering
 * and write errors match SessionInput; a streaming attachment is not required.
 */
interface SessionInputBytes {
  type: "input_bytes";
  id: string;
  data: string;
}

/**
 * The size at which this connection shows a PTY session. A server announcing
 * "pty-size-v1" records it and sets the PTY to the size its policy derives from
 * all connections that show the session (`terminal.size_policy`: "active",
 * "latest" or "smallest"), and answers every resize with SessionSize; older
 * servers set the PTY to it. cols and rows from 1.
 */
interface SessionResize {
  type: "resize";
  id: string;
  cols: number;
  rows: number;
  /**
   * "pty-size-v1": the first report after byte replay. Omit after a snapshot. When the PTY size does not
   * change, the server gives the PTY one row more and takes it back, so its processes
   * redraw after the replay (older servers: the client sends both resizes).
   */
  redraw?: boolean;
}

/**
 * "pty-size-v1": this connection's user acted (a key, a pointer button, the
 * window focused or resized; not scrolling). With `takeover`, every other
 * connection of the server is idle until its own next activity. A connection
 * that never sends activity or idle counts as acting at each of its resizes.
 */
interface SessionActivity {
  type: "activity";
  takeover?: boolean;
}

/** "pty-size-v1": this connection is not in use (its window is hidden) until its next activity. */
interface SessionIdle {
  type: "idle";
}

/** "pty-size-v1": this connection keeps the session but does not show it, until its next resize. */
interface SessionHide {
  type: "hide";
  id: string;
}

/**
 * Store an image a user pasted or dropped into a pane on that pane's own
 * server, which answers ImageSaved or ImageFailed. At most 10 MiB of PNG,
 * JPEG, GIF or WebP. The server picks the file's name and stores it 0600 in
 * `splitty/paste/` of its cache directory; the client pastes the path.
 */
interface SaveImage {
  type: "save_image";
  /** Echoed by the answer. */
  requestId: string;
  /** The image, standard base64. */
  data: string;
}

/**
 * One chunk of a file a user dropped or pasted into a pane, for that pane's
 * own server, which answers every chunk with UploadProgress, UploadSaved or
 * UploadFailed. The client sends the next chunk only after the answer to the
 * last. The first chunk (offset 0) also carries `name` and `size`. The server
 * stores the file 0600 in a new `upload-<UTC time>-<hex>/` directory of
 * `splitty/paste/` in its cache directory, under `name` made safe (last
 * component; characters other than letters, digits, `.`, `-`, `_` become
 * `_`; no leading dots; at most 120 bytes; else `file`). At most 1 MiB of
 * data per chunk, 512 MiB per file, 4 uploads per connection at once; a
 * failed upload, and an unfinished one when its connection closes, is
 * removed. Older servers answer `error` "unknown message type: upload".
 */
/** upload-control-v1: dir selects an existing absolute directory. The server
 * stages privately there, then publishes without overwriting any entry. */
interface Upload {
  type: "upload";
  /** First chunk only, omitted for temporary storage. */
  dir?: string;
  /** Names the upload; echoed by every answer. */
  requestId: string;
  /** Where in the file `data` starts: the bytes received so far. */
  offset: number;
  /** The chunk, standard base64; empty for an empty file. */
  data: string;
  /** First chunk only: the client's name of the file. */
  name?: string;
  /** First chunk only: the file's length in bytes. */
  size?: number;
  /** upload-exact-v1, first chunk only and with dir. `name` is then one
   * component that is stored as it is, or refused with `invalid`. */
  exact?: {
    /** Permission bits, as far as the user's mask for new files allows.
     * Without it those of any new file. */
    mode?: number;
  } & (
    /** Take the first free name of the form `name (2).ext` where needed. */
    | { number?: true; replaces?: never }
    /** Take the place of the regular file that has this version (as of a
     * viewer.read), with its permissions. Another one fails with `changed`. */
    | { replaces?: string; number?: never }
  );
}

/** upload-control-v1: idempotently discard this connection's unfinished upload.
 * No response. Completed files remain. Never queued across reconnects. */
interface UploadCancel {
  type: "upload_cancel";
  requestId: string;
}

// --- Mux Messages (new in Milestone 1) ---

/** Saved YAML/JSON template format (unchanged). Web panes are skipped, never rendered. */
interface Template {
  name: string;
  /** Reading a template drops panes of the removed type "webview" (with their "url"). */
  panes: Record<string, { type?: "terminal"; command?: string; dir?: string; restore_mode?: "replay" | "shell" | "close"; shell_profile?: string }>;
  layout: TemplateLayout;
  floating?: { layout: TemplateLayout; bounds: { x: number; y: number; w: number; h: number } }[];
}
interface TemplateLayout { slot?: string | string[]; split?: "horizontal" | "vertical"; children?: TemplateLayout[]; ratio?: number }
/**
 * POST /api/templates and native template.create ("template-names-v1", see
 * `templates`, Saved Template Names): save under the template's name. The
 * server derives the file name (ASCII letters and digits of the trimmed name,
 * lowercased, other runs as one "-", at most 128 bytes). Without `overwrite`
 * it saves only when no file of that name exists; check and save are one
 * step. 200 TemplateSaved; 409 { error: "template exists"; slug } and nothing
 * changes; 400 { error } for an invalid template or a name without letters
 * or digits. POST /api/templates/{slug} (template.save) still saves under a
 * caller's slug without these checks.
 */
interface SaveTemplateByName { template: Template; overwrite?: boolean }
interface TemplateSaved { slug: string; replaced: boolean }
/** Window-only intent; the envelope screenId names the replaced/new screen.
 * Server registers all panes atomically and runs their launch effects. Invalid
 * references, reused IDs and non-slot floating layouts reject without mutation. */
interface ApplyTemplateOp {
  type: "apply_template";
  template: Template;
  paneIds?: Record<string, string>; // windows always supply every terminal's ID
  root?: string;
  createScreen?: boolean; // default false; true requires a new screen ID
  /** Required when the screen exists and holds panes or sessions; without it
   * the op fails with mux.op_failed (servers with "close-assessment-v1"). A
   * window sets it only after the user agreed to the replacement. */
  replaceConfirmed?: true;
}
/** How both windows extract a Screen, local or on a host: on the Screen's own
 * connection. The same read as the deprecated POST /api/templates/extract/screen
 * and native template.extract, kept for windows of earlier releases; their body
 * omits type/requestId and the response is a Template (404 missing, 400 empty). */
interface ExtractTemplate { type: "mux.extract_template"; requestId: string; screenId: string; name?: string; root?: string }
interface TemplateExtracted { type: "mux.template_extracted"; requestId: string; template?: Template; error?: string }

/**
 * What a close would end ("close-assessment-v1", see `mux-protocol`, Close
 * Assessment). Read-only, answered on the same connection after the messages
 * sent before it; a hub relays it to a host unchanged. Screens and panes the
 * server does not have add nothing; a scope naming more than 512 items or of
 * an unknown kind is answered with `error`.
 */
interface AssessClose { type: "mux.assess_close"; requestId: string; scope: CloseScope }
type CloseScope =
  | { kind: "panes"; screenId: string; paneIds: string[] }
  | { kind: "screens"; screenIds: string[] } // also a screen a template replaces
  | { kind: "workspace" }; // every screen, as the end of an embedded server ends them
interface CloseAssessed { type: "mux.close_assessed"; requestId: string; assessment?: CloseAssessment; error?: string }
interface CloseAssessment {
  /** Whether the window asks first: some entry loses something. */
  confirm: boolean;
  running: number; // terminals whose program runs (managed job panes do not count)
  starting: number; // terminals whose session has not started yet
  scratchpads: number; // sessions whose scratchpad holds text
  annotations: number; // annotations of viewer panes, resolved ones included
  /** Only panes, and sessions of a named screen without a pane, that lose
   * something: tiled, then floating, then other panes, screen by screen. */
  entries: {
    screenId: string;
    paneId?: string;
    sessionId?: string;
    title?: string; // display title, else command, else the pane's title
    running: boolean;
    starting: boolean;
    scratchpad: boolean;
    annotations: number;
  }[];
}

/**
 * Fire-and-forget layout operation. Client has already applied the
 * change locally — this informs the server so it can update its state.
 *
 * Successful launches produce mux.pane_spawned; rejected creation/layout
 * intents produce mux.op_failed, and other windows receive a nudge.
 */
interface MuxOp {
  type: "mux.op";
  screenId: string;
  op: Operation;
}

/**
 * Explicit request for a full state snapshot of a screen.
 * Used when the client knows its local state is stale (e.g. after
 * receiving a mux.nudge from a CLI-initiated change).
 */
interface MuxResync {
  type: "mux.resync";
  screenId: string;
}

/**
 * Request the ordered workspace catalog on this same session stream.
 * The response follows preceding mux operations from this connection.
 * Available when mux.welcome advertises workspace-catalog-v1.
 */
interface MuxWorkspaceResync {
  type: "mux.workspace_resync";
}

type ClientMessage =
  | PortCatalogRequest
  | SessionAttach
  | TerminalResync
  | SessionDetach
  | SessionInput
  | SessionInputBytes
  | SessionResize
  | SessionActivity
  | SessionIdle
  | SessionHide
  | SaveImage
  | Upload
  | UploadCancel
  | MuxOp
  | ExtractTemplate
  | AssessClose
  | MuxResync
  | MuxWorkspaceResync;

// ============================================================================
// 3. SERVER → CLIENT EVENTS
//
// All server→client messages are part of a single logical event stream,
// discriminated by `type`. Every JSON event has `id` (unique event ID for
// dedup) and `timestamp` (Unix ms). Session-scoped events add `sessionId`.
//
// Terminal output is the only exception: it uses native Binary frames
// for performance (see Section 9: Wire Format).
//
// Design principle: the server sends facts. The frontend decides
// presentation (severity, toast vs badge, display text, etc.).
// ============================================================================

// --- Base types (TypeScript-only, not on the wire) ---
//
// In Rust, events are `splitty_core::protocol::ServerEvent`, the answers and
// requests of one connection (hub.changed, ssh.prompts.changed,
// mux.template_extracted, mux.close_assessed, editor.*, file.offer,
// file.closed) are `protocol::session::SessionMessage`, and every type name a
// window may receive is a `protocol::message_type::MessageType`. Clients
// ignore types and fields they do not know.

/** Base shape of every JSON server event. */
interface ServerEvent {
  type: string;
  /** Unique event ID for dedup/idempotency. Format: "e-" + 16 hex chars. */
  id: string;
  /** Unix milliseconds when the event was created. */
  timestamp: number;
}

/** Base for events scoped to a terminal session. */
interface SessionEvent extends ServerEvent {
  sessionId: string;
}

// --- Session Lifecycle Events ---

/** Begin a replacement for this session only. Feed intervening binary
 * payloads (up to 32 KiB each) to a fresh terminal at this size in replay
 * mode, suppressing effects and replies. The revision is session-local. */
interface TerminalSnapshot extends SessionEvent {
  type: "terminal.snapshot";
  revision: number;
  cols: number;
  rows: number;
  /** Output before it was left out, because this client did not take it in
   * time. The terminal it shows is wrong without this replacement. */
  skipped?: boolean;
}

/** Commit only the matching snapshot. Subsequent payloads are live once
 * attached. On initial attach this marker precedes attached. */
interface TerminalReady extends SessionEvent {
  type: "terminal.ready";
  revision: number;
}

/** Reattached to an existing PTY session. */
interface SessionAttached extends SessionEvent {
  type: "attached";
  /** Optional process hint in the service host’s PID namespace. */
  shellPid?: number;
  /** Current OSC 133 phase: "unknown" | "prompt" | "input" | "executing" | "idle". */
  semanticPhase?: string;
  /** Exit code from the last completed command (OSC 133 D). */
  semanticExitCode?: number;
  /** Total number of commands completed in this session. */
  semanticCommandCount?: number;
}

/**
 * PTY output data.
 *
 * Logically part of the event stream but transported as native Binary
 * frames for performance. See Section 9: Wire Format.
 */
interface SessionOutput {
  type: "output";
  sessionId: string;
  data: Uint8Array;
}

/** PTY session ended (process exited or was killed). */
interface SessionClosed extends SessionEvent {
  type: "closed";
  exitCode?: number;
  signal?: string;
}

/** Error related to a session operation. */
interface SessionError extends ServerEvent {
  type: "error";
  sessionId?: string;
  error: string;
}

/** A SaveImage was stored: the absolute path of its file. */
interface ImageSaved extends ServerEvent {
  type: "image_saved";
  requestId: string;
  path: string;
}

/** A SaveImage was refused (not an image, too large, not stored); nothing was stored. */
interface ImageFailed extends ServerEvent {
  type: "image_failed";
  requestId: string;
  error: string;
}

/** An Upload chunk was stored; `received` bytes of the file have arrived. */
interface UploadProgress extends ServerEvent {
  type: "upload_progress";
  requestId: string;
  received: number;
}

/** The last Upload chunk arrived: the absolute path of the stored file. */
interface UploadSaved extends ServerEvent {
  type: "upload_saved";
  requestId: string;
  path: string;
}

/** The upload ended (out of order, too large, not stored); nothing of it is kept. */
interface UploadFailed extends ServerEvent {
  type: "upload_failed";
  requestId: string;
  error: string;
  /** upload-exact-v1: why, where it is one of these. */
  code?: "exists" | "changed" | "invalid" | "not_found" | "read_only" | "no_space" | "busy" | "too_large";
}

// --- Session Stream Events (derived from PTY) ---

// OSC 133 prompt boundaries are not sent as events: the server uses them for
// `process.idle`, the semantic snapshot of `attached` and program
// status. Earlier servers also sent each boundary as an `osc133` event, which
// no window read.

/** Terminal bell (BEL character, 0x07). */
interface Bell extends SessionEvent {
  type: "bell";
}

/**
 * "pty-size-v1": the session's PTY size as the server's size policy set it.
 * Sent to every connection streaming the session when it changes or the policy
 * is reconfigured, on attach before the replay, and in answer
 * to each of a connection's resizes (also when unchanged). Clients show the
 * session at this size and ignore one outside 1–1000 columns or 1–500 rows.
 * Opted-in streams receive applied sizes in capture order with output,
 * including intermediate sizes during a redraw requested by another viewer.
 */
interface SessionSize extends SessionEvent {
  type: "size";
  cols: number;
  rows: number;
  policy: "active" | "latest" | "smallest";
}

// --- Process Events ---
//
// These are first-class event types, not wrapped in a notification envelope.
// A server whose mux.welcome lists "notification-notices-v1" classifies each
// one for the windows in `notice` (mux-protocol, Classified Notification
// Events); a window keeps only unread state, which pane it shows, its own
// `notifications.*` switches and the host's name in the title.

type NotificationSeverity = "info" | "success" | "warning" | "error";

/**
 * What a window shows for a notification event. Untrusted host data: the
 * title is shown as plain text; an unknown `severity` reads as `info`, an
 * unknown `setting` governs nothing, and any `suppressed` means no
 * notification. Without `notice` (an older server) a window shows an `info`
 * notification "Activity in <process>" or "Session activity", governed by
 * `notifications.enabled` only.
 */
interface Notice {
  severity: NotificationSeverity;
  /** Plain text, at most 500 characters. */
  title: string;
  /** The `notifications.*` switch, besides `enabled`, that governs it. */
  setting?: "processFinished" | "processExited" | "processCrashed" | "programStatus";
  /**
   * Why no window notifies: `user-initiated` for a session the server closed
   * while its program ran, `program-status` for a session that holds a root
   * program status record.
   */
  suppressed?: "user-initiated" | "program-status";
}

/**
 * Foreground process returned to shell (baseShell false→true).
 * notice: info, "<process> finished", setting
 * "processFinished".
 */
interface ProcessFinished extends SessionEvent {
  type: "process.finished";
  process: string;
  cmdline?: string;
  notice?: Notice;
}

/**
 * Shell command finished — app is waiting for input (detected via OSC 133 D).
 * notice: info, "<process> is waiting" or "Command
 * finished"; suppressed "program-status" while the session holds a root
 * program status record.
 */
interface ProcessIdle extends SessionEvent {
  type: "process.idle";
  process: string;
  exitCode?: number;
  notice?: Notice;
}

/**
 * PTY session exited. Covers both clean exits and crashes. `userInitiated`:
 * the server closed the session while its program ran (for example by closing
 * its pane or screen).
 * notice: exit code 0, info, "<process> exited",
 * setting "processExited"; otherwise error,
 * "<process> failed", setting "processCrashed" ("session" when no process
 * is known); suppressed "user-initiated" with `userInitiated`.
 */
interface SessionExited extends SessionEvent {
  type: "session.exited";
  exitCode: number;
  process?: string;
  command?: string;
  userInitiated: boolean;
  notice?: Notice;
}

// --- Mux Events ---

/**
 * Sent first on a direct native client connection. Announces the available
 * protocol features. The client requests the ordered workspace with
 * mux.workspace_resync and individual screen snapshots with mux.resync.
 */
interface MuxWelcome extends ServerEvent {
  type: "mux.welcome";
  /**
   * "viewer-annotations-v1" covers annotations with their numbers, statuses
   * and threads, the ops put_annotations, remove_annotations, put_replies,
   * remove_replies and mark_sent, viewer.review_answer, and the endpoints
   * under /api/viewer; a window offers none of them without it.
   */
  capabilities?: string[]; // includes "workspace-catalog-v1", "screen-placement-v1", "hub-host-decisions-v1", "ssh-prompts-v1", "hub-auto-forward-v1" and "hub-host-state-v1" (local main connections only), "server-templates-v1", "managed-jobs-v1", "editor-open-v1", "file-offer-v1", "upload-control-v1", "pty-size-v1", "terminal-state-v1", "terminal-input-bytes-v1", "layout-arrange-v1", "tab-select-v1", "tab-placement-v1", "viewer-v1", "viewer-annotations-v1", "program-status-v1", "close-assessment-v1", "notification-notices-v1", "screen-names-v1", "template-names-v1", "scratchpad-versions-v1", "viewer-reviews-v1", "branch-changes-v1", "tab-group-transfer-v1" and "port-catalog-v1"; absent on old servers
  /**
   * Each path of the home folder of the account that the server runs as: as
   * that has it, then after each link on the way there, the last one without
   * any. Absent on old servers, and for an account without one.
   */
  homePaths?: string[];
}

/** Summary of a screen in the ordered workspace snapshot. */
interface ScreenInfo {
  id: string;
  name?: string;
}

/**
 * Full state snapshot of a single screen.
 * Sent to the requesting client in response to mux.resync, including on reload.
 * Job panes carry lifecycle metadata and never imply a new shell launch.
 */
interface MuxScreenSnapshot extends ServerEvent {
  type: "mux.screen_snapshot";
  screen: ScreenState;
}

/**
 * One coherent ordered catalog, without pane layouts. Duplicate ordered IDs
 * occur once at their first position; missing IDs are omitted. The active hint
 * is null unless it names a returned screen. Names retain the welcome format.
 */
interface MuxWorkspaceSnapshot extends ServerEvent {
  type: "mux.workspace_snapshot";
  screens: ScreenInfo[];
  activeScreenId: string | null;
}

/**
 * Nudge: server tells the client that something changed externally
 * (e.g. a CLI command modified the layout). Client should request
 * a resync (mux.resync) to get the updated state.
 *
 * Accepted shared-layout ops notify other clients even without process effects.
 * Successful pane-spawn events precede at most one nudge per affected screen.
 * IDs name the actual changed, added or removed screens. The originating client
 * receives no success nudge; select_tab retains its window-local exception.
 * A workspace-only order/activation change uses a nudge without screenId.
 * This is an invalidation, not a workspace-directory snapshot; current web
 * clients only resync nudges that identify a screen.
 */
interface MuxNudge extends ServerEvent {
  type: "mux.nudge";
  reason: string; // includes cli_op and mux_op
  screenId?: string;
}

/** One successful PTY creation; failures never advertise an absent session. */
interface MuxPaneSpawned extends ServerEvent {
  type: "mux.pane_spawned";
  paneId: string;
  sessionId: string;
  shellProfileId?: string;
  shellProfileFallbackReason?: "missing" | "disabled" | "unavailable";
}

/**
 * A parsed client layout op was rejected, sent to its client only.
 * The window resyncs screenId for every reported operation, including resize,
 * move, float and workspace operations without a new pane. No failure nudge
 * is sent to others. select_tab retains its documented silent exception.
 * paneId correlates newPaneId with a pending spawn, or identifies the viewer
 * for annotation operations; an ordinary existing-pane target is not a spawn
 * waiter. apply_template also names paneId for an individual spawn failure.
 * Malformed/unknown input remains ignored except for the existing template and
 * annotation parse failures, which already report through this event.
 */
interface MuxOpFailed extends ServerEvent {
  type: "mux.op_failed";
  op: string;
  screenId?: string;
  paneId?: string;
  error: string;
}

/**
 * Reject: another client is already attached to this screen.
 * Only relevant for server-owned screens (Single-Attach enforcement).
 */
interface MuxBusy extends ServerEvent {
  type: "mux.busy";
  screenId: string;
  /** Info about the currently attached client (for UX). */
  attachedSince?: string; // ISO timestamp
}

// --- Listening Ports ---

/** A TCP port a process of a session listens on. */
interface ListeningPort {
  port: number;
  sessionId: string;
  /** The process's name (`/proc/<pid>/comm`), such as "node" or "python3". */
  process: string;
}

/**
 * The TCP ports processes of the server's sessions (each shell and all its
 * descendants) listen on, on loopback (127.0.0.0/8, ::1, v4-mapped loopback)
 * or every address (0.0.0.0, ::): the full list, ordered by port, each port
 * once (for the lowest session id). Sent right after mux.welcome, also when
 * the list is empty, and to every client whenever the list changes; the
 * server checks every 2 seconds while a client is connected.
 *
 * Linux only: other servers never send it. Not a mux.* message. Through the
 * hub (section 10) it is one of the host daemon's relayed messages; a hub that
 * announces hub-auto-forward-v1 also reads it there, for remote.autoForwardPorts
 * (see HubChanged). A client ignores server messages of a type it does not know.
 */
interface PortsChanged extends ServerEvent {
  type: "ports.changed";
  ports: ListeningPort[];
}

/** port-catalog-v1: durable host service metadata, independent of discovery. */
interface PortCatalog extends ServerEvent {
  type: "ports.catalog";
  revision: number;
  ports: { port: number; name: string }[];
  error: string | null;
}
type PortCatalogRequest =
  | { type: "ports.save"; requestId: string; port: number; name: string }
  | { type: "ports.remove"; requestId: string; port: number };
interface PortCatalogResult { type: "ports.result"; requestId: string; error: string | null }

// --- Program Status ---

/**
 * A session's root program status record: the last report without `id` of
 * the Program Status Protocol (OSC 7501, revision 0.4) that a program in the
 * session wrote, as Claude Code and Codex do. Child records (reports with an
 * `id`) stay on the server. `working`, `blocked` and `idle` records end at
 * an OSC 133 prompt mark, when the session stops being busy and when its
 * output ends; `done` and `error` stay until the program replaces or clears
 * them, a full reset or the end of the session.
 */
interface ProgramStatusRecord {
  state: "idle" | "working" | "done" | "blocked" | "error";
  /** Only with "blocked". */
  kind?: "permission" | "question" | "auth";
  /** 0..100, only with "working" and "blocked". */
  progress?: number;
  app?: string;
  /**
   * Decoded and sanitized plain text (no control characters, bidirectional
   * controls, invisible characters or line separators): untrusted program
   * text, shown as plain text and naming its pane.
   */
  title?: string;
  msg?: string;
  /** Unix milliseconds of the report, server clock. */
  updatedAt: number;
}

/**
 * The root record of a session, with the session's pane and screen when it
 * has one; `status` null when the record went (cleared, ended) or the
 * session was closed or removed. Sent right after mux.welcome (after
 * PortsChanged) for each session that holds a root record, and to every
 * connection, streaming the session or not, when a root record changes,
 * goes, or its pane moves to another screen. The server checks every
 * 100 ms while a client is connected, so a session's events are at least
 * 100 ms apart and carry its latest record.
 *
 * `notify` marks an event a window may notify for: the record turned
 * `blocked`, `done` or `error` or changed its kind or message, from live
 * output, and the session's last marked event with that state is at least
 * 10 seconds old. The greeting, the event for a moved pane and records
 * rebuilt from output a session keeper had buffered are never marked.
 * Exactly a marked event carries `notice` ("notification-notices-v1"): kind
 * "program-status", warning for `blocked`, success for `done`, error for
 * `error`, setting "programStatus", titled with the screen (its name, else
 * "Unnamed Screen"), the state in words and the record's `msg`,
 * else its `title`.
 *
 * Only servers whose mux.welcome lists "program-status-v1" send it. Not a
 * mux.* message. Through the hub (section 10) it is one of the host daemon's
 * relayed messages. A client ignores server messages of a type it does not
 * know.
 */
interface ProgramStatusChanged extends SessionEvent {
  type: "program_status.changed";
  paneId?: string;
  screenId?: string;
  status: ProgramStatusRecord | null;
  notify?: true;
  notice?: Notice;
}

// --- Server-Initiated Commands ---

/** Server-initiated command for the client to execute (e.g. from context menu). */
interface ServerCommand extends ServerEvent {
  type: "command";
  command: ClientCommand;
}

interface SettingsChanged extends ServerEvent {
  type: "settings.changed";
  settings: unknown;
}

// --- Union ---

type ServerMessage =
  | SettingsChanged
  // Session lifecycle
  | SessionAttached
  | TerminalSnapshot
  | TerminalReady
  | SessionOutput
  | SessionClosed
  | SessionError
  | ImageSaved
  | ImageFailed
  | UploadProgress
  | UploadSaved
  | UploadFailed
  // Session stream
  | Bell
  | SessionSize
  // Process events
  | ProcessFinished
  | ProcessIdle
  | SessionExited
  // Mux
  | MuxWelcome
  | TemplateExtracted
  | CloseAssessed
  | MuxPaneSpawned
  | MuxOpFailed
  | MuxScreenSnapshot
  | MuxWorkspaceSnapshot
  | MuxNudge
  | MuxPaneSpawned
  | MuxBusy
  // Listening ports
  | PortCatalog
  | PortCatalogResult
  | PortsChanged
  // Program status
  | ProgramStatusChanged
  // Commands
  | ServerCommand;

// ============================================================================
// 4. OPERATIONS
//
// Operations describe layout mutations. They are sent inside MuxOp
// messages (client-initiated, fire-and-forget) or triggered by CLI
// commands (server-initiated, results in MuxNudge to client).
//
// Client-initiated ops include concrete layout values (sizes, positions)
// because the client computed them.
// Server-initiated ops (from CLI) may omit these values — the server
// applies its own default policy.
// ============================================================================

interface SplitPaneOp {
  type: "split_pane";
  paneId: string;
  axis: "horizontal" | "vertical";
  /** Client-set ID for the new pane. Server generates one if omitted (e.g. CLI-initiated). */
  newPaneId?: string;
  /** One finite nonnegative value per resulting child, sum 1 within 0.01.
   * Same-axis parent: existing child count + 1; a new wrapper: 2.
   * Invalid arrays reject without changing state or spawning; omission uses equal sizes. */
  resultingSizes?: number[];
  /** 0 inserts before the source slot; other values or omission insert after. */
  newPaneIndex?: number;
  /** Defaults as for NewTabOp. */
  cwd?: string;
  /** Explicit profile, otherwise inherit the source pane's profile. */
  shellProfileId?: string;
}

/**
 * Closing the last pane of a screen (root layout and floating entries, any
 * pane kind) removes the screen with the same op, as close_screen does. A
 * close_screen for it afterwards fails like one for any unknown screen. Servers
 * of earlier versions keep the screen without panes; create_screen with its ID
 * fills it again.
 */
interface ClosePaneOp {
  type: "close_pane";
  paneId: string;
  /** How siblings redistribute space. Server uses default (equal) if omitted. */
  resultingSizes?: number[];
}

/** Create a terminal tab in the source pane's slot, including floating slots. */
interface NewTabOp {
  type: "new_tab";
  paneId: string;
  /** Client-set pane ID; the server generates one when omitted. */
  newPaneId?: string;
  /** Defaults to the source session's `shellCwd`, then the source pane's directory,
   * then its session's. */
  cwd?: string;
  /** Explicit profile, otherwise inherit the source session's profile and legacy shell. */
  shellProfileId?: string;
}

/** Local launcher IDs come from shell profiles. An SSH host must instead
 * advertise the ID on this RemoteReady. SSH never permits expert starts. */
interface NewAgentTabOp {
  type: "new_agent_tab";
  paneId: string;
  sourceSessionId: string;
  newPaneId: string;
  launch: { cli: "claude" | "codex" | "agy"; expert: boolean };
}

interface ResizeSplitOp {
  type: "resize_split";
  nodeId: string;
  /** New sizes for this split node's children. Must sum to 1.0. */
  sizes: number[];
}

/**
 * Make `paneId` the active tab of the slot that holds it, in the root layout
 * or a floating entry (servers with "tab-select-v1"). A window sends it for a
 * group whose shown tab is not the one the server has; nothing else changes.
 * Rejected for a pane in no slot, without mux.op_failed; applied without
 * mux.nudge to other clients.
 */
interface SelectTabOp {
  type: "select_tab";
  paneId: string;
}

/** Float one root pane, leaving at least one pane in the tiled layout.
 * No session is recreated. Omitted bounds use {x:.25,y:.25,w:.5,h:.5}. */
interface FloatPaneOp {
  type: "float_pane";
  paneId: string;
  bounds?: FloatingEntry["bounds"];
}

/** Dock all panes of the identified float into the root slot containing
 * paneId, falling back to the first root slot (including an empty one).
 * The first floated pane becomes active; there are no process effects. */
interface DockPaneOp {
  type: "dock_pane";
  floatingId: string;
  paneId: string;
}

/** Replace bounds of an existing float, subject to the shared finite/positive
 * rule. Invalid float/move bounds reject atomically with mux.op_failed. */
interface MoveFloatOp {
  type: "move_float";
  floatingId: string;
  bounds: FloatingEntry["bounds"];
}

/**
 * Move a pane within the root layout: into the slot `targetSlotId`, or beside
 * the node or pane `targetSplitId` in `direction`. Rejected when the target is
 * missing, is no slot (for `targetSlotId`), or is gone once the pane is taken
 * out. Native windows use
 * precise move operations. A target-slot move appends and activates, even
 * within the same slot.
 */
interface MovePaneOp {
  type: "move_pane";
  paneId: string;
  /** Target: existing slot (tab into) */
  targetSlotId?: string;
  /** Target: split direction from a reference node or pane; required with `direction`. */
  targetSplitId?: string;
  direction?: "right" | "below" | "left" | "above";
  /** Resulting sizes at destination. */
  resultingSizes?: number[];
  /** Resulting sizes at source (after panel left). */
  sourceResultingSizes?: number[];
}

/**
 * Exact root-layout tab placement (requires "tab-placement-v1"). The pane
 * must still belong to sourceSlotId; targetSlotId must be a root slot.
 * beforePaneId must name another tab of the destination; omission appends.
 * Same-slot reorder preserves effective selection, including an implicit
 * first tab. Cross-slot placement activates the moved pane and collapses an
 * empty source, preserving current surviving sibling proportions. Existing
 * pane/session records and surviving layout IDs remain unchanged; no process
 * effects. Invalid source/target/anchor rejects atomically with mux.op_failed;
 * accepted placement nudges other clients through ordinary layout propagation.
 */
interface MoveTabOp {
  type: "move_tab";
  paneId: string;
  sourceSlotId: string;
  targetSlotId: string;
  beforePaneId?: string;
}

/** A layout tree of `arrange_panes`: a LayoutNode without node IDs. */
type Arrangement =
  | { type: "slot"; paneIds: string[]; activePaneId?: string }
  | { type: "split"; axis: "horizontal" | "vertical"; children: Arrangement[]; sizes: number[] };

/**
 * Replace the screen's root layout with the window's grid after a drag or a
 * divider move (servers with "layout-arrange-v1"). Pane IDs the screen does not
 * hold are left out; then it must hold every pane of the root layout exactly
 * once and no floating pane, every slot a pane, every split two or more
 * children with sizes as for resize_split. The server assigns new node IDs;
 * no pane, session or floating entry changes. Rejected: mux.op_failed to the
 * sender, which resyncs. Applied: mux.nudge for the screen to other clients.
 */
interface ArrangePanesOp {
  type: "arrange_panes";
  root: Arrangement;
}

interface CreateScreenOp {
  type: "create_screen";
  /** Client-set screen ID. Server generates one if omitted. */
  screenId?: string;
  /**
   * Omitted: the server assigns its first unused Screen N (from 1)
   * atomically. Clients omit it when mux.welcome lists "screen-names-v1" and
   * learn the name from mux.workspace_snapshot or a screen snapshot; for an
   * older server they send the smallest free Screen N they know of.
   */
  name?: string;
  /** Client-set ID for the initial pane. Server generates one if omitted. */
  newPaneId?: string;
  /** Explicit profile, otherwise use the backend default. */
  shellProfileId?: string;
  /**
   * The client's first screen of an empty workspace ("screen-names-v1"):
   * applied only while the workspace has no screen, otherwise refused with
   * mux.op_failed ("the workspace already has screens") and nothing changes,
   * so windows that start together end with one. Older servers ignore it.
   */
  onlyIfEmpty?: boolean;
  ownership?: OwnershipMode;
}

// --- Shell Profiles (`GET /api/shell-profiles`) ---

type ShellTarget = "local" | "windowsInterop";

interface ShellProfile {
  id: string;
  name: string;
  command: string;
  args: string[];
  enabled: boolean;
  target: ShellTarget;
  source: "detected" | "custom";
  available: boolean;
  reason?: string;
  experimental: boolean;
}

interface ShellProfilesState {
  /** Runtime choices on the local service. Omitted on older services. */
  agentLaunchers?: string[];
  /** The effective default profile. */
  defaultProfileId: string;
  profiles: ShellProfile[];
  /** True while the stored default is empty and follows the login shell. */
  followSystemDefault?: boolean;
  /** The profile detected for the login shell (`$SHELL`). */
  systemDefaultProfileId?: string;
}

interface CloseScreenOp {
  type: "close_screen";
  screenId: string;
}

interface SetActiveScreenOp {
  type: "set_active_screen";
  screenId: string;
}

interface RenameScreenOp {
  type: "rename_screen";
  /** The enclosing mux.op screenId identifies the Screen. */
  name: string;
}

/**
 * Relative placement (requires "screen-placement-v1" and an ordered catalog).
 * The enclosing mux.op screenId, or the control API body's screenId, names the
 * moved Screen. beforeScreenId names an existing ordered anchor; omission or
 * null places the Screen at the current end. Other entries, including legacy
 * duplicates and omitted Screen records, remain as they are. Only duplicate
 * entries of the moved Screen collapse. Invalid identities or a non-string,
 * non-null anchor reject atomically. No pane, session or active Screen changes.
 * A changed order nudges other clients without a screenId; a no-op does not.
 */
interface MoveScreenOp {
  type: "move_screen";
  beforeScreenId?: string | null;
}

/**
 * Move a pane with its running session from the envelope's screen to another
 * screen of the same server, or to a new one placed right after the source.
 * No session starts or ends; a source left without panes is removed. Not for
 * a managed job's pane. Other clients get `mux.nudge` for both screens.
 */
interface MovePaneToScreenOp {
  type: "move_pane_to_screen";
  paneId: string;
  targetScreenId: string;
  /** Create `targetScreenId` instead of moving into an existing screen. */
  createScreen?: boolean;
  /** The new screen's name; only with `createScreen`. */
  screenName?: string;
}

/**
 * Move every pane of tab group `slotId` (a slot of the root layout or of a
 * floating entry) with its running session from the envelope's screen to
 * another screen of the same server, or to a new one placed right after the
 * source, as one change ("tab-group-transfer-v1"). The panes join the
 * target's first slot in their tab order, `activePaneId` (else the group's
 * active tab) shown. No session starts or ends; a source left without panes
 * is removed. Refused as a whole when one of the panes belongs to a managed
 * job, and when `slotId` is unknown or no slot; a request without `slotId`
 * or `targetScreenId` is ignored like any malformed op (POST /api/mux/op:
 * 400). Other clients get `mux.nudge` for both screens; the sender gets
 * nothing.
 * A server without the capability ignores the op without an answer.
 */
interface MoveTabGroupToScreenOp {
  type: "move_tab_group_to_screen";
  slotId: string;
  /** One of the group's panes, shown on the target. */
  activePaneId?: string;
  targetScreenId: string;
  /** Create `targetScreenId` instead of moving into an existing screen. */
  createScreen?: boolean;
  /** The new screen's name; only with `createScreen`. */
  screenName?: string;
}

/**
 * Replace a session's scratchpad with `text` (empty clears it). Only a window
 * sends it, over a client connection; POST /api/mux/op answers 400. Refused for an
 * unknown session or more than 64 KiB of UTF-8. Other clients get `mux.nudge`
 * for the screen; the sender gets nothing. With `ifVersion`
 * ("scratchpad-versions-v1"), only while the session's `scratchpadVersion`
 * still equals it; otherwise mux.op_failed and nothing changes. A window
 * sends the version its text is based on and expects its save to become
 * that version plus one.
 */
interface SetScratchpadOp {
  type: "set_scratchpad";
  sessionId: string;
  text: string;
  ifVersion?: number;
}

/**
 * Show a document in a new viewer pane, without a session or any effect
 * (servers with "viewer-v1"). With `paneId`, a directional placement puts it
 * beside that pane of the root layout as split_pane does (left/above before
 * it); "tab" makes it the active tab of the pane's slot, right after the
 * pane, or last with `newPaneId` and without `beside`. A floating
 * entry holds no splits, so beside a floating pane every placement is "tab".
 * Without `paneId`: the only pane of an empty root layout, else the right
 * half of a new horizontal split around the root layout. Without `newPaneId`,
 * a file or page a viewer pane of the screen already shows is not opened again: the
 * first such pane in layout order becomes its slot's active pane, its
 * `revision` rises by one, and a `paneId` that yields an origin becomes its
 * `originPaneId`; another pane than itself also sets or clears its
 * `openerPaneId`. Any other document goes, whatever its placement, to the end
 * of the slot of the first viewer pane that names the terminal `paneId` as its
 * origin and stands in another slot than that terminal, if there is one.
 * Rejected: a file path that is relative, starts with "//",
 * is over 4096 bytes, or holds a backslash, a "." or ".." segment, control
 * characters or U+200B..U+200F, U+202A..U+202E, U+2060..U+206F, U+FEFF; a
 * text over 256 KiB of UTF-8, a title outside 1 to 200 characters or with
 * control characters, a relative `cwd`, an unknown `paneId`, a `newPaneId` in
 * use, `replace` with a file or with `newPaneId`. Other clients get
 * `mux.nudge` for the screen; the sender gets nothing.
 */
interface OpenViewerOp {
  type: "open_viewer";
  /**
   * The anchor. A terminal anchor is the origin; a viewer anchor passes on
   * its own origin and is the opener.
   */
  paneId?: string;
  /** Default "right". */
  placement?: "right" | "left" | "above" | "below" | "tab";
  newPaneId?: string;
  /**
   * With `newPaneId`: the document is opened from what `paneId` shows, so its
   * tab goes next to that one, as without `newPaneId`. A window leaves it out
   * for a tab from its menu for new tabs. Older servers ignore it and put
   * every tab last.
   */
  beside?: boolean;
  source: OpenedDocument;
  /** A text's working directory; absolute. */
  cwd?: string;
  /**
   * With a `text` source and without `newPaneId`: the first viewer pane of
   * the screen in layout order that shows a text of the same title and
   * origin gets the text (and `cwd`, when given), a raised `revision`, and
   * becomes its slot's active pane, keeping its annotations; without one, a
   * new pane. `splitty review --text` sets it; a window never does.
   */
  replace?: true;
}

/**
 * Compare something else in a comparison pane (servers with
 * "branch-changes-v1"). `staged`, `base` and `branch` replace those of the
 * pane as a whole; its directory stays, as another worktree is another review,
 * or with `branch` becomes the top folder of its checkout.
 * The pane keeps its annotations and gets a raised `revision` and the title of
 * the new comparison. Only a window sends it, over a client connection; POST
 * /api/mux/op answers 400. Refused, with mux.op_failed naming the pane, for a
 * pane without a comparison, for a comparison that open_viewer would refuse,
 * and while a process waits for the review of the pane.
 */
interface SetComparisonOp {
  type: "set_comparison";
  paneId: string;
  staged?: boolean;
  base?: string;
  branch?: boolean;
}

/**
 * Add annotations to a viewer pane, numbered from lastAnnotationNumber + 1,
 * or replace those with the same `id` in their place, keeping their number
 * and replies (servers with "viewer-annotations-v1"). Only a window sends it,
 * over a client connection; POST /api/mux/op answers 400. Refused as a whole, with
 * nothing changed, for a pane that is not a viewer pane, fewer than 1 or more
 * than 100 annotations, an `id` of another form or twice in the op, an
 * annotation with a `number` or `replies` (0 and [] read as absent) or that
 * breaks the rules of ViewerAnnotation, or a pane that would hold more than
 * 100 annotations or 262,144 bytes of their text; the sender then gets
 * mux.op_failed with the pane. No effect. Applied: other clients get
 * `mux.nudge` for the screen; the sender gets nothing, so a window that added
 * an annotation asks for the screen to learn its number.
 */
interface PutAnnotationsOp {
  type: "put_annotations";
  paneId: string;
  annotations: ViewerAnnotation[];
}

/**
 * Remove annotations of a viewer pane by `id`, with their threads; ids the
 * pane does not hold are ignored. Only a window sends it, over a client connection;
 * POST /api/mux/op answers 400. Refused, with mux.op_failed and the pane to
 * the sender, for a pane that is not a viewer pane, fewer than 1 or more than
 * 100 ids, or an id of another form. No effect. Applied: other clients get
 * `mux.nudge` for the screen; the sender gets nothing.
 */
interface RemoveAnnotationsOp {
  type: "remove_annotations";
  paneId: string;
  ids: string[];
}

/**
 * Add the user's replies to the thread of annotation `annotationId`, or
 * replace those with the same `id` in their place. Only a window sends it,
 * over a client connection; POST /api/mux/op answers 400. Refused as a whole, with
 * mux.op_failed and the pane to the sender, for a pane that is not a viewer
 * pane, an annotation it does not hold, fewer than 1 or more than 50 replies,
 * a reply whose author is not "user" or that names `from`, an `id` of another
 * form, twice in the op, of an agent's reply or of a reply in another thread,
 * a body that is only whitespace or over 16,384 bytes, a thread that would
 * hold more than 50 replies, or a pane over its byte limit. No effect.
 * Applied: other clients get `mux.nudge` for the screen; the sender gets
 * nothing.
 */
interface PutRepliesOp {
  type: "put_replies";
  paneId: string;
  annotationId: string;
  replies: { id: string; author: "user"; body: string; sent?: true }[];
}

/**
 * Remove replies of either author from the thread of `annotationId` by `id`;
 * ids the thread does not hold, and an annotation the pane no longer holds,
 * are ignored. Only a window sends it, over a client connection; POST /api/mux/op
 * answers 400. Refused, with mux.op_failed and the pane to the sender, for a
 * pane that is not a viewer pane, fewer than 1 or more than 50 ids, or an id
 * of another form. No effect. Applied: other clients get `mux.nudge` for the
 * screen; the sender gets nothing.
 */
interface RemoveRepliesOp {
  type: "remove_replies";
  paneId: string;
  annotationId: string;
  ids: string[];
}

/**
 * Mark annotations and the user's replies as handed over: 1 to 5,100
 * entries, each an "ann-" or "rep-" id with the content the review held (an
 * annotation's kind, body, replacement and target; a reply's text as
 * `body`). The server marks an entry only while it still reads so, compared
 * field by field, so an edit another window saved before the mark stays
 * pending; agents' replies and ids the pane does not hold are ignored. No
 * put ever marks an entry: a put keeps the mark of an entry that reads as
 * before and drops it otherwise, and a new entry starts unmarked. A window
 * sends it after it handed a review to a terminal, a file or a scratchpad,
 * and after the server accepted its answer to a wait. Only a window sends
 * it, over a client connection; POST /api/mux/op answers 400. Refused, with
 * mux.op_failed and the pane to the sender, for a pane that is not a viewer
 * pane, fewer than 1 or more than 5,100 entries, or an id of another form.
 * No effect. Applied: other clients get `mux.nudge` for the screen; the
 * sender gets nothing.
 *
 * An agent's reply and the start and the end of a wait for a review are the
 * server's own operations: they have no wire form here, so no client submits
 * them, over a client connection or POST /api/mux/op. Each nudges every client
 * (reason "mux_op") and raises the screen revision.
 */
interface MarkSentOp {
  type: "mark_sent";
  paneId: string;
  entries: {
    id: string;
    kind?: "comment" | "change";
    body?: string;
    replacement?: string;
    target?: AnnotationTarget;
  }[];
}

interface SetScreenOwnershipOp {
  type: "set_screen_ownership";
  screenId: string;
  ownership: OwnershipMode;
}

type Operation =
  | ApplyTemplateOp
  | SplitPaneOp
  | NewTabOp
  | NewAgentTabOp
  | ClosePaneOp
  | ResizeSplitOp
  | SelectTabOp
  | FloatPaneOp
  | DockPaneOp
  | MoveFloatOp
  | MovePaneOp
  | MoveTabOp
  | ArrangePanesOp
  | CreateScreenOp
  | CloseScreenOp
  | SetActiveScreenOp
  | RenameScreenOp
  | MoveScreenOp
  | MovePaneToScreenOp
  | MoveTabGroupToScreenOp
  | SetScratchpadOp
  | OpenViewerOp
  | SetComparisonOp
  | PutAnnotationsOp
  | RemoveAnnotationsOp
  | PutRepliesOp
  | RemoveRepliesOp
  | MarkSentOp
  | SetScreenOwnershipOp;

// ============================================================================
// 5. CLIENT COMMANDS
//
// Server-initiated actions delivered as command events on a client connection.
// The native command.send operation retains this payload for compatibility.
// CLI layout commands apply mux operations through the owner control socket.
// ============================================================================

type ClientCommand =
  | { type: "pane.activate"; panelId?: string }
  | { type: "pane.copy"; panelId?: string }
  | { type: "pane.paste"; panelId?: string }
  | { type: "pane.clear"; panelId?: string }
  | { type: "pane.close"; panelId?: string }
  | { type: "pane.split"; panelId?: string; direction: "right" | "below" };

// ============================================================================
// 6. CONNECTION LIFECYCLE & FLOWS
//
// After native negotiation the service sends mux.welcome. The client requests
// screen snapshots with mux.resync and membership with mux.workspace_resync.
// Layout intents are mux.op; the server runs their effects and announces spawned
// sessions with mux.pane_spawned. The client attaches to those sessions; size
// and replay precede attached, followed by live output.
// Reconnect obtains current state and new attachments without replaying input
// or uncertain mutations. Disconnect drops this connection's subscriptions;
// session lifetime follows the embedded service or daemon, not the view.
// CLI operations go through POST /api/mux/op on the owner control socket.
// ============================================================================
// 7. HTTP API (for CLI)
//
// CLI commands use HTTP framing over the private owner control socket.
// Paths outside its route set name native catalog mappings only; no TCP
// listener serves them. See native-operations.json for scopes and roles.
// ============================================================================

/**
 * POST /api/mux/op
 *
 * Submit a layout operation. Same Operation types as MuxOp.
 * Server applies it through the Reducer, then sends mux.nudge
 * to any attached client.
 *
 * Request:
 *   { screenId: string, op: Operation }
 *
 * Response:
 *   200 { ok: true, revision: number, screenId: string,
 *         created: { paneId: string; sessionId: string }[],
 *         paneId?: string, reused?: boolean,
 *         viewerRevision?: number }   // paneId, reused, viewerRevision: open_viewer only
 *   400 { ok: false, error: string }     // validation error
 *   404 { ok: false, error: string }     // screen/panel not found
 *
 * For open_viewer, `paneId` is the viewer pane that shows the document,
 * `reused` is true when that pane existed before, and `viewerRevision` is the
 * revision of its viewer record after the operation. set_scratchpad,
 * put_annotations, remove_annotations, put_replies, remove_replies and
 * mark_sent are a window's alone: answered 400 without a change.
 */

/**
 * GET /api/mux/state
 *
 * Returns the full WorkspaceState. Used by `splitty list-panes`,
 * `splitty list-screens`, etc. No session carries its scratchpad, no `text`
 * viewer document its text and no viewer pane its annotations,
 * `lastAnnotationNumber` or `reviewWait`, here and in GET /api/mux/screen/:id.
 * Each session that holds a root program status record carries it as
 * `programStatus`, here and in GET /api/mux/screen/:id.
 *
 * Response:
 *   200 WorkspaceState
 */

/**
 * GET /api/mux/screen/:id
 *
 * Returns a single ScreenState.
 *
 * Response:
 *   200 ScreenState
 *   404 { error: "screen not found" }
 */

/**
 * POST /api/command
 *
 * Native catalog mapping for command.send; not routed on the owner socket.
 * Sends a ClientCommand to connected clients that handle command events.
 *
 * Request:
 *   ClientCommand (e.g. { type: "pane.split", direction: "right" })
 *
 * Response:
 *   200 { ok: true, sent: number }    // number of clients that received it
 */

/**
 * GET /api/viewer/comments?screenId=ID&paneId=ID[&document=D][&all=true]
 *
 * What an agent may read of the annotations on the viewer panes of the
 * caller's screen (`splitty comments`): `screenId` and `paneId` name the
 * caller; a pane that moved is followed to the screen that holds it now.
 * `document` is a viewer pane's ID ("viewer-...") or an absolute path that
 * file viewer panes of the screen show; without it, every viewer pane of the
 * screen in layout order. An annotation is listed when the user handed it
 * over (`sent`), open ones only unless `all` is "true" ("false" or absent:
 * open only); its replies are the agents' and the user's handed-over ones.
 * Never on a grant socket.
 *
 * Response:
 *   200 { documents: { paneId: string;
 *           source: { kind: "file"; path: string } | { kind: "text"; title: string; format?: "markdown" };
 *           annotations: { number: number; kind: "comment" | "change";
 *             status: "open" | "resolved"; body?: string; replacement?: string;
 *             target?: { view: "source" | "rendered"; quote: string; startLine: number; endLine: number };
 *             replies: { author: "user" | "agent"; body: string; from?: { paneId: string; title: string } }[];
 *           }[] }[] }   // annotations by number
 *   400 invalid     // an empty screenId or paneId, `all` neither true nor false, a
 *                   // document that is neither an absolute path nor a viewer pane's ID
 *   404 not_found   // the caller's pane on no screen, a document the screen does not show
 *   409 ambiguous   // a path several viewer panes show; the error names them
 *
 * POST /api/viewer/comments/reply
 *
 * Add an agent's reply to annotation `number` of `document` (as above), with
 * a server-chosen ID, author "agent" and `from` the caller's pane and its
 * title (`splitty comments reply`). A reply does not reopen a resolved
 * annotation. Other clients get `mux.nudge` (reason "mux_op"). Never on a
 * grant socket.
 *
 * Request:
 *   { screenId: string, paneId: string, document: string, number: number, body: string }
 *
 * Response:
 *   200 { ok: true, paneId: string, number: number }
 *   400 invalid     // as above, a malformed body, a reply body that is empty, only
 *                   // whitespace or over 16,384 bytes
 *   404 not_found   // as above, a number the pane does not hold, an annotation not handed over
 *   409 ambiguous   // as above
 *   409 limit       // 50 replies in the thread, or the pane's 262,144 bytes
 *
 * POST /api/viewer/review/wait
 *
 * Wait for the user's verdict on viewer pane `viewerPaneId` of the caller's
 * screen (`splitty review`): the server names the wait in the viewer record
 * (`reviewWait`), nudges every client, and holds the request until the first
 * window's viewer.review_answer, without a deadline. The wait ends with the
 * answer, with the pane, or when the caller's connection ends, which answers
 * nothing; each end clears `reviewWait` and nudges every client. At most one
 * wait per viewer pane and 16 per server, in memory only. Never on a grant
 * socket.
 *
 * Request:
 *   { screenId: string, paneId: string, viewerPaneId: string,
 *     viewerRevision?: number }   // the open_viewer answer's, when the caller showed the document
 *
 * Response:
 *   200 { outcome: "approved" }                       // approved without notes
 *     | { outcome: "approved", review: string }        // approved, the review as notes
 *     | { outcome: "changes_requested", review: string } // the user requests changes
 *   400 invalid     // an empty screenId or paneId, a malformed body
 *   404 not_found   // the caller's pane on no screen, no viewer pane `viewerPaneId` on it
 *   409 busy        // another process waits for that pane
 *   409 changed     // the pane shows another revision than `viewerRevision`; no wait
 *   410 closed      // the pane closed before an answer
 *   429 busy        // 16 waits on the server
 *
 * Errors of the three endpoints are JSON { code, error }.
 */

/**
 * GET /api/mux/neighbor?screen=ID&pane=ID&dir=left|right|up|down
 *
 * Spatial neighbor query using the 2D grid projection of the layout tree.
 * Used by `splitty focus` to resolve directional pane navigation.
 *
 * Response:
 *   200 { paneId: string }            // "" if no neighbor found
 */

// ============================================================================
// 8. ARCHITECTURAL PATTERNS
//
// Not types — design decisions that shape the protocol's semantics.
// ============================================================================

/**
 * 8.1 Client-Set IDs
 *
 * Pane and screen IDs are generated by the client. It includes them in
 * mux.ops via newPaneId and screenId. The server uses them as-is.
 *
 * If omitted (e.g. CLI-initiated ops), the server generates IDs.
 *
 * This eliminates round-trip latency: the client creates a pane view
 * and assigns its ID before the server even processes the op.
 */

/**
 * 8.2 Shadow Mode (Phase A)
 *
 * The server applies mux.ops through the pure reducer and owns layout state.
 * Clients project snapshots and send layout intents without an acknowledgement
 * for accepted ops.
 *
 * Key properties:
 * - No ACK for accepted mux.ops; the server answers only with the
 *   mux.pane_spawned events an op causes, and with mux.op_failed when it
 *   rejects an op that would create a pane, an arrange_panes or an
 *   annotation op
 * - Every op runs its effects, from a client connection as from the CLI
 *   (POST /api/mux/op): the server spawns and kills pane sessions, and the
 *   client attaches to a spawned session after mux.pane_spawned
 * - Every connected client may change every screen; ops apply in arrival
 *   order and other clients learn of them through mux.nudge
 *
 * Future: When moving to server-authoritative mode (multi-client), the
 * server would start sending ACK/REJECT responses and broadcasting ops
 * to other clients. The op FORMAT stays the same — only the delivery
 * semantics change.
 */

/**
 * 8.3 Ops Model (not Events/Commands)
 *
 * Layout changes are Operations — typed structs that serve as both intent
 * and fact. There is no CQRS-style separation between Commands and Events.
 *
 * The flow is Redux-like:
 *   Op → Validate → Reduce (pure) → new State + Effects
 *
 * An op is always "I want this to happen." Whether it's applied optimistically
 * (client) or authoritatively (server) doesn't change the wire format.
 * A rejected op is simply an op that wasn't applied — no separate event type.
 */

/**
 * 8.4 2D Grid Projection
 *
 * The layout tree is projected into a flat list of PaneRects with relative
 * coordinates (0-1). Used by the server for spatial neighbor queries
 * (GET /api/mux/neighbor) which power `splitty focus left/right/up/down`.
 *
 * Pure function: LayoutNode → PaneRect[]. Computed on demand, not stored.
 * Uses a 90° cone filter.
 */

/**
 * 8.5 Unified Event Stream
 *
 * All server→client messages are part of one logical event stream,
 * discriminated by `type`. Every JSON event carries:
 * - `id`: unique event ID (format "e-" + 16 hex chars) for dedup/idempotency
 * - `timestamp`: Unix milliseconds when the event was created
 *
 * Session-scoped events additionally carry `sessionId`.
 *
 * Process events like `process.finished` and `session.exited` are
 * first-class event types, NOT wrapped in a generic notification envelope.
 * The server classifies them for the windows (`notice`: kind, severity,
 * title, governing switch, suppression); a window decides only what depends
 * on it: unread state, the pane it shows, its switches and presentation
 * (toast, badge, system notification).
 *
 * There is no generic `notification` type: a window notifies only for the
 * classified events above.
 */

// ============================================================================
// 9. WIRE FORMAT
//
// Application messages inside native transport frames (transport v1 below).
// ============================================================================

/**
 * Native Text frames contain UTF-8 JSON events, dispatched by their type.
 * Native Binary frames contain terminal output:
 * [1 byte: session ID length] [N bytes: session ID] [payload bytes].
 * Dispatch Text to the message handler and Binary to the attached session's
 * terminal. Both keep application ordering and delivery accounting.
 * Event IDs and timestamps belong to JSON events; binary output has neither.
 * The enclosing native frame includes its generation and receipt as described
 * under Native transport v1 below.
 */

// ============================================================================
// 10. NATIVE HOST STREAM
//
// The local service's hub prepares a host over SSH and opens a native stream to
// its daemon. Preparation steps arrive as transport Progress frames before
// acceptance, then RemoteReady precedes the daemon's mux.welcome. RemoteError
// reports a failed preparation. Older hubs may send remote.progress text before
// remote.ready; native readers ignore that historical progress form.
// A compatible Linux host bridge adds agent-bridge-v1 to mux.welcome when
// the daemon offers agent-tabs-v1. The local relay translates that negotiation
// and agent-tab-<cli>-v1 into RemoteReady fields. Without both hops, use only
// the terminal. The bridge consumes agent.control and originates agent.event.
// Ordinary daemon text and binary messages are relayed unchanged.
// Each stream owns its SSH connection. Closing it detaches the client while
// the daemon and its keeper-backed sessions continue. Reconnect is client-owned.
// An explicit, confirmed update intent applies to one attempt only and requires
// verified instance identity, keepers and the matching installed replacement.
//
// The target `<host>/<instance>` is that of a desktop app that is open on the
// host (see HostDesktops). Its stream starts and updates nothing there, and ends
// with `desktop_closed` once the app is closed or admits no devices any more.
// ============================================================================

/** Ordered preparation phases; install/update/started occur only when needed. */
type RemoteStep = "install" | "daemon" | "update" | "started" | "bridge";


/**
 * The hub's plan for an ordinary update of the host's daemon. An available
 * update keeps every session (the hub offers none that ends one), so a window
 * offers one only when `available` and `keepsSessions` are both true, names
 * `toVersion` as the version the host gets, and counts no screens or panes
 * that end. `toVersion` is present whenever `available` is true; older hubs
 * omit it, and the window names the local server's version instead.
 */
interface UpdatePlan {
  available: boolean;
  keepsSessions: boolean;
  toVersion?: string;
}

/** Sent once, right before the host daemon's first message. */
interface RemoteReady {
  type: "remote.ready";
  /** Bound to this authenticated carrier. Missing on older peers. */
  agentBridge?: 1;
  agentLaunchers?: ("claude" | "codex" | "agy")[];
  /** Hub decision; absent only on older hubs. */
  update?: UpdatePlan;
  /** The target as the hub validated it. */
  target: string;
  daemon: {
    version: string;
    /** Within the hub's protocol version and the one before. */
    protocol: number;
    /** Its sessions outlive it in keepers, so an update ends none; absent from an older hub: false. */
    keepsSessions?: boolean;
    /** Whether this socket's handshake started the daemon. */
    started: boolean;
  };
  /** The host's screens when the handshake ran (the reopen offer). Untrusted host data. */
  screens: { id: string; name?: string; panes: number }[];
}

/** From the hub, at any time after the host daemon's first message: whether the
 * host has sent nothing for some seconds although the hub asked it. The stream
 * stays open. A window that does not know the message ignores it. */
interface RemoteSilent {
  type: "remote.silent";
  silent: boolean;
}

/** Native host Text messages for agentBridge=1. The input/output variants
 * use splitty-agent/src/bridge.rs serde encoding. Routes are monotonically
 * allocated per connection and never reused. Open and Index accept shell PIDs
 * only from this connection's attached events. Detach and terminal exit revoke
 * panel routes and prune indexes. Disconnect ends every subscription. Send
 * serials increase per panel, with at most one pending and no automatic retry.
 * Control messages are limited to 256 KiB and events to 2 MiB.
 * A Frame with `shown` ("nothing" | "session" | "list" | "new" | "unclear")
 * announces that the host takes Observe. Never send it to a host that omits
 * `shown`: an unknown input ends the stream. An Index query carries the same
 * reports in `facts`, keyed by its tab routes, and older hosts ignore them.
 * `pictures: true` on a Frame announces in the same way that the host answers
 * Picture. Answers can come in any order. The host sends the recorded file, or
 * a smaller JPEG where an event could not hold it. `shell_output: true` does so
 * for Shell, the end of what a background command of the Frame has printed.
 * `limits` (HostAgentLimits) does so for Limits. That input has no answer: the
 * host decides whether it asks the CLI, and later frames carry the numbers.
 * `history_read` on a Frame is false while the host still reads the history of
 * its conversation, and true once it is there or there is none. A read that
 * failed counts as well and comes with `problem`. `process` on a Frame and on
 * an Index row is the agent in the foreground, `{ pid, start }`. `age` on a
 * Frame compares its conversation with that process: "blank" (the host is sure
 * that there is not one record), "own" (the first record is from after its
 * start) or "earlier". It is absent while the history is read, where it cannot
 * be reached and where the host cannot tell. `fresh` on an Index row tells whether
 * that process started a few seconds ago. Older hosts omit all of these.
 * `earlier: true` on a Frame offers Earlier on that panel only. Read before
 * the first displayed record of the same address. An empty ID asks for text
 * when there was only activity. An older host that omits the field must
 * never receive this input. Replies are matched by number and discarded
 * when the reader has left the conversation. They do not update a Frame.
 * A Frame may also contain `chat_events` (HostChatEvent[], up to 100).
 * A missing list or unknown kind adds no line. A permission decision is
 * dated with the tool result. Neither list changes requests or delivery.
 * A Frame may carry `subagent_results` (HostAgentSubagentResult[], up to 100)
 * in event order for the selected recent conversation. Older hosts and full
 * packets can omit them. These records grant no access to the child.
 * `writing` in HostAgentFacts announces that the desktop shows the text of an
 * answer that the history lacks. The host then sends it in `writing` of a Frame
 * (HostAgentWriting) and, while only this text changes, in Writing.
 * `compare: true` on a Frame or row asks for the visible text. Without any
 * Observe the host takes the desktop for an older one: a likely conversation
 * is a `suggestion` and only a certain or chosen one a `target`. Current
 * desktops type messages into the terminal and send none here. */
interface HostAgentFacts {
  title?: string;
  /** The program status (OSC 7501) as the terminal's server recorded it. */
  status?: { state: string; title?: string; updated_at: number };
  /** Visible text, only while the host asks. Dropped before a message is too large. */
  screen?: string;
  /** The desktop shows `writing`. */
  writing?: boolean;
}
type HostChatEvent = { id: string; at: string } & (
  | { kind: "background"; outcome: "completed" | "failed" | "interrupted"; name?: string; exit_code?: number }
  | { kind: "turn"; outcome: "failed" | "interrupted"; turn_id?: string }
  | { kind: "permission"; granted: boolean }
  | { kind: "command_declined" | "compaction" | "review_started" | "review_ended" }
);

interface HostAgentSubagentResult {
  id: string; // Native event within this conversation
  agent: string; // Exact agentctl address
  name: string;
  at: string; // RFC 3339
  outcome: "completed" | "failed" | "interrupted";
  duration_ms?: number;
}

/** A message that an agent is writing. A Frame lists them after its entries. */
interface HostAgentWriting {
  id: string;
  text: string;
  /** The beginning of the text is not known. */
  cut?: boolean;
}
/** Usage limits of the account that the CLI is signed in with on the host.
 * Missing without a verified or chosen conversation and for a CLI without such
 * numbers. Names have at most 40 letters, digits, spaces and `.-_+()/`, and
 * hold no identifier such as a UUID. Times are Unix seconds. */
interface HostAgentLimits {
  plan?: string;
  /** At most 16. `scope` names a model or a group of models, and is missing for
   * a window that applies to all. `used` is a whole percentage. A window that
   * has reset is left out. */
  windows: { scope?: string; minutes?: number; used: number; resets?: number }[];
  /** When the oldest of the numbers was stated. */
  at?: number;
  /** A query is running. */
  asking?: boolean;
  /** Take an unknown value for "failed". Earlier numbers stay after a failure. */
  problem?: "no_limits" | "failed";
}
interface HostAgentControl {
  type: "agent.control";
  route: number;
  input: { Open: number } | { Index: unknown } | { Choose: unknown }
       | { Details: boolean } | "Suspend" | "Resume" | "Close"
       | { Observe: HostAgentFacts }
       /** Number, entry and key of a thumbnail in the panel's current Frame. */
       | { Picture: [number, string, string] }
       /** Number and ID of a background command. */
       | { Shell: [number, string] }
       /** Number, displayed address and exclusive message ID. */
       | { Earlier: [number, string, string] }
       /** The user sees the limits (false) or wants new numbers (true). */
       | { Limits: boolean }
       | { SetModel: [number, unknown, { model: string; effort: string }] }
       | { Send: [number, unknown, string] };
}
interface HostAgentEvent {
  type: "agent.event";
  /** Closed on route zero disables the adapter but leaves terminals usable. */
  route: number;
  output: { Frame: unknown } | { Index: unknown } | "Closed"
        | { Ack: [number, { Ok: null } | { Err: string }] }
        /** An encoded PNG, JPEG or WebP file, or null if the host has none. */
        | { Picture: [number, { data: string } | null] }
        /** `cut`: there is more in front of the text. */
        | { Shell: [number, { text: string; cut: boolean } | null] }
        /** Up to 50 Frame entries in conversation order, without media.
         * `more` asks the reader to continue before the new first ID.
         * null means unavailable, including an anchor that is gone. */
        | { Earlier: [number, { entries: unknown[]; more: boolean } | null] }
        /** All messages in work, in place of those before. The number is the
         * length in bytes of the text that the desktop has, and `text` follows
         * it; zero replaces the text. The first output of a connection is a
         * Frame. A desktop that lacks what comes before ends the subscription. */
        | { Writing: [number, HostAgentWriting][] };
}

/**
 * Retrying can help for `unreachable`, `daemon`, `bridge` and `internal`
 * (and close code 4001); the other codes need the user.
 */
type RemoteErrorCode =
  | "invalid_target" //   not a valid [user@]host[:port]; no ssh was started
  | "host_key" //         unknown or changed host key (hint: run `ssh <target>` once)
  | "auth" //             the host accepted no key; the hub never prompts
  | "unreachable" //      ssh could not connect (status 255)
  | "unsupported_host" // not Linux, no POSIX sh, or no server for its architecture
  //                      (with update=1: none of the local server's version to update
  //                      to; the daemon keeps running)
  | "unsupported_environment" // local loopback/process reservation authority is unavailable; no SSH started
  | "install" //          the upload, its checksum or the unpacked server failed
  | "daemon" //           the handshake or the daemon start failed (with update=1 also:
  //                      the stop failed, or the old daemon had not ended yet)
  | "incompatible" //     the daemon's protocol is outside the window; it keeps running
  | "migration_unavailable" // legacy migration cannot be verified; no update is offered
  | "bridge" //           remote-bridge ended before the daemon's first message
  | "desktop_closed" //   the app with this address is not open any more, or admits
  //                      no devices; retryable false
  | "forward" //          only from /api/remote/forwards: the forward failed, or the
  //                      host's SSH configuration forwards ports itself
  | "internal"; //        a local problem (no ssh client, no free port)

interface RemoteError {
  type: "remote.error";
  retryable: boolean;
  update?: UpdatePlan;
  code: RemoteErrorCode;
  message: string;
  /** What the user can do, where there is something. */
  hint?: string;
  /** For `incompatible`: the host daemon's version and protocol. */
  version?: string;
  protocol?: number;
  /** For `incompatible`: its sessions outlive it, so an update ends none. */
  keepsSessions?: boolean;
  /** For `incompatible`: the last observed screen directory, as in `remote.ready`.
   * Current maintenance eligibility never permits deliberately ending sessions. */
  screens?: { id: string; name?: string; panes: number }[];
  /** Positive, native-verified offer; needs a new explicit confirmation.
   * Conditional host proof tokens never become renderer-selected authority.
   */
  migration?: LegacyMigrationOffer;
}

interface LegacyMigrationOffer {
  available: true;
  fromVersion: string;
  toVersion: string;
  /** Keeper-backed sessions observed by the host's read-only preflight. */
  sessions: number;
}

type RemoteHubMessage = RemoteReady | RemoteError | RemoteSilent;

/** From the bridge on a host to a daemon, after mux.welcome and after each
 * change: the apps that are open there now, at most 8 with 200 Screens each.
 * The bridge looks every three seconds. Absent from older bridges. */
interface HostDesktops {
  type: "host.desktops";
  desktops: OpenDesktop[];
}

/**
 * PUT /api/remote/host-preferences
 *     { target: string, alias?: string | null, hidden?: false }
 * DELETE /api/remote/hosts  { target: string }
 *
 * Local display names and removal tombstones in remote-host-preferences.json,
 * shared by the local server's clients. The native operations require a local main connection and are absent
 * from the control socket.
 * Read preferences through remote.directory.get. Preference files are
 * owner-only and replaced atomically.
 *
 * PUT requires at least alias or hidden:false. Omitted fields preserve their
 * previous value. Aliases are trimmed, at most 200 characters, with no control
 * characters; null or an empty trimmed string clears the alias. Targets pass
 * SSH target validation unchanged. Unknown fields are rejected. Aliases are
 * display metadata and never affect SSH routing or user selection. An alias
 * keeps a visible target discoverable after it ages out of the recent list.
 *
 * DELETE removes the target's recent entry, alias and cached screen directory,
 * and persists a hidden tombstone so ~/.ssh/config cannot reintroduce it.
 * It does not modify SSH config, remembered open screens, forwards, running
 * connections, remote sessions or processes. Hidden targets are omitted by
 * remote.directory.get. An observation for a hidden host cannot resurrect
 * its directory. A successful explicit
 * CLI/desktop connection unhides its target; PUT hidden:false reveals it for
 * an intentional hub connection, including when it is already running.
 * Automatic hub reconnects preserve tombstones and do not record recents.
 *
 * Metadata writes share an OS file lock across local processes, including
 * recording recents, preference changes, removal and catalog merges.
 *
 * Response:
 *   PUT 200 RemoteHostPreference
 *   DELETE 204
 *   400 { error: string }   (invalid body or malformed JSON)
 *   415                     (not application/json)
 *   500 { error: string }   (metadata could not be written)
 */
interface RemoteHostPreference {
  target: string;
  alias?: string;
  hidden?: boolean;
}

/**
 * PUT /api/remote/host-order  { order: string[] }
 *
 * The order in which the user arranged the client's host groups in the screen
 * list, by SSH target, in remote-host-order.json beside the preferences (a
 * file of its own: the preference reader rejects unknown fields). Local
 * screens always come first; hosts not listed follow the listed ones in the
 * order their screens first appear. Same native role checks, control-socket absence, lock and private atomic
 * writes as host preferences;
 * never contacts a host.
 *
 * PUT replaces the whole order: at most 256 targets, each passing SSH target
 * validation unchanged, a repeated target kept once; anything else, a value
 * that is not a list of strings or an unknown field is refused without a
 * write. Forgetting a host (DELETE /api/remote/hosts) removes it from the
 * order. A missing or corrupt file reads as an empty order.
 *
 * Response:
 *   PUT 200 RemoteHostOrder (as stored)
 *   400 { error: string }   (invalid body or malformed JSON)
 *   415                     (not application/json)
 *   500 { error: string }   (the order could not be written)
 */
interface RemoteHostOrder {
  version: 1;
  order: string[];
}

/**
 * GET /api/remote/screens
 * PUT /api/remote/screens
 * PUT /api/remote/screens/host   (native remoteScreens.updateHost; hub-host-state-v1)
 *
 * The client's list of open remote screens, remembered across restarts by
 * the local server in `remote-screens.json` in its configuration directory
 * (owner-only, replaced atomically), shared by windows and embedded servers
 * using that configuration directory. Native local main operations only;
 * not on the control socket.
 *
 * GET returns the list; a missing, unreadable or corrupted file is an empty
 * list, and entries of a hand-edited file that break the rules below are
 * left out.
 *
 * PUT /api/remote/screens/host is how windows write: the body
 * (RememberedHostScreens) names one host, and the server replaces only that
 * host's entries, in the place of its first one (a new host goes last), with
 * `closed` on each when the body sets it; an empty `screens` forgets the host.
 * The replacement runs under a file lock of all local servers with this
 * configuration, so windows that show different hosts never undo each other's
 * entries. At most 200 are kept. A window writes only the hosts it shows or
 * showed: a host whose last screen leaves the window is forgotten, a host the
 * window closed keeps its screens as `closed`. No window brings back `closed`
 * entries at start. Without hub-host-state-v1 a window writes nothing.
 * It also writes a host when it opens the first screen there and the entries
 * stay the same: the service of a desktop learns from the writes which hosts
 * are open. If the application is lost without having quit, the answers to the
 * one that takes the desktop over name them as `lostHosts`, and that one
 * connects them at its start. They are kept in memory only.
 * The body is refused (400) under the rules below for its target and screens.
 *
 * PUT /api/remote/screens replaces the whole list with the body
 * (`Content-Type: application/json`) and answers with the list as stored; it
 * remains for older clients. A body that breaks a rule is refused as a whole
 * and nothing is written:
 *   - `version` is 1, and there are no other fields;
 *   - at most 200 screens;
 *   - `target` passes the SSH target validation as it is (no blanks around it);
 *   - `screenId` has 1 to 256 characters, `name` at most 200;
 *   - `position` is a non-negative integer;
 *   - each (`target`, `screenId`) once.
 *
 * Response:
 *   200 RememberedScreens
 *   400 { error: string }   (a body without the shape, or not JSON)
 *   415                     (not application/json)
 *   500 { error: string }   (the file could not be written)
 */
interface RememberedScreens {
  version: 1;
  /** In the client's order. */
  screens: RememberedScreen[];
  /** Targets that a lost application of this desktop had open. Only in the
   * answers to GET and to PUT /api/remote/screens/host, absent when empty and
   * not in the file. */
  lostHosts?: string[];
  /** The same for the daemon of the service's own machine (see
   * HubDirectory.ownDaemon), which stands apart in the answers only. */
  ownScreens?: RememberedScreen[];
  ownWasLost?: boolean;
}

interface RememberedScreen {
  target: string;
  /** The screen's id on the host. */
  screenId: string;
  /** Its name when last seen, to show it before the host is connected. */
  name?: string;
  /** Its place among the window's screens, local ones included. */
  position?: number;
  /** Its host was closed in the client; offered again, not reopened unasked. */
  closed?: boolean;
}

/** The body of PUT /api/remote/screens/host; no other fields. */
interface RememberedHostScreens {
  target: string;
  screens: { screenId: string; name?: string; position?: number }[];
  /** The host was closed in the window. */
  closed?: boolean;
}

/**
 * GET    /api/remote/forwards -> 200 RemoteForward[] (active up/down only)
 * POST   /api/remote/forwards OpenRemoteForward -> 200 RemoteForward
 * DELETE /api/remote/forwards RemoteForwardKey -> 204
 *
 * Native local main role checks apply;
 * neither forwarding endpoint is exposed on the control socket.
 *
 * One owned, foreground ssh -N -T -a -x per mapping, from
 * <bind>:<local> here (default 127.0.0.1) to localhost:<port> on the host. Fixed/explicit local
 * ports are exact. autoLocal rules and unsaved automatic mappings use the remote port if free, or a free alternate.
 * Default IPv4 loopback/wildcard candidates are also checked on IPv6 loopback; only unavailable IPv6
 * is exempt. No dummy IPv6 listener is left behind. Configured LocalForward,
 * RemoteForward and DynamicForward are refused (code "forward").
 *
 * OpenSSH must confirm local binding through a fixed local readiness command,
 * then stay alive and answer the local TCP probe; IPv6 is rechecked before and
 * after setup. Configuration lookup and readiness each have a 15-second bound.
 * Multiplex reuse and backgrounding are disabled for these owned processes.
 * Service traffic is raw TCP: HTTP, TLS and WebSockets carry no injected Splitty
 * authentication. Labels never affect commands, destinations or URLs.
 *
 * POST reuses an active/opening forward; a different explicit local port is
 * refused. Explicit success enables an existing saved rule and persists a new
 * selected local; preserveRestore:true keeps the existing enabled choice instead.
 * Failure preserves prior durable values and closes any new
 * uncommitted tunnel. POST alone never remembers a mapping. automatic:true
 * refuses a disabled rule, cannot select local, and never changes preferences.
 * Unknown fields retain legacy POST/DELETE behavior (ignored).
 *
 * DELETE (Stop) persists enabled:false first when saved, then waits for earlier
 * opening/rebuild work and port release. A failed durable write leaves the live
 * tunnel alone. Saved entries already stopped return 204; only absent unsaved
 * entries return 404. These operations and preference mutations are ordered per
 * target/remote key, including cleanup when a caller disconnects.
 *
 * A forward survives screen detachment and Forget until Stop/server exit.
 * After SSH exits it is down while rebuilding on the SAME reserved local port
 * with 1, 2, 4, 8, then 10-second backoff. At most 32 active/opening per target.
 * All returned lists are ordered by canonical target and remote port.
 *
 * Both APIs' error bodies are RemoteForwardFailure:
 *   400 {error}                  invalid body/target/port/label
 *   404 {error}                  Stop of an absent unsaved forward
 *   409 {error,code}             local_port_conflict, forward_paused,
 *                                active_mapping_conflict, forward_limit,
 *                                preference_limit (see types below)
 *   500 {error,code}             storage_failure; prior preferences unchanged
 *   500 {error,code:"internal"}  other local failure (e.g. no ssh client)
 *   502 {error,code,hint?}       existing SSH/forward failure and hint
 * Existing 401, 403 and 415 content-type handling is unchanged.
 */
interface RemoteForwardKey {
  target: string;
  /** Integer from 1 through 65535. Target uses existing SSH canonicalization. */
  port: number;
}

interface OpenRemoteForward extends RemoteForwardKey {
  /** Numeric local IP; default loopback. Explicit wildcard/LAN/VPN enables network access. */
  bind?: string;
  /** Permit a free alternate on initial start/restore; explicit local remains exact. */
  autoLocal?: boolean;
  /** Exact local port, integer 1..65535. Omitted: fixed saved local, else best effort. */
  local?: number;
  /** Omitted/false is explicit consent; true cannot be combined with local, bind or autoLocal. */
  automatic?: boolean;
  /** Explicit opening preserves the saved restore choice instead of enabling it. */
  preserveRestore?: boolean;
}

interface RemoteForward {
  /**
   * Names this forward alone. It stays while the forward is rebuilt, and the
   * next one of the same port has another. Absent from servers up to 0.7.8.
   */
  id?: string;
  /** Omitted means 127.0.0.1. */
  bind?: string;
  target: string;
  /** The host's port. */
  remote: number;
  /** The port here. */
  local: number;
  /** `http://localhost:<local>`; the announced hostname stays localhost. */
  url: string;
  state: "up" | "down";
}

/**
 * GET    /api/remote/forward-preferences -> 200 RemoteForwardPreferences
 * PUT    /api/remote/forward-preferences SaveRemoteForward -> 200 SavedRemoteForward
 * DELETE /api/remote/forward-preferences RemoteForwardKey -> 204 (idempotent Forget)
 *
 * Metadata only: never connects, reserves a port or starts/retries a forward.
 * PUT merges supplied fields; unknown fields and null values are invalid.
 * Create: omitted enabled defaults to true for legacy clients; native supplies false
 * until restoration is explicitly chosen. Omitted local uses the active forward's actual port or
 * the remote port, omitted label is "". Update: omitted fields are preserved.
 * Supplied enabled changes restoration only, never starts or stops a live tunnel. Supplying a local different from an active up/down forward yields
 * active_mapping_conflict. Explicit POST may resume a saved rule; native sends
 * preserveRestore:true so one-off forwarding does not change restoration.
 * Forget removes saved metadata/errors, leaving an active forward supervised.
 *
 * Persisted atomically as remote-forwards.json in the private config directory:
 * {version:1,forwards:[{target,remote,local,bind,autoLocal,label,enabled}]}; modes 0700/0600 on
 * Unix. Max 32 saved entries per target and 256 overall, disabled included;
 * overflow is preference_limit, without eviction. Invalid/missing/unreadable
 * files read empty without rewrite. No credential or lastError is stored.
 *
 * After successfully sending remote.ready, the hub attempts that target's
 * enabled inactive mappings independently of relay/discovery. Startup, reads,
 * authentication and edits never restore. Initial failures retry only on later
 * readiness or explicit action; no new RemoteHubMessage is introduced.
 */
interface SaveRemoteForward extends RemoteForwardKey {
  bind?: string;
  autoLocal?: boolean;
  local?: number;
  /** At most 200 Unicode characters. "" clears; omitted preserves/defaults. */
  label?: string;
  /** Local restore consent. Omitted preserves the prior value or legacy true default. */
  enabled?: boolean;
}

interface SavedRemoteForward {
  /** Omitted means 127.0.0.1. */
  bind?: string;
  /** Omitted means fixed local port for saved rules. */
  autoLocal?: boolean;
  target: string;
  remote: number;
  local: number;
  label: string;
  enabled: boolean;
  /**
   * Runtime only. Latest saved-opening/restore failure, never imported from disk.
   * Clears on successful opening, Stop, Forget or actual saved-local change;
   * label-only edits preserve it. Established recovery is active state:"down".
   */
  lastError?: { code: string; message: string; hint?: string };
}

interface RemoteForwardPreferences {
  version: 1;
  forwards: SavedRemoteForward[];
}

type RemoteForwardConflictCode =
  | "local_port_conflict"     // Exact local unavailable on either supported family.
  | "forward_paused"          // Automatic action cannot resume disabled consent.
  | "active_mapping_conflict" // Stop active mapping before changing its local port.
  | "forward_limit"           // 32 active/opening for this target.
  | "preference_limit";       // 32 saved for this target / 256 total.

interface RemoteForwardFailure {
  error: string;
  code?: RemoteForwardConflictCode | ReverseForwardConflictCode
    | "storage_failure" | "internal"
    | "host_key" | "auth" | "unreachable" | "unsupported_host" | "unsupported_environment" | "forward";
  hint?: string;
}

/**
 * Reverse forwards: a port of this machine shared with a host.
 *
 * GET    /api/remote/reverse-forwards -> 200 ReverseForward[] (active up/down only)
 * POST   /api/remote/reverse-forwards OpenReverseForward -> 200 ReverseForward
 * DELETE /api/remote/reverse-forwards ReverseForwardKey -> 204
 * GET    /api/remote/reverse-forward-preferences -> 200 ReverseForwardPreferences
 * PUT    /api/remote/reverse-forward-preferences SaveReverseForward -> 200 SavedReverseForward
 * DELETE /api/remote/reverse-forward-preferences ReverseForwardKey -> 204 (idempotent Forget)
 *
 * Authentication and guards as the forward APIs; none is on the control
 * socket. Unknown fields and null values are refused (400) on every body;
 * there is no `automatic`.
 *
 * Per start, the hub runs the install's prepare (a Darwin host is refused
 * with unsupported_host), `<server> remote-relay prepare` over a stdio-only
 * ssh (one JSON line {version:1, dir}), then one owned `ssh -T -a -x` with
 * the hardening options, no multiplex reuse or backgrounding,
 * `-R <dir>/<16 hex>.sock:localhost:<local>` and the command
 * `<server> remote-relay serve --port <port> --socket <that path>`. The
 * relay prints SPLITTY_RELAY_READY_V1, or SPLITTY_RELAY_FAILED_V1 <code>
 * <message> (host_port_conflict, listen, socket, unsupported), within 20 s.
 * It listens on 127.0.0.1:<port> and [::1]:<port> (when the host has it)
 * and relays only connections whose client socket has its own uid in
 * /proc/net/tcp(6). This side writes a newline to its stdin every 10 s; it
 * ends after 45 s without one, or at end of input, and removes its socket.
 * Configured LocalForward/RemoteForward/DynamicForward are refused (code
 * "forward"), as for forwards.
 *
 * POST returns an active mapping when `local` matches (active_mapping_conflict
 * otherwise), enables an existing saved rule and saves its local on success,
 * and never creates a rule. The local server's own port is refused with
 * local_port_reserved. DELETE persists enabled:false of a saved rule first,
 * then ends the ssh; 404 only for an absent unsaved mapping. A reverse forward
 * whose ssh ends is `down` while it is rebuilt with the same ports (backoff 1,
 * 2, 4, 8, then 10 s). At most 32 active/opening per target, apart from
 * forwards.
 *
 * Preferences are metadata only: PUT creates an enabled rule (local from the
 * request, else the active mapping's, else port) or changes local; DELETE
 * removes it and leaves an active mapping running. Persisted atomically as
 * remote-reverse-forwards.json in the private config directory:
 * {version:1,forwards:[{target,remote,local,enabled}]}; 32 per target, 256
 * in total (preference_limit); invalid files read empty without rewrite.
 * After remote.ready the hub opens that target's enabled inactive rules;
 * failures are the runtime lastError.
 *
 * Error bodies are RemoteForwardFailure, with the forward APIs' statuses.
 */
interface ReverseForwardKey {
  target: string;
  /** The host's port, integer 1..65535. */
  port: number;
}

interface OpenReverseForward extends ReverseForwardKey {
  /** The port here, integer 1..65535; only localhost here is reached. */
  local: number;
}

interface ReverseForward {
  target: string;
  /** The host's port. */
  remote: number;
  /** The port here. */
  local: number;
  state: "up" | "down";
}

interface SaveReverseForward extends ReverseForwardKey {
  local?: number;
}

interface SavedReverseForward {
  target: string;
  remote: number;
  local: number;
  enabled: boolean;
  /** Runtime only, as for saved forwards. */
  lastError?: { code: string; message: string; hint?: string };
}

interface ReverseForwardPreferences {
  version: 1;
  forwards: SavedReverseForward[];
}

type ReverseForwardConflictCode =
  | "host_port_conflict"    // The host's port is in use there.
  | "local_port_reserved";  // The local server's own port is never shared.

// ============================================================================
// 11. LOCAL EDITOR HANDOFF (client-side, not a host/server command)
//
// Explicit "Open Folder in" submenu action on a hub terminal, never a server
// command. The native app builds and dispatches the folder URI in its own
// process, using the fields below:
//   remote folder: { target, cwd, editor? }
//   local folder:  { editor, cwd, wslDistro? }
// Editor is "vscode" (remote default), "zed" or, for remote folders only,
// "sftp" (the OS's handler for sftp: links); unknown values are rejected.
// A handoff ends with the OS dispatch or an error. It is no acknowledgement
// of installation, successful opening or SSH connection.
//
// Target comes from the owning connection; cwd from that pane's session.
// The UI rechecks their identity at click time. The native app independently
// validates inputs and generates only fixed folder URIs, never accepting an
// arbitrary URI, executable or command string. Generic openers stay HTTP(S).
// Dispatch requires a deliberate click and revalidated local intent.
interface RemoteEditorFolder {
  /** SSH alias/hostname/IPv4 with optional username. For VS Code and Zed, ports/IPv6 need an alias and VS Code also rejects all-hex aliases; sftp takes ports and bracketed IPv6 as given. */
  target: string;
  cwd: string;
  editor?: "vscode" | "zed" | "sftp";
}
interface LocalEditorFolder {
  editor: "vscode" | "zed";
  /** Supported absolute Linux/macOS directory; Windows local sessions run in WSL. */
  cwd: string;
  /** From /api/build; 1–64 ASCII letters, digits, dots, underscores or hyphens. */
  wslDistro?: string;
}
// VS Code: vscode://file/<path>/ or vscode://vscode-remote/wsl+<distro>/<path>/
// SSH: vscode://vscode-remote/ssh-remote+<encoded-target>/<path>/
// Zed: zed://file/<path>/ or zed://ssh/<target>/<path>/
// Zed with wslDistro is disabled/rejected: its URL handler has no WSL form.
// SFTP: sftp://<target>/<path>/ (remote only; the target unchanged).

// Settings API: GET/PATCH /api/home/settings includes terminal.allowOsc52Write
// (boolean, default true). PATCH false persists an opt-out. The on-disk TOML
// key is terminal.allow_osc52_write. This permits writes only, never OSC 52 reads.


// GET/PATCH /api/home/settings includes agents.showSubagentResults (boolean,
// default true). It persists as show_subagent_results under [agents] and
// controls the local display of results in both local and remote chats.
// agents.showChatEvents (boolean, default true, show_chat_events in [agents])
// separately controls the display of chat_events for these same chats.

// Settings API: GET/PATCH /api/home/settings includes drawer.pinned (boolean,
// default false), persisted as pinned under [drawer] in config.toml. Clients
// restore it before mounting the workspace, from their assigned local service.


// Confirmed external-editor requests (editor-open-v1 in mux.welcome).
// POST /api/editor/open or native editor.open; native UI
// or owner socket, never grants.
// Resolves on the originating server; only regular files/folders are accepted.
export interface EditorOpenRequest {
  sessionId: string;
  path: string;
  editor?: "vscode" | "zed" | null;
}
// 200 { outcome: "dispatched" } means OS handoff, not successful connection.
// Errors: 400 invalid_path, 404 session_not_found / unsupported route,
// 409 no_client | ambiguous_client | denied | disconnected,
// 429 busy, 408 expired, 502 dispatch_failed; JSON {code,error}.
// Invalid JSON / unknown fields use the framework's 4xx rejection.
export type EditorClientMessage =
  | { type: "editor.register" }
  | { type: "editor.result"; requestId: string; outcome: "dispatched" | "denied" | "failed" | "expired" | "disconnected" };
export type EditorServerMessage =
  | { type: "editor.request"; requestId: string; sessionId: string; path: string; kind: "file" | "folder"; editor: "vscode" | "zed" | null; expiresAt: number }
  | { type: "editor.cancelled"; requestId: string };
// expiresAt is UTC Unix milliseconds; requests last at most 30 seconds.
// These messages are transient, connection-bound, and have no generic event ID.

// Files offered to the windows of a session (file-offer-v1 in mux.welcome),
// by `splitty download <file>` in a pane. POST /api/file/offer on the owner
// socket or native file.offer, never grants.
// The server opens the regular file
// (links followed, at most 512 MiB) and keeps it open: the window reads the
// file as it was at offer time.
export interface FileOfferRequest {
  sessionId: string;
  path: string;
}
// The request waits: 200 { outcome: "saved" } once a window read the last
// chunk. Errors: 400 invalid_path, 404 session_not_found / unsupported route,
// 413 too_large, 409 no_client | declined | disconnected, 408 expired (no
// accept within 60 seconds), 429 busy (8 offers pending, or 2 for the
// session), 500 read_failed; JSON {code,error}.
// The offer goes to every connection that sent file.register and is attached
// to the session. The first file.accept takes it (the others get file.closed
// "taken"); only that connection reads, at the next offset only, 1 MiB per
// chunk. file.decline from every recipient declines it; from the accepting
// connection it cancels the transfer. An accepted offer whose reader sends
// nothing for 60 seconds, or detaches, ends as "disconnected".
export type FileClientMessage =
  | { type: "file.register" }
  | { type: "file.accept"; offerId: string }
  | { type: "file.decline"; offerId: string }
  | { type: "file.read"; offerId: string; offset: number };
export type FileServerMessage =
  | { type: "file.offer"; offerId: string; sessionId: string; name: string; size: number; expiresAt: number }
  | { type: "file.chunk"; offerId: string; offset: number; data: string; eof: boolean }
  | { type: "file.closed"; offerId: string; reason: "taken" | "declined" | "expired" | "disconnected" | "failed" };
// offerId is 32 hex digits; name is the file's last path component as the
// server has it (untrusted: the window shows it as text and saves the file
// under a safe name); data is standard base64; expiresAt is UTC Unix
// milliseconds. Transient, connection-bound, no generic event ID.

// The documents of viewer panes (viewer-v1 in mux.welcome). A window reads
// one over the connection whose screen holds the pane, never through the
// control API: offset 0 first, then each next offset with the `version` of
// the first answer. The server keeps nothing between chunks and runs reads off
// the connection's message loop, at most 4 per connection (`busy` beyond, and
// while the connection's output has no room for a chunk). A file is opened anew
// for every read (links followed, regular files of at most 8 MiB or 96 MiB with media enabled for a supported recording, never
// waiting on a FIFO); its version is f-<size>-<mtime ns>-<inode> of the opened
// file, so a file changed between two chunks fails with `changed`. A text
// document is read from the pane record (at most 256 KiB, version
// t-<size>-<16 hex of its SHA-256>). Reading changes no state and reaches no
// other client. For a comparison the patch is computed on demand and the
// version is d- followed by the full SHA-256 digest of the result in hex.
// A patch holds at most 8 MiB, 200,000 lines and 5,000 files. In place of the
// changes of a file with more than 2 MiB of them, or without room, stands the
// line "Not shown: " with the reason. New files without content, as in
// comparisons without `branch`, are lines "Untracked: " with the name. A
// carriage return or a NUL within a line stands there as U+240D or U+2400.
// Before the first file there can be these lines (branch-changes-v1):
// "Branch: " with the name, "Since: " with the other branch and the commit,
// "Commits: " and "Behind: " with the numbers of CheckoutStanding, an "Other: "
// for each of its others, "Unlisted: " with the number of changed files that
// have no room even for their names, and "Unreadable: " with the number of
// folders that cannot be read, whose new files are missing.
// viewer-folders-v1. One scan of at most 2,048 children and 384 KiB of
// valid names. The listing is a single JSON document in a viewer.chunk,
// version l- followed by the hex SHA-256 of that JSON. Size is in bytes.
export type ViewerFolder = {
  entries: { name: string; kind: "folder" | "file" | "other"; size: number; link: boolean }[];
  incomplete: boolean;
};
// viewer-trees-v1. All below a folder, a folder before what it holds. Links,
// special files, unfinished uploads and what cannot be read are left out and
// not followed; leftOut counts all but the uploads. At most 20,000 entries
// and 2 MiB of paths. One JSON document in ordinary chunks.
export type ViewerTree = {
  entries: { path: string; kind: "folder" | "file"; size: number; version?: string }[];
  leftOut: number;
  incomplete: boolean;
};
// viewer-changes-v1. The working tree against the last commit, or with `since`
// (branch-changes-v1) against where its branch began; commits since then,
// staged and unstaged changes together. Each answer is one JSON document in ordinary
// chunks. The version of a file's answer is g-<stamp>-<digest>, that of a
// folder's g-<digest>. While the stamp holds, ifVersion is answered without
// running Git. Two of these reads run per connection, beside the four others.
export type ViewerChangeStatus = "unchanged" | "modified" | "new" | "deleted" | "conflicted";
export type ViewerFileChange = {
  status: ViewerChangeStatus;
  /** A unified patch of this file alone. Absent for unchanged and new files
   * and above 2 MiB. Renames are a deleted and a new file. */
  patch?: string;
};
/** At most 2,048 files and 384 KiB of names, relative to the folder. A path
 * ending in a slash is an untracked repository of its own. Incomplete also
 * where a folder cannot be read. */
export type ViewerFolderChanges = {
  entries: { path: string; status: Exclude<ViewerChangeStatus, "unchanged"> }[];
  incomplete: boolean;
} & CheckoutStanding;
export type ViewerClientMessage = {
  type: "viewer.read";
  /** viewer-changes-v1, only on a pane of one file or folder. Compare that
   * file, or with browse the folder or child it names. Repeat on each chunk.
   * documentVersion is the file version the reader shows; another one fails
   * with changed. No picture > 0, media, rangeBytes or htmlAssets. */
  changes?: {
    documentVersion?: string;
    /** branch-changes-v1. `base` as in a GitComparison with `branch`. */
    since?: { base?: string };
  };
  /** viewer-folders-v1, only on a pane naming one directory. List this
   * absolute directory or preview one plain child as a regular file up to
   * 8 MiB without rangeBytes. Repeat on each chunk. No picture > 0
   * or htmlAssets. Media requires rangeBytes. Navigation is local. */
  browse?: { directory: string; name?: string };
  /** viewer-trees-v1. All below the directory that browse names alone. Repeat
   * on each chunk. No changes, media, rangeBytes or htmlAssets. */
  tree?: true;
  /** viewer-html-assets-v1. Repeat on each chunk of a separate read.
   * Check the single HTML file record and its ordinary file version without
   * following symlinks. root is its explicitly permitted containing directory
   * or ancestor, excluding /. An empty list still verifies an inline document.
   * Up to 32 static relative sources, 2 MiB each and 4 MiB total. Raster images,
   * JS/MJS, CSS and fonts. The result is a JSON object mapping allowed sources
   * to standard base64 bytes. Version a- followed by the hex SHA-256 of that JSON.
   * viewer-html-assets-v2: file, with empty sources, asks for one of these
   * resources by itself. The answer is its bytes with an ordinary file version,
   * and ifVersion works. Refused with too_large beyond maxBytes or 8 MiB, and
   * with invalid where path, type or content is not permitted. Each chunk checks
   * the document's version again: changed means the document or the resource. */
  htmlAssets?: {
    document: string;
    documentVersion: string;
    root: string;
    sources: string[];
    file?: { source: string; maxBytes: number };
  };
  /** viewer-ranges-v1. One single-path regular file or named folder child.
   * 0 for metadata only at offset zero, otherwise 1 through 1 MiB, returning
   * up to the end of the file. The reply size and eof describe the full file.
   * Pin version across seeks, even at offset zero. No HTML supplement.
   * Playback with media up to 2^53 - 1 bytes, downloads up to 512 MiB. */
  rangeBytes?: number;
  /** Opt in on each chunk for audio/video. Without rangeBytes the limit
   * is 96 MiB on media-aware services, 8 MiB on earlier ones. */
  media?: boolean;
  /** At most 128 bytes; echoed in the answer. */
  requestId: string;
  paneId: string;
  /** The place among a pane's pictures, in every message of the read; 0 when absent. */
  picture?: number;
  offset: number;
  /** Required when offset > 0. */
  version?: string;
  /** Offset 0 only: answer viewer.unchanged when the document has it. */
  ifVersion?: string;
};
/** viewer-write-v1. What the user has saved for the file of a pane that names
 * one file, or a new file in the folder of one. At most 1 MiB of UTF-8. The
 * file keeps its permissions, and a link stays one. The writes of a connection
 * run one after the other, beside the reads: at most 8 at once, `busy` beyond.
 * A lost connection does not undo one. */
export type ViewerWriteMessage = {
  type: "viewer.write";
  requestId: string;
  paneId: string;
  text: string;
} & (
  /** The version that the text was made from; another one fails with changed. */
  | { version: string; create?: false; browse?: never }
  /** A file that is not there, otherwise it fails with exists: that of the
   * pane, or with browse a new one in a folder, named as in viewer.read. */
  | { create: true; version?: never; browse?: { directory: string; name: string } }
);
/** viewer-files-v1. Arrange the entries of a folder, on a pane that names one.
 * Paths are absolute and a name is one component. Nothing that has the name
 * already is replaced. In one line with the writes of the connection. */
export type ViewerFilesMessage = {
  type: "viewer.files";
  requestId: string;
  paneId: string;
  action:
    /** At most 1,000 entries. */
    | { move: { entries: string[]; directory: string } }
    | { rename: { path: string; name: string } }
    /** With existing a folder that is there already is fine. */
    | { createFolder: { directory: string; name: string; existing?: true } };
};
export type ViewerServerMessage =
  /** At most 1 MiB of the document as standard base64; size is the document's. */
  | { type: "viewer.chunk"; requestId: string; offset: number; size: number; version: string; data: string; eof: boolean }
  | { type: "viewer.unchanged"; requestId: string; version: string }
  /** The version that the file has after a viewer.write. */
  | { type: "viewer.written"; requestId: string; version: string }
  /** What has become of each entry of a viewer.files. A new one has no from.
   * The codes are those of viewer.failed. */
  | {
      type: "viewer.files_done";
      requestId: string;
      done: { from?: string; to: string }[];
      failed: { path: string; code: string }[];
    }
  | {
      type: "viewer.failed";
      requestId: string;
      code: "unknown_pane" | "not_found" | "not_a_file" | "too_large" | "unreadable" | "changed" | "busy" | "invalid" | "git" | "not_a_repository" | "git_timeout" | "revision" | "no_common_commit" | "exists" | "read_only" | "no_space" | "other_disk";
      error: string;
    };
// Transient, connection-bound, no generic event ID. A malformed read is
// answered `invalid` with its requestId when that is a string that fits, else "".
// Services without branch-changes-v1 fail with diff_too_large where a file of a
// comparison is too large.

// branch-changes-v1. Questions about the checkout around a directory, which
// need no pane. Two run per connection, beside its reads; `busy` beyond. The
// numbers are those that a comparison with `branch` shows, including what it
// leaves out. Of the branches, local ones by their names and others with their
// remote, at most 200 come, the most recent commit first, and of the worktrees
// as many. Names that a window could not show safely are left out.
export type CheckoutClientMessage =
  | { type: "git.summary"; requestId: string; directory: string; base?: string }
  | { type: "git.choices"; requestId: string; directory: string };
export type CheckoutServerMessage =
  | ({ type: "git.summarized"; requestId: string; files: number; added: number; removed: number;
      /** A folder cannot be read, so there can be more. */
      incomplete?: true } & CheckoutStanding)
  | { type: "git.listed"; requestId: string; branches: string[];
      /** Those of the repository apart from the one asked about. */
      worktrees: { path: string; branch?: string }[] }
  /** With a code of viewer.failed. */
  | { type: "git.failed"; requestId: string; code: string; error: string };

// The anchors and the review of a viewer pane's annotations ("viewer-reviews-v1"
// in mux.welcome; `mux-protocol`, Review Texts And Anchors). Sent over the
// connection whose screen holds the pane, beside viewer.read and sharing its
// four reads in flight; a hub relays them to a host unchanged. The server
// takes the pane's record after the connection's earlier messages, reads the
// whole document as viewer.read does, anchors every annotation in its source
// and answers to the sender only; failures are viewer.failed with the codes
// above (`unknown_pane`, `not_found`, `too_large`, `busy`, `invalid`, …).
// Ranges count UTF-8 bytes of the source text: the document's bytes as UTF-8
// with U+FFFD for invalid sequences, without a leading byte order mark, every
// CRLF and lone CR as LF. Lines are 1-based; a passage ends on the line of its
// last character. Transient, connection-bound, no generic event ID.
export type ViewerReviewClientMessage =
  | { type: "viewer.anchor"; requestId: string; paneId: string }
  | {
      type: "viewer.review";
      requestId: string;
      paneId: string;
      /** The verdict of an answer to a waiting process; none for a review handed to a terminal. */
      verdict?: "approved" | "changes_requested";
      /** The window saw the document change while the process waited. */
      changedDuringWait?: boolean;
      /**
       * At most 100: what the window found in its rendered view for
       * annotations taken from it. Used only for annotations whose target's
       * view is `rendered`; passages of annotations the pane does not hold
       * are ignored.
       */
      passages?: RenderedPassage[];
    };
export interface RenderedPassage {
  id: string;
  state: "anchored" | "changed" | "lost";
  /** 1 to 10,000,000, with anchored and changed only; startLine <= endLine. */
  startLine?: number;
  endLine?: number;
  /** Where it starts in the window's rendered text, ordering passages of one line. */
  offset?: number;
  /** A page that names no source lines (a rendered HTML page): the review names none. */
  unlined?: true;
}
export type ViewerReviewServerMessage =
  | {
      type: "viewer.anchored";
      requestId: string;
      paneId: string;
      /** The document version anchored in (viewer.read's). */
      version: string;
      /** Every annotation, in the order of the pane's list. */
      anchors: AnnotationAnchor[];
    }
  | {
      type: "viewer.reviewed";
      requestId: string;
      paneId: string;
      version: string;
      /** The review's Markdown, ending with a line break. */
      text: string;
      /** How many annotations it holds. */
      count: number;
      /** The user's entries it holds that were not handed over, as mark_sent names them. */
      entries: MarkSentOp["entries"];
    };
export interface AnnotationAnchor {
  id: string;
  state: "anchored" | "changed" | "lost" | "general";
  /** Bytes of the source text and current lines; anchored and changed only. */
  start?: number;
  end?: number;
  startLine?: number;
  endLine?: number;
}

// Answers to a wait for a review (`reviewWait` in a viewer record, see
// POST /api/viewer/review/wait): a window sends viewer.review_answer, and the
// server answers each one to its sender only with viewer.review_answered.
// The first answer that names the wait and its pane settles it (`accepted`
// true); an answer to a wait that has ended or of another pane, or one that
// breaks these rules (a request for changes without a review, a review that
// is empty or over 1 MiB, an unknown outcome, a field of the wrong type)
// settles nothing. The acknowledgement
// echoes `paneId` and `waitId` when they are strings of at most 128 bytes,
// else "". A window marks the review's entries (mark_sent) only after
// `accepted` true. Transient, connection-bound, no generic event ID.
export type ReviewClientMessage = {
  type: "viewer.review_answer";
  screenId: string;
  /** The viewer pane. */
  paneId: string;
  waitId: string;
  /** The user's verdict. */
  outcome: "approved" | "changes_requested";
  /**
   * The review, 1 byte to 1 MiB of UTF-8: optional with `approved` (the
   * pending annotations as notes), required with `changes_requested`.
   */
  review?: string;
};
export type ReviewServerMessage = {
  type: "viewer.review_answered";
  paneId: string;
  waitId: string;
  accepted: boolean;
};

// A confirmed request's editor handoff takes
// {cwd,editor,target?,wslDistro?,kind?:"file"|"folder"}; kind defaults to
// folder for old callers.

/** Public desktop document assignment, returned only after native caller and
 * readiness checks. The private shell proof/capsule is not part of this value.
 * handle/document are opaque; query parameters never construct them or select
 * a role. Requests, replies and credits belong to this document and generation.
 * Main-window host streams also carry role=remote and their fixed target.
 */
export interface NativeDocumentAssignment {
  handle: string;
  document: string;
  generation: number;
  instance: string;
  role: "main" | "remote";
  target?: string; // required for role=remote; absent for a direct main stream
}

// Native service operations. The checked method/path, role, size, deadline and
// error-style mapping lives in native-operations.json. Unknown operations/arguments
// and authority fields (URL, socket, method, headers, role, backend) are rejected.
// Argument strings are data for the named operation, never routing authority.
// Every argument but body is a string; countArguments are decimal strings of a
// non-negative integer (job.logs: tail, limit, waitMs). body has the same domain
// schema/validation as the mapped operation; on the control socket it needs a JSON
// Content-Type (application/json or application/*+json), else 415. An argument
// or body that does not decode is answered in the operation's errors style:
// plain 422 {error}, job 400 {code: "invalid_request", error}, viewer
// 400 {code: "invalid", error}. Scope "control" marks backend operations the
// owner control socket serves too.
/** Data returned by theme.get and GET /api/home/theme.
 * id identifies the actual resolved source, including a fallback source;
 * name remains an authored display name. Older replies may omit id.
 * terminal holds the colors of the terminal palette the stored settings choose
 * for this theme's variant: terminal.theme unless "default", else
 * terminal.themeDark / terminal.themeLight unless "default", else this theme's
 * own. terminalPalette is the id of the theme they come from; a chosen name the
 * server has no theme for gives this theme's own colors and id. Older replies
 * omit terminalPalette and always carry the theme's own terminal colors.
 */
export interface ResolvedNativeTheme {
  id?: string;
  name: string;
  variant: "light" | "dark";
  ui: Record<string, string>;
  terminal: Record<string, string>;
  terminalPalette?: string;
  /** Retained for theme decoders in released native clients. */
  layout: Record<string, never>;
}

/** What the user has written down for the assistant about their tools, as
 * folders with a SKILL.md below `assistant/skills` in the configuration folder.
 * Only the local service answers, and only to windows on this computer. Both
 * operations answer with all skills. A folder that is no skill is a problem.
 * `save` answers 409 when one of this name exists and `replace` is not set. */
export interface AssistantSkills {
  folder: string;
  /** Its other paths: after each link on the way there, the last without any. */
  ways?: string[];
  skills: AssistantSkill[];
  problems: { folder: string; reason: string }[];
}
export interface AssistantSkill {
  /** The name of its folder, at most 64 bytes. */
  name: string;
  /** When to use it, at most 1 KiB. */
  description: string;
  /** At most 16 KiB. */
  text: string;
}
export type AssistantSkillsUpdate =
  /** Create the folder with an example where there is none. */
  | { action: "prepare" }
  | { action: "save"; skill: AssistantSkill; replace?: boolean };

export type NativeCall =
  | { operation: "home.get"; args?: { } }
  | { operation: "home.metadata"; args?: { } }
  | { operation: "home.update"; args: { body: unknown; } }
  | { operation: "theme.get"; args?: { name?: string; } }
  | { operation: "theme.list"; args?: { } }
  | { operation: "shellProfiles.get"; args?: { } }
  | { operation: "template.extract"; args: { body: { screenId: string; name?: string; root?: string } } }
  | { operation: "template.list"; args?: { } }
  | { operation: "template.get"; args: { slug: string; } }
  | { operation: "template.save"; args: { slug: string; body: unknown; } }
  | { operation: "template.create"; args: { body: SaveTemplateByName; } }
  | { operation: "template.delete"; args: { slug: string; } }
  | { operation: "build.get"; args?: { } }
  | { operation: "command.send"; args: { body: unknown; } }
  | { operation: "mux.state"; args?: { } }
  | { operation: "mux.screens"; args?: { } }
  | { operation: "mux.screen"; args: { id: string; } }
  | { operation: "mux.op"; args: { body: unknown; } }
  | { operation: "mux.neighbor"; args?: { screen?: string; pane?: string; dir?: string; } }
  | { operation: "mux.status"; args?: { } }
  | { operation: "session.send"; args: { id: string; body: unknown; } }
  | { operation: "editor.open"; args: { body: unknown; } }
  | { operation: "file.offer"; args: { body: unknown; } }
  | { operation: "viewer.comments"; args?: { screenId?: string; paneId?: string; document?: string; all?: string; } }
  | { operation: "viewer.commentReply"; args: { body: unknown; } }
  | { operation: "viewer.reviewWait"; args: { body: unknown; } }
  | { operation: "job.list"; args?: { } }
  | { operation: "job.launch"; args: { body: unknown; } }
  | { operation: "job.inspect"; args: { id: string; } }
  | { operation: "job.logs"; args: { id: string; cursor?: string; tail?: string; limit?: string; waitMs?: string; format?: string; } }
  | { operation: "job.input"; args: { id: string; body: unknown; } }
  | { operation: "job.stop"; args: { id: string; } }
  | { operation: "job.forget"; args: { id: string; } }
  | { operation: "assistantSkills.get"; args?: { } }
  | { operation: "assistantSkills.update"; args: { body: AssistantSkillsUpdate; } }
  | { operation: "host.forget"; args: { body: unknown; } }
  | { operation: "hostPreferences.update"; args: { body: unknown; } }
  | { operation: "hostOrder.update"; args: { body: unknown; } }
  | { operation: "remoteScreens.get"; args?: { } }
  | { operation: "remoteScreens.update"; args: { body: unknown; } }
  | { operation: "remoteScreens.updateHost"; args: { body: unknown; } }
  | { operation: "forward.list"; args?: { } }
  | { operation: "forward.open"; args: { body: unknown; } }
  | { operation: "forward.stop"; args: { body: unknown; } }
  | { operation: "forwardPreferences.get"; args?: { } }
  | { operation: "forwardPreferences.save"; args: { body: unknown; } }
  | { operation: "forwardPreferences.forget"; args: { body: unknown; } }
  | { operation: "reverse.list"; args?: { } }
  | { operation: "reverse.open"; args: { body: unknown; } }
  | { operation: "reverse.stop"; args: { body: unknown; } }
  | { operation: "reversePreferences.get"; args?: { } }
  | { operation: "reversePreferences.save"; args: { body: unknown; } }
  | { operation: "reversePreferences.forget"; args: { body: unknown; } };
export type NativeOperation = NativeCall["operation"];

/** `remote-handshake --json [--ensure-daemon]`, executed only on the SSH host.
 * Binary and running service identity are independent. A host path is never a
 * local destination; the connector uses its own prepared remote executable.
 * Legacy TCP fields may be read for diagnosis but confer no native capability.
 * Exit 75 means discovery changed during the read and can be refreshed.
 */
export interface RemoteHandshakeV2 {
  handshake: 2;
  server: {
    version: string;
    protocol: number;
    path: string;
    transportVersions: number[];
  };
  daemon:
    | { running: false }
    | ({
        running: true;
        pid: number;
        version: string;
        protocol: number;
        startedAt: string;
        keepsSessions: boolean;
        started: boolean;
      } & (
        | { legacy?: false; instance: string; transportVersion: number; legacyMigration?: never }
        | { legacy: true; instance?: never; transportVersion?: never; legacyMigration?:
            | { status: "ready"; token: string; sessions: number }
            | { status: "blocked"; message: string } }
      ));
  screens: { id: string; name?: string; panes: number }[];
}

/** `remote-migrate --expected <token>` is an internal, explicitly confirmed
 * host command using the installed replacement binary and its configuration.
 * The 64-character lowercase hexadecimal token binds the observed legacy
 * daemon process generation and record; it is not a bearer credential.
 * The host revalidates identity and keepers before signaling. Exit 75 means
 * stale proof; any potentially executed migration is never replayed by the
 * client. A fresh native handshake verifies successful replacement.
 */

/** Owner Unix socket only, excluded from the native UI catalog.
 * POST /api/daemon/stop compares this immutable instance with the accepting
 * daemon before asking that daemon to shut itself down. A mismatch is 409;
 * success is {stopping: instance}. No PID signal or alternate backend fallback.
 */
export interface StopDaemonInstance { instance: string; }

/** Native transport v1 (independent of the mux version).
 * Stream carriers begin with 53 50 4c 49 54 54 59 01 (SPLITTY + 01), then
 * a Hello from the client; the server returns the same magic and Accept.
 * Every following frame is [kind:u8, payloadLength:u32be, payload]. The 16 MiB
 * ceiling includes this five-byte header; control frames are at most 4096 bytes.
 * Text/Binary/Request/Reply wrap their payload as
 * [generation:u32be, application bytes, receipt:16 random bytes]. Text and API envelopes are UTF-8 JSON. Binary is the existing
 * opaque session binary message, including NUL and non-UTF-8 terminal bytes.
 * Other kinds contain only the JSON shape below. Unknown kinds/fields fail.
 *
 * Accept completes framing, not admission. A helper can send Progress during
 * bounded backend preparation. Ready identifies a verified service; ReadyAccept
 * acknowledges that exact instance/generation before any application input.
 * Each framing/service handshake has a five-second deadline. Mux compatibility
 * is checked independently. A host purpose describes an already assigned host;
 * receiving it never grants the peer permission to select a local backend.
 *
 * Receipt credits acknowledge consumption, once, within their generation.
 * Unpredictable trailing receipts prevent guessed credits or a partial first
 * IPC chunk from releasing undelivered bytes. Charges cover reassembly, queues and in-flight data until consumption;
 * peers cannot increase limits. IPC chunks are at most 64 KiB. Application order
 * is preserved; bounded reserved control capacity carries credit/cancel/ping.
 * The first direct event remains mux.welcome. Host streams report preparation
 * steps as Progress frames before acceptance (`phase` a RemoteStep, or a
 * transport phase such as `connecting`, repeated as a pulse), then send
 * remote.ready before mux.welcome. Liveness is the carrier's: Ping every 15 s
 * while none is unanswered, the connection ends at a check that finds no
 * matching Pong for 30 s; session messages carry no heartbeat. The link
 * between the desktop app and its own service has no such deadline.
 * Golden bytes: native-transport-v1.json.
 */
export const NativeFrameKind = {
  Hello: 0, Text: 1, Binary: 2, Accept: 3, Ready: 4, Request: 5, Reply: 6,
  Cancel: 7, Ping: 8, Pong: 9, Credit: 10, Progress: 11, Closed: 12, ReadyAccept: 13,
} as const;
export interface NativeHello {
  transportVersion: 1;
}
export interface NativeLimits {
  frameBytes: number; // <= 16 MiB, includes header
  apiBytes: number; // <= 1 MiB, smaller per-operation limits still apply
  pendingRequests: number; // <= 64
  connectionBytes: number; // <= 32 MiB, process aggregate <= 128 MiB
}
export interface NativeReady {
  generation: number; // nonzero u32, replaced on backend reconnect
  instance: string; // 32 lowercase hex characters; verified against discovery
  muxProtocol: number;
  purpose: { kind: "direct" } | { kind: "host"; target: string } | { kind: "owner" };
  limits: NativeLimits;
}
export interface NativeReadyAccept { generation: number; instance: string }
// Only `desktop-backend --backend embedded --owner` admits the launcher-owned
// owner purpose. It never appears on a daemon socket, SSH bridge or renderer
// port. Its Text frames carry the commands/results below, not mux operations.
// Binary application bytes are a big-endian u32 stream id followed by 1..65536
// opaque bytes of that stream's independently negotiated native-v1 connection.
// Each id increases across the app lifetime and is never reused. At most 32
// streams, including cleanup, exist; each outgoing stream chunk waits for its
// normal unpredictable native delivery receipt. Allocated duplex/scratch
// buffers are charged as well as framed queued/in-flight bytes.
// The owner always serializes both fields. A local/direct stream uses target:null
// and update:false; a deliberate host stream carries its fixed target and
// update:false. An explicit daemon update carries update:true instead. The
// receiver also accepts omitted target/update as null/false for compatibility.
export interface NativeOwnerOpen { type: "open"; id: number; target?: string | null; update?: boolean }
export interface NativeOwnerClosed { type: "closed"; id: number; message: string; retryable: boolean }
// Closing uses NativeCancel on RESERVED CONTROL capacity, with id identifying
// the substream. Up to 32 cancellations may precede their queued Open; such an
// Open is rejected without service/SSH effects. Closing one stream never ends
// the owned service. Only closing the outer owner pipe ends local sessions/jobs.
// Owner commands are <=4096 UTF-8 bytes, including their metadata. Invalid host
// arguments reject only their Open; they never shut down other local streams.
export type NativeRequest = NativeCall & { id: number }; // increasing nonzero u32 per generation
export interface NativeReply {
  id: number;
  status: number;
  contentType: "json" | "text" | "empty";
  body: string; // serialized JSON or UTF-8 text, no arbitrary response headers
  uncertain?: boolean; // cancellation/loss does not undo an admitted mutation
}
export interface NativeCancel { generation: number; id: number }
// Reserved controls can overtake an API frame. Up to 64 future cancellations
// are remembered within their generation; they receive 499/uncertain:false and
// their later request never starts. An already admitted mutation receives
// uncertain:true; its capacity remains occupied until the task completes.
export interface NativePing { nonce: number } // Pong echoes the nonce
export interface NativeCredit { generation: number; receipt: string } // 32 lowercase hex characters
export interface NativeProgress { phase: string; message: string }
export interface NativeClosed {
  code: "incompatible" | "busy" | "timeout" | "protocol" | "backendLost" | "closed" | "internal";
  message: string; // may contain serialized remote.error for a host preparation failure
  retryable: boolean; // authoritative even when message contains remote.error.retryable
}

// GET /api/mux/status and native mux.status describe the terminal service.
export interface ServiceStatus {
  serverMode: "embedded" | "daemon";
  capabilities: string[];
  version: string;
  screens: number;
  sessions: number;
  activeScreen: string | null;
  instance: string;
  transportVersion: 1;
}

/** hub-host-decisions-v1: passive local reads and coalesced invalidation.
 * GET /api/remote/directory (native remote.directory.get, localHub only).
 * Reading never connects a host. Hidden hosts are excluded. Ordered entries
 * combine known hosts, cached screens and active/saved forward/reverse hosts.
 */
interface HubDirectory {
  version: 1;
  order: string[];
  hosts: { target: string; alias?: string; source?: "recent" | "ssh-config";
    lastConnected?: number; lastSeen?: number;
    screens: { id: string; name?: string; panes: number }[] }[];
  /** The daemon of the service's own machine, while one runs. One that this
   * version cannot use is named only while it is older than the service, and
   * then without its Screens. Only the service of a desktop asks for it. Its
   * target is reserved ("@this-computer"), is no SSH target and is reached
   * without SSH. It stands apart since older clients refuse it among `hosts`.
   * `version` is what it runs, for display. It is absent from older services
   * and for a text that is no version. */
  ownDaemon?: HubDirectory["hosts"][number] & { version?: string };
}
/** Sent only on the local service connection; no application frames are
 * injected into a host relay after remote.ready. Refresh passive reads. */
interface HubChanged { type: "hub.changed" }

/** Local main connections of a desktop app: who uses its Screens from another
 * device. After the welcome when there is something to tell, then after each
 * change. Times are UTC Unix milliseconds. A name is what the device says about
 * itself, at most 64 characters of plain text, and decides nothing. */
interface DesktopDevices {
  type: "desktop.devices";
  devices: { name: string; /** What it has attached. */ sessions: string[] }[];
  /** The one that left last after it had attached something, until a device of
   * this name is back. */
  /* `until` is in UTC Unix milliseconds. */
  left?: { name: string; until: number };
}

/** hub-auto-forward-v1 (local main connections): with remote.autoForwardPorts
 * on, the hub forwards a port that appears in a host's ports.changed after
 * the first list of a relay, as an automatic request (a paused saved rule
 * stays paused, a saved local port is kept, nothing is remembered), once for
 * all relays of the host while one runs, and once per port and process. The
 * forward shows up in GET /api/remote/forwards and is announced by
 * hub.changed; there is no message of its own. A client sends no automatic
 * POST; without the capability nothing is forwarded automatically. */
/** ssh-prompts-v1: the questions OpenSSH asks the local service's askpass
 * helper (passwords, key passphrases, host key confirmations).
 * GET /api/remote/ssh-prompts (native ssh.prompts.get, localHub only) lists
 * them; POST /api/remote/ssh-prompts (native ssh.prompts.answer, body
 * SshPromptAnswer) settles one, once. A question waits at most 110 s. */
interface SshPrompt {
  id: string; // 64 hex digits
  target: string; // the SSH target, at most 4096 bytes
  prompt: string; // OpenSSH's question, untrusted, at most 16 KiB
  confirm: boolean; // a host key to trust: answer "yes"
}
interface SshPromptAnswer {
  id: string;
  answer: string | null; // one line, at most 16 KiB; null cancels
}
interface SshPromptAnswered { accepted: boolean } // false: unknown or settled
/** Sent on local main connections whose welcome lists ssh-prompts-v1, when a
 * question appears or goes and once after the greeting while questions are
 * pending. Carries no question; read them with ssh.prompts.get. Never sent to
 * remote-window connections or into a host relay. */
interface SshPromptsChanged { type: "ssh.prompts.changed" }
/** Ordered follow-up observations; the hub owns validation and persistence.
 * Native remote-window roles and restricted sockets cannot submit this. */
interface HubCatalogObservation {
  type: "hub.catalog.observe";
  target: string;
  /** `panes` may be omitted with hub-host-state-v1, preserving the stored count when available. */
  screens: { id: string; name?: string; panes?: number }[];
}
/** hub-host-state-v1 (local main connections): the hub writes remembered
 * screens per host (PUT /api/remote/screens/host, remoteScreens.updateHost)
 * and takes observations without pane counts. */
/**
 * Ordinary terminal panes follow the owning server's
 * terminal.closeOnExit policy (always / graceful / never); managed jobs remain.
 * A screen whose last pane closes this way is removed with it, announced by a
 * mux.nudge without screenId.
 * Clients omit cwd/profile for inherited splits/tabs unless explicitly selected.
 * Replay bytes before attached are filtered at the server for terminal report
 * queries and clipboard operations. Live bytes and trailing incomplete sequences
 * retain normal behavior. Older-host client replay protection remains enabled.
 */
// Settings authority: GET /api/home/settings/metadata and native home.metadata
// return { defaults: HomeSettings, limits: Record<dottedFieldPath,
// { min?: number; max?: number; step?: number; values?: (string | number)[] }> }.
// PATCH /api/home/settings remains a partial settings request and returns the
// complete effective settings. Validation failure is HTTP 400 with
// { error: string, field: dottedFieldPath }; no change is persisted.
// A field with `values` takes only a listed value; numbers compare by value.
// appearance.titleBarStyle is "system" | "theme" (default "theme"); it selects
// title-bar colors independently of geometry and application/terminal themes.
// appearance.interfaceStyle is "system" | "theme" (default "theme").
// appearance.windowDecoration is "system" | "splitty" (default "system").
// appearance.windowButtons is "system" | "all" (default "all"); OS-owned frames
// may retain their own controls. All four fields are metadata-gated native choices.
// appearance.zoom lists the zoom levels clients step through and offer as its
// `values` (with min and max, no step); older servers publish
// { min: 0.5, max: 3, step: 0.1 } and accept any level in that range.
// terminal.fontFamily is a font family name, "" (default) for the theme's
// terminal font or the bundled one; at most 4096 bytes, no control characters.
// terminal.fontSize is whole pixels before zoom (default 14); its limits list
// the sizes 8 to 32 as `values`. The TOML keys are terminal.font_family and
// terminal.font_size. Both are metadata-gated: a server without the limit
// does not know the field, and clients do not edit it there.
export interface SettingsChangedEvent {
  type: "settings.changed"; id: string; timestamp: number; settings: unknown;
}
// `mux.pane_spawned` reports the effective shellProfileId before attach.
// shellProfileFallbackReason is "missing", "disabled" or "unavailable"
// when the requested shellProfileId could not be used.
