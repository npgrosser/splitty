//! The capabilities a server lists in `mux.welcome`, each defined once for
//! the server that announces it and the clients that look for it, and the
//! list itself, in the order servers send it ([`welcome`]).
//!
//! A client that does not find a capability takes the conservative path the
//! spec names for an older server.

use serde_json::Value;

pub const PORT_CATALOG: &str = "port-catalog-v1";

/// Managed jobs (`managed-jobs`); also listed by `GET /api/jobs`.
pub const MANAGED_JOBS: &str = "managed-jobs-v1";
/// Waiting for a job and naming where it was started from (`managed-jobs`);
/// listed by `GET /api/jobs` and `GET /api/mux/status`.
pub const JOB_WAIT: &str = "job-wait-v1";
/// Window layout changes reach the server (`mux-protocol`, Window Layout
/// Changes Reach the Server).
pub const LAYOUT_ARRANGE: &str = "layout-arrange-v1";
/// Selected tabs reach the server (`mux-protocol`, Selected Tabs Reach the
/// Server).
pub const TAB_SELECT: &str = "tab-select-v1";
/// Exact tab placement (`mux-protocol`, Exact Tab Placement Capability).
pub const TAB_PLACEMENT: &str = "tab-placement-v1";
/// Viewer panes (`viewer-panes`, Viewer Capability).
pub const VIEWER: &str = "viewer-v1";
/// Viewer annotations (`viewer-annotations`, Annotations Capability).
pub const VIEWER_ANNOTATIONS: &str = "viewer-annotations-v1";
/// Templates kept by the server (`templates`).
pub const SERVER_TEMPLATES: &str = "server-templates-v1";
/// The ordered workspace catalog (`mux.workspace_snapshot`).
pub const WORKSPACE_CATALOG: &str = "workspace-catalog-v1";
/// Screen placement in the catalog (`move_screen`).
pub const SCREEN_PLACEMENT: &str = "screen-placement-v1";

/// Local main connections only: the hub decides about hosts for the windows
/// (`remote-screens`).
pub const HUB_HOST_DECISIONS: &str = "hub-host-decisions-v1";
/// Local main connections only: the service's SSH questions are announced
/// with `ssh.prompts.changed` and read with `ssh.prompts.get`.
pub const SSH_PROMPTS: &str = "ssh-prompts-v1";
/// Local main connections only: the hub forwards the ports that appear on
/// hosts with `remote.autoForwardPorts` itself, so a client keeps no
/// automatic forwarding of its own.
pub const HUB_AUTO_FORWARD: &str = "hub-auto-forward-v1";
/// Local main connections only: the hub writes remembered remote Screens per
/// host (`remoteScreens.updateHost`) and takes directory observations
/// without pane counts.
pub const HUB_HOST_STATE: &str = "hub-host-state-v1";

/// Confirmed external-editor requests (`editor.request`).
pub const EDITOR_OPEN: &str = "editor-open-v1";
/// Files offered to the windows of a session (`file.offer`).
pub const FILE_OFFER: &str = "file-offer-v1";
/// The server arbitrates PTY sizes (`protocol::sizing`).
pub const PTY_SIZE: &str = "pty-size-v1";
/// Revisioned screen checkpoints and ordered size/output delivery.
pub const TERMINAL_STATE: &str = "terminal-state-v1";
/// Terminal input as bytes that need not be UTF-8 (`input_bytes`).
pub const TERMINAL_INPUT_BYTES: &str = "terminal-input-bytes-v1";
/// Upload destination selection and cancellation (`protocol::upload`).
pub const UPLOAD_CONTROL: &str = "upload-control-v1";
/// The server reads program status and sends `program_status.changed`.
pub const PROGRAM_STATUS: &str = "program-status-v1";
/// Read-only close assessment (`mux.assess_close`, `mux-protocol`, Close
/// Assessment).
pub const CLOSE_ASSESSMENT: &str = "close-assessment-v1";
/// Notification events carry a `Notice` (`protocol::notice`).
pub const NOTIFICATION_NOTICES: &str = "notification-notices-v1";
/// The server names Screens created without a name and takes `onlyIfEmpty`
/// on `create_screen` (`mux-protocol`, Server-Chosen Screen Names).
pub const SCREEN_NAMES: &str = "screen-names-v1";
/// The server derives saved templates' file names (`templates`, Saved
/// Template Names) and takes a save by name with an overwrite flag.
pub const TEMPLATE_NAMES: &str = "template-names-v1";
/// The server keeps a version per scratchpad and takes `ifVersion` on
/// `set_scratchpad` (`session-scratchpad`, Concurrent Edits).
pub const SCRATCHPAD_VERSIONS: &str = "scratchpad-versions-v1";
/// The server anchors annotations and builds reviews on request.
pub const VIEWER_REVIEWS: &str = "viewer-reviews-v1";
/// Viewer panes name web pages (`page-panes`, Page Panes).
pub const VIEWER_PAGES: &str = "viewer-pages-v1";
/// Verify a trusted HTML file version and read its bounded local resources.
pub const VIEWER_HTML_ASSETS: &str = "viewer-html-assets-v1";
/// Read each of these resources by itself (`viewer-panes`, HTML resource
/// supplement).
pub const VIEWER_HTML_FILES: &str = "viewer-html-assets-v2";
/// Repository comparisons and side-aware annotations on unified patches.
pub const VIEWER_DIFFS: &str = "viewer-diffs-v1";
/// Bounded listings and child previews on a directory's viewer connection.
pub const VIEWER_FOLDERS: &str = "viewer-folders-v1";
/// Bounded, versioned reads for playback and explicit local downloads.
pub const VIEWER_RANGES: &str = "viewer-ranges-v1";
/// What a viewer pane's file, or the files below its folder, changed since the
/// last commit.
pub const VIEWER_CHANGES: &str = "viewer-changes-v1";
/// Save the file that a viewer pane shows, or a new one in its folder.
pub const VIEWER_WRITE: &str = "viewer-write-v1";
/// Move, rename and create entries of a folder pane (`protocol::entries`).
pub const VIEWER_FILES: &str = "viewer-files-v1";
/// All that is below a folder in one answer (`protocol::tree`).
pub const VIEWER_TREES: &str = "viewer-trees-v1";
/// Uploads that keep their names, and what to do where one is taken
/// (`protocol::upload`).
pub const UPLOAD_EXACT: &str = "upload-exact-v1";
/// Comparisons from where a branch left another one, the operation that changes
/// a comparison, and questions about a checkout (`protocol::checkout`).
pub const BRANCH_CHANGES: &str = "branch-changes-v1";
/// A whole tab group moves to another Screen (`move_tab_group_to_screen`,
/// `workspace-model`, Move A Tab Group To Another Screen).
pub const TAB_GROUP_TRANSFER: &str = "tab-group-transfer-v1";

/// What every connection is told.
const EVERY_CONNECTION: [&str; 9] = [
    MANAGED_JOBS,
    LAYOUT_ARRANGE,
    TAB_SELECT,
    TAB_PLACEMENT,
    VIEWER,
    VIEWER_ANNOTATIONS,
    SERVER_TEMPLATES,
    WORKSPACE_CATALOG,
    SCREEN_PLACEMENT,
];

/// What a local main connection to a service with a hub is told besides.
const LOCAL_HUB: [&str; 4] = [
    HUB_HOST_DECISIONS,
    SSH_PROMPTS,
    HUB_AUTO_FORWARD,
    HUB_HOST_STATE,
];

/// Each of these brings an operation of its own. A service on the way to a host
/// ends the connection when it meets one that it does not know, so they hold
/// for the host only where that service offers them too.
pub const OPERATIONS: &[&str] = &[VIEWER_WRITE, VIEWER_FILES, BRANCH_CHANGES];

/// What every connection is told after the hub's capabilities.
const SESSION: [&str; 27] = [
    EDITOR_OPEN,
    FILE_OFFER,
    PTY_SIZE,
    TERMINAL_INPUT_BYTES,
    UPLOAD_CONTROL,
    PROGRAM_STATUS,
    CLOSE_ASSESSMENT,
    NOTIFICATION_NOTICES,
    SCREEN_NAMES,
    TEMPLATE_NAMES,
    SCRATCHPAD_VERSIONS,
    VIEWER_REVIEWS,
    VIEWER_PAGES,
    VIEWER_DIFFS,
    VIEWER_HTML_ASSETS,
    VIEWER_HTML_FILES,
    VIEWER_FOLDERS,
    VIEWER_RANGES,
    VIEWER_CHANGES,
    VIEWER_WRITE,
    VIEWER_FILES,
    VIEWER_TREES,
    UPLOAD_EXACT,
    BRANCH_CHANGES,
    TAB_GROUP_TRANSFER,
    PORT_CATALOG,
    TERMINAL_STATE,
];

/// The capabilities of `mux.welcome`, in the order servers send them;
/// `local_hub` for a local main connection to a service with a hub.
pub fn welcome(local_hub: bool) -> Vec<String> {
    let hub: &[&str] = if local_hub { &LOCAL_HUB } else { &[] };
    EVERY_CONNECTION
        .iter()
        .chain(hub)
        .chain(&SESSION)
        .map(|capability| (*capability).to_owned())
        .collect()
}

/// Whether `welcome` (a `mux.welcome` message) lists `capability`. A welcome
/// without a list of capabilities, as from an old server, lists none.
pub fn offered(welcome: &Value, capability: &str) -> bool {
    welcome
        .get("capabilities")
        .and_then(Value::as_array)
        .is_some_and(|all| all.iter().any(|offered| offered == capability))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn each_capability_is_listed_once() {
        let all = welcome(true);
        for (index, capability) in all.iter().enumerate() {
            assert!(!all[..index].contains(capability), "{capability}");
        }
        assert_eq!(all.len(), welcome(false).len() + LOCAL_HUB.len());
    }

    #[test]
    fn only_a_listed_capability_is_offered() {
        let welcome = json!({"type":"mux.welcome","capabilities":["x", VIEWER]});
        assert!(offered(&welcome, VIEWER));
        assert!(!offered(&welcome, VIEWER_REVIEWS));
        assert!(!offered(&json!({"type":"mux.welcome"}), VIEWER));
        assert!(!offered(&json!({"capabilities": VIEWER}), VIEWER));
        assert!(!offered(&json!({"capabilities": [1, null]}), VIEWER));
    }
}
