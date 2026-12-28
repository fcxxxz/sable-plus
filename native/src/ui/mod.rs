mod history;
mod images;
mod login;
mod style;
mod timeline;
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
    tx: Sender<Command>,
    screen: Screen,
    next_search: u64,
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
        Self {
            tx,
            screen: Screen::Restoring,
            next_search: 0,
            issue: None,
        }
    }

    fn command(&mut self, cmd: Command, window: &mut Window, cx: &mut Context<Self>) {
        self.issue = None;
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
                        Command::Select(_) | Command::Focus { .. } => "select",
                        Command::Older => "older",
                        Command::AttachImage { .. } => "upload",
                        Command::Send { .. } => "send",
                        Command::OpenImage { .. } => "image",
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
            Update::SignedOut => {
                if window.has_active_dialog(cx) {
                    window.close_all_dialogs(cx);
                }
                let server = match &self.screen {
                    Screen::Chat(chat) => chat.server.clone(),
                    Screen::Login(form) => form.server.read(cx).value().to_string(),
                    Screen::Restoring | Screen::Fatal(_) => String::new(),
                };
                self.issue = None;
                self.screen = Screen::Login(Login::new(server, window, cx));
            }
            Update::SignedIn { user, server } => {
                self.issue = None;
                self.screen = Screen::Chat(Box::new(Workspace::new(user, server, window, cx)));
            }
            Update::Failed {
                action: "startup" | "worker",
                message,
            } if !matches!(self.screen, Screen::Chat(_)) => {
                self.screen = Screen::Fatal(message);
                self.issue = None;
            }
            Update::Failed { action, message } => {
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
                    chat.receive(event, window, cx);
                }
            }
        }
        cx.notify();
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
        let alert = self.alert(cx);
        let width = window.viewport_size().width;
        let page = match &self.screen {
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
            Screen::Chat(chat) => chat.render(alert, window, cx),
        };
        div()
            .size_full()
            .relative()
            .child(page)
            .children(Root::render_dialog_layer(window, cx))
    }
}
