//! Account bookmarks and notification history are private to the session.
//! Pins are room state. Joining and rejecting are valid only for fresh invites.
use crate::client::failure;
use anyhow::{Context, Result, ensure};
pub use sable_core::api::notifications::InboxFilter;
use sable_core::{
    Core,
    api::{
        account::{BookmarksParams, SetBookmarkParams},
        members::{DenyKnockParams, JoinRequestsParams, MemberParams, PermissionsParams},
        notifications::InboxParams,
        rooms::{InviteParams, JoinParams, LeaveParams, ListItemParams},
        timeline::{EventItemsParams, PinnedEventsParams, SetPinnedParams},
    },
    protocol::{
        MembershipView, RoomListItemView, RoomStateView, TimelineItemContentView as Content,
    },
    ruma::{EventId, RoomId, UserId},
};
use std::{
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Notifications(InboxFilter),
    Bookmarks,
    Pins,
    Invites,
    Knocks,
}

#[derive(Clone, Debug)]
pub enum Kind {
    Event {
        event: String,
        read: bool,
    },
    Invite,
    Knock {
        user: String,
        can_accept: bool,
        can_deny: bool,
    },
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub room: String,
    pub title: String,
    pub text: String,
    pub stamp: u64,
    pub kind: Kind,
}

#[derive(Default)]
pub struct Page {
    pub items: Vec<Entry>,
    pub more: bool,
    pub incomplete: bool,
}

#[derive(Clone, Debug)]
pub enum Change {
    Bookmark {
        room: String,
        event: String,
        value: bool,
    },
    Pin {
        room: String,
        event: String,
        value: bool,
    },
    Invite {
        room: String,
        accept: bool,
    },
    Knock {
        room: String,
        user: String,
        accept: bool,
    },
}
pub enum Request {
    Load {
        tab: Tab,
        room: Option<String>,
        before: Option<u64>,
    },
    Check {
        room: String,
        event: String,
        pin: bool,
    },
    Change(Change),
}

pub enum Response {
    Page(Page),
    Confirm(Change),
    Updated,
}
pub type Reply = tokio::sync::oneshot::Sender<Result<Response, String>>;

pub fn invitations(rooms: &[RoomListItemView]) -> Page {
    Page {
        items: rooms
            .iter()
            .filter(|r| matches!(r.state, RoomStateView::Invited))
            .map(|room| Entry {
                room: room.room_id.to_string(),
                title: room.display_name.clone(),
                text: room.room_id.to_string(),
                stamp: 0,
                kind: Kind::Invite,
            })
            .collect(),
        ..Default::default()
    }
}

async fn pinned(core: &Arc<Core>, room: &str) -> Result<Vec<String>> {
    core.run(PinnedEventsParams {
        room_id: RoomId::parse(room)?,
    })
    .await
    .map_err(failure)
}

async fn load(
    core: &Arc<Core>,
    tab: Tab,
    room: Option<String>,
    before: Option<u64>,
) -> Result<Page> {
    let mut page = Page::default();
    match tab {
        Tab::Invites => anyhow::bail!("邀请来自当前会话列表"),
        Tab::Notifications(filter) => {
            let response = core
                .run(InboxParams {
                    filter,
                    include_read: true,
                    limit: 40,
                    before_ts: before,
                    room_id: None,
                    query: None,
                })
                .await
                .map_err(failure)?;
            page.more = response.has_more;
            page.items = response
                .items
                .into_iter()
                .map(|item| Entry {
                    room: item.room_id,
                    title: item.sender_name.unwrap_or(item.sender),
                    text: if item.encrypted {
                        "加密消息".into()
                    } else {
                        item.body.unwrap_or_else(|| "查看消息".into())
                    },
                    stamp: item.ts,
                    kind: Kind::Event {
                        event: item.event_id,
                        read: item.read,
                    },
                })
                .collect();
        }
        Tab::Bookmarks => {
            page.items = core
                .run(BookmarksParams {})
                .await
                .map_err(failure)?
                .into_iter()
                .map(|item| Entry {
                    room: item.room_id,
                    title: item.room_name.or(item.sender).unwrap_or_default(),
                    text: item.body_preview.unwrap_or_else(|| "查看收藏的消息".into()),
                    stamp: item.event_ts,
                    kind: Kind::Event {
                        event: item.event_id,
                        read: true,
                    },
                })
                .collect();
        }
        Tab::Pins => {
            let room = room.context("请先选择房间")?;
            let room_id = RoomId::parse(&room)?;
            let ids = pinned(core, &room).await?;
            let mut indexed = std::collections::HashMap::new();
            for chunk in ids.chunks(20) {
                let event_ids = chunk
                    .iter()
                    .filter_map(|s| EventId::parse(s).ok())
                    .collect();
                let Ok(entries) = core
                    .run(EventItemsParams {
                        room_id: room_id.clone(),
                        event_ids,
                    })
                    .await
                else {
                    page.incomplete = true;
                    continue;
                };
                for item in entries {
                    let Some(id) = item.event_id else { continue };
                    let body = if item.redacted_on_ban == Some(true) {
                        "消息已移除".into()
                    } else {
                        match item.content {
                            Content::Message { body, .. } => body,
                            Content::Redacted { .. } => "消息已撤回".into(),
                            Content::UnableToDecrypt { .. } => "暂时无法解密".into(),
                            _ => "查看置顶消息".into(),
                        }
                    };
                    indexed.insert(
                        id.to_string(),
                        (
                            item.sender_name
                                .or_else(|| item.sender.map(|s| s.to_string()))
                                .unwrap_or_default(),
                            body,
                            item.timestamp,
                        ),
                    );
                }
            }
            page.items = ids
                .into_iter()
                .map(|event| {
                    let (title, text, stamp) = indexed
                        .remove(&event)
                        .unwrap_or_else(|| ("置顶消息".into(), event.clone(), 0));
                    Entry {
                        room: room.clone(),
                        title,
                        text,
                        stamp,
                        kind: Kind::Event { event, read: true },
                    }
                })
                .collect();
        }
        Tab::Knocks => {
            let list = core.run(JoinRequestsParams {}).await.map_err(failure)?;
            page.incomplete = list.failed;
            for r in list.rooms {
                for user in r.members {
                    let id = user.user_id.to_string();
                    page.items.push(Entry {
                        room: r.room_id.to_string(),
                        title: user.display_name.unwrap_or_else(|| id.clone()),
                        text: id.clone(),
                        stamp: user.member_ts.unwrap_or(0),
                        kind: Kind::Knock {
                            user: id,
                            can_accept: r.permissions.can_invite,
                            can_deny: r.permissions.can_kick,
                        },
                    });
                }
            }
        }
    }
    Ok(page)
}

pub async fn execute(core: &Arc<Core>, request: Request) -> Result<Response> {
    let change = match request {
        Request::Load { tab, room, before } => {
            return Ok(Response::Page(load(core, tab, room, before).await?));
        }
        Request::Check { room, event, pin } => {
            let action = if pin {
                let selected = pinned(core, &room).await?.contains(&event);
                Change::Pin {
                    room,
                    event,
                    value: !selected,
                }
            } else {
                let selected = core
                    .run(BookmarksParams {})
                    .await
                    .map_err(failure)?
                    .iter()
                    .any(|b| b.room_id == room && b.event_id == event);
                Change::Bookmark {
                    room,
                    event,
                    value: !selected,
                }
            };
            return Ok(Response::Confirm(action));
        }
        Request::Change(change) => change,
    };
    match change {
        Change::Bookmark { room, event, value } => {
            let room_id = RoomId::parse(room)?;
            let event_id = EventId::parse(event)?;
            let now_ms = SystemTime::now()
                .duration_since(UNIX_EPOCH)?
                .as_millis()
                .try_into()?;
            core.run(SetBookmarkParams {
                room_id,
                event_id,
                bookmarked: value,
                now_ms,
            })
            .await
            .map_err(failure)?;
        }
        Change::Pin { room, event, value } => {
            let room_id = RoomId::parse(room)?;
            let event_id = EventId::parse(event)?;
            let permissions = core
                .run(PermissionsParams {
                    room_id: room_id.clone(),
                })
                .await
                .map_err(failure)?;
            ensure!(permissions.can_pin, "没有修改置顶的权限");
            core.run(SetPinnedParams {
                room_id,
                event_id,
                pinned: value,
            })
            .await
            .map_err(failure)?;
        }
        Change::Invite { room, accept } => {
            let room_id = RoomId::parse(&room)?;
            let status = core
                .run(ListItemParams {
                    room_id: room_id.clone(),
                })
                .await
                .map_err(failure)?;
            ensure!(
                matches!(status.state, RoomStateView::Invited),
                "房间邀请状态已变化，请刷新"
            );
            if accept {
                core.run(JoinParams {
                    address: room,
                    via: vec![],
                })
                .await
                .map_err(failure)?;
            } else {
                core.run(LeaveParams { room_id }).await.map_err(failure)?;
            }
        }
        Change::Knock { room, user, accept } => {
            let room_id = RoomId::parse(room)?;
            let user_id = UserId::parse(user)?;
            let permissions = core
                .run(PermissionsParams {
                    room_id: room_id.clone(),
                })
                .await
                .map_err(failure)?;
            ensure!(
                if accept {
                    permissions.can_invite
                } else {
                    permissions.can_kick
                },
                "没有处理申请的权限"
            );
            let member = core
                .run(MemberParams {
                    room_id: room_id.clone(),
                    user_id: user_id.clone(),
                })
                .await
                .map_err(failure)?;
            ensure!(
                member.is_some_and(|m| matches!(m.membership, MembershipView::Knock)),
                "申请状态已变化，请刷新"
            );
            if accept {
                core.run(InviteParams { room_id, user_id })
                    .await
                    .map_err(failure)?;
            } else {
                core.run(DenyKnockParams { room_id, user_id })
                    .await
                    .map_err(failure)?;
            }
        }
    }
    Ok(Response::Updated)
}
