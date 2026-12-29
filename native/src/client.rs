//! The desktop shell owns one core. Keep credentials and SDK clients on this side of the UI.
use std::{fs, path::Path, sync::Arc};

use anyhow::{Context, Result, anyhow, bail, ensure};
use sable_core::{
    Core,
    api::{
        auth::{LoginIdentifier, LoginParams},
        messages::SendParams,
        session::{
            ListAccountsParams, LogoutParams, RemoveAccountParams, RestoreParams, RetrySyncParams,
            SwitchAccountParams,
        },
        timeline::{
            PaginateParams, SubscribeOk, SubscribeParams, SubscribeRoomListOk,
            SubscribeRoomListParams, UnsubscribeParams,
        },
    },
    protocol::{
        CoreEvent, PaginationDirection, RpcCode, RpcError, SessionInfo, SubscriptionId, VectorDiff,
    },
    ruma::{RoomId, UserId},
    store::ExclusiveFileSessionStore,
};
use tokio::sync::mpsc::UnboundedReceiver;
use url::Url;

pub struct Client {
    pub core: Arc<Core>,
    pub events: UnboundedReceiver<CoreEvent>,
    // The SDK's exclusive store waits on contention. Fail fast on a second app launch.
    _owner: fs::File,
}

pub(crate) fn prepare_directory(directory: &Path) -> Result<()> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder
        .recursive(true)
        .create(directory)
        .context("无法创建本地应用目录")
}

impl Client {
    /// Install the process-wide core secret store first. Tests use disposable file stores.
    pub fn open(directory: &Path) -> Result<Self> {
        Self::open_with(directory, || Ok(()))
    }

    pub(crate) fn open_with(
        directory: &Path,
        install: impl FnOnce() -> Result<()>,
    ) -> Result<Self> {
        prepare_directory(directory)?;
        let owner = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .read(true)
            .open(directory.join("native.lock"))
            .context("无法打开本地应用目录")?;
        owner
            .try_lock()
            .context("此配置已被另一个 Sable Plus Native 窗口占用")?;
        let path = directory.to_str().context("数据目录路径无效")?;
        // Taking ownership must precede selecting (and potentially migrating) a key store.
        install()?;
        let (core, events) = Core::new(path, Box::new(ExclusiveFileSessionStore::new(directory)));
        Ok(Self {
            core,
            events,
            _owner: owner,
        })
    }

    pub async fn restore(&self) -> Result<Option<SessionInfo>> {
        self.core.run(RestoreParams {}).await.map_err(failure)
    }

    pub async fn accounts(&self) -> Result<Vec<SessionInfo>> {
        let mut accounts = self
            .core
            .run(ListAccountsParams {})
            .await
            .map_err(failure)?;
        // After device revocation the core creates a new device and retires
        // the old store asynchronously. Never offer that stale row for login.
        let active: std::collections::HashSet<_> = accounts
            .iter()
            .filter(|a| !a.needs_reauth)
            .map(|a| a.user_id.clone())
            .collect();
        accounts.retain(|a| !a.needs_reauth || !active.contains(&a.user_id));
        Ok(accounts)
    }

    pub async fn switch_account(&self, id: &str) -> Result<SessionInfo> {
        self.core
            .run(SwitchAccountParams {
                account_id: id.into(),
            })
            .await
            .map_err(failure)
    }

    pub async fn remove_account(&self, id: &str) -> Result<()> {
        self.core
            .run(RemoveAccountParams {
                account_id: id.into(),
            })
            .await
            .map_err(failure)
    }

    pub async fn login(&self, server: &str, user: &str, password: String) -> Result<SessionInfo> {
        let (homeserver, identifier) = login_address(server, user)?;
        ensure!(!password.is_empty(), "请输入密码");
        let accounts = self.accounts().await?;
        let reauth_account_id = reauthentication(&accounts, &homeserver, &identifier)?;
        if let LoginIdentifier::User { user } = &identifier {
            ensure!(
                !accounts.iter().any(|a| !a.needs_reauth
                    && a.homeserver.trim_end_matches('/') == homeserver
                    && (a.user_id.as_str() == user || a.user_id.localpart() == user)),
                "此账号已登录，请从账号列表切换"
            );
        }
        let signed_in = self
            .core
            .run(LoginParams {
                homeserver,
                identifier,
                password,
                device_display_name: Some("Sable Plus Native".into()),
                reauth_account_id,
            })
            .await
            .map_err(login_error)?;
        // Restore returns the active session immediately if already signed in.
        let info = self
            .restore()
            .await?
            .context("服务器已接受登录，但没有可用会话")?;
        ensure!(
            info.user_id.as_str() == signed_in,
            "会话已切换，请重新打开客户端"
        );
        Ok(info)
    }

    pub async fn logout(&self) -> Result<()> {
        self.core.run(LogoutParams {}).await.map_err(failure)
    }

    pub async fn retry(&self) -> Result<()> {
        self.core.run(RetrySyncParams {}).await.map_err(failure)
    }

    pub async fn rooms(&self) -> Result<SubscribeRoomListOk> {
        self.core
            .run(SubscribeRoomListParams::default())
            .await
            .map_err(failure)
    }

    pub async fn subscribe(&self, room: &str) -> Result<SubscribeOk> {
        self.subscribe_at(room, None).await
    }

    pub async fn subscribe_at(&self, room: &str, event: Option<&str>) -> Result<SubscribeOk> {
        use sable_core::api::timeline::TimelineFocusView;
        let focus = match event {
            Some(id) => TimelineFocusView::Event {
                event_id: sable_core::ruma::EventId::parse(id).context("消息 ID 无效")?,
            },
            None => TimelineFocusView::Live,
        };
        self.core
            .run(SubscribeParams {
                room_id: RoomId::parse(room).context("房间 ID 无效")?,
                focus,
                hidden_events: false,
            })
            .await
            .map_err(failure)
    }

    pub async fn unsubscribe(&self, subscription: SubscriptionId) -> Result<()> {
        self.core
            .run(UnsubscribeParams { subscription })
            .await
            .map_err(failure)
    }

    pub async fn older(&self, subscription: SubscriptionId) -> Result<bool> {
        Self::load_older(&self.core, subscription).await
    }

    pub(crate) async fn load_older(core: &Arc<Core>, subscription: SubscriptionId) -> Result<bool> {
        core.run(PaginateParams {
            subscription,
            direction: PaginationDirection::Backward,
            count: 40,
        })
        .await
        .map(|result| result.reached_end)
        .map_err(failure)
    }

    pub async fn send(&self, room: &str, body: String) -> Result<()> {
        self.send_text(room, body, None).await
    }

    pub(crate) async fn send_text(
        &self,
        room: &str,
        body: String,
        in_reply_to: Option<sable_core::ruma::OwnedEventId>,
    ) -> Result<()> {
        let content = sable_model::markdown::markdown_to_content(&body, &[], None);
        ensure!(!content.body.trim().is_empty(), "不能发送空消息");
        self.core
            .run(SendParams {
                room_id: RoomId::parse(room).context("房间 ID 无效")?,
                body: content.body,
                formatted: content.formatted_body,
                kind: Default::default(),
                thread_root: None,
                in_reply_to,
                mentions: vec![],
                // A typed @room must not notify the whole group without confirmation.
                mentions_room: false,
                silent_reply: false,
                persona: None,
                link_previews: vec![],
                no_link_previews: false,
                image_source_packs: vec![],
                bot_command: None,
                forum_title: None,
            })
            .await
            .map_err(failure)
    }

    pub async fn shutdown(self) {
        self.core.shutdown().await;
    }
}

pub async fn typing(core: &Arc<Core>, room: &str, typing: bool) -> Result<()> {
    let room_id = RoomId::parse(room).context("房间 ID 无效")?;
    core.run(sable_core::api::messages::SetTypingParams { room_id, typing })
        .await
        .map_err(failure)
}

fn reauthentication(
    accounts: &[SessionInfo],
    server: &str,
    identifier: &LoginIdentifier,
) -> Result<Option<String>> {
    let LoginIdentifier::User { user } = identifier else {
        return Ok(None);
    };
    let mut candidates = accounts.iter().filter(|account| {
        account.needs_reauth
            && account.homeserver.trim_end_matches('/') == server
            && (account.user_id.as_str() == user || account.user_id.localpart() == user)
    });
    let id = candidates.next().map(|account| account.account_id.clone());
    ensure!(
        candidates.next().is_none(),
        "有多个同名账号，请填写完整的 Matrix ID"
    );
    Ok(id)
}

fn login_address(server: &str, user: &str) -> Result<(String, LoginIdentifier)> {
    let user = user.trim();
    ensure!(!user.is_empty(), "请输入用户名、邮箱或完整的 Matrix ID");
    ensure!(!user.chars().any(char::is_whitespace), "账号不能包含空格");
    let mut server = server.trim();
    let id = user
        .starts_with('@')
        .then(|| UserId::parse(user))
        .transpose()
        .context("完整的 Matrix ID 格式为 @用户名:服务器域名")?;
    if server.is_empty() {
        server = id
            .as_ref()
            .context("请填写服务器域名，或使用完整的 Matrix ID")?
            .server_name()
            .as_str();
    }
    ensure!(
        !server.contains(['@', '\\', '?', '#'])
            && !server.chars().any(|c| c.is_control() || c.is_whitespace()),
        "请填写服务器域名或 HTTPS 地址"
    );
    let address = if server.contains("://") {
        server.to_owned()
    } else {
        format!("https://{server}")
    };
    let url = Url::parse(&address).context("服务器地址无效，请检查域名和端口")?;
    ensure!(
        url.has_host() && url.username().is_empty() && url.password().is_none(),
        "服务器地址不能包含账号或密码"
    );
    let local = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
    ensure!(
        url.scheme() == "https" || (url.scheme() == "http" && local),
        "为保护密码，远程服务器必须使用 HTTPS"
    );
    let identifier = if id.is_none() && user.contains('@') {
        LoginIdentifier::Email {
            address: user.into(),
        }
    } else {
        LoginIdentifier::User { user: user.into() }
    };
    Ok((url.as_str().trim_end_matches('/').into(), identifier))
}

fn login_error(error: RpcError) -> anyhow::Error {
    let http = error
        .report
        .as_ref()
        .and_then(|report| report.http.as_ref());
    if let Some(status) = http.and_then(|h| h.status) {
        match status {
            401 | 403 => return anyhow!("登录被拒绝，请核对账号、密码和服务器"),
            404 => return anyhow!("服务器没有提供 Matrix 登录接口，请检查服务器地址"),
            502..=504 => return anyhow!("服务器暂时不可用，请稍后重试"),
            _ => {}
        }
    }
    failure(error)
}

// Never surface raw server responses, URLs, request bodies or credentials to the GUI.
pub(crate) fn failure(error: RpcError) -> anyhow::Error {
    match error.code {
        RpcCode::NotLoggedIn => anyhow!("请重新登录"),
        RpcCode::UnknownRoom => anyhow!("找不到此房间，请刷新会话列表"),
        RpcCode::UnknownHomeserver | RpcCode::InvalidUrl => {
            anyhow!("无法连接 Matrix 服务器，请检查域名和网络")
        }
        RpcCode::SlidingSyncUnsupported => anyhow!("此服务器暂不支持 Sable 所需的 Sliding Sync"),
        RpcCode::RateLimited {
            retry_after_ms: Some(ms),
        } => anyhow!("请求过于频繁，请在 {} 秒后重试", ms.div_ceil(1000)),
        RpcCode::RateLimited { .. } => anyhow!("请求过于频繁，请稍后重试"),
        RpcCode::AccountLocked => anyhow!("账号已锁定，请联系服务器管理员"),
        RpcCode::AccountSuspended => anyhow!("账号已暂停使用"),
        RpcCode::Denied => anyhow!("服务器拒绝了这项操作"),
        RpcCode::MessageTooLarge => anyhow!("消息太大，请缩短后再发送"),
        RpcCode::Failed { log_id } => anyhow!("操作失败，请检查连接后重试（{log_id}）"),
        _ => anyhow!("暂时无法完成这项操作，请稍后重试"),
    }
}

/// Apply a core batch before deriving visible rows. Filtering the source vector would
/// invalidate indices for subsequent changes. On a malformed batch callers must resubscribe.
pub fn apply_diffs<T>(rows: &mut Vec<T>, diffs: Vec<VectorDiff<T>>) -> Result<()> {
    use VectorDiff::*;
    for diff in diffs {
        match diff {
            Append { values } => rows.extend(values),
            Clear => rows.clear(),
            PushFront { value } => rows.insert(0, value),
            PushBack { value } => rows.push(value),
            PopFront if !rows.is_empty() => {
                rows.remove(0);
            }
            PopBack if !rows.is_empty() => {
                rows.pop();
            }
            Insert { index, value } if index <= rows.len() => rows.insert(index, value),
            Set { index, value } if index < rows.len() => rows[index] = value,
            Remove { index } if index < rows.len() => {
                rows.remove(index);
            }
            Truncate { length } => rows.truncate(length),
            Reset { values } => *rows = values,
            _ => bail!("会话数据已过期，需要重新同步"),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use VectorDiff::*;

    #[tokio::test]
    async fn second_instance_never_changes_secret_store() {
        let dir = tempfile::tempdir().unwrap();
        let client = Client::open(dir.path()).unwrap();
        assert!(Client::open_with(dir.path(), || panic!("changed an occupied profile")).is_err());
        client.shutdown().await;
    }

    #[test]
    fn reauthenticate_only_the_matching_inactive_identity() {
        let server = "https://chat.example.org";
        let mut account = SessionInfo {
            user_id: UserId::parse("@alice:example.org").unwrap(),
            account_id: "a1".into(),
            device_id: "EXAMPLE".into(),
            homeserver: server.into(),
            needs_reauth: true,
        };
        let lookup = |account: &SessionInfo, user: &str, url: &str| {
            reauthentication(
                std::slice::from_ref(account),
                url,
                &LoginIdentifier::User { user: user.into() },
            )
            .unwrap()
        };
        assert_eq!(lookup(&account, "alice", server).as_deref(), Some("a1"));
        assert_eq!(
            lookup(&account, "@alice:example.org", server).as_deref(),
            Some("a1")
        );
        assert_eq!(lookup(&account, "@alice:other.org", server), None);
        assert_eq!(lookup(&account, "alice", "https://other.org"), None);
        account.needs_reauth = false;
        assert_eq!(lookup(&account, "alice", server), None);
    }

    #[test]
    fn explicit_server_wins_and_mxid_preserves_ports() {
        assert_eq!(
            login_address("chat.example.org:8448", "@alice:other.example.org")
                .unwrap()
                .0,
            "https://chat.example.org:8448"
        );
        assert_eq!(
            login_address("", "@alice:example.org:8448").unwrap().0,
            "https://example.org:8448"
        );
        assert_eq!(
            login_address("http://127.0.0.1:8008/", "alice").unwrap().0,
            "http://127.0.0.1:8008"
        );
        assert!(matches!(
            login_address("chat.example.org", "alice@example.org")
                .unwrap()
                .1,
            LoginIdentifier::Email { .. }
        ));
    }

    #[test]
    fn secure_delegation_and_same_loopback_only() {
        let allowed = |input, actual| {
            sable_core::tls::allows_password_endpoint(input, &Url::parse(actual).unwrap())
        };
        let server = "https://example.org";
        assert!(allowed(server, "https://matrix.example.com"));
        assert!(!allowed(server, "http://matrix.example.com"));
        assert!(!allowed(server, "http://localhost:8008"));
        assert!(!allowed(server, "https://user:password@matrix.example.com"));
        assert!(allowed(
            "http://127.0.0.1:8008",
            "http://127.0.0.1:8008/path"
        ));
        assert!(!allowed(
            "http://127.0.0.1:8008",
            "http://127.0.0.1:8080/path"
        ));
    }

    #[test]
    fn credentials_cannot_be_sent_to_insecure_or_ambiguous_endpoints() {
        for invalid in [
            "",
            "http://example.org",
            "http://localhost.example.org",
            "example.org?x=1",
            "https://me:pw@example.org",
            "file:///tmp",
            "chat.example.org#bad",
            "chat.example.org\\other",
        ] {
            assert!(login_address(invalid, "alice").is_err(), "{invalid}");
        }
        assert!(login_address("", "@alice").is_err());
    }

    #[test]
    fn batches_preserve_indices_and_reject_impossible_changes() {
        let mut rows = vec![0];
        apply_diffs(
            &mut rows,
            vec![
                Clear,
                PushFront { value: 1 },
                PushBack { value: 3 },
                Insert { index: 1, value: 2 },
                Append { values: vec![4, 5] },
                PopBack,
                PopFront,
                Set { index: 1, value: 7 },
                Remove { index: 0 },
            ],
        )
        .unwrap();
        assert_eq!(rows, [7, 4]);
        apply_diffs(
            &mut rows,
            vec![
                Reset {
                    values: vec![1, 2, 3],
                },
                Truncate { length: 2 },
            ],
        )
        .unwrap();
        assert_eq!(rows, [1, 2]);
        assert!(apply_diffs(&mut rows, vec![Remove { index: 2 }]).is_err());
        assert!(apply_diffs(&mut rows, vec![Insert { index: 5, value: 0 }]).is_err());
    }
}
