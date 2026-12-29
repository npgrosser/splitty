//! The window owns the selection across paragraphs, tables and plain prompts.
//! Each conversation keeps its own text identities and scroll position.
use super::*;
use gpui_kit::{
    base::{SelectableText, TextSelection},
    component::{
        input::Copy as CopyText,
        menu::{ContextMenuExt as _, PopupMenuItem},
        scroll::{Scrollbar, ScrollbarMode},
        text::{TextView, TextViewState, TextViewStyle},
    },
};
use splitty_client_core::external_links::{named_addresses, WebUrl};
use splitty_client_core::pages::opens_in_pane;

pub(super) fn plain(text: impl Into<SharedString>) -> impl IntoElement {
    SelectableText::new("plain", text)
}

/// The parsed text of a message and the files that it names.
pub(in crate::workspace::agent) struct Text {
    pub(super) state: Entity<TextViewState>,
    pub(super) names: files::Names,
}

/// Where and on what the user pressed the button.
pub(in crate::workspace::agent) struct Press {
    at: Point<Pixels>,
    dragged: bool,
    offset: Point<Pixels>,
    frame: Arc<Frame>,
}

impl Press {
    pub(super) fn new(at: Point<Pixels>, offset: Point<Pixels>, frame: Arc<Frame>) -> Self {
        Self {
            at,
            dragged: false,
            offset,
            frame,
        }
    }

    pub(super) fn moved(&mut self, event: &MouseMoveEvent) {
        let way = event.position - self.at;
        self.dragged |= way.x.abs() > px(4.) || way.y.abs() > px(4.);
    }

    /// Whether the pointer is still on what it was pressed on. The history
    /// changes while an agent works, and any change can move or extend a link.
    pub(super) fn holds(&self, entry: &str, now: &Frame, offset: Point<Pixels>) -> bool {
        let before = &self.frame;
        let at = before.entries.iter().position(|e| e.id == entry);
        let same = match at {
            Some(at) => before.entries.get(..=at) == now.entries.get(..=at),
            // A text that goes on can extend a link at its end.
            None => before.entries == now.entries && before.writing == now.writing,
        };
        !self.dragged && self.offset == offset && same && before.tools == now.tools
    }
}

impl Panel {
    /// The height of a message that was well out of sight in the last frame.
    pub(super) fn hidden(&self, at: usize, id: &str) -> Option<Pixels> {
        // A rolling page may have changed the rows. Measure the affected
        // messages again instead of searching the whole page for each one.
        if self.rows.borrow().get(at)? != id {
            return None;
        }
        let row = self.scroll.bounds_for_item(at)?;
        let view = self.scroll.bounds();
        let (margin, offset) = (view.size.height, self.scroll.offset().y);
        let (top, bottom) = (row.top() + offset, row.bottom() + offset);
        (bottom < view.top() - margin || top > view.bottom() + margin).then_some(row.size.height)
    }

    /// The panel keeps the parsed text, so that a message can leave the
    /// layout for a while. In an `answer`, names of files open them.
    pub(super) fn markdown(
        &self,
        text: &str,
        entry: &str,
        answer: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let state = {
            let mut texts = self.texts.borrow_mut();
            let shown = texts.entry(entry.to_owned()).or_insert_with(|| Text {
                // The passage that is read is found by its place.
                state: cx.new(|cx| TextViewState::markdown(text, cx).hit_testable(true)),
                names: Default::default(),
            });
            shown.state.update(cx, |state, cx| state.set_text(text, cx));
            if answer {
                shown.names.mark(&shown.state, text, cx);
            }
            shown.state.clone()
        };
        let view = markdown(&state, entry, cx.weak_entity());
        match answer {
            true => self.with_names(entry, view, cx).into_any_element(),
            false => view.into_any_element(),
        }
    }
}

/// The language of a code block and a button that copies the code. An element
/// of its own, so that its state belongs to this block.
#[derive(IntoElement)]
struct CodeActions {
    code: SharedString,
    lang: Option<SharedString>,
}

impl RenderOnce for CodeActions {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self { code, lang } = self;
        // What was copied, as the block can grow while the agent writes.
        let copied = window.use_keyed_state("copied", cx, |_, _| None::<SharedString>);
        let icon = match copied.read(cx).as_ref() == Some(&code) {
            true => IconName::Check,
            false => IconName::Copy,
        };
        row()
            .gap_1()
            .children(
                lang.filter(|lang| !lang.is_empty())
                    .map(|lang| caption(cx).child(lang)),
            )
            .child(
                icon_button("copy-code", icon, "Copy code")
                    .debug_selector({
                        let mark = if icon == IconName::Check {
                            "copied"
                        } else {
                            "copy"
                        };
                        let code = code.clone();
                        move || format!("agent-{mark}-code-{}", code.trim_end())
                    })
                    .xsmall()
                    .compact()
                    .on_click(move |_, _, cx| {
                        // Ready to be pasted into a shell without running at once.
                        let text = code.trim_end_matches('\n').to_owned();
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                        let show = |code: Option<SharedString>| {
                            move |copied: &mut Option<SharedString>, cx: &mut Context<_>| {
                                *copied = code;
                                cx.notify();
                            }
                        };
                        copied.update(cx, show(Some(code.clone())));
                        let copied = copied.downgrade();
                        cx.spawn(async move |cx| {
                            cx.background_executor()
                                .timer(Duration::from_millis(1400))
                                .await;
                            let _ = copied.update(cx, show(None));
                        })
                        .detach();
                    }),
            )
    }
}

fn markdown(state: &Entity<TextViewState>, entry: &str, panel: WeakEntity<Panel>) -> TextView {
    let entry = entry.to_owned();
    // Shrink and wrap wide columns before allowing horizontal scrolling.
    let mut table = StyleRefinement::default();
    table.overflow.x = Some(Overflow::Scroll);
    TextView::new(state)
        .selectable(true)
        .code_block_actions(|block, _, _| CodeActions {
            code: block.code(),
            lang: block.lang(),
        })
        .style(
            TextViewStyle::default()
                // The code begins below its actions.
                .code_block(StyleRefinement::default().pt(px(32.)))
                .table(table)
                .table_head(StyleRefinement::default().font_weight(FontWeight::SEMIBOLD))
                .table_cell(StyleRefinement::default().px_2().py_1()),
        )
        // Even data URLs and intrinsic-size probes go through this resolver.
        // Only the separately validated native thumbnails can show images.
        .image_source(|_| ImageSource::Custom(Arc::new(|_, _| None)))
        .on_link_click(move |target, event, _, cx| {
            let mouse = match event {
                ClickEvent::Mouse(click) => {
                    let keys = click.down.modifiers;
                    // The second click of a double click selects a word.
                    if click.up.button != MouseButton::Left
                        || click.down.click_count > 1
                        || keys.shift
                        || keys.alt
                    {
                        return;
                    }
                    true
                }
                ClickEvent::Touch(click) if click.long_press => return,
                _ => false,
            };
            let _ = panel.update(cx, |panel, cx| {
                let press = panel.press.take();
                if !mouse
                    || press.is_some_and(|p| p.holds(&entry, &panel.frame, panel.scroll.offset()))
                {
                    panel.open_link(target, cx);
                }
            });
        })
}

impl Panel {
    /// Open a link as the terminal does, so that `localhost` means the
    /// machine of the agent, or a file of that machine.
    fn open_link(&mut self, target: &str, cx: &mut Context<Self>) {
        if let Some(url) = WebUrl::parse(target) {
            let terminal = &self.live.terminal;
            return terminal.update(cx, |terminal, cx| terminal.open_link(url, cx));
        }
        self.open_linked(target, cx);
    }
}

/// The addresses of one message that its menu offers at most.
const OFFERED_PAGES: usize = 5;
/// What a menu shows of an address before it cuts its end off.
const PAGE_NAME: usize = 48;

/// An address for the menu. The user's word is for its server, so of a long name
/// the end is there, which tells whose it is, and so is a way that is not
/// encrypted, except to the machine itself.
fn page_name(address: &WebUrl) -> String {
    let name = address.as_str().trim_end_matches('/');
    let (scheme, name) = name.split_once("://").unwrap_or(("", name));
    let is_plain = scheme == "http" && !address.is_loopback_or_unspecified();
    let scheme = if is_plain { "http://" } else { "" };
    let path = name.find(['/', '?', '#']).unwrap_or(name.len());
    let (server, path) = name.split_at(path);
    let room = PAGE_NAME - scheme.len();
    if server.len() > room {
        // The address is parsed, so its server is ASCII.
        return format!("{scheme}…{}", &server[server.len() - room..]);
    }
    let shown = excerpt(path, room - server.len());
    let rest = if shown.len() < path.len() { "…" } else { "" };
    format!("{scheme}{server}{shown}{rest}")
}

pub(super) fn selectable(
    key: &str,
    full: SharedString,
    copy_label: &'static str,
    content: impl IntoElement + 'static,
    pages: Option<(WeakEntity<Workspace>, TerminalToken)>,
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
            let opener = pages.clone().filter(|(owner, pane)| {
                let owner = owner.upgrade();
                owner.is_some_and(|owner| owner.read(cx).shows_pages(pane))
            });
            let named = opener.into_iter().flat_map(|opener| {
                let addresses = named_addresses(&full).into_iter();
                let addresses = addresses.filter(opens_in_pane).take(OFFERED_PAGES);
                addresses.map(move |address| (opener.clone(), address))
            });
            let menu = named.fold(menu, |menu, ((owner, pane), address)| {
                let label = format!("Open {} in Pane", page_name(&address));
                menu.item(PopupMenuItem::new(label).on_click(move |_, _, cx| {
                    let _ = owner.update(cx, |workspace, cx| {
                        workspace.open_page(&pane, address.clone(), cx)
                    });
                }))
            });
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
    pub(super) keeps: Option<reading::Keeps>,
    pub(super) position: Option<Rc<reading::Position>>,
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
                    .child(reading::Kept {
                        list: self.list.track_scroll(&scroll).into_any_element(),
                        scroll: scroll.clone(),
                        keeps: self.keeps,
                        position: self.position,
                    })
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

    /// A long conversation.
    pub(in crate::workspace) fn fixture_long(&mut self, text: &str, cx: &mut Context<Self>) {
        let frame = Arc::make_mut(&mut self.frame);
        let reply = frame.entries[1].clone();
        frame.entries = (0..100)
            .map(|n| {
                let mut entry = reply.clone();
                entry.id = format!("m{n}");
                entry.text = format!("{n}: {text}");
                entry
            })
            .collect();
        self.scroll.scroll_to_bottom();
        cx.notify();
    }

    pub(in crate::workspace) fn fixture_at_end(&self) -> bool {
        at_chat_end(&self.scroll)
    }

    /// The message in the middle, and the share of it above that.
    pub(in crate::workspace) fn fixture_middle(&self) -> (String, f32) {
        let (view, offset) = (self.scroll.bounds(), self.scroll.offset().y);
        let rows = self.rows.borrow();
        let mut rows = rows.iter().enumerate();
        let first = rows.find_map(|(at, row)| {
            let bounds = self.scroll.bounds_for_item(at)?;
            let above = view.center().y - bounds.top() - offset;
            (above < bounds.size.height).then(|| (row.clone(), above / bounds.size.height))
        });
        first.unwrap()
    }

    pub(in crate::workspace) fn fixture_scroll_to(&mut self, share: f32, cx: &mut Context<Self>) {
        let end = self.scroll.max_offset().y;
        self.scroll.set_offset(point(px(0.), -end * share));
        cx.notify();
    }

    pub(in crate::workspace) fn fixture_scroll_by(&mut self, y: Pixels, cx: &mut Context<Self>) {
        let offset = self.scroll.offset() - point(px(0.), y);
        self.scroll.set_offset(offset);
        cx.notify();
    }

    pub(in crate::workspace) fn fixture_scroll(&self) -> Point<Pixels> {
        self.scroll.offset()
    }
}

#[cfg(test)]
mod tests {
    use super::{page_name, WebUrl};

    /// The user's word is for the server, so none can hide behind another.
    #[test]
    fn a_page_is_named_with_its_whole_server() {
        let name = |address: &str| page_name(&WebUrl::parse(address).unwrap());
        assert_eq!(name("https://example.com/docs/"), "example.com/docs");
        assert_eq!(name("http://example.com/"), "http://example.com");
        assert_eq!(name("http://localhost:5173/a"), "localhost:5173/a");
        let long = |end: &str| format!("https://{}.{end}/a", "a".repeat(60));
        let (one, other) = (name(&long("example")), name(&long("example.other.test")));
        assert!(one.starts_with('…') && one.ends_with("a.example"), "{one}");
        assert!(other.ends_with("a.example.other.test"), "{other}");
        let plain = name(&long("example").replace("https", "http"));
        assert!(plain.starts_with("http://…") && plain.ends_with("a.example"));
        let path = name(&format!("https://example.com/{}", "b".repeat(80)));
        assert!(path.starts_with("example.com/bbb") && path.ends_with("b…"));
        for shown in [one, other, plain, path] {
            assert!(shown.chars().count() <= 49, "{shown}");
        }
    }
}
