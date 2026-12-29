//! One serial owner for session transitions, snapshots and subscription changes.
//! GPUI stays on the main thread. The core runs on its own Tokio runtime.
use std::{path::PathBuf, thread, time::Duration};

use anyhow::{Context, Result, ensure};
use async_channel::{Receiver, Sender};
use directories::ProjectDirs;
use sable_core::{
    api::{
        session::SyncStatusParams,
        timeline::{SubscribeOk, SubscribeRoomListOk},
    },
    protocol::{CoreEvent, SessionInfo, SubscriptionId, SyncStatus},
};
use tokio::sync::oneshot;

pub use crate::forwarding::{ForwardConfirmation, ForwardFailure, ForwardReport, ForwardRequest};
pub use crate::members::{Member, Presence};
pub use crate::messages::Version;
pub use crate::search::{SearchHit, SearchOrder, SearchRequest};
pub use crate::view::{Line, Quote, Reaction, Room};
use crate::{
    client::{Client, apply_diffs, failure},
    view,
};

const SERVICE: &str = "io.github.fcxxxz.sable-plus-native";

pub enum Command {
    Explore {
        request: crate::discovery::Request,
        reply: crate::discovery::Reply,
    },
    Inbox {
        request: crate::inbox::Request,
        reply: crate::inbox::Reply,
    },
    Login {
        server: String,
        user: String,
        password: String,
    },
    RoomSettings {
        room: String,
        action: crate::room_settings::Action,
        reply: crate::room_settings::Reply,
    },
    Security {
        account: String,
        request: crate::security::Request,
        reply: crate::security::Reply,
    },
    SwitchAccount(String),
    RemoveAccount(String),
    Accounts,
    Logout,
    Select(String),
    RoomEvents(bool),
    Members(String),
    Read {
        room: String,
        event: String,
        public: bool,
    },
    Typing {
        room: String,
        active: bool,
    },
    Presence {
        room: String,
        users: Vec<String>,
    },
    Search(SearchRequest),
    Focus {
        room: String,
        event: String,
    },
    Older,
    Send {
        room: String,
        body: String,
    },
    Reply {
        room: String,
        event: String,
        body: String,
    },
    Edit {
        room: String,
        revision: Option<String>,
        event: String,
        body: String,
    },
    React {
        room: String,
        event: String,
        key: String,
    },
    Redact {
        room: String,
        event: String,
        reason: Option<String>,
    },
    History {
        room: String,
        event: String,
    },
    RetrySend {
        room: String,
        transaction: String,
    },
    Discard {
        room: String,
        transaction: String,
    },
    Forward(ForwardRequest),
    OpenInline {
        room: String,
        id: String,
        source: String,
    },
    OpenImage {
        room: String,
        id: String,
    },
    AttachImage {
        room: String,
        path: PathBuf,
    },
    Retry,
    Foreground(bool),
}

pub enum Update {
    Spaces(Vec<crate::discovery::Space>),
    InboxChanged,
    Invitations(Vec<crate::inbox::Entry>),
    Preferences(crate::preferences::Preferences),
    Session {
        current: Option<SessionInfo>,
        accounts: Vec<SessionInfo>,
        commands: Sender<Command>,
    },
    Accounts(Vec<SessionInfo>),
    BackupProgress(sable_core::protocol::KeyBackupDownloadView),
    Verification {
        flow: String,
        revision: u64,
        state: sable_core::protocol::VerificationView,
    },
    Members {
        room: String,
        members: Vec<Member>,
    },
    Presence {
        user: String,
        presence: Presence,
    },
    MembersChanged(String),
    Typing {
        room: String,
        users: Vec<String>,
    },
    Status(String),
    SearchCoverageChanged,
    SearchResults {
        token: u64,
        hits: Vec<SearchHit>,
        more: bool,
        error: Option<String>,
    },
    Locked(bool),
    Rooms(Vec<Room>),
    Timeline {
        room: String,
        lines: Vec<Line>,
        loading: bool,
        reached_start: bool,
    },
    Sent {
        room: String,
        body: String,
    },
    Edited {
        room: String,
        event: String,
        body: String,
    },
    History {
        room: String,
        event: String,
        versions: Vec<Version>,
    },
    Forwarded(ForwardReport),
    AttachmentQueued {
        room: String,
    },
    Failed {
        action: &'static str,
        message: String,
    },
}

pub struct Worker {
    stop: Option<oneshot::Sender<()>>,
    thread: Option<thread::JoinHandle<()>>,
}

impl Drop for Worker {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

pub(crate) fn profile() -> Result<PathBuf> {
    let dirs = ProjectDirs::from("io.github", "fcxxxz", "sable-plus-native")
        .context("无法定位用户的应用目录")?;
    Ok(dirs.data_local_dir().to_owned())
}

pub fn start() -> (Sender<Command>, Receiver<Update>, Worker) {
    let (tx, commands) = async_channel::bounded(64);
    let (updates, rx) = async_channel::bounded(32);
    let (stop, stopped) = oneshot::channel();
    let errors = updates.clone();
    let result = thread::Builder::new()
        .name("sable-native".into())
        .stack_size(12 * 1024 * 1024)
        .spawn(move || {
            if let Err(error) = run(commands, updates, stopped) {
                let _ = errors.try_send(Update::Failed {
                    action: "startup",
                    message: error.to_string(),
                });
            }
        });
    let thread = result.expect("无法启动 Sable 后台线程");
    (
        tx,
        rx,
        Worker {
            stop: Some(stop),
            thread: Some(thread),
        },
    )
}

fn run(
    commands: Receiver<Command>,
    updates: Sender<Update>,
    stopped: oneshot::Receiver<()>,
) -> Result<()> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_stack_size(4 * 1024 * 1024)
        .worker_threads(4)
        .thread_name("sable-core")
        .build()
        .context("无法启动后台服务")?;
    let result = runtime.block_on(async {
        let path = profile()?;
        let mut client = Client::open_with(&path, || {
            sable_core::secrets::install_os_keyring_or_files(SERVICE.to_owned(), &path)
                .context("无法打开 Sable Plus Native 的本地密钥，请解锁系统钥匙串")
        })?;
        crate::media::clean(&path.join("temporary-viewed-images"));
        // Only the instance holding the profile lock may register global keys.
        let _ = updates.try_send(Update::Preferences(crate::preferences::Preferences::load(
            &path,
        )));
        tokio::select! {
            _ = stopped => (),
            _ = Box::pin(drive(&mut client, commands, updates)) => (),
        }
        client.shutdown().await;
        Ok(())
    });
    runtime.shutdown_timeout(Duration::from_secs(4));
    result
}

// Keep a single in-flight future per operation. A select! loser keeps
// its progress, while replacing a query, subscription or session drops all
// associated work. No detached job can deliver data after logout.
struct Job<T>(Option<std::pin::Pin<Box<dyn Future<Output = T>>>>);

impl<T> Default for Job<T> {
    fn default() -> Self {
        Self(None)
    }
}

impl<T> Job<T> {
    fn start(&mut self, work: impl Future<Output = T> + 'static) {
        self.0 = Some(Box::pin(work));
    }

    fn busy(&self) -> bool {
        self.0.is_some()
    }

    async fn finish(&mut self) -> T {
        let Some(work) = self.0.as_mut() else {
            return std::future::pending().await;
        };
        let result = work.await;
        self.0 = None;
        result
    }
}

fn should_prefill(focus: Option<&str>, visible: usize) -> bool {
    focus.is_none() && visible < 20
}

struct Timeline {
    show_events: bool,
    pagination: Job<Result<bool>>,
    rich: crate::rich::Cache,
    permissions: Option<sable_core::protocol::RoomPermissionsView>,
    focus: Option<String>,
    room: String,
    snapshot: SubscribeOk,
    reached_start: bool,
}

impl Timeline {
    fn older(&mut self, client: &Client) {
        if !self.reached_start && !self.pagination.busy() {
            let core = client.core.clone();
            let subscription = self.snapshot.subscription;
            self.pagination
                .start(async move { Client::load_older(&core, subscription).await });
        }
    }

    async fn ready(active: &mut Option<Self>) -> Result<Update> {
        let Some(active) = active else {
            return std::future::pending().await;
        };
        tokio::select! {
            result = active.pagination.finish() => active.reached_start |= result?,
            _ = active.rich.finish() => (),
        }
        Ok(active.update())
    }

    fn event(&self, id: &str) -> Result<&sable_core::protocol::TimelineItemView> {
        self.snapshot
            .items
            .iter()
            .find(|item| {
                item.event_id
                    .as_ref()
                    .is_some_and(|event| event.as_str() == id)
                    && !view::removed(item)
            })
            .context("该消息已不在当前时间线，请重新选择")
    }

    fn update(&mut self) -> Update {
        let present = self
            .snapshot
            .items
            .iter()
            .filter_map(view::formatted)
            .collect();
        self.rich.prune(&present);
        let room_id = sable_core::ruma::RoomId::parse(&self.room).ok();
        Update::Timeline {
            room: self.room.clone(),
            lines: self
                .snapshot
                .items
                .iter()
                .filter_map(|item| {
                    view::line(
                        &mut self.rich,
                        item,
                        room_id.as_deref(),
                        self.permissions.as_ref(),
                        self.show_events,
                    )
                })
                .collect(),
            loading: self.pagination.busy(),
            reached_start: self.reached_start,
        }
    }
}

#[derive(Default)]
struct State {
    next_commands: Option<Receiver<Command>>,
    session_tasks: tokio::task::JoinSet<()>,
    discovery: std::sync::Arc<crate::discovery::Discovery>,
    pending_encryption: std::collections::HashSet<String>,
    verification: std::collections::HashMap<String, (u64, sable_core::protocol::VerificationView)>,
    verification_revision: u64,
    lookup: crate::members::Lookup,
    search: crate::search::Search,
    coverage: Option<sable_core::protocol::SearchCoverageView>,
    searching: Job<(crate::search::Search, Update)>,
    forwarding: Job<ForwardReport>,
    account_id: Option<String>,
    locked: bool,
    rooms: Option<SubscribeRoomListOk>,
    active: Option<Timeline>,
    images: tokio::task::JoinSet<()>,
    receipts: tokio::task::JoinSet<()>,
    typing: Option<tokio::sync::watch::Sender<Option<String>>>,
    public_receipts: bool,
    show_events: bool,
}

impl State {
    fn active_room(&self, room: &str) -> Result<&Timeline> {
        self.active
            .as_ref()
            .filter(|timeline| timeline.room == room)
            .context("会话已切换，请重新选择")
    }

    fn writable(&self, room: &str) -> Result<&Timeline> {
        ensure!(!self.locked, "账号已锁定");
        ensure!(
            !self.pending_encryption.contains(room),
            "等待同步房间加密状态，请稍后再发送"
        );
        self.active_room(room)
    }

    fn live(&self, room: &str) -> Result<&Timeline> {
        let active = self.writable(room)?;
        ensure!(active.focus.is_none(), "请先返回实时会话");
        Ok(active)
    }

    fn active_is(&self, id: SubscriptionId) -> bool {
        self.active
            .as_ref()
            .is_some_and(|timeline| timeline.snapshot.subscription == id)
    }

    async fn begin(
        &mut self,
        client: &Client,
        session: Option<SessionInfo>,
        ui: &Sender<Update>,
    ) -> Result<()> {
        // Replace the queue as well as the subscriptions. Even a command for
        // a room both accounts share must never run under the next identity.
        let (commands, receiver) = async_channel::bounded(64);
        *self = Self {
            account_id: session.as_ref().map(|s| s.account_id.clone()),
            next_commands: Some(receiver),
            ..Default::default()
        };
        client
            .core
            .run(sable_core::api::account::SetReadReceiptsParams { public: false })
            .await
            .map_err(failure)?;
        let directory = client.accounts().await;
        let accounts = directory
            .as_ref()
            .cloned()
            .unwrap_or_else(|_| session.clone().into_iter().collect());
        ui.send(Update::Session {
            current: session,
            accounts,
            commands,
        })
        .await?;
        if let Err(error) = directory {
            ui.send(Update::Failed {
                action: "accounts",
                message: error.to_string(),
            })
            .await?;
        }
        if self.account_id.is_none() {
            return Ok(());
        }
        let status = client
            .core
            .run(SyncStatusParams {})
            .await
            .map_err(failure)?;
        ui.send(sync_status(status)).await?;
        self.list(client, ui).await
    }

    async fn before_transition(&mut self) -> Result<()> {
        ensure!(!self.forwarding.busy(), "请等待转发完成");
        // These background tasks hold an Arc<Core> which will point at the
        // next account after authentication. Drain them *before* switching.
        self.typing = None;
        tokio::join!(
            self.session_tasks.shutdown(),
            self.images.shutdown(),
            self.receipts.shutdown(),
            self.lookup.stop(),
        );
        Ok(())
    }

    async fn transition(
        &mut self,
        client: &Client,
        result: Result<SessionInfo>,
        ui: &Sender<Update>,
    ) -> Result<()> {
        match result {
            Ok(session) => self.begin(client, Some(session), ui).await,
            Err(error) => {
                // A failed sign-in normally leaves the current device usable.
                // Only rebuild the UI if the core actually changed sessions.
                if self.account_id.is_some() && client.core.user_id().is_none() {
                    self.begin(client, None, ui).await?;
                } else if let Ok(accounts) = client.accounts().await {
                    ui.send(Update::Accounts(accounts)).await?;
                }
                Err(error)
            }
        }
    }

    async fn list(&mut self, client: &Client, ui: &Sender<Update>) -> Result<()> {
        let rooms = client.rooms().await?;
        let projected = view::rooms(&rooms.rooms);
        if let Some(previous) = self.rooms.replace(rooms) {
            let _ = client.unsubscribe(previous.subscription).await;
        }
        ui.send(Update::Rooms(projected)).await?;
        if let Some(rooms) = &self.rooms {
            ui.send(Update::Spaces(crate::discovery::spaces(&rooms.rooms)))
                .await?;
            ui.send(Update::Invitations(
                crate::inbox::invitations(&rooms.rooms).items,
            ))
            .await?;
        }
        Ok(())
    }

    async fn select(
        &mut self,
        client: &Client,
        room: String,
        focus: Option<String>,
        ui: &Sender<Update>,
    ) -> Result<()> {
        let (snapshot, permissions) = tokio::join!(
            client.subscribe_at(&room, focus.as_deref()),
            client.permissions(&room)
        );
        let snapshot = snapshot?;
        if self.active.as_ref().is_none_or(|t| t.room != room) {
            self.lookup = Default::default();
        }
        let mut next = Timeline {
            show_events: self.show_events,
            pagination: Job::default(),
            rich: Default::default(),
            permissions: permissions.ok(),
            focus,
            room,
            snapshot,
            reached_start: false,
        };
        // Sliding Sync can seed a room with just its last message. Show it
        // immediately, then request one bounded history page in the background.
        let mut update = next.update();
        if let Update::Timeline { lines, loading, .. } = &mut update
            && should_prefill(
                next.focus.as_deref(),
                lines
                    .iter()
                    .filter(|l| l.notices.is_empty())
                    .take(20)
                    .count(),
            )
        {
            next.older(client);
            *loading = true;
        }
        if let Some(old) = self.active.replace(next) {
            let _ = client.unsubscribe(old.snapshot.subscription).await;
        }
        ui.send(update).await?;
        Ok(())
    }

    fn media_source(&self, room: &str, id: &str, inline: Option<String>) -> Result<String> {
        let active = self.active_room(room)?;
        let item = active
            .snapshot
            .items
            .iter()
            .find(|item| item.id == id && !view::removed(item))
            .context("图片已被移除")?;
        if let Some(source) = inline {
            ensure!(
                view::formatted(item).is_some_and(|html| crate::rich::inline_image(html, &source)),
                "当前消息不包含此图片"
            );
            return Ok(source);
        }
        let sable_core::protocol::TimelineItemContentView::Image { source, size, .. } =
            &item.content
        else {
            anyhow::bail!("图片不可用");
        };
        ensure!(
            size.is_none_or(|size| size <= 100 * 1024 * 1024),
            "图片超过 100 MiB"
        );
        Ok(source.clone())
    }

    fn show_image(&mut self, client: &Client, source: String, ui: &Sender<Update>) -> Result<()> {
        let directory = profile()?.join("temporary-viewed-images");
        let core = client.core.clone();
        let ui = ui.clone();
        while self.images.try_join_next().is_some() {}
        self.images.spawn(async move {
            if let Err(error) = crate::media::open_image(core, source, directory).await {
                let _ = ui
                    .send(Update::Failed {
                        action: "image",
                        message: error.to_string(),
                    })
                    .await;
            }
        });
        Ok(())
    }

    async fn background(&mut self) -> Result<Update> {
        tokio::select! {
            result = Timeline::ready(&mut self.active) => result,
            (search, update) = self.searching.finish() => {
                self.search = search;
                Ok(update)
            }
            report = self.forwarding.finish() => Ok(Update::Forwarded(report)),
        }
    }

    async fn command(
        &mut self,
        client: &Client,
        command: Command,
        ui: &Sender<Update>,
    ) -> Result<()> {
        match command {
            Command::Login {
                server,
                user,
                password,
            } => {
                self.before_transition().await?;
                self.transition(client, client.login(&server, &user, password).await, ui)
                    .await?;
            }
            Command::Explore { request, reply } => {
                let discovery = self.discovery.clone();
                if self.account_id.is_none() || self.locked {
                    let _ = reply.send(Err("账号不可用".into()));
                    return Ok(());
                }
                let core = client.core.clone();
                while self.session_tasks.try_join_next().is_some() {}
                self.session_tasks.spawn(async move {
                    let result = discovery
                        .execute(&core, request)
                        .await
                        .map_err(|e| e.to_string());
                    let _ = reply.send(result);
                });
            }
            Command::Inbox { request, reply } => {
                if self.account_id.is_none()
                    || (self.locked && matches!(request, crate::inbox::Request::Change(_)))
                {
                    let _ = reply.send(Err("没有可用的登录会话或账号已锁定".into()));
                    return Ok(());
                }
                let core = client.core.clone();
                while self.session_tasks.try_join_next().is_some() {}
                self.session_tasks.spawn(async move {
                    let _ = reply.send(
                        crate::inbox::execute(&core, request)
                            .await
                            .map_err(|e| e.to_string()),
                    );
                });
            }
            Command::RoomSettings {
                room,
                action,
                reply,
            } => {
                use crate::room_settings::{Action, execute};
                if self.active_room(&room).is_err()
                    || (self.locked && !matches!(action, Action::Load))
                {
                    let _ = reply.send(Err("房间已切换或账号被锁定".into()));
                    return Ok(());
                }
                if matches!(action, Action::Load) {
                    let core = client.core.clone();
                    while self.session_tasks.try_join_next().is_some() {}
                    self.session_tasks.spawn(async move {
                        let _ = reply.send(
                            execute(&core, &room, action)
                                .await
                                .map_err(|e| e.to_string()),
                        );
                    });
                } else {
                    let encrypt = matches!(action, Action::Encrypt);
                    if encrypt && self.forwarding.busy() {
                        let _ = reply.send(Err("有转发正在进行，请稍后再开启加密".into()));
                        return Ok(());
                    }
                    let result = execute(&client.core, &room, action).await;
                    if encrypt && let Ok(settings) = &result {
                        if settings.encrypted != Some(true) {
                            self.pending_encryption.insert(room.clone());
                        }
                        if let Some(list) = &mut self.rooms
                            && let Some(row) = list
                                .rooms
                                .iter_mut()
                                .find(|row| row.room_id.as_str() == room)
                        {
                            row.encrypted = settings.encrypted;
                            ui.send(Update::Rooms(view::rooms(&list.rooms))).await?;
                        }
                    }
                    let _ = reply.send(result.map_err(|error| error.to_string()));
                }
            }
            Command::Security {
                account,
                request,
                reply,
            } => {
                if self.account_id.as_ref() != Some(&account) {
                    let _ = reply.send(Err("账号已切换，请重试".into()));
                    return Ok(());
                }
                if let crate::security::Request::Verify {
                    flow,
                    revision,
                    action,
                } = &request
                    && !self
                        .verification
                        .get(flow)
                        .is_some_and(|(seq, state)| seq == revision && action.allowed(state))
                {
                    let _ = reply.send(Err("验证状态已变化，请重新核对".into()));
                    return Ok(());
                }
                while self.session_tasks.try_join_next().is_some() {}
                let core = client.core.clone();
                self.session_tasks.spawn(async move {
                    let result = Box::pin(crate::security::execute(&core, request))
                        .await
                        .map_err(|e| e.to_string());
                    let _ = reply.send(result);
                });
            }
            Command::SwitchAccount(id) => {
                self.before_transition().await?;
                self.transition(client, client.switch_account(&id).await, ui)
                    .await?;
            }
            Command::RemoveAccount(id) => {
                ensure!(
                    self.account_id.as_ref() != Some(&id),
                    "请通过退出登录移除当前账号"
                );
                client.remove_account(&id).await?;
                ui.send(Update::Accounts(client.accounts().await?)).await?;
            }
            Command::Accounts => {
                ui.send(Update::Accounts(client.accounts().await?)).await?;
            }
            Command::Logout => {
                ensure!(self.account_id.is_some(), "当前无法退出账号");
                self.before_transition().await?;
                if let Err(error) = client.logout().await {
                    if client.core.user_id().is_none() {
                        self.begin(client, None, ui).await?;
                    }
                    return Err(error);
                }
                self.begin(client, None, ui).await?;
            }
            Command::Retry if self.rooms.is_none() => {
                self.before_transition().await?;
                self.begin(client, client.restore().await?, ui).await?
            }
            Command::Retry => client.retry().await?,
            Command::Foreground(active) => client.core.update_app_in_foreground(active).await,
            Command::RoomEvents(enabled) => {
                self.show_events = enabled;
                if let Some(active) = &mut self.active {
                    active.show_events = enabled;
                    ui.send(active.update()).await?;
                }
            }
            Command::Select(room) => self.select(client, room, None, ui).await?,
            Command::Focus { room, event } => self.select(client, room, Some(event), ui).await?,
            Command::Typing { room, active } => {
                if active
                    && (self.locked
                        || self
                            .active
                            .as_ref()
                            .is_none_or(|t| t.room != room || t.focus.is_some()))
                {
                    return Ok(());
                }
                if !active
                    && self
                        .typing
                        .as_ref()
                        .is_none_or(|tx| tx.borrow().as_ref() != Some(&room))
                {
                    return Ok(());
                }
                let tx = self.typing.get_or_insert_with(|| {
                    let (tx, rx) = tokio::sync::watch::channel(None);
                    self.session_tasks
                        .spawn(typing_worker(client.core.clone(), rx));
                    tx
                });
                tx.send_replace(active.then_some(room));
            }
            Command::Read {
                room,
                event,
                public,
            } => {
                if self.public_receipts != public {
                    self.receipts.shutdown().await;
                    client
                        .core
                        .run(sable_core::api::account::SetReadReceiptsParams { public })
                        .await
                        .map_err(failure)?;
                    self.public_receipts = public;
                }
                if let Some(active) = &self.active
                    && !self.locked
                    && active.room == room
                    && active.focus.is_none()
                    && let Some(event_id) = active
                        .snapshot
                        .items
                        .iter()
                        .rev()
                        .filter_map(|item| item.event_id.as_ref())
                        .find(|id| id.as_str() == event)
                    && let Ok(room_id) = sable_core::ruma::RoomId::parse(room)
                {
                    // Target the last visible event. Private receipts are the default.
                    let request = sable_core::api::timeline::MarkReadParams {
                        room_id,
                        event_id: Some(event_id.clone()),
                        thread_root: None,
                        subscription: Some(active.snapshot.subscription),
                        fully_read: false,
                    };
                    let core = client.core.clone();
                    while self.receipts.try_join_next().is_some() {}
                    self.receipts.spawn(async move {
                        let _ = core.run(request).await;
                    });
                }
            }
            Command::Members(room) => {
                let network = self
                    .rooms
                    .as_ref()
                    .and_then(|list| list.rooms.iter().find(|r| r.room_id.as_str() == room))
                    .and_then(|r| r.bridge.as_ref())
                    .map(|bridge| bridge.network.as_str());
                let members = crate::members::list(&client.core, &room, network).await?;
                self.lookup.set(&room, &members);
                ui.send(Update::Members { room, members }).await?;
            }
            Command::Presence { room, users } => self.lookup.fetch(&client.core, &room, users),
            Command::Search(request) => {
                let rooms = self
                    .rooms
                    .as_ref()
                    .map_or(&[][..], |list| list.rooms.as_slice());
                let query = crate::search::Query::new(&request, rooms);
                let mut search = self.search.clone();
                let core = client.core.clone();
                self.searching.start(async move {
                    let page = match query {
                        Ok(query) => search.execute(&core, query, request.page).await,
                        Err(error) => Err(error),
                    };
                    let (hits, more, error) = match page {
                        Ok((hits, more)) => (hits, more, None),
                        Err(error) => (vec![], false, Some(error.to_string())),
                    };
                    (
                        search,
                        Update::SearchResults {
                            token: request.token,
                            hits,
                            more,
                            error,
                        },
                    )
                });
            }
            Command::Older => {
                let active = self.active.as_mut().context("请先选择会话")?;
                active.older(client);
                ui.send(active.update()).await?;
            }
            Command::OpenImage { room, id } => {
                let source = self.media_source(&room, &id, None)?;
                self.show_image(client, source, ui)?;
            }
            Command::OpenInline { room, id, source } => {
                let source = self.media_source(&room, &id, Some(source))?;
                self.show_image(client, source, ui)?;
            }
            Command::AttachImage { room, path } => {
                self.live(&room)?;
                client.send_image(&room, path).await?;
                ui.send(Update::AttachmentQueued { room }).await?;
            }
            Command::Send { room, body } => {
                self.live(&room)?;
                client.send(&room, body.clone()).await?;
                ui.send(Update::Sent { room, body }).await?;
            }
            Command::Reply { room, event, body } => {
                self.live(&room)?;
                client.reply(&room, &event, body.clone()).await?;
                ui.send(Update::Sent { room, body }).await?;
            }
            Command::Edit {
                room,
                event,
                body,
                revision,
            } => {
                let timeline = self.writable(&room)?;
                let item = timeline.event(&event)?;
                ensure!(
                    timeline.permissions.as_ref().is_some_and(|p| p.can_post),
                    "没有编辑权限"
                );
                ensure!(
                    item.revision.as_ref().map(|id| id.as_str()) == revision.as_deref(),
                    "原消息已更改，请重新编辑"
                );
                client.edit(&room, item, body.clone()).await?;
                ui.send(Update::Edited { room, event, body }).await?;
            }
            Command::React { room, event, key } => {
                let timeline = self.writable(&room)?;
                let item = timeline.event(&event)?;
                let user = client.core.user_id().context("请重新登录")?;
                let removing = item
                    .reactions
                    .iter()
                    .any(|reaction| reaction.key == key && reaction.senders.contains(&user));
                ensure!(
                    timeline.permissions.as_ref().is_some_and(|p| if removing {
                        p.can_redact_own
                    } else {
                        p.can_react
                    }),
                    "没有回应权限"
                );
                client
                    .react(&room, item, key, Some(timeline.snapshot.subscription))
                    .await?;
            }
            Command::Redact {
                room,
                event,
                reason,
            } => {
                let item = self.writable(&room)?.event(&event)?;
                client.redact(&room, item, reason).await?;
            }
            Command::History { room, event } => {
                self.active_room(&room)?.event(&event)?;
                let versions = client.history(&room, &event).await?;
                ui.send(Update::History {
                    room,
                    event,
                    versions,
                })
                .await?;
            }
            Command::RetrySend { room, transaction } => {
                self.resolve_failure(client, &room, &transaction, true)
                    .await?
            }
            Command::Discard { room, transaction } => {
                self.resolve_failure(client, &room, &transaction, false)
                    .await?
            }
            Command::Forward(request) => {
                let active = self.writable(&request.room)?;
                ensure!(
                    request
                        .targets
                        .iter()
                        .all(|id| !self.pending_encryption.contains(id)),
                    "目标房间加密状态尚未同步"
                );
                let rooms = view::rooms(&self.rooms.as_ref().context("会话列表尚未同步")?.rooms);
                ensure!(!self.forwarding.busy(), "正在转发，请稍候");
                let batch =
                    crate::forwarding::Batch::prepare(&request, &rooms, &active.snapshot.items)?;
                let core = client.core.clone();
                self.forwarding
                    .start(async move { batch.send(&core).await });
            }
        }
        Ok(())
    }

    async fn resolve_failure(
        &self,
        client: &Client,
        room: &str,
        transaction: &str,
        retry: bool,
    ) -> Result<()> {
        let item = self
            .live(room)?
            .snapshot
            .items
            .iter()
            .find(|item| item.transaction_id.as_deref() == Some(transaction))
            .context("消息已不在发送队列中")?;
        client.resolve_failed(room, item, retry).await
    }

    async fn events(
        &mut self,
        client: &mut Client,
        first: CoreEvent,
        ui: &Sender<Update>,
    ) -> Result<()> {
        let (mut rooms_dirty, mut timeline_dirty) = (false, false);
        let mut event = Some(first);
        let mut members_changed = false;
        let mut permissions_changed = false;
        for _ in 0..128 {
            let Some(current) = event.take().or_else(|| client.events.try_recv().ok()) else {
                break;
            };
            match current {
                CoreEvent::InboxChanged if self.account_id.is_some() => {
                    ui.send(Update::InboxChanged).await?
                }
                CoreEvent::AccountDataChanged { event_type }
                    if event_type == "pl.chrome.bookmarks.index" =>
                {
                    ui.send(Update::InboxChanged).await?
                }
                CoreEvent::AccountLockChanged { account_id, locked }
                    if self.account_id.as_ref() == Some(&account_id) =>
                {
                    self.locked = locked;
                    ui.send(Update::Locked(locked)).await?;
                }
                CoreEvent::Typing { room_id, user_ids }
                    if self
                        .active
                        .as_ref()
                        .is_some_and(|t| t.focus.is_none() && t.room == room_id.as_str()) =>
                {
                    ui.send(Update::Typing {
                        room: room_id.to_string(),
                        users: user_ids.into_iter().map(|u| u.to_string()).collect(),
                    })
                    .await?;
                }
                CoreEvent::Presence {
                    user_id, presence, ..
                } if self.account_id.is_some() => {
                    ui.send(Update::Presence {
                        user: user_id.to_string(),
                        presence,
                    })
                    .await?;
                }
                CoreEvent::Verification {
                    user_id,
                    flow_id,
                    state,
                } if self.account_id.is_some()
                    && client.core.user_id().as_ref() == Some(&user_id) =>
                {
                    use sable_core::protocol::VerificationView as V;
                    if !self.verification.contains_key(&flow_id)
                        && (!matches!(state, V::Requested { is_self: true, .. })
                            || self.verification.len() >= 8)
                    {
                        continue;
                    }
                    self.verification_revision = self.verification_revision.wrapping_add(1);
                    let revision = self.verification_revision;
                    if matches!(state, V::Done | V::Cancelled { .. }) {
                        self.verification.remove(&flow_id);
                    } else {
                        self.verification
                            .insert(flow_id.clone(), (revision, state.clone()));
                    }
                    ui.send(Update::Verification {
                        flow: flow_id,
                        revision,
                        state,
                    })
                    .await?;
                }
                CoreEvent::KeyBackupDownload { download }
                    if self.account_id.as_ref() == Some(&download.account_id) =>
                {
                    ui.send(Update::BackupProgress(download)).await?;
                }
                CoreEvent::SearchCoverage { coverage } if self.account_id.is_some() => {
                    if self.coverage.replace(coverage) != Some(coverage) {
                        ui.send(Update::SearchCoverageChanged).await?;
                    }
                }
                CoreEvent::PowerLevelsChanged { room_id } => {
                    if self
                        .active
                        .as_ref()
                        .is_some_and(|a| a.room == room_id.as_str())
                    {
                        permissions_changed = true;
                        members_changed = true;
                    }
                }
                CoreEvent::MembersChanged { room_id, .. }
                | CoreEvent::ProfileChanged { room_id, .. } => {
                    if self
                        .active
                        .as_ref()
                        .is_some_and(|active| active.room == room_id.as_str())
                    {
                        members_changed = true;
                    }
                }
                CoreEvent::NicknamesChanged { .. } => members_changed = true,
                CoreEvent::SessionEnded { .. }
                    if client.core.user_id().is_none() && self.account_id.is_some() =>
                {
                    self.begin(client, None, ui).await?;
                    return Ok(());
                }
                CoreEvent::SyncStatus(status) if self.rooms.is_some() => {
                    ui.send(sync_status(status)).await?
                }
                CoreEvent::RoomListDiff {
                    subscription,
                    diffs,
                    ..
                } => {
                    if let Some(list) = &mut self.rooms
                        && list.subscription == subscription
                    {
                        if apply_diffs(&mut list.rooms, diffs).is_err() {
                            self.list(client, ui).await?;
                            rooms_dirty = false;
                        } else {
                            rooms_dirty = true;
                        }
                    }
                }
                CoreEvent::TimelineDiff {
                    subscription,
                    diffs,
                } if self.active_is(subscription) => {
                    if let Some(active) = &mut self.active {
                        if apply_diffs(&mut active.snapshot.items, diffs).is_err() {
                            let room = active.room.clone();
                            let focus = active.focus.clone();
                            self.select(client, room, focus, ui).await?;
                            timeline_dirty = false;
                        } else {
                            timeline_dirty = true;
                        }
                    }
                }
                CoreEvent::TimelinePagination {
                    subscription,
                    loading: false,
                    reached_start,
                } if self.active_is(subscription) => {
                    if let Some(active) = &mut self.active {
                        active.reached_start = reached_start;
                        timeline_dirty = true;
                    }
                }
                CoreEvent::TimelineGap { room_id } => {
                    if let Some(active) = &self.active
                        && room_id.as_ref().is_none_or(|id| id.as_str() == active.room)
                    {
                        self.select(client, active.room.clone(), active.focus.clone(), ui)
                            .await?;
                        timeline_dirty = false;
                    }
                }
                _ => {}
            }
        }
        if permissions_changed && let Some(active) = &mut self.active {
            active.permissions = client.permissions(&active.room).await.ok();
            timeline_dirty = true;
        }
        if members_changed && let Some(active) = &self.active {
            ui.send(Update::MembersChanged(active.room.clone())).await?;
        }
        if rooms_dirty && let Some(list) = &mut self.rooms {
            for row in &mut list.rooms {
                if row.encrypted == Some(true) {
                    self.pending_encryption.remove(row.room_id.as_str());
                } else if self.pending_encryption.contains(row.room_id.as_str()) {
                    row.encrypted = None;
                }
            }
            ui.send(Update::Rooms(view::rooms(&list.rooms))).await?;
            ui.send(Update::Spaces(crate::discovery::spaces(&list.rooms)))
                .await?;
            ui.send(Update::Invitations(
                crate::inbox::invitations(&list.rooms).items,
            ))
            .await?;
        }
        if timeline_dirty && let Some(active) = &mut self.active {
            ui.send(active.update()).await?;
        }
        Ok(())
    }
}

// One sender serializes notices. Intermediate keystrokes are coalesced while
// the homeserver is slow. A delayed start cannot overtake a stop.
async fn typing_worker(
    core: std::sync::Arc<sable_core::Core>,
    mut rx: tokio::sync::watch::Receiver<Option<String>>,
) {
    let mut previous: Option<String> = None;
    while rx.changed().await.is_ok() {
        let next = rx.borrow_and_update().clone();
        if next != previous
            && let Some(room) = previous.take()
        {
            let _ = crate::client::typing(&core, &room, false).await;
        }
        if let Some(room) = &next {
            let _ = crate::client::typing(&core, room, true).await;
        }
        previous = next;
    }
}

fn sync_status(status: SyncStatus) -> Update {
    Update::Status(
        match status {
            SyncStatus::Offline => "离线",
            SyncStatus::Syncing => "同步中",
            SyncStatus::Live => "已连接",
            SyncStatus::Error { .. } => "同步失败",
        }
        .into(),
    )
}

async fn drive(client: &mut Client, mut commands: Receiver<Command>, ui: Sender<Update>) {
    let mut state = State::default();
    if let Err(error) = state.command(client, Command::Retry, &ui).await {
        let _ = ui
            .send(Update::Failed {
                action: "restore",
                message: error.to_string(),
            })
            .await;
    }
    loop {
        if let Some(next) = state.next_commands.take() {
            commands = next;
        }
        let (action, result) = tokio::select! {
            Ok(command) = commands.recv() => {
                let action = match command {
                    Command::Login { .. } => "login",
                    Command::Logout => "logout",
                    Command::SwitchAccount(_) => "switch",
                    Command::Security{..} => "security",
                    Command::RoomSettings{..}=>"room-settings",
                    Command::Inbox{..}=>"inbox",
                    Command::Explore{..}=>"explore",
                    Command::Accounts | Command::RemoveAccount(_) => "accounts",
                    Command::Select(_) | Command::Focus { .. } => "select",
                    Command::Search(_) => "search",
                    Command::Read {..} => "read",
                    Command::RoomEvents(_) => "room-events",
                    Command::Typing {..} => "typing",
                    Command::Members(_) | Command::Presence {..} => "members",
                    Command::Older => "older",
                    Command::OpenImage { .. } | Command::OpenInline { .. } => "image",
                    Command::AttachImage { .. } => "upload",
                    Command::Send { .. } | Command::Reply {..} => "send",
                    Command::Edit {..} => "edit",
                    Command::React {..} => "react",
                    Command::Redact {..} => "redact",
                    Command::History {..} => "history",
                    Command::RetrySend {..} => "retry-send",
                    Command::Discard {..} => "discard",
                    Command::Forward(_) => "forward",
                    Command::Retry | Command::Foreground(_) => "retry",
                };
                (action, state.command(client, command, &ui).await)
            }
            result = state.background() => ("older", match result {
                Ok(update) => ui.send(update).await.map_err(Into::into),
                Err(error) => Err(error),
            }),
            Some(event) = client.events.recv() => ("retry", state.events(client, event, &ui).await),
            _ = ui.closed() => break,
            else => break,
        };
        if let Err(error) = result
            && ui
                .send(Update::Failed {
                    action,
                    message: error.to_string(),
                })
                .await
                .is_err()
        {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_short_live_timelines_need_initial_history() {
        assert!(should_prefill(None, 0));
        assert!(should_prefill(None, 1));
        assert!(!should_prefill(None, 20));
        assert!(!should_prefill(Some("$focused"), 1));
    }

    #[tokio::test]
    async fn a_slow_search_can_be_superseded_without_blocking_other_jobs() {
        let mut state = State::default();
        let (send, recv) = oneshot::channel::<()>();
        state.searching.start(async move {
            let _ = recv.await;
            (Default::default(), Update::Status("stale".into()))
        });
        state.forwarding.start(async {
            ForwardReport {
                room: "source".into(),
                sent: 1,
                failures: vec![],
            }
        });
        assert!(matches!(state.background().await, Ok(Update::Forwarded(_))));
        assert!(state.searching.busy());
        state
            .searching
            .start(async { (Default::default(), Update::Status("latest".into())) });
        assert!(send.send(()).is_err());
        assert!(matches!(state.background().await, Ok(Update::Status(s)) if s == "latest"));
        assert!(!state.searching.busy());
    }

    #[tokio::test]
    async fn background_tasks_cannot_resume_on_a_different_account() {
        let mut state = State::default();
        let (send, recv) = oneshot::channel::<()>();
        state.session_tasks.spawn(async move {
            let _ = recv.await;
        });
        let (read, wait) = oneshot::channel::<()>();
        state.receipts.spawn(async move {
            let _ = wait.await;
        });
        state.before_transition().await.unwrap();
        assert!(send.send(()).is_err() && read.send(()).is_err());
    }

    #[tokio::test]
    async fn ignores_stale_subscriptions_even_when_room_ids_match() {
        let dir = tempfile::tempdir().unwrap();
        let mut client = Client::open(dir.path()).unwrap();
        let (ui, updates) = async_channel::bounded(4);
        let mut state = State {
            active: Some(Timeline {
                show_events: false,
                pagination: Default::default(),
                rich: Default::default(),
                permissions: None,
                focus: None,
                room: "!example:localhost".into(),
                snapshot: SubscribeOk {
                    subscription: SubscriptionId(2),
                    items: vec![],
                    aggregations: vec![],
                },
                reached_start: false,
            }),
            ..State::default()
        };
        let pagination = |id| CoreEvent::TimelinePagination {
            subscription: SubscriptionId(id),
            loading: false,
            reached_start: true,
        };
        state.events(&mut client, pagination(1), &ui).await.unwrap();
        assert!(updates.is_empty());
        state.events(&mut client, pagination(2), &ui).await.unwrap();
        assert!(matches!(
            updates.recv().await.unwrap(),
            Update::Timeline {
                reached_start: true,
                ..
            }
        ));
        client.shutdown().await;
    }
}
