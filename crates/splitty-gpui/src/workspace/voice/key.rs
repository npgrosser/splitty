//! The key of the service in the settings. The pages of voice and of the
//! assistant both show this field, and both mean the same key.
use super::*;
use crate::voice::{Stored, Voice};
use gpui_kit::component::input::Input;
use splitty_voice::costs::Item;
use splitty_voice::service::{self, Key};

/// What the field says about the key at hand.
enum Checked {
    Nothing,
    Checking,
    Good,
    Bad(String),
}

pub(super) struct KeyField {
    focus: FocusHandle,
    key: Entity<InputState>,
    checked: Checked,
    _entered: Subscription,
}

impl KeyField {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let key = cx.new(|cx| InputState::new(window, cx).masked(true).placeholder("sk-…"));
        let entered = cx.subscribe_in(&key, window, |this, _, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.keep(window, cx);
            }
        });
        Self {
            focus: cx.focus_handle(),
            key,
            checked: Checked::Nothing,
            _entered: entered,
        }
    }

    pub(super) fn focus(&self, window: &mut Window, cx: &mut App) {
        self.key.update(cx, |input, cx| input.focus(window, cx));
    }

    /// The service is asked first. A key that it refuses is not kept, and one
    /// that nobody could check is.
    fn keep(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.checked, Checked::Checking) {
            return;
        }
        let Some(key) = Key::new(&self.key.read(cx).value()) else {
            self.checked = Checked::Bad("This does not look like a key.".into());
            return cx.notify();
        };
        self.checked = Checked::Checking;
        cx.notify();
        let checking = service::check(Voice::service(Item::Dictation, cx), key.clone());
        cx.spawn_in(window, async move |this, cx| {
            let result = checking.await;
            let is_refused = matches!(result, Err(service::Failure::Key));
            if !is_refused {
                Voice::keep_key(key, cx).await;
            }
            let _ = this.update_in(cx, |this, window, cx| {
                this.checked = match result {
                    Ok(()) => Checked::Good,
                    Err(failure) => Checked::Bad(failure.to_string()),
                };
                if !is_refused {
                    this.key
                        .update(cx, |input, cx| input.set_value("", window, cx));
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn remove(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            let removed = Voice::remove_key(cx).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.checked = removed.map_or_else(Checked::Bad, |()| Checked::Nothing);
                this.focus(window, cx);
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for KeyField {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let stored = Voice::stored(cx);
        let has_key = matches!(stored, Stored::Kept(_) | Stored::Unkept(_));
        // The field gives way to what is stored, and the keyboard stays here.
        if has_key && self.key.read(cx).focus_handle(cx).is_focused(window) {
            self.focus.focus(window, cx);
        }
        let is_checking = matches!(self.checked, Checked::Checking);
        let row = div().flex().items_center().gap_2().w_full();
        let row = match has_key {
            true => row
                .child(div().flex_1().text_sm().child(match &stored {
                    Stored::Unkept(_) => "The key works until Splitty quits.",
                    _ => "A key is stored.",
                }))
                .child(
                    Button::new("voice-key-remove")
                        .debug_selector(|| "voice-key-remove".into())
                        .label("Remove")
                        .small()
                        .outline()
                        .on_click(cx.listener(|this, _, window, cx| this.remove(window, cx))),
                ),
            false => row
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(Input::new(&self.key).aria_label("OpenAI API key")),
                )
                .child(
                    Button::new("voice-key-save")
                        .debug_selector(|| "voice-key-save".into())
                        .label(if is_checking { "Checking…" } else { "Save" })
                        .small()
                        .primary()
                        .disabled(is_checking)
                        .on_click(cx.listener(|this, _, window, cx| this.keep(window, cx))),
                ),
        };
        let is_bad = matches!(self.checked, Checked::Bad(_));
        let (note, color) = match (&self.checked, stored) {
            (Checked::Bad(problem), _) => (problem.clone(), cx.theme().danger),
            (_, Stored::Unkept(_)) => (
                "This system has no keyring to keep it in.".into(),
                cx.theme().warning,
            ),
            (Checked::Good, _) => ("OpenAI accepts the key.".into(), cx.theme().success),
            _ => (
                "Create one at platform.openai.com. It stays in the credential store of this \
                 computer."
                    .into(),
                cx.theme().muted_foreground,
            ),
        };
        let field = div()
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .gap_1()
            .w_full();
        field.child(row).child(
            div()
                .when(is_bad, |note| {
                    note.debug_selector(|| "voice-key-bad".into())
                })
                .text_sm()
                .text_color(color)
                .child(note),
        )
    }
}
