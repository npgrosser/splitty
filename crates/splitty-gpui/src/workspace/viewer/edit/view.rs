//! The edit mode of a file's pane: its bar, what needs a decision, the text.
use super::*;
use gpui_kit::component::input::{Editor, Input};

impl Workspace {
    /// The way into the edit mode, where the service saves files.
    pub(in crate::workspace::viewer) fn edit_button(
        &self,
        key: &PaneKey,
        cx: &mut Context<Self>,
    ) -> Option<Button> {
        if !self.can_edit(key) {
            return None;
        }
        let key = key.clone();
        let button = Button::new(SharedString::from(format!("edit-file-{key}")));
        Some(
            button
                .debug_selector(|| "viewer-edit".into())
                .ghost()
                .xsmall()
                .icon(IconName::Pencil)
                .label("Edit")
                .tooltip("Edit this file here")
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.edit_document(&key, window, cx);
                })),
        )
    }

    /// The pane while its file is edited.
    pub(in crate::workspace::viewer) fn render_edit(
        &self,
        key: &PaneKey,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let edit = self.edits.panes.get(key)?;
        let colors = &self.appearance;
        let button = |id: &'static str, label: &'static str| {
            Button::new(SharedString::from(format!("{id}-{key}")))
                .debug_selector(move || id.into())
                .xsmall()
                .label(label)
        };
        let (save, done) = (key.clone(), key.clone());
        let can_save = edit.is_changed && edit.saving.is_none() && edit.newer.is_none();
        let state = match (&edit.saving, edit.is_changed) {
            (Some(_), _) => "Saving…",
            (None, true) => "Not saved",
            (None, false) => "",
        };
        let shortcut = match cx.platform_info().is_mac() {
            true => "Save (⌘S)",
            false => "Save (Ctrl+S)",
        };
        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(chrome_rems(8.))
            .h(chrome_rems(HEADER_HEIGHT))
            .px(chrome_rems(10.))
            .edged_subtle(colors, Relief::Etched, Sides::BOTTOM)
            .text_size(chrome_rems(11.))
            .text_color(rgb(colors.muted))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_ellipsis_start()
                    .child(hosts::display(&edit.place.1)),
            )
            .child(
                div()
                    .flex_none()
                    .debug_selector(move || format!("viewer-edit-state-{state}"))
                    .text_color(rgb(colors.warning))
                    .child(state),
            )
            .child(
                button("viewer-save", "Save")
                    .when(can_save, |button| button.primary())
                    .tooltip(shortcut)
                    .disabled(!can_save)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.save_edit(&save, false, false, window, cx);
                        this.focus_edit(window, cx);
                    })),
            )
            .child(
                button("viewer-edit-view", "View")
                    .ghost()
                    .tooltip("Stop editing and show the file again")
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.finish_edit(&done, window, cx);
                    })),
            );
        let body = Editor::new(&edit.field)
            .appearance(false)
            .bordered(false)
            .aria_label(format!("Text of {}", file_name(&edit.place)))
            .font_family(crate::terminal::terminal_family(cx))
            .text_size(chrome_rems(SOURCE_TEXT))
            .text_color(rgb(colors.text))
            .h(relative(1.));
        Some(
            div()
                .debug_selector(|| "viewer-editor".into())
                .size_full()
                .flex()
                .flex_col()
                .min_h_0()
                .bg(colors.surface_bg())
                .child(header)
                .children(self.edit_notice(key, edit, cx))
                .child(div().flex_1().min_h_0().overflow_hidden().child(body))
                .into_any_element(),
        )
    }

    /// What stands between the user and the save, with what they can do.
    fn edit_notice(
        &self,
        key: &PaneKey,
        edit: &Edit,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let choice = |id: &'static str, label: &'static str| {
            Button::new(SharedString::from(format!("{id}-{key}")))
                .debug_selector(move || id.into())
                .xsmall()
                .label(label)
        };
        let over = |label: &'static str, cx: &mut Context<Self>| {
            let (key, told) = (key.clone(), edit.newer.clone());
            choice("viewer-save-over", label).on_click(cx.listener(move |this, _, window, cx| {
                // They agree to what they have seen, and not to what came since.
                let edit = this.edits.panes.get(&key);
                if edit.is_some_and(|edit| edit.newer == told) {
                    this.save_edit(&key, true, false, window, cx);
                }
                this.focus_edit(window, cx);
            }))
        };
        let (says, choices) = if edit.newer.is_some() {
            let take = key.clone();
            let take = choice("viewer-take-file", "Discard mine").on_click(cx.listener(
                move |this, _, window, cx| {
                    this.take_file(&take, window, cx);
                    this.focus_edit(window, cx);
                },
            ));
            let choices = vec![take, over("Save mine over it", cx)];
            let says = match edit.news {
                0 | 1 => "The file has changed since you began.".to_owned(),
                news => format!("The file has changed {news} times since you began."),
            };
            (says, choices)
        } else if let Some(trouble) = &edit.trouble {
            let again = trouble.is_gone.then(|| over("Save it again", cx));
            (trouble.says.clone(), again.into_iter().collect())
        } else if edit.is_mixed {
            let says = "The lines of this file end in different ways. Saving makes them all end \
                        like the first.";
            (says.to_owned(), Vec::new())
        } else {
            return None;
        };
        Some(
            div()
                .debug_selector(|| "viewer-edit-notice".into())
                .flex()
                .flex_none()
                .flex_wrap()
                .items_center()
                .gap(chrome_rems(8.))
                .px(chrome_rems(10.))
                .py(chrome_rems(4.))
                .bg(cx.theme().warning.opacity(0.13))
                .text_size(chrome_rems(11.))
                .text_color(rgb(self.appearance.text))
                .child(div().flex_1().min_w(chrome_rems(160.)).child(says))
                .children(choices)
                .into_any_element(),
        )
    }

    /// The field for the name of a new file, in the folder's own row.
    pub(in crate::workspace::viewer) fn render_new_file(
        &self,
        key: &PaneKey,
        cx: &App,
    ) -> Option<AnyElement> {
        let new_file = self.edits.new_file.as_ref().filter(|it| it.pane == *key)?;
        let error = new_file.error.clone();
        Some(
            div()
                .flex()
                .flex_none()
                .flex_col()
                .px_2()
                .py_1()
                .gap_1()
                .text_size(chrome_rems(11.))
                .child(
                    Input::new(&new_file.input)
                        .xsmall()
                        .disabled(new_file.asked.is_some()),
                )
                .children(error.map(|error| {
                    div()
                        .debug_selector(|| "folder-new-error".into())
                        .text_color(cx.theme().warning)
                        .child(error)
                }))
                .into_any_element(),
        )
    }
}
