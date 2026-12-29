use super::*;
use gpui_component::{checkbox::Checkbox, notification::Notification};
use sable_plus_native::discovery::{
    Address, Create, Directory, Match, Preview, Request, Response, Space,
};
use tokio::sync::oneshot;

impl Workspace {
    pub(super) fn space_button(&self, cx: &Context<Desktop>) -> Option<Button> {
        if self.spaces.is_empty() {
            return None;
        }
        let current = self
            .spaces
            .iter()
            .find(|s| Some(&s.id) == self.space.as_ref());
        let label = current.map_or_else(
            || format!("全部会话 · {} 个空间", self.spaces.len()),
            |space| actions::excerpt(&space.name),
        );
        Some(
            Button::new("spaces")
                .debug_selector(|| "spaces".into())
                .small()
                .label(label)
                .icon(Icon::default().path("down"))
                .on_click(cx.listener(|this, _, w, cx| this.spaces(w, cx))),
        )
    }
}

impl Desktop {
    fn spaces(&self, w: &mut Window, cx: &mut Context<Self>) {
        let Screen::Chat(chat) = &self.screen else {
            return;
        };
        let all = chat.spaces.clone();
        let view = cx.weak_entity();
        w.open_dialog(cx, move |d, w, cx| {
            let target = |index: usize, space: Option<&Space>| {
                let id = space.map(|s| s.id.clone());
                let view = view.clone();
                let text = space.map_or_else(
                    || "全部会话".into(),
                    |s| format!("{} · {} 个子项", s.name, s.children.len()),
                );
                row()
                    .id(("select-space", index))
                    .w_full()
                    .flex_none()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .debug_selector(|| format!("space-{index}"))
                    .cursor_pointer()
                    .tab_index(0)
                    .hover(|s| s.bg(cx.theme().list_hover))
                    .focus(|s| s.bg(cx.theme().accent))
                    .child(label(text, 14., cx.theme().foreground).min_w_0().truncate())
                    .on_click(move |_, w, cx| {
                        w.close_dialog(cx);
                        let _ = view.update(cx, |this, cx| this.filter_space(id.clone(), w, cx));
                    })
            };
            d.title("空间").w(px(420.)).child(
                col()
                    .id("space-list")
                    .max_h(w.viewport_size().height * 0.6)
                    .overflow_y_scroll()
                    .child(target(0, None))
                    .children(all.iter().enumerate().map(|(i, s)| target(i + 1, Some(s)))),
            )
        });
    }

    fn filter_space(&mut self, id: Option<String>, w: &mut Window, cx: &mut Context<Self>) {
        let Screen::Chat(chat) = &mut self.screen else {
            return;
        };
        chat.space = id;
        chat.pending_join = None;
        chat.show_list = true;
        chat.drawer.hide();
        chat.search.update(cx, |s, cx| s.set_value("", w, cx));
        chat.filter(cx);
        cx.notify();
    }

    pub(super) fn open_pending(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Screen::Chat(chat) = &mut self.screen else {
            return;
        };
        let Some((id, event)) = chat.pending_join.clone() else {
            return;
        };
        if chat.spaces.iter().any(|s| s.id == id) {
            self.filter_space(Some(id), w, cx);
        } else if chat.rooms.iter().any(|r| r.id == id) {
            if let Some(space) = chat
                .spaces
                .iter()
                .find(|s| Some(&s.id) == chat.space.as_ref())
                && !space.children.contains(&id)
            {
                chat.space = None;
                chat.filter(cx);
            }
            chat.pending_join = None;
            self.navigate(&id, event, w, cx);
        }
    }

    pub(super) fn explore(&self, address: Option<Address>, w: &mut Window, cx: &mut Context<Self>) {
        let Screen::Chat(chat) = &self.screen else {
            return;
        };
        if chat.signing_out || chat.stopped || w.has_active_dialog(cx) {
            return;
        }
        let owner = cx.weak_entity();
        let spaces: Vec<_> = chat.spaces.iter().filter(|s| s.manage).cloned().collect();
        let panel = cx.new(|cx: &mut Context<Finder>| {
            let input = |hint: &'static str, cx: &mut Context<Finder>, w: &mut Window| {
                cx.new(|cx| InputState::new(w, cx).placeholder(hint))
            };
            let query = input("房名、房间地址、Matrix 链接或 MXID", cx, w);
            let server = input("目录服务器（留空使用当前服务器）", cx, w);
            for field in [&query, &server] {
                cx.subscribe_in(field, w, |this, _, e: &InputEvent, w, cx| {
                    if this.busy {
                        return;
                    }
                    match e {
                        InputEvent::PressEnter { .. } => this.search(false, w, cx),
                        InputEvent::Change => {
                            this.clear();
                            cx.notify();
                        }
                        _ => {}
                    }
                })
                .detach();
            }
            Finder {
                owner,
                tx: self.tx.clone(),
                query,
                server,
                category: Directory::Rooms,
                mode: Mode::Find,
                busy: false,
                editing: false,
                results: vec![],
                next: None,
                error: None,
                spaces,
                name: input("房间或空间名称", cx, w),
                topic: input("主题（可选）", cx, w),
                alias: input("别名，例如 team（可选）", cx, w),
                version: input("房间版本（默认由服务器指定）", cx, w),
                invites: input("邀请的 MXID，以逗号分隔（可选）", cx, w),
                parent: chat
                    .space
                    .clone()
                    .filter(|id| chat.spaces.iter().any(|s| s.manage && s.id == *id)),
                space: false,
                public: false,
                ask: false,
                encrypted: true,
                federate: true,
            }
        });
        let target = panel.clone();
        w.open_dialog(cx, move |d, w, cx| {
            let locked = target.read(cx).editing;
            d.title("查找或创建会话")
                .w(px(508.).min(w.viewport_size().width - px(36.)))
                .keyboard(!locked)
                .close_button(!locked)
                .overlay_closable(!locked)
                .child(target.clone())
        });
        if let Some(address) = address {
            // The caller is already updating Desktop. Resolve local destinations
            // after GPUI releases that borrow.
            w.defer(cx, move |w, cx| {
                panel.update(cx, |p, cx| p.preview(address, w, cx))
            });
        } else {
            panel
                .read(cx)
                .query
                .clone()
                .update(cx, |s, cx| s.focus(w, cx));
        }
    }
}

enum Mode {
    Find,
    Preview(Box<Preview>),
    Create,
}

struct Finder {
    owner: WeakEntity<Desktop>,
    tx: Sender<Command>,
    query: Entity<InputState>,
    server: Entity<InputState>,
    category: Directory,
    mode: Mode,
    busy: bool,
    editing: bool,
    results: Vec<Match>,
    next: Option<String>,
    error: Option<String>,
    spaces: Vec<Space>,
    name: Entity<InputState>,
    topic: Entity<InputState>,
    alias: Entity<InputState>,
    version: Entity<InputState>,
    invites: Entity<InputState>,
    parent: Option<String>,
    space: bool,
    public: bool,
    ask: bool,
    encrypted: bool,
    federate: bool,
}

impl Finder {
    fn clear(&mut self) {
        self.results.clear();
        self.next = None;
        self.error = None;
    }
    fn search(&mut self, more: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let query = self.query.read(cx).value().trim().to_string();
        if !more
            && (query.starts_with(['@', '#', '!'])
                || query.contains("://")
                || query.starts_with("matrix:"))
        {
            match Address::parse(&query) {
                Ok(target) => self.preview(target, w, cx),
                Err(e) => {
                    self.error = Some(e.to_string());
                    cx.notify();
                }
            }
            return;
        }
        if !more {
            self.clear();
        }
        let cursor = self.next.clone();
        self.run(
            Request::Search {
                category: self.category,
                server: self.server.read(cx).value().to_string(),
                query,
                cursor,
            },
            w,
            cx,
        );
    }

    fn preview(&mut self, target: Address, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if let Some(desktop) = self.owner.upgrade()
            && let Screen::Chat(chat) = &desktop.read(cx).screen
        {
            let existing = match &target {
                Address::Room { address, event, .. } => chat
                    .rooms
                    .iter()
                    .find(|r| r.id == *address || r.alias.as_ref() == Some(address))
                    .map(|r| (r.id.clone(), event.clone()))
                    .or_else(|| {
                        chat.spaces
                            .iter()
                            .find(|s| s.id == *address)
                            .map(|s| (s.id.clone(), None))
                    }),
                Address::User(user) => chat
                    .rooms
                    .iter()
                    .find(|r| r.direct_targets.contains(user))
                    .map(|r| (r.id.clone(), None)),
            };
            if let Some((id, event)) = existing {
                self.open(id, event, w, cx);
                return;
            }
        }
        self.run(Request::Preview(target), w, cx);
    }

    fn open(&self, id: String, event: Option<String>, w: &mut Window, cx: &mut Context<Self>) {
        w.close_dialog(cx);
        let _ = self.owner.update(cx, |this, cx| {
            if !this.tx.same_channel(&self.tx) {
                return;
            }
            let Screen::Chat(chat) = &mut this.screen else {
                return;
            };
            chat.pending_join = Some((id, event));
            chat.show_list = true;
            chat.drawer.hide();
            this.open_pending(w, cx);
            cx.notify();
        });
    }

    fn run(&mut self, request: Request, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let edit = matches!(request, Request::Enter { .. } | Request::Create(_));
        let (reply, receiver) = oneshot::channel();
        if self
            .tx
            .try_send(Command::Explore { request, reply })
            .is_err()
        {
            self.error = Some("服务暂时不可用".into());
            cx.notify();
            return;
        }
        self.busy = true;
        self.editing = edit;
        self.error = None;
        cx.spawn_in(w, async move |view, cx| {
            let result = receiver.await.unwrap_or_else(|_| Err("会话已切换".into()));
            let _ = view.update_in(cx, |this, w, cx| {
                this.busy = false;
                this.editing = false;
                match result {
                    Ok(Response::Results(items, next)) => {
                        let mut seen: std::collections::HashSet<_> =
                            this.results.iter().map(|r| r.id.clone()).collect();
                        this.results
                            .extend(items.into_iter().filter(|r| seen.insert(r.id.clone())));
                        this.next = next;
                        if this.results.is_empty() {
                            this.error = Some("没有匹配的结果".into());
                        }
                    }
                    Ok(Response::Preview(p)) => this.mode = Mode::Preview(p),
                    Ok(Response::Open(id, event)) => this.open(id, event, w, cx),
                    Ok(Response::Knocked) => {
                        w.close_dialog(cx);
                        w.push_notification(Notification::success("已发送入群申请"), cx);
                    }
                    Err(e) => this.error = Some(e),
                }
                cx.notify();
                w.refresh();
            });
        })
        .detach();
        cx.notify();
        w.refresh();
    }

    fn create(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let value = |field: &Entity<InputState>| field.read(cx).value().to_string();
        let form = Create {
            name: value(&self.name),
            topic: value(&self.topic),
            alias: value(&self.alias),
            version: value(&self.version),
            invites: value(&self.invites),
            parent: self.parent.clone(),
            space: self.space,
            public: self.public,
            ask: self.ask,
            encrypted: self.encrypted,
            federate: self.federate,
        };
        self.run(Request::Create(form), w, cx);
    }
}

impl Finder {
    fn back(&self, cx: &Context<Self>) -> Button {
        Button::new("back-find")
            .label("返回")
            .disabled(self.busy)
            .on_click(cx.listener(|this, _, _, cx| {
                this.mode = Mode::Find;
                this.error = None;
                cx.notify();
            }))
    }
    fn find(&self, cx: &Context<Self>) -> Div {
        let t = cx.theme().colors;
        let tabs = [
            ("find-rooms", "房间", Directory::Rooms),
            ("find-spaces", "空间", Directory::Spaces),
            ("find-people", "用户", Directory::People),
        ];
        let mut body = col()
            .gap_3()
            .flex_none()
            .child(
                row()
                    .gap_1()
                    .children(tabs.map(|(id, label, tab)| {
                        Button::new(id)
                            .small()
                            .label(label)
                            .disabled(self.busy)
                            .when(self.category == tab, |s| s.primary())
                            .when(self.category != tab, |s| s.ghost())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.category = tab;
                                this.clear();
                                cx.notify();
                            }))
                    }))
                    .child(div().flex_1())
                    .child(
                        Button::new("new-room")
                            .debug_selector(|| "new-room".into())
                            .small()
                            .icon(Icon::default().path("plus"))
                            .label("新建")
                            .disabled(self.busy)
                            .on_click(cx.listener(|this, _, w, cx| {
                                this.mode = Mode::Create;
                                this.space = this.category == Directory::Spaces;
                                this.error = None;
                                this.name.update(cx, |input, cx| input.focus(w, cx));
                                cx.notify();
                            })),
                    ),
            )
            .child(
                row()
                    .gap_2()
                    .child(Input::new(&self.query).cleanable(true).disabled(self.busy))
                    .child(
                        Button::new("find-submit")
                            .debug_selector(|| "find-submit".into())
                            .primary()
                            .label("查找")
                            .loading(self.busy)
                            .on_click(cx.listener(|this, _, w, cx| this.search(false, w, cx))),
                    ),
            )
            .when(self.category != Directory::People, |s| {
                s.child(Input::new(&self.server).disabled(self.busy).cleanable(true))
            });
        if !self.results.is_empty() {
            body = body.child(col().gap_1().children(self.results.iter().enumerate().map(
                |(index, item)| {
                    let address = item.address.clone();
                    col()
                        .id(("found", index))
                        .tab_index(0)
                        .rounded_md()
                        .p_2()
                        .cursor_pointer()
                        .debug_selector(|| format!("found-{index}"))
                        .focus(move |s| s.bg(t.accent))
                        .hover(move |s| s.bg(t.list_hover))
                        .child(title(item.name.clone(), 14., cx).truncate())
                        .child(label(item.detail.clone(), 12., t.muted_foreground).truncate())
                        .on_click(
                            cx.listener(move |this, _, w, cx| this.preview(address.clone(), w, cx)),
                        )
                },
            )));
        }
        body.when(self.next.is_some(), |s| {
            s.child(
                Button::new("find-more")
                    .disabled(self.busy)
                    .label("加载更多")
                    .on_click(cx.listener(|this, _, w, cx| this.search(true, w, cx))),
            )
        })
    }

    fn preview_view(&self, p: &Preview, cx: &Context<Self>) -> Div {
        let t = cx.theme().colors;
        let enter = |knock: bool, text: &'static str| {
            let target = p.target.clone();
            let event = match &target {
                Address::Room { event, .. } => event.clone(),
                _ => None,
            };
            let id = p.id.clone();
            let joined = p.joined;
            let key = if knock { "knock-room" } else { "join-room" };
            Button::new(key)
                .debug_selector(|| key.into())
                .label(text)
                .primary()
                .disabled(self.busy)
                .on_click(cx.listener(move |this, _, w, cx| {
                    if joined {
                        this.open(id.clone(), event.clone(), w, cx);
                    } else {
                        this.run(
                            Request::Enter {
                                target: target.clone(),
                                knock,
                            },
                            w,
                            cx,
                        );
                    }
                }))
        };
        col()
            .gap_3()
            .flex_none()
            .child(title(p.title.clone(), 17., cx))
            .child(label(p.id.clone(), 13., t.muted_foreground))
            .child(label(actions::excerpt(&p.description), 14., t.foreground))
            .when(
                p.knocked || p.banned || (!p.can_join && !p.can_knock),
                |s| {
                    s.child(label(
                        if p.knocked {
                            "已申请，正在等待审批"
                        } else if p.banned {
                            "该房间不允许你加入"
                        } else {
                            "此房间需要邀请"
                        },
                        13.,
                        t.muted_foreground,
                    ))
                },
            )
            .child(
                row()
                    .flex_wrap()
                    .justify_end()
                    .gap_2()
                    .child(self.back(cx))
                    .when(p.can_knock, |s| s.child(enter(true, "申请加入")))
                    .when(p.can_join, |s| {
                        s.child(enter(
                            false,
                            if p.joined {
                                "打开会话"
                            } else if p.invited {
                                "接受邀请"
                            } else if matches!(p.target, Address::User(_)) {
                                "发起私聊"
                            } else {
                                "加入房间"
                            },
                        ))
                    }),
            )
    }

    fn create_view(&self, cx: &Context<Self>) -> Div {
        let t = cx.theme().colors;
        let check =
            |id: &'static str, label: &'static str, on: bool, change: fn(&mut Self, bool)| {
                Checkbox::new(id)
                    .debug_selector(|| id.into())
                    .label(label)
                    .checked(on)
                    .disabled(self.busy)
                    .on_click(cx.listener(move |this, on: &bool, _, cx| {
                        change(this, *on);
                        cx.notify();
                    }))
            };
        col()
            .gap_3()
            .w_full()
            .flex_none()
            .child(
                row()
                    .gap_3()
                    .flex_wrap()
                    .child(check("create-space", "创建空间", self.space, |s, b| {
                        s.space = b
                    }))
                    .child(check(
                        "create-public",
                        "公开可加入",
                        self.public,
                        |s, b| {
                            s.public = b;
                            if b {
                                s.ask = false;
                            }
                        },
                    ))
                    .when(!self.public, |s| {
                        s.child(check("create-knock", "需要申请", self.ask, |s, b| {
                            s.ask = b
                        }))
                    }),
            )
            .child(Input::new(&self.name).disabled(self.busy))
            .child(Input::new(&self.topic).disabled(self.busy))
            .child(Input::new(&self.alias).disabled(self.busy))
            .child(Input::new(&self.invites).disabled(self.busy))
            .child(Input::new(&self.version).disabled(self.busy))
            .child(
                row()
                    .gap_3()
                    .flex_wrap()
                    .child(check(
                        "create-federate",
                        "允许跨服务器加入",
                        self.federate,
                        |s, b| s.federate = b,
                    ))
                    .when(!self.space && !self.public, |s| {
                        s.child(check(
                            "create-encrypted",
                            "端到端加密",
                            self.encrypted,
                            |s, b| s.encrypted = b,
                        ))
                    }),
            )
            .when(self.public, |s| {
                s.child(label(
                    "任何人都可以加入，消息不加密。是否列入公开目录由服务器决定。",
                    13.,
                    t.danger,
                ))
            })
            .when(!self.public && !self.ask, |s| {
                s.child(label("仅受邀请的成员可以加入。", 13., t.muted_foreground))
            })
            .when(!self.spaces.is_empty(), |s| {
                s.child(
                    col()
                        .gap_1()
                        .child(label("上级空间（可选）", 13., t.muted_foreground))
                        .children(self.spaces.iter().enumerate().map(|(i, space)| {
                            let id = space.id.clone();
                            Checkbox::new(("parent", i))
                                .label(space.name.clone())
                                .disabled(self.busy)
                                .checked(self.parent.as_ref() == Some(&space.id))
                                .on_click(cx.listener(move |this, selected: &bool, _, cx| {
                                    this.parent = selected.then(|| id.clone());
                                    cx.notify();
                                }))
                        })),
                )
            })
            .child(
                row().justify_end().gap_2().child(self.back(cx)).child(
                    Button::new("create-submit")
                        .debug_selector(|| "create-submit".into())
                        .primary()
                        .loading(self.busy)
                        .label(if self.space {
                            "创建空间"
                        } else {
                            "创建房间"
                        })
                        .on_click(cx.listener(|this, _, w, cx| this.create(w, cx))),
                ),
            )
    }
}

impl Render for Finder {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = match &self.mode {
            Mode::Find => self.find(cx),
            Mode::Create => self.create_view(cx),
            Mode::Preview(p) => self.preview_view(p, cx),
        };
        col()
            .id("discovery-panel")
            .max_h(w.viewport_size().height * 0.65)
            .overflow_y_scroll()
            .gap_3()
            .w_full()
            .on_action(|_: &gpui_component::input::Enter, _, cx| cx.stop_propagation())
            .when_some(self.error.clone(), |s, error| {
                s.child(label(error, 13., cx.theme().danger))
            })
            .child(content)
    }
}
