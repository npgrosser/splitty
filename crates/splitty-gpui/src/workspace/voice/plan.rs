//! The ChatGPT plan in the settings of the assistant: signing in and out, and
//! who pays where the user has a key as well.
use super::*;
use crate::voice::{Membership, Voice};
use gpui_kit::base::Selectable as _;
use gpui_kit::component::button::ButtonGroup;
use splitty_voice::settings::VoiceSettings;

/// Where the user sees what their plan has left, and takes the right back.
const USAGE: &str = "https://chatgpt.com/settings/usage";

enum State {
    Rests,
    /// The user is in their browser.
    Waits {
        _for_them: Task<()>,
    },
    /// They have just signed in.
    Welcomes,
    Fails(String),
}

pub(super) struct PlanField {
    state: State,
}

impl PlanField {
    pub(super) fn new() -> Self {
        Self {
            state: State::Rests,
        }
    }

    fn sign_in(&mut self, is_another: bool, cx: &mut Context<Self>) {
        let _for_them = cx.spawn(async move |this, cx| {
            let result = Voice::sign_in(is_another, cx).await;
            let _ = this.update(cx, |this, cx| {
                this.state = match result {
                    Ok(()) => State::Welcomes,
                    Err(problem) => State::Fails(problem),
                };
                cx.notify();
            });
        });
        self.state = State::Waits { _for_them };
        cx.notify();
    }

    fn sign_out(&mut self, cx: &mut Context<Self>) {
        self.state = State::Rests;
        cx.spawn(async move |this, cx| {
            let result = Voice::sign_out(cx).await;
            let _ = this.update(cx, |this, cx| {
                if let Err(problem) = result {
                    this.state = State::Fails(problem.into());
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Who pays, where there is a choice.
    fn render_choice(cx: &mut Context<Self>) -> ButtonGroup {
        let uses_plan = Voice::settings(cx).plan;
        let mut choices = ButtonGroup::new("assistant-payers").small();
        for (is_plan, id, label) in [
            (true, "assistant-pays-plan", "ChatGPT plan"),
            (false, "assistant-pays-key", "API key"),
        ] {
            choices = choices.child(
                Button::new(id)
                    .debug_selector(move || id.into())
                    .label(label)
                    .selected(uses_plan == is_plan)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let change = |settings: &mut VoiceSettings| settings.plan = is_plan;
                        if let Err(error) = Voice::change(change, cx) {
                            this.state = State::Fails(format!("This was not saved: {error}"));
                        }
                        cx.notify();
                    })),
            );
        }
        choices
    }
}

impl Render for PlanField {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (muted, danger) = (cx.theme().muted_foreground, cx.theme().danger);
        let membership = Voice::membership(cx);
        let button = |id: &'static str, label: &'static str| {
            Button::new(id)
                .debug_selector(move || id.into())
                .label(label)
                .small()
                .outline()
        };
        let row = div().flex().items_center().gap_2().w_full();
        let text = |text: String| div().flex_1().min_w_0().text_sm().child(text);
        let row = match (&self.state, &membership) {
            (State::Waits { .. }, _) => row.child(text("Go on in your browser.".into())).child(
                button("assistant-plan-cancel", "Cancel").on_click(cx.listener(
                    |this, _, _, cx| {
                        this.state = State::Rests;
                        cx.notify();
                    },
                )),
            ),
            (_, Membership::In { .. }) => row
                .child(
                    button("assistant-plan-usage", "Manage usage")
                        .on_click(|_, _, cx| cx.open_url(USAGE)),
                )
                .child(
                    button("assistant-plan-out", "Sign out")
                        .on_click(cx.listener(|this, _, _, cx| this.sign_out(cx))),
                ),
            (_, Membership::Out(Some(known))) if known.is_known() => row
                .child(
                    button("assistant-plan-in", "Continue with ChatGPT")
                        .on_click(cx.listener(|this, _, _, cx| this.sign_in(false, cx))),
                )
                .child(
                    button("assistant-plan-other", "Use another account")
                        .on_click(cx.listener(|this, _, _, cx| this.sign_in(true, cx))),
                ),
            _ => row.child(
                button("assistant-plan-in", "Continue with ChatGPT")
                    .on_click(cx.listener(|this, _, _, cx| this.sign_in(false, cx))),
            ),
        };
        let is_in = matches!(membership, Membership::In { .. });
        let is_unkept = matches!(membership, Membership::In { is_kept: false, .. });
        let uses_plan = Voice::settings(cx).plan;
        let (warning, success) = (cx.theme().warning, cx.theme().success);
        let (note, color) = match &self.state {
            State::Fails(problem) => (problem.as_str(), danger),
            _ if is_unkept => (
                "The keyring of this system does not keep it, so it lasts until Splitty quits.",
                warning,
            ),
            State::Welcomes if is_in && uses_plan => (
                "You are signed in. Your plan pays for what you ask the assistant next.",
                success,
            ),
            _ if uses_plan && !is_in => (
                "Your plan is to pay, and nobody is signed in. Until then the assistant does \
                 nothing.",
                warning,
            ),
            _ if is_in && !uses_plan => (
                "Your key pays for the assistant. Your plan can pay for its tasks, checks and \
                 searches instead.",
                muted,
            ),
            _ if is_in => (
                "It pays for tasks, checks and searches, from the usage that you share with \
                 Codex. Listening still needs the key.",
                muted,
            ),
            _ => (
                "Plus and Pro can pay for its tasks, checks and searches instead of your key, \
                 from the usage that you share with Codex. Listening still needs the key.",
                muted,
            ),
        };
        let note = note.to_owned();
        let user = match &membership {
            Membership::In { email, .. } => Some(email.clone()),
            _ => None,
        };
        // Also where what was chosen is missing.
        let has_choice = match uses_plan {
            true => Voice::key(cx).is_some(),
            false => is_in,
        };
        div()
            .debug_selector(|| "assistant-plan".into())
            .flex()
            .flex_col()
            .gap_1()
            .w_full()
            .children(user.map(|email| {
                let email = div().min_w_0().truncate().text_color(muted).child(email);
                let uses = match uses_plan {
                    true => "Using ChatGPT plan",
                    false => "Signed in with ChatGPT",
                };
                let uses = div().flex_none().child(uses);
                div().flex().gap_2().text_sm().child(uses).child(email)
            }))
            .child(row)
            .when(has_choice, |field| {
                let choice = Self::render_choice(cx);
                let label = div().text_sm().text_color(muted).child("Paid by");
                let row = div().flex().items_center().gap_2();
                field.child(row.child(label).child(choice))
            })
            .child(div().text_sm().text_color(color).child(note))
    }
}
