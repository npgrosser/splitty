//! Unit tests of the command gate: a command whose capability the server did
//! not announce yields the window's message instead, for the local service
//! and for a host's daemon alike.
use super::*;
use crate::workspace::{MovePlacement, WindowWorkspace};
use uuid::Uuid;

/// A group move on a local Screen with two groups.
fn group_move() -> Command {
    let owner = Uuid::new_v4();
    let mut window = WindowWorkspace::new(owner);
    window
        .ui_test_screen_order_fixture(&[("work", "Work")], None)
        .unwrap();
    let token = window.lifecycle_token();
    let pane = |id: &str| serde_json::json!({"id": id, "sessionId": format!("s-{id}")});
    let session = |id: &str| serde_json::json!({"id": format!("s-{id}"), "status": "running"});
    let mut source = window.source_mut(token.source_id()).unwrap();
    source
        .apply_snapshot(
            owner,
            &serde_json::json!({"type":"mux.screen_snapshot","screen":{
                "id":"work","revision":2,
                "root":{"type":"split","id":"root","axis":"horizontal","sizes":[0.5,0.5],"children":[
                    {"type":"slot","id":"left","paneIds":["p0"]},
                    {"type":"slot","id":"right","paneIds":["p1"]}]},
                "panes":{"p0":pane("p0"),"p1":pane("p1")},
                "sessions":{"s-p0":session("p0"),"s-p1":session("p1")}
            }}),
        )
        .unwrap();
    let drag = source.capture_group_drag("left").unwrap();
    Command::new(
        token,
        CommandKind::MoveGroup {
            drag,
            target: "right".into(),
            placement: MovePlacement::Tab,
            before: None,
        },
    )
}

#[test]
fn a_command_without_its_capability_is_refused_with_one_message() {
    let command = group_move();
    let older = vec![capability::TAB_PLACEMENT.to_owned()];
    for (remote, says) in [
        (false, "local Splitty service"),
        (true, "host's Splitty daemon"),
    ] {
        let updates = refusal(&command, &older, remote).expect("refused");
        assert!(
            matches!(updates.as_slice(), [Update::ServerOutdated(message)]
                if message.contains(says) && message.contains("update")),
            "one message for {says}"
        );
    }
    // Before any welcome nothing is known to be announced either.
    assert!(refusal(&command, &[], false).is_some());
}

/// A whole group sent to a new Screen: refused without
/// `tab-group-transfer-v1`, its pending transfer settles as rejected first.
#[test]
fn a_group_transfer_without_its_capability_settles_and_says_why() {
    let owner = Uuid::new_v4();
    let mut window = WindowWorkspace::new(owner);
    window
        .ui_test_screen_order_fixture(&[("work", "Work")], None)
        .unwrap();
    let token = window.lifecycle_token();
    let pane = |id: &str| serde_json::json!({"id": id, "sessionId": format!("s-{id}")});
    let session = |id: &str| serde_json::json!({"id": format!("s-{id}"), "status": "running"});
    let mut source = window.source_mut(token.source_id()).unwrap();
    source
        .apply_snapshot(
            owner,
            &serde_json::json!({"type":"mux.screen_snapshot","screen":{
                "id":"work","revision":2,
                "root":{"type":"slot","id":"group","paneIds":["p0","p1"],"activePaneId":"p1"},
                "panes":{"p0":pane("p0"),"p1":pane("p1")},
                "sessions":{"s-p0":session("p0"),"s-p1":session("p1")}
            }}),
        )
        .unwrap();
    let group = source.capture_group_action("p0").unwrap();
    assert_eq!(group.tab_count(), 2);
    let request = Uuid::new_v4();
    let command = Command::new(
        token,
        CommandKind::TransferGroup {
            request_id: request,
            source: group,
            target: crate::workspace::ScreenTransferTarget::New {
                screen_id: "next".into(),
            },
        },
    );
    let older = vec![capability::LAYOUT_ARRANGE.to_owned()];
    for (remote, says) in [
        (false, "local Splitty service"),
        (true, "host's Splitty daemon"),
    ] {
        let updates = refusal(&command, &older, remote).expect("refused");
        assert!(
            matches!(updates.as_slice(), [
                Update::ScreenTransfer(result),
                Update::ServerOutdated(message),
            ] if result.request_id == request
                && matches!(result.outcome, crate::workspace::ScreenTransferOutcome::Rejected(_))
                && message.contains(says)),
            "settled and told for {says}"
        );
    }
    let current = vec![capability::TAB_GROUP_TRANSFER.to_owned()];
    assert!(refusal(&command, &current, true).is_none());
}

#[test]
fn a_command_with_its_capability_or_without_a_need_passes() {
    let command = group_move();
    let current = vec![capability::LAYOUT_ARRANGE.to_owned()];
    assert!(refusal(&command, &current, true).is_none());
    let plain = Command::new(command.source.unwrap(), CommandKind::RefreshBackendVersion);
    assert!(required_capability(&plain.kind).is_none());
    assert!(refusal(&plain, &[], false).is_none());
}

use crate::document::{html_assets, Browse, FolderRead};

#[test]
fn a_single_resource_needs_a_capability_of_its_own() {
    let read = |file| CommandKind::ReadViewer {
        pane: "p".into(),
        picture: 0,
        media: None,
        if_version: None,
        browse: None,
        html_assets: Some(Box::new(html_assets::Request {
            document: "/dir/a.html".into(),
            document_version: "1".into(),
            root: "/dir".into(),
            sources: Vec::new(),
            file,
            ticket: Default::default(),
        })),
    };
    let single = html_assets::Single {
        source: "a.png".into(),
        max_bytes: 1,
    };
    let (several, one) = (read(None), read(Some(single)));
    let old = [capability::VIEWER_HTML_ASSETS.to_owned()];
    assert!(admits(&several, &old) && !admits(&one, &old));
    assert!(admits(&one, &[capability::VIEWER_HTML_FILES.into()]));
}

#[test]
fn only_the_negotiated_folder_read_can_carry_a_directory() {
    let read = CommandKind::ReadViewer {
        pane: "p".into(),
        picture: 0,
        media: None,
        if_version: None,
        html_assets: None,
        browse: Some(FolderRead::new(Browse {
            directory: "/dir".into(),
            name: None,
        })),
    };
    assert!(!admits(&read, &[]));
    assert!(!admits(&read, &[capability::VIEWER_HTML_ASSETS.into()]));
    assert!(admits(&read, &[capability::VIEWER_FOLDERS.into()]));
    let read = CommandKind::ReadViewer {
        pane: "p".into(),
        picture: 0,
        if_version: None,
        html_assets: None,
        media: Some(Box::new(crate::document::MediaPosition::inspect(true))),
        browse: Some(FolderRead::new(Browse {
            directory: "/dir".into(),
            name: Some("clip.wav".into()),
        })),
    };
    assert!(!admits(&read, &[capability::VIEWER_FOLDERS.into()]));
    assert!(!admits(&read, &[capability::VIEWER_RANGES.into()]));
    assert!(admits(
        &read,
        &[
            capability::VIEWER_RANGES.into(),
            capability::VIEWER_FOLDERS.into()
        ]
    ));
}

#[test]
fn a_comparison_with_the_last_commit_is_only_asked_of_a_service_that_offers_it() {
    let read = CommandKind::ReadChanges {
        pane: "p".into(),
        read: crate::document::ChangesRead::new(None, None),
        if_version: None,
    };
    assert!(!admits(&read, &[capability::VIEWER_FOLDERS.into()]));
    assert!(admits(&read, &[capability::VIEWER_CHANGES.into()]));
}

#[test]
fn what_is_about_a_branch_needs_a_service_that_compares_branches() {
    let mut read = crate::document::ChangesRead::new(None, None);
    read.since = Some(Default::default());
    let (reply, _) = tokio::sync::mpsc::channel(1);
    let pane = || "p".to_owned();
    for kind in [
        CommandKind::ReadChanges {
            pane: pane(),
            read,
            if_version: None,
        },
        CommandKind::SetComparison {
            screen: "s".into(),
            pane: pane(),
            base: None,
        },
        CommandKind::AskCheckout(crate::native_workspace::CheckoutQuestion::Choices {
            directory: "/w".into(),
            reply,
        }),
    ] {
        let others = [capability::VIEWER_CHANGES, capability::VIEWER_DIFFS];
        assert!(!admits(&kind, &others.map(Into::into)));
        assert!(admits(&kind, &[capability::BRANCH_CHANGES.into()]));
    }
}
