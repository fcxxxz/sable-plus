use super::*;
use chrono::{DateTime, Datelike, Local};

pub(super) struct Conversation {
    pub id: String,
    pub compose: Entity<InputState>,
    pub unavailable: bool,
    pub context: Option<String>,
    lines: Vec<Line>,
    scroll: ListState,
    loading: bool,
    reached_start: bool,
}

pub(super) fn time(ms: u64) -> Option<DateTime<Local>> {
    if ms == 0 {
        return None;
    }
    DateTime::from_timestamp_millis(ms.try_into().ok()?).map(|d| d.with_timezone(&Local))
}

pub(super) fn room_time(ms: u64) -> String {
    let Some(stamp) = time(ms) else {
        return String::new();
    };
    let today = Local::now().date_naive();
    if Some(stamp.date_naive()) == today.pred_opt() {
        return "昨天".into();
    }
    stamp
        .format(if stamp.date_naive() == today {
            "%H:%M"
        } else if stamp.year() == today.year() {
            "%m/%d"
        } else {
            "%Y/%m/%d"
        })
        .to_string()
}

fn day_label(stamp: DateTime<Local>) -> String {
    let today = Local::now().date_naive();
    if stamp.date_naive() == today {
        return "今天".into();
    }
    if Some(stamp.date_naive()) == today.pred_opt() {
        return "昨天".into();
    }
    stamp
        .format(if stamp.year() == today.year() {
            "%-m 月 %-d 日"
        } else {
            "%Y 年 %-m 月 %-d 日"
        })
        .to_string()
}

impl Conversation {
    pub fn new(id: String, draft: String, window: &mut Window, cx: &mut Context<Desktop>) -> Self {
        let compose = Self::editor(draft, window, cx);
        compose.update(cx, |s, cx| {
            let end = s.text().offset_to_position(s.text().len());
            s.set_cursor_position(end, window, cx);
        });
        Self {
            id,
            compose,
            unavailable: false,
            context: None,
            lines: vec![],
            loading: true,
            reached_start: false,
            scroll: ListState::new(1, ListAlignment::Bottom, px(320.)),
        }
    }

    fn editor(value: String, window: &mut Window, cx: &mut Context<Desktop>) -> Entity<InputState> {
        let compose = cx.new(|cx| {
            InputState::new(window, cx)
                .multi_line(true)
                .auto_grow(2, 6)
                .placeholder("输入消息…")
                .default_value(value)
        });
        cx.subscribe(&compose, |_, _, event: &InputEvent, cx| {
            if matches!(
                event,
                InputEvent::Change | InputEvent::Focus | InputEvent::Blur
            ) {
                cx.notify();
            }
        })
        .detach();
        compose
    }

    pub fn failed(&mut self, action: &str) {
        if action == "select" {
            self.unavailable = true;
        }
        if matches!(action, "select" | "older" | "worker") {
            self.loading = false;
        }
    }

    pub fn sent(&mut self, body: &str, window: &mut Window, cx: &mut Context<Desktop>) {
        if self.compose.read(cx).value().as_ref() == body {
            let focused = self.compose.focus_handle(cx).is_focused(window);
            self.compose = Self::editor(String::new(), window, cx);
            if focused {
                self.compose.update(cx, |s, cx| s.focus(window, cx));
            }
        }
        self.latest();
    }

    pub fn read_target(&self) -> Option<&str> {
        if self.context.is_some()
            || self.loading
            || self.unavailable
            || self.scroll.logical_scroll_top().item_ix < self.scroll.item_count()
        {
            return None;
        }
        self.lines
            .iter()
            .rev()
            .find_map(|line| line.event.as_deref())
    }

    pub fn latest(&self) {
        self.scroll.reset(self.lines.len() + 1);
    }

    pub fn replace(&mut self, lines: Vec<Line>, reached_start: bool) {
        self.loading = false;
        self.unavailable = false;
        self.reached_start = reached_start;
        // Row zero holds pagination. Anchor the first visible message by its stable
        // SDK ID so prepending history or editing a message doesn't move the reader.
        let offset = self.scroll.logical_scroll_top();
        let anchor = self.lines.get(offset.item_ix.saturating_sub(1));
        let mapped = anchor.and_then(|row| lines.iter().position(|l| l.id == row.id));
        let prefix = self
            .lines
            .iter()
            .zip(&lines)
            .take_while(|(a, b)| a == b)
            .count();
        let suffix = self.lines[prefix..]
            .iter()
            .rev()
            .zip(lines[prefix..].iter().rev())
            .take_while(|(a, b)| a == b)
            .count()
            .saturating_sub(1); // The following date separator can also change.
        self.scroll.splice(
            prefix + 1..self.lines.len() + 1 - suffix,
            lines.len() - prefix - suffix,
        );
        if let Some(index) = mapped
            && (offset.item_ix > 0 || index > 0)
        {
            self.scroll.scroll_to(ListOffset {
                item_ix: index + 1,
                offset_in_item: offset.offset_in_item,
            });
        }
        if let Some(event) = self.context.as_deref()
            && !self
                .lines
                .iter()
                .any(|line| line.event.as_deref() == Some(event))
            && let Some(index) = lines
                .iter()
                .position(|line| line.event.as_deref() == Some(event))
        {
            self.scroll.scroll_to(ListOffset {
                item_ix: index + 1,
                offset_in_item: px(0.),
            });
        }
        self.lines = lines;
    }

    fn header(
        &self,
        room: &Room,
        chat: &Workspace,
        narrow: bool,
        window: &Window,
        cx: &mut Context<Desktop>,
    ) -> Div {
        let compact = chat.drawer.timeline_width(window.viewport_size().width) < px(540.);
        let t = cx.theme().colors;
        let id = room.id.clone();
        let name = title(room.name.clone(), 17., cx)
            .id("room-title")
            .w_full()
            .flex_none()
            .truncate();
        let metadata = row()
            .gap_1p5()
            .when_some(room.encrypted, |s, encrypted| {
                let (glyph, text) = if encrypted {
                    ("lock", "端到端加密")
                } else {
                    ("unlock", "未加密")
                };
                s.child(icon(glyph, 13., t.muted_foreground))
                    .child(label(text, 12., t.muted_foreground).flex_none())
                    .when(!compact, |s| s.child(label("·", 13., t.muted_foreground)))
            })
            .when(!compact || room.encrypted.is_none(), |s| {
                s.child(
                    label(id.clone(), 12., t.muted_foreground)
                        .flex_1()
                        .min_w_0()
                        .truncate(),
                )
            });
        row()
            .px_5()
            .gap_3()
            .h(px(74.))
            .flex_none()
            .border_b_1()
            .border_color(t.border)
            .when(narrow, |s| {
                s.child(tool("back", "back", "返回会话列表").on_click(cx.listener(
                    |this, _, _, cx| {
                        if let Screen::Chat(chat) = &mut this.screen {
                            chat.show_list = true;
                            cx.notify();
                        }
                    },
                )))
            })
            .child(avatar(&room.name, &id, 38., cx))
            .child(col().min_w_0().flex_1().gap_1().child(name).child(metadata))
            .child(
                tool("room-members", "members", "查看房间成员")
                    .disabled(chat.stopped || chat.signing_out)
                    .on_click(cx.listener(|this, _, w, cx| this.show_members(w, cx))),
            )
            .child(
                history::open_button("search-here", cx).disabled(chat.stopped || chat.signing_out),
            )
            .child(
                tool("copy-room", "copy", format!("复制房间 ID\n{id}")).on_click(
                    move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(id.clone())),
                ),
            )
    }

    fn history(&self, cx: &mut Context<Desktop>) -> Div {
        let center = row().w_full().h(px(52.)).justify_center();
        if self.reached_start {
            return center.child(label("已到最早的消息", 12., cx.theme().muted_foreground));
        }
        center.child(
            Button::new("older")
                .small()
                .ghost()
                .label(if self.loading {
                    "加载中…"
                } else {
                    "加载更早的消息"
                })
                .icon(Icon::default().path("older"))
                .loading(self.loading)
                .on_click(cx.listener(|this, _, w, cx| {
                    let Screen::Chat(chat) = &mut this.screen else {
                        return;
                    };
                    let Some(selected) = &mut chat.selected else {
                        return;
                    };
                    if selected.loading
                        || selected.reached_start
                        || chat.signing_out
                        || chat.stopped
                    {
                        return;
                    }
                    selected.loading = true;
                    this.command(Command::Older, w, cx);
                })),
        )
    }

    fn message(
        &self,
        index: usize,
        chat: &Workspace,
        window: &Window,
        cx: &mut Context<Desktop>,
    ) -> Div {
        if index == 0 {
            return self.history(cx);
        }
        let Some(line) = self.lines.get(index - 1) else {
            return div();
        };
        let t = cx.theme().colors;
        let own = line.sender == chat.user;
        let highlighted = self.context.is_some() && self.context == line.event;
        let stamp = time(line.timestamp);
        let previous = index
            .checked_sub(2)
            .and_then(|i| self.lines.get(i))
            .and_then(|prev| time(prev.timestamp));
        let date =
            stamp.filter(|d| previous.is_none_or(|prev| d.date_naive() != prev.date_naive()));
        let content = line.body.clone();
        let sender = line.sender.clone();
        // GPUI's variable-height list measures rows with min-content constraints.
        // Give each bubble an explicit width using the same font as its label.
        let width = window.viewport_size().width;
        let panel = chat.drawer.timeline_width(width);
        let max_width = ((panel - px(40.)) * 0.78).clamp(px(140.), px(740.));
        let min_width = if line.image { px(135.) } else { px(40.) };
        let measured = window
            .text_system()
            .shape_text(
                content.clone().into(),
                px(15.),
                &[window.text_style().to_run(content.len())],
                None,
                None,
            )
            .ok()
            .and_then(|rows| rows.iter().map(|row| row.width()).max())
            .unwrap_or_default();
        let bubble_width = (measured.ceil() + px(26.)).clamp(min_width, max_width);
        let meta = row()
            .gap_2()
            .flex_none()
            .w_full()
            .when(own, |s| s.justify_end())
            .when(!own, |s| {
                s.child(
                    label(line.name.clone(), 13., t.foreground)
                        .id(("author", index))
                        .font_weight(FontWeight::MEDIUM)
                        .max_w(relative(0.72))
                        .truncate()
                        .tooltip(move |w, cx| Tooltip::new(sender.clone()).build(w, cx)),
                )
            })
            .when(line.pending, |s| {
                s.child(label("发送中", 12., t.muted_foreground))
            })
            .when(line.failed, |s| s.child(label("发送失败", 12., t.danger)))
            .when_some(stamp, |s, d| {
                s.child(label(d.format("%H:%M").to_string(), 11., t.muted_foreground).flex_none())
            });
        let bubble = col()
            .px_3()
            .py_2()
            .rounded(px(13.))
            .w(bubble_width)
            .flex_none()
            .when(highlighted, |s| s.border_1().border_color(t.ring))
            .bg(if own { t.accent } else { t.muted })
            .when(own, |s| s.rounded_tr_sm())
            .when(!own, |s| s.rounded_tl_sm())
            .when(line.image, |s| {
                let room = self.id.clone();
                let id = line.id.clone();
                s.child(
                    tool(("image", index), "photo", "使用系统图片查看器打开原图")
                        .small()
                        .label("查看原图")
                        .text_color(t.link)
                        .tab_stop(false)
                        .disabled(line.failed || line.pending)
                        .on_click(cx.listener(move |this, _, w, cx| {
                            this.command(
                                Command::OpenImage {
                                    room: room.clone(),
                                    id: id.clone(),
                                },
                                w,
                                cx,
                            );
                        })),
                )
            })
            .child(
                label(
                    content.clone(),
                    15.,
                    if own {
                        t.accent_foreground
                    } else {
                        t.foreground
                    },
                )
                .w_full()
                .flex_none()
                .line_height(px(23.)),
            );
        let copy = div()
            .flex_none()
            .opacity(0.)
            .group_hover("message", |s| s.opacity(1.))
            .child(
                tool(("copy", index), "copy", "复制消息")
                    .small()
                    .tab_stop(false)
                    .on_click(move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(content.clone()))
                    }),
            );
        let item = row()
            .group("message")
            .w_full()
            .flex_none()
            .items_start()
            .gap_2()
            .when(own, |s| s.flex_row_reverse())
            .when(!own, |s| s.child(avatar(&line.name, &line.sender, 32., cx)))
            .child(
                col()
                    .flex_none()
                    .w(max_width + px(32.))
                    .gap_1()
                    .child(meta)
                    .child(
                        row()
                            .w_full()
                            .flex_none()
                            .gap_1()
                            .when(own, |s| s.flex_row_reverse())
                            .child(bubble)
                            .child(copy),
                    ),
            );
        col()
            .w_full()
            .px_5()
            .py_2()
            .when(highlighted, |s| s.bg(t.accent.opacity(0.34)))
            .when_some(date, |s, d| {
                s.child(
                    row()
                        .w_full()
                        .flex_none()
                        .justify_center()
                        .py_3()
                        .gap_3()
                        .child(div().flex_1().h(px(1.)).bg(t.border))
                        .child(label(day_label(d), 12., t.muted_foreground))
                        .child(div().flex_1().h(px(1.)).bg(t.border)),
                )
            })
            .child(item)
    }

    fn messages(&self, cx: &mut Context<Desktop>) -> Div {
        let panel = col().flex_1().min_h_0().relative().overflow_hidden();
        if self.unavailable {
            let id = self.id.clone();
            let event = self.context.clone();
            return panel
                .items_center()
                .justify_center()
                .gap_3()
                .child(label(
                    "暂时无法打开此会话",
                    14.,
                    cx.theme().muted_foreground,
                ))
                .child(Button::new("retry-select").label("重新打开").on_click(
                    cx.listener(move |this, _, w, cx| this.navigate(&id, event.clone(), w, cx)),
                ));
        }
        if self.lines.is_empty() {
            return panel
                .items_center()
                .justify_center()
                .gap_2()
                .child(icon("message", 32., cx.theme().muted_foreground))
                .child(label(
                    if self.loading {
                        "正在加载消息…"
                    } else {
                        "暂无消息"
                    },
                    14.,
                    cx.theme().muted_foreground,
                ))
                .when(!self.loading && !self.reached_start, |s| {
                    s.child(self.history(cx))
                });
        }
        let scrolled = self.context.is_none()
            && self.scroll.logical_scroll_top().item_ix < self.scroll.item_count();
        let list = list(
            self.scroll.clone(),
            cx.processor(|this, i, window, cx| {
                if let Screen::Chat(chat) = &this.screen
                    && let Some(selected) = &chat.selected
                {
                    return selected.message(i, chat, window, cx).into_any_element();
                }
                div().into_any_element()
            }),
        )
        .size_full();
        let scroll = self.scroll.clone();
        panel.child(list).when(scrolled, |s| {
            s.child(
                div()
                    .absolute()
                    .right_4()
                    .bottom_3()
                    .rounded_full()
                    .shadow_md()
                    .bg(cx.theme().background)
                    .child(tool("latest", "down", "回到最新消息").on_click(cx.listener(
                        move |_, _, _, cx| {
                            scroll.reset(scroll.item_count());
                            cx.notify();
                        },
                    ))),
            )
        })
    }

    fn composer(&self, chat: &Workspace, window: &Window, cx: &mut Context<Desktop>) -> Div {
        let t = cx.theme().colors;
        let sending = chat.sending.as_ref() == Some(&self.id);
        let blocked =
            self.unavailable || chat.signing_out || (self.loading && self.lines.is_empty());
        let ready = !blocked
            && !chat.locked
            && !chat.busy()
            && !self.compose.read(cx).value().trim().is_empty();
        let input = div()
            .w_full()
            .key_context("SableComposer")
            .capture_action(
                cx.listener(|this, event: &gpui_component::input::Enter, w, cx| {
                    if !event.secondary {
                        cx.stop_propagation();
                        this.send(w, cx);
                    }
                }),
            )
            .child(
                Input::new(&self.compose)
                    .appearance(false)
                    .disabled(sending || blocked)
                    .tab_index(2)
                    .text_size(px(15.)),
            );
        let footer = row()
            .justify_between()
            .px_2()
            .pb_2()
            .gap_2()
            .child(
                tool("attach", "photo", "选择要发送的图片")
                    .tab_index(3)
                    .disabled(blocked || chat.locked || chat.busy())
                    .loading(chat.uploading.as_ref() == Some(&self.id))
                    .on_click(cx.listener(|this, _, w, cx| this.choose_image(w, cx))),
            )
            .child(
                label("Enter 发送  ·  Shift + Enter 换行", 12., t.muted_foreground)
                    .min_w_0()
                    .flex_1()
                    .truncate(),
            )
            .child(
                Button::new("send")
                    .icon(Icon::default().path("send"))
                    .label("发送")
                    .primary()
                    .tab_index(4)
                    .loading(sending)
                    .disabled(!ready)
                    .on_click(cx.listener(|this, _, w, cx| this.send(w, cx))),
            );
        div().flex_none().px_4().pt_2().pb_4().child(
            col()
                .gap_1()
                .rounded_xl()
                .border_1()
                .border_color(if self.compose.focus_handle(cx).is_focused(window) {
                    t.ring
                } else {
                    t.input
                })
                .child(input)
                .child(footer),
        )
    }

    pub fn render(
        &self,
        room: &Room,
        chat: &Workspace,
        narrow: bool,
        window: &Window,
        cx: &mut Context<Desktop>,
    ) -> Div {
        col()
            .size_full()
            .child(self.header(room, chat, narrow, window, cx))
            .child(self.messages(cx))
            .child(if let Some(event) = &self.context {
                let id = self.id.clone();
                let status = if self.loading
                    || self.unavailable
                    || self
                        .lines
                        .iter()
                        .any(|line| line.event.as_ref() == Some(event))
                {
                    "正在查看历史消息"
                } else {
                    "未能定位到目标消息"
                };
                let t = cx.theme().colors;
                row()
                    .flex_none()
                    .px_4()
                    .py_3()
                    .gap_2()
                    .border_t_1()
                    .border_color(t.border)
                    .child(
                        label(status, 13., t.muted_foreground)
                            .min_w_0()
                            .flex_1()
                            .truncate(),
                    )
                    .child(
                        Button::new("back-live")
                            .primary()
                            .label("返回最新消息")
                            .disabled(chat.stopped)
                            .on_click(cx.listener(move |this, _, w, cx| this.select(&id, w, cx))),
                    )
            } else {
                self.composer(chat, window, cx)
            })
    }
}

impl Desktop {
    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Screen::Chat(chat) = &mut self.screen else {
            return;
        };
        let Some(selected) = &chat.selected else {
            return;
        };
        if chat.busy()
            || chat.locked
            || selected.context.is_some()
            || selected.unavailable
            || (selected.loading && selected.lines.is_empty())
        {
            return;
        }
        // Let the input method finish composing a character before Enter can send.
        if selected
            .compose
            .update(cx, |s, cx| s.marked_text_range(window, cx).is_some())
        {
            return;
        }
        let body = selected.compose.read(cx).value().to_string();
        if body.trim().is_empty() {
            return;
        }
        let room = selected.id.clone();
        chat.sending = Some(room.clone());
        self.command(Command::Send { room, body }, window, cx);
    }
}
