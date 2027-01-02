//! Terminal multiplexer: manages screens, panes, layout trees, and sessions.
//!
//! The mux follows a Redux-style architecture:
//! - **State** (`WorkspaceState`, `ScreenState`, `LayoutNode`) -- immutable data model.
//! - **Ops** (`Op`, `ScreenOp`) -- actions dispatched by the client.
//! - **Reducer** -- pure functions that produce new state + side-effect descriptors.
//! - **Effects** -- declarative descriptions of PTY operations (spawn/kill).
//! - **effect_runner** -- executes effects against the PTY backend; the only part of the mux
//!   that touches the PTY layer, so it is a public module of its own and not re-exported here.
//! - **Store** -- thread-safe wrapper: lock, reduce, store, unlock.
//! - **Grid** -- projects the layout tree into 2D rectangles for spatial navigation.
//! - **Validate** -- pre-checks operations before the reducer runs.

#![allow(clippy::collapsible_match)]

mod anchoring;
mod close_assessment;
pub mod diff;
pub mod effect_runner;
mod effects;
mod grid;
mod job_reducer;
pub mod jobs;
mod ops;
mod page;
mod reducer;
mod review;
mod state;
mod store;
mod templates;
mod validate;
pub use templates::{
    extract_template, project_template, template_directory, ApplyTemplate, TemplateProjection,
};

pub use anchoring::{anchor_annotations, viewer_source_text, Anchorer, Passage};
pub use close_assessment::{
    assess_close, CloseAssessment, CloseLoss, CloseScope, CLOSE_SCOPE_LIMIT,
};
pub use effects::Effect;
pub use grid::{find_neighbor, project_grid, PaneRect};
pub use ops::{AgentCli, AgentLaunch, Arrangement, Direction, Op, ScreenOp, ViewerPlacement};
pub use page::{page_address_is_valid, page_of_this_machine};
pub use review::{
    anchors_in_list_order, build_review, is_pending, review_safe_text, AnchorState,
    AnnotationAnchor, RenderedPassage, Review, ReviewRequest, Verdict, RENDERED_PASSAGE_LIMIT,
};
pub use state::{
    equal_sizes, replace_node, AnnotationKind, AnnotationReply, AnnotationStatus, AnnotationTarget,
    AnnotationView, Axis, FloatBounds, FloatingEntry, LayoutNode, PaneRole, PaneState, ParentInfo,
    ReplyAuthor, ReplyFrom, ReviewWait, ScreenInfo, ScreenState, SentEntry, SessionEntry,
    SessionStatus, SlotLocation, ViewerAnnotation, ViewerSource, ViewerState, WorkspaceState,
    ANNOTATION_CONTEXT_LIMIT, ANNOTATION_COUNT_LIMIT, ANNOTATION_LINE_LIMIT,
    ANNOTATION_PANE_TEXT_LIMIT, ANNOTATION_TEXT_LIMIT, MARK_SENT_LIMIT, REPLY_COUNT_LIMIT,
    REPLY_TITLE_LIMIT, SCRATCHPAD_LIMIT, VIEWER_PATH_LIMIT, VIEWER_PICTURE_LIMIT,
    VIEWER_TEXT_LIMIT, VIEWER_TITLE_LIMIT, VIEWER_WRITE_LIMIT,
};
pub use store::Store;

pub use reducer::{reduce_screen, reduce_workspace, shown_viewer};
pub use validate::{
    annotation_id_is_valid, is_invisible, is_picture, reply_id_is_valid, reply_text_is_valid,
    validate_screen_op, viewer_media_type, viewer_path_is_valid, VIEWER_MEDIA_LIMIT,
};

use thiserror::Error;

use crate::ids::*;

/// Errors from mux operations.
#[derive(Debug, Error)]
pub enum MuxError {
    #[error("invalid template: {0}")]
    InvalidTemplate(String),
    #[error("pane {0} not found")]
    PaneNotFound(PaneId),

    #[error("pane {0} not found in layout")]
    PaneNotInLayout(PaneId),

    #[error("pane {0} already exists")]
    PaneExists(PaneId),

    #[error("screen {0} not found")]
    ScreenNotFound(ScreenId),

    #[error("screen {0} is absent from the current order")]
    ScreenNotOrdered(ScreenId),

    #[error("beforeScreenId must be a string or null")]
    InvalidScreenPlacementAnchor,

    #[error("screen {0} already exists")]
    ScreenExists(ScreenId),

    #[error("the workspace already has screens")]
    WorkspaceNotEmpty,

    #[error("replacing screen {0} needs replaceConfirmed")]
    ReplaceNotConfirmed(ScreenId),

    #[error("node {0} not found")]
    NodeNotFound(NodeId),

    #[error("node {0} is not a split")]
    NotASplit(NodeId),

    #[error("floating entry {0} not found")]
    FloatingNotFound(FloatingId),

    #[error("floating bounds must be finite with positive width and height")]
    InvalidFloatBounds,

    #[error("cannot float the last pane in the grid")]
    LastPane,

    #[error("invalid sizes: expected {expected} got {got}")]
    InvalidSizesLength { expected: usize, got: usize },

    #[error("sizes must be non-negative, got {0}")]
    NegativeSize(f64),

    #[error("sizes must sum to ~1.0, got {0}")]
    SizesSumInvalid(f64),

    #[error("invalid axis")]
    InvalidAxis,

    #[error("either targetSlotId or a direction with targetSplitId is required")]
    MoveTargetRequired,

    #[error("node {0} is not a slot")]
    NotASlot(NodeId),

    #[error("move target {0} is gone once the pane is taken out")]
    MoveTargetGone(NodeId),

    #[error("pane {pane} is not in root slot {slot}")]
    PaneOutsideSlot { pane: PaneId, slot: NodeId },

    #[error("pane {0} cannot be its own insertion anchor")]
    SelfTabAnchor(PaneId),

    #[error("the arrangement misses pane {0}")]
    ArrangementMissesPane(PaneId),

    #[error("pane {0} appears more than once in the arrangement")]
    ArrangementRepeatsPane(PaneId),

    #[error("a slot of the arrangement holds no pane")]
    ArrangementEmptySlot,

    #[error("a split of the arrangement has fewer than two children")]
    ArrangementSplitTooSmall,

    #[error("active pane {0} is not in its slot")]
    ActivePaneOutsideSlot(PaneId),

    #[error("invalid direction: {0}")]
    InvalidDirection(String),

    #[error("bounds are required")]
    BoundsRequired,

    #[error("screenId is required")]
    ScreenIdRequired,

    #[error("pane {0} cannot move to the screen it is on")]
    SameScreen(PaneId),

    #[error("pane {0} belongs to a managed job and cannot move to another screen")]
    JobPaneMove(PaneId),

    #[error("tab group {0} cannot move to the screen it is on")]
    GroupSameScreen(NodeId),

    #[error("tab group {0} holds no pane")]
    EmptyTabGroup(NodeId),

    #[error("session {0} not found")]
    SessionNotFound(SessionId),

    #[error("a scratchpad holds at most {limit} bytes, got {got}")]
    ScratchpadTooLong { limit: usize, got: usize },

    #[error("the scratchpad changed: version {current}, the save was based on {expected}")]
    ScratchpadChanged { expected: u64, current: u64 },

    #[error(
        "a viewer's file path must be absolute and at most {} bytes long, and hold no leading //, backslash, . or .. segment, control character or invisible formatting character",
        state::VIEWER_PATH_LIMIT
    )]
    ViewerPathInvalid,

    #[error("invalid comparison directory, Git revision or name of a branch")]
    InvalidDiff,

    #[error("pane {0} shows no comparison")]
    NotAComparison(PaneId),

    #[error(
        "several files in one viewer are at most {} different pictures (png, jpg, jpeg, gif, webp, svg)",
        state::VIEWER_PICTURE_LIMIT
    )]
    ViewerPicturesInvalid,

    #[error(
        "a page's address must be an http or https URL of at most {} bytes with a host, without user name, spaces, backslashes, control characters and invisible formatting characters",
        state::VIEWER_PATH_LIMIT
    )]
    PageAddressInvalid,

    #[error("a viewer's text holds at most {limit} bytes, got {got}")]
    ViewerTextTooLong { limit: usize, got: usize },

    #[error(
        "a viewer's title must have 1 to {} characters and no control characters",
        state::VIEWER_TITLE_LIMIT
    )]
    ViewerTitleInvalid,

    #[error("a viewer's cwd must be an absolute path")]
    ViewerCwdNotAbsolute,

    #[error("pane {0} is not a viewer pane")]
    NotAViewerPane(PaneId),

    #[error("an annotation op carries 1 to {limit} entries, got {got}")]
    AnnotationBatchInvalid { limit: usize, got: usize },

    #[error("an annotation ID must be ann- and 16 lowercase hex characters")]
    AnnotationIdInvalid,

    #[error("annotation {0} appears more than once in the op")]
    AnnotationRepeated(String),

    #[error("annotation {id}: {reason}")]
    AnnotationInvalid { id: String, reason: &'static str },

    #[error(
        "annotation {id}: its lines must lie between 1 and {}, the first not after the last",
        state::ANNOTATION_LINE_LIMIT
    )]
    AnnotationLinesInvalid { id: String },

    #[error("annotation {id}: its {field} holds at most {limit} bytes, got {got}")]
    AnnotationFieldTooLong {
        id: String,
        field: &'static str,
        limit: usize,
        got: usize,
    },

    #[error("a viewer pane holds at most {limit} annotations, got {got}")]
    AnnotationsTooMany { limit: usize, got: usize },

    #[error("a viewer pane's annotations hold at most {limit} bytes of text, got {got}")]
    AnnotationsTooLong { limit: usize, got: usize },

    #[error("annotation {id}: {reason}")]
    AnnotationPutInvalid { id: String, reason: &'static str },

    #[error("pane {pane} holds no annotation {id}")]
    AnnotationNotFound { pane: PaneId, id: String },

    #[error("pane {pane} holds no annotation #{number}")]
    AnnotationNumberNotFound { pane: PaneId, number: u32 },

    #[error("annotation #{number} of pane {pane} has not been handed over")]
    AnnotationNotSent { pane: PaneId, number: u32 },

    #[error("a reply op carries 1 to {limit} entries, got {got}")]
    ReplyBatchInvalid { limit: usize, got: usize },

    #[error("a reply ID must be rep- and 16 lowercase hex characters")]
    ReplyIdInvalid,

    #[error("reply {0} appears more than once in the pane or the op")]
    ReplyRepeated(String),

    #[error("reply {id}: {reason}")]
    ReplyInvalid { id: String, reason: &'static str },

    #[error("reply {id}: its text holds at most {limit} bytes, got {got}")]
    ReplyTooLong {
        id: String,
        limit: usize,
        got: usize,
    },

    #[error("reply {0} is an agent's reply, which a window does not change")]
    AgentReplyPut(String),

    #[error("a thread holds at most {limit} replies, got {got}")]
    RepliesTooMany { limit: usize, got: usize },

    #[error("mark_sent carries 1 to {limit} entries, got {got}")]
    MarkSentBatchInvalid { limit: usize, got: usize },

    #[error("mark_sent takes annotation and reply IDs only")]
    MarkSentIdInvalid,

    #[error("replace applies only to a text document opened without newPaneId")]
    ViewerReplaceInvalid,

    #[error("viewer pane {0} already has a process waiting for its review")]
    ReviewWaitBusy(PaneId),

    #[error("viewer pane {0} shows another revision of its document than the one to review")]
    ReviewRevisionChanged(PaneId),

    #[error("no viewer pane holds the wait {0}")]
    ReviewWaitNotFound(String),

    #[error("{0}")]
    Internal(String),
}
