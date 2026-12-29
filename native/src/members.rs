//! Room identities are always keyed by MXID. A displayed role never changes a grant.
use std::{collections::HashSet, sync::Arc};

use anyhow::{Context, Result};
use sable_core::{
    Core,
    api::{
        account::FetchPresenceParams,
        members::{ListParams, PowerLevelTagsOk, PowerLevelTagsParams},
    },
    protocol::{MemberView, MembershipView},
    ruma::{RoomId, UserId},
};
use tokio::task::JoinSet;

use crate::client::failure;

pub use sable_core::protocol::PresenceView as Presence;

#[derive(Clone, Debug)]
pub struct Member {
    pub id: String,
    pub name: String,
    pub real_name: Option<String>,
    pub role: String,
    pub level: i64,
}

const FOUNDER: i64 = 1 << 53;
const LEVELS: [(i64, &str); 7] = [
    (FOUNDER, "创始人"),
    (150, "管理者"),
    (101, "创始人"),
    (100, "管理员"),
    (50, "版主"),
    (0, "成员"),
    (-1, "已静音"),
];

fn role(level: i64, network: Option<&str>, tags: &PowerLevelTagsOk) -> String {
    let custom = |tag: &sable_core::protocol::PowerLevelTagView| !tag.name.trim().is_empty();
    if let Some(tag) = tags.get(&level.to_string()).filter(|tag| custom(tag)) {
        return tag.name.clone();
    }
    let pylon = network.is_some_and(|name| {
        ["pylon", "matrix-pylon", "matrix pylon"]
            .into_iter()
            .any(|alias| name.trim().eq_ignore_ascii_case(alias))
    });
    match (pylon, level) {
        (true, 75) => return "群主".into(),
        (true, 50) => return "管理员".into(),
        (true, 100) => return "Matrix 房间管理员".into(),
        _ => {}
    }
    if let Some((_, label)) = LEVELS.iter().find(|(n, _)| *n == level) {
        return (*label).into();
    }
    let below = tags
        .iter()
        .filter(|(_, tag)| custom(tag))
        .filter_map(|(key, tag)| Some((key.parse::<i64>().ok()?, tag.name.as_str())));
    let label = LEVELS
        .into_iter()
        .chain(below)
        .filter(|(n, _)| *n < level)
        .max_by_key(|(n, _)| *n)
        .map_or("团队", |(_, label)| label);
    format!("{label} {level}")
}

fn row(user: MemberView, network: Option<&str>, tags: &PowerLevelTagsOk) -> Member {
    let name = user
        .display_name
        .filter(|display| !display.trim().is_empty())
        .or_else(|| {
            user.real_name
                .clone()
                .filter(|real| !real.trim().is_empty())
        })
        .unwrap_or_else(|| user.user_id.localpart().to_owned());
    Member {
        id: user.user_id.to_string(),
        name,
        real_name: user.real_name,
        level: user.power_level,
        role: role(user.power_level, network, tags),
    }
}

// Sliding sync may omit m.bridge from a newly opened room. The core first
// consults its local state and cached probes before fetching missing state.
async fn bridge_network(core: &Arc<Core>, room_id: &RoomId) -> Option<String> {
    use sable_core::api::room_state::EventsParams;
    for kind in ["m.bridge", "uk.half-shot.bridge"] {
        let events = core
            .run(EventsParams {
                room_id: room_id.to_owned(),
                event_type: kind.to_owned(),
            })
            .await
            .ok()?;
        for event in events {
            let Some(protocol) = event.content.get("protocol") else {
                continue;
            };
            if let Some(network) = ["displayname", "id"]
                .into_iter()
                .filter_map(|key| protocol.get(key)?.as_str())
                .map(str::trim)
                .find(|text| !text.is_empty())
            {
                return Some(network.to_owned());
            }
        }
    }
    None
}

pub async fn list(core: &Arc<Core>, room: &str, network: Option<&str>) -> Result<Vec<Member>> {
    let room_id = RoomId::parse(room).context("房间 ID 无效")?;
    let (members, tags, discovered) = tokio::join!(
        core.run(ListParams {
            room_id: room_id.clone(),
            memberships: vec![MembershipView::Join]
        }),
        core.run(PowerLevelTagsParams {
            room_id: room_id.clone()
        }),
        async {
            if network.is_some() {
                return None;
            }
            tokio::time::timeout(
                std::time::Duration::from_secs(4),
                bridge_network(core, &room_id),
            )
            .await
            .ok()
            .flatten()
        },
    );
    let network = network.or(discovered.as_deref());
    let tags = tags.unwrap_or_default();
    let mut result: Vec<_> = members
        .map_err(failure)?
        .into_iter()
        .map(|user| row(user, network, &tags))
        .collect();
    result.sort_by(|a, b| {
        b.level
            .cmp(&a.level)
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| a.id.cmp(&b.id))
    });
    Ok(result)
}

#[derive(Default)]
pub(crate) struct Lookup {
    room: String,
    members: HashSet<String>,
    tasks: JoinSet<()>,
}

impl Lookup {
    pub async fn stop(&mut self) {
        self.tasks.shutdown().await;
    }

    pub fn set(&mut self, room: &str, members: &[Member]) {
        if self.room != room {
            self.tasks.abort_all();
            self.room = room.to_owned();
        }
        self.members = members.iter().map(|m| m.id.clone()).collect();
    }

    fn batch(&self, room: &str, users: Vec<String>) -> Vec<sable_core::ruma::OwnedUserId> {
        if self.room != room {
            return vec![];
        }
        let mut seen = HashSet::new();
        users
            .into_iter()
            .filter(|id| self.members.contains(id))
            .filter_map(|id| UserId::parse(id).ok())
            .filter(|id| seen.insert(id.clone()))
            .take(20)
            .collect()
    }

    pub fn fetch(&mut self, core: &Arc<Core>, room: &str, users: Vec<String>) {
        let user_ids = self.batch(room, users);
        if user_ids.is_empty() {
            return;
        }
        while self.tasks.try_join_next().is_some() {}
        // Fast scrolling supersedes old viewport requests. Matrix failures produce
        // no presence event, so the UI correctly retains an unknown state.
        if self.tasks.len() >= 2 {
            self.tasks.abort_all();
        }
        let core = core.clone();
        self.tasks.spawn(async move {
            let _ = core.run(FetchPresenceParams { user_ids }).await;
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sable_core::protocol::PowerLevelTagView;

    #[test]
    fn only_pylon_uses_bridge_owner_levels_and_room_tags_win() {
        let mut tags = PowerLevelTagsOk::new();
        for network in ["Pylon", "matrix-pylon", " Matrix Pylon "] {
            assert_eq!(role(75, Some(network), &tags), "群主");
            assert_eq!(role(50, Some(network), &tags), "管理员");
            assert_eq!(role(100, Some(network), &tags), "Matrix 房间管理员");
        }
        assert_ne!(role(75, None, &tags), "群主");
        assert_eq!(role(50, Some("not-pylon"), &tags), "版主");
        assert_eq!(role(100, None, &tags), "管理员");
        assert_eq!(role(FOUNDER, None, &tags), "创始人");
        tags.insert(
            "75".into(),
            PowerLevelTagView {
                name: "主持人".into(),
                color: None,
                icon: None,
            },
        );
        assert_eq!(role(75, Some("pylon"), &tags), "主持人");
    }

    #[test]
    fn presence_only_queries_unique_room_members_in_the_current_viewport() {
        let users: Vec<_> = (0..40).map(|i| format!("@user{i}:example.org")).collect();
        let lookup = Lookup {
            room: "!room:example.org".into(),
            members: users.iter().cloned().collect(),
            ..Default::default()
        };
        assert!(
            lookup
                .batch("!another:example.org", users.clone())
                .is_empty()
        );
        let mut viewport = vec!["@outsider:example.org".to_owned(), users[0].clone()];
        viewport.extend(users);
        let batch = lookup.batch(&lookup.room, viewport);
        assert_eq!(batch.len(), 20);
        assert_eq!(batch.last().unwrap().as_str(), "@user19:example.org");
    }
}
