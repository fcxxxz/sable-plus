//! Run both phases in separate processes with tests/loopback.py.
#![recursion_limit = "512"]

use std::{env, fs, path::PathBuf, time::Duration};

use anyhow::{Context, Result, anyhow, ensure};
use sable_core::{
    api::timeline::SubscribeOk,
    protocol::{
        CoreEvent, RoomStateView, SessionInfo, TimelineItemContentView as Content, TimelineItemView,
    },
    ruma::events::room::MediaSource,
};
use sable_plus_native::{
    bridge::ForwardRequest,
    client::{Client, apply_diffs},
    view::{self, Room},
};
use serde_json::{Value, json};
use tokio::time::{Instant, timeout, timeout_at};

const TEXT: &str = "本机加密收发，。中文测试。 · Sable";
const WAIT: Duration = Duration::from_secs(45);

async fn wait_for(
    client: &mut Client,
    timeline: &mut SubscribeOk,
    stage: &'static str,
    matches: impl Fn(&TimelineItemView) -> bool,
) -> Result<TimelineItemView> {
    let deadline = Instant::now() + WAIT;
    loop {
        if let Some(item) = timeline.items.iter().find(|item| matches(item)) {
            return Ok(item.clone());
        }
        if let CoreEvent::TimelineDiff {
            subscription,
            diffs,
        } = timeout_at(deadline, client.events.recv())
            .await
            .context(stage)?
            .context("timeline stream closed")?
            && subscription == timeline.subscription
        {
            apply_diffs(&mut timeline.items, diffs)?;
        }
    }
}

struct Fixture {
    directory: PathBuf,
    host: String,
    room: String,
    safe: String,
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
            safe: fs::read_to_string(directory.join("safe.txt"))?,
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

    async fn subscribe(&self, client: &mut Client) -> Result<(SubscribeOk, Vec<Room>)> {
        let mut list = client.rooms().await?;
        let expected = [
            (&self.room, true),
            (&self.safe, true),
            (&self.bridge, false),
        ];
        while !expected.iter().all(|(id, encrypted)| {
            list.rooms.iter().any(|row| {
                row.room_id.as_str() == id.as_str()
                    && matches!(row.state, RoomStateView::Joined)
                    && row.encrypted == Some(*encrypted)
            })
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
        Ok((
            client.subscribe(&self.room).await?,
            view::rooms(&list.rooms),
        ))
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
        timeline: &mut SubscribeOk,
        session: &SessionInfo,
    ) -> Result<Value> {
        let sender = format!("@alice:{}", self.host);
        let from_alice = |row: &TimelineItemView| {
            !row.is_own
                && row.event_id.is_some()
                && row
                    .sender
                    .as_ref()
                    .is_some_and(|user| user.as_str() == sender)
        };
        let text = wait_for(bob, timeline, "decrypt text", |row| {
            from_alice(row) && matches!(&row.content, Content::Message { body, .. } if body == TEXT)
        })
        .await?
        .event_id
        .context("missing text ID")?;
        let row = wait_for(bob, timeline, "decrypt PNG", |row| {
            from_alice(row)
                && matches!(&row.content, Content::Image { filename, .. } if filename == "sample.png")
        }).await?;
        let image = row.event_id.context("missing image ID")?;
        ensure!(text != image);
        let Content::Image { source, .. } = row.content else {
            anyhow::bail!("missing PNG");
        };
        let MediaSource::Encrypted(media) = serde_json::from_str(&source)? else {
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
            .fetch_media(source, 0, 0, false)
            .await
            .map_err(|e| anyhow!("fetching PNG failed: {:?}", e.code))?;
        ensure!(
            bytes == self.png,
            "decrypted PNG does not match the original"
        );
        // Leave only public identifiers for the next process and raw HTTP checks.
        Ok(json!({
            "device": session.device_id, "text": text, "image": image, "mxc": media.url,
        }))
    }

    async fn message_actions(
        &self,
        bob: &mut Client,
        timeline: &mut SubscribeOk,
        alice: &mut Client,
        observer: &mut SubscribeOk,
        rooms: &[Room],
        text: &str,
    ) -> Result<()> {
        const REPLY: &str = "收到图片";
        const EDIT: &str = "已确认图片";
        const EMOJI: &str = "🚀";
        const REASON: &str = "本机撤回测试";
        let sender = format!("@bob:{}", self.host);
        let room = self.room.as_str();

        let is_text =
            |row: &TimelineItemView| row.event_id.as_ref().is_some_and(|id| id.as_str() == text);
        let original = wait_for(bob, timeline, "find Alice's text", is_text).await?;
        ensure!(
            bob.edit(room, &original, "拒绝编辑".into()).await.is_err(),
            "Bob edited another member's text"
        );
        ensure!(
            bob.redact(room, &original, None).await.is_err(),
            "Bob retracted another member's text without permission"
        );

        // Wait for the second device to see each change before toggling again.
        let subscription = Some(timeline.subscription);
        for (adding, stage) in [(true, "add reaction"), (false, "remove reaction")] {
            let target = wait_for(bob, timeline, stage, |row| {
                is_text(row) && row.reactions.is_empty() == adding
            })
            .await?;
            bob.react(room, &target, EMOJI.into(), subscription).await?;
            let seen = wait_for(alice, observer, stage, |row| {
                is_text(row) && row.reactions.is_empty() != adding
            })
            .await?;
            if adding {
                ensure!(seen.reactions.len() == 1);
                let reaction = &seen.reactions[0];
                ensure!(
                    reaction.key == EMOJI
                        && reaction.senders.len() == 1
                        && reaction.senders[0].as_str() == sender
                );
            }
        }

        let from_bob = |row: &TimelineItemView| {
            !row.is_own
                && row
                    .sender
                    .as_ref()
                    .is_some_and(|user| user.as_str() == sender)
        };
        let replies_to_text = |row: &TimelineItemView| {
            row.in_reply_to
                .as_ref()
                .is_some_and(|target| target.event_id.as_str() == text)
        };
        bob.reply(room, text, REPLY.into()).await?;
        let seen = wait_for(alice, observer, "receive reply", |row| {
            from_bob(row)
                && matches!(
                    &row.content,
                    Content::Message { body, edited: false, .. } if body == REPLY
                )
        })
        .await?;
        ensure!(replies_to_text(&seen), "incorrect reply target");
        let reply = seen.event_id.context("missing reply ID")?;
        let is_reply = |row: &TimelineItemView| row.event_id.as_ref() == Some(&reply);
        let own_reply = wait_for(bob, timeline, "sync own reply", |row| {
            is_reply(row) && row.is_own && row.send_state.is_none()
        })
        .await?;

        // Only the plaintext destination needs confirmation. Reject the whole
        // batch, including the first (encrypted) destination, before any send.
        let mut request = ForwardRequest {
            room: self.room.clone(),
            events: vec![reply.to_string()],
            revisions: Default::default(),
            targets: vec![self.safe.clone(), self.bridge.clone()],
            include_metadata: true,
            confirmation: None,
        };
        let prompt = request
            .required_confirmation(rooms)?
            .context("missing downgrade warning")?;
        ensure!(prompt.unprotected == std::slice::from_ref(&self.bridge));
        ensure!(
            bob.forward(&request, rooms, &timeline.items).await.is_err(),
            "unconfirmed batch accepted"
        );

        bob.edit(room, &own_reply, EDIT.into()).await?;
        let edited = |row: &TimelineItemView| {
            is_reply(row)
                && matches!(&row.content, Content::Message { body, edited: true, .. } if body == EDIT)
        };
        let seen = wait_for(alice, observer, "receive edit", edited).await?;
        ensure!(replies_to_text(&seen), "edit lost reply target");
        let own_edit = wait_for(bob, timeline, "sync own edit", |row| {
            edited(row) && row.revision.is_some()
        })
        .await?;
        let versions = alice.history(room, reply.as_str()).await?;
        ensure!(
            versions.len() == 2
                && versions[0].body == REPLY
                && versions[1].body == EDIT
                && versions[0].timestamp <= versions[1].timestamp,
            "unexpected revision history"
        );

        request.confirmation = Some(prompt.clone());
        ensure!(
            bob.forward(&request, rooms, &timeline.items).await.is_err(),
            "stale revision accepted"
        );
        let stale = bob
            .forward(&request, rooms, std::slice::from_ref(&own_reply))
            .await?;
        ensure!(
            stale.sent == 0 && stale.failures.len() == 2,
            "forwarded different content from preview"
        );
        request.revisions.insert(
            reply.to_string(),
            own_edit.revision.as_ref().unwrap().to_string(),
        );
        request.targets = vec![self.bridge.clone()];
        request.confirmation = Some(prompt);
        ensure!(
            bob.forward(&request, rooms, &timeline.items).await.is_err(),
            "reused a stale confirmation for different destinations"
        );
        request.confirmation = request.required_confirmation(rooms)?;
        ensure!(request.confirmation.is_some());
        let report = bob.forward(&request, rooms, &timeline.items).await?;
        ensure!(
            report.sent == 1 && report.failures.is_empty(),
            "confirmed forward failed"
        );

        bob.redact(room, &own_edit, Some(REASON.into())).await?;
        wait_for(alice, observer, "receive retraction with reason", |row| {
            is_reply(row)
                && matches!(
                    &row.content,
                    Content::Redacted { reason: Some(reason), .. } if reason == REASON
                )
        })
        .await?;

        // Two encrypted revisions can have exactly the same plain fallback.
        // Verify the other device can distinguish them *only* inside spoilers.
        bob.send(room, "**结局** ||蓝色||".into()).await?;
        let first = wait_for(bob, timeline, "sync spoiler", |item| {
            item.is_own
                && item.event_id.is_some()
                && item.send_state.is_none()
                && matches!(&item.content, Content::Message { html, .. } if html.contains("蓝色"))
        })
        .await?;
        let id = first.event_id.as_ref().context("spoiler ID")?;
        wait_for(alice, observer, "receive original spoiler", |item| {
            item.event_id.as_ref() == Some(id)
                && matches!(&item.content, Content::Message { html, .. } if html.contains("蓝色"))
        })
        .await?;
        bob.edit(room, &first, "**结局** ||红色||".into()).await?;
        wait_for(alice, observer, "decrypt spoiler edit", |item| {
            item.event_id.as_ref() == Some(id)
                && item.revision.is_some()
                && matches!(&item.content, Content::Message { html, .. } if html.contains("红色"))
        })
        .await?;
        let edits = alice.history(room, id.as_str()).await?;
        ensure!(edits.len() == 2 && edits[0].body == edits[1].body);
        use sable_plus_native::rich::Block;
        for (version, expected) in edits.iter().zip(["蓝色", "红色"]) {
            ensure!(
                !version.body.contains(expected),
                "spoiler leaked into preview"
            );
            let rich = version
                .rich
                .as_ref()
                .context("missing formatted revision")?;
            ensure!(rich.blocks.iter().any(|block| matches!(block, Block::Spoiler { blocks, .. }
                if matches!(blocks.as_slice(), [Block::Text { text, .. }] if text == expected)
            )), "lost hidden revision");
        }

        let mut destination = alice.subscribe(&self.bridge).await?;
        let forwarded = wait_for(alice, &mut destination, "receive forwarded edit", |row| {
            from_bob(row) && matches!(&row.content, Content::Message { body, .. } if body == EDIT)
        })
        .await?;
        let origin = forwarded.forwarded.context("missing forward metadata")?;
        ensure!(
            forwarded.in_reply_to.is_none()
                && origin.sender.is_none()
                && origin.room_id.is_none()
                && origin.event_id.is_none(),
            "forward exposed private source metadata"
        );
        Ok(())
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires tests/loopback.py and its disposable Synapse"]
async fn encrypted_roundtrip() -> Result<()> {
    let fixture = Fixture::open()?;
    let (mut bob, session) = timeout(WAIT, fixture.login("bob"))
        .await
        .context("Bob login")??;
    let (mut timeline, rooms) = timeout(WAIT, fixture.subscribe(&mut bob))
        .await
        .context("Bob room sync")??;
    let (mut alice, _) = timeout(WAIT, fixture.login("alice"))
        .await
        .context("Alice login")??;
    let (mut alice_timeline, _) = timeout(WAIT, fixture.subscribe(&mut alice))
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
    let received = timeout(WAIT, fixture.receive(&mut bob, &mut timeline, &session))
        .await
        .context("receive and decrypt text and PNG")??;
    timeout(
        WAIT * 3,
        fixture.message_actions(
            &mut bob,
            &mut timeline,
            &mut alice,
            &mut alice_timeline,
            &rooms,
            received["text"].as_str().context("missing text ID")?,
        ),
    )
    .await
    .context("message actions")??;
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
    let (mut timeline, _) = timeout(WAIT, fixture.subscribe(&mut bob))
        .await
        .context("restored room sync")??;
    let restored = timeout(WAIT, fixture.receive(&mut bob, &mut timeline, &session))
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

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires a fresh disposable Synapse via tests/loopback.py"]
async fn accounts_start() -> Result<()> {
    let fixture = Fixture::open()?;
    let (client, alice) = fixture.login("alice").await?;
    let passwords: Value =
        serde_json::from_slice(&fs::read(fixture.directory.join("passwords.json"))?)?;
    let host = format!("http://{}", fixture.host);
    let bob = client
        .login(&host, "bob", passwords["bob"].as_str().unwrap().into())
        .await?;
    ensure!(alice.account_id != bob.account_id && alice.device_id != bob.device_id);
    ensure!(client.accounts().await?.len() == 2);
    ensure!(client.remove_account(&bob.account_id).await.is_err());
    ensure!(
        client
            .login(&host, "bob", passwords["bob"].as_str().unwrap().into())
            .await
            .is_err()
    );
    ensure!(client.switch_account(&alice.account_id).await?.device_id == alice.device_id);
    ensure!(client.switch_account(&bob.account_id).await?.device_id == bob.device_id);
    ensure!(client.switch_account("missing").await.is_err());
    ensure!(client.restore().await?.unwrap().device_id == bob.device_id);
    fs::write(
        fixture.directory.join("account-ids"),
        serde_json::to_vec(&json!({
            "alice":alice.account_id,"bob":bob.account_id,"alice_device":alice.device_id,"bob_device":bob.device_id
        }))?,
    )?;
    client.shutdown().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires accounts_start and tests/loopback.py"]
async fn accounts_restore() -> Result<()> {
    let fixture = Fixture::open()?;
    let ids: Value = serde_json::from_slice(&fs::read(fixture.directory.join("account-ids"))?)?;
    let mut primary = Client::open(&fixture.directory.join("alice"))?;
    let bob = primary.restore().await?.context("restore Bob")?;
    ensure!(bob.account_id == ids["bob"] && bob.device_id == ids["bob_device"]);
    ensure!(primary.accounts().await?.len() == 2);
    timeout(WAIT, fixture.subscribe(&mut primary)).await??;
    let (other, third) = fixture.login("bob").await?;
    ensure!(third.device_id != bob.device_id);
    let passwords: Value =
        serde_json::from_slice(&fs::read(fixture.directory.join("passwords.json"))?)?;
    let password = passwords["bob"].as_str().unwrap();
    use sable_plus_native::security::{Request, Response, execute};
    let own = third.device_id.clone();
    execute(
        &other.core,
        Request::Rename {
            device: own.clone(),
            name: "备用设备".into(),
        },
    )
    .await?;
    let Response::Overview(status) = execute(&other.core, Request::Overview).await? else {
        anyhow::bail!("missing overview")
    };
    ensure!(
        status
            .devices
            .iter()
            .any(|d| d.is_own && d.display_name.as_deref() == Some("备用设备"))
    );
    ensure!(
        execute(
            &other.core,
            Request::Revoke {
                devices: vec![bob.device_id.clone(), own],
                password: None
            }
        )
        .await
        .is_err()
    );
    let revoke = |password| Request::Revoke {
        devices: vec![bob.device_id.clone()],
        password,
    };
    let mut result = execute(&other.core, revoke(None)).await?;
    if matches!(
        result,
        Response::Revoke {
            challenge: true,
            ..
        }
    ) {
        result = execute(&other.core, revoke(Some(password.into()))).await?;
    }
    ensure!(
        matches!(result,Response::Revoke{remaining,error:None,..} if remaining.is_empty()),
        "revocation failed"
    );
    timeout(WAIT, async {
        loop {
            if primary
                .accounts()
                .await?
                .iter()
                .any(|a| a.account_id == bob.account_id && a.needs_reauth)
            {
                return Ok::<_, anyhow::Error>(());
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    })
    .await
    .context("revocation was not observed")??;
    let alice = primary
        .switch_account(ids["alice"].as_str().unwrap())
        .await?;
    ensure!(alice.device_id == ids["alice_device"]);
    ensure!(primary.switch_account(&bob.account_id).await.is_err());
    let host = format!("http://{}", fixture.host);
    let restored = primary
        .login(&host, bob.user_id.as_str(), password.into())
        .await?;
    ensure!(
        restored.user_id == bob.user_id
            && !restored.needs_reauth
            && restored.device_id != bob.device_id
    );
    ensure!(primary.accounts().await?.len() == 2);
    timeout(WAIT, async {
        loop {
            let rows = primary
                .core
                .run(sable_core::api::session::ListAccountsParams {})
                .await
                .map_err(|e| anyhow!("account list: {:?}", e.code))?;
            if rows.len() == 2 && rows.iter().all(|r| !r.needs_reauth) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        Ok::<_, anyhow::Error>(())
    })
    .await
    .context("previous sign-in was not retired")??;
    primary.remove_account(&alice.account_id).await?;
    ensure!(primary.accounts().await?.len() == 1);
    ensure!(primary.restore().await?.unwrap().device_id == restored.device_id);
    primary.logout().await?;
    ensure!(primary.accounts().await?.is_empty());
    other.shutdown().await;
    primary.shutdown().await;
    fs::write(fixture.directory.join("account-verified"), b"ok")?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires test_recovery in tests/loopback.py"]
async fn recover_history() -> Result<()> {
    use sable_plus_native::security::{Request, Response, execute};
    let fixture = Fixture::open()?;
    let (mut alice, first) = fixture.login("alice").await?;
    let (mut timeline, _) = timeout(WAIT, fixture.subscribe(&mut alice)).await??;
    let Response::RecoveryKey(key) = execute(&alice.core, Request::Enable)
        .await
        .context("enable recovery")?
    else {
        anyhow::bail!("missing recovery key")
    };
    ensure!(!key.is_empty());
    alice.send(&fixture.room, TEXT.into()).await?;
    let event = wait_for(
        &mut alice,
        &mut timeline,
        "synced encrypted test message",
        |line| {
            line.is_own
                && line.event_id.is_some()
                && line.send_state.is_none()
                && matches!(&line.content,Content::Message{body,..} if body==TEXT)
        },
    )
    .await?
    .event_id
    .context("event ID")?;
    let mut second = alice.subscribe(&fixture.safe).await?;
    alice.send(&fixture.safe, "另一房间".into()).await?;
    let second_event = wait_for(&mut alice, &mut second, "second encrypted room", |line| {
        line.is_own
            && line.event_id.is_some()
            && line.send_state.is_none()
            && matches!(&line.content,Content::Message{body,..} if body=="另一房间")
    })
    .await?
    .event_id
    .context("second event ID")?;
    let one = fixture.directory.join("one.txt");
    let all = fixture.directory.join("all.txt");
    let phrase = "temporary, fixture only";
    for (room, file) in [(Some(fixture.room.clone()), &one), (None, &all)] {
        execute(
            &alice.core,
            Request::Export {
                room,
                file: file.clone(),
                passphrase: phrase.into(),
            },
        )
        .await?;
        let encrypted = fs::read_to_string(file)?;
        ensure!(
            encrypted.contains("BEGIN MEGOLM SESSION DATA") && !encrypted.contains(&fixture.room)
        );
    }
    timeout(WAIT, async {
        loop {
            let Response::Overview(status) = execute(&alice.core, Request::Overview).await? else {
                unreachable!()
            };
            if status
                .backup
                .is_ok_and(|b| b.cloud_keys.unwrap_or_default() > 0 && b.backed_up_keys > 0)
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(400)).await;
        }
        Ok::<_, anyhow::Error>(())
    })
    .await
    .context("upload keys")??;
    alice.shutdown().await;
    let passwords: Value =
        serde_json::from_slice(&fs::read(fixture.directory.join("passwords.json"))?)?;
    let mut fresh = Client::open(&fixture.directory.join("new-alice"))?;
    let session = fresh
        .login(
            &format!("http://{}", fixture.host),
            "alice",
            passwords["alice"].as_str().unwrap().into(),
        )
        .await?;
    ensure!(first.device_id != session.device_id);
    timeout(WAIT, fixture.subscribe(&mut fresh)).await??;
    ensure!(
        execute(
            &fresh.core,
            Request::Recover("invalid recovery phrase".into())
        )
        .await
        .is_err()
    );
    execute(&fresh.core, Request::Recover(key))
        .await
        .context("recover identity")?;
    let Response::Download(report) = execute(&fresh.core, Request::Download)
        .await
        .context("download old keys")?
    else {
        unreachable!()
    };
    ensure!(
        report.failed == 0
            && report.processed > 0
            && report.processed == report.total.unwrap_or_default()
    );
    let mut focused = fresh
        .subscribe_at(&fixture.room, Some(event.as_str()))
        .await?;
    wait_for(
        &mut fresh,
        &mut focused,
        "read pre-login encrypted history",
        |line| {
            line.event_id.as_ref() == Some(&event)
                && matches!(&line.content,Content::Message{body,..} if body==TEXT)
        },
    )
    .await?;
    fresh.shutdown().await;
    let mut offline = Client::open(&fixture.directory.join("file-import"))?;
    let imported_session = offline
        .login(
            &format!("http://{}", fixture.host),
            "alice",
            passwords["alice"].as_str().unwrap().into(),
        )
        .await?;
    ensure!(
        imported_session.device_id != first.device_id
            && imported_session.device_id != session.device_id
    );
    timeout(WAIT, fixture.subscribe(&mut offline)).await??;
    ensure!(
        execute(
            &offline.core,
            Request::Import {
                file: one.clone(),
                passphrase: "incorrect".into()
            }
        )
        .await
        .is_err()
    );
    let Response::Imported { imported, total } = execute(
        &offline.core,
        Request::Import {
            file: one,
            passphrase: phrase.into(),
        },
    )
    .await?
    else {
        unreachable!()
    };
    ensure!(imported > 0 && imported == total);
    let mut first_room = offline
        .subscribe_at(&fixture.room, Some(event.as_str()))
        .await?;
    wait_for(
        &mut offline,
        &mut first_room,
        "read only selected room",
        |line| {
            line.event_id.as_ref() == Some(&event)
                && matches!(&line.content,Content::Message{body,..} if body==TEXT)
        },
    )
    .await?;
    let mut excluded = offline
        .subscribe_at(&fixture.safe, Some(second_event.as_str()))
        .await?;
    wait_for(
        &mut offline,
        &mut excluded,
        "unselected room still encrypted",
        |line| {
            line.event_id.as_ref() == Some(&second_event)
                && matches!(&line.content, Content::UnableToDecrypt { .. })
        },
    )
    .await?;
    offline.unsubscribe(excluded.subscription).await?;
    let Response::Imported {
        imported: extra,
        total: combined,
    } = execute(
        &offline.core,
        Request::Import {
            file: all,
            passphrase: phrase.into(),
        },
    )
    .await?
    else {
        unreachable!()
    };
    ensure!(extra > 0 && combined > total);
    let mut restored_all = offline
        .subscribe_at(&fixture.safe, Some(second_event.as_str()))
        .await?;
    wait_for(
        &mut offline,
        &mut restored_all,
        "second room decrypted after full import",
        |line| {
            line.event_id.as_ref() == Some(&second_event)
                && matches!(&line.content,Content::Message{body,..} if body=="另一房间")
        },
    )
    .await?;
    offline.shutdown().await;
    fs::write(fixture.directory.join("restored-history"), b"ok")?;
    Ok(())
}
