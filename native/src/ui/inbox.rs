use super::*;
use gpui_component::notification::Notification;
use sable_plus_native::inbox::{Change, Entry, InboxFilter, Kind, Page, Request, Response, Tab};
use tokio::sync::oneshot;

pub(super) struct Inbox {
    tab: Tab,
    page: Page,
    pub invites: Vec<Entry>,
    pub changing: bool,
    pub changed: bool,
    generation: u64,
    pending: bool,
    error: Option<String>,
    scroll: ScrollHandle,
}

impl Default for Inbox {
    fn default() -> Self {
        Self {
            tab: Tab::Notifications(InboxFilter::All),
            page: Page::default(),
            invites: vec![],
            changing: false,
            changed: false,
            generation: 0,
            pending: false,
            error: None,
            scroll: ScrollHandle::new(),
        }
    }
}

async fn call(tx: &Sender<Command>, request: Request) -> Result<Response, String> {
    let (reply, wait) = oneshot::channel();
    tx.try_send(Command::Inbox { request, reply })
        .map_err(|_| "会话忙，请重试".to_string())?;
    wait.await.map_err(|_| "当前会话已结束".to_string())?
}

impl Desktop {
    fn inbox_load(&mut self, tab: Tab, more: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Screen::Chat(chat) = &mut self.screen else {
            return;
        };
        if chat.stopped || chat.signing_out {
            return;
        }
        let room = chat.selected.as_ref().map(|t| t.id.clone());
        if tab == Tab::Pins && room.is_none() {
            return;
        }
        chat.drawer.show(Panel::Inbox);
        let inbox = &mut chat.inbox;
        if more && (tab != inbox.tab || inbox.pending || !inbox.page.more) {
            return;
        }
        let before = if more {
            inbox.page.items.last().map(|e| e.stamp)
        } else {
            None
        };
        inbox.generation = inbox.generation.wrapping_add(1);
        let generation = inbox.generation;
        if tab != inbox.tab || !more {
            inbox.page = Page::default();
            inbox.scroll = ScrollHandle::new();
        }
        inbox.tab = tab;
        inbox.error = None;
        inbox.pending = tab != Tab::Invites;
        inbox.changed = false;
        cx.notify();
        if !inbox.pending {
            return;
        }
        let tx = self.tx.clone();
        cx.spawn_in(w, async move |view, cx| {
            let result = call(
                &tx,
                Request::Load {
                    tab,
                    room: room.clone(),
                    before,
                },
            )
            .await;
            let _ = view.update(cx, |this, cx| {
                if !this.tx.same_channel(&tx) {
                    return;
                }
                let Screen::Chat(chat) = &mut this.screen else {
                    return;
                };
                let inbox = &mut chat.inbox;
                if inbox.generation != generation {
                    return;
                }
                inbox.pending = false;
                if tab == Tab::Pins && chat.selected.as_ref().map(|r| &r.id) != room.as_ref() {
                    inbox.page = Page::default();
                    return;
                }
                match result {
                    Ok(Response::Page(mut page)) => {
                        if more {
                            let previous = inbox.page.items.len();
                            inbox.page.items.append(&mut page.items);
                            inbox.page.more = page.more && inbox.page.items.len() > previous;
                        } else {
                            inbox.page = page;
                        }
                    }
                    Err(error) => inbox.error = Some(error),
                    _ => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn check_saved(
        &mut self,
        room: String,
        event: String,
        pin: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Screen::Chat(chat) = &mut self.screen else {
            return;
        };
        if chat.busy() {
            return;
        }
        let Some(selected) = &chat.selected else {
            return;
        };
        let editor = selected.compose.entity_id();
        chat.inbox.changing = true;
        let tx = self.tx.clone();
        cx.spawn_in(w, async move |view, cx| {
            let result = call(
                &tx,
                Request::Check {
                    room: room.clone(),
                    event: event.clone(),
                    pin,
                },
            )
            .await;
            let _ = view.update_in(cx, |this, w, cx| {
                if !this.tx.same_channel(&tx) {
                    return;
                }
                let Screen::Chat(chat) = &mut this.screen else {
                    return;
                };
                chat.inbox.changing = false;
                cx.notify();
                if !chat.selected.as_ref().is_some_and(|r| {
                    r.id == room
                        && r.compose.entity_id() == editor
                        && r.lines
                            .iter()
                            .any(|l| l.event.as_ref() == Some(&event) && !l.removed)
                }) {
                    return;
                }
                match result {
                    Ok(Response::Confirm(change)) => this.confirm_inbox(change, w, cx),
                    Err(message) => this.issue = Some(("inbox", message)),
                    _ => {}
                }
            });
        })
        .detach();
    }

    fn confirm_inbox(&self, change: Change, w: &mut Window, cx: &mut Context<Self>) {
        let Screen::Chat(chat) = &self.screen else {
            return;
        };
        if w.has_active_dialog(cx)
            || chat.inbox.changing
            || chat.signing_out
            || chat.stopped
            || chat.locked
        {
            return;
        }
        let (room, who, title_text, detail) = match &change {
            Change::Bookmark { room, value, .. } => (
                room,
                None,
                if *value {
                    "添加收藏"
                } else {
                    "移除收藏"
                },
                "这项更改只影响你自己的收藏。",
            ),
            Change::Pin { room, value, .. } => (
                room,
                None,
                if *value {
                    "置顶消息"
                } else {
                    "取消置顶"
                },
                "房间成员都能看到置顶列表的变化。",
            ),
            Change::Invite { room, accept } => (
                room,
                None,
                if *accept {
                    "接受邀请"
                } else {
                    "拒绝邀请"
                },
                "请核对房间地址。",
            ),
            Change::Knock { room, user, accept } => (
                room,
                Some(user),
                if *accept {
                    "同意入群申请"
                } else {
                    "拒绝入群申请"
                },
                "请核对申请人和房间地址。",
            ),
        };
        let mut info = chat
            .rooms
            .iter()
            .find(|r| &r.id == room)
            .map_or_else(|| room.clone(), |r| format!("{}\n{}", r.name, r.id));
        if let Some(user) = who {
            info.push_str(&format!("\n{user}"));
        }
        let tx = self.tx.clone();
        let desktop = cx.weak_entity();
        w.open_dialog(cx, move |dialog, _, cx| {
            let view = desktop.clone();
            let action = change.clone();
            let tx = tx.clone();
            dialog.title(title_text).w(px(435.)).child(
                col()
                    .gap_3()
                    .child(label(info.clone(), 14., cx.theme().foreground))
                    .child(label(detail, 13., cx.theme().muted_foreground))
                    .child(
                        row()
                            .gap_2()
                            .justify_end()
                            .child(
                                Button::new("cancel-inbox")
                                    .debug_selector(|| "cancel-inbox".into())
                                    .label("取消")
                                    .on_click(|_, w, cx| w.close_dialog(cx)),
                            )
                            .child(
                                Button::new("confirm-inbox")
                                    .debug_selector(|| "confirm-inbox".into())
                                    .primary()
                                    .label(title_text)
                                    .on_click(move |_, w, cx| {
                                        w.close_dialog(cx);
                                        let _ = view.update(cx, |this, cx| {
                                            if this.tx.same_channel(&tx) {
                                                this.change_inbox(action.clone(), w, cx)
                                            }
                                        });
                                    }),
                            ),
                    ),
            )
        });
    }

    fn change_inbox(&mut self, change: Change, w: &mut Window, cx: &mut Context<Self>) {
        let Screen::Chat(chat) = &mut self.screen else {
            return;
        };
        if chat.inbox.changing || chat.signing_out || chat.stopped || chat.locked {
            return;
        }
        chat.inbox.changing = true;
        let tx = self.tx.clone();
        cx.notify();
        cx.spawn_in(w, async move |view, cx| {
            let result = call(&tx, Request::Change(change.clone())).await;
            let _ = view.update_in(cx, |this, w, cx| {
                if !this.tx.same_channel(&tx) {
                    return;
                }
                let Screen::Chat(chat) = &mut this.screen else {
                    return;
                };
                chat.inbox.changing = false;
                cx.notify();
                match result {
                    Err(error) => this.issue = Some(("inbox", error)),
                    Ok(Response::Updated) => {
                        if let Change::Invite { room, .. } = &change {
                            chat.inbox.invites.retain(|i| &i.room != room);
                        }
                        if matches!(change, Change::Invite { .. } | Change::Knock { .. }) {
                            w.push_notification(Notification::success("已处理"), cx);
                        } else {
                            w.push_notification(Notification::success("已更新"), cx);
                        }
                        if chat.drawer.active == Some(Panel::Inbox) {
                            let tab = chat.inbox.tab;
                            this.inbox_load(tab, false, w, cx);
                        }
                    }
                    _ => {}
                }
            });
        })
        .detach();
    }
}

impl Inbox {
    pub fn pins(&self) -> bool {
        self.tab == Tab::Pins
    }
    pub fn button(&self, cx: &Context<Desktop>) -> Button {
        let label = if self.invites.is_empty() {
            "收件箱和收藏".into()
        } else {
            format!("收件箱 · {} 个邀请", self.invites.len())
        };
        let tab = if !self.invites.is_empty() {
            Tab::Invites
        } else {
            self.tab
        };
        tool("inbox", "inbox", label)
            .debug_selector(|| "inbox".into())
            .when(!self.invites.is_empty(), |s| s.text_color(cx.theme().link))
            .on_click(cx.listener(move |this, _, w, cx| {
                let Screen::Chat(chat) = &this.screen else {
                    return;
                };
                if chat.drawer.active == Some(Panel::Inbox) {
                    this.close_drawer(w, cx);
                } else {
                    let tab = if tab == Tab::Pins && chat.selected.is_none() {
                        Tab::Notifications(InboxFilter::All)
                    } else {
                        tab
                    };
                    this.inbox_load(tab, false, w, cx);
                }
            }))
    }

    fn entry(
        &self,
        i: usize,
        entry: &Entry,
        chat: &Workspace,
        cx: &Context<Desktop>,
    ) -> Stateful<Div> {
        let t = cx.theme().colors;
        let room = entry.room.clone();
        let name = chat
            .rooms
            .iter()
            .find(|r| r.id == room)
            .map_or_else(|| room.clone(), |r| r.name.clone());
        let control = |yes: bool, change: Change| {
            Button::new((if yes { "accept" } else { "decline" }, i))
                .debug_selector(|| format!("{}-{i}", if yes { "accept" } else { "decline" }))
                .small()
                .disabled(self.changing || chat.locked)
                .label(if yes { "接受" } else { "拒绝" })
                .when(yes, |s| s.primary())
                .on_click(
                    cx.listener(move |this, _, w, cx| this.confirm_inbox(change.clone(), w, cx)),
                )
        };
        let mut line = col()
            .id(("inbox-item", i))
            .w_full()
            .flex_none()
            .p_3()
            .gap_1p5()
            .border_b_1()
            .border_color(t.border);
        let mut heading = row()
            .gap_2()
            .child(
                title(
                    if entry.title.is_empty() {
                        name.clone()
                    } else {
                        entry.title.clone()
                    },
                    14.,
                    cx,
                )
                .flex_1()
                .min_w_0()
                .truncate(),
            )
            .child(label(
                timeline::room_time(entry.stamp),
                11.,
                t.muted_foreground,
            ));
        match &entry.kind {
            Kind::Event { event, read } => {
                let id = event.clone();
                let target = room.clone();
                if !*read {
                    heading = heading.child(div().size(px(7.)).rounded_full().bg(t.primary));
                }
                let remove = match self.tab {
                    Tab::Bookmarks => Some(Change::Bookmark {
                        room: room.clone(),
                        event: id.clone(),
                        value: false,
                    }),
                    Tab::Pins
                        if chat
                            .selected
                            .as_ref()
                            .is_some_and(|r| r.lines.iter().any(|l| l.can_pin)) =>
                    {
                        Some(Change::Pin {
                            room: room.clone(),
                            event: id.clone(),
                            value: false,
                        })
                    }
                    _ => None,
                };
                line = line
                    .child(
                        col()
                            .id("target")
                            .debug_selector(|| format!("inbox-jump-{i}"))
                            .tab_index(0)
                            .cursor_pointer()
                            .rounded_md()
                            .p_1()
                            .gap_1()
                            .focus(move |s| s.bg(t.accent))
                            .hover(move |s| s.bg(t.list_hover))
                            .child(heading)
                            .when(name != entry.title, |s| {
                                s.child(label(name, 12., t.link).truncate())
                            })
                            .child(
                                label(actions::excerpt(&entry.text), 14., t.foreground)
                                    .line_clamp(3),
                            )
                            .on_click(cx.listener(move |this, _, w, cx| {
                                this.navigate(&target, Some(id.clone()), w, cx)
                            })),
                    )
                    .when_some(remove, |s, change| {
                        s.child(
                            row().justify_end().child(
                                tool(
                                    "remove-saved",
                                    "close",
                                    if self.pins() {
                                        "取消置顶"
                                    } else {
                                        "移除收藏"
                                    },
                                )
                                .small()
                                .disabled(self.changing || chat.locked)
                                .on_click(cx.listener(
                                    move |this, _, w, cx| this.confirm_inbox(change.clone(), w, cx),
                                )),
                            ),
                        )
                    });
            }
            Kind::Invite => {
                line = line
                    .child(heading)
                    .child(label(room.clone(), 12., t.muted_foreground).truncate())
                    .child(
                        row()
                            .justify_end()
                            .gap_2()
                            .child(control(
                                false,
                                Change::Invite {
                                    room: room.clone(),
                                    accept: false,
                                },
                            ))
                            .child(control(true, Change::Invite { room, accept: true })),
                    );
            }
            Kind::Knock {
                user,
                can_accept,
                can_deny,
            } => {
                line = line
                    .child(heading)
                    .child(label(user.clone(), 12., t.muted_foreground).truncate())
                    .child(label(name, 13., t.link).truncate())
                    .child(
                        row()
                            .justify_end()
                            .gap_2()
                            .when(*can_deny, |s| {
                                s.child(control(
                                    false,
                                    Change::Knock {
                                        room: room.clone(),
                                        user: user.clone(),
                                        accept: false,
                                    },
                                ))
                            })
                            .when(*can_accept, |s| {
                                s.child(control(
                                    true,
                                    Change::Knock {
                                        room,
                                        user: user.clone(),
                                        accept: true,
                                    },
                                ))
                            }),
                    );
            }
        }
        line
    }

    pub fn render(&self, chat: &Workspace, cx: &Context<Desktop>) -> Div {
        let t = cx.theme().colors;
        let tab = self.tab;
        let option = |id: &'static str, title: &'static str, item: Tab| {
            Button::new(id)
                .debug_selector(|| id.into())
                .label(title)
                .small()
                .when(tab == item, |s| s.primary())
                .when(tab != item, |s| s.ghost())
                .disabled(self.changing || (item == Tab::Pins && chat.selected.is_none()))
                .on_click(cx.listener(move |this, _, w, cx| this.inbox_load(item, false, w, cx)))
        };
        let entries = if tab == Tab::Invites {
            &self.invites
        } else {
            &self.page.items
        };
        let head = col()
            .p_3()
            .gap_2()
            .flex_none()
            .border_b_1()
            .border_color(t.border)
            .child(
                row()
                    .gap_1()
                    .child(title("收件箱", 17., cx).flex_1())
                    .child(
                        tool("refresh-inbox", "refresh", "刷新")
                            .small()
                            .loading(self.pending)
                            .on_click(cx.listener(move |this, _, w, cx| {
                                this.inbox_load(tab, false, w, cx)
                            })),
                    )
                    .child(
                        tool("close-inbox", "close", "收起面板")
                            .small()
                            .on_click(cx.listener(|this, _, w, cx| this.close_drawer(w, cx))),
                    ),
            )
            .child(
                row()
                    .gap_1()
                    .flex_wrap()
                    .child(option(
                        "notice-list",
                        "通知",
                        Tab::Notifications(InboxFilter::All),
                    ))
                    .child(option("invitations", "邀请", Tab::Invites))
                    .child(option("knocks", "申请", Tab::Knocks))
                    .child(option("bookmarks", "收藏", Tab::Bookmarks))
                    .child(option("pins", "置顶", Tab::Pins)),
            )
            .when(matches!(tab, Tab::Notifications(_)), |s| {
                s.child(
                    row()
                        .gap_1()
                        .flex_wrap()
                        .child(option(
                            "mentions",
                            "提及",
                            Tab::Notifications(InboxFilter::Mentions),
                        ))
                        .child(option(
                            "direct",
                            "私聊",
                            Tab::Notifications(InboxFilter::Direct),
                        ))
                        .child(option(
                            "threads",
                            "讨论串",
                            Tab::Notifications(InboxFilter::Threads),
                        )),
                )
            });
        let more = self.page.more && matches!(tab, Tab::Notifications(_));
        let items = col()
            .flex_1()
            .min_h_0()
            .id("inbox-items")
            .track_scroll(&self.scroll)
            .overflow_y_scroll()
            .when(
                entries.is_empty() && !self.pending && self.error.is_none(),
                |s| {
                    s.child(
                        label(
                            match tab {
                                Tab::Invites => "没有待处理的邀请",
                                Tab::Knocks => "没有待处理的申请",
                                Tab::Pins => "当前房间没有置顶消息",
                                Tab::Bookmarks => "还没有收藏的消息",
                                Tab::Notifications(_) => "暂无通知",
                            },
                            14.,
                            t.muted_foreground,
                        )
                        .p_4(),
                    )
                },
            )
            .children(
                entries
                    .iter()
                    .enumerate()
                    .map(|(i, item)| self.entry(i, item, chat, cx)),
            )
            .when(more, |s| {
                s.child(
                    Button::new("inbox-next")
                        .ghost()
                        .disabled(self.pending)
                        .label("加载更多")
                        .on_click(
                            cx.listener(move |this, _, w, cx| this.inbox_load(tab, true, w, cx)),
                        ),
                )
            });
        col()
            .size_full()
            .bg(t.background)
            .key_context("SableInbox")
            .child(head)
            .when(self.changed && !self.pending, |s| {
                s.child(
                    Button::new("inbox-update")
                        .small()
                        .ghost()
                        .label("内容已更新，点击刷新")
                        .on_click(
                            cx.listener(move |this, _, w, cx| this.inbox_load(tab, false, w, cx)),
                        ),
                )
            })
            .when(self.page.incomplete, |s| {
                s.child(label("部分内容未能加载，请刷新。", 13., t.danger).p_2())
            })
            .when_some(self.error.as_ref(), |s, err| {
                s.child(label(err.clone(), 13., t.danger).p_2())
            })
            .child(items)
    }
}
