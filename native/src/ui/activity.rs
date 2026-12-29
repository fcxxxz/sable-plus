use super::timeline::Conversation;
use super::*;
use gpui_component::switch::Switch;
use sable_plus_native::preferences::Sharing;
use std::time::{Duration, Instant};

pub(super) struct Notice {
    editor: EntityId,
    room: String,
    sent: Instant,
    _timeout: Task<()>,
}

impl Desktop {
    pub(super) fn sharing(&self) -> Sharing {
        self.directory
            .current
            .as_ref()
            .and_then(|session| self.prefs.sharing.get(&session.account_id))
            .copied()
            .unwrap_or_default()
    }

    pub(super) fn sharing_controls(&self, cx: &App, desktop: WeakEntity<Desktop>) -> Option<Div> {
        let account = &self.directory.current.as_ref()?.account_id;
        let prefs = self.sharing();
        let item = |id: &'static str, text: &'static str, enabled: bool, typing: bool| {
            let account = account.clone();
            let view = desktop.clone();
            row()
                .w_full()
                .gap_2()
                .debug_selector(|| id.into())
                .child(label(text, 14., cx.theme().foreground).flex_1())
                .child(
                    Switch::new(id)
                        .checked(enabled)
                        .on_click(move |value, w, cx| {
                            let _ = view.update(cx, |this, cx| {
                                if this
                                    .directory
                                    .current
                                    .as_ref()
                                    .is_none_or(|s| s.account_id != account)
                                {
                                    return;
                                }
                                let sharing =
                                    this.prefs.sharing.entry(account.clone()).or_default();
                                if typing {
                                    sharing.typing = *value;
                                    if !value {
                                        this.stop_typing();
                                    }
                                } else {
                                    sharing.public_receipts = *value;
                                }
                                this.save_preferences(w, cx);
                                cx.notify();
                                w.refresh();
                            });
                        }),
                )
        };
        Some(
            col()
                .gap_2()
                .child(label(
                    "当前账号 · 活动共享",
                    12.,
                    cx.theme().muted_foreground,
                ))
                .child(item("share-typing", "发送正在输入提示", prefs.typing, true))
                .child(item(
                    "share-receipts",
                    "向房间成员发送已读回执",
                    prefs.public_receipts,
                    false,
                )),
        )
    }

    pub(super) fn stop_typing(&mut self) {
        if let Some(notice) = self.typing.take() {
            let _ = self.tx.try_send(Command::Typing {
                room: notice.room,
                active: false,
            });
        }
    }

    pub(super) fn typing_changed(
        &mut self,
        input: &Entity<InputState>,
        event: &InputEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.sharing().typing {
            return;
        }
        let editor = input.entity_id();
        if matches!(event, InputEvent::Blur) || input.read(cx).text().len() == 0 {
            if self.typing.as_ref().is_some_and(|n| n.editor == editor) {
                self.stop_typing();
            }
            return;
        }
        let Screen::Chat(chat) = &self.screen else {
            return;
        };
        let Some(active) = &chat.selected else {
            return;
        };
        if active.compose.entity_id() != editor
            || active.context.is_some()
            || active.mode.edit.is_some()
            || self.directory.adding.is_some()
            || self.directory.switching
            || active.unavailable
            || chat.stopped
            || chat.signing_out
            || chat.locked
            || !input.focus_handle(cx).is_focused(w)
        {
            return;
        }
        let room = active.id.clone();
        let sent = if let Some(old) = &self.typing
            && old.editor == editor
            && old.sent.elapsed() < Duration::from_secs(4)
        {
            old.sent
        } else {
            if self
                .tx
                .try_send(Command::Typing {
                    room: room.clone(),
                    active: true,
                })
                .is_err()
            {
                return;
            }
            Instant::now()
        };
        let deadline = cx.background_executor().timer(Duration::from_secs(5));
        let timer = cx.spawn(async move |view, cx| {
            deadline.await;
            let _ = view.update(cx, |this, _| {
                if this.typing.as_ref().is_some_and(|n| n.editor == editor) {
                    this.stop_typing();
                }
            });
        });
        self.typing = Some(Notice {
            editor,
            room,
            sent,
            _timeout: timer,
        });
    }

    pub(super) fn typing_received(
        &mut self,
        room: &str,
        users: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        let Screen::Chat(chat) = &mut self.screen else {
            return;
        };
        let Some(active) = chat
            .selected
            .as_mut()
            .filter(|t| t.id == room && t.context.is_none())
        else {
            return;
        };
        let ids: Vec<_> = users.into_iter().filter(|id| id != &chat.user).collect();
        if ids.is_empty() {
            active.typing = None;
            return;
        }
        let names = ids
            .iter()
            .take(2)
            .map(|id| {
                active
                    .lines
                    .iter()
                    .rev()
                    .find(|m| m.sender == *id)
                    .map_or(id.as_str(), |m| m.name.as_str())
            })
            .collect::<Vec<_>>()
            .join("、");
        let suffix = if ids.len() > 2 {
            format!(" 等 {} 人", ids.len())
        } else {
            String::new()
        };
        let id = room.to_owned();
        let after = cx.background_executor().timer(Duration::from_secs(35));
        let timer = cx.spawn(async move |view, cx| {
            after.await;
            let _ = view.update(cx, |this, cx| {
                if let Screen::Chat(chat) = &mut this.screen
                    && let Some(t) = &mut chat.selected
                    && t.id == id
                {
                    t.typing = None;
                    cx.notify();
                }
            });
        });
        active.typing = Some((format!("{names}{suffix} 正在输入…"), timer));
    }
}

impl Conversation {
    pub(super) fn receipts(
        &self,
        line: &Line,
        chat: &Workspace,
        cx: &App,
    ) -> Option<Stateful<Div>> {
        if line.removed || line.pending || line.failed || !self.selection.is_empty() {
            return None;
        }
        let mut readers: Vec<_> = line
            .receipts
            .iter()
            .filter(|(id, _)| id != &chat.user)
            .cloned()
            .collect();
        if readers.is_empty() {
            return None;
        }
        readers.sort_by_key(|(_, time)| std::cmp::Reverse(*time));
        let t = cx.theme().colors;
        Some(
            row()
                .id("read-receipts")
                .debug_selector(|| "read-receipts".into())
                .tab_index(0)
                .gap_1()
                .flex_none()
                .px_1()
                .rounded_md()
                .cursor_pointer()
                .focus(move |s| s.bg(t.accent))
                .hover(move |s| s.bg(t.accent))
                .child(icon("eye", 13., t.muted_foreground))
                .child(label(readers.len().to_string(), 11., t.muted_foreground))
                .tooltip(|w, cx| Tooltip::new("查看已读成员和时间").build(w, cx))
                .on_click(move |_, w, cx| {
                    if w.has_active_dialog(cx) {
                        return;
                    }
                    let readers = readers.clone();
                    w.open_dialog(cx, move |dialog, w, cx| {
                        let t = cx.theme().colors;
                        let items = readers.iter().map(|(id, time)| {
                            let text = time.and_then(timeline::time).map_or_else(
                                || "时间未知".to_owned(),
                                |at| at.format("%Y/%m/%d %H:%M:%S").to_string(),
                            );
                            col()
                                .flex_none()
                                .gap_1()
                                .py_2()
                                .border_b_1()
                                .border_color(t.border)
                                .child(label(id.clone(), 14., t.foreground))
                                .child(label(text, 12., t.muted_foreground))
                        });
                        dialog
                            .title(format!("已读 · {} 人", readers.len()))
                            .w(px(425.))
                            .child(
                                col()
                                    .id("readers")
                                    .debug_selector(|| format!("readers-{}", readers.len()))
                                    .max_h(w.viewport_size().height * 0.55)
                                    .overflow_y_scroll()
                                    .children(items),
                            )
                    });
                }),
        )
    }
}

pub(super) fn group_events(lines: Vec<Line>) -> Vec<Line> {
    if !lines.iter().any(|line| !line.notices.is_empty()) {
        return lines;
    }
    let mut output: Vec<Line> = Vec::with_capacity(lines.len());
    for mut line in lines {
        if !line.notices.is_empty()
            && let Some(last) = output.last_mut()
            && !last.notices.is_empty()
            && timeline::time(last.timestamp).map(|t| t.date_naive())
                == timeline::time(line.timestamp).map(|t| t.date_naive())
        {
            last.notices.append(&mut line.notices);
            last.event = line.event;
            last.timestamp = line.timestamp;
            continue;
        }
        output.push(line);
    }
    output
}

pub(super) fn event_group(line: &Line, cx: &App) -> Div {
    let entries = line.notices.clone();
    let t = cx.theme().colors;
    let text = if entries.len() == 1 {
        super::actions::excerpt(&entries[0].1)
    } else {
        format!("{} 条房间变更", entries.len())
    };
    row().w_full().px_5().py_1().justify_center().child(
        label(text, 12., t.muted_foreground)
            .id("room-notices")
            .debug_selector(|| "room-notices".into())
            .max_w_full()
            .rounded_md()
            .px_2()
            .py_1()
            .truncate()
            .tab_index(0)
            .cursor_pointer()
            .hover(move |s| s.bg(t.list_hover))
            .focus(move |s| s.bg(t.accent))
            .on_click(move |_, w, cx| {
                let entries = entries.clone();
                w.open_dialog(cx, move |d, w, cx| {
                    let t = cx.theme().colors;
                    d.title("房间变更").w(px(460.)).child(
                        col()
                            .id("notice-list")
                            .debug_selector(|| format!("notice-list-{}", entries.len()))
                            .overflow_y_scroll()
                            .max_h(w.viewport_size().height * 0.55)
                            .children(entries.iter().map(|(ts, body)| {
                                col()
                                    .flex_none()
                                    .py_2()
                                    .gap_1()
                                    .child(label(
                                        timeline::time(*ts).map_or_else(String::new, |at| {
                                            at.format("%Y/%m/%d %H:%M:%S").to_string()
                                        }),
                                        12.,
                                        t.muted_foreground,
                                    ))
                                    .child(label(body.clone(), 14., t.foreground))
                            })),
                    )
                });
            }),
    )
}
