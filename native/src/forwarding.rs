//! Validate the entire selection before the first Matrix request. Confirmation
//! is a snapshot, not a boolean that can accidentally survive a target change.
use std::collections::{HashMap, HashSet};

use anyhow::{Context, Result, ensure};
use sable_core::{
    api::messages::{CheckedForwardParams, ForwardParams},
    protocol::{TimelineItemContentView, TimelineItemView},
    ruma::{EventId, RoomId},
};

use crate::{
    client::{Client, failure},
    view::Room,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ForwardRequest {
    pub room: String,
    pub events: Vec<String>,
    pub revisions: std::collections::BTreeMap<String, String>,
    pub targets: Vec<String>,
    pub include_metadata: bool,
    pub confirmation: Option<ForwardConfirmation>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ForwardConfirmation {
    source: (String, Option<bool>),
    events: Vec<String>,
    revisions: std::collections::BTreeMap<String, String>,
    targets: Vec<(String, Option<bool>)>,
    include_metadata: bool,
    pub unprotected: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ForwardReport {
    pub room: String,
    pub sent: usize,
    pub failures: Vec<ForwardFailure>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ForwardFailure {
    pub event: String,
    pub target: String,
    pub message: String,
}

fn nonempty_unique(ids: &[String]) -> bool {
    !ids.is_empty() && ids.iter().collect::<HashSet<_>>().len() == ids.len()
}

impl ForwardRequest {
    pub fn required_confirmation(&self, rooms: &[Room]) -> Result<Option<ForwardConfirmation>> {
        ensure!(
            nonempty_unique(&self.events),
            "请选择要转发的消息，不能重复选择"
        );
        ensure!(
            nonempty_unique(&self.targets),
            "请选择接收会话，不能重复选择"
        );
        let by_id: HashMap<_, _> = rooms.iter().map(|r| (r.id.as_str(), r.encrypted)).collect();
        let source = *by_id.get(self.room.as_str()).context("原会话已不可用")?;
        let mut unprotected = Vec::new();
        let mut targets = Vec::with_capacity(self.targets.len());
        for id in &self.targets {
            let encrypted = *by_id
                .get(id.as_str())
                .context("接收会话已不可用，请重新选择")?;
            if source != Some(false) && encrypted != Some(true) {
                unprotected.push(id.clone());
            }
            targets.push((id.clone(), encrypted));
        }
        Ok((!unprotected.is_empty()).then(|| ForwardConfirmation {
            source: (self.room.clone(), source),
            targets,
            events: self.events.clone(),
            revisions: self.revisions.clone(),
            include_metadata: self.include_metadata,
            unprotected,
        }))
    }

    fn validate(&self, rooms: &[Room]) -> Result<()> {
        let required = self.required_confirmation(rooms)?;
        ensure!(
            required == self.confirmation,
            "接收范围或加密状态已改变，请重新确认转发"
        );
        Ok(())
    }
}

pub(crate) struct Batch {
    room_id: sable_core::ruma::OwnedRoomId,
    targets: Vec<sable_core::ruma::OwnedRoomId>,
    events: Vec<(
        sable_core::ruma::OwnedEventId,
        Option<sable_core::ruma::OwnedEventId>,
    )>,
    include_metadata: bool,
    confirmation: Option<ForwardConfirmation>,
}

impl Client {
    pub async fn forward(
        &self,
        request: &ForwardRequest,
        rooms: &[Room],
        items: &[TimelineItemView],
    ) -> Result<ForwardReport> {
        Ok(Batch::prepare(request, rooms, items)?
            .send(&self.core)
            .await)
    }
}

impl Batch {
    pub fn prepare(
        request: &ForwardRequest,
        rooms: &[Room],
        items: &[TimelineItemView],
    ) -> Result<Self> {
        request.validate(rooms)?;
        let room_id = RoomId::parse(&request.room).context("原房间 ID 无效")?;
        let targets = request
            .targets
            .iter()
            .map(RoomId::parse)
            .collect::<Result<Vec<_>, _>>()
            .context("接收房间 ID 无效")?;
        let items: HashMap<_, _> = items
            .iter()
            .filter_map(|i| Some((i.event_id.as_ref()?.as_str(), i)))
            .collect();
        let mut events = Vec::with_capacity(request.events.len());
        for event in &request.events {
            let item = items
                .get(event.as_str())
                .context("消息已不在当前会话中，请重新选择")?;
            ensure!(
                item.forwardable
                    && !crate::view::removed(item)
                    && !matches!(
                        item.content,
                        TimelineItemContentView::UnableToDecrypt { .. }
                    ),
                "存在无法转发的消息，请重新选择"
            );
            ensure!(
                item.forwarded.is_none() || request.include_metadata,
                "已转发的消息必须保留来源"
            );
            ensure!(
                item.revision.as_ref().map(|r| r.as_str())
                    == request.revisions.get(event).map(String::as_str),
                "消息已经更新，请重新预览并确认"
            );
            events.push((
                EventId::parse(event).context("消息 ID 无效")?,
                item.revision.clone(),
            ));
        }
        Ok(Self {
            room_id,
            targets,
            events,
            include_metadata: request.include_metadata,
            confirmation: request.confirmation.clone(),
        })
    }

    pub async fn send(self, core: &std::sync::Arc<sable_core::Core>) -> ForwardReport {
        let mut report = ForwardReport {
            room: self.room_id.to_string(),
            sent: 0,
            failures: vec![],
        };
        for target in self.targets {
            for (event, revision) in &self.events {
                let params = ForwardParams {
                    room_id: self.room_id.clone(),
                    event_id: event.clone(),
                    to_room_id: target.clone(),
                    include_metadata: Some(self.include_metadata),
                    persona: None,
                };
                let checked = CheckedForwardParams {
                    message: params,
                    revision: revision.clone(),
                    allow_plaintext: self.confirmation.as_ref().is_some_and(|guard| {
                        guard.unprotected.iter().any(|id| id == target.as_str())
                    }),
                };
                match core.run(checked).await {
                    Ok(()) => report.sent += 1,
                    Err(error) => report.failures.push(ForwardFailure {
                        event: event.to_string(),
                        target: target.to_string(),
                        message: failure(error).to_string(),
                    }),
                }
            }
        }
        report
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn room(id: &str, encrypted: Option<bool>) -> Room {
        Room {
            id: id.to_owned(),
            name: id.to_owned(),
            alias: None,
            direct_targets: vec![],
            encrypted,
            preview: String::new(),
            unread: 0,
            timestamp: 0,
        }
    }
    fn request() -> ForwardRequest {
        ForwardRequest {
            room: "source".into(),
            events: vec!["one".into(), "two".into()],
            revisions: Default::default(),
            targets: vec!["safe".into(), "plain".into(), "unknown".into()],
            include_metadata: true,
            confirmation: None,
        }
    }

    #[test]
    fn consent_is_bound_to_the_exact_batch_and_protection() {
        let mut rooms = vec![
            room("source", Some(true)),
            room("safe", Some(true)),
            room("plain", Some(false)),
            room("unknown", None),
        ];
        let mut request = request();
        assert!(request.validate(&rooms).is_err());
        request.confirmation = request.required_confirmation(&rooms).unwrap();
        assert_eq!(
            request.confirmation.as_ref().unwrap().unprotected,
            ["plain", "unknown"]
        );
        request.validate(&rooms).unwrap();
        for changed in [
            ForwardRequest {
                revisions: [("one".into(), "$edit".into())].into(),
                ..request.clone()
            },
            ForwardRequest {
                include_metadata: false,
                ..request.clone()
            },
            ForwardRequest {
                events: vec!["one".into()],
                ..request.clone()
            },
            ForwardRequest {
                targets: vec!["plain".into()],
                ..request.clone()
            },
            ForwardRequest {
                targets: vec!["safe".into(), "safe".into()],
                ..request.clone()
            },
        ] {
            assert!(changed.validate(&rooms).is_err());
        }
        rooms[3].encrypted = Some(false);
        assert!(request.validate(&rooms).is_err());
        rooms[3].encrypted = None;
        rooms[0].encrypted = None;
        assert!(request.validate(&rooms).is_err());
        request.confirmation = request.required_confirmation(&rooms).unwrap();
        assert!(request.confirmation.is_some());
        rooms.pop();
        assert!(request.validate(&rooms).is_err());
    }

    #[test]
    fn safe_routes_need_no_checkbox_and_removed_targets_never_pass() {
        let mut request = request();
        request.targets = vec!["safe".into()];
        let mut rooms = vec![room("source", None), room("safe", Some(true))];
        request.validate(&rooms).unwrap();
        rooms[0].encrypted = Some(false);
        rooms[1].encrypted = None;
        request.validate(&rooms).unwrap();
        rooms.pop();
        assert!(request.validate(&rooms).is_err());
    }
}
