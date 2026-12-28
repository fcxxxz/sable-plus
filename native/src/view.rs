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
    pub preview: String,
    pub unread: u32,
    pub encrypted: Option<bool>,
    pub timestamp: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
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

pub fn line(item: &TimelineItemView) -> Option<Line> {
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
            Content::VerificationRequest => "设备验证请求".into(),
            Content::Malformed { .. } | Content::Unsupported { .. } => "无法显示此消息".into(),
            _ => return None,
        }
    };
    Some(Line {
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
