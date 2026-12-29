mod accounts;
mod actions;
mod activity;
mod discovery;
mod draft;
mod drawer;
mod files;
mod forward;
#[cfg(all(test, feature = "ui-tests"))]
mod headless;
mod history;
#[cfg(any(target_os = "macos", target_os = "windows"))]
mod hotkey;
mod images;
mod inbox;
mod login;
mod members;
mod menu;
mod reactions;
mod rich;
mod room_settings;
mod security;
mod settings;
mod style;
mod timeline;
mod verification;
mod workspace;

use async_channel::{Receiver, Sender};
use gpui::{prelude::*, *};
use gpui_component::{
    ActiveTheme, Disableable, Icon, Root, Sizable, WindowExt,
    button::{Button, ButtonVariant, ButtonVariants},
    dialog::DialogButtonProps,
    input::{Input, InputEvent, InputState, RopeExt},
    spinner::Spinner,
    tooltip::Tooltip,
};
use sable_plus_native::bridge::{Command, Line, Room, Update};

use drawer::Panel;
use login::Login;
pub use style::Assets;
use style::*;
use workspace::Workspace;

actions!(
    sable_plus,
    [FindRoom, FindMessages, OpenSearchResult, CloseSearch]
);

enum Screen {
    Restoring,
    Fatal(String),
    Login(Login),
    Chat(Box<Workspace>),
}

pub struct Desktop {
    directory: accounts::Directory,
    security_panel: Option<WeakEntity<security::Panel>>,
    prefs: sable_plus_native::preferences::Preferences,
    #[cfg(test)]
    test_profile: tempfile::TempDir,
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    hotkey: hotkey::Shortcut,
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    hotkey_error: Option<&'static str>,
    tx: Sender<Command>,
    screen: Screen,
    next_search: u64,
    reading: Option<(String, String, Task<()>)>,
    typing: Option<activity::Notice>,
    issue: Option<(&'static str, String)>,
}

impl Desktop {
    pub fn new(
        tx: Sender<Command>,
        rx: Receiver<Update>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        sync_theme(window, cx);
        cx.observe_window_appearance(window, |_, window, cx| {
            sync_theme(window, cx);
            cx.notify();
        })
        .detach();
        cx.observe_window_activation(window, |this, window, _| {
            if !window.is_window_active() {
                this.stop_typing();
            }
            let _ = this
                .tx
                .try_send(Command::Foreground(window.is_window_active()));
        })
        .detach();

        cx.spawn_in(window, async move |view, cx| {
            while let Ok(event) = rx.recv().await {
                if view
                    .update_in(cx, |this, window, cx| this.receive(event, window, cx))
                    .is_err()
                {
                    return;
                }
            }
            let _ = view.update_in(cx, |this, window, cx| {
                if !matches!(this.screen, Screen::Fatal(_)) {
                    this.disconnected(window, cx);
                }
            });
        })
        .detach();
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        hotkey::Shortcut::listen(window, cx);
        Self {
            prefs: Default::default(),
            directory: Default::default(),
            security_panel: None,
            #[cfg(test)]
            test_profile: tempfile::tempdir().unwrap(),
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            hotkey: Default::default(),
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            hotkey_error: None,
            tx,
            screen: Screen::Restoring,
            next_search: 0,
            reading: None,
            typing: None,
            issue: None,
        }
    }

    fn command(&mut self, cmd: Command, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(cmd, Command::Members(_) | Command::Presence { .. }) {
            self.issue = None;
        }
        if let Err(error) = self.tx.try_send(cmd) {
            match error {
                async_channel::TrySendError::Closed(_) => self.disconnected(window, cx),
                async_channel::TrySendError::Full(cmd) => {
                    let message = "操作过于频繁，请稍后重试。".to_owned();
                    let action = match cmd {
                        Command::Search(request) => {
                            self.receive(
                                Update::SearchResults {
                                    token: request.token,
                                    hits: vec![],
                                    more: false,
                                    error: Some(message),
                                },
                                window,
                                cx,
                            );
                            return;
                        }
                        Command::Login { .. } => "login",
                        Command::Logout => "logout",
                        Command::SwitchAccount(_) => "switch",
                        Command::Security { .. } => "security",
                        Command::RoomSettings { .. } => "room-settings",
                        Command::Inbox { .. } => "inbox",
                        Command::Explore { .. } => "explore",
                        Command::RemoveAccount(_) | Command::Accounts => "accounts",
                        Command::Select(_) | Command::Focus { .. } => "select",
                        Command::Members(_) => "members",
                        Command::Presence { .. } => "presence",
                        Command::Read { .. } => "read",
                        Command::Typing { .. } => "typing",
                        Command::RoomEvents(_) => "room-events",
                        Command::Older => "older",
                        Command::AttachImage { .. } => "upload",
                        Command::Send { .. } | Command::Reply { .. } => "send",
                        Command::Edit { .. } => "edit",
                        Command::React { .. } => "react",
                        Command::Redact { .. } => "redact",
                        Command::History { .. } => "history",
                        Command::RetrySend { .. } => "retry-send",
                        Command::Discard { .. } => "discard",
                        Command::Forward(_) => "forward",
                        Command::OpenImage { .. } | Command::OpenInline { .. } => "image",
                        Command::Foreground(_) | Command::Retry => "retry",
                    };
                    self.receive(Update::Failed { action, message }, window, cx);
                }
            }
        }
        cx.notify();
    }

    fn disconnected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.receive(
            Update::Failed {
                action: "worker",
                message: "连接服务已停止，请重新启动 Sable Plus。".into(),
            },
            window,
            cx,
        );
    }

    fn receive(&mut self, event: Update, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            Update::Preferences(prefs) => self.restore_preferences(prefs),
            Update::Typing { room, users } => self.typing_received(&room, users, cx),
            Update::Session {
                current,
                accounts,
                commands,
            } => {
                self.tx = commands;
                self.change_session(current, accounts, window, cx);
            }
            Update::Accounts(accounts) => {
                if let Screen::Login(form) = &mut self.screen {
                    form.has_accounts = !accounts.is_empty();
                }
                self.directory.set_accounts(accounts);
            }
            Update::Verification {
                flow,
                revision,
                state,
            } => self.verification_event(flow, revision, state, cx),
            Update::BackupProgress(progress) => {
                if let Some(panel) = &self.security_panel {
                    let _ = panel.update(cx, |panel, cx| panel.progress(progress, cx));
                }
            }
            Update::Failed {
                action: "startup" | "worker",
                message,
            } if !matches!(self.screen, Screen::Chat(_)) => {
                self.screen = Screen::Fatal(message);
                self.issue = None;
            }
            Update::Forwarded(report) => self.forward_result(Ok(report), window, cx),
            Update::Failed {
                action: "forward",
                message,
            } => self.forward_result(Err(message), window, cx),
            Update::History {
                room,
                event,
                versions,
            } => self.show_versions(&room, &event, versions, window, cx),
            Update::Members { room, members } => {
                self.members_loaded(Some(&room), Ok(members), window, cx)
            }
            Update::MembersChanged(room) => self.refresh_members(&room, false, window, cx),
            Update::Presence { user, presence } => {
                if let Screen::Chat(chat) = &mut self.screen {
                    chat.members.update_presence(user, presence);
                    if chat.drawer.active != Some(Panel::Members) {
                        return;
                    }
                }
            }
            Update::Failed {
                action: "members",
                message,
            } => self.members_loaded(None, Err(message), window, cx),
            Update::Failed {
                action: "presence", ..
            } => return,
            Update::Failed { action, message } => {
                if matches!(action, "switch" | "accounts" | "worker") {
                    self.directory.switching = false;
                }
                if action == "login"
                    && let Some(form) = self.directory.adding.as_mut()
                {
                    form.busy = false;
                    form.password.update(cx, |s, cx| s.focus(window, cx));
                }
                match &mut self.screen {
                    Screen::Fatal(_) => return,
                    Screen::Restoring => {
                        self.screen = Screen::Login(Login::new(String::new(), window, cx))
                    }
                    Screen::Login(form) => {
                        form.busy = false;
                        if action == "login" {
                            form.password.update(cx, |s, cx| s.focus(window, cx));
                        }
                    }
                    Screen::Chat(chat) => chat.failed(action),
                }
                self.issue = Some((action, message));
            }
            event => {
                if let Screen::Chat(chat) = &mut self.screen {
                    if matches!(self.issue, Some(("select", _)))
                        && let Update::Timeline { room, .. } = &event
                        && chat.selected.as_ref().is_some_and(|s| &s.id == room)
                    {
                        self.issue = None;
                    }
                    let refresh = matches!(event, Update::Rooms(_) | Update::Spaces(_));
                    chat.receive(event, window, cx);
                    if refresh {
                        self.open_pending(window, cx);
                    }
                }
            }
        }
        cx.notify();
    }

    fn read_target(&self, window: &Window) -> Option<(&str, &str)> {
        let Screen::Chat(chat) = &self.screen else {
            return None;
        };
        let width = window.viewport_size().width;
        if self.directory.adding.is_some()
            || self.directory.switching
            || !window.is_window_active()
            || chat.locked
            || chat.signing_out
            || chat.stopped
            || (workspace::sidebar_width(width).is_none() && chat.show_list)
            || (chat.drawer.active.is_some() && chat.drawer.split_width(width).is_none())
        {
            return None;
        }
        let selected = chat.selected.as_ref()?;
        if !chat
            .rooms
            .iter()
            .any(|room| room.id == selected.id && room.unread > 0)
        {
            return None;
        }
        Some((&selected.id, selected.read_target()?))
    }

    fn observe_reading(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((room, event)) = self.read_target(window) else {
            self.reading = None;
            return;
        };
        if self
            .reading
            .as_ref()
            .is_some_and(|(r, e, _)| r == room && e == event)
        {
            return;
        }
        let (room, event) = (room.to_owned(), event.to_owned());
        let (r, e) = (room.clone(), event.clone());
        let task = cx.spawn_in(window, async move |view, cx| {
            Timer::after(std::time::Duration::from_millis(550)).await;
            let _ = view.update_in(cx, |this, window, _| {
                if this.read_target(window) == Some((r.as_str(), e.as_str())) {
                    let public = this.sharing().public_receipts;
                    let _ = this.tx.try_send(Command::Read {
                        room: r,
                        event: e,
                        public,
                    });
                }
            });
        });
        self.reading = Some((room, event, task));
    }

    fn retry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Screen::Login(form) = &mut self.screen {
            if form.busy {
                return;
            }
            form.busy = true;
        }
        self.command(Command::Retry, window, cx);
    }

    fn alert(&self, cx: &mut Context<Self>) -> Option<Div> {
        let (action, message) = self.issue.as_ref()?;
        let color = if cx.theme().is_dark() {
            rgb(0xff9eab).into()
        } else {
            cx.theme().danger
        };
        Some(
            row()
                .flex_none()
                .gap_2()
                .px_3()
                .py_2()
                .rounded_lg()
                .bg(color.opacity(0.09))
                .child(icon("error", 16., color))
                .child(label(message.clone(), 13., color).min_w_0().flex_1())
                .when(matches!(*action, "restore" | "retry" | "sync"), |s| {
                    s.child(
                        Button::new("retry")
                            .ghost()
                            .small()
                            .label("重试")
                            .on_click(cx.listener(|this, _, w, cx| this.retry(w, cx))),
                    )
                })
                .when(*action != "worker", |s| {
                    s.child(
                        tool("dismiss", "close", "关闭提示")
                            .xsmall()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.issue = None;
                                cx.notify();
                            })),
                    )
                }),
        )
    }
}

impl Render for Desktop {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.observe_reading(window, cx);
        let alert = self.alert(cx);
        let width = window.viewport_size().width;
        let page = match &self.screen {
            _ if self.directory.switching => col()
                .size_full()
                .items_center()
                .justify_center()
                .child(Spinner::new())
                .child(label("正在切换账号…", 14., cx.theme().muted_foreground)),
            Screen::Restoring => col()
                .size_full()
                .gap_4()
                .items_center()
                .justify_center()
                .child(brand(24., cx.theme().foreground))
                .child(
                    row()
                        .gap_2()
                        .child(Spinner::new().small().color(cx.theme().link))
                        .child(label("正在恢复登录…", 14., cx.theme().muted_foreground)),
                ),
            Screen::Fatal(reason) => col()
                .size_full()
                .items_center()
                .justify_center()
                .bg(cx.theme().muted)
                .child(
                    col()
                        .w(px(430.))
                        .gap_4()
                        .p_7()
                        .rounded_xl()
                        .bg(cx.theme().background)
                        .child(brand(21., cx.theme().foreground))
                        .child(title("无法启动后台服务", 19., cx))
                        .child(label(reason.clone(), 14., cx.theme().foreground))
                        .child(
                            Button::new("quit")
                                .primary()
                                .label("退出")
                                .on_click(|_, _, cx| cx.quit()),
                        ),
                ),
            Screen::Login(form) => form.render(alert, width, cx),
            Screen::Chat(chat) => {
                if let Some(form) = &self.directory.adding {
                    form.render(alert, width, cx)
                } else {
                    chat.render(alert, window, cx)
                }
            }
        };
        div()
            .size_full()
            .relative()
            .child(page)
            .children(Root::render_dialog_layer(window, cx))
            .children(Root::render_notification_layer(window, cx))
    }
}

#[cfg(test)]
fn sample_message() -> Line {
    Line {
        can_pin: true,
        notices: vec![],
        receipts: vec![],
        revision: None,
        edit_html: None,
        transaction: None,
        rich: None,
        reply: None,
        reactions: vec![],
        edited: false,
        editable: true,
        can_react: true,
        can_remove_reaction: true,
        redactable: true,
        forwardable: true,
        forwarded: false,
        removed: false,
        link: None,
        event: Some("$edit".into()),
        id: "row".into(),
        sender: "@me:example.org".into(),
        name: "我".into(),
        body: "原正文".into(),
        timestamp: 0,
        pending: false,
        failed: false,
        image: false,
    }
}
