//! Native message operations. Keep Matrix relations and edit/redaction rules in
//! the shared core; the shell only accepts references to visible timeline events.
use crate::{
    client::{Client, failure},
    view,
};
use anyhow::{Context, Result, ensure};
use sable_core::{
    api::{
        members::PermissionsParams,
        messages::{CancelSendParams, EditParams, ReactParams, RedactParams, RetrySendParams},
        timeline::EditHistoryParams,
    },
    protocol::{
        RoomPermissionsView, SubscriptionId, TimelineItemContentView as Content, TimelineItemView,
    },
    ruma::{EventId, OwnedEventId, RoomId},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Version {
    pub timestamp: u64,
    pub body: String,
    pub rich: Option<std::sync::Arc<crate::rich::RichBody>>,
}

fn sent(item: &TimelineItemView) -> Result<OwnedEventId> {
    ensure!(!view::removed(item), "消息已经撤回");
    item.event_id.clone().context("消息尚未发送完成")
}

impl Client {
    pub(crate) async fn permissions(&self, room: &str) -> Result<RoomPermissionsView> {
        self.core
            .run(PermissionsParams {
                room_id: RoomId::parse(room).context("房间 ID 无效")?,
            })
            .await
            .map_err(failure)
    }

    pub async fn reply(&self, room: &str, event: &str, body: String) -> Result<()> {
        self.send_text(
            room,
            body,
            Some(EventId::parse(event).context("原消息 ID 无效")?),
        )
        .await
    }

    pub async fn edit(&self, room: &str, item: &TimelineItemView, body: String) -> Result<()> {
        ensure!(
            item.is_own && item.forwarded.is_none(),
            "只能编辑自己发送的原始消息"
        );
        let Content::Message { msgtype, .. } = &item.content else {
            anyhow::bail!("暂不支持编辑这种消息")
        };
        let content = sable_model::markdown::markdown_to_content(&body, &[], None);
        ensure!(!content.body.trim().is_empty(), "编辑后的消息不能为空");
        self.core
            .run(EditParams {
                room_id: RoomId::parse(room).context("房间 ID 无效")?,
                event_id: Some(sent(item)?),
                transaction_id: None,
                body: content.body,
                formatted: content.formatted_body,
                kind: *msgtype,
                media_caption: false,
                thread_root: item.thread_root.clone(),
                mentions: vec![],
                mentions_room: false,
                persona: item.per_message_profile.clone(),
                forum_title: item.forum_title.clone(),
            })
            .await
            .map_err(failure)
    }

    pub async fn react(
        &self,
        room: &str,
        item: &TimelineItemView,
        key: String,
        subscription: Option<SubscriptionId>,
    ) -> Result<()> {
        ensure!(!key.trim().is_empty(), "请选择表情");
        self.core
            .run(ReactParams {
                room_id: RoomId::parse(room).context("房间 ID 无效")?,
                event_id: sent(item)?,
                key,
                source_pack: None,
                shortcode: None,
                thread_root: None,
                subscription,
                persona: None,
            })
            .await
            .map_err(failure)
    }

    pub async fn redact(
        &self,
        room: &str,
        item: &TimelineItemView,
        reason: Option<String>,
    ) -> Result<()> {
        let permissions = self.permissions(room).await?;
        ensure!(
            view::can_redact(item, Some(&permissions)),
            "没有撤回此消息的权限"
        );
        self.core
            .run(RedactParams {
                room_id: RoomId::parse(room).context("房间 ID 无效")?,
                event_id: sent(item)?,
                reason: reason.filter(|s| !s.trim().is_empty()),
                thread_root: item.thread_root.clone(),
            })
            .await
            .map_err(failure)
    }

    pub async fn history(&self, room: &str, event: &str) -> Result<Vec<Version>> {
        let versions = self
            .core
            .run(EditHistoryParams {
                room_id: RoomId::parse(room).context("房间 ID 无效")?,
                event_id: EventId::parse(event).context("消息 ID 无效")?,
            })
            .await
            .map_err(failure)?;
        Ok(versions
            .into_iter()
            .map(|version| Version {
                timestamp: version.timestamp,
                body: version.body,
                rich: crate::rich::parse(&version.html).map(std::sync::Arc::new),
            })
            .collect())
    }

    pub(crate) async fn resolve_failed(
        &self,
        room: &str,
        item: &TimelineItemView,
        retry: bool,
    ) -> Result<()> {
        ensure!(
            item.is_own
                && item.event_id.is_none()
                && matches!(
                    item.send_state,
                    Some(sable_core::protocol::SendStateView::Failed { .. })
                ),
            "消息状态已更新"
        );
        let transaction_id = item.transaction_id.clone().context("待发消息已不存在")?;
        let room_id = RoomId::parse(room).context("房间 ID 无效")?;
        let thread_root = item.thread_root.clone();
        if retry {
            self.core
                .run(RetrySendParams {
                    room_id,
                    transaction_id,
                    thread_root,
                })
                .await
                .map_err(failure)?;
        } else {
            let cancelled = self
                .core
                .run(CancelSendParams {
                    room_id,
                    transaction_id,
                    thread_root,
                })
                .await
                .map_err(failure)?;
            ensure!(cancelled, "该消息已发送或不在队列中");
        }
        Ok(())
    }
}
