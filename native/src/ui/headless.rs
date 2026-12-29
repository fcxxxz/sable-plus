//! In-process GPUI test windows. No Application::run, real desktop input,
//! real Matrix client, native key bindings, system clipboard or profile.
use super::{Command, Desktop, Room, Root, Screen, Update, WindowExt};
use gpui::{AppContext, Entity, Modifiers, TestAppContext, VisualTestContext, point, px, size};
use sable_plus_native::{bridge::Member, preferences::Preferences};

const ROOM: &str = "!test:example.org";
const ID: &str = "@pylon_test:example.org";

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
    let mut view = None;
    let window = cx.add_window(|w, cx| {
        let desktop = cx.new(|cx| Desktop::new(send, receive, w, cx));
        view = Some(desktop.clone());
        Root::new(desktop, w, cx)
    });
    let window = VisualTestContext::from_window(window.into(), cx);
    window.simulate_resize(size(px(1140.), px(760.)));
    updates
        .try_send(Update::SignedIn {
            user: "@me:example.org".into(),
            server: "https://example.org".into(),
        })
        .unwrap();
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
    let area = window
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing control {selector}"));
    window.simulate_click(area.center(), Modifiers::none());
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
    updates.try_send(Update::SignedOut).unwrap();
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
