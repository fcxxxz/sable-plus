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
    let extra = Client::open(&fixture.directory.join("extra-bob"))?;
    let extra_info = extra
        .login(&format!("http://{}", fixture.host), "bob", password.into())
        .await?;
    extra.shutdown().await;
    let requested = vec![bob.device_id.clone(), extra_info.device_id.clone()];
    let mut result = execute(
        &other.core,
        Request::Revoke {
            devices: requested.clone(),
            password: None,
        },
    )
    .await?;
    if let Response::Revoke {
        remaining,
        challenge: true,
        ..
    } = &result
    {
        result = execute(
            &other.core,
            Request::Revoke {
                devices: remaining.clone(),
                password: Some(password.into()),
            },
        )
        .await?;
    }
    ensure!(
        matches!(result,Response::Revoke{remaining,error:None,..} if remaining.is_empty()),
        "revocation failed"
    );
    let Response::Overview(after) = execute(&other.core, Request::Overview).await? else {
        unreachable!()
    };
    ensure!(
        after.devices.iter().any(|d| d.is_own)
            && !after
                .devices
                .iter()
                .any(|d| requested.contains(&d.device_id.to_string()))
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
    alice.send(&fixture.safe, "另一房间，。".into()).await?;
    let second_event = wait_for(&mut alice, &mut second, "second encrypted room", |line| {
        line.is_own
            && line.event_id.is_some()
            && line.send_state.is_none()
            && matches!(&line.content,Content::Message{body,..} if body=="另一房间，。")
    })
    .await?
    .event_id
    .context("second event ID")?;
    use sable_plus_native::search::{Search, SearchOrder, SearchRequest};
    let mut search = Search::default();
    for scope in [Some(fixture.room.clone()), None] {
        for order in [SearchOrder::Recent, SearchOrder::Oldest, SearchOrder::Rank] {
            let request = SearchRequest {
                token: 2,
                room: scope.clone(),
                query: "，。".into(),
                sender: first.user_id.to_string(),
                order,
                page: 0,
                server: false,
            };
            let hits = timeout(WAIT, async {
                loop {
                    let (page, more) = search.page(&alice.core, &request, &[]).await?;
                    ensure!(!more);
                    if page.len() >= if scope.is_none() { 2 } else { 1 } {
                        return Ok::<_, anyhow::Error>(page);
                    }
                    tokio::time::sleep(Duration::from_millis(250)).await;
                }
            })
            .await
            .context("cross-room punctuation search")??;
            ensure!(hits.iter().all(|h| h.sender == request.sender));
            if scope.is_some() {
                ensure!(hits.len() == 1 && hits[0].event == event.as_str());
            } else {
                ensure!(
                    hits.len() == 2
                        && hits.iter().any(|h| h.event == event.as_str())
                        && hits.iter().any(|h| h.event == second_event.as_str())
                );
                if order == SearchOrder::Recent {
                    ensure!(hits[0].event == second_event.as_str());
                }
                if order == SearchOrder::Oldest {
                    ensure!(hits[0].event == event.as_str());
                }
            }
        }
    }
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
                && matches!(&line.content,Content::Message{body,..} if body=="另一房间，。")
        },
    )
    .await?;
    offline.shutdown().await;
    fs::write(fixture.directory.join("restored-history"), b"ok")?;
    Ok(())
}

use sable_core::protocol::VerificationView as Phase;
use sable_plus_native::verification::{self, Action};

async fn phase(
    client: &mut Client,
    flow: &str,
    label: &'static str,
    want: impl Fn(&Phase) -> bool,
) -> Result<Phase> {
    let deadline = Instant::now() + WAIT;
    loop {
        if let CoreEvent::Verification {
            user_id,
            flow_id,
            state,
        } = timeout_at(deadline, client.events.recv())
            .await
            .context(label)?
            .context("events closed")?
            && flow_id == flow
            && client.core.user_id().as_ref() == Some(&user_id)
        {
            if want(&state) {
                return Ok(state);
            }
            ensure!(
                !matches!(state, Phase::Done | Phase::Cancelled { .. }),
                "unexpected verification end during {label}"
            );
        }
    }
}

async fn new_device(fixture: &Fixture, name: &str) -> Result<(Client, SessionInfo)> {
    let passwords: Value =
        serde_json::from_slice(&fs::read(fixture.directory.join("passwords.json"))?)?;
    let mut client = Client::open(&fixture.directory.join(name))?;
    let info = client
        .login(
            &format!("http://{}", fixture.host),
            "alice",
            passwords["alice"].as_str().unwrap().into(),
        )
        .await?;
    timeout(WAIT, fixture.subscribe(&mut client)).await??;
    Ok((client, info))
}

async fn begin_verification(
    first: &mut Client,
    second: &mut Client,
    target: &SessionInfo,
) -> Result<String> {
    use sable_plus_native::security::{Request, Response, execute};
    timeout(WAIT, async {
        loop {
            if let Response::Overview(info) = execute(&first.core, Request::Overview).await?
                && info
                    .devices
                    .iter()
                    .any(|d| d.device_id.as_str() == target.device_id && d.has_keys)
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(400)).await;
        }
        Ok::<_, anyhow::Error>(())
    })
    .await
    .context("wait for device keys")??;
    let flow = verification::start(&first.core, target.device_id.clone()).await?;
    phase(second, &flow, "request", |p| {
        matches!(
            p,
            Phase::Requested {
                initiated_by_us: false,
                is_self: true
            }
        )
    })
    .await?;
    verification::answer(&second.core, flow.clone(), Action::Accept).await?;
    Ok(flow)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires test_verification in tests/loopback.py"]
async fn verify_devices() -> Result<()> {
    use sable_plus_native::security::{Request, execute};
    let fixture = Fixture::open()?;
    let (mut first, _) = new_device(&fixture, "primary").await?;
    execute(&first.core, Request::Enable).await?;
    let (mut second, target) = new_device(&fixture, "sas").await?;
    for mismatch in [true, false] {
        let flow = begin_verification(&mut first, &mut second, &target).await?;
        let choice = phase(&mut first, &flow, "SAS choice", |p| {
            matches!(
                p,
                Phase::Choose {
                    can_compare: true,
                    ..
                } | Phase::Compare { .. }
            )
        })
        .await?;
        let left = if matches!(choice, Phase::Compare { .. }) {
            choice
        } else {
            verification::answer(&first.core, flow.clone(), Action::StartComparison).await?;
            phase(&mut first, &flow, "first compare", |p| {
                matches!(p, Phase::Compare { .. })
            })
            .await?
        };
        let right = phase(&mut second, &flow, "second compare", |p| {
            matches!(p, Phase::Compare { .. })
        })
        .await?;
        let (
            Phase::Compare {
                emojis: a,
                decimals: l,
            },
            Phase::Compare {
                emojis: b,
                decimals: r,
            },
        ) = (left, right)
        else {
            unreachable!()
        };
        ensure!(
            l == r && a.len() == 7 && a.iter().map(|e| &e.symbol).eq(b.iter().map(|e| &e.symbol)),
            "comparison failed"
        );
        if mismatch {
            verification::answer(&second.core, flow.clone(), Action::Mismatch).await?;
            phase(&mut first, &flow, "mismatch on first", |p| {
                matches!(p, Phase::Cancelled { .. })
            })
            .await?;
            phase(&mut second, &flow, "mismatch on second", |p| {
                matches!(p, Phase::Cancelled { .. })
            })
            .await?;
            continue;
        }
        verification::answer(&first.core, flow.clone(), Action::Confirm).await?;
        phase(&mut first, &flow, "one-sided confirmation", |p| {
            matches!(p, Phase::Confirmed)
        })
        .await?;
        verification::answer(&second.core, flow.clone(), Action::Confirm).await?;
        phase(&mut first, &flow, "first complete", |p| {
            matches!(p, Phase::Done)
        })
        .await?;
        phase(&mut second, &flow, "second complete", |p| {
            matches!(p, Phase::Done)
        })
        .await?;
    }
    second.shutdown().await;
    let (mut third, target) = new_device(&fixture, "qr").await?;
    let flow = begin_verification(&mut first, &mut third, &target).await?;
    let Phase::Choose { qr: Some(qr), .. } = phase(&mut first, &flow, "show QR", |p| {
        matches!(p, Phase::Choose { qr: Some(_), .. })
    })
    .await?
    else {
        unreachable!()
    };
    phase(&mut third, &flow, "scan QR", |p| {
        matches!(p, Phase::Choose { can_scan: true, .. })
    })
    .await?;
    ensure!(verification::valid_code(&qr));
    let image = fixture.directory.join("temporary-code.png");
    let length = (qr.width + 8) * 5;
    let bitmap = image::GrayImage::from_fn(length, length, |x, y| {
        let x = (x / 5).wrapping_sub(4);
        let y = (y / 5).wrapping_sub(4);
        let black = x < qr.width
            && y < qr.width
            && qr.modules.as_bytes()[(y * qr.width + x) as usize] == b'1';
        image::Luma([if black { 0 } else { 255 }])
    });
    bitmap.save(&image)?;
    verification::answer(&third.core, flow.clone(), Action::Scan(image.clone())).await?;
    fs::remove_file(image)?;
    phase(&mut first, &flow, "QR scanned", |p| {
        matches!(p, Phase::Scanned)
    })
    .await?;
    verification::answer(&first.core, flow.clone(), Action::Confirm).await?;
    phase(&mut first, &flow, "QR first complete", |p| {
        matches!(p, Phase::Done)
    })
    .await?;
    phase(&mut third, &flow, "QR third complete", |p| {
        matches!(p, Phase::Done)
    })
    .await?;
    third.shutdown().await;
    first.shutdown().await;
    fs::write(fixture.directory.join("verified-devices"), b"ok")?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires test_room_settings in tests/loopback.py"]
async fn room_settings() -> Result<()> {
    use sable_plus_native::room_settings::{Action as Change, History, Join, execute, inspect};
    let fixture = Fixture::open()?;
    let (mut bob, session) = fixture.login("bob").await?;
    timeout(WAIT, fixture.subscribe(&mut bob)).await??;
    let (mut alice, _) = fixture.login("alice").await?;
    timeout(WAIT, fixture.subscribe(&mut alice)).await??;
    ensure!(
        execute(&bob.core, &fixture.room, Change::Name("forbidden".into()))
            .await
            .is_err()
    );
    let room = &fixture.bridge;
    let initial = inspect(&alice.core, room).await?;
    ensure!(initial.encrypted == Some(false) && initial.can_encrypt);
    execute(&alice.core, room, Change::Name("本机测试房间".into())).await?;
    execute(&alice.core, room, Change::Topic("同步主题".into())).await?;
    execute(&alice.core, room, Change::JoinRule(Join::Public)).await?;
    execute(&alice.core, room, Change::Visibility(History::Joined)).await?;
    timeout(WAIT, async {
        loop {
            let view = inspect(&bob.core, room).await?;
            if view.name == "本机测试房间"
                && view.topic == "同步主题"
                && view.rule == Join::Public
                && view.history == Some(History::Joined)
            {
                ensure!(view.encrypted == Some(false));
                break;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        Ok::<_, anyhow::Error>(())
    })
    .await
    .context("public room settings on observer")??;
    execute(&alice.core, room, Change::JoinRule(Join::Invite)).await?;
    execute(&alice.core, room, Change::Direct(true)).await?;
    execute(&alice.core, room, Change::Direct(false)).await?;
    execute(&alice.core, room, Change::Encrypt).await?;
    timeout(WAIT, async {
        loop {
            let view = inspect(&bob.core, room).await?;
            if view.encrypted == Some(true) && view.rule == Join::Invite {
                break;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        Ok::<_, anyhow::Error>(())
    })
    .await
    .context("encryption state on observer")??;
    ensure!(execute(&alice.core, room, Change::Encrypt).await.is_err());
    let mut target = bob.subscribe(room).await?;
    let mut observer = alice.subscribe(room).await?;
    for active in [true, false] {
        sable_plus_native::client::typing(&bob.core, room, active).await?;
        timeout(Duration::from_secs(12), async {
            loop {
                match alice.events.recv().await.context("typing stream ended")? {
                    CoreEvent::Typing { room_id, user_ids }
                        if room_id.as_str() == room
                            && user_ids.contains(&session.user_id) == active =>
                    {
                        break;
                    }
                    CoreEvent::TimelineDiff {
                        subscription,
                        diffs,
                    } if subscription == observer.subscription => {
                        apply_diffs(&mut observer.items, diffs)?
                    }
                    _ => (),
                }
            }
            Ok::<_, anyhow::Error>(())
        })
        .await
        .context("receive typing notice")??;
    }
    alice.send(room, TEXT.into()).await?;
    alice
        .send_image(room, fixture.directory.join("sample.png"))
        .await?;
    let result = fixture.receive(&mut bob, &mut target, &session).await?;
    let latest = result["image"].as_str().context("image ID")?;
    bob.core
        .run(sable_core::api::account::SetReadReceiptsParams { public: true })
        .await
        .map_err(|e| anyhow!("read receipt preference: {:?}", e.code))?;
    bob.core
        .run(sable_core::api::timeline::MarkReadParams {
            room_id: sable_core::ruma::RoomId::parse(room)?,
            event_id: Some(sable_core::ruma::EventId::parse(latest)?),
            thread_root: None,
            subscription: Some(target.subscription),
            fully_read: false,
        })
        .await
        .map_err(|e| anyhow!("public receipt: {:?}", e.code))?;
    wait_for(
        &mut alice,
        &mut observer,
        "public receipt with timestamp",
        |item| {
            item.event_id
                .as_ref()
                .is_some_and(|id| id.as_str() == latest)
                && item.read_by.contains(&session.user_id)
                && item.read_timestamps.contains_key(session.user_id.as_str())
        },
    )
    .await?;
    test_saved_messages(&alice, &bob, room, result["text"].as_str().unwrap()).await?;
    alice.shutdown().await;
    bob.shutdown().await;
    fs::write(
        fixture.directory.join("secured.json"),
        serde_json::to_vec(&result)?,
    )?;
    Ok(())
}

async fn test_saved_messages(alice: &Client, bob: &Client, room: &str, event: &str) -> Result<()> {
    use sable_plus_native::inbox::{self, Change, Kind, Request, Response, Tab};
    async fn saved(client: &Client, room: &str, event: &str, tab: Tab) -> Result<bool> {
        let Response::Page(page) = inbox::execute(
            &client.core,
            Request::Load {
                tab,
                room: Some(room.into()),
                before: None,
            },
        )
        .await?
        else {
            anyhow::bail!("wrong library result")
        };
        let item = page.items.iter().find(|entry| {
            entry.room == room && matches!(&entry.kind,Kind::Event{event:id,..} if id==event)
        });
        if tab == Tab::Bookmarks {
            ensure!(
                item.is_none_or(|row| !row.text.contains(TEXT)),
                "encrypted bookmark exposed a preview"
            );
        }
        Ok(item.is_some())
    }
    for value in [true, false] {
        let Response::Confirm(change) = inbox::execute(
            &alice.core,
            Request::Check {
                room: room.into(),
                event: event.into(),
                pin: false,
            },
        )
        .await?
        else {
            anyhow::bail!("bookmark check")
        };
        ensure!(matches!(&change, Change::Bookmark{value:v,..} if *v==value));
        inbox::execute(&alice.core, Request::Change(change)).await?;
        timeout(WAIT, async {
            while saved(alice, room, event, Tab::Bookmarks).await? != value {
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
            Ok::<_, anyhow::Error>(())
        })
        .await
        .context("wait for bookmark")??;
        ensure!(
            !saved(bob, room, event, Tab::Bookmarks).await?,
            "shared a personal bookmark"
        );
        inbox::execute(
            &alice.core,
            Request::Change(Change::Pin {
                room: room.into(),
                event: event.into(),
                value,
            }),
        )
        .await?;
        timeout(WAIT, async {
            while saved(bob, room, event, Tab::Pins).await? != value {
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
            Ok::<_, anyhow::Error>(())
        })
        .await
        .context("wait for room pin")??;
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires isolated Synapse in tests/loopback.py"]
async fn invitations_and_requests() -> Result<()> {
    use sable_core::api::rooms::ListItemParams;
    use sable_plus_native::discovery::{
        Address, Create, Discovery, Request as Find, Response as Found,
    };
    use sable_plus_native::inbox::{self, Change, Kind, Request, Response, Tab};
    let fixture = Fixture::open()?;
    let finder = Discovery::default();
    let (mut bob, b) = fixture.login("bob").await?;
    timeout(WAIT, fixture.subscribe(&mut bob)).await??;
    let (mut alice, _) = fixture.login("alice").await?;
    timeout(WAIT, fixture.subscribe(&mut alice)).await??;
    let template = Create {
        name: "审批测试".into(),
        topic: "申请加入".into(),
        alias: String::new(),
        version: String::new(),
        invites: String::new(),
        space: false,
        public: false,
        ask: true,
        encrypted: false,
        federate: false,
        parent: None,
    };
    for accept in [false, true] {
        let Found::Open(room, _) = finder
            .execute(&alice.core, Find::Create(template.clone()))
            .await?
        else {
            unreachable!()
        };
        let room_id = sable_core::ruma::RoomId::parse(&room)?;
        let address = Address::parse(&room)?;
        let Found::Preview(details) = finder
            .execute(&bob.core, Find::Preview(address))
            .await
            .context("preview knock room")?
        else {
            unreachable!()
        };
        ensure!(details.id == room && details.can_knock && !details.joined);
        ensure!(matches!(
            finder
                .execute(
                    &bob.core,
                    Find::Enter {
                        target: details.target,
                        knock: true
                    }
                )
                .await?,
            Found::Knocked
        ));
        let action = Change::Knock {
            room: room.clone(),
            user: b.user_id.to_string(),
            accept,
        };
        timeout(WAIT,async{
            loop{
                let Response::Page(page)=inbox::execute(&alice.core,Request::Load{tab:Tab::Knocks,room:None,before:None}).await? else {unreachable!()};
                if page.items.iter().any(|i|i.room==room && matches!(&i.kind,Kind::Knock{user,can_accept:true,can_deny:true} if user==b.user_id.as_str())){break;}
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
            Ok::<_,anyhow::Error>(())
        }).await.context("read join requests")??;
        inbox::execute(&alice.core, Request::Change(action)).await?;
        if !accept {
            alice
                .core
                .run(sable_core::api::rooms::InviteParams {
                    room_id: room_id.clone(),
                    user_id: b.user_id.clone(),
                })
                .await
                .map_err(|e| anyhow!("fresh invite: {:?}", e.code))?;
        }
        timeout(WAIT, async {
            let mut snapshot = bob.rooms().await?;
            // Room list subscriptions start empty. The first Reset diff carries the initial rows.
            while !inbox::invitations(&snapshot.rooms)
                .items
                .iter()
                .any(|item| item.room == room)
            {
                if let CoreEvent::RoomListDiff {
                    subscription,
                    diffs,
                    ..
                } = bob.events.recv().await.context("room list ended")?
                    && subscription == snapshot.subscription
                {
                    apply_diffs(&mut snapshot.rooms, diffs)?;
                }
            }
            bob.unsubscribe(snapshot.subscription).await?;
            Ok::<_, anyhow::Error>(())
        })
        .await
        .context("invite in room list")??;
        inbox::execute(
            &bob.core,
            Request::Change(Change::Invite {
                room: room.clone(),
                accept,
            }),
        )
        .await?;
        let mut last = String::new();
        timeout(WAIT, async {
            loop {
                let current = bob
                    .core
                    .run(ListItemParams {
                        room_id: room_id.clone(),
                    })
                    .await;
                let remote = alice
                    .core
                    .run(sable_core::api::members::MemberParams {
                        room_id: room_id.clone(),
                        user_id: b.user_id.clone(),
                    })
                    .await;
                let membership = remote
                    .as_ref()
                    .ok()
                    .and_then(|r| r.as_ref())
                    .map(|m| m.membership);
                let local = current.as_ref().map(|v| v.state).map_err(|e| &e.code);
                last = format!("observer={membership:?}, local={local:?}");
                let consistent = if accept {
                    matches!(membership, Some(sable_core::protocol::MembershipView::Join))
                        && matches!(local, Ok(RoomStateView::Joined))
                } else {
                    matches!(
                        membership,
                        Some(sable_core::protocol::MembershipView::Leave)
                    ) && matches!(
                        local,
                        Ok(RoomStateView::Left) | Err(sable_core::protocol::RpcCode::UnknownRoom)
                    )
                };
                if consistent {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
        })
        .await
        .with_context(|| format!("membership after invitation accept={accept} {last}"))?;
        ensure!(
            inbox::execute(
                &bob.core,
                Request::Change(Change::Invite {
                    room: room.clone(),
                    accept: false
                })
            )
            .await
            .is_err(),
            "stale invitation must not remove a joined member"
        );
    }
    let space = Create {
        space: true,
        ask: false,
        alias: "space-test".into(),
        ..template.clone()
    };
    let Found::Open(parent, _) = finder
        .execute(&alice.core, Find::Create(space.clone()))
        .await
        .context("create space")?
    else {
        unreachable!()
    };
    ensure!(
        finder
            .execute(&alice.core, Find::Create(space))
            .await
            .is_err(),
        "duplicate alias accepted"
    );
    let child = Create {
        parent: Some(parent.clone()),
        alias: "child-test".into(),
        ask: false,
        ..template.clone()
    };
    let Found::Open(child_id, _) = finder
        .execute(&alice.core, Find::Create(child))
        .await
        .context("child room")?
    else {
        unreachable!()
    };
    let mut list = alice.rooms().await?;
    timeout(WAIT, async {
        loop {
            let spaces = sable_plus_native::discovery::spaces(&list.rooms);
            if spaces
                .iter()
                .any(|s| s.id == parent && s.children.contains(&child_id))
            {
                break;
            }
            if let CoreEvent::RoomListDiff {
                subscription,
                diffs,
                ..
            } = alice.events.recv().await.context("space list ended")?
                && subscription == list.subscription
            {
                apply_diffs(&mut list.rooms, diffs)?;
            }
        }
        Ok::<_, anyhow::Error>(())
    })
    .await
    .context("parent space contains child")??;
    let link = Address::parse(&format!("https://matrix.to/#/@bob:{}", fixture.host))?;
    let Found::Preview(profile) = finder
        .execute(&alice.core, Find::Preview(link))
        .await
        .context("DM preview")?
    else {
        unreachable!()
    };
    ensure!(profile.id == b.user_id.as_str());
    let dm = || Find::Enter {
        target: profile.target.clone(),
        knock: false,
    };
    let Found::Open(one, _) = finder
        .execute(&alice.core, dm())
        .await
        .context("DM creation")?
    else {
        unreachable!()
    };
    let Found::Open(two, _) = finder
        .execute(&alice.core, dm())
        .await
        .context("reuse DM")?
    else {
        unreachable!()
    };
    ensure!(one == two, "DM duplicated");
    let unsupported = Create {
        version: "unsupported-test-version".into(),
        ..template.clone()
    };
    ensure!(
        finder
            .execute(&alice.core, Find::Create(unsupported))
            .await
            .is_err()
    );
    let nested = Create {
        parent: Some(parent.clone()),
        space: true,
        name: "子空间".into(),
        ask: false,
        ..template.clone()
    };
    let Found::Open(nested, _) = finder
        .execute(&alice.core, Find::Create(nested))
        .await
        .context("new subspace")?
    else {
        unreachable!()
    };
    ensure!(nested != parent);
    let public = Create {
        name: "NativeDirectoryDemo".into(),
        alias: "native-directory".into(),
        public: true,
        ask: false,
        federate: false,
        version: "10".into(),
        ..template
    };
    let Found::Open(id, _) = finder
        .execute(&alice.core, Find::Create(public))
        .await
        .context("new public room")?
    else {
        unreachable!()
    };
    use sable_plus_native::discovery::Directory;
    let lookup = |category, query: &str| Find::Search {
        category,
        query: query.to_owned(),
        server: String::new(),
        cursor: None,
    };
    let target = timeout(Duration::from_secs(12), async {
        loop {
            let Found::Results(groups, _) = finder
                .execute(&bob.core, lookup(Directory::Rooms, "NativeDirectoryDemo"))
                .await
                .context("public directory")?
            else {
                unreachable!()
            };
            if let Some(item) = groups.into_iter().find(|item| item.id == id) {
                return Ok::<_, anyhow::Error>(item.address);
            }
            tokio::time::sleep(Duration::from_millis(400)).await;
        }
    })
    .await
    .context("room not published")??;
    let Found::Preview(preview) = finder.execute(&bob.core, Find::Preview(target)).await? else {
        unreachable!()
    };
    ensure!(preview.can_join && !preview.joined);
    let Found::Open(joined, _) = finder
        .execute(
            &bob.core,
            Find::Enter {
                target: preview.target,
                knock: false,
            },
        )
        .await
        .context("join public room")?
    else {
        unreachable!()
    };
    ensure!(joined == id);
    timeout(WAIT, async {
        loop {
            let Found::Results(people, _) = finder
                .execute(&alice.core, lookup(Directory::People, "bob"))
                .await
                .context("user directory")?
            else {
                unreachable!()
            };
            if people.iter().any(|person| person.id == b.user_id.as_str()) {
                break;
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
        Ok::<_, anyhow::Error>(())
    })
    .await
    .context("user directory did not index a shared member")??;
    fs::write(fixture.directory.join("public-room"), id)?;
    fs::write(fixture.directory.join("subspace"), nested)?;
    fs::write(fixture.directory.join("parent-space"), parent)?;
    bob.shutdown().await;
    alice.shutdown().await;
    fs::write(fixture.directory.join("inbox-verified"), b"ok")?;
    Ok(())
}
