use super::*;
use gpui_component::Selectable;
use sable_plus_native::bridge::{Member, Presence};
use std::{
    collections::{HashMap, HashSet},
    ops::Range,
    time::Duration,
};

const ROW_HEIGHT: f32 = 80.;
const BATCH: usize = 20;

struct Load {
    room: String,
    query_presence: bool,
}

pub(super) struct Members {
    pub(super) show_mxid: bool,
    room: String,
    query: Entity<InputState>,
    rows: Vec<Member>,
    grouped: bool,
    indices: HashMap<String, usize>,
    filtered: Vec<usize>,
    scroll: UniformListScrollHandle,
    loading: Option<Load>,
    error: Option<String>,
    presence: HashMap<String, Presence>,
    lookup: Lookup,
    timer: Option<Task<()>>,
}

#[derive(Default)]
struct Lookup {
    offset: Option<Pixels>,
    asked: HashSet<String>,
}

impl Lookup {
    fn missing<'a>(
        &mut self,
        y: Pixels,
        ids: impl Iterator<Item = &'a String>,
        cached: &HashMap<String, Presence>,
    ) -> Vec<String> {
        if self.offset == Some(y) {
            return vec![];
        }
        self.offset = Some(y);
        ids.filter(|id| !cached.contains_key(*id) && self.asked.insert((*id).clone()))
            .take(BATCH)
            .cloned()
            .collect()
    }
}

fn visible_rows(offset: Pixels, height: Pixels, count: usize) -> Range<usize> {
    let top = (-offset).max(px(0.));
    let start = (top / px(ROW_HEIGHT)).floor() as usize;
    let end = ((top + height) / px(ROW_HEIGHT)).ceil() as usize;
    start.min(count)..end.min(count)
}

fn matches(member: &Member, query: &str) -> bool {
    query.is_empty()
        || member.name.to_lowercase().contains(query)
        || member.id.to_lowercase().contains(query)
        || member
            .real_name
            .as_ref()
            .is_some_and(|name| name.to_lowercase().contains(query))
}

fn status(value: Option<Presence>) -> (&'static str, Option<u32>) {
    match value {
        Some(Presence::Online) => ("在线", Some(0x1aa276)),
        Some(Presence::Offline) => ("离线", Some(0x9297a9)),
        Some(Presence::Busy) => ("忙碌", Some(0xda4e66)),
        Some(Presence::Unavailable) => ("离开", Some(0xda9620)),
        None => ("未知", None),
    }
}

fn presence_order(value: Option<Presence>) -> u8 {
    match value {
        Some(Presence::Online) => 0,
        Some(Presence::Busy) => 1,
        Some(Presence::Unavailable) => 2,
        Some(Presence::Offline) => 3,
        None => 4,
    }
}

impl Members {
    pub fn new(window: &mut Window, cx: &mut Context<Desktop>) -> Self {
        let query = cx.new(|cx| InputState::new(window, cx).placeholder("搜索昵称或 Matrix ID"));
        cx.subscribe_in(&query, window, |this, _, event: &InputEvent, w, cx| {
            if !matches!(event, InputEvent::Change) {
                return;
            }
            let Screen::Chat(chat) = &mut this.screen else {
                return;
            };
            let members = &mut chat.members;
            members.filter(cx);
            members.scroll.scroll_to_item_strict(0, ScrollStrategy::Top);
            members.lookup = Lookup::default();
            if !members.filtered.is_empty() {
                members.schedule_presence(w, cx);
            }
            cx.notify();
        })
        .detach();
        Self {
            show_mxid: true,
            room: String::new(),
            query,
            rows: vec![],
            grouped: false,
            indices: Default::default(),
            filtered: vec![],
            scroll: UniformListScrollHandle::new(),
            loading: None,
            error: None,
            presence: HashMap::new(),
            lookup: Lookup::default(),
            timer: None,
        }
    }

    pub fn update_presence(&mut self, user: String, presence: Presence) {
        // Reposition only this member. A reply never schedules another query.
        let index = self.indices.get(&user).copied();
        let old = self.presence.insert(user, presence);
        if !self.grouped || old == Some(presence) {
            return;
        }
        let Some(index) = index else { return };
        let old_key = (presence_order(old), index);
        let key = |i: usize| {
            (
                presence_order(self.presence.get(&self.rows[i].id).copied()),
                i,
            )
        };
        let Ok(at) = self
            .filtered
            .binary_search_by_key(&old_key, |&i| if i == index { old_key } else { key(i) })
        else {
            return;
        };
        self.filtered.remove(at);
        let insert_at = self.filtered.partition_point(|&i| key(i) < key(index));
        self.filtered.insert(insert_at, index);
    }

    fn filter(&mut self, cx: &App) {
        let query = self.query.read(cx).value().trim().to_lowercase();
        self.filtered = self
            .rows
            .iter()
            .enumerate()
            .filter(|(_, m)| matches(m, &query))
            .map(|(i, _)| i)
            .collect();
        if self.grouped {
            self.filtered
                .sort_by_key(|&i| presence_order(self.presence.get(&self.rows[i].id).copied()));
        }
    }

    fn schedule_presence(&mut self, window: &mut Window, cx: &mut Context<Desktop>) {
        // Cancellation coalesces a wheel gesture or a burst of search keystrokes.
        // Read the actual viewport after layout. UniformList also renders a hidden
        // measurement row, so its row renderer must never issue presence requests.
        let room = self.room.clone();
        let delay = cx.background_executor().timer(Duration::from_millis(130));
        self.timer = Some(cx.spawn_in(window, async move |view, cx| {
            delay.await;
            let _ = view.update_in(cx, |this, _, _| {
                let Screen::Chat(chat) = &mut this.screen else {
                    return;
                };
                if chat.drawer.active != Some(Panel::Members)
                    || chat.members.room != room
                    || chat.signing_out
                {
                    return;
                }
                let members = &mut chat.members;
                let handle = &members.scroll.0.borrow().base_handle;
                let offset = handle.offset().y;
                let height = handle.bounds().size.height;
                if height <= px(0.) || members.filtered.is_empty() {
                    return;
                }
                let range = visible_rows(offset, height, members.filtered.len());
                let ids = members.filtered[range]
                    .iter()
                    .map(|&index| &members.rows[index].id);
                let users = members.lookup.missing(offset, ids, &members.presence);
                if !users.is_empty() {
                    let _ = this.tx.try_send(Command::Presence { room, users });
                }
            });
        }));
    }

    fn item(&self, index: usize, cx: &App) -> Div {
        let m = &self.rows[index];
        let t = cx.theme().colors;
        let id = m.id.clone();
        let (state, dot) = status(self.presence.get(&id).copied());
        let indicator = div()
            .size(px(8.))
            .rounded_full()
            .flex_none()
            .when_some(dot, |s, color| s.bg(rgb(color)))
            .when(dot.is_none(), |s| {
                s.border_1().border_color(t.muted_foreground)
            });
        let details = row()
            .w_full()
            .gap_1p5()
            .child(indicator)
            .child(label(state, 12., t.muted_foreground).flex_none())
            .when_some(
                m.real_name
                    .as_ref()
                    .filter(|s| !s.is_empty() && *s != &m.name),
                |s, real| {
                    s.child(label("·", 12., t.muted_foreground)).child(
                        label(real.clone(), 12., t.muted_foreground)
                            .min_w_0()
                            .flex_1()
                            .truncate(),
                    )
                },
            );
        let role_tip = format!("{} · 权限等级 {}", m.role, m.level);
        let identity = format!("{}\n{}", m.name, id);
        let text = col()
            .debug_selector(|| format!("member-text-{index}"))
            .flex_1()
            .min_w_0()
            .gap_0p5()
            .child(
                row()
                    .gap_2()
                    .w_full()
                    .child(title(m.name.clone(), 14., cx).min_w_0().flex_1().truncate())
                    .child(
                        label(
                            m.role.clone(),
                            11.,
                            if m.level == 0 {
                                t.muted_foreground
                            } else {
                                t.link
                            },
                        )
                        .id(("role", index))
                        .max_w(relative(0.54))
                        .truncate()
                        .px_1p5()
                        .rounded_md()
                        .bg(if m.level == 0 { t.muted } else { t.accent })
                        .tooltip(move |w, cx| Tooltip::new(role_tip.clone()).build(w, cx)),
                    ),
            )
            .when(self.show_mxid, |s| {
                s.child(
                    label(id.clone(), 12., t.muted_foreground)
                        .id(("identity", index))
                        .debug_selector(|| format!("member-id-{index}"))
                        .w_full()
                        .truncate()
                        .tooltip(move |w, cx| Tooltip::new(identity.clone()).build(w, cx)),
                )
            })
            .child(details);
        div().h(px(ROW_HEIGHT)).w_full().px_2().py_0p5().child(
            row()
                .size_full()
                .rounded_lg()
                .px_2()
                .gap_2p5()
                .hover(move |s| s.bg(t.list_hover))
                .child(avatar(&m.name, &id, 36., cx))
                .child(text)
                .child(
                    tool(("copy-member", index), "copy", "复制 Matrix ID")
                        .debug_selector(|| format!("copy-member-{index}"))
                        .small()
                        .on_click(move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(id.clone()))
                        }),
                ),
        )
    }

    fn list(&self, cx: &mut Context<Desktop>) -> Div {
        if self.filtered.is_empty() {
            let message = if self.loading.is_some() {
                "正在加载成员…"
            } else if self.error.is_some() {
                "点击右上角刷新按钮重试"
            } else if self.rows.is_empty() {
                "暂无成员"
            } else {
                "没有匹配的成员"
            };
            return col().flex_1().items_center().justify_center().child(label(
                message,
                14.,
                cx.theme().muted_foreground,
            ));
        }
        let list = uniform_list(
            "member-list",
            self.filtered.len(),
            cx.processor(|this, range: Range<usize>, _, cx| {
                let Screen::Chat(chat) = &this.screen else {
                    return Vec::new();
                };
                let members = &chat.members;
                range
                    .filter_map(|i| members.filtered.get(i).map(|&j| members.item(j, cx)))
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(self.scroll.clone())
        .size_full()
        .on_scroll_wheel(cx.listener(|this, e: &ScrollWheelEvent, w, cx| {
            if e.modifiers.control || e.delta.pixel_delta(px(ROW_HEIGHT)).y == px(0.) {
                return;
            }
            if let Screen::Chat(chat) = &mut this.screen {
                chat.members.schedule_presence(w, cx);
            }
        }));
        div().min_h_0().flex_1().child(list)
    }

    pub fn render(&self, chat: &Workspace, cx: &mut Context<Desktop>) -> Div {
        let t = cx.theme().colors;
        let count = if self.filtered.len() == self.rows.len() {
            format!("{} 人", self.rows.len())
        } else {
            format!("{} / {} 人", self.filtered.len(), self.rows.len())
        };
        let id = self.room.clone();
        let heading = row()
            .debug_selector(|| format!("members-{}-of-{}", self.filtered.len(), self.rows.len()))
            .gap_2()
            .child(title("房间成员", 17., cx).flex_none())
            .when(self.loading.is_none() && self.error.is_none(), |s| {
                s.child(label(count, 13., t.muted_foreground).min_w_0().truncate())
            })
            .child(div().flex_1())
            .child(
                tool(
                    "group-presence",
                    "group-presence",
                    if self.grouped {
                        "按角色排序"
                    } else {
                        "按在线状态分组"
                    },
                )
                .debug_selector(|| "group-presence".into())
                .small()
                .selected(self.grouped)
                .on_click(cx.listener(|this, _, w, cx| {
                    let Screen::Chat(chat) = &mut this.screen else {
                        return;
                    };
                    let members = &mut chat.members;
                    members.grouped = !members.grouped;
                    members.filter(cx);
                    members.scroll.scroll_to_item_strict(0, ScrollStrategy::Top);
                    members.lookup = Lookup::default();
                    members.schedule_presence(w, cx);
                    cx.notify();
                })),
            )
            .child(
                tool(
                    "member-id-visibility",
                    if self.show_mxid { "hide" } else { "eye" },
                    if self.show_mxid {
                        "隐藏 Matrix ID"
                    } else {
                        "显示 Matrix ID"
                    },
                )
                .debug_selector(|| "toggle-mxid".into())
                .small()
                .on_click(cx.listener(|this, _, w, cx| this.set_ids(!this.prefs.show_mxid, w, cx))),
            )
            .child(
                tool("reload-members", "refresh", "刷新成员列表")
                    .small()
                    .loading(self.loading.is_some())
                    .disabled(chat.signing_out)
                    .on_click(
                        cx.listener(move |this, _, w, cx| this.refresh_members(&id, true, w, cx)),
                    ),
            )
            .child(
                tool("close-members", "close", "关闭成员列表  Esc")
                    .small()
                    .on_click(cx.listener(|this, _, w, cx| this.close_drawer(w, cx))),
            );
        col()
            .size_full()
            .bg(t.background)
            .child(
                col()
                    .flex_none()
                    .p_4()
                    .gap_3()
                    .border_b_1()
                    .border_color(t.border)
                    .child(heading)
                    .child(
                        Input::new(&self.query)
                            .prefix(icon("search", 16., t.muted_foreground))
                            .cleanable(true),
                    ),
            )
            .when_some(self.error.as_ref(), |s, error| {
                s.child(
                    label(error.clone(), 13., t.danger)
                        .px_4()
                        .pt_3()
                        .flex_none(),
                )
            })
            .child(self.list(cx))
    }
}

impl Desktop {
    pub(super) fn show_members(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Screen::Chat(chat) = &mut self.screen else {
            return;
        };
        if chat.stopped || chat.signing_out {
            return;
        }
        if chat.drawer.active == Some(Panel::Members) {
            self.close_drawer(window, cx);
            return;
        }
        let Some(active) = &chat.selected else { return };
        let room = active.id.clone();
        chat.drawer.show(Panel::Members);
        let members = &mut chat.members;
        if members.room != room {
            members.timer = None;
            members.room = room.clone();
            members.error = None;
            members.rows.clear();
            members.indices.clear();
            members.filtered.clear();
            members.scroll = UniformListScrollHandle::new();
            members
                .query
                .update(cx, |s, cx| s.set_value("", window, cx));
        }
        members.query.update(cx, |s, cx| s.focus(window, cx));
        self.refresh_members(&room, true, window, cx);
        cx.notify();
    }

    pub(super) fn refresh_members(
        &mut self,
        room: &str,
        explicit: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Screen::Chat(chat) = &mut self.screen else {
            return;
        };
        let panel = &mut chat.members;
        if chat.drawer.active != Some(Panel::Members) || panel.room != room || chat.signing_out {
            return;
        }
        if explicit {
            panel.lookup = Lookup::default();
        }
        // Failed("members") carries no room. Serialize list requests to keep an
        // old room's error from being applied to a newly opened drawer.
        if let Some(request) = &mut panel.loading {
            request.query_presence |= explicit;
            return;
        }
        panel.loading = Some(Load {
            room: room.to_owned(),
            query_presence: explicit,
        });
        panel.error = None;
        self.command(Command::Members(room.to_owned()), window, cx);
    }

    pub(super) fn members_loaded(
        &mut self,
        room: Option<&str>,
        result: Result<Vec<Member>, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Screen::Chat(chat) = &mut self.screen else {
            return;
        };
        let panel = &mut chat.members;
        let Some(request) = &panel.loading else {
            return;
        };
        if room.is_some_and(|id| id != request.room) {
            return;
        }
        let current = request.room == panel.room;
        let query_presence = request.query_presence;
        panel.loading = None;
        if chat.drawer.active != Some(Panel::Members) {
            return;
        }
        if !current {
            let room = panel.room.clone();
            self.refresh_members(&room, true, window, cx);
            return;
        }
        match result {
            Ok(members) => {
                panel.indices = members
                    .iter()
                    .enumerate()
                    .map(|(i, m)| (m.id.clone(), i))
                    .collect();
                panel.rows = members;
                panel.filter(cx);
                if query_presence {
                    panel.schedule_presence(window, cx);
                }
            }
            Err(message) => panel.error = Some(message),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{BATCH, HashMap, Lookup, Member, Presence, matches, px, status, visible_rows};

    #[test]
    fn filters_display_real_and_matrix_names() {
        let user = Member {
            id: "@sam:example.org".into(),
            name: "夏天".into(),
            real_name: Some("Sam Lee".into()),
            role: "成员".into(),
            level: 0,
        };
        assert!(matches(&user, "夏天"));
        assert!(matches(&user, "sam lee"));
        assert!(matches(&user, ":example.org"));
        assert!(!matches(&user, "冬"));
    }

    #[test]
    fn invisible_measurement_rows_are_never_included() {
        assert_eq!(visible_rows(px(-120.), px(240.), 1000), 1..5);
        assert_eq!(visible_rows(px(-160.), px(400.), 4), 2..4);
    }

    #[test]
    fn presence_needs_visible_missing_ids_and_a_new_intent() {
        let ids: Vec<_> = (0..45).map(|i| format!("@m{i}:example.org")).collect();
        let known = HashMap::from([(ids[0].clone(), Presence::Offline)]);
        let mut lookup = Lookup::default();
        let first = lookup.missing(px(0.), ids.iter(), &known);
        assert_eq!(first.len(), BATCH);
        assert!(!first.contains(&ids[0]));
        assert!(lookup.missing(px(0.), ids.iter().rev(), &known).is_empty());
        let second = lookup.missing(px(-160.), ids[2..].iter(), &known);
        assert!(second.iter().all(|id| !first.contains(id)));
        assert_ne!(status(None), status(Some(Presence::Offline)));
    }
}
