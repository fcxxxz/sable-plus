use super::*;
use sable_plus_native::room_settings::{Action, Details, History, Join};

impl Desktop {
    pub(super) fn room_settings(&self, w: &mut Window, cx: &mut Context<Self>) {
        if w.has_active_dialog(cx) {
            return;
        }
        let Screen::Chat(chat) = &self.screen else {
            return;
        };
        let Some(active) = &chat.selected else { return };
        let Some(room) = chat.rooms.iter().find(|r| r.id == active.id) else {
            return;
        };
        let view = cx.new(|cx| {
            let mut editor = Editor {
                room: room.id.clone(),
                tx: self.tx.clone(),
                details: None,
                mode: Mode::View,
                locked: chat.locked,
                busy: false,
                error: None,
            };
            editor.send(Action::Load, w, cx);
            editor
        });
        w.open_dialog(cx, move |dialog, w, cx| {
            let editor = view.read(cx);
            let allow_close = !editor.busy || matches!(editor.mode, Mode::View);
            dialog
                .title("房间设置")
                .w(px(488.).min(w.viewport_size().width - px(36.)))
                .close_button(allow_close)
                .keyboard(allow_close)
                .overlay_closable(allow_close)
                .child(view.clone())
        });
    }
}

enum Mode {
    View,
    Input {
        topic: bool,
        input: Entity<InputState>,
    },
    Confirm(Action),
}

struct Editor {
    room: String,
    tx: Sender<Command>,
    details: Option<Details>,
    mode: Mode,
    locked: bool,
    busy: bool,
    error: Option<String>,
}

fn join_label(value: Join) -> &'static str {
    match value {
        Join::Public => "公开加入",
        Join::Invite => "仅邀请",
        Join::Knock => "申请加入",
        Join::Restricted => "空间成员",
        Join::KnockRestricted => "空间成员或申请加入",
        Join::Private => "私密",
        Join::Unknown => "未知",
    }
}

fn history_label(value: History) -> &'static str {
    match value {
        History::Shared => "允许成员查看之前的历史",
        History::Invited => "受邀之后",
        History::Joined => "加入之后",
        History::WorldReadable => "任何人均可查看",
    }
}

impl Editor {
    fn send(&mut self, action: Action, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.error = None;
        let (reply, receiver) = tokio::sync::oneshot::channel();
        if self
            .tx
            .try_send(Command::RoomSettings {
                room: self.room.clone(),
                action,
                reply,
            })
            .is_err()
        {
            self.error = Some("当前无法连接服务，请重试。".into());
            cx.notify();
            return;
        }
        self.busy = true;
        cx.spawn_in(w, async move |view, cx| {
            let result = receiver
                .await
                .unwrap_or_else(|_| Err("会话已切换，请重新选择房间".into()));
            let _ = view.update_in(cx, |this, w, cx| {
                this.busy = false;
                match result {
                    Ok(details) => {
                        this.details = Some(details);
                        this.mode = Mode::View;
                    }
                    Err(error) => this.error = Some(error),
                }
                cx.notify();
                w.refresh();
            });
        })
        .detach();
        cx.notify();
        w.refresh();
    }

    fn confirm_button(
        &self,
        id: &'static str,
        text: &'static str,
        action: Action,
        cx: &Context<Self>,
    ) -> Button {
        Button::new(id)
            .debug_selector(|| id.into())
            .small()
            .label(text)
            .disabled(
                self.busy
                    || self.locked
                    || self.details.as_ref().is_none_or(|d| !action.allowed(d)),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.mode = Mode::Confirm(action.clone());
                this.error = None;
                cx.notify();
            }))
    }

    fn property(&self, topic: bool, d: &Details, cx: &Context<Self>) -> Div {
        let (value, can_edit, label_text, id) = if topic {
            (&d.topic, d.can_edit_topic, "主题", "edit-topic")
        } else {
            (&d.name, d.can_rename, "房间名称", "edit-name")
        };
        let text = value.clone();
        row()
            .gap_2()
            .w_full()
            .flex_none()
            .child(
                col()
                    .min_w_0()
                    .flex_1()
                    .gap_1()
                    .child(label(label_text, 12., cx.theme().muted_foreground))
                    .child(
                        label(
                            if text.is_empty() {
                                "未设置".to_owned()
                            } else {
                                text.clone()
                            },
                            14.,
                            cx.theme().foreground,
                        )
                        .line_clamp(3),
                    ),
            )
            .when(can_edit && !self.locked, |s| {
                s.child(
                    tool(id, "edit", "编辑")
                        .debug_selector(|| id.into())
                        .small()
                        .disabled(self.busy)
                        .on_click(cx.listener(move |this, _, w, cx| {
                            let input = cx.new(|cx| {
                                InputState::new(w, cx)
                                    .multi_line(topic)
                                    .default_value(text.clone())
                            });
                            input.update(cx, |s, cx| s.focus(w, cx));
                            this.mode = Mode::Input { topic, input };
                            this.error = None;
                            cx.notify();
                        })),
                )
            })
    }

    fn overview(&self, cx: &mut Context<Self>) -> Div {
        let id = self.room.clone();
        let t = cx.theme().colors;
        let body = col().gap_3().w_full().flex_none().child(
            row()
                .gap_2()
                .child(
                    label(id.clone(), 12., t.muted_foreground)
                        .flex_1()
                        .min_w_0()
                        .truncate(),
                )
                .child(
                    tool("copy-current-room", "copy", "复制房间 ID")
                        .small()
                        .on_click(move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(id.clone()))
                        }),
                )
                .child(
                    tool("refresh-room", "refresh", "刷新房间信息")
                        .small()
                        .loading(self.busy)
                        .on_click(cx.listener(|this, _, w, cx| this.send(Action::Load, w, cx))),
                ),
        );
        let Some(d) = &self.details else { return body };
        let encryption = match d.encrypted {
            Some(true) => "已启用端到端加密",
            Some(false) => "未加密",
            None => "加密状态未知，请刷新",
        };
        body.child(self.property(false, d, cx))
            .child(self.property(true, d, cx))
            .child(
                row()
                    .gap_2()
                    .bg(t.muted)
                    .rounded_lg()
                    .p_2()
                    .child(icon(
                        if d.encrypted == Some(true) {
                            "lock"
                        } else if d.encrypted == Some(false) {
                            "unlock"
                        } else {
                            "error"
                        },
                        16.,
                        t.muted_foreground,
                    ))
                    .child(
                        label(encryption, 13., t.foreground)
                            .flex_1()
                            .debug_selector(|| format!("encryption-{:?}", d.encrypted)),
                    )
                    .when(Action::Encrypt.allowed(d), |s| {
                        s.child(self.confirm_button(
                            "room-encrypt",
                            "开启加密",
                            Action::Encrypt,
                            cx,
                        ))
                    }),
            )
            .when(d.encryption_disabled, |s| {
                s.child(label("服务器策略已禁用新增加密", 12., t.muted_foreground))
            })
            .child(label(
                format!("加入方式 · {}", join_label(d.rule)),
                13.,
                t.foreground,
            ))
            .when(d.can_change_join, |s| {
                s.child(
                    row().gap_2().flex_wrap().children(
                        [
                            ("join-invite", Join::Invite),
                            ("join-knock", Join::Knock),
                            ("join-public", Join::Public),
                        ]
                        .into_iter()
                        .filter(|(_, v)| *v != d.rule && Action::JoinRule(*v).allowed(d))
                        .map(|(id, v)| {
                            self.confirm_button(id, join_label(v), Action::JoinRule(v), cx)
                        }),
                    ),
                )
            })
            .child(label(
                format!("历史可见范围 · {}", d.history.map_or("未知", history_label)),
                13.,
                t.foreground,
            ))
            .when(d.can_change_history, |s| {
                s.child(
                    row().gap_2().flex_wrap().children(
                        [
                            ("history-joined", History::Joined),
                            ("history-invited", History::Invited),
                            ("history-shared", History::Shared),
                            ("history-public", History::WorldReadable),
                        ]
                        .into_iter()
                        .filter(|(_, v)| Some(*v) != d.history)
                        .map(|(id, v)| {
                            self.confirm_button(id, history_label(v), Action::Visibility(v), cx)
                        }),
                    ),
                )
            })
            .child(
                row()
                    .gap_2()
                    .justify_between()
                    .child(label("个人会话分类", 13., t.muted_foreground))
                    .child(self.confirm_button(
                        "mark-direct",
                        if d.direct {
                            "取消私聊标记"
                        } else {
                            "标为私聊"
                        },
                        Action::Direct(!d.direct),
                        cx,
                    )),
            )
    }

    fn save(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let action = match &self.mode {
            Mode::Confirm(action) => action.clone(),
            Mode::Input { topic, input } => {
                let text = input.read(cx).value().to_string();
                if *topic {
                    Action::Topic(text)
                } else {
                    Action::Name(text)
                }
            }
            Mode::View => return,
        };
        self.send(action, w, cx);
    }

    fn edit(&self, cx: &mut Context<Self>) -> Div {
        let mut content = col().flex_none().gap_3().w_full();
        let mut irreversible = false;
        let message = match &self.mode {
            Mode::Input { topic, input } => {
                content = content.child(Input::new(input).disabled(self.busy));
                if *topic {
                    "保存新的房间主题？留空会清除主题。".into()
                } else {
                    "保存新的房间名称？".into()
                }
            }
            Mode::Confirm(action) => match action {
                Action::Encrypt => {
                    irreversible = true;
                    "开启端到端加密后无法关闭。旧消息不会自动加密，部分桥接服务或机器人可能无法继续工作。".into()
                }
                Action::JoinRule(value) => {
                    format!("将房间的加入方式改为「{}」？", join_label(*value))
                }
                Action::Visibility(value) => {
                    format!("将全房间的历史可见范围改为「{}」？", history_label(*value))
                }
                Action::Direct(true) => {
                    "把此会话标为私聊？只影响你的会话分类，不会限制其他人加入。".into()
                }
                Action::Direct(false) => "取消此会话的私聊标记？".into(),
                _ => return content,
            },
            Mode::View => return self.overview(cx),
        };
        content
            .child(label(
                message,
                14.,
                if irreversible {
                    cx.theme().danger
                } else {
                    cx.theme().foreground
                },
            ))
            .child(
                row()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("cancel-room-change")
                            .debug_selector(|| "cancel-room-change".into())
                            .label("取消")
                            .disabled(self.busy)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.mode = Mode::View;
                                this.error = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("apply-room-change")
                            .debug_selector(|| "apply-room-change".into())
                            .loading(self.busy)
                            .label(if irreversible {
                                "确认开启加密"
                            } else {
                                "确认保存"
                            })
                            .when(irreversible, |s| s.danger())
                            .when(!irreversible, |s| s.primary())
                            .on_click(cx.listener(|this, _, w, cx| this.save(w, cx))),
                    ),
            )
    }
}

impl Render for Editor {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        col()
            .id("room-settings-body")
            .w_full()
            .gap_3()
            .max_h(w.viewport_size().height * 0.65)
            .overflow_y_scroll()
            .on_action(|_: &gpui_component::input::Enter, _, cx| cx.stop_propagation())
            .when_some(self.error.clone(), |s, e| {
                s.child(label(e, 13., cx.theme().danger))
            })
            .child(self.edit(cx))
    }
}
