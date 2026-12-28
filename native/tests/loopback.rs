//! Run both phases in separate processes with tests/loopback.py.
#![recursion_limit = "512"]

use std::{env, fs, path::PathBuf, time::Duration};

use anyhow::{Context, Result, anyhow, ensure};
use sable_core::{
    api::timeline::SubscribeOk,
    protocol::{CoreEvent, RoomStateView, SessionInfo, TimelineItemContentView as Content},
    ruma::events::room::MediaSource,
};
use sable_plus_native::client::{Client, apply_diffs};
use serde_json::{Value, json};
use tokio::time::timeout;

const TEXT: &str = "本机加密收发，。中文测试。 · Sable";
const WAIT: Duration = Duration::from_secs(45);

struct Fixture {
    directory: PathBuf,
    host: String,
    room: String,
    bridge: String,
    png: Vec<u8>,
}

impl Fixture {
    fn open() -> Result<Self> {
        let directory = PathBuf::from(env::var("SABLE_LOOPBACK_DIR")?);
        let port: u16 = env::var("SABLE_LOOPBACK_PORT")?.parse()?;
        ensure!(port != 0);
        let png = fs::read(directory.join("sample.png"))?;
        sable_core::secrets::install_file_secrets(&directory);
        Ok(Self {
            bridge: fs::read_to_string(directory.join("bridge.txt"))?,
            directory,
            host: format!("127.0.0.1:{port}"),
            room: env::var("SABLE_LOOPBACK_ROOM")?,
            png,
        })
    }

    async fn login(&self, name: &str) -> Result<(Client, SessionInfo)> {
        let passwords: Value =
            serde_json::from_slice(&fs::read(self.directory.join("passwords.json"))?)?;
        let password = passwords[name]
            .as_str()
            .context("missing fixture password")?;
        let client = Client::open(&self.directory.join(name))?;
        let session = client
            .login(&format!("http://{}", self.host), name, password.into())
            .await?;
        ensure!(session.user_id.as_str() == format!("@{name}:{}", self.host));
        Ok((client, session))
    }

    async fn subscribe(&self, client: &mut Client) -> Result<SubscribeOk> {
        let mut list = client.rooms().await?;
        while !list.rooms.iter().any(|row| {
            row.room_id.as_str() == self.bridge && matches!(row.state, RoomStateView::Joined)
        }) || !list.rooms.iter().any(|row| {
            row.room_id.as_str() == self.room
                && matches!(row.state, RoomStateView::Joined)
                && row.encrypted == Some(true)
        }) {
            if let CoreEvent::RoomListDiff {
                subscription,
                diffs,
                ..
            } = client.events.recv().await.context("room stream closed")?
                && subscription == list.subscription
            {
                apply_diffs(&mut list.rooms, diffs)?;
            }
        }
        client.subscribe(&self.room).await
    }

    async fn send(&self, alice: &Client) -> Result<()> {
        alice.send(&self.room, TEXT.into()).await?;
        alice
            .send_image(&self.room, self.directory.join("sample.png"))
            .await
    }

    async fn receive(
        &self,
        bob: &mut Client,
        mut timeline: SubscribeOk,
        session: &SessionInfo,
    ) -> Result<Value> {
        let sender = format!("@alice:{}", self.host);
        loop {
            let mut text = None;
            let mut image = None;
            for row in &timeline.items {
                let Some(id) = &row.event_id else { continue };
                if row.is_own
                    || row
                        .sender
                        .as_ref()
                        .is_none_or(|user| user.as_str() != sender)
                {
                    continue;
                }
                match &row.content {
                    Content::Message { body, .. } if body == TEXT => text = Some(id),
                    Content::Image {
                        filename, source, ..
                    } if filename == "sample.png" => {
                        image = Some((id, source));
                    }
                    _ => {}
                }
            }
            if let (Some(text), Some((image, source))) = (text, image) {
                ensure!(text != image);
                let MediaSource::Encrypted(media) = serde_json::from_str(source)? else {
                    anyhow::bail!("expected an encrypted media descriptor");
                };
                ensure!(
                    media
                        .url
                        .as_str()
                        .starts_with(&format!("mxc://{}/", self.host))
                );
                let bytes = bob
                    .core
                    .fetch_media(source.clone(), 0, 0, false)
                    .await
                    .map_err(|e| anyhow!("fetching PNG failed: {:?}", e.code))?;
                ensure!(
                    bytes == self.png,
                    "decrypted PNG does not match the original"
                );
                // Leave only public identifiers for the next process and raw HTTP checks.
                return Ok(json!({
                    "device": session.device_id, "text": text, "image": image, "mxc": media.url,
                }));
            }
            if let CoreEvent::TimelineDiff {
                subscription,
                diffs,
            } = bob.events.recv().await.context("timeline stream closed")?
                && subscription == timeline.subscription
            {
                apply_diffs(&mut timeline.items, diffs)?;
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires tests/loopback.py and its disposable Synapse"]
async fn encrypted_roundtrip() -> Result<()> {
    let fixture = Fixture::open()?;
    let (mut bob, session) = timeout(WAIT, fixture.login("bob"))
        .await
        .context("Bob login")??;
    let timeline = timeout(WAIT, fixture.subscribe(&mut bob))
        .await
        .context("Bob room sync")??;
    let (mut alice, _) = timeout(WAIT, fixture.login("alice"))
        .await
        .context("Alice login")??;
    timeout(WAIT, fixture.subscribe(&mut alice))
        .await
        .context("Alice room sync")??;
    let joined = sable_plus_native::members::list(&bob.core, &fixture.room, None).await?;
    ensure!(joined.len() == 2);
    ensure!(
        joined
            .iter()
            .any(|m| m.id == format!("@alice:{}", fixture.host)
                && m.level == 100
                && m.role == "管理员")
    );
    ensure!(
        joined
            .iter()
            .any(|m| m.id == format!("@bob:{}", fixture.host) && m.level == 0 && m.role == "成员")
    );
    let bridge = sable_plus_native::members::list(&bob.core, &fixture.bridge, None).await?;
    ensure!(bridge.len() == 2);
    ensure!(
        bridge
            .iter()
            .any(|m| m.id == format!("@alice:{}", fixture.host)
                && m.level == 100
                && m.role == "Matrix 房间管理员")
    );
    ensure!(
        bridge
            .iter()
            .any(|m| m.id == format!("@bob:{}", fixture.host) && m.level == 75 && m.role == "群主")
    );
    timeout(WAIT, fixture.send(&alice))
        .await
        .context("send text and PNG")??;
    let received = timeout(WAIT, fixture.receive(&mut bob, timeline, &session))
        .await
        .context("receive and decrypt text and PNG")??;
    bob.shutdown().await;
    alice.shutdown().await;
    fs::write(
        fixture.directory.join("received.json"),
        serde_json::to_vec(&received)?,
    )?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires tests/loopback.py after encrypted_roundtrip"]
async fn encrypted_restore() -> Result<()> {
    let fixture = Fixture::open()?;
    let original: Value =
        serde_json::from_slice(&fs::read(fixture.directory.join("received.json"))?)?;
    let mut bob = Client::open(&fixture.directory.join("bob"))?;
    let session = timeout(WAIT, bob.restore())
        .await
        .context("restore")??
        .context("missing session")?;
    ensure!(session.user_id.as_str() == format!("@bob:{}", fixture.host));
    ensure!(!session.needs_reauth && original["device"] == session.device_id);
    let timeline = timeout(WAIT, fixture.subscribe(&mut bob))
        .await
        .context("restored room sync")??;
    let restored = timeout(WAIT, fixture.receive(&mut bob, timeline, &session))
        .await
        .context("recover decrypted history")??;
    ensure!(restored == original, "restored history changed");
    use sable_plus_native::search::{Search, SearchOrder, SearchRequest};
    let mut search = Search::default();
    for order in [SearchOrder::Recent, SearchOrder::Oldest, SearchOrder::Rank] {
        let req = SearchRequest {
            token: 1,
            room: Some(fixture.room.clone()),
            sender: format!("@alice:{}", fixture.host),
            query: "加密".into(),
            order,
            page: 0,
            server: false,
        };
        timeout(WAIT, async {
            loop {
                let (hits, more) = search.page(&bob.core, &req, &[]).await?;
                if let Some(hit) = hits.first() {
                    ensure!(!more && hits.len() == 1 && hit.event == original["text"]);
                    let context = bob.subscribe_at(&fixture.room, Some(&hit.event)).await?;
                    ensure!(context.items.iter().any(|row| {
                        row.event_id
                            .as_ref()
                            .is_some_and(|id| id.as_str() == hit.event)
                    }));
                    bob.unsubscribe(context.subscription).await?;
                    return Ok::<_, anyhow::Error>(());
                }
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
        })
        .await
        .context("encrypted index search")??;
        for text in ["，", "。", "，。", "中文测试。", "。，"] {
            let req = SearchRequest {
                query: text.to_owned(),
                ..req.clone()
            };
            let (hits, more) = search.page(&bob.core, &req, &[]).await?;
            ensure!(!more);
            if text == "。，" {
                ensure!(hits.is_empty(), "unrelated punctuation matched");
            } else {
                ensure!(
                    hits.len() == 1 && hits[0].event == original["text"],
                    "missing punctuation {text}"
                );
            }
        }
    }
    bob.shutdown().await;
    fs::write(
        fixture.directory.join("restored.json"),
        serde_json::to_vec(&restored)?,
    )?;
    Ok(())
}
