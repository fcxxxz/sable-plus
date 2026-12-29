use super::draft::Draft;
use super::history::History;
use super::timeline::{Conversation, room_time};
use super::*;
use std::{collections::HashMap, ops::Range};

pub(super) fn sidebar_width(width: Pixels) -> Option<Pixels> {
    (width >= px(800.)).then(|| (width * 0.28).clamp(px(260.), px(350.)))
}

pub(super) struct Workspace {
    pub server: String,
    pub user: String,
    status: String,
    pub rooms: Vec<Room>,
    pub spaces: Vec<sable_plus_native::discovery::Space>,
    pub space: Option<String>,
    pub pending_join: Option<(String, Option<String>)>,
    pub history: History,
    pub inbox: inbox::Inbox,
    pub drawer: drawer::Drawer,
    pub members: members::Members,
    pub verifications: Vec<Entity<verification::Flow>>,
    pub focus: FocusHandle,
    loaded: bool,
    visible: Vec<usize>,
    pub search: Entity<InputState>,
    scroll: UniformListScrollHandle,
    pub show_list: bool,
    pub selected: Option<Conversation>,
    pub(super) drafts: HashMap<String, Draft>,
    pub sending: Option<String>,
    pub uploading: Option<String>,
    pub forwarding: Option<EntityId>,
    pub signing_out: bool,
    pub checking_logout: bool,
    pub stopped: bool,
    pub locked: bool,
}

impl Workspace {
    pub fn new(
        user: String,
        server: String,
        window: &mut Window,
        cx: &mut Context<Desktop>,
    ) -> Self {
        let search = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("搜索会话或房间 ID")
                .clean_on_escape()
        });
        cx.subscribe_in(&search, window, |this, _, event: &InputEvent, w, cx| {
            let Screen::Chat(chat) = &mut this.screen else {
                return;
            };
            match event {
                InputEvent::Change => {
                    chat.filter(cx);
                    chat.scroll.scroll_to_item_strict(0, ScrollStrategy::Top);
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => {
                    if let Some(&index) = chat.visible.first() {
                        let id = chat.rooms[index].id.clone();
                        this.select(&id, w, cx);
                    }
                }
                _ => {}
            }
        })
        .detach();
        search.update(cx, |s, cx| s.focus(window, cx));
        Self {
            user,
            server,
            status: "正在同步…".into(),
            rooms: vec![],
            spaces: vec![],
            space: None,
            pending_join: None,
            history: History::new(window, cx),
            inbox: Default::default(),
            drawer: drawer::Drawer::default(),
            members: members::Members::new(window, cx),
            verifications: Vec::new(),
            focus: cx.focus_handle(),
            loaded: false,
            visible: vec![],
            search,
            scroll: UniformListScrollHandle::new(),
            show_list: true,
            selected: None,
            drafts: HashMap::new(),
            sending: None,
            uploading: None,
            forwarding: None,
            signing_out: false,
            checking_logout: false,
            stopped: false,
            locked: false,
        }
    }

    pub(super) fn filter(&mut self, cx: &App) {
        let space = self
            .spaces
            .iter()
            .find(|s| self.space.as_ref() == Some(&s.id));
        let children = space.map(|s| s.children.iter().collect::<std::collections::HashSet<_>>());
        let query = self.search.read(cx).value().trim().to_lowercase();
        self.visible = self
            .rooms
            .iter()
            .enumerate()
            .filter(|(_, room)| children.as_ref().is_none_or(|s| s.contains(&room.id)))
            .filter(|(_, room)| {
                query.is_empty()
                    || room.name.to_lowercase().contains(&query)
                    || room.id.to_lowercase().contains(&query)
            })
            .map(|(i, _)| i)
            .collect();
    }

    fn active(&self, id: &str) -> bool {
        self.selected.as_ref().is_some_and(|chat| chat.id == id)
    }

    pub fn busy(&self) -> bool {
        self.stopped
            || self.signing_out
            || self.inbox.changing
            || self.checking_logout
            || self.sending.is_some()
            || self.uploading.is_some()
    }

    pub fn recipient(&self, editor: EntityId) -> Option<&Room> {
        let selected = self.selected.as_ref()?;
        if self.busy()
            || self.locked
            || selected.unavailable
            || selected.context.is_some()
            || selected.mode.active()
            || !selected.selection.is_empty()
            || selected.compose.entity_id() != editor
        {
            return None;
        }
        self.rooms.iter().find(|r| r.id == selected.id)
    }

    pub(super) fn save_draft(&mut self, cx: &App) {
        if let Some(chat) = self.selected.take() {
            let draft = Draft {
                text: chat.compose.read(cx).value().to_string(),
                mode: chat.mode,
            };
            if !draft.empty() {
                self.drafts.insert(chat.id, draft);
            }
        }
    }

    pub fn receive(&mut self, event: Update, window: &mut Window, cx: &mut Context<Desktop>) {
        match event {
            Update::Status(status) => self.status = status,
            Update::Spaces(spaces) => {
                if !spaces.iter().any(|s| self.space.as_ref() == Some(&s.id)) {
                    self.space = None;
                }
                self.spaces = spaces;
                self.filter(cx);
            }
            Update::InboxChanged => self.inbox.changed = true,
            Update::Invitations(items) => self.inbox.invites = items,
            Update::Locked(locked) => self.locked = locked,
            Update::Rooms(rooms) => {
                if self.selected.is_some() && !rooms.iter().any(|r| self.active(&r.id)) {
                    self.save_draft(cx);
                    self.show_list = true;
                    self.history.changed_room();
                    if self.drawer.active == Some(Panel::Members) {
                        self.drawer.hide();
                    }
                }
                self.loaded = true;
                self.rooms = rooms;
                self.filter(cx);
            }
            Update::Timeline {
                room,
                lines,
                loading,
                reached_start,
            } if self.active(&room) => {
                if let Some(selected) = self.selected.as_mut() {
                    selected.replace(lines, reached_start, loading);
                }
            }
            Update::AttachmentQueued { room } if self.uploading.as_ref() == Some(&room) => {
                self.uploading = None;
                if let Some(selected) = self.selected.as_ref().filter(|s| s.id == room) {
                    selected.latest();
                }
            }
            Update::SearchCoverageChanged => self.history.coverage_changed(),
            Update::SearchResults {
                token,
                hits,
                more,
                error,
            } => self.history.results(token, hits, more, error),
            Update::Sent { room, body } => self.delivered(&room, &body, None, window, cx),
            Update::Edited { room, event, body } => {
                self.delivered(&room, &body, Some(&event), window, cx)
            }
            _ => {}
        }
    }

    fn delivered(
        &mut self,
        room: &str,
        body: &str,
        edit: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Desktop>,
    ) {
        if self.sending.as_deref() != Some(room) {
            return;
        }
        self.sending = None;
        if let Some(selected) = self.selected.as_mut().filter(|s| s.id == room) {
            if selected.mode.matches(edit) {
                if selected.context.is_some()
                    && selected.compose.focus_handle(cx).is_focused(window)
                {
                    self.focus.focus(window);
                }
                selected.sent(body, window, cx);
            }
        } else if let Some(draft) = self.drafts.get_mut(room) {
            draft.sent(body, edit);
            if draft.empty() {
                self.drafts.remove(room);
            }
        }
    }

    pub fn failed(&mut self, action: &str) {
        if action == "worker" {
            self.stopped = true;
            self.forwarding = None;
            self.status = "连接服务已停止".into();
            self.history.stop();
            self.drawer.hide();
        }
        if matches!(action, "logout" | "worker") {
            self.signing_out = false;
        }
        if matches!(action, "upload" | "worker") {
            self.uploading = None;
        }
        if matches!(action, "send" | "edit" | "worker") {
            self.sending = None;
        }
        if let Some(selected) = &mut self.selected {
            selected.failed(action);
        }
    }

    fn room_entry(&self, index: usize, cx: &mut Context<Desktop>) -> Div {
        let room = &self.rooms[index];
        let id = room.id.clone();
        let active = self.active(&id);
        let draft = self.drafts.get(&id);
        let t = cx.theme();
        let meta = row()
            .gap_2()
            .child(
                title(room.name.clone(), 14., cx)
                    .truncate()
                    .min_w_0()
                    .flex_1(),
            )
            .child(label(room_time(room.timestamp), 11., t.muted_foreground).flex_none());
        let preview = draft
            .map(|draft| {
                if !draft.text.is_empty() {
                    &draft.text
                } else if let Some(edit) = &draft.mode.edit {
                    &edit.original
                } else {
                    draft
                        .mode
                        .reply
                        .as_ref()
                        .map_or(&draft.text, |quote| &quote.body)
                }
            })
            .unwrap_or(&room.preview)
            .chars()
            .take(120)
            .collect::<String>()
            .replace(['\r', '\n'], " ");
        let preview = if preview.is_empty() {
            id.clone()
        } else {
            preview
        };
        let summary = row()
            .gap_1()
            .when_some(draft, |s, draft| {
                let state = if draft.mode.edit.is_some() {
                    "编辑中"
                } else {
                    "草稿"
                };
                s.child(
                    label(state, 12., t.link)
                        .flex_none()
                        .font_weight(FontWeight::MEDIUM),
                )
            })
            .child(
                label(preview, 13., t.muted_foreground)
                    .truncate()
                    .min_w_0()
                    .flex_1(),
            )
            .when(room.unread > 0, |s| {
                let count = if room.unread > 99 {
                    "99+".into()
                } else {
                    room.unread.to_string()
                };
                s.child(
                    label(count, 11., white())
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_center()
                        .flex_none()
                        .min_w(px(18.))
                        .px_1()
                        .rounded_full()
                        .bg(t.primary),
                )
            });
        let fill = if active { t.accent } else { t.list_hover };
        div().w_full().h(px(70.)).px_2().py_0p5().child(
            row()
                .id(("room", index))
                .size_full()
                .rounded_lg()
                .px_3()
                .gap_3()
                .cursor_pointer()
                .when(active, |s| s.bg(fill))
                .hover(move |s| s.bg(fill))
                .child(avatar(&room.name, &id, 40., cx))
                .child(col().gap_1().min_w_0().flex_1().child(meta).child(summary))
                .on_click(cx.listener(move |this, _, w, cx| this.select(&id, w, cx))),
        )
    }

    fn room_list(&self, cx: &mut Context<Desktop>) -> Div {
        if self.visible.is_empty() {
            let text = if !self.loaded {
                "正在加载会话…"
            } else if self.rooms.is_empty() {
                "这里还没有会话"
            } else {
                "没有匹配的会话"
            };
            return col()
                .flex_1()
                .items_center()
                .gap_3()
                .pt_12()
                .when(!self.loaded, |s| {
                    s.child(Spinner::new().color(cx.theme().link))
                })
                .child(label(text, 14., cx.theme().muted_foreground));
        }
        let rooms = uniform_list(
            "rooms",
            self.visible.len(),
            cx.processor(|this, range: Range<usize>, _, cx| {
                let Screen::Chat(chat) = &this.screen else {
                    return Vec::new();
                };
                range
                    .filter_map(|index| chat.visible.get(index).map(|i| chat.room_entry(*i, cx)))
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(self.scroll.clone())
        .size_full();
        div().flex_1().min_h_0().child(rooms)
    }

    fn sidebar(&self, cx: &mut Context<Desktop>) -> Div {
        let t = cx.theme().colors;
        let mut search = Input::new(&self.search)
            .prefix(icon("search", 16., t.muted_foreground))
            .py_2p5()
            .rounded_lg()
            .disabled(self.signing_out)
            .tab_index(1);
        if self.search.read(cx).text().len() > 0 {
            search = search.suffix(
                tool("reset-search", "close", "清空搜索")
                    .xsmall()
                    .tab_stop(false)
                    .on_click(cx.listener(|this, _, w, cx| {
                        if let Screen::Chat(chat) = &this.screen {
                            chat.search.update(cx, |s, cx| {
                                s.set_value("", w, cx);
                                s.focus(w, cx);
                            });
                        }
                    })),
            );
        }
        let header = col()
            .gap_4()
            .p_4()
            .flex_none()
            .child(
                row()
                    .gap_2()
                    .child(title("会话", 21., cx))
                    .when(self.loaded, |s| {
                        s.child(label(
                            self.visible.len().to_string(),
                            13.,
                            t.muted_foreground,
                        ))
                    })
                    .child(div().flex_1())
                    .child(
                        tool("explore", "plus", "查找或创建会话")
                            .debug_selector(|| "explore".into())
                            .disabled(self.busy() || self.locked)
                            .on_click(cx.listener(|this, _, w, cx| this.explore(None, w, cx))),
                    )
                    .child(self.inbox.button(cx))
                    .when(self.selected.is_none(), |s| {
                        s.child(
                            history::open_button("search-all", cx)
                                .disabled(self.stopped || self.signing_out),
                        )
                    })
                    .child(
                        tool("refresh", "refresh", "重新同步会话")
                            .disabled(self.signing_out || self.stopped)
                            .on_click(cx.listener(|this, _, w, cx| this.retry(w, cx))),
                    ),
            )
            .children(self.space_button(cx))
            .when(self.pending_join.is_some(), |s| {
                s.child(
                    row()
                        .gap_1()
                        .child(label("等待同步新会话…", 13., t.muted_foreground).flex_1())
                        .child(tool("stop-wait", "close", "取消自动打开").small().on_click(
                            cx.listener(|this, _, _, cx| {
                                if let Screen::Chat(chat) = &mut this.screen {
                                    chat.pending_join = None;
                                    cx.notify();
                                }
                            }),
                        )),
                )
            })
            .child(search);
        let identity = format!("{}\n{}", self.user, self.server);
        let footer = row()
            .flex_none()
            .gap_2p5()
            .border_t_1()
            .border_color(t.border)
            .px_4()
            .py_3()
            .child(
                row()
                    .id("accounts")
                    .debug_selector(|| "accounts".into())
                    .tab_index(0)
                    .cursor_pointer()
                    .min_w_0()
                    .flex_1()
                    .gap_2()
                    .rounded_md()
                    .hover(move |s| s.bg(t.list_hover))
                    .focus(move |s| s.bg(t.accent))
                    .on_click(cx.listener(|this, _, w, cx| this.account_picker(w, cx)))
                    .tooltip(move |w, cx| {
                        Tooltip::new(format!("管理账号\n{identity}")).build(w, cx)
                    })
                    .child(avatar(&self.user, &self.user, 34., cx))
                    .child(
                        col()
                            .min_w_0()
                            .flex_1()
                            .gap_0p5()
                            .child(title(self.user.clone(), 13., cx).truncate())
                            .child(
                                label(
                                    if self.signing_out {
                                        "正在退出…"
                                    } else {
                                        &self.status
                                    }
                                    .to_owned(),
                                    12.,
                                    t.muted_foreground,
                                )
                                .truncate(),
                            ),
                    )
                    .child(icon("down", 13., t.muted_foreground)),
            )
            .child(
                tool("desktop-settings", "settings", "桌面设置")
                    .debug_selector(|| "desktop-settings".into())
                    .disabled(self.signing_out)
                    .on_click(cx.listener(|this, _, w, cx| this.settings(w, cx))),
            )
            .child(
                tool("logout", "logout", "退出登录")
                    .debug_selector(|| "logout".into())
                    .loading(self.checking_logout)
                    .disabled(self.busy() || self.forwarding.is_some())
                    .on_click(cx.listener(|this, _, w, cx| this.confirm_logout(w, cx))),
            );
        col()
            .size_full()
            .bg(t.muted)
            .child(header)
            .child(self.room_list(cx))
            .child(footer)
    }

    pub fn render(&self, alert: Option<Div>, window: &Window, cx: &mut Context<Desktop>) -> Div {
        let width = window.viewport_size().width;
        let sidebar = sidebar_width(width);
        let narrow = sidebar.is_none();
        let panel_width = self.drawer.split_width(width);
        let standalone = self.drawer.active.is_some() && panel_width.is_none();
        let split = !narrow || (self.show_list && !standalone);
        let t = cx.theme().colors;
        let mut layout = row()
            .relative()
            .size_full()
            .key_context("SableWorkspace")
            .on_action(|_: &gpui_component::input::Enter, _, cx| cx.stop_propagation())
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &FindMessages, w, cx| this.show_history(w, cx)))
            .on_action(cx.listener(|this, _: &CloseSearch, w, cx| {
                if let Screen::Chat(chat) = &this.screen
                    && chat.drawer.active.is_none()
                    && chat
                        .selected
                        .as_ref()
                        .is_some_and(|s| !s.selection.is_empty())
                {
                    this.cancel_mode(w, cx);
                } else {
                    this.close_drawer(w, cx);
                }
            }))
            .on_action(
                cx.listener(|this, _: &gpui_component::input::Escape, w, cx| {
                    this.close_drawer(w, cx)
                }),
            )
            .capture_action(
                cx.listener(|this, _: &gpui_component::input::Search, w, cx| {
                    cx.stop_propagation();
                    this.show_history(w, cx);
                }),
            )
            .on_action(cx.listener(|this, _: &FindRoom, w, cx| {
                if let Screen::Chat(chat) = &mut this.screen {
                    chat.show_list = true;
                    chat.drawer.hide();
                    chat.search.update(cx, |s, cx| s.focus(w, cx));
                    cx.notify();
                }
            }));
        if split {
            layout = layout.child(
                div()
                    .h_full()
                    .flex_none()
                    .when(narrow, |s| s.w_full())
                    .when_some(sidebar, |s, width| {
                        s.w(width).border_r_1().border_color(t.border)
                    })
                    .child(self.sidebar(cx)),
            );
        }
        if !standalone && (!narrow || !self.show_list) {
            let current = self.selected.as_ref().and_then(|selected| {
                self.rooms
                    .iter()
                    .find(|r| r.id == selected.id)
                    .map(|room| (selected, room))
            });
            let content = if let Some((selected, room)) = current {
                selected.render(room, self, narrow, window, cx)
            } else {
                let shortcut = if cfg!(target_os = "macos") {
                    "⌘ K"
                } else {
                    "Ctrl K"
                };
                col()
                    .size_full()
                    .items_center()
                    .justify_center()
                    .gap_3()
                    .child(brand(24., t.foreground))
                    .child(label(
                        format!("选择左侧会话，或按 {shortcut} 搜索"),
                        14.,
                        t.muted_foreground,
                    ))
            };
            layout = layout.child(div().flex_1().min_w_0().h_full().child(content));
        }
        if let Some(active) = self.drawer.active {
            let panel = match active {
                Panel::Inbox => self.inbox.render(self, cx),
                Panel::History => self.history.render(self, cx),
                Panel::Members => self.members.render(self, cx),
            };
            if let Some(panel_width) = panel_width {
                layout = layout
                    .child(self.drawer.handle(cx))
                    .child(div().h_full().flex_none().w(panel_width).child(panel));
            } else {
                layout = layout.child(div().flex_1().min_w_0().h_full().child(panel));
            }
            if self.drawer.dragging {
                layout = layout.child(drawer::drag_overlay(cx));
            }
        }
        col()
            .size_full()
            .bg(t.background)
            .children(self.verification_banner(cx))
            .when(self.locked, |s| {
                s.child(
                    row()
                        .px_4()
                        .py_2()
                        .gap_2()
                        .bg(t.accent)
                        .flex_none()
                        .child(icon("lock", 16., t.accent_foreground))
                        .child(label(
                            "账号已被服务器锁定，暂时无法发送消息或图片。",
                            13.,
                            t.accent_foreground,
                        )),
                )
            })
            .when_some(alert, |s, message| {
                s.child(div().flex_none().px_3().py_2().child(message))
            })
            .child(div().flex_1().min_h_0().child(layout))
    }
}

impl Desktop {
    pub(super) fn select(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.navigate(id, None, window, cx);
    }

    pub(super) fn navigate(
        &mut self,
        id: &str,
        event: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Screen::Chat(chat) = &mut self.screen else {
            return;
        };
        if chat.signing_out || chat.stopped {
            return;
        }
        if !chat.rooms.iter().any(|room| room.id == id) {
            self.issue = Some(("select", "当前账号无法打开这个会话。".into()));
            cx.notify();
            return;
        }
        chat.show_list = false;
        chat.pending_join = None;
        if chat
            .drawer
            .split_width(window.viewport_size().width)
            .is_none()
        {
            chat.drawer.hide();
        }
        if !chat.active(id) {
            chat.history.changed_room();
            if chat.drawer.active == Some(Panel::Inbox) && chat.inbox.pins() {
                chat.drawer.hide();
            }
            if chat.drawer.active == Some(Panel::Members) {
                chat.drawer.hide();
            }
        }
        if let Some(active) = chat.selected.as_ref().filter(|s| s.id == id)
            && event.is_none()
            && active.context.is_none()
            && !active.unavailable
        {
            active.compose.update(cx, |s, cx| s.focus(window, cx));
            cx.notify();
            return;
        }
        chat.save_draft(cx);
        let draft = chat.drafts.remove(id).unwrap_or_default();
        let mut next = Conversation::new(id.to_owned(), draft, window, cx);
        let command = if let Some(event) = event {
            next.context = Some(event.clone());
            chat.focus.focus(window);
            Command::Focus {
                room: id.to_owned(),
                event,
            }
        } else {
            Command::Select(id.to_owned())
        };
        chat.selected = Some(next);
        self.stop_typing();
        self.command(command, window, cx);
    }
}
