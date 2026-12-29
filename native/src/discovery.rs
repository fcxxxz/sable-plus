//! Matrix addresses, directory lookup and explicit membership transitions.
use crate::client::failure;
use anyhow::{Context, Result, ensure};
use sable_core::{
    Core,
    api::{
        account::{SearchUserDirectoryParams, UserProfileParams, WellKnownParams},
        rooms::*,
    },
    protocol::{CreateJoinRuleView, RoomJoinRuleView as Join, RoomListItemView, RoomStateView},
    ruma::{RoomId, RoomOrAliasId, ServerName, UserId},
};
use sable_model::matrix_link::{self, MatrixLink};
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Address {
    User(String),
    Room {
        address: String,
        event: Option<String>,
        via: Vec<String>,
    },
}

impl Address {
    pub fn parse(input: &str) -> Result<Self> {
        let input = input.trim();
        let linked = matrix_link::parse_matrix_link(input, None);
        if let Some(MatrixLink::User { user_id }) = linked {
            return Ok(Self::User(user_id));
        }
        if input.starts_with('@') {
            return Ok(Self::User(
                UserId::parse(input)
                    .context("请输入完整的 Matrix ID")?
                    .to_string(),
            ));
        }
        let addr = matrix_link::parse_join_address(input, None)
            .context("请输入房间地址、Matrix 链接或完整用户 ID")?;
        RoomOrAliasId::parse(&addr.address).context("房间地址无效")?;
        ensure!(
            addr.via.len() <= 3 && addr.via.iter().all(|s| ServerName::parse(s).is_ok()),
            "链接中的路由服务器不可用"
        );
        let event = match linked {
            Some(MatrixLink::Event { event_id, .. }) => Some(event_id),
            _ => None,
        };
        Ok(Self::Room {
            address: addr.address,
            event,
            via: addr.via,
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Directory {
    Rooms,
    Spaces,
    People,
}

#[derive(Clone, Debug)]
pub struct Match {
    pub name: String,
    pub id: String,
    pub detail: String,
    pub address: Address,
}

#[derive(Clone, Debug)]
pub struct Preview {
    pub target: Address,
    pub title: String,
    pub description: String,
    pub id: String,
    pub joined: bool,
    pub invited: bool,
    pub knocked: bool,
    pub banned: bool,
    pub can_knock: bool,
    pub can_join: bool,
}

#[derive(Clone, Debug)]
pub struct Create {
    pub name: String,
    pub topic: String,
    pub alias: String,
    pub version: String,
    pub invites: String,
    pub space: bool,
    pub public: bool,
    pub ask: bool,
    pub encrypted: bool,
    pub federate: bool,
    pub parent: Option<String>,
}

pub enum Request {
    Search {
        category: Directory,
        query: String,
        server: String,
        cursor: Option<String>,
    },
    Preview(Address),
    Enter {
        target: Address,
        knock: bool,
    },
    Create(Create),
}
pub enum Response {
    Results(Vec<Match>, Option<String>),
    Preview(Box<Preview>),
    Open(String, Option<String>),
    Knocked,
}
pub type Reply = tokio::sync::oneshot::Sender<Result<Response, String>>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Space {
    pub id: String,
    pub name: String,
    pub children: Vec<String>,
    pub manage: bool,
}

pub fn spaces(rows: &[RoomListItemView]) -> Vec<Space> {
    rows.iter()
        .filter(|r| {
            matches!(r.room_kind, Some(RoomKind::Space)) && matches!(r.state, RoomStateView::Joined)
        })
        .map(|r| Space {
            id: r.room_id.to_string(),
            name: r.display_name.clone(),
            manage: r.can_manage_children,
            children: r
                .space_children
                .iter()
                .map(|child| child.room_id.clone())
                .collect(),
        })
        .collect()
}

impl Create {
    fn params(self) -> Result<CreateParams> {
        let name = self.name.trim().to_owned();
        ensure!(!name.is_empty() && name.len() <= 255, "请输入有效的名称");
        let optional = |s: String| (!s.trim().is_empty()).then(|| s.trim().to_owned());
        let alias = optional(self.alias);
        ensure!(
            alias
                .as_ref()
                .is_none_or(|s| !s.chars().any(|c| c.is_whitespace()
                    || c.is_control()
                    || matches!(c, '#' | ':' | '/' | '?'))),
            "只填写别名的本地部分，例如 team"
        );
        let mut invite = Vec::new();
        for value in self
            .invites
            .split(|c: char| c.is_whitespace() || matches!(c, ',' | '，'))
            .filter(|s| !s.is_empty())
        {
            let user = UserId::parse(value).context("邀请列表中有无效的 Matrix ID")?;
            if !invite.contains(&user) {
                invite.push(user);
            }
        }
        ensure!(!self.public || !self.ask, "公开房间不能同时要求申请");
        Ok(CreateParams {
            name: Some(name),
            topic: optional(self.topic),
            alias,
            room_version: optional(self.version),
            invite,
            additional_creators: vec![],
            parent_space: self
                .parent
                .map(RoomId::parse)
                .transpose()
                .context("上级空间无效")?,
            kind: if self.space {
                RoomKind::Space
            } else {
                RoomKind::Text
            },
            public: self.public,
            encrypted: !self.space && !self.public && self.encrypted,
            join_rule: Some(if self.public {
                CreateJoinRuleView::Public
            } else if self.ask {
                CreateJoinRuleView::Knock
            } else {
                CreateJoinRuleView::Invite
            }),
            federate: self.federate,
            predecessor: None,
        })
    }
}

async fn directory(
    core: &Arc<Core>,
    category: Directory,
    query: String,
    server: String,
    cursor: Option<String>,
) -> Result<Response> {
    let query = query.trim().to_owned();
    if category == Directory::People {
        ensure!(!query.is_empty(), "请输入用户昵称或账号");
        let result = core
            .run(SearchUserDirectoryParams {
                term: query,
                limit: Some(50),
            })
            .await
            .map_err(failure)?;
        return Ok(Response::Results(
            result
                .results
                .into_iter()
                .map(|entry| Match {
                    name: entry.display_name.unwrap_or_else(|| entry.user_id.clone()),
                    detail: entry.user_id.clone(),
                    id: entry.user_id.clone(),
                    address: Address::User(entry.user_id),
                })
                .collect(),
            None,
        ));
    }
    let server = (!server.trim().is_empty())
        .then(|| ServerName::parse(server.trim()))
        .transpose()
        .context("目录服务器格式无效")?
        .map(|s| s.to_string());
    let result = core
        .run(PublicRoomsParams {
            server,
            search: (!query.is_empty()).then_some(query),
            since: cursor,
            room_type: Some(if category == Directory::Spaces {
                DirectoryRoomType::Spaces
            } else {
                DirectoryRoomType::Rooms
            }),
        })
        .await
        .map_err(failure)?;
    Ok(Response::Results(
        result
            .rooms
            .into_iter()
            .map(|room| {
                let address = room
                    .canonical_alias
                    .clone()
                    .unwrap_or_else(|| room.room_id.to_string());
                Match {
                    name: room.name.unwrap_or_else(|| address.clone()),
                    id: room.room_id.to_string(),
                    detail: format!("{} 人 · {}", room.num_joined_members, address),
                    address: Address::Room {
                        address,
                        event: None,
                        via: vec![],
                    },
                }
            })
            .collect(),
        result.next_batch,
    ))
}

type RecentDms = std::collections::HashMap<(String, String), (String, std::time::Instant)>;

/// A just-created DM may not appear in the SDK's m.direct map until a
/// subsequent sync. Serialize creation and bridge that gap for this session.
#[derive(Default)]
pub struct Discovery {
    recent: tokio::sync::Mutex<RecentDms>,
}
impl Discovery {
    pub async fn execute(&self, core: &Arc<Core>, request: Request) -> Result<Response> {
        match request {
            Request::Search {
                category,
                query,
                server,
                cursor,
            } => directory(core, category, query, server, cursor).await,
            Request::Preview(target) => match &target {
                Address::User(id) => {
                    let user_id = UserId::parse(id)?;
                    let profile = core
                        .run(UserProfileParams { user_id })
                        .await
                        .map_err(failure)?;
                    Ok(Response::Preview(Box::new(Preview {
                        title: profile.display_name.unwrap_or_else(|| id.clone()),
                        id: id.clone(),
                        description: "打开已有私聊或新建加密私聊".into(),
                        joined: false,
                        invited: false,
                        knocked: false,
                        banned: false,
                        can_knock: false,
                        can_join: true,
                        target,
                    })))
                }
                Address::Room {
                    address,
                    via,
                    event,
                } => {
                    let room = match core
                        .run(PreviewParams {
                            address: address.clone(),
                            via: via.clone(),
                        })
                        .await
                    {
                        Ok(room) => room,
                        // Some servers do not support room previews; private rooms
                        // may hide metadata even when knocking is explicitly allowed.
                        // Preserve the user's exact address and require a choice.
                        Err(error)
                            if matches!(
                                error.code,
                                sable_core::protocol::RpcCode::NotLoggedIn
                                    | sable_core::protocol::RpcCode::RateLimited { .. }
                            ) =>
                        {
                            return Err(failure(error));
                        }
                        Err(_) => return Ok(Response::Preview(Box::new(Preview {
                            id: address.clone(),
                            title: "无法预览此房间".into(),
                            description:
                                "服务器没有提供房间信息。请核对地址后选择尝试加入或提交入群申请。"
                                    .into(),
                            joined: false,
                            invited: false,
                            knocked: false,
                            banned: false,
                            can_knock: true,
                            can_join: true,
                            target,
                        }))),
                    };
                    let joined = matches!(room.state, Some(RoomStateView::Joined));
                    let invited = matches!(room.state, Some(RoomStateView::Invited));
                    let knocked = matches!(room.state, Some(RoomStateView::Knocked));
                    let banned = matches!(room.state, Some(RoomStateView::Banned));
                    let id = room.room_id.to_string();
                    let mut route = via.clone();
                    if let sable_core::protocol::RoomPreviewViaView::Remote { server } = room.via
                        && !route.contains(&server.to_string())
                        && route.len() < 3
                    {
                        route.push(server.to_string());
                    }
                    let target = Address::Room {
                        address: id.clone(),
                        via: route,
                        event: event.clone(),
                    };
                    Ok(Response::Preview(Box::new(Preview {
                        title: room.name.unwrap_or_else(|| address.clone()),
                        description: room.topic.unwrap_or_default(),
                        id,
                        joined,
                        invited,
                        knocked,
                        banned,
                        can_join: joined
                            || invited
                            || (!knocked
                                && !banned
                                && matches!(
                                    room.join_rule,
                                    Join::Public
                                        | Join::Restricted
                                        | Join::Unknown
                                        | Join::KnockRestricted
                                )),
                        can_knock: !joined
                            && !invited
                            && !knocked
                            && !banned
                            && matches!(room.join_rule, Join::Knock | Join::KnockRestricted),
                        target,
                    })))
                }
            },
            Request::Enter { target, knock } => match target {
                Address::Room {
                    address,
                    event,
                    via,
                } => {
                    if knock {
                        core.run(KnockParams {
                            address,
                            via,
                            reason: None,
                        })
                        .await
                        .map_err(failure)?;
                        Ok(Response::Knocked)
                    } else {
                        let id = core
                            .run(JoinParams { address, via })
                            .await
                            .map_err(failure)?;
                        Ok(Response::Open(id, event))
                    }
                }
                Address::User(id) => {
                    ensure!(!knock, "私聊不能申请加入");
                    let mut recent = self.recent.lock().await;
                    let key = (
                        core.user_id().context("请重新登录")?.to_string(),
                        id.clone(),
                    );
                    recent.retain(|_, (_, created)| {
                        created.elapsed() < std::time::Duration::from_secs(45)
                    });
                    if let Some((room, _)) = recent.get(&key) {
                        let row = core
                            .run(ListItemParams {
                                room_id: RoomId::parse(room)?,
                            })
                            .await
                            .map_err(failure)?;
                        if matches!(row.state, RoomStateView::Joined) && !row.is_tombstoned {
                            return Ok(Response::Open(room.clone(), None));
                        }
                        recent.remove(&key);
                    }
                    allow_encryption(core).await?;
                    let room = core
                        .run(CreateDmParams {
                            user_id: UserId::parse(&id)?,
                            encrypted: None,
                            encrypt_new: true,
                        })
                        .await
                        .map_err(failure)?;
                    recent.insert(key, (room.clone(), std::time::Instant::now()));
                    Ok(Response::Open(room, None))
                }
            },
            Request::Create(create) => {
                let params = create.params()?;
                if params.encrypted {
                    allow_encryption(core).await?;
                }
                if let Some(version) = &params.room_version {
                    let choices = core.run(VersionsParams {}).await.map_err(failure)?;
                    ensure!(
                        choices.available.iter().any(|v| &v.id == version),
                        "服务器不支持所选房间版本"
                    );
                }
                let id = core.run(params).await.map_err(failure)?;
                Ok(Response::Open(id, None))
            }
        }
    }
}
async fn allow_encryption(core: &Arc<Core>) -> Result<()> {
    let data = core.run(WellKnownParams {}).await.map_err(failure)?;
    ensure!(
        !data.is_some_and(|v| crate::room_settings::disabled(&v.0)),
        "服务器策略不允许新建加密房间"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{Address, Create};
    #[test]
    fn matrix_addresses_preserve_the_event_and_via_servers() {
        let parsed =
            Address::parse("https://matrix.to/#/!team:example.org/$row?via=example.org").unwrap();
        assert!(
            matches!(parsed, Address::Room{address,event:Some(e),via} if address=="!team:example.org" && e=="$row" && via==["example.org"])
        );
        assert!(
            matches!(Address::parse("matrix:u/alice:example.org").unwrap(), Address::User(id) if id=="@alice:example.org")
        );
        assert!(Address::parse("https://untrusted.example/#/!team:example.org").is_err());
        assert!(Address::parse("@broken").is_err());
    }
    #[test]
    fn room_form_rejects_invalid_invites_and_never_labels_a_public_room_encrypted() {
        let mut form = Create {
            name: "Test".into(),
            topic: String::new(),
            alias: String::new(),
            version: String::new(),
            invites: "bad".into(),
            space: false,
            public: true,
            ask: false,
            encrypted: true,
            federate: false,
            parent: None,
        };
        assert!(form.clone().params().is_err());
        form.invites = "@a:example.org，@a:example.org".into();
        let params = form.params().unwrap();
        assert!(!params.encrypted && !params.federate && params.invite.len() == 1);
    }
}
