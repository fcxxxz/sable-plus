use super::timeline::Conversation;
use super::*;
use gpui_component::menu::{DropdownMenu, PopupMenu, PopupMenuItem};
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Operation {
    Bookmark,
    Pin,
    Reply,
    Edit,
    Copy,
    Link,
    History,
    Forward,
    Select,
    Retry,
    Discard,
    Redact,
}

use Operation::*;

impl Operation {
    fn label(self) -> (&'static str, &'static str) {
        match self {
            Bookmark => ("个人收藏…", "bookmark"),
            Pin => ("房间置顶…", "pin"),
            Reply => ("回复", "reply"),
            Edit => ("编辑", "edit"),
            Copy => ("复制消息", "copy"),
            Link => ("复制消息链接", "link"),
            History => ("查看编辑记录", "older"),
            Forward => ("转发", "forward"),
            Select => ("多选", "select"),
            Retry => ("重新发送", "refresh"),
            Discard => ("丢弃消息", "trash"),
            Redact => ("撤回消息", "trash"),
        }
    }

    pub(super) fn allowed(self, line: &Line, chat: &Workspace, active: &Conversation) -> bool {
        let remote = line.event.is_some() && !line.removed && !line.failed && !line.pending;
        let write = !chat.locked && !chat.busy() && !active.unavailable;
        match self {
            Bookmark => write && remote && !chat.inbox.changing,
            Pin => write && remote && line.can_pin && !chat.inbox.changing,
            Reply => write && remote && active.mode.edit.is_none(),
            Edit => write && remote && line.editable && active.mode.edit.is_none(),
            Copy => !line.removed && !line.body.is_empty(),
            Link => line.link.is_some(),
            History => {
                remote
                    && line.edited
                    && !chat.stopped
                    && !chat.signing_out
                    && active.history_request.is_none()
            }
            Forward | Select => write && remote && line.forwardable && chat.forwarding.is_none(),
            Retry | Discard => {
                write
                    && line.sender == chat.user
                    && line.failed
                    && !line.pending
                    && line.event.is_none()
                    && line.transaction.is_some()
            }
            Redact => write && remote && line.redactable,
        }
    }
}

/// Virtualized rows may be replaced while a menu is open. Resolve clicks by
/// editor and stable timeline item ID, never by the old list index.
pub(super) struct MessageMenu {
    pub view: WeakEntity<Desktop>,
    pub editor: EntityId,
    pub id: String,
    items: Vec<Operation>,
    pub react: bool,
}

impl MessageMenu {
    pub fn new(
        line: &Line,
        chat: &Workspace,
        active: &Conversation,
        cx: &Context<Desktop>,
    ) -> Rc<Self> {
        let items = [
            Reply, Edit, Copy, Link, History, Forward, Bookmark, Pin, Select, Retry, Discard,
            Redact,
        ]
        .into_iter()
        .filter(|op| op.allowed(line, chat, active))
        .collect();
        Rc::new(Self {
            view: cx.weak_entity(),
            editor: active.compose.entity_id(),
            id: line.id.clone(),
            items,
            react: line.event.is_some()
                && !line.removed
                && !line.pending
                && !line.failed
                && !chat.locked
                && !chat.busy()
                && !active.unavailable,
        })
    }

    pub fn empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn click(
        self: &Rc<Self>,
        op: Operation,
    ) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        let target = self.clone();
        move |_, w, cx| {
            let _ = target
                .view
                .update(cx, |this, cx| this.perform(&target, op, w, cx));
        }
    }

    pub fn menu(self: &Rc<Self>, mut menu: PopupMenu) -> PopupMenu {
        menu = menu.min_w(px(160.));
        for &op in &self.items {
            let (text, glyph) = op.label();
            if matches!(op, Redact | Discard) {
                menu = menu.separator();
            }
            menu = menu.item(
                PopupMenuItem::new(text)
                    .icon(Icon::default().path(glyph))
                    .on_click(self.click(op)),
            );
        }
        menu
    }

    pub fn tools(self: &Rc<Self>, line: &Line, user: &str) -> Div {
        let menu = self.clone();
        let anchor = if line.sender == user {
            Corner::TopRight
        } else {
            Corner::TopLeft
        };
        let mut tools = row().gap_0p5().flex_none();
        if line.failed {
            if self.items.contains(&Retry) {
                tools = tools.child(self.quick(Retry)).child(self.quick(Discard));
            }
        } else {
            tools = tools.opacity(0.).group_hover("message", |s| s.opacity(1.));
            if self.items.contains(&Reply) {
                tools = tools.child(self.quick(Reply));
            }
            if self.react && line.can_react {
                tools = tools.child(self.picker(line, user, anchor));
            }
            if self.items.contains(&Copy) {
                tools = tools.child(self.quick(Copy));
            }
        }
        tools.when(!self.empty(), |s| {
            s.child(
                tool("more", "more", "更多操作")
                    .xsmall()
                    .tab_stop(false)
                    .dropdown_menu_with_anchor(anchor, move |popup, _, _| menu.menu(popup)),
            )
        })
    }

    fn quick(self: &Rc<Self>, op: Operation) -> Button {
        let (text, glyph) = op.label();
        tool(glyph, glyph, text)
            .debug_selector(|| format!("message-{glyph}"))
            .xsmall()
            .tab_stop(false)
            .on_click(self.click(op))
    }
}
