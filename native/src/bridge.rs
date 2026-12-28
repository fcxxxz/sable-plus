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

pub use crate::members::{Member, Presence};
pub use crate::search::{SearchHit, SearchOrder, SearchRequest};
pub use crate::view::{Line, Room};
use crate::{
    client::{Client, apply_diffs, failure},
    view,
};

const SERVICE: &str = "io.github.fcxxxz.sable-plus-native";

pub enum Command {
    Login {
        server: String,
        user: String,
        password: String,
    },
    Logout,
    Select(String),
    Members(String),
    Read {
        room: String,
        event: String,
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
    SignedOut,
    SignedIn {
        user: String,
        server: String,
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
    Status(String),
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
        reached_start: bool,
    },
    Sent {
        room: String,
        body: String,
    },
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

fn profile() -> Result<PathBuf> {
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

struct Timeline {
    focus: Option<String>,
    room: String,
    snapshot: SubscribeOk,
    reached_start: bool,
}

impl Timeline {
    fn update(&self) -> Update {
        Update::Timeline {
            room: self.room.clone(),
            lines: self.snapshot.items.iter().filter_map(view::line).collect(),
            reached_start: self.reached_start,
        }
    }
}

#[derive(Default)]
struct State {
    lookup: crate::members::Lookup,
    search: crate::search::Search,
    account_id: Option<String>,
    locked: bool,
    rooms: Option<SubscribeRoomListOk>,
    active: Option<Timeline>,
    images: tokio::task::JoinSet<()>,
    receipts: tokio::task::JoinSet<()>,
}

impl State {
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
        *self = Self::default();
        let Some(session) = session else {
            ui.send(Update::SignedOut).await?;
            return Ok(());
        };
        self.account_id = Some(session.account_id);
        ui.send(Update::SignedIn {
            user: session.user_id.to_string(),
            server: session.homeserver,
        })
        .await?;
        let status = client
            .core
            .run(SyncStatusParams {})
            .await
            .map_err(failure)?;
        ui.send(sync_status(status)).await?;
        self.list(client, ui).await
    }

    async fn list(&mut self, client: &Client, ui: &Sender<Update>) -> Result<()> {
        let rooms = client.rooms().await?;
        let projected = view::rooms(&rooms.rooms);
        if let Some(previous) = self.rooms.replace(rooms) {
            let _ = client.unsubscribe(previous.subscription).await;
        }
        ui.send(Update::Rooms(projected)).await?;
        Ok(())
    }

    async fn select(
        &mut self,
        client: &Client,
        room: String,
        focus: Option<String>,
        ui: &Sender<Update>,
    ) -> Result<()> {
        let snapshot = client.subscribe_at(&room, focus.as_deref()).await?;
        if self.active.as_ref().is_none_or(|t| t.room != room) {
            self.lookup = Default::default();
        }
        let next = Timeline {
            focus,
            room,
            snapshot,
            reached_start: false,
        };
        let update = next.update();
        if let Some(old) = self.active.replace(next) {
            let _ = client.unsubscribe(old.snapshot.subscription).await;
        }
        ui.send(update).await?;
        Ok(())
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
                ensure!(self.rooms.is_none(), "已有登录会话");
                let session = client.login(&server, &user, password).await?;
                self.begin(client, Some(session), ui).await?;
            }
            Command::Logout => {
                if let Err(error) = client.logout().await {
                    if client.core.user_id().is_none() {
                        self.begin(client, None, ui).await?;
                    }
                    return Err(error);
                }
                self.begin(client, None, ui).await?;
            }
            Command::Retry if self.rooms.is_none() => {
                self.begin(client, client.restore().await?, ui).await?
            }
            Command::Retry => client.retry().await?,
            Command::Foreground(active) => client.core.update_app_in_foreground(active).await,
            Command::Select(room) => self.select(client, room, None, ui).await?,
            Command::Focus { room, event } => self.select(client, room, Some(event), ui).await?,
            Command::Read { room, event } => {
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
                    // Use the shared core's private read receipts, targeted only at
                    // the last event actually shown. Never mark a whole room by ID.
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
                let (hits, more, error) =
                    match self.search.page(&client.core, &request, rooms).await {
                        Ok((hits, more)) => (hits, more, None),
                        Err(error) => (vec![], false, Some(error.to_string())),
                    };
                ui.send(Update::SearchResults {
                    token: request.token,
                    hits,
                    more,
                    error,
                })
                .await?;
            }
            Command::Older => {
                let active = self.active.as_mut().context("请先选择会话")?;
                if !active.reached_start {
                    active.reached_start = client.older(active.snapshot.subscription).await?;
                }
                ui.send(active.update()).await?;
            }
            Command::OpenImage { room, id } => {
                let active = self
                    .active
                    .as_ref()
                    .filter(|active| active.room == room)
                    .context("会话已切换")?;
                let item = active
                    .snapshot
                    .items
                    .iter()
                    .find(|item| item.id == id && item.redacted_on_ban != Some(true))
                    .context("图片已被移除")?;
                let sable_core::protocol::TimelineItemContentView::Image { source, size, .. } =
                    &item.content
                else {
                    anyhow::bail!("图片不可用");
                };
                ensure!(
                    size.is_none_or(|size| size <= 100 * 1024 * 1024),
                    "图片超过 100 MiB"
                );
                let directory = profile()?.join("temporary-viewed-images");
                let core = client.core.clone();
                let source = source.clone();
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
            }
            Command::AttachImage { room, path } => {
                ensure!(
                    self.active
                        .as_ref()
                        .is_some_and(|active| active.room == room),
                    "会话已切换，请重新选择图片"
                );
                ensure!(!self.locked, "账号已锁定");
                ensure!(
                    self.active
                        .as_ref()
                        .is_some_and(|active| active.focus.is_none()),
                    "请先返回实时会话"
                );
                client.send_image(&room, path).await?;
                ui.send(Update::AttachmentQueued { room }).await?;
            }
            Command::Send { room, body } => {
                ensure!(
                    self.active
                        .as_ref()
                        .is_some_and(|active| active.room == room),
                    "会话已切换，请检查发送目标"
                );
                ensure!(!self.locked, "账号已锁定");
                ensure!(
                    self.active
                        .as_ref()
                        .is_some_and(|active| active.focus.is_none()),
                    "请先返回实时会话"
                );
                client.send(&room, body.clone()).await?;
                ui.send(Update::Sent { room, body }).await?;
            }
        }
        Ok(())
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
        for _ in 0..128 {
            let Some(current) = event.take().or_else(|| client.events.try_recv().ok()) else {
                break;
            };
            match current {
                CoreEvent::AccountLockChanged { account_id, locked }
                    if self.account_id.as_ref() == Some(&account_id) =>
                {
                    self.locked = locked;
                    ui.send(Update::Locked(locked)).await?;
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
                CoreEvent::MembersChanged { room_id, .. }
                | CoreEvent::PowerLevelsChanged { room_id }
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
                CoreEvent::SessionEnded { .. } => {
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
        if members_changed && let Some(active) = &self.active {
            ui.send(Update::MembersChanged(active.room.clone())).await?;
        }
        if rooms_dirty && let Some(list) = &self.rooms {
            ui.send(Update::Rooms(view::rooms(&list.rooms))).await?;
        }
        if timeline_dirty && let Some(active) = &self.active {
            ui.send(active.update()).await?;
        }
        Ok(())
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

async fn drive(client: &mut Client, commands: Receiver<Command>, ui: Sender<Update>) {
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
        let (action, result) = tokio::select! {
            Ok(command) = commands.recv() => {
                let action = match command {
                    Command::Login { .. } => "login",
                    Command::Logout => "logout",
                    Command::Select(_) | Command::Focus { .. } => "select",
                    Command::Search(_) => "search",
                    Command::Read {..} => "read",
                    Command::Members(_) | Command::Presence {..} => "members",
                    Command::Older => "older",
                    Command::OpenImage { .. } => "image",
                    Command::AttachImage { .. } => "upload",
                    Command::Send { .. } => "send",
                    Command::Retry | Command::Foreground(_) => "retry",
                };
                (action, state.command(client, command, &ui).await)
            }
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

    #[tokio::test]
    async fn ignores_stale_subscriptions_even_when_room_ids_match() {
        let dir = tempfile::tempdir().unwrap();
        let mut client = Client::open(dir.path()).unwrap();
        let (ui, updates) = async_channel::bounded(4);
        let mut state = State {
            lookup: Default::default(),
            search: Default::default(),
            account_id: None,
            locked: false,
            rooms: None,
            images: Default::default(),
            receipts: Default::default(),
            active: Some(Timeline {
                focus: None,
                room: "!example:localhost".into(),
                snapshot: SubscribeOk {
                    subscription: SubscriptionId(2),
                    items: vec![],
                    aggregations: vec![],
                },
                reached_start: false,
            }),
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
