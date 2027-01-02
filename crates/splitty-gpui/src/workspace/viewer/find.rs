//! Local fields for the active viewer. A location always belongs to the file
//! and connection that supplied it, even if a different tab is selected.
use super::*;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use std::ops::Range;

pub(in crate::workspace) struct Bar {
    pub(super) key: PaneKey,
    input: Entity<InputState>,
    web: Option<WeakEntity<crate::web_view::WebView>>,
    location: Option<(SourceToken, String)>,
    hits: Vec<(usize, Range<usize>)>,
    current: usize,
    error: Option<&'static str>,
    _subscriptions: [Subscription; 2],
}

fn resolve(base: &str, value: &str) -> Option<String> {
    if value.is_empty()
        || value.chars().any(char::is_control)
        || value.ends_with('/')
        || value.contains("://")
    {
        return None;
    }
    let path = if value.starts_with('/') {
        value.to_owned()
    } else {
        format!("{}/{}", base.rsplit_once('/')?.0, value)
    };
    if path.starts_with("//") {
        return None;
    }
    let mut parts = Vec::new();
    for piece in path.split('/') {
        match piece {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            _ => parts.push(piece),
        }
    }
    let path = format!("/{}", parts.join("/"));
    splitty_client_core::workspace::viewer_path_is_valid(&path).then_some(path)
}

pub(in crate::workspace) fn literal(query: &str) -> Option<regex::Regex> {
    if query.is_empty() || query.len() > 4096 {
        return None;
    }
    regex::RegexBuilder::new(&regex::escape(query))
        .case_insensitive(true)
        .build()
        .ok()
}

fn matches(
    lines: &[SharedString],
    query: &str,
) -> Result<Vec<(usize, Range<usize>)>, &'static str> {
    if query.is_empty() {
        return Ok(vec![]);
    }
    let re = literal(query).ok_or("Query too long")?;
    let mut hits = Vec::new();
    for (row, line) in lines.iter().enumerate() {
        for found in re.find_iter(line) {
            if hits.len() == 50000 {
                return Err("Too many matches");
            }
            hits.push((row, found.range()));
        }
    }
    Ok(hits)
}

impl Bar {
    fn web_find(&mut self, step: Option<bool>, cx: &App) -> bool {
        let Some(web) = &self.web else { return false };
        let query = self.input.read(cx).value();
        let ok = web
            .upgrade()
            .is_some_and(|view| view.read(cx).find(&query, step));
        self.error = (!ok).then_some("Find unavailable");
        true
    }

    fn reveal(&self, entry: &ViewerPane) {
        if let Some((line, _)) = self.hits.get(self.current) {
            entry.scroll.scroll_to_item(*line, ScrollStrategy::Center);
        }
    }

    fn update(&mut self, entry: &ViewerPane, cx: &App) {
        if self.location.is_some() || self.web.is_some() {
            return;
        }
        let Some(Shown::Markdown { lines, .. } | Shown::Text(lines)) = &entry.shown else {
            return;
        };
        self.current = 0;
        let result = matches(lines, &self.input.read(cx).value());
        self.error = result.as_ref().err().copied();
        self.hits = result.unwrap_or_default();
        self.reveal(entry);
    }

    pub(super) fn refresh(&mut self, key: &PaneKey, entry: &ViewerPane, cx: &App) {
        if self.key == *key {
            let previous = self.hits.get(self.current).cloned();
            self.update(entry, cx);
            if let Some(hit) = previous {
                self.current = self
                    .hits
                    .partition_point(|(row, range)| (*row, range.start) < (hit.0, hit.1.start))
                    .min(self.hits.len().saturating_sub(1));
                self.reveal(entry);
            }
        }
    }
    pub(super) fn mark_for(
        &self,
        key: &PaneKey,
        row: usize,
        cx: &App,
    ) -> Option<Vec<(Range<usize>, HighlightStyle)>> {
        if self.key != *key {
            return None;
        }
        let start = self.hits.partition_point(|(n, _)| *n < row);
        if self.hits.get(start)?.0 != row {
            return None;
        }
        let hits = self.hits[start..]
            .iter()
            .take_while(|(n, _)| *n == row)
            .enumerate();
        Some(
            hits.map(|(i, (_, range))| {
                let active = start + i == self.current;
                (
                    range.clone(),
                    HighlightStyle {
                        background_color: Some(cx.theme().primary.opacity(if active {
                            1.
                        } else {
                            0.25
                        })),
                        color: active.then_some(cx.theme().primary_foreground),
                        ..Default::default()
                    },
                )
            })
            .collect(),
        )
    }
}

impl Workspace {
    pub(in crate::workspace) fn field_focused(&self, window: &Window, cx: &App) -> bool {
        self.viewer_bar.as_ref().is_some_and(|bar| {
            self.selected_model().is_some_and(|model| {
                model
                    .focused_pane()
                    .is_some_and(|pane| model.pane_key(pane) == bar.key)
            }) && bar.input.read(cx).focus_handle(cx).is_focused(window)
        })
    }

    pub(super) fn clear_field(&mut self, cx: &App) {
        if let Some(view) = self
            .viewer_bar
            .take()
            .and_then(|b| b.web)
            .and_then(|w| w.upgrade())
        {
            view.read(cx).find("", None);
        }
    }

    fn end_field(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_field(cx);
        self.focus_current(window, cx);
        cx.notify();
    }

    fn commit_path(&mut self, complete: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(bar) = &self.viewer_bar else { return };
        let Some((source, base)) = &bar.location else {
            return;
        };
        let Some((screen, owner, record)) = self.viewer_record(&bar.key) else {
            return;
        };
        let Some(entry) = self.viewers.get(&bar.key) else {
            return;
        };
        let actual = self
            .folder_path(&bar.key)
            .map(str::to_owned)
            .unwrap_or_else(|| describe(&record.source, entry.pictures.at).name);
        if *source != owner || actual != *base {
            return self.end_field(window, cx);
        }
        let value = bar.input.read(cx).value().to_string();
        let anchor = self
            .folder_path(&bar.key)
            .map(|path| format!("{}/", path.trim_end_matches('/')));
        let directory = anchor.is_some() && value.ends_with('/');
        let value = if directory {
            format!("{value}.")
        } else {
            value
        };
        let Some(path) = resolve(anchor.as_deref().unwrap_or(base), &value) else {
            self.viewer_bar.as_mut().expect("active").error = Some("Enter a file path");
            cx.notify();
            return;
        };
        if complete {
            let next = self
                .viewers
                .iter()
                .filter(|(k, _)| k.source_id() == bar.key.source_id())
                .filter_map(|(k, _)| self.viewer_record(k))
                .flat_map(|(_, _, record)| {
                    record.source.files().map(str::to_owned).collect::<Vec<_>>()
                })
                .filter(|file| file.starts_with(&path))
                .min();
            if let Some(next) = next {
                bar.input
                    .update(cx, |field, cx| field.set_value(next, window, cx));
            } else {
                self.viewer_bar.as_mut().expect("active").error = Some("No known file");
                cx.notify()
            }
            return;
        }
        if anchor.is_some() {
            let key = bar.key.clone();
            self.folder_location(&key, path, directory, cx);
        } else if *base != path {
            let cmd = Command::OpenFile {
                tab: FileTab::Shown,
                screen,
                pane: bar.key.pane_id().to_owned(),
                path,
            };
            self.presence.wrote();
            self.send_captured(owner, cmd, cx);
        }
        self.end_field(window, cx);
    }

    fn step_find(&mut self, back: bool, cx: &mut Context<Self>) {
        let Some(bar) = self.viewer_bar.as_mut() else {
            return;
        };
        if bar.web_find(Some(back), cx) {
            cx.notify();
            return;
        }
        let n = bar.hits.len();
        if n > 0 {
            bar.current = if back {
                (bar.current + n - 1) % n
            } else {
                (bar.current + 1) % n
            };
            if let Some(entry) = self.viewers.get(&bar.key) {
                bar.reveal(entry)
            }
            cx.notify();
        }
    }

    fn start_field(
        &mut self,
        key: &PaneKey,
        location: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let web = if !location {
            self.focused_web_view(cx)
        } else {
            None
        };
        let location = if web.is_some() {
            None
        } else {
            let Some((_, source, record)) = self.viewer_record(key) else {
                return false;
            };
            let Some(entry) = self.viewers.get(key) else {
                return false;
            };
            let file = describe(&record.source, entry.pictures.at);
            if location && !file.file || !location && entry.text.is_none() || self.is_edited(key) {
                return false;
            }
            let name = self
                .folder_path(key)
                .map(str::to_owned)
                .unwrap_or(file.name);
            location.then_some((source, name))
        };
        let web = web.map(|v| v.downgrade());
        if let Some(bar) = self
            .viewer_bar
            .as_ref()
            .filter(|b| b.key == *key && b.location == location && b.web == web)
        {
            bar.input.update(cx, |field, cx| {
                field.focus(window, cx);
                field.select_all(window, cx)
            });
            return true;
        }
        self.clear_field(cx);
        self.use_pane(key, window, cx);
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Find in document"));
        input.update(cx, |field, cx| {
            if let Some((_, name)) = &location {
                field.set_value(name.clone(), window, cx);
            }
            field.focus(window, cx);
            field.select_all(window, cx);
        });
        let sub = cx.subscribe_in(&input, window, |this, field, event: &InputEvent, _, cx| {
            let Some(bar) = this.viewer_bar.as_mut().filter(|b| &b.input == field) else {
                return;
            };
            match event {
                InputEvent::Change => {
                    bar.error = None;
                    if !bar.web_find(None, cx) {
                        if let Some(entry) = this.viewers.get(&bar.key) {
                            bar.update(entry, cx)
                        }
                    }
                    cx.notify()
                }
                InputEvent::Blur if bar.location.is_some() => {
                    this.viewer_bar = None;
                    cx.notify()
                }
                _ => {}
            }
        });
        // The input binds some pane shortcuts to word selection before
        // key-down reaches the workspace. Keep configured pane navigation
        // available here without changing ordinary text editing.
        let owner = cx.weak_entity();
        let host = window.window_handle();
        let navigation = cx.intercept_keystrokes(move |event, window, cx| {
            if window.window_handle() != host {
                return;
            }
            let _ = owner.update(cx, |this, cx| {
                if !this.field_focused(window, cx)
                    || this
                        .viewer_bar
                        .as_ref()
                        .is_some_and(|b| b.input.read(cx).is_composing())
                {
                    return;
                }
                if let Some(KeyCommand::FocusPane(direction)) =
                    this.key_command(&event.keystroke, window, cx)
                {
                    cx.stop_propagation();
                    this.focus_neighbor(direction, window, cx);
                }
            });
        });
        self.viewer_bar = Some(Bar {
            key: key.clone(),
            web,
            input,
            location,
            hits: vec![],
            current: 0,
            error: None,
            _subscriptions: [sub, navigation],
        });
        cx.notify();
        true
    }

    pub(in crate::workspace) fn pane_key_action(
        &mut self,
        key: &Keystroke,
        command: Option<KeyCommand>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.destination != Destination::Screens
            || self.rename.is_some()
            || self.arrange.is_some()
            || self.profile_picker.is_some()
            || self.tab_context_menu.is_some()
            || self.focused_pane_scratchpad_focused(window, cx)
        {
            return false;
        }
        let Some(model) = self.selected_model() else {
            return false;
        };
        let Some(pane) = model.focused_pane().map(|p| model.pane_key(p)) else {
            return false;
        };
        if self.field_focused(window, cx) {
            let Some(bar) = self.viewer_bar.as_ref().filter(|bar| bar.key == pane) else {
                return false;
            };
            if bar.input.read(cx).is_composing() {
                return false;
            }
            if key.key == "enter"
                && key.modifiers.is_subset_of(&Modifiers {
                    shift: true,
                    ..Default::default()
                })
            {
                if bar.location.is_some() {
                    self.commit_path(false, window, cx)
                } else {
                    self.step_find(key.modifiers.shift, cx)
                }
                return true;
            }
            if key.key == "escape" {
                self.end_field(window, cx);
                return true;
            }
            if key.key == "tab"
                && self
                    .viewer_bar
                    .as_ref()
                    .is_some_and(|b| b.location.is_some())
            {
                self.commit_path(true, window, cx);
                return true;
            }
        }
        let m = key.modifiers;
        let primary = if cx.platform_info().is_mac() {
            m.platform && !m.control
        } else {
            m.control && !m.platform
        };
        let primary = primary && !m.alt && !m.shift && command.is_none();
        let find = command == Some(KeyCommand::Find) || primary && key.key == "f";
        if let Some(is_taken) = self.edit_key(&pane, key, (primary, find), window, cx) {
            return is_taken;
        }
        if command.is_none() && self.recent_files_key(&pane, key, window, cx) {
            return true;
        }
        if (command.is_none() || find)
            && !self.field_focused(window, cx)
            && self.folder_key(&pane, key, find, window, cx)
        {
            return true;
        }
        if command == Some(KeyCommand::Paste)
            && self.focus.is_focused(window)
            && self.paste_into_folder(&pane, cx)
        {
            return true;
        }
        if primary && key.key == "s" && self.save_copy(&pane, cx) {
            return true;
        }
        if (primary && matches!(key.key.as_str(), "a" | "c") || command == Some(KeyCommand::Copy))
            && self.focus.is_focused(window)
            && self.source_clipboard(&pane, primary && key.key == "a", cx)
        {
            return true;
        }
        if primary && key.key == "l" {
            return self.select_address(window, cx) || self.start_field(&pane, true, window, cx);
        }
        if find {
            return self.find_content(window, cx);
        }
        false
    }

    pub(in crate::workspace) fn find_content(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(model) = self.selected_model() else {
            return false;
        };
        let Some(key) = model.focused_pane().map(|p| model.pane_key(p)) else {
            return false;
        };
        if let Some(panel) = self
            .panes
            .get(&key)
            .filter(|v| v.show_agent)
            .and_then(|v| v.agent.clone())
        {
            return panel.update(cx, |panel, cx| panel.open_find(window, cx));
        }
        self.find_in_edit(&key, window, cx)
            || self.find_in_folder(&key, window, cx)
            || self.start_field(&key, false, window, cx)
    }

    pub(super) fn path_label(
        &self,
        key: &PaneKey,
        name: String,
        file: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let label = div()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis();
        if !file {
            return label
                .child(super::super::hosts::display(&name))
                .into_any_element();
        }
        if let Some(bar) = self
            .viewer_bar
            .as_ref()
            .filter(|b| b.key == *key && b.location.is_some())
        {
            return label
                .child(
                    Input::new(&bar.input)
                        .appearance(false)
                        .bordered(false)
                        .p_0()
                        .text_size(chrome_rems(11.)),
                )
                .children(bar.error)
                .into_any_element();
        }
        let target = key.clone();
        let label = label
            .id(SharedString::from(format!("file-path-{key}")))
            .cursor_text()
            .child(super::super::hosts::display(&name))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.start_field(&target, true, window, cx);
            }));
        div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .child(label)
            .child(
                Button::new(SharedString::from(format!("copy-path-{key}")))
                    .ghost()
                    .xsmall()
                    .icon(Icon::new(IconName::Copy))
                    .tooltip("Copy path")
                    .on_click(move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(name.clone()))
                    }),
            )
            .into_any_element()
    }

    #[cfg(all(test, feature = "ui-test-support"))]
    pub(super) fn find_fixture(&self) -> Option<(usize, usize)> {
        self.viewer_bar
            .as_ref()
            .map(|bar| (bar.current, bar.hits.len()))
    }
    pub(super) fn find_strip_open(&self, key: &PaneKey) -> bool {
        self.viewer_bar
            .as_ref()
            .is_some_and(|b| b.key == *key && b.location.is_none())
    }
    pub(super) fn find_strip(&self, key: &PaneKey, cx: &mut Context<Self>) -> Option<AnyElement> {
        let bar = self
            .viewer_bar
            .as_ref()
            .filter(|b| b.key == *key && b.location.is_none())?;
        let n = bar.hits.len();
        let count = bar.error.map(str::to_owned).unwrap_or_else(|| {
            if bar.web.is_some() {
                String::new()
            } else {
                format!("{} / {n}", if n == 0 { 0 } else { bar.current + 1 })
            }
        });
        let mut row = div()
            .debug_selector(|| "file-find".into())
            .flex()
            .items_center()
            .flex_none()
            .gap_1()
            .px_2()
            .py_1()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(Input::new(&bar.input).small()),
            )
            .child(count);
        for (id, icon, tip, back) in [
            ("prev", IconName::ChevronUp, "Previous match", true),
            ("next", IconName::ChevronDown, "Next match", false),
        ] {
            row = row.child(
                Button::new(id)
                    .ghost()
                    .xsmall()
                    .icon(Icon::new(icon))
                    .tooltip(tip)
                    .disabled(n == 0 && bar.web.is_none())
                    .on_click(cx.listener(move |this, _, _, cx| this.step_find(back, cx))),
            );
        }
        Some(
            row.child(
                Button::new("end-find")
                    .ghost()
                    .xsmall()
                    .icon(Icon::new(IconName::X))
                    .tooltip("Close find")
                    .on_click(cx.listener(|this, _, w, cx| this.end_field(w, cx))),
            )
            .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;
    #[test]
    fn path_is_on_the_service_even_on_windows() {
        assert_eq!(
            resolve("/tmp/a b.txt", "next item.md").as_deref(),
            Some("/tmp/next item.md")
        );
        assert_eq!(resolve("/a", "/other").as_deref(), Some("/other"));
        assert!(resolve("/a", "https://example.org").is_none());
    }
    #[test]
    fn literal_unicode_offsets() {
        let lines = ["Ä.[ä.[".into(), "ä.[".into()];
        assert_eq!(
            matches(&lines, "ä.[").unwrap(),
            vec![(0, 0..4), (0, 4..8), (1, 0..4)]
        );
    }
}
