use super::*;

pub(super) struct Login {
    pub server: Entity<InputState>,
    pub(super) user: Entity<InputState>,
    pub(super) adding: bool,
    pub(super) has_accounts: bool,
    pub password: Entity<InputState>,
    pub busy: bool,
    visible: bool,
}

#[derive(Clone, Copy)]
enum Field {
    Server,
    Account,
    Password,
}

impl Login {
    fn input(
        field: Field,
        value: String,
        window: &mut Window,
        cx: &mut Context<Desktop>,
    ) -> Entity<InputState> {
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(value)
                .masked(matches!(field, Field::Password))
                .placeholder(match field {
                    Field::Server => "例如 chat.example.org",
                    Field::Account => "用户名、邮箱或完整的 Matrix ID",
                    Field::Password => "输入账号密码",
                })
        });
        cx.subscribe_in(
            &input,
            window,
            move |this, _, event: &InputEvent, window, cx| {
                let Some(form) = this.login_form() else {
                    return;
                };
                if form.busy {
                    return;
                }
                match event {
                    InputEvent::Change => {
                        if matches!(this.issue, Some(("login", _))) {
                            this.issue = None;
                        }
                        cx.notify();
                    }
                    InputEvent::PressEnter { .. } => match field {
                        Field::Server => form.user.update(cx, |s, cx| s.focus(window, cx)),
                        Field::Account => form.password.update(cx, |s, cx| s.focus(window, cx)),
                        Field::Password => this.login(window, cx),
                    },
                    _ => {}
                }
            },
        )
        .detach();
        input
    }

    pub fn new(server: String, window: &mut Window, cx: &mut Context<Desktop>) -> Self {
        let focus_account = !server.is_empty();
        let form = Self {
            adding: false,
            has_accounts: false,
            server: Self::input(Field::Server, server, window, cx),
            user: Self::input(Field::Account, String::new(), window, cx),
            password: Self::input(Field::Password, String::new(), window, cx),
            busy: false,
            visible: false,
        };
        let focus = if focus_account {
            &form.user
        } else {
            &form.server
        };
        focus.update(cx, |s, cx| s.focus(window, cx));
        form
    }

    fn field(
        &self,
        name: &'static str,
        input: &Entity<InputState>,
        icon_name: &'static str,
        tab: isize,
        cx: &App,
    ) -> Div {
        let control = Input::new(input)
            .large()
            .prefix(icon(icon_name, 17., cx.theme().muted_foreground))
            .tab_index(tab)
            .disabled(self.busy)
            .text_size(px(15.))
            .py_3()
            .rounded_lg();
        col().gap_2().child(title(name, 14., cx)).child(control)
    }

    fn render_form(&self, alert: Option<Div>, compact: bool, cx: &mut Context<Desktop>) -> Div {
        let hint = if self.server.read(cx).value().trim().is_empty() {
            if compact {
                "使用完整的 Matrix ID 时可以留空。"
            } else {
                "支持域名或完整的 HTTPS 地址。"
            }
        } else {
            "将使用这里的地址登录，请确认服务器可信。"
        };
        let toggle = tool(
            "reveal",
            if self.visible { "hide" } else { "eye" },
            if self.visible {
                "隐藏密码"
            } else {
                "显示密码"
            },
        )
        .small()
        .tab_index(4)
        .disabled(self.busy)
        .on_click(cx.listener(|this, _, w, cx| {
            let Some(form) = this.login_form_mut() else {
                return;
            };
            form.visible = !form.visible;
            form.password.update(cx, |s, cx| {
                s.set_masked(!form.visible, w, cx);
                s.focus(w, cx);
            });
            cx.notify();
        }));
        let password = col().gap_2().child(title("密码", 14., cx)).child(
            Input::new(&self.password)
                .large()
                .prefix(icon("lock", 17., cx.theme().muted_foreground))
                .suffix(toggle)
                .tab_index(3)
                .disabled(self.busy)
                .text_size(px(15.))
                .py_3()
                .rounded_lg(),
        );
        col()
            .min_w_0()
            .flex_1()
            .gap_5()
            .justify_center()
            .p(px(if compact { 28. } else { 40. }))
            .child(
                col()
                    .gap_2()
                    .when(compact, |s| {
                        s.child(brand(19., cx.theme().foreground).mb_2())
                    })
                    .child(
                        row()
                            .justify_between()
                            .child(title(
                                if self.adding {
                                    "添加账号"
                                } else {
                                    "登录"
                                },
                                26.,
                                cx,
                            ))
                            .when(self.adding, |s| {
                                s.child(
                                    tool("cancel-add", "back", "返回当前账号")
                                        .debug_selector(|| "cancel-add".into())
                                        .disabled(self.busy)
                                        .on_click(
                                            cx.listener(|this, _, w, cx| this.cancel_add(w, cx)),
                                        ),
                                )
                            })
                            .when(self.has_accounts && !self.adding, |s| {
                                s.child(
                                    Button::new("saved-accounts")
                                        .ghost()
                                        .small()
                                        .label("切换账号")
                                        .disabled(self.busy)
                                        .on_click(
                                            cx.listener(|this, _, w, cx| {
                                                this.account_picker(w, cx)
                                            }),
                                        ),
                                )
                            }),
                    )
                    .child(label(
                        "使用已有的 Matrix 账号登录 Sable Plus",
                        14.,
                        cx.theme().muted_foreground,
                    )),
            )
            .child(
                self.field("服务器地址", &self.server, "server", 1, cx)
                    .child(label(hint, 13., cx.theme().muted_foreground)),
            )
            .child(self.field("账号", &self.user, "account", 2, cx))
            .child(password)
            .children(alert)
            .child(
                Button::new("login")
                    .primary()
                    .large()
                    .tab_index(5)
                    .w_full()
                    .h(px(46.))
                    .loading(self.busy)
                    .label(if self.busy {
                        "正在连接…"
                    } else {
                        "登录"
                    })
                    .on_click(cx.listener(|this, _, w, cx| this.login(w, cx))),
            )
            .when(compact, |s| {
                s.child(label(
                    "完整的 Matrix ID 示例为 @alice:example.org",
                    13.,
                    cx.theme().muted_foreground,
                ))
            })
    }

    pub fn render(&self, alert: Option<Div>, width: Pixels, cx: &mut Context<Desktop>) -> Div {
        let compact = width < px(830.);
        let card = div()
            .flex()
            .w_full()
            .max_w(px(if compact { 476. } else { 870. }))
            .flex_none()
            .rounded(px(22.))
            .shadow_lg()
            .bg(cx.theme().background)
            .border_1()
            .border_color(cx.theme().border)
            .overflow_hidden()
            .when(!compact, |s| s.child(illustration()))
            .child(self.render_form(alert, compact, cx));
        col().size_full().bg(cx.theme().muted).child(
            col()
                .id("sign-in-page")
                .on_action(|_: &gpui_component::input::Enter, _, cx| cx.stop_propagation())
                .size_full()
                .overflow_y_scroll()
                .child(
                    col()
                        .w_full()
                        .min_h(relative(1.))
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .p_5()
                        .child(card),
                ),
        )
    }
}

fn illustration() -> Div {
    col()
        .relative()
        .flex_none()
        .w(px(340.))
        .min_h(px(540.))
        .justify_between()
        .overflow_hidden()
        .bg(rgb(0x222146))
        .rounded_tl(px(21.))
        .rounded_bl(px(21.))
        .p_7()
        .child(
            artwork("evening.svg")
                .rounded_tl(px(21.))
                .rounded_bl(px(21.))
                .absolute()
                .inset_0()
                .size_full()
                .object_fit(ObjectFit::Fill),
        )
        .child(brand(22., white()))
        .child(
            col()
                .gap_1p5()
                .child(label("不知道服务器地址？", 16., white()).font_weight(FontWeight::SEMIBOLD))
                .child(
                    label(
                        "把服务器地址留空，在账号栏输入完整的 Matrix ID 即可自动查找。",
                        14.,
                        rgb(0xd9d6f4).into(),
                    )
                    .line_height(px(22.)),
                )
                .child(label("例如 @alice:example.org", 14., rgb(0xc7beff).into())),
        )
}

impl Desktop {
    fn login_form(&self) -> Option<&Login> {
        if let Screen::Login(form) = &self.screen {
            Some(form)
        } else {
            self.directory.adding.as_ref()
        }
    }

    fn login_form_mut(&mut self) -> Option<&mut Login> {
        if let Screen::Login(form) = &mut self.screen {
            Some(form)
        } else {
            self.directory.adding.as_mut()
        }
    }

    fn login(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = self.login_form_mut() else {
            return;
        };
        if form.busy {
            return;
        }
        let server = form.server.read(cx).value().trim().to_owned();
        let user = form.user.read(cx).value().trim().to_owned();
        let issue = if user.is_empty() {
            Some((&form.user, "请输入用户名、邮箱或完整的 Matrix ID"))
        } else if server.is_empty() && !user.starts_with('@') {
            Some((&form.server, "使用用户名或邮箱时，请填写服务器地址"))
        } else if form.password.read(cx).text().len() == 0 {
            Some((&form.password, "请输入账号密码"))
        } else {
            None
        };
        if let Some((input, reason)) = issue {
            input.update(cx, |s, cx| s.focus(window, cx));
            self.issue = Some(("login", reason.into()));
            cx.notify();
            return;
        }
        let password = form.password.read(cx).value().to_string();
        // Drop the old input and its undo history before sending credentials.
        form.password = Login::input(Field::Password, String::new(), window, cx);
        form.visible = false;
        form.busy = true;
        self.command(
            Command::Login {
                server,
                user,
                password,
            },
            window,
            cx,
        );
    }
}
