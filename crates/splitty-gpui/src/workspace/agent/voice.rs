//! What dictation needs of a chat: its composer, and a place to show how far
//! the words are.
use super::*;
use crate::workspace::voice::{level, Dictated};

impl Panel {
    /// What a dictation into this composer is doing, and which one that is.
    pub(super) fn dictated(&self, cx: &mut Context<Self>) -> Option<(u64, Dictated)> {
        let owner = self.owner.upgrade()?;
        let conversation = self.composer_for();
        owner.read(cx).dictated_into(cx.entity_id(), conversation)
    }

    /// That in the row of the composer, so that nothing lies over the text.
    pub(super) fn dictation_status(
        &self,
        (id, dictated): (u64, Dictated),
        cx: &mut Context<Self>,
    ) -> Div {
        let muted = cx.theme().muted_foreground;
        let sign = match dictated {
            Dictated::Listens(loudness) => level(loudness, cx.theme().danger).into_any_element(),
            _ => working::Turning {
                size: px(13.),
                color: muted,
            }
            .into_any_element(),
        };
        let status = match dictated {
            Dictated::Opens => "Opening the microphone…",
            Dictated::Listens(_) => "Listening…",
            Dictated::Writes => "Finishing…",
            Dictated::Sends => "Finishing, then sending…",
        };
        chat::row()
            .debug_selector(|| "agent-dictation".into())
            .min_w_0()
            .gap_2()
            .child(sign)
            .child(chat::caption(cx).min_w_0().truncate().child(status))
            .child(
                Button::new("dictation-discard")
                    .debug_selector(|| "agent-dictation-discard".into())
                    .label("Discard")
                    .tooltip("Discard (Esc)")
                    .xsmall()
                    .ghost()
                    .text_color(muted)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let owner = this.owner.clone();
                        window.defer(cx, move |window, cx| {
                            let _ = owner.update(cx, |owner, cx| {
                                owner.discard_dictation(id, window, cx);
                            });
                        });
                    })),
            )
    }

    /// The button is faster than the text, which goes once it is there.
    pub(super) fn send_dictated(&self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let owner = self.owner.clone();
        window.defer(cx, move |_, cx| {
            let _ = owner.update(cx, |owner, cx| owner.send_dictation(id, cx));
        });
    }

    /// Begins a dictation into this composer, or ends the one under way.
    pub(super) fn dictation_button(&self, cx: &mut Context<Self>) -> Button {
        let owner = self.owner.upgrade();
        let is_on = owner.is_some_and(|owner| owner.read(cx).is_dictating());
        let label = if is_on { "Stop dictation" } else { "Dictate" };
        let tip = match crate::keys::label(KeyCommand::Dictate, cx) {
            Some(key) => format!("{label} ({key})"),
            None => label.to_owned(),
        };
        let button = Button::new("dictate")
            .debug_selector(|| "agent-dictate".into())
            .xsmall()
            .icon(Icon::new(match is_on {
                true => IconName::Square,
                false => IconName::Mic,
            }))
            .tooltip(tip)
            .accessibility_label(label);
        let button = match is_on {
            true => button.danger(),
            false => button.ghost().text_color(cx.theme().muted_foreground),
        };
        button.on_click(cx.listener(|this, _, window, cx| {
            this.focus_draft(window, cx);
            let (owner, panel) = (this.owner.clone(), cx.entity());
            // The window reads this panel to find its composer.
            window.defer(cx, move |window, cx| {
                let _ = owner.update(cx, |owner, cx| {
                    owner.toggle_dictation_in(&panel, window, cx);
                });
            });
        }))
    }

    pub(in crate::workspace) fn composer(&self) -> &Entity<TextareaState> {
        &self.draft
    }

    /// The conversation that the composer belongs to.
    pub(in crate::workspace) fn composer_for(&self) -> Option<&Address> {
        self.draft_for.as_ref()
    }

    /// Send what is in the composer, now that the words are there.
    pub(in crate::workspace) fn send_words(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.requires_click() && !self.reading_instead() {
            self.send_draft(window, cx);
        }
    }

    /// Change the draft of a conversation that is not on display.
    pub(in crate::workspace) fn change_draft<T>(
        &mut self,
        conversation: &Address,
        change: impl FnOnce(&mut String) -> T,
    ) -> T {
        let draft = self.drafts.remove(conversation).unwrap_or_default();
        let mut draft = draft.to_string();
        let result = change(&mut draft);
        if !draft.is_empty() {
            self.drafts.insert(conversation.clone(), draft.into());
        }
        result
    }
}
