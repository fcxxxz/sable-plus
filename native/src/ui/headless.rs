//! In-process GPUI test windows. No Application::run, real desktop input,
//! real Matrix client, native key bindings, system clipboard or profile.
use super::{Command, Desktop, Room, Root, Screen, Update, WindowExt};
use gpui::{AppContext, Entity, Modifiers, TestAppContext, VisualTestContext, point, px, size};
use sable_plus_native::{bridge::Member, preferences::Preferences};

const ROOM: &str = "!test:example.org";
const ID: &str = "@pylon_test:example.org";

fn session(name: &str, commands: async_channel::Sender<Command>) -> Update {
    let accounts: Vec<_> = ["me", "other"]
        .into_iter()
        .map(|u| sable_core::protocol::SessionInfo {
            account_id: u.into(),
            user_id: sable_core::ruma::UserId::parse(format!("@{u}:example.org")).unwrap(),
            device_id: format!("device-{u}"),
            homeserver: "https://example.org".into(),
            needs_reauth: false,
        })
        .collect();
    Update::Session {
        current: accounts.iter().find(|a| a.account_id == name).cloned(),
        accounts,
        commands,
    }
}

fn workspace(
    cx: &mut TestAppContext,
) -> (
    Entity<Desktop>,
    VisualTestContext,
    async_channel::Sender<Update>,
    async_channel::Receiver<Command>,
) {
    let (send, commands) = async_channel::bounded(64);
    let (updates, receive) = async_channel::bounded(32);
    cx.update(|cx| {
        gpui_component::init(cx);
        cx.bind_keys(crate::shortcuts());
    });
    let active_queue = send.clone();
    let mut view = None;
    let window = cx.add_window(|w, cx| {
        let desktop = cx.new(|cx| Desktop::new(send, receive, w, cx));
        view = Some(desktop.clone());
        Root::new(desktop, w, cx)
    });
    let window = VisualTestContext::from_window(window.into(), cx);
    window.simulate_resize(size(px(1140.), px(760.)));
    updates.try_send(session("me", active_queue)).unwrap();
    updates
        .try_send(Update::Rooms(vec![Room {
            id: ROOM.into(),
            name: "测试".into(),
            alias: None,
            direct_targets: vec![],
            encrypted: Some(true),
            preview: String::new(),
            unread: 0,
            timestamp: 0,
        }]))
        .unwrap();
    window.run_until_parked();
    (view.unwrap(), window, updates, commands)
}

fn click(window: &mut VisualTestContext, selector: &'static str) {
    let had_dialog = window.update(|w, cx| w.has_active_dialog(cx));
    let area = window
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing control {selector}"));
    window.simulate_click(area.center(), Modifiers::none());
    if (!had_dialog || matches!(selector, "security" | "review-security"))
        && window.update(|w, cx| w.has_active_dialog(cx))
    {
        // gpui-component slides a dialog 30 px over 250 ms using std::time::Instant.
        // Advancing the test executor's virtual clock cannot finish that animation.
        std::thread::sleep(std::time::Duration::from_millis(255));
        window.update(|w, _| w.refresh());
        window.run_until_parked();
    }
}

#[gpui::test]
fn desktop_settings_open_render_and_commit_inside_the_virtual_window(cx: &mut TestAppContext) {
    let (desktop, mut window, _updates, _commands) = workspace(cx);
    click(&mut window, "desktop-settings");
    assert!(window.update(|w, cx| w.has_active_dialog(cx)));
    assert!(window.debug_bounds("desktop-panel").is_some());
    let field = window.debug_bounds("mxid-setting").unwrap();
    window.simulate_click(
        point(field.right() - px(12.), field.center().y),
        Modifiers::none(),
    );
    window.update(|_, cx| {
        let desktop = desktop.read(cx);
        let Screen::Chat(chat) = &desktop.screen else {
            panic!("lost chat")
        };
        assert!(!chat.members.show_mxid);
        assert!(!Preferences::load(desktop.test_profile.path()).show_mxid);
    });
    window.simulate_keystrokes("escape");
    assert!(!window.update(|w, cx| w.has_active_dialog(cx)));
    click(&mut window, "desktop-settings");
    assert!(window.debug_bounds("desktop-panel").is_some());
}

#[gpui::test]
fn same_name_members_copy_the_selected_id_even_when_hidden(cx: &mut TestAppContext) {
    let (desktop, mut window, updates, _commands) = workspace(cx);
    window.update(|w, cx| {
        desktop.update(cx, |this, cx| {
            this.select(ROOM, w, cx);
            this.show_members(w, cx);
        })
    });
    let members = ["@alice:example.org", ID].map(|id| Member {
        id: id.into(),
        name: "测试同名".into(),
        real_name: None,
        role: "成员".into(),
        level: 0,
    });
    updates
        .try_send(Update::Members {
            room: ROOM.into(),
            members: members.into(),
        })
        .unwrap();
    window.run_until_parked();
    assert!(window.debug_bounds("member-id-1").is_some());
    click(&mut window, "copy-member-1");
    assert_eq!(
        cx.read_from_clipboard()
            .and_then(|item| item.text())
            .as_deref(),
        Some(ID)
    );
    let expanded = window.debug_bounds("member-text-1").unwrap().size.height;
    click(&mut window, "toggle-mxid");
    window.update(|_, cx| assert!(!desktop.read(cx).prefs.show_mxid));
    // GPUI keeps prior debug bounds in its frame cache, so measure the
    // visible text column instead of checking a removed child's old bounds.
    assert!(window.debug_bounds("member-text-1").unwrap().size.height < expanded);
    click(&mut window, "copy-member-0");
    assert_eq!(
        cx.read_from_clipboard()
            .and_then(|item| item.text())
            .as_deref(),
        Some("@alice:example.org")
    );
    window.update(|w, cx| {
        desktop.update(cx, |this, cx| {
            this.close_drawer(w, cx);
            this.show_members(w, cx);
        })
    });
    window.run_until_parked();
    window.simulate_input(ID);
    assert!(window.debug_bounds("members-1-of-2").is_some());
    click(&mut window, "copy-member-1");
    assert_eq!(
        cx.read_from_clipboard()
            .and_then(|item| item.text())
            .as_deref(),
        Some(ID)
    );
}

#[gpui::test]
fn panel_resize_is_saved_on_release_and_shared_by_drawers(cx: &mut TestAppContext) {
    let (desktop, mut window, _updates, _commands) = workspace(cx);
    window.update(|w, cx| {
        desktop.update(cx, |this, cx| {
            this.select(ROOM, w, cx);
            this.show_history(w, cx);
        })
    });
    window.run_until_parked();
    let start = window.debug_bounds("drawer-handle").unwrap().center();
    let end = start - point(px(30.), px(0.));
    window.simulate_mouse_down(start, gpui::MouseButton::Left, Modifiers::none());
    window.simulate_mouse_move(end, Some(gpui::MouseButton::Left), Modifiers::none());
    window.update(|_, cx| {
        assert_eq!(
            Preferences::load(desktop.read(cx).test_profile.path()),
            Preferences::default()
        )
    });
    window.simulate_mouse_up(end, gpui::MouseButton::Left, Modifiers::none());
    window.update(|w, cx| {
        desktop.update(cx, |this, cx| {
            let saved = Preferences::load(this.test_profile.path());
            assert!(saved.panel_share > 0.46);
            assert_eq!(saved.panel_share, this.prefs.panel_share);
            this.show_members(w, cx);
        })
    });
    window.run_until_parked();
    assert!((window.debug_bounds("drawer-handle").unwrap().center().x - end.x).abs() < px(1.));
}

#[gpui::test]
fn punctuation_query_roundtrips_scope_sort_and_cached_pages(cx: &mut TestAppContext) {
    use sable_plus_native::bridge::{SearchHit, SearchOrder};
    let (desktop, mut window, updates, commands) = workspace(cx);
    window.update(|w, cx| {
        desktop.update(cx, |this, cx| {
            this.select(ROOM, w, cx);
            this.show_history(w, cx);
        })
    });
    window.run_until_parked();
    let next = || {
        while let Ok(command) = commands.try_recv() {
            if let Command::Search(req) = command {
                assert_eq!(req.query, "，。");
                return req;
            }
        }
        panic!("no search command");
    };
    let results = |token, name: &str, more| {
        updates
            .try_send(Update::SearchResults {
                token,
                hits: vec![SearchHit {
                    room: ROOM.into(),
                    sender: ID.into(),
                    event: name.into(),
                    body: "，。".into(),
                    timestamp: 1,
                }],
                more,
                error: None,
            })
            .unwrap()
    };
    window.simulate_input("，。");
    window.simulate_keystrokes("enter");
    let req = next();
    assert_eq!(req.order, SearchOrder::Recent);
    assert_eq!(req.room.as_deref(), Some(ROOM));
    results(req.token, "$recent", true);
    window.run_until_parked();
    click(&mut window, "next-page");
    let req = next();
    assert_eq!(req.page, 1);
    results(req.token, "$older", false);
    window.run_until_parked();
    click(&mut window, "previous-page");
    assert!(!matches!(commands.try_recv(), Ok(Command::Search(_))));
    click(&mut window, "oldest");
    let req = next();
    assert_eq!(req.order, SearchOrder::Oldest);
    assert_eq!(req.page, 0);
    results(req.token, "$first", false);
    window.run_until_parked();
    click(&mut window, "scope-all");
    let req = next();
    assert!(req.room.is_none());
    assert_eq!(req.order, SearchOrder::Oldest);
    results(req.token, "$all", false);
    window.run_until_parked();
    click(&mut window, "relevance");
    let req = next();
    assert_eq!(req.order, SearchOrder::Rank);
    results(req.token, "$rank", false);
    window.run_until_parked();
    click(&mut window, "hit-0");
    assert!(
        matches!(commands.try_recv(),Ok(Command::Focus {room, event}) if room==ROOM && event=="$rank")
    );
}

#[gpui::test]
fn protected_image_only_queues_a_viewer_request_after_reveal(cx: &mut TestAppContext) {
    use sable_plus_native::rich::{Block, RichBody};
    let (desktop, mut window, updates, commands) = workspace(cx);
    window.update(|w, cx| desktop.update(cx, |this, cx| this.select(ROOM, w, cx)));
    let mut line = super::sample_message();
    let src = "mxc://example.org/image";
    line.rich = Some(
        RichBody {
            blocks: vec![Block::Spoiler {
                reason: "结局".into(),
                blocks: vec![Block::Image {
                    source: src.into(),
                    alt: "测试图片".into(),
                    link: None,
                }],
            }],
        }
        .into(),
    );
    updates
        .try_send(Update::Timeline {
            room: ROOM.into(),
            lines: vec![line],
            loading: false,
            reached_start: true,
        })
        .unwrap();
    window.run_until_parked();
    assert!(window.debug_bounds("inline-image").is_none());
    click(&mut window, "spoiler");
    assert!(window.debug_bounds("inline-image").is_some());
    while let Ok(command) = commands.try_recv() {
        assert!(!matches!(command, Command::OpenInline { .. }));
    }
    click(&mut window, "inline-image");
    assert!(
        matches!(commands.try_recv(), Ok(Command::OpenInline{room,id,source}) if room==ROOM && id=="row" && source==src)
    );
}

#[gpui::test]
fn login_keeps_manual_server_and_drops_rejected_password(cx: &mut TestAppContext) {
    let (desktop, mut window, updates, commands) = workspace(cx);
    let tx = window.update(|_, cx| desktop.read(cx).tx.clone());
    updates
        .try_send(Update::Session {
            current: None,
            accounts: vec![],
            commands: tx,
        })
        .unwrap();
    window.run_until_parked();
    // Re-enter the full ID for a different domain. No real credentials or HTTP.
    window.simulate_input("@user:elsewhere.example");
    window.simulate_keystrokes("enter");
    window.simulate_input("first");
    window.simulate_keystrokes("enter");
    let login = || loop {
        if let Command::Login {
            server,
            user,
            password,
        } = commands.try_recv().expect("login command")
        {
            assert_eq!(server, "https://example.org");
            assert_eq!(user, "@user:elsewhere.example");
            break password;
        }
    };
    assert_eq!(login(), "first");
    updates
        .try_send(Update::Failed {
            action: "login",
            message: "denied".into(),
        })
        .unwrap();
    window.run_until_parked();
    window.update(|_, cx| {
        let Screen::Login(form) = &desktop.read(cx).screen else {
            panic!("expected login")
        };
        assert!(!form.busy);
        assert!(form.password.read(cx).value().is_empty());
    });
    window.simulate_input("retry");
    window.simulate_keystrokes("enter");
    assert_eq!(login(), "retry");
}

#[gpui::test]
fn retry_and_discard_require_the_original_unsent_transaction(cx: &mut TestAppContext) {
    let (desktop, mut window, updates, commands) = workspace(cx);
    window.update(|w, cx| desktop.update(cx, |this, cx| this.select(ROOM, w, cx)));
    let mut line = super::sample_message();
    line.event = None;
    line.transaction = Some("local-1".into());
    line.failed = true;
    let timeline = |line| {
        updates
            .try_send(Update::Timeline {
                room: ROOM.into(),
                lines: vec![line],
                loading: false,
                reached_start: true,
            })
            .unwrap()
    };
    timeline(line.clone());
    window.run_until_parked();
    while commands.try_recv().is_ok() {}
    click(&mut window, "message-refresh");
    assert!(
        matches!(commands.try_recv(), Ok(Command::RetrySend{room,transaction}) if room==ROOM && transaction=="local-1")
    );
    click(&mut window, "message-trash");
    assert!(window.update(|w, cx| w.has_active_dialog(cx)));
    window.simulate_keystrokes("escape");
    assert!(commands.is_empty());
    click(&mut window, "message-trash");
    window.simulate_keystrokes("enter");
    assert!(
        matches!(commands.try_recv(), Ok(Command::Discard{room,transaction}) if room==ROOM && transaction=="local-1")
    );
    click(&mut window, "message-trash");
    line.failed = false;
    line.event = Some("$arrived".into());
    timeline(line);
    window.run_until_parked();
    window.simulate_keystrokes("enter");
    assert!(commands.is_empty());
}

#[gpui::test]
fn forwarding_confirmation_is_revoked_when_the_preview_changes(cx: &mut TestAppContext) {
    let (desktop, mut window, updates, commands) = workspace(cx);
    let mut rooms = window.update(|_, cx| {
        let Screen::Chat(chat) = &desktop.read(cx).screen else {
            panic!("expected chat")
        };
        chat.rooms.clone()
    });
    rooms.push(Room {
        id: "!plain:example.org".into(),
        name: "未加密".into(),
        encrypted: Some(false),
        ..rooms[0].clone()
    });
    updates.try_send(Update::Rooms(rooms)).unwrap();
    window.run_until_parked();
    window.update(|w, cx| desktop.update(cx, |this, cx| this.select(ROOM, w, cx)));
    let mut line = super::sample_message();
    let timeline = |line| {
        updates
            .try_send(Update::Timeline {
                room: ROOM.into(),
                lines: vec![line],
                loading: false,
                reached_start: true,
            })
            .unwrap()
    };
    timeline(line.clone());
    window.run_until_parked();
    while commands.try_recv().is_ok() {}
    window.update(|w, cx| {
        desktop.update(cx, |this, cx| {
            this.show_forward(vec!["$edit".into()], w, cx)
        })
    });
    window.run_until_parked();
    click(&mut window, "recipient-1");
    click(&mut window, "submit-forward");
    assert!(commands.is_empty());
    click(&mut window, "forward-confirm");
    line.revision = Some("$updated".into());
    line.body = "新内容".into();
    timeline(line);
    window.run_until_parked();
    assert!(window.debug_bounds("stale-forward").is_some());
    click(&mut window, "cancel-forward");
    assert!(commands.is_empty());
    assert!(!window.update(|w, cx| w.has_active_dialog(cx)));
}

#[gpui::test]
fn shared_room_drafts_and_command_queues_follow_the_account(cx: &mut TestAppContext) {
    let (desktop, mut window, updates, first_commands) = workspace(cx);
    let rooms = window.update(|_, cx| {
        let Screen::Chat(chat) = &desktop.read(cx).screen else {
            panic!("expected chat")
        };
        chat.rooms.clone()
    });
    let open = |window: &mut VisualTestContext, expected: &str| {
        window.update(|w, cx| desktop.update(cx, |this, cx| this.select(ROOM, w, cx)));
        updates
            .try_send(Update::Timeline {
                room: ROOM.into(),
                lines: vec![super::sample_message()],
                loading: false,
                reached_start: true,
            })
            .unwrap();
        window.run_until_parked();
        window.update(|_, cx| {
            let Screen::Chat(chat) = &desktop.read(cx).screen else {
                panic!("expected chat")
            };
            assert_eq!(
                chat.selected
                    .as_ref()
                    .unwrap()
                    .compose
                    .read(cx)
                    .value()
                    .as_ref(),
                expected
            );
        });
    };
    open(&mut window, "");
    window.simulate_input("privatefirst");
    click(&mut window, "accounts");
    click(&mut window, "switch-other");
    assert!(
        std::iter::from_fn(|| first_commands.try_recv().ok())
            .any(|c| matches!(c,Command::SwitchAccount(id) if id=="other"))
    );
    let (other, other_commands) = async_channel::bounded(32);
    updates.try_send(session("other", other)).unwrap();
    updates.try_send(Update::Rooms(rooms.clone())).unwrap();
    window.run_until_parked();
    assert!(first_commands.is_closed());
    open(&mut window, "");
    window.simulate_input("privatesecond");
    click(&mut window, "accounts");
    click(&mut window, "switch-me");
    assert!(
        std::iter::from_fn(|| other_commands.try_recv().ok())
            .any(|c| matches!(c,Command::SwitchAccount(id) if id=="me"))
    );
    let (first_again, first_inbox) = async_channel::bounded(32);
    updates.try_send(session("me", first_again)).unwrap();
    updates.try_send(Update::Rooms(rooms)).unwrap();
    window.run_until_parked();
    open(&mut window, "privatefirst");
    window.simulate_keystrokes("enter");
    assert!(
        std::iter::from_fn(|| first_inbox.try_recv().ok())
            .any(|cmd| matches!(cmd,Command::Send{body,..} if body=="privatefirst"))
    );
    assert!(other_commands.is_closed() && other_commands.is_empty());
}

#[gpui::test]
fn adding_a_second_login_can_be_cancelled_after_rejection(cx: &mut TestAppContext) {
    let (desktop, mut window, updates, commands) = workspace(cx);
    click(&mut window, "accounts");
    click(&mut window, "add-account");
    window.simulate_input("other.example");
    window.simulate_keystrokes("enter");
    window.simulate_input("other");
    window.simulate_keystrokes("enter");
    window.simulate_input("disposable");
    window.simulate_keystrokes("enter");
    assert!(std::iter::from_fn(||commands.try_recv().ok()).any(|cmd|matches!(cmd,Command::Login{server,user,..} if server=="other.example" && user=="other")));
    updates
        .try_send(Update::Failed {
            action: "login",
            message: "denied".into(),
        })
        .unwrap();
    window.run_until_parked();
    click(&mut window, "cancel-add");
    window.update(|_, cx| {
        let this = desktop.read(cx);
        assert!(this.directory.adding.is_none());
        let Screen::Chat(chat) = &this.screen else {
            panic!("lost first account")
        };
        assert_eq!(chat.user, "@me:example.org");
        assert_eq!(chat.rooms[0].id, ROOM);
    });
}

fn security_request(
    commands: &async_channel::Receiver<Command>,
) -> (
    sable_plus_native::security::Request,
    sable_plus_native::security::Reply,
) {
    loop {
        if let Command::Security {
            account,
            request,
            reply,
        } = commands.try_recv().expect("expected security request")
        {
            assert_eq!(account, "me");
            return (request, reply);
        }
    }
}

fn overview() -> sable_plus_native::security::Response {
    use sable_core::protocol::{
        DeviceView, EncryptionStatusView, KeyBackupStatusView, RecoveryStateView,
        VerificationStateView,
    };
    use sable_plus_native::security::{Overview, Response};
    let devices = ["here", "there", "third"]
        .into_iter()
        .map(|id| DeviceView {
            device_id: id.into(),
            display_name: Some(id.into()),
            is_verified: false,
            cross_signed: false,
            has_keys: true,
            is_own: id == "here",
            last_seen_ts: None,
            last_seen_ip: None,
        })
        .collect();
    Response::Overview(Box::new(Overview {
        encryption: EncryptionStatusView {
            verification: VerificationStateView::Unverified,
            recovery: RecoveryStateView::Disabled,
            cross_signing_ready: false,
            signing_keys: Default::default(),
            backup_unlocked: false,
            recovery_passphrase: false,
            account_data_key: false,
        },
        backup: Ok(KeyBackupStatusView {
            local_keys: 1,
            backed_up_keys: 0,
            cloud_keys: Some(0),
            can_restore: false,
            download: None,
        }),
        devices,
    }))
}

#[gpui::test]
fn sign_out_waits_for_confirmation_and_offers_device_review(cx: &mut TestAppContext) {
    use sable_plus_native::security::{Request, Response};
    let (_desktop, mut window, _updates, commands) = workspace(cx);
    click(&mut window, "logout");
    let (request, reply) = security_request(&commands);
    assert!(matches!(request, Request::CheckLogout));
    assert!(reply.send(Ok(Response::LogoutRisk(Some("未验证")))).is_ok());
    window.run_until_parked();
    click(&mut window, "cancel-logout");
    assert!(commands.is_empty());
    click(&mut window, "logout");
    let (_, reply) = security_request(&commands);
    assert!(reply.send(Err("offline".into())).is_ok());
    window.run_until_parked();
    click(&mut window, "review-security");
    let (request, reply) = security_request(&commands);
    assert!(matches!(request, Request::Overview));
    assert!(reply.send(Ok(overview())).is_ok());
    window.run_until_parked();
    assert!(window.debug_bounds("security-panel").is_some());
    window.simulate_keystrokes("escape");
    assert!(commands.is_empty());
    click(&mut window, "logout");
    let (_, reply) = security_request(&commands);
    assert!(reply.send(Ok(Response::LogoutRisk(Some("未备份")))).is_ok());
    window.run_until_parked();
    click(&mut window, "confirm-logout");
    assert!(matches!(commands.try_recv(), Ok(Command::Logout)));
    assert!(commands.is_empty());
}

#[gpui::test]
fn recovery_key_requires_explicit_reveal_and_acknowledgement(cx: &mut TestAppContext) {
    use sable_plus_native::security::{Request, Response};
    let (_desktop, mut window, _updates, commands) = workspace(cx);
    click(&mut window, "desktop-settings");
    click(&mut window, "security");
    let (_, reply) = security_request(&commands);
    assert!(reply.send(Ok(overview())).is_ok());
    window.run_until_parked();
    click(&mut window, "enable-recovery");
    assert!(commands.is_empty());
    click(&mut window, "security-apply");
    let (request, reply) = security_request(&commands);
    assert!(matches!(request, Request::Enable));
    assert!(
        reply
            .send(Ok(Response::RecoveryKey("test placeholder only".into())))
            .is_ok()
    );
    window.run_until_parked();
    window.simulate_keystrokes("escape");
    assert!(window.update(|w, cx| w.has_active_dialog(cx)));
    click(&mut window, "done-key");
    assert!(commands.is_empty() && cx.read_from_clipboard().is_none());
    click(&mut window, "reveal-key");
    click(&mut window, "saved-key");
    click(&mut window, "done-key");
    assert!(matches!(security_request(&commands).0, Request::Overview));
    assert!(cx.read_from_clipboard().is_none());
}

#[gpui::test]
fn device_revocation_excludes_self_and_retries_only_unfinished_devices(cx: &mut TestAppContext) {
    use sable_plus_native::security::{Request, Response};
    let (_desktop, mut window, _updates, commands) = workspace(cx);
    click(&mut window, "desktop-settings");
    click(&mut window, "security");
    let (_, reply) = security_request(&commands);
    assert!(reply.send(Ok(overview())).is_ok());
    window.run_until_parked();
    assert!(window.debug_bounds("pick-device-0").is_none());
    click(&mut window, "rename-device-0");
    window.simulate_input("new");
    click(&mut window, "security-apply");
    let (rename, reply) = security_request(&commands);
    assert!(
        matches!(rename,Request::Rename{device,name} if device=="here" && name.contains("new"))
    );
    assert!(reply.send(Ok(Response::Renamed)).is_ok());
    window.run_until_parked();
    let (_, reply) = security_request(&commands);
    assert!(reply.send(Ok(overview())).is_ok());
    window.run_until_parked();
    click(&mut window, "pick-device-1");
    click(&mut window, "remove-devices");
    click(&mut window, "cancel-security");
    assert!(commands.is_empty());
    let viewport = window.debug_bounds("security-panel").unwrap();
    let device = window.debug_bounds("pick-device-2").unwrap();
    assert!(
        viewport.contains(&device.center()),
        "device={device:?} panel={viewport:?}"
    );
    click(&mut window, "pick-device-2");
    click(&mut window, "remove-devices");
    assert!(commands.is_empty());
    click(&mut window, "security-apply");
    let (request, reply) = security_request(&commands);
    let Request::Revoke {
        devices,
        password: None,
    } = request
    else {
        panic!("unexpected security request")
    };
    assert_eq!(devices, ["there", "third"]);
    assert!(
        reply
            .send(Ok(Response::Revoke {
                remaining: vec!["third".into()],
                challenge: true,
                account_page: None,
                error: None
            }))
            .is_ok()
    );
    window.run_until_parked();
    window.simulate_input("disposable");
    click(&mut window, "security-apply");
    let (request, _) = security_request(&commands);
    assert!(
        matches!(request,Request::Revoke{devices,password:Some(p)} if devices==["third"] && p=="disposable")
    );
}

#[gpui::test]
fn key_export_prompts_are_virtual_and_scope_follows_selected_room(cx: &mut TestAppContext) {
    use sable_plus_native::security::{Request, Response};
    let (desktop, mut window, _updates, commands) = workspace(cx);
    window.update(|w, cx| desktop.update(cx, |this, cx| this.select(ROOM, w, cx)));
    window.run_until_parked();
    click(&mut window, "desktop-settings");
    click(&mut window, "security");
    let (_, reply) = security_request(&commands);
    assert!(reply.send(Ok(overview())).is_ok());
    window.run_until_parked();
    click(&mut window, "export-room");
    cx.simulate_new_path_selection(|_| None);
    window.run_until_parked();
    assert!(commands.is_empty());
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("keys.txt");
    for (button, scope) in [("export-room", Some(ROOM)), ("export-all", None)] {
        click(&mut window, button);
        cx.simulate_new_path_selection(|_| Some(target.clone()));
        window.run_until_parked();
        window.simulate_input("secret");
        window.simulate_keystrokes("tab");
        window.simulate_input("secre");
        click(&mut window, "file-apply");
        assert!(commands.is_empty());
        window.simulate_keystrokes("t");
        click(&mut window, "file-apply");
        let (request, reply) = security_request(&commands);
        assert!(
            matches!(request,Request::Export{room,file,passphrase} if room.as_deref()==scope && file==target && passphrase=="secret")
        );
        assert!(reply.send(Ok(Response::Exported)).is_ok());
        window.run_until_parked();
        let (_, reload) = security_request(&commands);
        assert!(reload.send(Ok(overview())).is_ok());
        window.run_until_parked();
    }
}

#[gpui::test]
fn rejected_recovery_input_is_discarded_and_download_progress_is_scoped(cx: &mut TestAppContext) {
    use sable_core::protocol::{KeyBackupDownloadState, KeyBackupDownloadView};
    use sable_plus_native::security::{Request, Response};
    let (_desktop, mut window, updates, commands) = workspace(cx);
    click(&mut window, "desktop-settings");
    click(&mut window, "security");
    let (_, reply) = security_request(&commands);
    assert!(reply.send(Ok(overview())).is_ok());
    window.run_until_parked();
    click(&mut window, "unlock");
    window.simulate_input("incorrect");
    click(&mut window, "security-apply");
    let (request, reply) = security_request(&commands);
    assert!(matches!(request,Request::Recover(v) if v=="incorrect"));
    assert!(reply.send(Err("denied".into())).is_ok());
    window.run_until_parked();
    window.simulate_input("correct");
    click(&mut window, "security-apply");
    let (request, reply) = security_request(&commands);
    assert!(matches!(request,Request::Recover(v) if v=="correct"));
    assert!(reply.send(Ok(Response::Recovered)).is_ok());
    window.run_until_parked();
    let (_, reply) = security_request(&commands);
    let Response::Overview(mut unlocked) = overview() else {
        unreachable!()
    };
    unlocked.backup.as_mut().unwrap().can_restore = true;
    assert!(reply.send(Ok(Response::Overview(unlocked))).is_ok());
    window.run_until_parked();
    click(&mut window, "download-keys");
    let (request, reply) = security_request(&commands);
    assert!(matches!(request, Request::Download));
    let mut progress = KeyBackupDownloadView {
        account_id: "other".into(),
        request_id: "one".into(),
        state: KeyBackupDownloadState::Importing,
        total: Some(5),
        processed: 2,
        imported: 2,
        failed: 0,
    };
    updates
        .try_send(Update::BackupProgress(progress.clone()))
        .unwrap();
    window.run_until_parked();
    assert!(window.debug_bounds("backup-progress").is_none());
    progress.account_id = "me".into();
    updates
        .try_send(Update::BackupProgress(progress.clone()))
        .unwrap();
    window.run_until_parked();
    assert!(window.debug_bounds("backup-progress").is_some());
    progress.processed = 5;
    progress.imported = 4;
    progress.failed = 1;
    progress.state = KeyBackupDownloadState::Complete;
    assert!(reply.send(Ok(Response::Download(progress))).is_ok());
    window.run_until_parked();
    assert!(window.debug_bounds("backup-partial").is_some());
}

#[gpui::test]
fn import_dialog_clears_rejected_passphrases_and_requires_explicit_submit(cx: &mut TestAppContext) {
    use sable_plus_native::security::{Request, Response};
    let (_desktop, mut window, _updates, commands) = workspace(cx);
    click(&mut window, "desktop-settings");
    click(&mut window, "security");
    let (_, reply) = security_request(&commands);
    assert!(reply.send(Ok(overview())).is_ok());
    window.run_until_parked();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("test.txt");
    click(&mut window, "import-keys");
    cx.simulate_new_path_selection(|_| Some(file.clone()));
    window.run_until_parked();
    for phrase in ["wrong", "right"] {
        window.simulate_input(phrase);
        assert!(commands.is_empty());
        click(&mut window, "file-apply");
        let (request, reply) = security_request(&commands);
        assert!(
            matches!(request,Request::Import{file:chosen,passphrase} if chosen==file&&passphrase==phrase)
        );
        let result = if phrase == "wrong" {
            Err("denied".into())
        } else {
            Ok(Response::Imported {
                imported: 2,
                total: 3,
            })
        };
        assert!(reply.send(result).is_ok());
        window.run_until_parked();
    }
    assert!(matches!(security_request(&commands).0, Request::Overview));
}

#[gpui::test]
fn comparison_requires_explicit_matching_and_cannot_complete_after_timeout(
    cx: &mut TestAppContext,
) {
    use sable_core::protocol::{EmojiView, VerificationView as V};
    use sable_plus_native::{
        security::{Request, Response},
        verification::Action,
    };
    let (desktop, mut window, updates, commands) = workspace(cx);
    let emit = |id: &str, revision, state| {
        updates
            .try_send(Update::Verification {
                flow: id.into(),
                revision,
                state,
            })
            .unwrap()
    };
    let request = || V::Requested {
        is_self: true,
        initiated_by_us: false,
    };
    emit("first", 1, request());
    window.run_until_parked();
    click(&mut window, "verify-banner");
    click(&mut window, "verification-accept");
    let (accept, tx) = security_request(&commands);
    assert!(
        matches!(accept,Request::Verify{flow,revision:1,action:Action::Accept} if flow=="first")
    );
    assert!(tx.send(Ok(Response::VerificationSent)).is_ok());
    emit(
        "first",
        2,
        V::Compare {
            emojis: vec![EmojiView {
                symbol: "🐕".into(),
                description: "Dog".into(),
            }],
            decimals: (1234, 2345, 3456),
        },
    );
    window.run_until_parked();
    assert!(commands.is_empty());
    click(&mut window, "verification-match");
    let (confirm, tx) = security_request(&commands);
    assert!(
        matches!(confirm,Request::Verify{flow,revision:2,action:Action::Confirm} if flow=="first")
    );
    assert!(tx.send(Ok(Response::VerificationSent)).is_ok());
    emit("first", 3, V::Confirmed);
    window.run_until_parked();
    assert!(window.debug_bounds("verification-close").is_none());
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(601));
    window.run_until_parked();
    emit("first", 4, V::Done);
    window.run_until_parked();
    window.update(|_, cx| {
        let Screen::Chat(chat) = &desktop.read(cx).screen else {
            panic!("expected chat")
        };
        assert!(chat.verifications[0].read(cx).cancelled());
    });
    click(&mut window, "verification-close");
    emit("second", 5, request());
    window.run_until_parked();
    click(&mut window, "verify-banner");
    click(&mut window, "verification-cancel");
    assert!(
        matches!(security_request(&commands).0,Request::Verify{flow,revision:5,action:Action::Cancel} if flow=="second")
    );
}

#[gpui::test]
fn qr_choice_accepts_only_a_selected_file_and_waits_for_the_other_device(cx: &mut TestAppContext) {
    use sable_core::protocol::{QrCodeView, VerificationView as V};
    use sable_plus_native::{
        security::{Request, Response},
        verification::Action,
    };
    let (_desktop, mut window, updates, commands) = workspace(cx);
    let emit = |revision, state| {
        updates
            .try_send(Update::Verification {
                flow: "qr".into(),
                revision,
                state,
            })
            .unwrap()
    };
    emit(
        1,
        V::Requested {
            is_self: true,
            initiated_by_us: true,
        },
    );
    emit(
        2,
        V::Choose {
            qr: Some(QrCodeView {
                width: 21,
                modules: "1".repeat(441),
            }),
            can_compare: true,
            can_scan: true,
        },
    );
    window.run_until_parked();
    click(&mut window, "verify-banner");
    click(&mut window, "verification-scan");
    cx.simulate_new_path_selection(|_| None);
    window.run_until_parked();
    assert!(commands.is_empty());
    click(&mut window, "verification-scan");
    cx.simulate_new_path_selection(|_| Some("sample.png".into()));
    window.run_until_parked();
    let (scan, reply) = security_request(&commands);
    assert!(
        matches!(scan,Request::Verify{action:Action::Scan(path),revision:2,..} if path==std::path::Path::new("sample.png"))
    );
    assert!(reply.send(Ok(Response::VerificationSent)).is_ok());
    emit(3, V::Reciprocated);
    window.run_until_parked();
    assert!(window.debug_bounds("verification-close").is_none());
    emit(4, V::Done);
    window.run_until_parked();
    click(&mut window, "verification-close");
    assert!(!window.update(|w, cx| w.has_active_dialog(cx)));
}

#[gpui::test]
fn outgoing_device_verification_opens_bound_prompt_and_reports_mismatch(cx: &mut TestAppContext) {
    use sable_core::protocol::VerificationView as V;
    use sable_plus_native::{
        security::{Request, Response},
        verification::Action,
    };
    let (_desktop, mut window, updates, commands) = workspace(cx);
    click(&mut window, "desktop-settings");
    click(&mut window, "security");
    let (_, reply) = security_request(&commands);
    assert!(reply.send(Ok(overview())).is_ok());
    window.run_until_parked();
    click(&mut window, "verify-device-1");
    let (start, reply) = security_request(&commands);
    assert!(matches!(start,Request::StartVerification(id) if id=="there"));
    let emit = |revision, state| {
        updates
            .try_send(Update::Verification {
                flow: "sas".into(),
                revision,
                state,
            })
            .unwrap()
    };
    emit(
        1,
        V::Requested {
            is_self: true,
            initiated_by_us: true,
        },
    );
    window.run_until_parked();
    assert!(
        reply
            .send(Ok(Response::VerificationStarted("sas".into())))
            .is_ok()
    );
    window.run_until_parked();
    assert!(window.update(|w, cx| w.has_active_dialog(cx)));
    emit(
        2,
        V::Choose {
            qr: None,
            can_compare: true,
            can_scan: false,
        },
    );
    window.run_until_parked();
    click(&mut window, "verification-sas");
    let (start, reply) = security_request(&commands);
    assert!(matches!(
        start,
        Request::Verify {
            revision: 2,
            action: Action::StartComparison,
            ..
        }
    ));
    assert!(reply.send(Ok(Response::VerificationSent)).is_ok());
    emit(
        3,
        V::Compare {
            emojis: vec![],
            decimals: (1111, 2222, 3333),
        },
    );
    window.run_until_parked();
    click(&mut window, "verification-mismatch");
    let (mismatch, reply) = security_request(&commands);
    assert!(
        matches!(mismatch,Request::Verify{flow,revision:3,action:Action::Mismatch} if flow=="sas")
    );
    assert!(reply.send(Ok(Response::VerificationSent)).is_ok());
    emit(
        4,
        V::Cancelled {
            reason: "mismatch".into(),
        },
    );
    window.run_until_parked();
    click(&mut window, "verification-close");
    assert!(commands.is_empty());
}

#[gpui::test]
fn room_encryption_cannot_be_enabled_by_cancel_or_unknown_status(cx: &mut TestAppContext) {
    use sable_plus_native::room_settings::{Action, Details, History, Join};
    let (desktop, mut window, _updates, commands) = workspace(cx);
    window.update(|w, cx| desktop.update(cx, |this, cx| this.select(ROOM, w, cx)));
    window.run_until_parked();
    let next = || loop {
        if let Command::RoomSettings {
            room,
            action,
            reply,
        } = commands.try_recv().expect("expected room settings")
        {
            assert_eq!(room, ROOM);
            return (action, reply);
        }
    };
    let mut detail = Details {
        name: "本机测试房间".into(),
        topic: String::new(),
        direct: false,
        encrypted: None,
        rule: Join::Invite,
        history: Some(History::Shared),
        allow_knock: true,
        can_rename: false,
        can_edit_topic: false,
        can_encrypt: true,
        can_change_join: false,
        can_change_history: false,
        encryption_disabled: false,
    };
    click(&mut window, "room-settings");
    let (op, reply) = next();
    assert!(matches!(op, Action::Load));
    reply.send(Ok(detail.clone())).unwrap();
    window.run_until_parked();
    assert!(window.debug_bounds("encryption-None").is_some());
    assert!(
        window.debug_bounds("room-encrypt").is_none() && window.debug_bounds("edit-name").is_none()
    );
    window.simulate_keystrokes("escape");
    detail.encrypted = Some(false);
    detail.can_rename = true;
    click(&mut window, "room-settings");
    next().1.send(Ok(detail.clone())).unwrap();
    window.run_until_parked();
    click(&mut window, "room-encrypt");
    click(&mut window, "cancel-room-change");
    assert!(commands.is_empty());
    click(&mut window, "room-encrypt");
    click(&mut window, "apply-room-change");
    let (op, reply) = next();
    assert!(matches!(op, Action::Encrypt));
    detail.encrypted = Some(true);
    assert!(!Action::Encrypt.allowed(&detail));
    reply.send(Ok(detail)).unwrap();
    window.run_until_parked();
    assert!(window.debug_bounds("encryption-Some(true)").is_some());
    assert!(commands.is_empty());
}

#[gpui::test]
fn typing_and_read_receipts_are_room_scoped_and_private_by_default(cx: &mut TestAppContext) {
    let (desktop, mut window, updates, commands) = workspace(cx);
    window.update(|w, cx| desktop.update(cx, |this, cx| this.select(ROOM, w, cx)));
    let mut line = super::sample_message();
    line.receipts = vec![
        ("@me:example.org".into(), Some(10)),
        (ID.into(), Some(10000)),
    ];
    updates
        .try_send(Update::Timeline {
            room: ROOM.into(),
            lines: vec![line],
            loading: false,
            reached_start: true,
        })
        .unwrap();
    window.run_until_parked();
    while commands.try_recv().is_ok() {}
    window.simulate_input("before");
    assert!(commands.is_empty());
    updates
        .try_send(Update::Typing {
            room: "!other:example.org".into(),
            users: vec![ID.into()],
        })
        .unwrap();
    window.run_until_parked();
    assert!(window.debug_bounds("typing-users").is_none());
    updates
        .try_send(Update::Typing {
            room: ROOM.into(),
            users: vec![ID.into()],
        })
        .unwrap();
    window.run_until_parked();
    assert!(window.debug_bounds("typing-users").is_some());
    click(&mut window, "read-receipts");
    assert!(window.debug_bounds("readers-1").is_some());
    window.simulate_keystrokes("escape");
    click(&mut window, "desktop-settings");
    for option in ["share-typing", "share-receipts"] {
        let bounds = window.debug_bounds(option).unwrap();
        window.simulate_click(
            point(bounds.right() - px(12.), bounds.center().y),
            Modifiers::none(),
        );
    }
    window.simulate_keystrokes("escape");
    window.update(|w, cx| {
        desktop.update(cx, |this, cx| {
            let privacy = this.sharing();
            assert!(privacy.typing && privacy.public_receipts);
            this.select(ROOM, w, cx);
        })
    });
    window.run_until_parked();
    window.simulate_input("after");
    assert!(matches!(commands.try_recv(),Ok(Command::Typing{room,active:true}) if room==ROOM));
    assert!(commands.is_empty());
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(6));
    window.run_until_parked();
    assert!(matches!(commands.try_recv(),Ok(Command::Typing{room,active:false}) if room==ROOM));
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(35));
    window.run_until_parked();
    window.update(|_, cx| {
        let Screen::Chat(chat) = &desktop.read(cx).screen else {
            panic!("expected chat")
        };
        assert!(chat.selected.as_ref().unwrap().typing.is_none());
    });
    let (send, _) = async_channel::bounded(4);
    updates.try_send(session("other", send)).unwrap();
    window.run_until_parked();
    window.update(|_, cx| assert_eq!(desktop.read(cx).sharing(), Default::default()));
}

#[gpui::test]
fn large_member_list_queries_only_on_user_action(cx: &mut TestAppContext) {
    use sable_plus_native::bridge::Presence;
    let (desktop, mut window, updates, commands) = workspace(cx);
    window.update(|w, cx| {
        desktop.update(cx, |this, cx| {
            this.select(ROOM, w, cx);
            this.show_members(w, cx);
        })
    });
    let members = (0..500)
        .map(|i| Member {
            id: format!("@test{i:03}:example.org"),
            name: format!("User {i}"),
            real_name: None,
            role: "成员".into(),
            level: 0,
        })
        .collect();
    updates
        .try_send(Update::Members {
            room: ROOM.into(),
            members,
        })
        .unwrap();
    window.run_until_parked();
    let batch = || {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(180));
        let mut chunks = std::iter::from_fn(|| commands.try_recv().ok()).filter_map(|c| {
            if let Command::Presence { users, .. } = c {
                Some(users)
            } else {
                None
            }
        });
        let ids = chunks.next().unwrap_or_default();
        assert!(chunks.next().is_none() && ids.len() <= 20);
        ids
    };
    let first = batch();
    assert!(!first.is_empty() && first.len() <= 10);
    click(&mut window, "group-presence");
    let second = batch();
    assert_eq!(first, second);
    let who = first[2].clone();
    updates
        .try_send(Update::Presence {
            user: who.clone(),
            presence: Presence::Online,
        })
        .unwrap();
    updates
        .try_send(Update::Presence {
            user: first[0].clone(),
            presence: Presence::Offline,
        })
        .unwrap();
    window.run_until_parked();
    assert!(batch().is_empty());
    assert!(
        window.debug_bounds("member-text-2").unwrap().top()
            < window.debug_bounds("member-text-0").unwrap().top()
    );
    let pos = window.debug_bounds("member-text-0").unwrap().center();
    window.simulate_mouse_move(pos, None, Modifiers::none());
    window.simulate_event(gpui::ScrollWheelEvent {
        position: pos,
        delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-900.))),
        modifiers: Modifiers::none(),
        touch_phase: gpui::TouchPhase::Moved,
    });
    window.run_until_parked();
    let next = batch();
    assert!(!next.is_empty() && next.iter().all(|id| !first.contains(id)));
    window.simulate_input("test401");
    assert_eq!(batch(), vec!["@test401:example.org".to_string()]);
}

#[gpui::test]
fn room_activity_is_grouped_in_place_after_toggle(cx: &mut TestAppContext) {
    let (desktop, mut window, updates, commands) = workspace(cx);
    window.update(|w, cx| desktop.update(cx, |this, cx| this.select(ROOM, w, cx)));
    window.run_until_parked();
    click(&mut window, "desktop-settings");
    let field = window.debug_bounds("show-room-events").unwrap();
    window.simulate_click(
        point(field.right() - px(12.), field.center().y),
        Modifiers::none(),
    );
    assert!(
        std::iter::from_fn(|| commands.try_recv().ok())
            .any(|c| matches!(c, Command::RoomEvents(true)))
    );
    window.simulate_keystrokes("escape");
    let lines = ["加入了房间", "修改了房间主题"]
        .into_iter()
        .enumerate()
        .map(|(number, body)| {
            let mut line = super::sample_message();
            line.id = format!("notice-{number}");
            line.notices.push((line.timestamp, body.into()));
            line
        })
        .collect();
    updates
        .try_send(Update::Timeline {
            room: ROOM.into(),
            lines,
            reached_start: true,
            loading: false,
        })
        .unwrap();
    window.run_until_parked();
    click(&mut window, "room-notices");
    assert!(window.debug_bounds("notice-list-2").is_some());
    window.simulate_keystrokes("escape");
    click(&mut window, "desktop-settings");
    let field = window.debug_bounds("show-room-events").unwrap();
    window.simulate_click(
        point(field.right() - px(12.), field.center().y),
        Modifiers::none(),
    );
    assert!(matches!(
        commands.try_recv(),
        Ok(Command::RoomEvents(false))
    ));
}

fn inbox_request(
    commands: &async_channel::Receiver<Command>,
) -> (
    sable_plus_native::inbox::Request,
    sable_plus_native::inbox::Reply,
) {
    loop {
        if let Command::Inbox { request, reply } =
            commands.try_recv().expect("expected inbox request")
        {
            return (request, reply);
        }
    }
}

#[gpui::test]
fn inbox_routes_notifications_and_confirms_invites_for_the_selected_room(cx: &mut TestAppContext) {
    use sable_plus_native::inbox::{
        Change, Entry, InboxFilter, Kind, Page, Request, Response, Tab,
    };
    let (_desktop, mut window, updates, commands) = workspace(cx);
    let event = Entry {
        room: ROOM.into(),
        title: "通知".into(),
        text: "新消息".into(),
        stamp: 1,
        kind: Kind::Event {
            event: "$notice".into(),
            read: false,
        },
    };
    click(&mut window, "inbox");
    let (load, reply) = inbox_request(&commands);
    assert!(matches!(
        load,
        Request::Load {
            tab: Tab::Notifications(InboxFilter::All),
            ..
        }
    ));
    assert!(
        reply
            .send(Ok(Response::Page(Page {
                items: vec![event],
                ..Default::default()
            })))
            .is_ok()
    );
    window.run_until_parked();
    click(&mut window, "inbox-jump-0");
    assert!(
        matches!(commands.try_recv(),Ok(Command::Focus{room,event}) if room==ROOM && event=="$notice")
    );
    let invite = Entry {
        room: "!invite:example.org".into(),
        title: "新房间".into(),
        text: "邀请".into(),
        stamp: 0,
        kind: Kind::Invite,
    };
    updates.try_send(Update::Invitations(vec![invite])).unwrap();
    window.run_until_parked();
    click(&mut window, "invitations");
    click(&mut window, "decline-0");
    click(&mut window, "cancel-inbox");
    assert!(commands.is_empty());
    click(&mut window, "accept-0");
    click(&mut window, "confirm-inbox");
    let (action, reply) = inbox_request(&commands);
    assert!(
        matches!(action,Request::Change(Change::Invite{room,accept:true}) if room=="!invite:example.org")
    );
    assert!(reply.send(Ok(Response::Updated)).is_ok());
    window.run_until_parked();
    click(&mut window, "knocks");
    let (request, reply) = inbox_request(&commands);
    assert!(matches!(
        request,
        Request::Load {
            tab: Tab::Knocks,
            ..
        }
    ));
    let item = Entry {
        room: ROOM.into(),
        title: "申请".into(),
        text: ID.into(),
        stamp: 1,
        kind: Kind::Knock {
            user: ID.into(),
            can_accept: true,
            can_deny: true,
        },
    };
    assert!(
        reply
            .send(Ok(Response::Page(Page {
                items: vec![item],
                ..Default::default()
            })))
            .is_ok()
    );
    window.run_until_parked();
    click(&mut window, "decline-0");
    click(&mut window, "confirm-inbox");
    assert!(
        matches!(inbox_request(&commands).0,Request::Change(Change::Knock{room,user,accept:false}) if room==ROOM && user==ID)
    );
}

#[gpui::test]
fn bookmarks_and_pins_check_the_current_event_before_explicit_changes(cx: &mut TestAppContext) {
    use sable_plus_native::inbox::{Change, Request, Response};
    let (desktop, mut window, updates, commands) = workspace(cx);
    window.update(|w, cx| desktop.update(cx, |this, cx| this.select(ROOM, w, cx)));
    updates
        .try_send(Update::Timeline {
            room: ROOM.into(),
            lines: vec![super::sample_message()],
            loading: false,
            reached_start: true,
        })
        .unwrap();
    window.run_until_parked();
    for pin in [false, true] {
        for value in [true, false] {
            window.update(|w, cx| {
                desktop.update(cx, |this, cx| {
                    this.check_saved(ROOM.into(), "$edit".into(), pin, w, cx)
                })
            });
            window.run_until_parked();
            let (check, reply) = inbox_request(&commands);
            assert!(
                matches!(check,Request::Check{room,event,pin:p} if p==pin&&room==ROOM&&event=="$edit")
            );
            let change = if pin {
                Change::Pin {
                    room: ROOM.into(),
                    event: "$edit".into(),
                    value,
                }
            } else {
                Change::Bookmark {
                    room: ROOM.into(),
                    event: "$edit".into(),
                    value,
                }
            };
            assert!(reply.send(Ok(Response::Confirm(change))).is_ok());
            window.run_until_parked();
            assert!(commands.is_empty());
            click(&mut window, "confirm-inbox");
            let (change, reply) = inbox_request(&commands);
            match change {
                Request::Change(Change::Pin {
                    event, value: set, ..
                }) => assert!(pin && event == "$edit" && set == value),
                Request::Change(Change::Bookmark {
                    event, value: set, ..
                }) => assert!(!pin && event == "$edit" && set == value),
                _ => panic!("unexpected action"),
            }
            assert!(reply.send(Ok(Response::Updated)).is_ok());
            window.run_until_parked();
        }
    }
}

fn discovery_request(
    commands: &async_channel::Receiver<Command>,
) -> (
    sable_plus_native::discovery::Request,
    sable_plus_native::discovery::Reply,
) {
    loop {
        if let Command::Explore { request, reply } =
            commands.try_recv().expect("expected discovery request")
        {
            return (request, reply);
        }
    }
}

#[gpui::test]
fn existing_matrix_link_opens_the_event_without_joining(cx: &mut TestAppContext) {
    let (_desktop, mut window, _updates, commands) = workspace(cx);
    click(&mut window, "explore");
    window.simulate_input("https://matrix.to/#/!test:example.org/$notice");
    click(&mut window, "find-submit");
    assert!(
        matches!(commands.try_recv(),Ok(Command::Focus{room,event}) if room==ROOM && event=="$notice")
    );
    assert!(!window.update(|w, cx| w.has_active_dialog(cx)));
    assert!(commands.is_empty());
}

#[gpui::test]
fn join_operation_waits_for_confirmation_and_room_sync(cx: &mut TestAppContext) {
    use sable_plus_native::discovery::{Address, Preview, Request, Response};
    let (desktop, mut window, updates, commands) = workspace(cx);
    let other = "!other:example.org";
    click(&mut window, "explore");
    window.simulate_input(other);
    window.simulate_keystrokes("enter");
    let (lookup, reply) = discovery_request(&commands);
    let Request::Preview(address) = lookup else {
        panic!("expected preview")
    };
    assert_eq!(address, Address::parse(other).unwrap());
    assert!(
        reply
            .send(Ok(Response::Preview(Box::new(Preview {
                id: other.into(),
                target: address,
                title: "公开房间".into(),
                description: String::new(),
                joined: false,
                can_join: true,
                can_knock: false,
                knocked: false,
                banned: false,
                invited: false
            }))))
            .is_ok()
    );
    window.run_until_parked();
    assert!(commands.is_empty());
    click(&mut window, "join-room");
    let (enter, reply) = discovery_request(&commands);
    assert!(matches!(enter, Request::Enter { knock: false, .. }));
    assert!(reply.send(Ok(Response::Open(other.into(), None))).is_ok());
    window.run_until_parked();
    assert!(commands.is_empty());
    let mut rooms = window.update(|_, cx| {
        let Screen::Chat(chat) = &desktop.read(cx).screen else {
            panic!("expected chat")
        };
        assert!(chat.pending_join.is_some());
        chat.rooms.clone()
    });
    rooms.push(Room {
        id: other.into(),
        ..rooms[0].clone()
    });
    updates.try_send(Update::Rooms(rooms)).unwrap();
    window.run_until_parked();
    assert!(matches!(commands.try_recv(),Ok(Command::Select(id)) if id==other));
}

#[gpui::test]
fn create_space_and_private_room_set_distinct_options(cx: &mut TestAppContext) {
    use sable_plus_native::discovery::{Request, Response, Space};
    let (desktop, mut window, updates, commands) = workspace(cx);
    click(&mut window, "explore");
    click(&mut window, "new-room");
    window.simulate_input("team");
    click(&mut window, "create-space");
    click(&mut window, "create-submit");
    let (create, reply) = discovery_request(&commands);
    assert!(
        matches!(create,Request::Create(form) if form.space && form.name=="team" && !form.public)
    );
    assert!(
        reply
            .send(Ok(Response::Open("!space:example.org".into(), None)))
            .is_ok()
    );
    window.run_until_parked();
    updates
        .try_send(Update::Spaces(vec![Space {
            id: "!space:example.org".into(),
            name: "team".into(),
            children: vec![ROOM.into()],
            manage: true,
        }]))
        .unwrap();
    window.run_until_parked();
    window.update(|_, cx| {
        let Screen::Chat(chat) = &desktop.read(cx).screen else {
            panic!("expected chat")
        };
        assert_eq!(chat.space.as_deref(), Some("!space:example.org"));
    });
    click(&mut window, "explore");
    click(&mut window, "new-room");
    window.simulate_input("chat");
    click(&mut window, "create-submit");
    let (create, _) = discovery_request(&commands);
    assert!(
        matches!(create,Request::Create(form) if !form.space && form.encrypted && form.name=="chat" && form.parent.as_deref()==Some("!space:example.org"))
    );
}

#[gpui::test]
fn copy_text_and_event_link_stay_in_the_virtual_clipboard(cx: &mut TestAppContext) {
    use super::menu::{MessageMenu, Operation};
    let (desktop, mut window, updates, _commands) = workspace(cx);
    window.update(|w, cx| desktop.update(cx, |this, cx| this.select(ROOM, w, cx)));
    let mut line = super::sample_message();
    let url = "https://matrix.to/#/!test:example.org/$edit";
    line.link = Some(url.into());
    let expected = line.body.clone();
    updates
        .try_send(Update::Timeline {
            room: ROOM.into(),
            lines: vec![line],
            loading: false,
            reached_start: true,
        })
        .unwrap();
    window.run_until_parked();
    for (action, text) in [(Operation::Copy, expected.as_str()), (Operation::Link, url)] {
        window.update(|w, cx| {
            desktop.update(cx, |this, cx| {
                let Screen::Chat(chat) = &this.screen else {
                    panic!("expected chat")
                };
                let room = chat.selected.as_ref().unwrap();
                let target = MessageMenu::new(&room.lines[0], chat, room, cx);
                this.perform(&target, action, w, cx);
            })
        });
        assert_eq!(
            cx.read_from_clipboard().and_then(|c| c.text()).as_deref(),
            Some(text)
        );
    }
}
