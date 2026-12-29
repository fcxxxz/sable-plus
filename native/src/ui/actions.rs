use super::draft::Edit;
use super::menu::{MessageMenu, Operation};
use super::timeline::Conversation;
use super::*;
use sable_plus_native::bridge::{Quote, Version};

pub(super) fn excerpt(text: &str) -> String {
    text.trim()
        .chars()
        .take(160)
        .collect::<String>()
        .replace(['\n', '\r', '\t'], " ")
}

impl Conversation {
    pub(super) fn prompt(
        &self,
        sending: bool,
        issue: Option<&'static str>,
        cx: &mut Context<Desktop>,
    ) -> Option<Div> {
        let (glyph, title, text, cancel, target) = if let Some(edit) = &self.mode.edit {
            (
                "edit",
                "编辑消息".to_owned(),
                excerpt(&edit.preview),
                "取消编辑",
                &edit.event,
            )
        } else {
            let quote = self.mode.reply.as_ref()?;
            (
                "reply",
                format!("回复 {}", quote.name),
                excerpt(&quote.body),
                "取消回复",
                &quote.event,
            )
        };
        let t = cx.theme().colors;
        let room = self.id.clone();
        let event = target.clone();
        Some(
            row()
                .flex_none()
                .mx_2()
                .mt_2()
                .px_2()
                .py_1()
                .rounded_md()
                .gap_2()
                .bg(t.muted)
                .child(icon(glyph, 15., t.link))
                .child(label(title, 13., t.link).max_w(relative(0.4)).truncate())
                .child(
                    label(
                        issue.map_or(text, str::to_owned),
                        13.,
                        if issue.is_some() {
                            t.danger
                        } else {
                            t.muted_foreground
                        },
                    )
                    .flex_1()
                    .min_w_0()
                    .truncate(),
                )
                .when(self.mode.edit.is_some() && issue.is_some(), |s| {
                    s.child(
                        tool("locate-original", "search", "定位原消息")
                            .small()
                            .on_click(cx.listener(move |this, _, w, cx| {
                                this.navigate(&room, Some(event.clone()), w, cx)
                            })),
                    )
                })
                .child(
                    tool("cancel-compose-mode", "close", format!("{cancel}  Esc"))
                        .small()
                        .disabled(sending)
                        .on_click(cx.listener(|this, _, w, cx| this.cancel_mode(w, cx))),
                ),
        )
    }

    pub(super) fn selection_bar(&self, chat: &Workspace, cx: &mut Context<Desktop>) -> Div {
        let t = cx.theme().colors;
        let forwarding = chat.forwarding == Some(self.compose.entity_id());
        row()
            .flex_none()
            .gap_3()
            .px_4()
            .py_3()
            .border_t_1()
            .border_color(t.border)
            .child(
                label(
                    format!("已选 {} 条消息", self.selection.len()),
                    14.,
                    t.foreground,
                )
                .flex_1(),
            )
            .child(
                Button::new("cancel-selection")
                    .ghost()
                    .disabled(forwarding)
                    .label("取消")
                    .on_click(cx.listener(|this, _, w, cx| this.cancel_mode(w, cx))),
            )
            .child(
                Button::new("forward-selection")
                    .primary()
                    .label("转发")
                    .icon(Icon::default().path("forward"))
                    .loading(forwarding)
                    .disabled(
                        !forwarding && (chat.busy() || chat.locked || chat.forwarding.is_some()),
                    )
                    .on_click(cx.listener(|this, _, w, cx| {
                        let Screen::Chat(chat) = &this.screen else {
                            return;
                        };
                        let Some(selected) = &chat.selected else {
                            return;
                        };
                        // Forward in timeline order, independent of click order.
                        let events = selected
                            .lines
                            .iter()
                            .filter_map(|line| line.event.as_ref())
                            .filter(|event| selected.selection.contains(*event))
                            .cloned()
                            .collect();
                        this.show_forward(events, w, cx);
                    })),
            )
    }
}

impl Desktop {
    pub(super) fn cancel_mode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Screen::Chat(chat) = &mut self.screen else {
            return;
        };
        let Some(selected) = &mut chat.selected else {
            return;
        };
        if !selected.selection.is_empty() {
            if chat.forwarding == Some(selected.compose.entity_id()) {
                return;
            }
            selected.selection.clear();
        } else if chat.sending.as_ref() != Some(&selected.id) && selected.mode.active() {
            if let Some(draft) = selected.mode.cancel() {
                selected.compose =
                    Conversation::editor(draft, selected.context.is_none(), window, cx);
            }
        } else {
            return;
        }
        if selected.context.is_none() || selected.mode.edit.is_some() {
            selected.compose.update(cx, |s, cx| s.focus(window, cx));
        } else {
            chat.focus.focus(window);
        }
        cx.notify();
    }
}

impl Desktop {
    pub(super) fn perform(
        &mut self,
        target: &MessageMenu,
        action: Operation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Screen::Chat(chat) = &mut self.screen else {
            return;
        };
        let Some(active) = chat
            .selected
            .as_ref()
            .filter(|s| s.compose.entity_id() == target.editor)
        else {
            return;
        };
        let Some(index) = active.lines.iter().position(|l| l.id == target.id) else {
            return;
        };
        if !action.allowed(&active.lines[index], chat, active) {
            return;
        }
        let active = chat.selected.as_mut().unwrap();
        let line = &active.lines[index];
        let room = active.id.clone();
        let event = line.event.clone();
        match action {
            Operation::Copy | Operation::Link => {
                let text = if action == Operation::Copy {
                    &line.body
                } else {
                    line.link.as_ref().unwrap()
                };
                cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
            }
            Operation::Reply => {
                active.mode.reply = Some(Quote {
                    event: event.unwrap(),
                    name: line.name.clone(),
                    body: excerpt(&line.body),
                });
                if active.context.is_some() {
                    self.select(&room, window, cx);
                } else {
                    active.compose.update(cx, |s, cx| s.focus(window, cx));
                }
            }
            Operation::Edit => {
                let Some(source) = line.edit_source() else {
                    self.issue = Some((
                        "edit",
                        "这条消息包含编辑器无法保留的格式，原消息已保留。".into(),
                    ));
                    cx.notify();
                    return;
                };
                active.mode.edit = Some(Edit {
                    event: event.unwrap(),
                    revision: line.revision.clone(),
                    preview: line.body.clone(),
                    original: source.clone(),
                    draft: active.compose.read(cx).value().to_string(),
                });
                // Separate undo histories prevent an undo from pasting a private
                // draft into an edit of an already-sent message.
                active.compose = Conversation::editor(source, true, window, cx);
            }
            Operation::Select => {
                let event = event.unwrap();
                if !active.selection.remove(&event) {
                    active.selection.insert(event);
                }
                chat.focus.focus(window);
            }
            Operation::Bookmark | Operation::Pin => {
                self.check_saved(room, event.unwrap(), action == Operation::Pin, window, cx)
            }
            Operation::Forward => self.show_forward(vec![event.unwrap()], window, cx),
            Operation::History => {
                let event = event.unwrap();
                if active.history_request.is_some() {
                    return;
                }
                active.history_request = Some(event.clone());
                self.command(Command::History { room, event }, window, cx);
            }
            Operation::Retry => {
                let transaction = line.transaction.clone().unwrap();
                self.command(Command::RetrySend { room, transaction }, window, cx);
            }
            Operation::Redact | Operation::Discard => {
                let body = line.body.clone();
                self.confirm_removal(target, action, body, window, cx);
            }
        }
        cx.notify();
    }

    fn confirm_removal(
        &self,
        target: &MessageMenu,
        action: Operation,
        body: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let discard = action == Operation::Discard;
        let (title, ok) = if discard {
            ("丢弃这条未发送的消息？", "丢弃")
        } else {
            ("撤回这条消息？", "撤回")
        };
        let reason = (!discard)
            .then(|| cx.new(|cx| InputState::new(window, cx).placeholder("撤回原因（可选）")));
        let body: SharedString = body.into();
        let preview = excerpt(&body);
        let view = cx.weak_entity();
        let editor = target.editor;
        let id = target.id.clone();
        window.open_dialog(cx, move |dialog, _, cx| {
            let view = view.clone();
            let id = id.clone();
            let body = body.clone();
            let reason = reason.clone();
            dialog
                .confirm()
                .title(title)
                .child(
                    col()
                        .gap_3()
                        .child(label(preview.clone(), 14., cx.theme().muted_foreground).truncate())
                        .when_some(reason.as_ref(), |s, reason| s.child(Input::new(reason))),
                )
                .button_props(
                    DialogButtonProps::default()
                        .ok_text(ok)
                        .cancel_text("取消")
                        .ok_variant(ButtonVariant::Danger),
                )
                .on_ok(move |_, w, cx| {
                    let _ = view.update(cx, |this, cx| {
                        let Screen::Chat(chat) = &this.screen else {
                            return;
                        };
                        let active = chat
                            .selected
                            .as_ref()
                            .filter(|s| s.compose.entity_id() == editor);
                        let Some((active, line)) = active.and_then(|s| {
                            s.lines
                                .iter()
                                .find(|l| {
                                    l.id == id
                                        && l.body.as_str() == body.as_ref()
                                        && action.allowed(l, chat, s)
                                })
                                .map(|line| (s, line))
                        }) else {
                            this.issue = Some(("redact", "消息状态已变化，操作已取消。".into()));
                            cx.notify();
                            return;
                        };
                        let room = active.id.clone();
                        let command = if discard {
                            Command::Discard {
                                room,
                                transaction: line.transaction.clone().unwrap(),
                            }
                        } else {
                            let reason = reason
                                .as_ref()
                                .map(|s| s.read(cx).value().trim().to_owned())
                                .filter(|s| !s.is_empty());
                            Command::Redact {
                                room,
                                event: line.event.clone().unwrap(),
                                reason,
                            }
                        };
                        this.command(command, w, cx);
                    });
                    true
                })
        });
    }

    pub(super) fn show_versions(
        &mut self,
        room: &str,
        event: &str,
        versions: Vec<Version>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Screen::Chat(chat) = &mut self.screen else {
            return;
        };
        let Some(active) = chat
            .selected
            .as_mut()
            .filter(|s| s.id == room && s.history_request.as_deref() == Some(event))
        else {
            return;
        };
        active.history_request = None;
        if window.has_active_dialog(cx)
            || !active
                .lines
                .iter()
                .any(|l| l.event.as_deref() == Some(event) && !l.removed)
        {
            return;
        }
        let history = rich::History::default();
        window.open_dialog(cx, move |dialog, window, cx| {
            let t = cx.theme().colors;
            let list = col()
                .id("edit-history")
                .overflow_y_scroll()
                .max_h((window.viewport_size().height * 0.53).min(px(460.)))
                .when(versions.is_empty(), |s| {
                    s.child(label("暂无编辑记录", 14., t.muted_foreground))
                })
                .children(versions.iter().enumerate().map(|(index, version)| {
                    let stamp = timeline::time(version.timestamp)
                        .map(|d| d.format("%Y/%m/%d %H:%M:%S").to_string())
                        .unwrap_or_default();
                    col()
                        .w_full()
                        .flex_none()
                        .gap_1()
                        .py_2()
                        .border_t_1()
                        .border_color(t.border)
                        .child(
                            row()
                                .gap_2()
                                .child(label(stamp, 12., t.muted_foreground))
                                .when(index == 0, |s| s.child(label("原文", 12., t.link)))
                                .when(index > 0 && index + 1 == versions.len(), |s| {
                                    s.child(label("当前", 12., t.link))
                                }),
                        )
                        .child(
                            div()
                                .id(("version", index))
                                .w_full()
                                .child(history.render(index, version, window, cx)),
                        )
                }));
            dialog.title("编辑记录").w(px(470.)).child(list)
        });
    }
}

impl Conversation {
    pub(super) fn reply_preview(
        &self,
        quote: &Quote,
        interactive: bool,
        cx: &mut Context<Desktop>,
    ) -> Stateful<Div> {
        let t = cx.theme().colors;
        let room = self.id.clone();
        let event = quote.event.clone();
        let body = excerpt(&quote.body);
        col()
            .id("reply-preview")
            .w_full()
            .flex_none()
            .pl_2()
            .pr_1()
            .py_1()
            .mb_1()
            .border_l_2()
            .border_color(t.ring)
            .rounded_r_md()
            .bg(t.background.opacity(0.52))
            .when(!quote.name.is_empty(), |s| {
                s.child(
                    label(quote.name.clone(), 12., t.link)
                        .font_weight(FontWeight::MEDIUM)
                        .truncate(),
                )
            })
            .child(
                label(
                    if body.is_empty() {
                        "查看原消息".to_owned()
                    } else {
                        body
                    },
                    13.,
                    t.foreground,
                )
                .truncate(),
            )
            .when(interactive, |s| {
                s.cursor_pointer()
                    .hover(move |s| s.bg(t.background.opacity(0.8)))
                    .tooltip(|w, cx| Tooltip::new("跳转到原消息").build(w, cx))
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.navigate(&room, Some(event.clone()), w, cx)
                    }))
            })
    }
}
