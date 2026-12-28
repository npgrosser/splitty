//! The app's window: the desktop app's workspace over a service inside the
//! app, which reaches hosts as the desktop's does. The workspace shows its
//! panes one at a time where the window is small. Around it lie the keys a
//! software keyboard lacks and the questions of the SSH client. A locked app
//! shows none of it.
use crate::{
    connector::AppConnector,
    device_key::{DeviceKey, KeyStore},
    forwards::{Notice, Text},
    lock::{Lock, Refusal},
    store::Store,
};
use gpui_kit::{
    component::{
        button::{Button, ButtonVariants as _},
        ActiveTheme as _, Disableable as _,
    },
    prelude::*,
    *,
};
use splitty_client_core::{embedded::RemoteOnly as Service, owned_service::LocalBackend};
use splitty_gpui::{ArmedModifiers, Embedded, RemoteOnly};
use std::sync::Arc;

/// Above every menu and dialog of the workspace.
const QUESTION_PRIORITY: usize = 1_000_000;
/// Large enough for a finger.
const TARGET: f32 = 44.;

/// What the workspace offers of this device.
fn device(key: &DeviceKey) -> RemoteOnly {
    RemoteOnly {
        device_key: key.line().map(Into::into),
    }
}

pub struct Mobile {
    workspace: Embedded,
    key: Arc<DeviceKey>,
    /// The user asked for a new key, which secure hardware takes a while for.
    renewing: bool,
    armed: ArmedModifiers,
    lock: Arc<Lock>,
    /// While the lock's page covers the workspace: what had the focus before.
    covered: Option<Option<FocusHandle>>,
    /// The focus of the lock's page.
    page: FocusHandle,
    /// The system asks for the user.
    asking: bool,
    /// The app came back locked, and asks once it takes input.
    ask: bool,
    /// Why the last question did not open the lock.
    refused: Option<String>,
    /// The system's notification of the forwards, and what it says.
    notice: Box<dyn Notice>,
    noticed: Option<Text>,
    _subscriptions: [Subscription; 4],
}

impl Mobile {
    pub fn new(
        store: Store,
        keys: Box<dyn KeyStore>,
        lock: Arc<Lock>,
        notice: Box<dyn Notice>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let store = Arc::new(store);
        let key = Arc::new(DeviceKey::open(keys, store.clone(), lock.clone()));
        let armed = ArmedModifiers::default();
        cx.set_global(armed.clone());
        let backend = LocalBackend::RemoteOnly(Service {
            config_dir: store.service(),
            connector: Box::new(AppConnector::new(key.clone(), store)),
        });
        let workspace = splitty_gpui::embed(backend, device(&key), window, cx);
        let (app, handle) = (cx.weak_entity(), window.window_handle());
        let phases = cx.on_app_lifecycle(move |phase, cx| {
            let _ = handle.update(cx, |_, window, cx| {
                app.update(cx, |app, cx| app.phase(phase, window, cx))
            });
        });
        let app = cx.weak_entity();
        // Nothing typed reaches a covered workspace or its commands.
        let keystrokes = cx.intercept_keystrokes(move |event, window, cx| {
            let _ = app.update(cx, |app, cx| {
                if app.covered.is_some() {
                    cx.stop_propagation();
                    if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                        app.unlock(window, cx);
                    }
                }
            });
        });
        let forwards = workspace.observe_forwards(cx, |app, cx| app.notice_forwards(cx));
        Self::stop_when_asked(notice.stopped(), cx);
        let mut app = Self {
            workspace,
            key,
            renewing: false,
            armed,
            lock,
            covered: None,
            page: cx.focus_handle(),
            asking: false,
            ask: false,
            refused: None,
            notice,
            noticed: None,
            _subscriptions: [
                Embedded::observe_questions(cx, |_, cx| cx.notify()),
                phases,
                keystrokes,
                forwards,
            ],
        };
        app.cover(window, cx);
        app.unlock(window, cx);
        app
    }

    /// Shows the forwards there are, which keeps the app running with them.
    fn notice_forwards(&mut self, cx: &mut Context<Self>) {
        let text = Text::of(&self.workspace.forwards(cx));
        if text != self.noticed {
            self.notice.show(text.as_ref());
            self.noticed = text;
        }
    }

    /// Ends the forwards when the user says so in the notification, also while
    /// the app is locked or away.
    fn stop_when_asked(
        stopped: std::pin::Pin<Box<dyn std::future::Future<Output = ()>>>,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            stopped.await;
            let _ = this.update(cx, |this, cx| {
                Self::stop_when_asked(this.notice.stopped(), cx);
                this.workspace.stop_forwards(cx);
            });
        })
        .detach();
    }

    /// The app leaves the screen or comes back to it.
    fn phase(&mut self, phase: AppLifecyclePhase, window: &mut Window, cx: &mut Context<Self>) {
        match phase {
            AppLifecyclePhase::Background => self.lock.left(),
            AppLifecyclePhase::Foreground => {
                let returned = self.lock.returned();
                self.cover(window, cx);
                // The system refuses to keep an app running that asks for it
                // from the background.
                self.noticed = None;
                self.notice_forwards(cx);
                self.ask = returned && self.lock.locked();
                if returned && !self.lock.locked() {
                    self.workspace.reconnect(cx);
                }
            }
            AppLifecyclePhase::Active => {
                if std::mem::take(&mut self.ask) {
                    self.unlock(window, cx);
                }
            }
            _ => {}
        }
    }

    /// Puts the lock's page in the place of the workspace, or takes it away, as
    /// the lock says.
    fn cover(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.lock.locked() {
            if self.covered.is_none() {
                self.covered = Some(window.focused(cx));
                self.workspace.cover(true, window, cx);
                window.focus(&self.page, cx);
                window.dismiss_virtual_keyboard();
            }
        } else if let Some(focused) = self.covered.take() {
            self.workspace.cover(false, window, cx);
            match focused {
                Some(focused) => window.focus(&focused, cx),
                None => window.blur(cx),
            }
        }
        cx.notify();
    }

    /// Asks for the user of the device, who opens the lock.
    fn unlock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.asking || !self.lock.locked() {
            return;
        }
        self.asking = true;
        self.refused = None;
        cx.notify();
        let lock = self.lock.clone();
        cx.spawn_in(window, async move |this, cx| {
            let answer = lock.confirm().await;
            let _ = this.update_in(cx, |this, window, cx| {
                let confirmed = answer.is_ok();
                this.asking = false;
                this.refused = match answer {
                    Err(Refusal::Failed(reason)) => Some(reason),
                    _ => None,
                };
                this.cover(window, cx);
                if confirmed {
                    this.workspace.reconnect(cx);
                }
                // The device may have had no screen lock before.
                if confirmed && this.key.never_made() && !this.renewing {
                    this.renew_key(cx);
                }
            });
        })
        .detach();
    }

    /// What a locked app shows.
    fn lock_page(&self, cx: &mut Context<Self>) -> Div {
        div()
            .flex_1()
            .min_h_0()
            .track_focus(&self.page)
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_4()
            .p_4()
            .child(div().text_lg().child("Splitty is locked"))
            .children(self.refused.clone().map(|reason| {
                div()
                    .max_w(px(420.))
                    .text_sm()
                    .text_center()
                    .text_color(cx.theme().danger)
                    .child(reason)
            }))
            .child(
                Button::new("unlock")
                    .primary()
                    .label("Unlock")
                    .h(px(TARGET))
                    .min_w(px(160.))
                    .disabled(self.asking)
                    .on_click(cx.listener(|this, _, window, cx| this.unlock(window, cx))),
            )
    }

    /// Makes a new key in place of the lost one, as the user asked.
    fn renew_key(&mut self, cx: &mut Context<Self>) {
        self.renewing = true;
        cx.notify();
        let key = self.key.clone();
        let made = cx.background_spawn(async move { key.renew() });
        cx.spawn(async move |this, cx| {
            made.await;
            let _ = this.update(cx, |this, cx| {
                this.renewing = false;
                cx.set_global(device(&this.key));
                cx.notify();
            });
        })
        .detach();
    }

    /// Why this device has no key, and the way to a new one.
    fn missing_key(&self, reason: String, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .px_4()
            .py_2()
            .text_sm()
            .child(
                div()
                    .flex_1()
                    .min_w(px(220.))
                    .text_color(cx.theme().danger)
                    .child(format!(
                        "{reason} A new key has to be added to every host again."
                    )),
            )
            .child(
                Button::new("new-device-key")
                    .primary()
                    .label("Create a New Key")
                    .h(px(TARGET))
                    .disabled(self.renewing)
                    .on_click(cx.listener(|this, _, _, cx| this.renew_key(cx))),
            )
    }

    /// The system's Back action, while the workspace has a step to go back.
    pub fn go_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.workspace.go_back(window, cx);
        cx.notify();
    }

    /// Presses a key where the keyboard's focus is.
    fn press(&mut self, key: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        let modifiers = Modifiers {
            control: self.armed.control.take(),
            alt: self.armed.alt.take(),
            ..Default::default()
        };
        let keystroke = Keystroke {
            modifiers,
            key: key.into(),
            key_char: None,
        };
        window.defer(cx, move |window, cx| {
            window.dispatch_keystroke(keystroke, cx);
        });
        cx.notify();
    }

    fn type_text(&mut self, text: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        let keystroke = Keystroke {
            modifiers: Modifiers::default(),
            key: text.into(),
            key_char: Some(text.into()),
        };
        window.defer(cx, move |window, cx| {
            window.dispatch_keystroke(keystroke, cx);
        });
        cx.notify();
    }

    /// The keys a software keyboard lacks.
    fn key_row(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let key = |id: &'static str, label: &'static str, armed: bool, cx: &App| {
            div()
                .id(id)
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .min_w(px(TARGET))
                .h(px(TARGET))
                .px_3()
                .rounded_md()
                .bg(if armed {
                    cx.theme().primary
                } else {
                    cx.theme().secondary
                })
                .child(label)
        };
        let mut row = div()
            .id("keys")
            .flex()
            .flex_none()
            .gap_1()
            .p_1()
            .w_full()
            .overflow_x_scroll()
            .border_t_1()
            .border_color(cx.theme().border);
        for (id, label) in [("escape", "Esc"), ("tab", "Tab")] {
            row = row.child(
                key(id, label, false, cx)
                    .on_click(cx.listener(move |this, _, window, cx| this.press(id, window, cx))),
            );
        }
        for (id, label, flag) in [
            ("ctrl", "Ctrl", self.armed.control.clone()),
            ("alt", "Alt", self.armed.alt.clone()),
        ] {
            row = row.child(key(id, label, flag.get(), cx).on_click(cx.listener(
                move |_, _, _, cx| {
                    flag.set(!flag.get());
                    cx.notify();
                },
            )));
        }
        for (id, label) in [("up", "↑"), ("down", "↓"), ("left", "←"), ("right", "→")] {
            row = row.child(
                key(id, label, false, cx)
                    .on_click(cx.listener(move |this, _, window, cx| this.press(id, window, cx))),
            );
        }
        for text in ["|", "/", "-", "~"] {
            row = row.child(key(text, text, false, cx).on_click(
                cx.listener(move |this, _, window, cx| this.type_text(text, window, cx)),
            ));
        }
        row.child(
            key("keyboard", "⌨", false, cx)
                .on_click(cx.listener(|_, _, window, _| window.request_virtual_keyboard())),
        )
    }

    /// A question of the SSH client, above the menu that led to it.
    fn question(&self, question: AnyView, insets: &WindowInsets, cx: &App) -> Deferred {
        let card = div()
            .w_full()
            .max_w(px(520.))
            .h(px(320.))
            .max_h_full()
            .rounded_lg()
            .overflow_hidden()
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().background.alpha(1.))
            .child(question);
        let backdrop = div()
            .absolute()
            .inset_0()
            .occlude()
            .bg(cx.theme().overlay)
            .pt(insets.safe_area.top)
            .pb(insets.safe_area.bottom.max(insets.ime.bottom))
            .flex()
            .items_center()
            .justify_center()
            .p_4()
            .child(card);
        deferred(backdrop).with_priority(QUESTION_PRIORITY)
    }
}

impl Render for Mobile {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let covered = self.covered.is_some();
        #[cfg(target_os = "android")]
        gpui_platform_android::enable_back(!covered && self.workspace.can_go_back(window, cx));
        let insets = window.insets();
        let page = div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .pt(insets.safe_area.top)
            .pl(insets.safe_area.left)
            .pr(insets.safe_area.right)
            .pb(insets.safe_area.bottom.max(insets.ime.bottom));
        if covered {
            // The system opens the keyboard again that was open when the app left.
            if insets.ime.bottom > px(0.) {
                window.dismiss_virtual_keyboard();
            }
            return page.child(self.lock_page(cx));
        }
        // The software keyboard covers the window; it does not shrink it.
        let keyboard = insets.ime.bottom > px(0.);
        let keys = keyboard && self.workspace.types_into_terminal(window, cx);
        let question = (self.workspace.question(cx))
            .map(|question| self.question(question, &insets, cx).into_any_element());
        let missing = (self.key.missing()).map(|reason| self.missing_key(reason, cx));
        page.children(missing)
            .child(div().flex_1().min_h_0().child(self.workspace.view.clone()))
            .when(keys, |view| view.child(self.key_row(cx)))
            .children(question)
    }
}
