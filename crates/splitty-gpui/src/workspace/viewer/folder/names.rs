//! The field that takes the name of a new file or folder, or another name for
//! an entry.
use super::*;
use splitty_client_core::document::entries::Action as Arrange;
use splitty_client_core::document::{ViewerWrite, WritePlace};
use splitty_client_core::native_workspace::ViewerWritten;

pub(in crate::workspace::viewer) struct Naming {
    pub(in crate::workspace::viewer) pane: PaneKey,
    directory: String,
    purpose: Purpose,
    pub(in crate::workspace::viewer) input: Entity<InputState>,
    /// The new file that was asked for, and when.
    asked: Option<(Uuid, Browse, Instant)>,
    /// The other request that was asked for.
    arranges: Option<Uuid>,
    error: Option<String>,
    _events: Subscription,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Purpose {
    File,
    Folder,
    /// Another name for the entry with this one.
    Rename(String),
}

/// Why a name was not taken.
fn refusal(code: &str) -> String {
    match code {
        "exists" => "There is something with this name already".into(),
        "read_only" => "Nothing can be changed in this folder".into(),
        "invalid" => "This name does not work here".into(),
        "not_found" => "It is no longer there".into(),
        _ => "No answer has come. Refresh the folder to see".into(),
    }
}

impl Naming {
    fn is_busy(&self) -> bool {
        self.asked.is_some() || self.arranges.is_some()
    }

    /// The entry whose row holds the field.
    fn renames(&self) -> Option<&str> {
        match &self.purpose {
            Purpose::Rename(name) => Some(name),
            _ => None,
        }
    }
}

impl Workspace {
    /// Ask for a name in the folder that `key` shows. Asked the same again, the
    /// field goes away.
    pub(super) fn name_entry(
        &mut self,
        key: &PaneKey,
        purpose: Purpose,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let before = self.explorers.naming.take();
        let is_open = before.is_some_and(|it| it.pane == *key && it.purpose == purpose);
        let directory = self.folder_path(key).map(str::to_owned);
        let Some(directory) = directory.filter(|_| !is_open) else {
            self.focus_current(window, cx);
            return cx.notify();
        };
        let (placeholder, name) = match &purpose {
            Purpose::File => ("Name of the new file", ""),
            Purpose::Folder => ("Name of the new folder", ""),
            Purpose::Rename(name) => ("New name", name.as_str()),
        };
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(placeholder)
                .default_value(name.to_owned())
        });
        let events = cx.subscribe_in(&input, window, |this, _, event, _, cx| match event {
            InputEvent::PressEnter { .. } => this.take_name(cx),
            InputEvent::Change => {
                if let Some(naming) = &mut this.explorers.naming {
                    naming.error = None;
                    cx.notify();
                }
            }
            _ => {}
        });
        // The ending mostly stays.
        let stem = name.rfind('.').filter(|at| *at > 0).unwrap_or(name.len());
        input.update(cx, |input, cx| {
            input.focus(window, cx);
            input.set_selected_range(0..stem, cx);
        });
        self.explorers.naming = Some(Naming {
            pane: key.clone(),
            directory,
            purpose,
            input,
            asked: None,
            arranges: None,
            error: None,
            _events: events,
        });
        cx.notify();
    }

    pub(in crate::workspace::viewer) fn stop_naming(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.explorers.naming = None;
        self.focus_current(window, cx);
        cx.notify();
    }

    fn take_name(&mut self, cx: &mut Context<Self>) {
        let Some(naming) = &self.explorers.naming else {
            return;
        };
        let name = naming.input.read(cx).value().trim().to_owned();
        if naming.is_busy() || name.is_empty() {
            return;
        }
        let target = Browse {
            directory: naming.directory.clone(),
            name: Some(name.clone()),
        };
        let (key, purpose) = (naming.pane.clone(), naming.purpose.clone());
        let asked = match purpose {
            _ if target.path().is_none() => Err(refusal("invalid")),
            Purpose::File => self.make_file(&key, target, cx),
            Purpose::Folder => {
                let action = Arrange::CreateFolder {
                    directory: target.directory,
                    name,
                    existing: false,
                };
                self.arrange_named(&key, action, cx)
            }
            Purpose::Rename(old) if old == name => {
                self.explorers.naming = None;
                return cx.notify();
            }
            Purpose::Rename(old) => {
                let entry = row_target(&target.directory, &old);
                match entry.and_then(|entry| entry.path()) {
                    Some(path) => self.arrange_named(&key, Arrange::Rename { path, name }, cx),
                    None => Err(refusal("not_found")),
                }
            }
        };
        if let (Err(error), Some(naming)) = (asked, &mut self.explorers.naming) {
            naming.error = Some(error);
        }
        cx.notify();
    }

    fn make_file(
        &mut self,
        key: &PaneKey,
        target: Browse,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let source = self
            .model_for_source(key.source_id())
            .map(SourceWorkspace::source_token)
            .filter(|source| self.execution_token(key.source_id()) == Some(*source));
        let source = source.ok_or("The host is not connected")?;
        let id = Uuid::new_v4();
        let write = ViewerWrite {
            id,
            pane: key.pane_id().to_owned(),
            text: "".into(),
            place: WritePlace::New(target.clone()),
        };
        let command = WorkerCommand::new(source, Command::WriteViewer(write));
        self.commands
            .try_send(command)
            .map_err(|it| it.to_string())?;
        if let Some(naming) = &mut self.explorers.naming {
            naming.asked = Some((id, target, cx.background_executor().now()));
        }
        Ok(())
    }

    /// Rename an entry or create a folder. The field may go before the answer
    /// comes; what has changed shows all the same.
    fn arrange_named(
        &mut self,
        key: &PaneKey,
        action: Arrange,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let link = self.folder_link(key, cx);
        let (at, link) = (self.arranges_at(key).zip(link)).ok_or("The host is not connected")?;
        let id = Uuid::new_v4();
        if let Some(naming) = &mut self.explorers.naming {
            naming.arranges = Some(id);
        }
        cx.spawn(async move |this, cx| {
            let result = link.arrange(action).await;
            let _ = this.update(cx, |this, cx| {
                let code = match &result {
                    Ok(outcome) => outcome.failed.first().map(|it| it.code.as_str()),
                    Err(code) => Some(code.as_str()),
                };
                let naming = this.explorers.naming.as_mut();
                let naming = naming.filter(|naming| naming.arranges == Some(id));
                match (code, naming) {
                    (Some(code), Some(naming)) => {
                        naming.arranges = None;
                        naming.error = Some(refusal(code));
                    }
                    (Some(_), None) => {}
                    (None, naming) => {
                        if naming.is_some() {
                            this.explorers.naming = None;
                        }
                        this.arranged(&at, &result.unwrap_or_default().done, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        Ok(())
    }

    /// The answer to a new file. It is edited at once.
    pub(in crate::workspace::viewer) fn new_file_made(
        &mut self,
        written: &ViewerWritten,
        cx: &mut Context<Self>,
    ) -> bool {
        let asked = |naming: &Naming| {
            let asked = naming.asked.as_ref();
            asked.is_some_and(|(id, ..)| *id == written.id)
        };
        let Some(naming) = self.explorers.naming.as_mut().filter(|it| asked(it)) else {
            return false;
        };
        let (_, target, _) = naming.asked.take().expect("just seen");
        match (&written.result, target.path()) {
            (Ok(_), Some(path)) => {
                let key = naming.pane.clone();
                self.explorers.naming = None;
                if let Some(folder) = self.viewers.get_mut(&key).and_then(|it| it.folder.as_mut()) {
                    folder.refresh();
                }
                self.edit_when_shown(&key, path, cx);
                self.sync_viewers(cx);
            }
            (Err(failed), _) => {
                naming.error = Some(match failed.code.as_str() {
                    "exists" | "read_only" | "invalid" => refusal(&failed.code),
                    _ if failed.error.is_empty() => "The file was not made".into(),
                    _ => hosts::display(&failed.error),
                });
            }
            _ => {}
        }
        cx.notify();
        true
    }

    /// The field goes with its folder, and waits only so long.
    pub(in crate::workspace::viewer) fn follow_naming(
        &mut self,
        now: Instant,
        cx: &mut Context<Self>,
    ) {
        let Some(naming) = &self.explorers.naming else {
            return;
        };
        if self.folder_path(&naming.pane) != Some(&naming.directory) {
            self.explorers.naming = None;
            return cx.notify();
        }
        let Some(naming) = &mut self.explorers.naming else {
            return;
        };
        let since = naming.asked.as_ref().map(|(.., since)| *since);
        if since.is_some_and(|since| now.saturating_duration_since(since) >= ANSWER_TIMEOUT) {
            naming.asked = None;
            naming.error = Some(refusal("timeout"));
            cx.notify();
        }
    }

    /// The field above the list. Another name is typed in the row of its entry,
    /// and only what is wrong with it is said here.
    pub(super) fn render_naming(&self, key: &PaneKey, cx: &App) -> Option<AnyElement> {
        let naming = self
            .explorers
            .naming
            .as_ref()
            .filter(|it| it.pane == *key)?;
        let field = naming.renames().is_none();
        if !field && naming.error.is_none() {
            return None;
        }
        let bar = div()
            .flex()
            .flex_none()
            .flex_col()
            .px_2()
            .py_1()
            .gap_1()
            .text_size(chrome_rems(11.))
            .when(field, |bar| {
                bar.child(
                    Input::new(&naming.input)
                        .xsmall()
                        .disabled(naming.is_busy()),
                )
            })
            .children(naming.error.clone().map(|error| {
                div()
                    .debug_selector(|| "folder-new-error".into())
                    .text_color(cx.theme().warning)
                    .child(error)
            }));
        Some(bar.into_any_element())
    }

    /// The field in the row of `name`, while that gets another name.
    pub(super) fn render_rename(&self, key: &PaneKey, name: &str) -> Option<AnyElement> {
        let naming = self
            .explorers
            .naming
            .as_ref()
            .filter(|it| it.pane == *key)?;
        (naming.renames() == Some(name)).then(|| {
            div()
                .flex_1()
                .min_w_0()
                .debug_selector(|| "folder-rename".into())
                .child(
                    Input::new(&naming.input)
                        .xsmall()
                        .disabled(naming.is_busy()),
                )
                .into_any_element()
        })
    }
}
