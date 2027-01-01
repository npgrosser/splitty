//! The list uses the whole tab until a file is selected. Small splits
//! alternate between list and preview, retaining the list's scroll position.
use super::*;
use crate::workspace::file_transfer::format_bytes;
use gpui_kit::base::Selectable as _;
use splitty_client_core::hub::machine_of;

fn icon(item: &Entry) -> IconName {
    match item.kind {
        ItemKind::Folder => IconName::Folder,
        ItemKind::Other => IconName::FileQuestionMark,
        ItemKind::File => match extension(&item.name).as_str() {
            "png" | "jpg" | "jpeg" | "webp" | "gif" | "svg" => IconName::FileImage,
            "rs" | "js" | "ts" | "tsx" | "py" | "sh" | "css" | "html" | "c" | "cpp" | "go" => {
                IconName::FileCode
            }
            "zip" | "gz" | "tar" | "xz" => IconName::FileArchive,
            "toml" | "json" | "yaml" | "yml" => IconName::FileBraces,
            _ => IconName::FileText,
        },
    }
}

fn action_button(key: &PaneKey, action: Action, cx: &mut Context<Workspace>) -> Button {
    let (id, icon, tip) = match action {
        Action::Back => ("back", IconName::ArrowLeft, "Back"),
        Action::Forward => ("forward", IconName::ArrowRight, "Forward"),
        Action::Up => ("up", IconName::ArrowUp, "Parent folder"),
        Action::Refresh => ("refresh", IconName::RefreshCw, "Refresh folder and preview"),
        Action::SwitchView => ("switch", IconName::List, "Switch between file and folder"),
        Action::Filter => ("filter", IconName::Search, "Filter files"),
        Action::Changed => ("changed", IconName::GitCompare, "Show only changed files"),
        Action::Hidden => ("hidden", IconName::Eye, "Show hidden files"),
        Action::New => ("new", IconName::FilePlus, "New file in this folder"),
        Action::Terminal => ("terminal", IconName::Terminal, "Open in terminal"),
        Action::ClosePreview => ("close", IconName::X, "Close preview"),
        Action::Open => ("open", IconName::SquareArrowOutUpRight, "Open in new tab"),
    };
    let key = key.clone();
    Button::new(SharedString::from(format!("folder-{id}-{key}")))
        .debug_selector(move || format!("folder-{id}"))
        .accessibility_label(tip)
        .tooltip(tip)
        .ghost()
        .xsmall()
        .icon(icon)
        .on_click(
            cx.listener(move |this, _, window, cx| this.folder_action(&key, action, window, cx)),
        )
}

impl Workspace {
    fn folder_rows(
        &self,
        key: &PaneKey,
        folder: &Folder,
        sidebar: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = &self.appearance;
        let error = folder
            .changed
            .error
            .filter(|_| folder.only_changed)
            .or(folder.error);
        let compares = folder.listing.is_none() || !folder.changed.is_read();
        let idle = if folder.only_changed && compares {
            "Comparing with the last commit…"
        } else if folder.pending.is_some() && folder.listing.is_none() {
            "Reading folder…"
        } else if folder.filter.is_some() {
            "No matching files"
        } else if folder.only_changed && folder.changed.count().is_none() {
            "This folder is in no Git repository"
        } else if folder.only_changed {
            "No changes since the last commit"
        } else if folder
            .listing
            .as_ref()
            .is_some_and(|list| !list.entries.is_empty())
        {
            "All items are hidden"
        } else {
            "Empty folder"
        };
        if folder.visible.is_empty() {
            return div()
                .flex_1()
                .min_h_0()
                .p_3()
                .text_color(rgb(colors.secondary))
                .child(error.unwrap_or(idle))
                .into_any_element();
        }
        let weak = cx.weak_entity();
        let pane = key.clone();
        let list = uniform_list(
            SharedString::from(format!("folder-rows-{key}")),
            folder.visible.len(),
            move |range, _, cx| {
                weak.update(cx, |this, cx| {
                    let Some(folder) = this.viewers.get(&pane).and_then(|v| v.folder.as_ref())
                    else {
                        return vec![];
                    };
                    let Some(listing) = folder.items() else {
                        return vec![];
                    };
                    let listed = folder.only_changed;
                    let has_marks = folder.changed.count().is_some_and(|count| count > 0);
                    range
                        .filter_map(|position| {
                            let index = *folder.visible.get(position)?;
                            let item = listing.entries.get(index)?;
                            let chosen = folder.selected == Some(index);
                            let is_dir = item.kind == ItemKind::Folder;
                            let colors = &this.appearance;
                            let key = pane.clone();
                            let name = item.name.clone();
                            let selector = name.clone();
                            let sign = folder
                                .changed
                                .mark(index, &name, listed)
                                .map(|mark| sign(mark, colors));
                            let tooltip = match sign {
                                Some((_, _, says)) => format!("{name} ({says})"),
                                None => name.clone(),
                            };
                            // A changed file further down: its name, then where it is.
                            let (parents, label) = match name.rsplit_once('/') {
                                Some((parents, label)) => (Some(parents.to_owned()), label),
                                None => (None, name.as_str()),
                            };
                            let label = label.to_owned();
                            let owner = Arc::downgrade(listing);
                            // The sizes stay in line beside the marks.
                            let mut slot = has_marks.then(|| {
                                div()
                                    .flex_none()
                                    .w(chrome_rems(12.))
                                    .text_center()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_size(chrome_rems(11.))
                                    .when_some(sign, |slot, (letter, color, _)| {
                                        slot.debug_selector(move || format!("folder-sign-{letter}"))
                                            .text_color(rgb(color))
                                            .child(letter)
                                    })
                            });
                            Some(
                                div()
                                    .id(SharedString::from(format!("item-{pane}-{name}")))
                                    .debug_selector(move || format!("folder-row-{selector}"))
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .px_2()
                                    .h(chrome_rems(28.))
                                    .w_full()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .text_size(chrome_rems(12.))
                                    .text_color(rgb(colors.text))
                                    .when(chosen, |row| {
                                        row.bg(cx.theme().primary.opacity(0.16))
                                            .font_weight(FontWeight::MEDIUM)
                                    })
                                    .when(!chosen, |row| {
                                        row.hover(|s| s.bg(rgba(colors.hover_overlay)))
                                    })
                                    .child(Icon::new(icon(item)).size(chrome_rems(15.)).text_color(
                                        rgb(if is_dir {
                                            colors.accent
                                        } else {
                                            colors.secondary
                                        }),
                                    ))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_1()
                                            .min_w_0()
                                            .gap_2()
                                            .overflow_hidden()
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .truncate()
                                                    .when_some(
                                                        sign.filter(|_| !is_dir),
                                                        |name, (_, color, _)| {
                                                            name.text_color(rgb(color))
                                                        },
                                                    )
                                                    .child(label),
                                            )
                                            .children(parents.map(|parents| {
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_color(rgb(colors.muted))
                                                    .child(parents)
                                            })),
                                    )
                                    .when(item.link, |row| {
                                        row.child(
                                            Icon::new(IconName::Link)
                                                .xsmall()
                                                .text_color(rgb(colors.muted)),
                                        )
                                    })
                                    .when(is_dir, |row| {
                                        row.children(slot.take()).child(
                                            Icon::new(IconName::ChevronRight)
                                                .xsmall()
                                                .text_color(rgb(colors.muted)),
                                        )
                                    })
                                    .when(!sidebar && !is_dir && !listed, |row| {
                                        row.child(
                                            div()
                                                .flex_none()
                                                .text_color(rgb(colors.secondary))
                                                .text_size(chrome_rems(11.))
                                                .child(if item.kind == ItemKind::File {
                                                    format_bytes(item.size)
                                                } else {
                                                    "Unavailable".into()
                                                }),
                                        )
                                    })
                                    .when(!is_dir, |row| row.children(slot))
                                    .tooltip(move |window, cx| {
                                        gpui_kit::component::tooltip::Tooltip::new(tooltip.clone())
                                            .build(window, cx)
                                    })
                                    .on_click(cx.listener(
                                        move |this, event: &ClickEvent, window, cx| {
                                            let Some(list) = this
                                                .viewers
                                                .get(&key)
                                                .and_then(|v| v.folder.as_ref())
                                                .and_then(|f| f.items())
                                            else {
                                                return;
                                            };
                                            if !owner.ptr_eq(&Arc::downgrade(list)) {
                                                return;
                                            }
                                            if event.click_count() == 1 {
                                                this.folder_row(&key, index, true, window, cx);
                                            } else if event.click_count() == 2
                                                && !is_dir
                                                && this
                                                    .viewers
                                                    .get(&key)
                                                    .and_then(|v| v.folder.as_ref())
                                                    .is_some_and(|f| f.selected == Some(index))
                                            {
                                                this.folder_action(&key, Action::Open, window, cx);
                                            }
                                        },
                                    ))
                                    .into_any_element(),
                            )
                        })
                        .collect()
                })
                .unwrap_or_default()
            },
        )
        .track_scroll(&folder.scroll)
        .size_full();
        div()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .child(list)
            .into_any_element()
    }

    fn folder_width(&self, key: &PaneKey) -> f32 {
        let bounds = self
            .selected_model()
            .and_then(|model| model.slot_for(key.pane_id()))
            .and_then(|slot| self.current_layout_key(slot))
            .and_then(|slot| self.slot_bounds.get(&slot));
        bounds.map_or(600., |b| {
            f32::from(b.size.width) / self.appearance.zoom.window_scale()
        })
    }

    pub(in crate::workspace::viewer) fn folder_player_visible(
        &self,
        key: &PaneKey,
        folder: &Folder,
    ) -> bool {
        folder.preview.as_ref().is_some_and(|p| {
            p.error.is_none() && (!p.list_in_front || self.folder_width(key) >= 400.)
        })
    }

    pub(in crate::workspace::viewer) fn render_folder(
        &self,
        key: &PaneKey,
        folder: &Folder,
        front: Option<&'static str>,
        body: AnyElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = &self.appearance;
        let width = self.folder_width(key);
        let compact = width < 400.;
        let preview = folder
            .preview
            .as_ref()
            .filter(|p| !compact || !p.list_in_front);
        let sidebar = preview.is_some() && !compact;
        let show_list = preview.is_none() || !compact;
        let bar = || {
            div()
                .flex()
                .flex_none()
                .w_full()
                .min_w_0()
                .items_center()
                .h(chrome_rems(32.))
                .gap_1()
                .px_2()
                .overflow_hidden()
                .text_size(chrome_rems(11.))
                .text_color(rgb(colors.secondary))
                .edged_subtle(colors, Relief::Etched, Sides::BOTTOM)
        };
        let remote = self.selected_model().and_then(|s| s.target());
        let can_write = self.selected_model().is_some_and(|s| s.writes_supported());
        let toolbar = bar()
            .child(action_button(key, Action::Back, cx).disabled(folder.back.is_empty()))
            .when(!compact, |bar| {
                bar.child(
                    action_button(key, Action::Forward, cx).disabled(folder.forward.is_empty()),
                )
            })
            .child(action_button(key, Action::Up, cx).disabled(parent(&folder.directory).is_none()))
            .when(compact && folder.previewing(), |bar| {
                bar.child(
                    action_button(key, Action::SwitchView, cx)
                        .when(show_list, |button| button.icon(IconName::FileText)),
                )
            })
            .when_some(remote, |bar, host| {
                bar.child(
                    div()
                        .max_w(chrome_rems(100.))
                        .truncate()
                        .text_color(rgb(colors.accent))
                        .child(hosts::display(machine_of(host))),
                )
            })
            .child(self.path_label(key, folder.directory.clone(), true, cx))
            .children(self.download_progress(key, cx))
            .child(
                action_button(key, Action::Refresh, cx)
                    .disabled(folder.listing.is_none() && folder.pending.is_some()),
            )
            .child(
                action_button(key, Action::Terminal, cx)
                    .when(!compact, |b| b.label("Open in terminal"))
                    .disabled(folder.listing.is_none()),
            );
        let mut row = div().flex().flex_1().min_h_0().min_w_0().items_stretch();
        if show_list {
            let count = folder.visible.len();
            let changed = &folder.changed;
            let partial = if folder.only_changed {
                changed.is_partial()
            } else {
                folder.listing.as_ref().is_some_and(|l| l.incomplete)
            };
            let summary = if folder.only_changed && count == 1 && !partial {
                "1 changed file".into()
            } else if folder.only_changed && !partial {
                format!("{count} changed files")
            } else if partial {
                format!("{count} shown · Partial list")
            } else if count == 1 {
                "1 item".into()
            } else {
                format!("{count} items")
            };
            let options = bar()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .when_some(folder.filter.as_ref(), |field, filter| {
                            field.child(Input::new(&filter.input).xsmall())
                        })
                        .when(
                            folder.filter.is_none() && folder.listing.is_some(),
                            |field| field.child(summary),
                        ),
                )
                // Nothing to offer outside a repository.
                .when(
                    folder.only_changed || changed.count().is_some() || changed.error.is_some(),
                    |bar| {
                        let count = changed.count().filter(|count| *count > 0);
                        bar.child(
                            action_button(key, Action::Changed, cx)
                                .when_some(changed.error, |button, error| button.tooltip(error))
                                .when_some(count, |button, count| button.label(count.to_string()))
                                .selected(folder.only_changed),
                        )
                    },
                )
                .when(can_write && !folder.only_changed, |bar| {
                    bar.child(
                        action_button(key, Action::New, cx).disabled(folder.listing.is_none()),
                    )
                })
                .when(!folder.only_changed, |bar| {
                    bar.child(action_button(key, Action::Hidden, cx).selected(folder.hidden))
                })
                .child(action_button(key, Action::Filter, cx).selected(folder.filter.is_some()));
            let list = div()
                .flex()
                .flex_col()
                .min_w_0()
                .min_h_0()
                .overflow_hidden()
                .when(sidebar, |list| {
                    list.w(relative(0.32))
                        .min_w(chrome_rems(160.))
                        .max_w(chrome_rems(320.))
                        .flex_none()
                        .border_r_1()
                        .border_color(colors.border_rgba())
                })
                .when(!sidebar, |list| list.flex_1())
                .child(options)
                .children(self.render_new_file(key, cx))
                .when_some(
                    folder.error.filter(|_| !folder.visible.is_empty()),
                    |list, message| {
                        list.child(
                            div()
                                .flex_none()
                                .p_2()
                                .text_color(cx.theme().warning)
                                .child(message),
                        )
                    },
                )
                .child(self.folder_rows(key, folder, sidebar, cx));
            row = row.child(list);
        }
        if let Some(file) = preview {
            let path = file.target.path().expect("validated preview path");
            let cached = self
                .viewers
                .get(key)
                .is_some_and(|entry| entry.original.is_some());
            let stale = file.error.filter(|_| cached);
            let detail = bar()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .id(SharedString::from(format!("preview-path-{key}")))
                        .debug_selector(|| "folder-preview-path".into())
                        .truncate()
                        .text_ellipsis_start()
                        .text_color(rgb(colors.text))
                        .child(path.clone())
                        .tooltip(move |window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(path.clone())
                                .build(window, cx)
                        }),
                )
                .children(self.pdf_controls(key, cx))
                .children(self.edit_button(key, cx))
                .children(self.save_copy_button(key, width >= 620., cx))
                .child(
                    action_button(key, Action::Open, cx)
                        .when(width >= 500., |b| b.label("Open in tab"))
                        .disabled(!file.regular || stale.is_some()),
                )
                .child(action_button(key, Action::ClosePreview, cx));
            let preview = div()
                .debug_selector(|| "folder-preview".into())
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .overflow_hidden()
                .child(detail)
                .children(
                    self.mode_controls(key, front, cx)
                        .map(|controls| bar().h(chrome_rems(26.)).justify_end().child(controls)),
                )
                .when_some(stale, |view, error| {
                    view.child(
                        div()
                            .debug_selector(|| "folder-stale".into())
                            .flex_none()
                            .px_2()
                            .py_1()
                            .text_size(chrome_rems(11.))
                            .bg(cx.theme().warning.opacity(0.13))
                            .text_color(rgb(colors.text))
                            .child(format!("{error} Showing the last loaded copy.")),
                    )
                })
                .child(div().flex_1().min_h_0().overflow_hidden().child(
                    if file.deleted && !self.viewers.get(key).is_some_and(|e| e.in_source()) {
                        div()
                            .p_3()
                            .text_color(rgb(colors.secondary))
                            .child("This file is deleted, and its last version cannot be shown.")
                            .into_any_element()
                    } else if let Some(error) = file.error.filter(|_| !cached) {
                        div()
                            .p_3()
                            .text_color(rgb(colors.secondary))
                            .child(error)
                            .into_any_element()
                    } else {
                        body
                    },
                ));
            row = row.child(preview);
        }
        div()
            .debug_selector(|| "folder-view".into())
            .size_full()
            .flex()
            .flex_col()
            .min_h_0()
            .min_w_0()
            .overflow_hidden()
            .bg(colors.surface_bg())
            .text_size(chrome_rems(12.))
            .child(toolbar)
            .child(row)
            .into_any_element()
    }
}
