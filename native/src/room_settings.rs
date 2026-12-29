//! Room settings use the exact state-event level, not a displayed power label.
use crate::client::failure;
use anyhow::{Context, Result, ensure};
pub use sable_core::protocol::{HistoryVisibilityView as History, RoomJoinRuleView as Join};
use sable_core::{
    Core,
    api::{
        account::{SetDirectParams, WellKnownParams},
        members::{PermissionsParams, PowerLevelsParams},
        room_state::{
            EnableEncryptionParams, HistoryVisibilityParams, SetHistoryVisibilityParams,
            SetJoinRuleParams, SetNameParams, SetTopicParams,
        },
        rooms::ListItemParams,
    },
    protocol::{JoinRuleView, RoomStateView},
    ruma::RoomId,
};
use sable_model::power_levels::can_send_state;
use std::sync::Arc;

#[derive(Clone, Debug)]
pub struct Details {
    pub name: String,
    pub topic: String,
    pub direct: bool,
    pub encrypted: Option<bool>,
    pub rule: Join,
    pub history: Option<History>,
    pub allow_knock: bool,
    pub can_rename: bool,
    pub can_edit_topic: bool,
    pub can_encrypt: bool,
    pub can_change_join: bool,
    pub can_change_history: bool,
    pub encryption_disabled: bool,
}

#[derive(Clone, Debug)]
pub enum Action {
    Load,
    Name(String),
    Topic(String),
    Direct(bool),
    JoinRule(Join),
    Visibility(History),
    Encrypt,
}

impl Action {
    pub fn allowed(&self, d: &Details) -> bool {
        match self {
            Self::Load | Self::Direct(_) => true,
            Self::Name(_) => d.can_rename,
            Self::Topic(_) => d.can_edit_topic,
            Self::Encrypt => d.encrypted == Some(false) && d.can_encrypt && !d.encryption_disabled,
            Self::JoinRule(rule) => {
                d.can_change_join
                    && (matches!(rule, Join::Public | Join::Invite)
                        || (*rule == Join::Knock && d.allow_knock))
            }
            Self::Visibility(_) => d.can_change_history,
        }
    }
}

pub type Reply = tokio::sync::oneshot::Sender<Result<Details, String>>;

pub(crate) fn disabled(well_known: &serde_json::Value) -> bool {
    well_known
        .get("io.element.e2ee")
        .or_else(|| well_known.get("im.vector.riot.e2ee"))
        .and_then(|section| section.get("force_disable"))
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false)
}

pub async fn inspect(core: &Arc<Core>, room: &str) -> Result<Details> {
    let id = RoomId::parse(room).context("房间 ID 无效")?;
    let (item, levels, permissions, history) = tokio::join!(
        core.run(ListItemParams {
            room_id: id.clone()
        }),
        core.run(PowerLevelsParams {
            room_id: id.clone()
        }),
        core.run(PermissionsParams {
            room_id: id.clone()
        }),
        core.run(HistoryVisibilityParams { room_id: id }),
    );
    let item = item.map_err(failure)?;
    ensure!(
        matches!(item.state, RoomStateView::Joined),
        "你已离开这个房间"
    );
    let levels = levels.map_err(failure)?;
    let own = permissions.map_err(failure)?.own_power_level;
    let can = |event| can_send_state(&levels, own, event);
    let can_encrypt = can("m.room.encryption");
    let encryption_disabled = if can_encrypt && item.encrypted == Some(false) {
        core.run(WellKnownParams {})
            .await
            .ok()
            .flatten()
            .is_some_and(|data| disabled(&data.0))
    } else {
        false
    };
    Ok(Details {
        name: item.name.unwrap_or_default(),
        topic: item.topic.unwrap_or_default(),
        direct: item.is_direct,
        encrypted: item.encrypted,
        rule: item.join_rule,
        history: history.ok(),
        allow_knock: item.supports_knock,
        can_rename: can("m.room.name"),
        can_edit_topic: can("m.room.topic"),
        can_encrypt,
        can_change_join: can("m.room.join_rules"),
        can_change_history: can("m.room.history_visibility"),
        encryption_disabled,
    })
}

pub async fn execute(core: &Arc<Core>, room: &str, action: Action) -> Result<Details> {
    let mut d = inspect(core, room).await?;
    ensure!(
        action.allowed(&d),
        "权限、加密状态或服务器策略已变化，请刷新房间设置"
    );
    let room_id = RoomId::parse(room).context("房间 ID 无效")?;
    match action {
        Action::Load => (),
        Action::Name(value) => {
            let name = value.trim().to_owned();
            ensure!(
                !name.is_empty() && name.len() <= 255,
                "请输入不超过 255 字节的房间名"
            );
            core.run(SetNameParams {
                room_id,
                name: Some(name.clone()),
            })
            .await
            .map_err(failure)?;
            d.name = name;
        }
        Action::Topic(topic) => {
            core.run(SetTopicParams {
                room_id,
                topic: topic.clone(),
            })
            .await
            .map_err(failure)?;
            d.topic = topic;
        }
        Action::Direct(direct) => {
            core.run(SetDirectParams {
                room_id,
                direct,
                user_id: None,
            })
            .await
            .map_err(failure)?;
            d.direct = direct;
        }
        Action::JoinRule(value) => {
            let rule = match value {
                Join::Public => JoinRuleView::Public,
                Join::Invite => JoinRuleView::Invite,
                Join::Knock => JoinRuleView::Knock,
                _ => anyhow::bail!("此加入方式需要先配置空间"),
            };
            core.run(SetJoinRuleParams { room_id, rule })
                .await
                .map_err(failure)?;
            d.rule = value;
        }
        Action::Visibility(visibility) => {
            core.run(SetHistoryVisibilityParams {
                room_id,
                visibility,
            })
            .await
            .map_err(failure)?;
            d.history = Some(visibility);
        }
        Action::Encrypt => {
            core.run(EnableEncryptionParams {
                room_id: room_id.clone(),
            })
            .await
            .map_err(failure)?;
            // Wait for the shared SDK to confirm encryption before displaying
            // a lock. Never assume an accepted state event is already synced.
            d.encrypted = None;
            for _ in 0..20 {
                let response = core
                    .run(ListItemParams {
                        room_id: room_id.clone(),
                    })
                    .await;
                if response.is_ok_and(|r| r.encrypted == Some(true)) {
                    d.encrypted = Some(true);
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(150)).await;
            }
        }
    }
    Ok(d)
}

#[cfg(test)]
mod tests {
    use super::disabled;
    use serde_json::json;
    #[test]
    fn deployment_policy_checks_the_modern_and_legacy_fields() {
        assert!(disabled(&json!({"io.element.e2ee":{"force_disable":true}})));
        assert!(disabled(
            &json!({"im.vector.riot.e2ee":{"force_disable":true}})
        ));
        assert!(!disabled(
            &json!({"im.vector.riot.e2ee":{"force_disable":true},"io.element.e2ee":{"force_disable":false}})
        ));
        assert!(!disabled(&json!({})));
    }
}
