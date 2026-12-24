//! What is written and not sent yet: the words in the composer, and an Enter
//! that waits until the terminal can take them. Both belong to what their user
//! saw. The conversation in the terminal can change at any time, so an Enter
//! never goes on to another one.
use super::*;
use std::time::SystemTime;
use worker::{Age, Identity};

/// Nobody expects a message to go out this long after Enter.
pub(super) const LIMIT: Duration = Duration::from_secs(60);
const CHANGED: &str =
    "Not sent. The conversation in the terminal has changed. Check it and press Enter again.";
pub(super) const LATE: &str = "Not sent. The terminal was not ready within a minute.";
pub(super) const LEFT: &str = "Not sent. You went to the terminal first.";
const ANOTHER: &str =
    "The conversation in the terminal has changed. Check it before you send this.";

pub(super) struct Held {
    place: Address,
    /// A new conversation has no name to know it by, only its process.
    shown: Option<Shown>,
    process: Option<Identity>,
    /// Timers stand still while the machine sleeps.
    at: SystemTime,
    _limit: gpui::Task<()>,
}

/// The age of a conversation that shows up where this process had a new one.
/// Whatever is missing or speaks against it makes it an earlier one. None
/// while the host still reads its history.
fn age_beside(process: Option<&Identity>, next: &Frame) -> Option<Age> {
    if process.is_none() || next.process.as_ref() != process {
        return Some(Age::Earlier);
    }
    (next.history_read != Some(false)).then(|| next.age.unwrap_or(Age::Earlier))
}

impl Panel {
    /// What a frame puts on display. A CLI that starts has no conversation
    /// yet, whatever its host takes for one.
    fn place(&self, frame: &Frame) -> Option<Address> {
        match &self.starting {
            Some(starting) => Address::new(starting.cli(), NEW).ok(),
            None => place(frame),
        }
    }

    /// The composer still belongs to a new conversation, while the host reads
    /// the history of the one that has shown up.
    pub(super) fn unsettled(&self) -> bool {
        let place = self.place(&self.frame);
        place.is_some_and(|place| self.draft_for.as_ref() != Some(&place))
    }

    /// Enter counts, but the terminal cannot take the message yet.
    fn holds(&self) -> bool {
        match self.stage() {
            Stage::Starting => true,
            Stage::Chat => self.sending || self.checks() || self.unsettled(),
            _ => false,
        }
    }

    pub(super) fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The words are for what is on display now, wherever they came from.
        self.carried = None;
        if !self.holds() {
            return self.submit(window, cx);
        }
        let place = self.place(&self.frame).filter(|_| self.has_words(cx));
        self.held = place.map(|place| Held {
            place,
            shown: match self.starting {
                Some(_) => Some(Shown::New),
                None => self.frame.shown,
            },
            process: self.frame.process.clone(),
            at: SystemTime::now(),
            _limit: cx.spawn(async move |panel, cx| {
                cx.background_executor().timer(LIMIT).await;
                let _ = panel.update(cx, |panel, cx| panel.drop_held(LATE, cx));
            }),
        });
        self.problem = None;
        cx.notify();
    }

    fn has_words(&self, cx: &App) -> bool {
        !self.draft.read(cx).value().trim().is_empty() || !self.draft_images().is_empty()
    }

    /// The message stays in the composer.
    pub(super) fn drop_held(&mut self, why: &'static str, cx: &mut Context<Self>) {
        if self.held.take().is_some() {
            self.problem = Some(why.into());
            cx.notify();
        }
    }

    /// Whether the message still reaches what its user saw. None while the
    /// host has not said enough.
    fn reaches(&self, held: &Held, next: &Frame) -> Option<bool> {
        if !next.ready {
            return None;
        }
        let Some(place) = self.place(next) else {
            return Some(false);
        };
        if held.place.id() != NEW {
            return Some(place == held.place);
        }
        if next.process != held.process
            || place.backend() != held.place.backend()
            || next.shown == Some(Shown::List)
        {
            return Some(false);
        }
        if self.starting.is_some() {
            // Its conversation counts when it is up.
            return Some(true);
        }
        if place.id() != NEW {
            // Only a new conversation gets its name now.
            let new = held.shown == Some(Shown::New);
            let age = age_beside(held.process.as_ref(), next)?;
            return Some(new && age == Age::Blank);
        }
        // The title of a terminal can come a moment after its agent.
        let soon = next.shown == Some(Shown::Unclear) && !self.given_up();
        match next.shown == held.shown {
            true => Some(true),
            false => (!soon).then_some(false),
        }
    }

    /// The composer follows the conversation on display. The answer is what
    /// its user has to know about that.
    pub(super) fn settle_in(
        &mut self,
        next: &Frame,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<&'static str> {
        let reaches = self.held.as_ref().map(|held| self.reaches(held, next));
        // The host may still find another one. A start is known anyway.
        let open = !next.ready && self.starting.is_none() && self.draft_for.is_some();
        if reaches == Some(None) || open {
            return None;
        }
        let lost = reaches == Some(Some(false));
        if lost {
            self.held = None;
        }
        // Words that go along are as unsent as before.
        let unsent = lost || self.problem.as_deref() == Some(CHANGED);
        let unsent = unsent.then_some(CHANGED);
        let Some(place) = self.place(next) else {
            return unsent;
        };
        let process = self.new_in.clone();
        if place.id() == NEW {
            self.new_in.clone_from(&next.process);
        }
        if self.draft_for.as_ref() == Some(&place) {
            return unsent;
        }
        // Words that went along are back with their own first.
        if let Some(own) = self.carried.take() {
            self.carry(&own, window, cx);
        }
        let old = match self.draft_for.clone() {
            Some(old) if old != place => old,
            Some(_) => return unsent,
            None => {
                self.select_draft(&place, window, cx);
                return None;
            }
        };
        let words = self.has_words(cx);
        let under_way = self.pending.iter().any(|p| p.entry.session == old);
        let new = old.id() == NEW && place.id() != NEW && (words || under_way);
        // Without its history nobody knows whether it is the same one.
        let age = if new {
            age_beside(process.as_ref(), next)?
        } else {
            Age::Earlier
        };
        if age != Age::Earlier {
            // One that waits for its pictures is for a conversation in which
            // nobody has said anything, like one that waits for its Enter.
            self.strayed |= age != Age::Blank;
            for p in self.pending.iter_mut().filter(|p| p.entry.session == old) {
                p.entry.session = place.clone();
            }
            self.media.rename(&old, &place);
            self.carry(&place, window, cx);
            return unsent;
        }
        // The words are for another conversation than the one on display, so
        // an Enter ends here, also one from before anybody could know that.
        let lost = lost || self.held.take().is_some();
        // A subagent takes no message.
        if words && (new || lost) && !next.selected().is_some_and(worker::is_subagent) {
            self.carry(&place, window, cx);
            self.carried = Some(old);
            return unsent.or(Some(if lost { CHANGED } else { ANOTHER }));
        }
        self.select_draft(&place, window, cx);
        lost.then_some(CHANGED)
    }

    /// What the composer holds goes along to this conversation, behind what
    /// was written there before.
    fn carry(&mut self, place: &Address, window: &mut Window, cx: &mut Context<Self>) {
        let Some(old) = self.draft_for.replace(place.clone()) else {
            return;
        };
        let (own, before) = (self.media.count(&old), self.media.count(place));
        self.media.carry(&old, place);
        if own > 0 && before > 0 {
            let text = self.draft.read(cx).value();
            let text = media::renumber(&text, own, |n| Some(n + before));
            self.set_draft(text.into(), window, cx);
        }
        if self.doubtful.remove(&old) {
            self.doubtful.insert(place.clone());
        }
        if let Some(older) = self.drafts.remove(place) {
            let draft = self.join(&older, &self.draft.read(cx).value());
            self.set_draft(draft, window, cx);
        }
    }

    /// The terminal and the host decide when a message goes out, in sight or
    /// not. The workspace asks whenever something may have changed.
    pub(super) fn release_held(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.held.is_some() || self.unsettled() {
            cx.defer_in(window, Self::go_on);
        }
    }

    fn go_on(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let frame = self.frame.clone();
        let notice = self.settle_in(&frame, window, cx);
        if notice.is_some() && notice != self.problem.as_deref() {
            self.problem = notice.map(Into::into);
            cx.notify();
        }
        let Some(held) = &self.held else {
            return;
        };
        if !held.at.elapsed().is_ok_and(|waited| waited < LIMIT) {
            return self.drop_held(LATE, cx);
        }
        if self.holds() || self.busy() || self.reaches(held, &frame).is_none() {
            return;
        }
        match self.stage() {
            Stage::Looking => {}
            Stage::Chat => {
                self.held = None;
                self.submit(window, cx)
            }
            // After a question or a list of sessions it is up to the user.
            _ => self.drop_held(typing::Refusal::NotReady.message(), cx),
        }
    }

    /// The machine slept for this long.
    #[cfg(all(test, feature = "ui-test-support"))]
    pub(in crate::workspace) fn fixture_slept(&mut self, long: Duration) {
        if let Some(held) = &mut self.held {
            held.at -= long;
        }
    }
}
