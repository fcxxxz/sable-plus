use super::*;
use gpui_component::checkbox::Checkbox;

pub(in crate::ui) fn open_button(id: &'static str, cx: &mut Context<Desktop>) -> Button {
    let shortcut = if cfg!(target_os = "macos") {
        "⌘ F"
    } else {
        "Ctrl F"
    };
    tool(id, "search", format!("搜索消息  {shortcut}"))
        .on_click(cx.listener(|this, _, window, cx| this.show_history(window, cx)))
}

fn preview(body: &str, query: &str) -> String {
    let position = if query.is_empty() {
        0
    } else {
        body.to_ascii_lowercase()
            .find(&query.to_ascii_lowercase())
            .unwrap_or(0)
    };
    let start = body[..position]
        .char_indices()
        .rev()
        .nth(18)
        .map_or(0, |(i, _)| i);
    let mut snippet = if start > 0 {
        String::from("…")
    } else {
        String::new()
    };
    snippet.extend(body[start..].chars().take(160));
    snippet.replace(['\r', '\n'], " ")
}

fn option(id: &'static str, text: &'static str, selected: bool) -> Button {
    Button::new(id)
        .debug_selector(|| id.to_owned())
        .small()
        .label(text)
        .flex_1()
        .when(selected, |s| s.primary())
        .when(!selected, |s| s.ghost())
}

impl History {
    fn controls(&self, chat: &Workspace, cx: &mut Context<Desktop>) -> Div {
        let t = cx.theme().colors;
        let all = self.all_rooms || chat.selected.is_none();
        let scope = row()
            .w_full()
            .gap_1()
            .p_1()
            .rounded_lg()
            .bg(t.muted)
            .children(
                [
                    ("scope-room", "当前会话", false),
                    ("scope-all", "全部会话", true),
                ]
                .map(|(id, text, all_rooms)| {
                    option(id, text, all_rooms == all)
                        .disabled(!all_rooms && chat.selected.is_none())
                        .on_click(cx.listener(move |this, _, w, cx| {
                            let Screen::Chat(chat) = &mut this.screen else {
                                return;
                            };
                            if chat.history.all_rooms == all_rooms {
                                return;
                            }
                            chat.history.all_rooms = all_rooms;
                            this.filters_changed(w, cx);
                        }))
                }),
            );
        let sort = row()
            .gap_1()
            .w_full()
            .child(label("排序", 12., t.muted_foreground).flex_none().mr_1())
            .children(
                [
                    ("recent", "最新", SearchOrder::Recent),
                    ("oldest", "最早", SearchOrder::Oldest),
                    ("relevance", "相关度", SearchOrder::Rank),
                ]
                .map(|(id, text, order)| {
                    option(id, text, order == self.order).on_click(cx.listener(
                        move |this, _, w, cx| {
                            let Screen::Chat(chat) = &mut this.screen else {
                                return;
                            };
                            if chat.history.order == order {
                                return;
                            }
                            chat.history.order = order;
                            this.filters_changed(w, cx);
                        },
                    ))
                }),
            );
        let allowed = self.server_available(chat, cx);
        let server = Checkbox::new("use-server")
            .label("允许服务器搜索")
            .checked(self.server && allowed)
            .disabled(!allowed)
            .tooltip(move |w, cx| {
                Tooltip::new(if allowed {
                    "仅限未加密房间，可能向服务器发送关键词"
                } else {
                    "仅限单个未加密房间，需填写关键词并按最新或相关度排序。"
                })
                .build(w, cx)
            })
            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                if let Screen::Chat(chat) = &mut this.screen {
                    chat.history.clear_results();
                    chat.history.server = *checked && chat.history.server_available(chat, cx);
                    cx.notify();
                }
            }));
        col()
            .flex_none()
            .gap_3()
            .p_4()
            .border_b_1()
            .border_color(t.border)
            .child(
                row()
                    .justify_between()
                    .child(title(
                        if self.server && allowed {
                            "消息搜索"
                        } else {
                            "本地消息搜索"
                        },
                        17.,
                        cx,
                    ))
                    .child(
                        tool("close-history", "close", "关闭搜索  Esc")
                            .small()
                            .on_click(cx.listener(|this, _, w, cx| this.close_drawer(w, cx))),
                    ),
            )
            .child(scope)
            .child(
                Input::new(&self.query)
                    .prefix(icon("search", 16., t.muted_foreground))
                    .cleanable(true)
                    .tab_index(6),
            )
            .child(
                Input::new(&self.sender)
                    .prefix(icon("account", 16., t.muted_foreground))
                    .cleanable(true)
                    .tab_index(7),
            )
            .child(sort)
            .child(
                row().justify_between().child(server).child(
                    Button::new("run-search")
                        .label("搜索")
                        .primary()
                        .tab_index(8)
                        .loading(self.results.pending.is_some())
                        .disabled(self.empty(cx) || chat.signing_out || chat.stopped)
                        .on_click(cx.listener(|this, _, w, cx| this.run_search(0, w, cx))),
                ),
            )
    }

    fn hit(
        &self,
        hit: &SearchHit,
        index: usize,
        chat: &Workspace,
        query: &str,
        cx: &mut Context<Desktop>,
    ) -> Stateful<Div> {
        let t = cx.theme().colors;
        let timestamp = timeline::time(hit.timestamp)
            .map(|d| d.format("%Y/%m/%d %H:%M").to_string())
            .unwrap_or_default();
        let room = hit.room.clone();
        let event = hit.event.clone();
        let selected = chat
            .selected
            .as_ref()
            .is_some_and(|s| s.id == room && s.context.as_ref() == Some(&event));
        let name = chat
            .rooms
            .iter()
            .find(|r| r.id == room)
            .map(|r| &r.name)
            .unwrap_or(&room);
        let body = preview(&hit.body, query);
        let color = HighlightStyle {
            color: Some(t.link),
            font_weight: Some(FontWeight::SEMIBOLD),
            ..Default::default()
        };
        let highlights = if query.is_empty() {
            vec![]
        } else {
            body.to_ascii_lowercase()
                .match_indices(&query.to_ascii_lowercase())
                .map(|(start, text)| (start..start + text.len(), color))
                .collect::<Vec<_>>()
        };
        let fill = if selected { t.accent } else { t.list_hover };
        col()
            .id(("result", index))
            .debug_selector(|| format!("hit-{index}"))
            .tab_index(9)
            .focus(move |s| s.bg(t.accent))
            .gap_1()
            .w_full()
            .flex_none()
            .p_3()
            .rounded_lg()
            .cursor_pointer()
            .when(selected, |s| s.bg(fill))
            .hover(move |s| s.bg(fill))
            .when(self.all_rooms, |s| {
                s.child(title(name.clone(), 13., cx).w_full().truncate())
            })
            .child(
                row()
                    .w_full()
                    .gap_2()
                    .child(
                        label(hit.sender.clone(), 12., t.muted_foreground)
                            .flex_1()
                            .min_w_0()
                            .truncate(),
                    )
                    .child(label(timestamp, 11., t.muted_foreground).flex_none()),
            )
            .child(
                div()
                    .w_full()
                    .text_size(px(14.))
                    .line_height(px(21.))
                    .line_clamp(3)
                    .child(StyledText::new(body).with_highlights(highlights)),
            )
            .tooltip(move |w, cx| {
                Tooltip::new(if index != 0 {
                    "查看消息上下文"
                } else if cfg!(target_os = "macos") {
                    "查看消息上下文  ⌘ Enter"
                } else {
                    "查看消息上下文  Ctrl Enter"
                })
                .build(w, cx)
            })
            .on_click(
                cx.listener(move |this, _, w, cx| this.navigate(&room, Some(event.clone()), w, cx)),
            )
    }

    fn body(&self, chat: &Workspace, cx: &mut Context<Desktop>) -> Div {
        let t = cx.theme().colors;
        let center = col()
            .flex_1()
            .min_h_0()
            .gap_3()
            .p_4()
            .items_center()
            .justify_center();
        if self.results.page().is_none() && self.results.pending.is_some() {
            return center.child(Spinner::new().color(t.link)).child(label(
                "正在搜索…",
                14.,
                t.muted_foreground,
            ));
        }
        if self.results.page().is_none()
            && let Some((page, message)) = &self.results.error
        {
            let page = *page;
            return center
                .child(label(message.clone(), 14., t.foreground))
                .child(
                    Button::new("retry-search")
                        .label("重试")
                        .on_click(cx.listener(move |this, _, w, cx| this.run_search(page, w, cx))),
                );
        }
        let Some(page) = self.results.page() else {
            return center
                .child(icon("search", 26., t.muted_foreground))
                .child(label(
                    if self.server {
                        "搜索时可能向服务器发送关键词"
                    } else {
                        "搜索本机已建立索引的消息"
                    },
                    13.,
                    t.muted_foreground,
                ))
                .child(label(
                    "输入关键词或发送者 ID，按 Enter 搜索",
                    13.,
                    t.muted_foreground,
                ));
        };
        if page.hits.is_empty() {
            return center.child(label(
                if page.index == 0 {
                    "没有匹配的消息"
                } else {
                    "本页没有新的匹配消息"
                },
                14.,
                t.muted_foreground,
            ));
        }
        let query = self.query.read(cx).value();
        let entries = col()
            .id("search-results")
            .size_full()
            .p_2()
            .gap_1()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .children(
                page.hits
                    .iter()
                    .enumerate()
                    .map(|(i, hit)| self.hit(hit, i, chat, query.trim(), cx)),
            );
        div().flex_1().min_h_0().child(entries)
    }

    fn pager(&self, page: &Page, cx: &mut Context<Desktop>) -> Div {
        let locked = self.results.pending.is_some();
        let index = page.index;
        let t = cx.theme().colors;
        row()
            .px_4()
            .py_3()
            .gap_2()
            .flex_none()
            .justify_between()
            .border_t_1()
            .border_color(t.border)
            .child(
                Button::new("previous-page")
                    .debug_selector(|| "previous-page".into())
                    .label("上一页")
                    .small()
                    .disabled(index == 0 || locked)
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.change_page(index.saturating_sub(1), w, cx)
                    })),
            )
            .child(label(
                format!("第 {} 页", index.saturating_add(1)),
                13.,
                t.muted_foreground,
            ))
            .child(
                Button::new("next-page")
                    .debug_selector(|| "next-page".into())
                    .label("下一页")
                    .small()
                    .disabled(!page.more || locked)
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.change_page(index.saturating_add(1), w, cx)
                    })),
            )
    }

    pub fn render(&self, chat: &Workspace, cx: &mut Context<Desktop>) -> Div {
        col()
            .size_full()
            .overflow_hidden()
            .bg(cx.theme().background)
            .key_context("SableHistory")
            // Single-line inputs emit PressEnter and then propagate the action.
            // Consume it here so the IME cannot insert a newline into the query.
            .on_action(|_: &gpui_component::input::Enter, _, cx| cx.stop_propagation())
            .on_action(cx.listener(|this, _: &OpenSearchResult, w, cx| this.jump_to_first(w, cx)))
            .child(self.controls(chat, cx))
            .child(self.body(chat, cx))
            .when_some(self.results.page(), |s, page| {
                let s = if let Some((retry, message)) = &self.results.error {
                    let retry = *retry;
                    s.child(
                        row()
                            .flex_none()
                            .gap_2()
                            .px_4()
                            .py_1()
                            .child(
                                label(message.clone(), 13., cx.theme().danger)
                                    .flex_1()
                                    .min_w_0()
                                    .truncate(),
                            )
                            .child(Button::new("retry-page").small().label("重试").on_click(
                                cx.listener(move |this, _, w, cx| this.run_search(retry, w, cx)),
                            )),
                    )
                } else if self.results.stale && self.results.pending.is_none() {
                    s.child(
                        Button::new("refresh-results")
                            .ghost()
                            .small()
                            .icon(Icon::default().path("refresh"))
                            .label("索引已更新，刷新结果")
                            .on_click(cx.listener(|this, _, w, cx| this.run_search(0, w, cx))),
                    )
                } else {
                    s
                };
                s.child(self.pager(page, cx))
            })
    }
}

impl Desktop {
    fn filters_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Screen::Chat(chat) = &mut self.screen else {
            return;
        };
        let repeat = chat.history.results.page().is_some() && !chat.history.server;
        chat.history.clear_results();
        if repeat {
            self.run_search(0, window, cx);
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::preview;

    #[test]
    fn preview_centers_a_long_mixed_language_message_on_the_match() {
        let text = format!("{}\nSable 测试", "欢迎".repeat(180));
        let snippet = preview(&text, "sable");
        assert!(snippet.starts_with('…'));
        assert!(snippet.contains("Sable 测试"));
        assert_eq!(preview("仅发送人", ""), "仅发送人");
    }
}
