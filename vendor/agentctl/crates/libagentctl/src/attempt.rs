//! Read-only tracking and causal attribution for prior send attempts.
//!
//! Never submits or retries a message. Dropping a follow future stops only
//! local observation and never interrupts a running agent turn.
use crate::{AgentCtl, Error, ReadQuery, Result, TurnCompletion, state_error};
use agentctl_protocol::*;
use std::time::Duration;
use tokio::time::Instant;

const MAX_SCAN_PAGES: usize = 50;

pub(crate) async fn inspect(
    ctl: &AgentCtl,
    input: AttemptInspectInput,
) -> Result<AttemptInspectOutput> {
    input.validate()?;
    inspect_receipt(ctl, input.receipt).await
}

pub(crate) async fn follow(
    ctl: &AgentCtl,
    input: AttemptFollowInput,
) -> Result<AttemptInspectOutput> {
    input.validate()?;
    let receipt = input.receipt;
    let backend = ctl.backend(receipt.to.backend())?;
    if !backend.observes_state() {
        return Err(Error::new(
            ErrorCode::Unsupported,
            "Backend cannot observe response completion",
        )
        .detail("backend", receipt.to.backend())
        .detail("operation", "attempt/follow"));
    }

    let start = Instant::now();
    let response_timeout = Duration::from_millis(input.timeout_ms.unwrap_or(600_000));
    let delivery_timeout = Duration::from_millis(input.delivery_timeout_ms.unwrap_or(30_000));
    let fail_on_blocked = input.fail_on_blocked.unwrap_or(false);
    let mut current_receipt = receipt;
    let mut triggers = backend.watch_triggers();
    let mut seen_in_queue = false;

    loop {
        let report = inspect_receipt(ctl, current_receipt.clone()).await?;
        current_receipt = report.receipt.clone();
        seen_in_queue |= report.queue == QueueState::InQueue;

        if report.history == HistoryEvidence::CursorInvalid {
            return Ok(report);
        }
        if is_terminal(report.outcome) {
            return Ok(report);
        }
        if fail_on_blocked
            && let Some(state) = &report.session_state
            && state.status == Status::Waiting
        {
            let mut snapshot = Session::new(current_receipt.to.clone(), state.clone());
            snapshot.state = state.clone();
            return Err(state_error(ErrorCode::Blocked, &snapshot).sent_full(
                current_receipt.to.clone(),
                &current_receipt.message_id,
                current_receipt.pre_send_cursor.clone(),
                current_receipt.sent_at.clone(),
            ));
        }

        let delivered = matches!(
            report.history,
            HistoryEvidence::SeenQueued
                | HistoryEvidence::SeenDelivered
                | HistoryEvidence::SeenEmbedded
        );
        let elapsed = start.elapsed();
        let deadline = if delivered || seen_in_queue {
            response_timeout
        } else {
            delivery_timeout.min(response_timeout)
        };
        if elapsed >= deadline {
            let code = if delivered || seen_in_queue || response_timeout <= delivery_timeout {
                ErrorCode::Timeout
            } else {
                ErrorCode::DeliveryUnconfirmed
            };
            let mut error = Error::new(
                code,
                if code == ErrorCode::Timeout {
                    "Response deadline expired"
                } else {
                    "Delivery was not confirmed; the target may hold inbound messages"
                },
            );
            if let Some(state) = &report.session_state {
                error = error.detail("state", serde_json::to_value(state).unwrap_or_default());
            }
            if code == ErrorCode::DeliveryUnconfirmed {
                error = error.detail(
                    "hint",
                    "The target may hold inbound messages; inspect its inbound policy. Do not resend automatically.",
                );
            }
            return Err(error.sent_full(
                current_receipt.to.clone(),
                &current_receipt.message_id,
                current_receipt.pre_send_cursor.clone(),
                current_receipt.sent_at.clone(),
            ));
        }

        let wait = ctl.inner.interval.min(deadline - elapsed);
        if let Some(rx) = &mut triggers {
            tokio::select! {
                _ = tokio::time::sleep(wait) => {}
                msg = rx.recv() => {
                    if msg.is_none() {
                        triggers = None;
                    } else {
                        // Brief coalesce window to let file/event writes settle.
                        tokio::time::sleep(Duration::from_millis(20).min(deadline.saturating_sub(start.elapsed()))).await;
                        while rx.try_recv().is_ok() {}
                    }
                }
            }
        } else {
            tokio::time::sleep(wait).await;
        }
    }
}

pub(crate) fn is_terminal(outcome: AttemptOutcome) -> bool {
    matches!(
        outcome,
        AttemptOutcome::Completed
            | AttemptOutcome::Failed
            | AttemptOutcome::Interrupted
            | AttemptOutcome::SessionReplaced
            | AttemptOutcome::SessionGone
    )
}

pub(crate) async fn inspect_receipt(
    ctl: &AgentCtl,
    mut receipt: SendReceipt,
) -> Result<AttemptInspectOutput> {
    let backend = match ctl.backend(receipt.to.backend()) {
        Ok(b) => b,
        Err(_) => {
            let mut out = AttemptInspectOutput::new(
                receipt.clone(),
                receipt.transport,
                QueueState::NotObservable,
                prior_history(&receipt),
                Attribution::Unbound,
                AttemptOutcome::BackendUnavailable,
            );
            out.diagnosis = Some(
                "Backend is not configured or unavailable. Do not resend automatically.".into(),
            );
            return Ok(out);
        }
    };

    let session = match backend.session(receipt.to.id()).await {
        Ok(session) => {
            if session.address != receipt.to {
                return Err(Error::new(
                    ErrorCode::Incompatible,
                    "Backend returned a different session identity",
                ));
            }
            session
        }
        Err(error) if error.code() == ErrorCode::TargetNotFound => {
            let continued_in = backend.continuation(receipt.to.id()).await.ok().flatten();
            let outcome = if continued_in.is_some() {
                AttemptOutcome::SessionReplaced
            } else {
                AttemptOutcome::SessionGone
            };
            let mut out = AttemptInspectOutput::new(
                receipt.clone(),
                receipt.transport,
                QueueState::NotObservable,
                prior_history(&receipt),
                Attribution::Unbound,
                outcome,
            );
            out.continued_in = continued_in;
            out.diagnosis = Some(if out.continued_in.is_some() {
                "Target session was replaced by a native continuation. Inspect the successor address instead of resending automatically.".into()
            } else {
                "Target session is no longer discovered. Do not resend automatically.".into()
            });
            return Ok(out);
        }
        Err(error) if error.code() == ErrorCode::BackendUnavailable => {
            let mut out = AttemptInspectOutput::new(
                receipt.clone(),
                receipt.transport,
                QueueState::NotObservable,
                prior_history(&receipt),
                Attribution::Unbound,
                AttemptOutcome::BackendUnavailable,
            );
            let mut stale_state = SessionState::new(Status::Unknown);
            stale_state.stale = Some(true);
            stale_state.raw = Some(error.to_string());
            out.session_state = Some(stale_state);
            out.diagnosis = Some(
                "Backend is temporarily unavailable; status is stale. Retry read-only inspection later without resending.".into(),
            );
            return Ok(out);
        }
        Err(error) => return Err(error),
    };

    let queue = if let Some(backend_id) = &receipt.backend_message_id {
        match backend.is_queued(&session, backend_id).await {
            Ok(Some(true)) => QueueState::InQueue,
            Ok(Some(false)) => QueueState::NotInQueue,
            Ok(None) | Err(_) => QueueState::NotObservable,
        }
    } else {
        QueueState::NotObservable
    };

    let mut continued_in = session.continued_in.clone();
    if continued_in.is_none() && session.state.status == Status::Offline {
        continued_in = backend.continuation(receipt.to.id()).await.ok().flatten();
    }

    if !session.can_read {
        let outcome = if session.state.status == Status::Offline {
            if continued_in.is_some() {
                AttemptOutcome::SessionReplaced
            } else {
                AttemptOutcome::SessionGone
            }
        } else {
            AttemptOutcome::Pending
        };
        let mut out = AttemptInspectOutput::new(
            receipt.clone(),
            receipt.transport,
            queue,
            prior_history(&receipt),
            Attribution::Unbound,
            outcome,
        );
        out.session_state = Some(session.state);
        out.continued_in = continued_in;
        out.diagnosis = Some(
            "Target session conversation is currently not readable; delivery cannot be confirmed from history.".into(),
        );
        return Ok(out);
    }

    // Read all entries strictly after `pre_send_cursor` (or recent tail if no cursor was captured).
    let mut entries = Vec::new();
    let mut completions = Vec::new();
    let mut last_page_completion = None;
    let mut next_cursor = receipt.pre_send_cursor.clone();
    let mut use_tail = next_cursor.is_none();
    let mut final_cursor = receipt.resume_cursor.clone().or(next_cursor.clone());
    let mut truncated = false;

    for page_idx in 0..MAX_SCAN_PAGES {
        let query = ReadQuery {
            include_images: false,
            include_context: false,
            recent: false,
            text_tail: None,
            since: if use_tail { None } else { next_cursor.clone() },
            last: if use_tail { Some(200) } else { None },
            limit: 1000,
            authors: None,
            search: None,
            include_activity: false,
        };
        match backend.read(&session, &query).await {
            Ok(page) => {
                if !use_tail && page.has_more && next_cursor.as_ref() == Some(&page.cursor) {
                    return Ok(cursor_invalid_output(
                        receipt,
                        queue,
                        session.state,
                        continued_in,
                    ));
                }
                entries.extend(page.entries);
                completions.extend(page.completions);
                if page.completion.is_some() {
                    last_page_completion = page.completion;
                }
                final_cursor = Some(page.cursor.clone());
                if !page.has_more {
                    break;
                }
                if page_idx + 1 == MAX_SCAN_PAGES {
                    truncated = true;
                }
                next_cursor = Some(page.cursor);
                use_tail = false;
            }
            Err(error) if error.code() == ErrorCode::CursorInvalid => {
                return Ok(cursor_invalid_output(
                    receipt,
                    queue,
                    session.state,
                    continued_in,
                ));
            }
            Err(error) if error.code() == ErrorCode::BackendUnavailable => {
                let mut out = AttemptInspectOutput::new(
                    receipt.clone(),
                    receipt.transport,
                    queue,
                    prior_history(&receipt),
                    Attribution::Unbound,
                    AttemptOutcome::BackendUnavailable,
                );
                let mut stale_state = session.state;
                stale_state.stale = Some(true);
                out.session_state = Some(stale_state);
                out.continued_in = continued_in;
                out.diagnosis = Some(
                    "Lost connection while reading history. Do not resend automatically.".into(),
                );
                return Ok(out);
            }
            Err(error) => return Err(error),
        }
    }

    // Update safe resume cursor without touching immutable pre_send_cursor.
    if let Some(cursor) = final_cursor {
        receipt.resume_cursor = Some(cursor);
    }

    // Locate the sent message in scanned history.
    let match_info = find_sent_entry(&entries, &receipt);
    let Some((match_idx, history, embedded)) = match_info else {
        if truncated {
            let mut out = AttemptInspectOutput::new(
                receipt.clone(),
                receipt.transport,
                queue,
                prior_history(&receipt),
                Attribution::Unbound,
                AttemptOutcome::Unknown,
            );
            out.session_state = Some(session.state);
            out.continued_in = continued_in;
            out.diagnosis = Some(
                "History scan reached the page safety cap before reaching the end; inspect target history manually without resending.".into(),
            );
            return Ok(out);
        }
        let outcome = if session.state.status == Status::Offline {
            if continued_in.is_some() {
                AttemptOutcome::SessionReplaced
            } else {
                AttemptOutcome::SessionGone
            }
        } else {
            AttemptOutcome::Pending
        };
        let diagnosis = match (receipt.transport, queue, outcome) {
            (_, _, AttemptOutcome::SessionReplaced) => {
                "Target session went offline and recorded a native continuation before this message appeared in history."
            }
            (_, _, AttemptOutcome::SessionGone) => {
                "Target session went offline before this message appeared in history."
            }
            (TransportEvidence::Uncertain, QueueState::InQueue, _) => {
                "Transport acknowledgement was lost, but the message is confirmed in the backend queue."
            }
            (TransportEvidence::Uncertain, _, _) => {
                "Transport acknowledgement was lost and the message has not yet appeared in history. Do not resend automatically."
            }
            (_, QueueState::InQueue, _) => "Message is currently waiting in the backend queue.",
            (TransportEvidence::Accepted, _, _) => {
                "Transport accepted the message without an agent acknowledgement; the target's inbound policy may hold or refuse peer messages."
            }
            _ => "Message has not yet appeared in target conversation history.",
        };
        let mut out = AttemptInspectOutput::new(
            receipt.clone(),
            receipt.transport,
            queue,
            history_when_unseen(&receipt),
            Attribution::Unbound,
            outcome,
        );
        out.session_state = Some(session.state);
        out.continued_in = continued_in;
        out.diagnosis = Some(diagnosis.into());
        return Ok(out);
    };

    let matched = &entries[match_idx];
    receipt.observed_entry_id = Some(matched.id.clone());
    if matched.turn_id.is_some() {
        receipt.observed_turn_id = matched.turn_id.clone();
    }

    // Evaluate causal attribution, competing inputs, reply entries, and turn outcome.
    if truncated {
        let transport = receipt.transport;
        let mut out = AttemptInspectOutput::new(
            receipt,
            transport,
            queue,
            history,
            Attribution::Unbound,
            AttemptOutcome::Unknown,
        );
        out.session_state = Some(session.state);
        out.matched_entry_id = Some(matched.id.clone());
        out.matched_turn_id = matched.turn_id.clone();
        out.continued_in = continued_in;
        out.diagnosis = Some(
            "Message was observed, but history scan reached the page safety cap before reaching the end; outcome cannot be confirmed automatically.".into(),
        );
        return Ok(out);
    }

    let (attribution, competing_entry_ids, outcome, reply, diagnosis) =
        if let Some(turn_id) = matched.turn_id.as_deref() {
            evaluate_turn_bound(
                &entries,
                match_idx,
                turn_id,
                embedded,
                &completions,
                last_page_completion.as_ref(),
                &session.state,
                continued_in.as_ref(),
            )
        } else {
            evaluate_window_bound(
                &entries,
                match_idx,
                embedded,
                &completions,
                last_page_completion.as_ref(),
                receipt.pre_send_turn_id.as_deref(),
                &receipt.sent_at,
                &session.state,
                continued_in.as_ref(),
            )
        };

    let transport = receipt.transport;
    let mut out =
        AttemptInspectOutput::new(receipt, transport, queue, history, attribution, outcome);
    out.session_state = Some(session.state);
    out.matched_entry_id = Some(matched.id.clone());
    out.matched_turn_id = matched.turn_id.clone();
    out.competing_entry_ids = competing_entry_ids;
    out.continued_in = continued_in;
    out.reply = reply;
    out.diagnosis = diagnosis;
    Ok(out)
}

fn prior_history(receipt: &SendReceipt) -> HistoryEvidence {
    if receipt.observed_entry_id.is_some() {
        HistoryEvidence::SeenDelivered
    } else {
        HistoryEvidence::NotSeen
    }
}

fn history_when_unseen(receipt: &SendReceipt) -> HistoryEvidence {
    if receipt.pre_send_cursor.is_none() {
        prior_history(receipt)
    } else {
        HistoryEvidence::NotSeen
    }
}

fn cursor_invalid_output(
    receipt: SendReceipt,
    queue: QueueState,
    state: SessionState,
    continued_in: Option<Address>,
) -> AttemptInspectOutput {
    let mut out = AttemptInspectOutput::new(
        receipt.clone(),
        receipt.transport,
        queue,
        HistoryEvidence::CursorInvalid,
        Attribution::Unbound,
        AttemptOutcome::Unknown,
    );
    out.session_state = Some(state);
    out.continued_in = continued_in;
    out.diagnosis = Some(
        "Saved read cursor is no longer valid (history may have been compacted, reverted or rewritten). Cursor was not reset automatically; inspect manually before taking action.".into(),
    );
    out
}

fn find_sent_entry(
    entries: &[Entry],
    receipt: &SendReceipt,
) -> Option<(usize, HistoryEvidence, bool)> {
    // 1. Exact native message ID match (e.g., OpenCode msg_... == Entry.id)
    //    or exact parsed envelope ID match.
    for (idx, entry) in entries.iter().enumerate() {
        if receipt
            .backend_message_id
            .as_deref()
            .is_some_and(|bm| !bm.is_empty() && entry.id == bm)
        {
            return Some((idx, HistoryEvidence::SeenDelivered, false));
        }
        if receipt.envelope_used
            && entry
                .envelope
                .as_ref()
                .is_some_and(|env| env.id == receipt.message_id)
        {
            return Some((idx, HistoryEvidence::SeenDelivered, false));
        }
    }
    // 2. Fallback: previously recorded observed_entry_id if envelope was omitted.
    if let Some(obs_id) = &receipt.observed_entry_id
        && let Some((idx, _)) = entries.iter().enumerate().find(|(_, e)| &e.id == obs_id)
    {
        return Some((idx, HistoryEvidence::SeenDelivered, false));
    }
    // 3. Diagnostic embedded match ONLY for our own known UUIDv7 inside a user-role
    //    entry (detects coalesced/merged prompts without relaxing envelope trust rules).
    if receipt.envelope_used {
        let marker = format!("[agentctl/1 id={} ", receipt.message_id);
        for (idx, entry) in entries.iter().enumerate() {
            if entry.is_user_input() && entry.text.contains(&marker) {
                return Some((idx, HistoryEvidence::SeenEmbedded, true));
            }
        }
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn evaluate_turn_bound(
    entries: &[Entry],
    match_idx: usize,
    turn_id: &str,
    embedded: bool,
    completions: &[TurnCompletion],
    last_page_completion: Option<&TurnCompletion>,
    session_state: &SessionState,
    continued_in: Option<&Address>,
) -> (
    Attribution,
    Vec<String>,
    AttemptOutcome,
    Option<Reply>,
    Option<String>,
) {
    let matched_id = &entries[match_idx].id;
    let competing: Vec<String> = entries
        .iter()
        .filter(|e| {
            e.is_user_input() && e.turn_id.as_deref() == Some(turn_id) && &e.id != matched_id
        })
        .map(|e| e.id.clone())
        .collect();

    let attribution = if embedded || !competing.is_empty() {
        Attribution::SharedTurn
    } else {
        Attribution::ExclusiveTurn
    };

    let reply_entries: Vec<Entry> = entries[match_idx + 1..]
        .iter()
        .filter(|e| e.author.kind == AuthorKind::Assistant && e.turn_id.as_deref() == Some(turn_id))
        .cloned()
        .collect();

    let turn_completion = completions
        .iter()
        .rev()
        .find(|c| c.turn_id.as_deref() == Some(turn_id))
        .or_else(|| last_page_completion.filter(|c| c.turn_id.as_deref() == Some(turn_id)));

    let later_turn_started = entries[match_idx + 1..]
        .iter()
        .any(|e| e.turn_id.as_deref().is_some_and(|other| other != turn_id));

    let diagnosis_for_attr = |attr: Attribution| -> Option<String> {
        match attr {
            Attribution::SharedTurn => Some(
                "Another user or peer input shared the same native turn; the assistant reply may address combined inputs.".into(),
            ),
            _ => None,
        }
    };

    if let Some(comp) = turn_completion {
        let outcome = map_outcome(comp.outcome);
        let reply = Reply::new(
            reply_entries,
            comp.outcome,
            comp.turn_id.clone(),
            comp.completed_at.clone(),
        );
        return (
            attribution,
            competing,
            outcome,
            Some(reply),
            diagnosis_for_attr(attribution),
        );
    }

    // No explicit TurnCompletion matched yet: check whether a final-phase reply was
    // written and either the session is idle or a subsequent turn has already started.
    let has_final = reply_entries.iter().any(|e| e.phase == Some(Phase::Final));
    if (session_state.status == Status::Idle || later_turn_started) && has_final {
        let completed_at = reply_entries.last().and_then(|e| e.at.clone());
        let reply = Reply::new(
            reply_entries,
            Outcome::Completed,
            Some(turn_id.to_owned()),
            completed_at,
        );
        return (
            attribution,
            competing,
            AttemptOutcome::Completed,
            Some(reply),
            diagnosis_for_attr(attribution),
        );
    }

    if session_state.status == Status::Offline {
        let outcome = if continued_in.is_some() {
            AttemptOutcome::SessionReplaced
        } else {
            AttemptOutcome::SessionGone
        };
        return (
            attribution,
            competing,
            outcome,
            None,
            Some("Session went offline before the bound turn reported completion.".into()),
        );
    }

    let diag = if session_state.status == Status::Waiting {
        Some(format!(
            "Bound turn is waiting for {}.",
            session_state
                .waiting_for
                .map(|w| w.to_string())
                .unwrap_or_else(|| "human action".into())
        ))
    } else {
        diagnosis_for_attr(attribution)
    };
    (attribution, competing, AttemptOutcome::Pending, None, diag)
}

#[allow(clippy::too_many_arguments)]
fn evaluate_window_bound(
    entries: &[Entry],
    match_idx: usize,
    embedded: bool,
    completions: &[TurnCompletion],
    last_page_completion: Option<&TurnCompletion>,
    pre_send_turn_id: Option<&str>,
    sent_at: &str,
    session_state: &SessionState,
    continued_in: Option<&Address>,
) -> (
    Attribution,
    Vec<String>,
    AttemptOutcome,
    Option<Reply>,
    Option<String>,
) {
    let mut reply_entries = Vec::new();
    let mut competing = Vec::new();
    let mut hit_competing = false;

    // If another user input immediately preceded ours without an assistant reply
    // between them in the post-send window, both may have been processed together.
    if match_idx > 0 && entries[match_idx - 1].is_user_input() {
        competing.push(entries[match_idx - 1].id.clone());
    }

    for entry in &entries[match_idx + 1..] {
        if entry.is_user_input() {
            hit_competing = true;
            competing.push(entry.id.clone());
        } else if !hit_competing && entry.author.kind == AuthorKind::Assistant {
            reply_entries.push(entry.clone());
        }
    }

    let attribution = if !competing.is_empty() {
        Attribution::AmbiguousConcurrentInput
    } else if embedded {
        Attribution::SharedTurn
    } else {
        Attribution::WindowBounded
    };

    let fresh_completion = completions
        .iter()
        .rev()
        .find(|c| {
            is_fresh_completion(
                c,
                pre_send_turn_id,
                sent_at,
                entries[match_idx].at.as_deref(),
            )
        })
        .or_else(|| {
            last_page_completion.filter(|c| {
                is_fresh_completion(
                    c,
                    pre_send_turn_id,
                    sent_at,
                    entries[match_idx].at.as_deref(),
                )
            })
        });

    let has_final = reply_entries.iter().any(|e| e.phase == Some(Phase::Final));
    let diag = match attribution {
        Attribution::AmbiguousConcurrentInput => Some(
            "Competing user or peer input appeared in the same un-delimited response window; reply attribution is ambiguous.".into(),
        ),
        Attribution::SharedTurn => Some(
            "Message was observed embedded inside a combined user prompt; reply may cover multiple prompts.".into(),
        ),
        _ => None,
    };

    if let Some(comp) = fresh_completion {
        let anchored_after_match = comp.completed_at.is_some()
            || !reply_entries.is_empty()
            || session_state.status == Status::Idle;
        if anchored_after_match
            && (session_state.status == Status::Idle
                || hit_competing
                || (matches!(comp.outcome, Outcome::Failed | Outcome::Interrupted)
                    && (comp.completed_at.is_some() || !reply_entries.is_empty())))
        {
            let outcome = map_outcome(comp.outcome);
            let reply = Reply::new(
                reply_entries,
                comp.outcome,
                comp.turn_id.clone(),
                comp.completed_at.clone(),
            );
            return (attribution, competing, outcome, Some(reply), diag);
        }
    }

    if (session_state.status == Status::Idle || hit_competing) && has_final {
        let completed_at = reply_entries.last().and_then(|e| e.at.clone());
        let reply = Reply::new(reply_entries, Outcome::Completed, None, completed_at);
        return (
            attribution,
            competing,
            AttemptOutcome::Completed,
            Some(reply),
            diag,
        );
    }

    if session_state.status == Status::Offline {
        let outcome = if continued_in.is_some() {
            AttemptOutcome::SessionReplaced
        } else {
            AttemptOutcome::SessionGone
        };
        return (
            attribution,
            competing,
            outcome,
            None,
            Some("Session went offline before a response completion was observed.".into()),
        );
    }

    let pending_diag = if session_state.status == Status::Waiting {
        Some(format!(
            "Session is waiting for {}.",
            session_state
                .waiting_for
                .map(|w| w.to_string())
                .unwrap_or_else(|| "human action".into())
        ))
    } else {
        diag
    };
    (
        attribution,
        competing,
        AttemptOutcome::Pending,
        None,
        pending_diag,
    )
}

fn parse_rfc3339(ts: &str) -> Option<time::OffsetDateTime> {
    time::OffsetDateTime::parse(ts, &time::format_description::well_known::Rfc3339).ok()
}

fn timestamp_before(lhs: &str, rhs: &str) -> bool {
    match (parse_rfc3339(lhs), parse_rfc3339(rhs)) {
        (Some(a), Some(b)) => a < b,
        _ => lhs < rhs,
    }
}

fn is_fresh_completion(
    completion: &TurnCompletion,
    pre_send_turn_id: Option<&str>,
    sent_at: &str,
    matched_at: Option<&str>,
) -> bool {
    if let (Some(pre), Some(cur)) = (pre_send_turn_id, completion.turn_id.as_deref())
        && pre == cur
    {
        return false;
    }
    if let Some(completed_at) = completion.completed_at.as_deref() {
        if let Some(matched) = matched_at
            && timestamp_before(completed_at, matched)
        {
            return false;
        }
        if !sent_at.is_empty() && timestamp_before(completed_at, sent_at) {
            return false;
        }
    }
    true
}

fn map_outcome(outcome: Outcome) -> AttemptOutcome {
    match outcome {
        Outcome::Completed => AttemptOutcome::Completed,
        Outcome::Failed => AttemptOutcome::Failed,
        Outcome::Interrupted => AttemptOutcome::Interrupted,
        _ => AttemptOutcome::Unknown,
    }
}
