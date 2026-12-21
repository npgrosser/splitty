//! The window owns the selection across paragraphs, tables and plain prompts.
//! Each conversation keeps its own text identities and scroll position.
use super::*;
use gpui_kit::{
    base::{SelectableText, TextSelection},
    component::{
        input::Copy as CopyText,
        menu::{ContextMenuExt as _, PopupMenuItem},
        scroll::{Scrollbar, ScrollbarMode},
        text::{TextView, TextViewStyle},
    },
};

pub(super) fn plain(text: impl Into<SharedString>) -> impl IntoElement {
    SelectableText::new("plain", text)
}

pub(super) fn markdown(text: &str) -> TextView {
    // Shrink and wrap wide columns before allowing horizontal scrolling.
    let mut table = StyleRefinement::default();
    table.overflow.x = Some(Overflow::Scroll);
    TextView::markdown("markdown", text.to_owned())
        .selectable(true)
        .style(
            TextViewStyle::default()
                .table(table)
                .table_head(StyleRefinement::default().font_weight(FontWeight::SEMIBOLD))
                .table_cell(StyleRefinement::default().px_2().py_1()),
        )
        // Even data URLs and intrinsic-size probes go through this resolver.
        // Only the separately validated native thumbnails can show images.
        .image_source(|_| ImageSource::Custom(Arc::new(|_, _| None)))
        .on_link_click(|_, _, _, _| {})
}

pub(super) fn selectable(
    key: &str,
    full: SharedString,
    copy_label: &'static str,
    content: impl IntoElement + 'static,
) -> impl IntoElement {
    div()
        .id(SharedString::from(format!("body-{key}")))
        .focusable()
        .cursor(CursorStyle::IBeam)
        .min_w_0()
        .debug_selector(|| format!("agent-body-{key}"))
        .child(content)
        .context_menu(move |menu, window, cx| {
            // A click in the popup clears the window selection before its
            // handler runs. Keep precisely the passage the menu opened on.
            let selected = TextSelection::selected_text(window, cx);
            let full = full.clone();
            menu.when(!selected.is_empty(), |menu| {
                menu.item(
                    PopupMenuItem::new("Copy")
                        .action(Box::new(CopyText))
                        .on_click(move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(selected.clone()));
                        }),
                )
            })
            .item(PopupMenuItem::new(copy_label).on_click(move |_, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(full.to_string()));
            }))
        })
}

#[derive(IntoElement)]
pub(super) struct History {
    pub(super) mode: &'static str,
    pub(super) session: Address,
    pub(super) list: Stateful<Div>,
    pub(super) scroll: Option<ScrollHandle>,
}

impl RenderOnce for History {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = SharedString::from(format!("{}-{}", self.mode, self.session));
        let scroll = self.scroll.unwrap_or_else(|| {
            window
                .use_keyed_state(id.clone(), cx, |_, _| ScrollHandle::new())
                .read(cx)
                .clone()
        });
        column()
            .id(id)
            .relative()
            .flex_1()
            .min_h_0()
            .debug_selector(|| "agent-viewport".into())
            .capture_action(|_: &CopyText, window, cx| {
                // The default Root and TextView commands trim whitespace.
                // Keep selected indentation and line endings, as in the menu.
                let selected = TextSelection::selected_text(window, cx);
                if !selected.is_empty() {
                    cx.stop_propagation();
                    cx.write_to_clipboard(ClipboardItem::new_string(selected));
                }
            })
            .child(autoscroll::surface(
                "reading-area",
                &scroll,
                column()
                    .relative()
                    .size_full()
                    .child(self.list.track_scroll(&scroll))
                    .child(
                        Scrollbar::vertical(&scroll)
                            .mode(ScrollbarMode::Always)
                            .styles(|styles| {
                                styles.thumb(|thumb| thumb.min_length(window.rem_size() * 1.5))
                            }),
                    ),
            ))
    }
}

#[cfg(all(test, feature = "ui-test-support"))]
impl Panel {
    pub(in crate::workspace) fn fixture_text(
        &mut self,
        prompt: &str,
        response: &str,
        cx: &mut Context<Self>,
    ) {
        let frame = Arc::make_mut(&mut self.frame);
        frame.entries.truncate(2);
        frame.entries[0].text = prompt.to_owned();
        frame.entries[1].text = response.to_owned();
        cx.notify();
    }
}
