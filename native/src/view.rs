//! Project SDK rows after applying each batch, retaining the core's stable item IDs.
use sable_core::{
    api::rooms::RoomKind,
    protocol::{
        LatestEventKind, RoomListItemView, RoomStateView, SendStateView,
        TimelineItemContentView as Content, TimelineItemView, TimelineVisibility,
    },
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Room {
    pub id: String,
    pub name: String,
    pub alias: Option<String>,
    pub direct_targets: Vec<String>,
    pub preview: String,
    pub unread: u32,
    pub encrypted: Option<bool>,
    pub timestamp: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Quote {
    pub event: String,
    pub name: String,
    pub body: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reaction {
    pub key: String,
    pub senders: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub can_pin: bool,
    pub notices: Vec<(u64, String)>,
    pub receipts: Vec<(String, Option<u64>)>,
    pub revision: Option<String>,
    pub edit_html: Option<std::sync::Arc<str>>,
    pub rich: Option<std::sync::Arc<crate::rich::RichBody>>,
    pub transaction: Option<String>,
    pub reply: Option<Quote>,
    pub reactions: Vec<Reaction>,
    pub can_react: bool,
    pub can_remove_reaction: bool,
    pub edited: bool,
    pub editable: bool,
    pub redactable: bool,
    pub forwardable: bool,
    pub forwarded: bool,
    pub removed: bool,
    pub link: Option<String>,
    pub event: Option<String>,
    pub id: String,
    pub sender: String,
    pub name: String,
    pub body: String,
    pub timestamp: u64,
    pub pending: bool,
    pub failed: bool,
    pub image: bool,
}

impl Line {
    pub fn edit_source(&self) -> Option<String> {
        crate::edit_source::restore(&self.body, self.edit_html.as_deref().unwrap_or_default())
    }
}

pub fn rooms(rows: &[RoomListItemView]) -> Vec<Room> {
    let mut result: Vec<_> = rows
        .iter()
        .filter(|row| {
            matches!(row.state, RoomStateView::Joined)
                && !matches!(row.room_kind, Some(RoomKind::Space))
        })
        .map(|row| {
            let latest = row.latest_event.as_ref();
            let preview = latest
                .map(|item| {
                    use LatestEventKind::*;
                    let body = if item.body.is_empty() {
                        match item.kind {
                            Text => "",
                            Image => "[图片]",
                            Video => "[视频]",
                            Audio => "[音频]",
                            Voice => "[语音]",
                            File => "[文件]",
                            Sticker => "[贴纸]",
                            Location => "[位置]",
                            Poll => "[投票]",
                        }
                    } else {
                        &item.body
                    };
                    let body = body
                        .chars()
                        .take(180)
                        .collect::<String>()
                        .replace(['\r', '\n'], " ");
                    if let Some(sender) = &item.sender_label {
                        format!("{sender} · {body}")
                    } else {
                        body
                    }
                })
                .unwrap_or_default();
            Room {
                id: row.room_id.to_string(),
                name: row.display_name.clone(),
                alias: row.canonical_alias.clone(),
                direct_targets: row.direct_targets.iter().map(ToString::to_string).collect(),
                preview,
                unread: row.unread.max(u32::from(row.marked_unread)),
                encrypted: row.encrypted,
                timestamp: latest.and_then(|item| item.timestamp).unwrap_or_default(),
            }
        })
        .collect();
    result.sort_by_key(|room| std::cmp::Reverse(room.timestamp));
    result
}

pub(crate) fn removed(item: &TimelineItemView) -> bool {
    item.redacted_on_ban == Some(true) || matches!(item.content, Content::Redacted { .. })
}

pub(crate) fn can_redact(
    item: &TimelineItemView,
    permissions: Option<&sable_core::protocol::RoomPermissionsView>,
) -> bool {
    !removed(item)
        && item.event_id.is_some()
        && item.redactable
        && permissions.is_some_and(|power| {
            if item.is_own {
                power.can_redact_own
            } else {
                power.can_redact_others
            }
        })
}

fn quote(reply: &sable_core::protocol::ReplyView) -> Quote {
    use sable_core::protocol::ReplyFallbackView as Fallback;
    Quote {
        event: reply.event_id.to_string(),
        name: reply
            .sender_name
            .clone()
            .or_else(|| reply.sender.as_ref().map(ToString::to_string))
            .unwrap_or_else(|| "原消息".into()),
        body: reply
            .body
            .clone()
            .unwrap_or_else(|| match reply.fallback.as_ref() {
                Some(Fallback::Redacted) => "原消息已撤回".into(),
                Some(Fallback::Reaction { key }) => format!("回应 {key}"),
                Some(Fallback::Redaction) => "已撤回消息".into(),
                Some(Fallback::VerificationRequest) => "设备验证".into(),
                _ => "查看原消息".into(),
            }),
    }
}

pub(crate) fn formatted(item: &TimelineItemView) -> Option<&str> {
    if removed(item) {
        return None;
    }
    match &item.content {
        Content::Message { html, .. } | Content::Gallery { html, .. } => Some(html.as_str()),
        Content::Image {
            html,
            spoiler: None,
            ..
        }
        | Content::File { html, .. }
        | Content::Audio { html, .. }
        | Content::Video { html, .. } => html.as_deref(),
        _ => None,
    }
}

pub(crate) fn line(
    cache: &mut crate::rich::Cache,
    item: &TimelineItemView,
    room: Option<&sable_core::ruma::RoomId>,
    permissions: Option<&sable_core::protocol::RoomPermissionsView>,
    show_events: bool,
) -> Option<Line> {
    if matches!(item.visibility, TimelineVisibility::Hidden) {
        return None;
    }
    let sender = item.sender.as_ref()?.to_string();
    let name = item
        .per_message_profile
        .as_ref()
        .and_then(|profile| profile.display_name.as_ref())
        .or(item.sender_name.as_ref())
        .filter(|name| !name.trim().is_empty())
        .unwrap_or(&sender)
        .clone();
    let mut image = false;
    let mut notices = vec![];
    let body = if item.redacted_on_ban == Some(true) {
        "消息已删除".into()
    } else {
        match &item.content {
            Content::Message { body, .. }
            | Content::Cute { body, .. }
            | Content::Sticker { body, .. }
            | Content::Location { body, .. }
            | Content::LiveLocation { body, .. }
            | Content::Gallery { body, .. } => body.clone(),
            Content::Image {
                filename,
                caption,
                spoiler,
                ..
            } => {
                image = true;
                if spoiler.is_some() {
                    "[隐藏图片]".into()
                } else {
                    caption.as_ref().unwrap_or(filename).clone()
                }
            }
            Content::Audio {
                filename, caption, ..
            } => format!("[音频] {}", caption.as_ref().unwrap_or(filename)),
            Content::Video {
                filename, caption, ..
            } => format!("[视频] {}", caption.as_ref().unwrap_or(filename)),
            Content::File {
                filename, caption, ..
            } => format!("[文件] {}", caption.as_ref().unwrap_or(filename)),
            Content::Poll { poll } => format!("[投票] {}", poll.question),
            Content::Redacted { .. } => "消息已撤回".into(),
            Content::UnableToDecrypt { .. } => "暂时无法解密这条消息".into(),
            Content::CallInvite => "通话邀请".into(),
            Content::Membership { .. }
            | Content::ProfileChange { .. }
            | Content::StateEvent { .. }
                if show_events =>
            {
                let event = room_event(&name, &item.content)?;
                notices.push((item.timestamp, event.clone()));
                event
            }
            Content::VerificationRequest => "设备验证请求".into(),
            Content::Malformed { .. } | Content::Unsupported { .. } => "无法显示此消息".into(),
            _ => return None,
        }
    };
    let mut body = body;
    let html = formatted(item).unwrap_or_default();
    let unavailable = matches!(item.content, Content::Message { .. })
        && crate::rich::bridge_placeholder(&sender, &body, html);
    let rich = if unavailable {
        body = "合并转发的聊天记录\n桥接服务只发来了占位文字，请在原聊天应用中查看。".into();
        None
    } else {
        let rich = cache.project(html);
        if rich.is_none() && html.contains("data-mx-spoiler") {
            body = "此消息包含隐藏内容，无法安全显示".into();
        }
        rich
    };
    let removed = removed(item);
    let remote = !removed && item.event_id.is_some();
    let editable = remote
        && item.is_own
        && item.forwarded.is_none()
        && matches!(item.content, Content::Message { .. })
        && permissions.is_some_and(|power| power.can_post);
    Some(Line {
        can_pin: remote && permissions.is_some_and(|p| p.can_pin),
        notices,
        receipts: item
            .read_by
            .iter()
            .map(|id| {
                (
                    id.to_string(),
                    item.read_timestamps.get(id.as_str()).copied(),
                )
            })
            .collect(),
        edit_html: (editable && !html.starts_with("<span data-plain-body>")).then(|| html.into()),
        revision: item.revision.as_ref().map(ToString::to_string),
        rich,
        can_react: remote && permissions.is_some_and(|power| power.can_react),
        can_remove_reaction: remote && permissions.is_some_and(|power| power.can_redact_own),
        transaction: item.transaction_id.clone(),
        reply: if removed {
            None
        } else {
            item.in_reply_to.as_ref().map(quote)
        },
        reactions: if removed {
            vec![]
        } else {
            item.reactions
                .iter()
                .map(|r| Reaction {
                    key: r.key.clone(),
                    senders: r.senders.iter().map(ToString::to_string).collect(),
                })
                .collect()
        },
        edited: remote && matches!(item.content, Content::Message { edited: true, .. }),
        editable,
        redactable: can_redact(item, permissions),
        forwardable: remote
            && item.forwardable
            && !matches!(item.content, Content::UnableToDecrypt { .. }),
        forwarded: !removed && item.forwarded.is_some(),
        removed,
        link: room
            .zip(item.event_id.as_ref())
            .map(|(r, e)| r.matrix_to_event_uri(e.clone()).to_string()),
        event: item.event_id.as_ref().map(ToString::to_string),
        id: item.id.clone(),
        sender,
        name,
        body,
        timestamp: item.timestamp,
        pending: matches!(item.send_state, Some(SendStateView::Sending { .. })),
        failed: matches!(item.send_state, Some(SendStateView::Failed { .. })),
        image,
    })
}

fn room_event(sender: &str, content: &Content) -> Option<String> {
    use sable_core::protocol::{MembershipChangeView as M, StateChangeView as S};
    Some(match content {
        Content::Membership {
            user_id,
            change,
            display_name,
            reason,
            ..
        } => {
            let member = display_name
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| user_id.as_str());
            let mut text = match change {
                M::Joined => format!("{member} 加入了房间"),
                M::Left => format!("{member} 离开了房间"),
                M::Banned | M::KickedAndBanned => format!("{sender} 封禁了 {member}"),
                M::Unbanned => format!("{sender} 解除了对 {member} 的封禁"),
                M::Kicked => format!("{sender} 移除了 {member}"),
                M::Invited => format!("{sender} 邀请了 {member}"),
                M::InvitationAccepted => format!("{member} 接受了邀请"),
                M::InvitationRejected => format!("{member} 拒绝了邀请"),
                M::InvitationRevoked => format!("{sender} 撤销了对 {member} 的邀请"),
                M::Knocked => format!("{member} 申请加入"),
                M::KnockAccepted => format!("{sender} 批准了 {member} 的申请"),
                M::KnockRetracted => format!("{member} 撤销了申请"),
                M::KnockDenied => format!("{sender} 拒绝了 {member} 的申请"),
                M::Other => return None,
            };
            if let Some(reason) = reason.as_deref().filter(|s| !s.trim().is_empty()) {
                text.push_str(" · ");
                text.push_str(reason);
            }
            text
        }
        Content::ProfileChange {
            display_name,
            avatar,
            ..
        } => match display_name {
            Some(name) => format!(
                "{sender} 修改了昵称 · {}",
                name.new.as_deref().unwrap_or("已清除")
            ),
            None if avatar.is_some() => format!("{sender} 修改了头像"),
            _ => return None,
        },
        Content::StateEvent {
            event_type, change, ..
        } => match change {
            Some(S::RoomName { name, .. }) => format!(
                "{sender} 修改了房间名称 · {}",
                name.as_deref().unwrap_or("已清除")
            ),
            Some(S::RoomTopic { .. }) => format!("{sender} 修改了房间主题"),
            Some(S::RoomAvatar { .. }) => format!("{sender} 修改了房间头像"),
            Some(S::PinnedEvents { total, .. }) => format!("{sender} 更新了置顶消息 · {total} 条"),
            Some(S::CallMembership { joined }) => {
                format!("{sender} {}通话", if *joined { "加入" } else { "离开" })
            }
            Some(S::RoomRules { .. }) => format!("{sender} 更新了房间规则"),
            None => match event_type.as_str() {
                "m.room.encryption" => format!("{sender} 开启了端到端加密"),
                "m.room.join_rules" => format!("{sender} 修改了加入方式"),
                "m.room.history_visibility" => format!("{sender} 修改了历史可见范围"),
                "m.room.power_levels" => format!("{sender} 修改了房间权限"),
                "m.room.create" => format!("{sender} 创建了房间"),
                _ => return None,
            },
        },
        _ => return None,
    })
}
