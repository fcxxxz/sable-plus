use super::*;
use sable_core::protocol::{QrCodeView, VerificationView as State};
use sable_plus_native::{
    security::Request,
    verification::{Action, valid_code},
};
use std::time::Duration;

pub(super) struct Flow {
    owner: WeakEntity<Desktop>,
    tx: Sender<Command>,
    account: String,
    user: String,
    id: String,
    revision: u64,
    state: State,
    busy: bool,
    error: Option<String>,
}

impl Desktop {
    pub(super) fn verification_event(
        &mut self,
        id: String,
        revision: u64,
        state: State,
        cx: &mut Context<Self>,
    ) {
        let Some(account) = self.directory.current.as_ref() else {
            return;
        };
        let Screen::Chat(chat) = &mut self.screen else {
            return;
        };
        if let Some(entity) = chat.verifications.iter().find(|v| v.read(cx).id == id) {
            entity.update(cx, |flow, cx| {
                if flow.finished() || revision <= flow.revision {
                    return;
                }
                flow.revision = revision;
                flow.state = state;
                flow.busy = false;
                flow.error = None;
                cx.notify();
            });
        } else if matches!(state, State::Requested { is_self: true, .. }) {
            chat.verifications.retain(|v| !v.read(cx).finished());
            let owner = cx.weak_entity();
            let flow = cx.new(|cx: &mut Context<Flow>| {
                let deadline = cx.background_executor().timer(Duration::from_secs(600));
                cx.spawn(async move |v, cx| {
                    deadline.await;
                    let _ = v.update(cx, |this, cx| {
                        if !this.finished() {
                            this.state = State::Cancelled {
                                reason: "验证已超时".into(),
                            };
                            this.busy = false;
                            cx.notify();
                            let _ = this.owner.update(cx, |_, cx| cx.notify());
                        }
                    });
                })
                .detach();
                Flow {
                    owner,
                    tx: self.tx.clone(),
                    account: account.account_id.clone(),
                    user: chat.user.clone(),
                    id,
                    revision,
                    state,
                    busy: false,
                    error: None,
                }
            });
            chat.verifications.push(flow);
        }
        cx.notify();
    }

    pub(super) fn open_verification(&self, id: &str, w: &mut Window, cx: &mut Context<Self>) {
        let Screen::Chat(chat) = &self.screen else {
            return;
        };
        if w.has_active_dialog(cx) {
            return;
        }
        let Some(view) = chat
            .verifications
            .iter()
            .find(|v| v.read(cx).id == id)
            .cloned()
        else {
            return;
        };
        w.open_dialog(cx, move |d, w, _| {
            d.title("验证设备")
                .w(px(505.).min(w.viewport_size().width - px(32.)))
                .child(view.clone())
        });
    }
}

impl Workspace {
    pub(super) fn verification_banner(&self, cx: &mut Context<Desktop>) -> Option<Div> {
        let entity = self
            .verifications
            .iter()
            .find(|v| !v.read(cx).finished())
            .or_else(|| self.verifications.last())?;
        let flow = entity.read(cx);
        let id = flow.id.clone();
        let t = cx.theme().colors;
        let text = match flow.state {
            State::Cancelled { .. } => "验证已取消或失效",
            State::Done => "设备验证已完成",
            State::Requested {
                initiated_by_us: false,
                ..
            } => "另一台设备请求验证",
            _ => "正在验证设备",
        };
        Some(
            row()
                .px_4()
                .py_2()
                .flex_none()
                .gap_2()
                .bg(t.accent)
                .child(icon("lock", 16., t.accent_foreground))
                .child(label(text, 14., t.accent_foreground).flex_1())
                .child(
                    Button::new("verify-banner")
                        .debug_selector(|| "verify-banner".into())
                        .small()
                        .label("查看")
                        .on_click(
                            cx.listener(move |this, _, w, cx| this.open_verification(&id, w, cx)),
                        ),
                ),
        )
    }
}

impl Flow {
    fn finished(&self) -> bool {
        matches!(self.state, State::Cancelled { .. } | State::Done)
    }

    fn act(&mut self, revision: u64, action: Action, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.revision != revision || !action.allowed(&self.state) {
            return;
        }
        let tx = self.tx.clone();
        let account = self.account.clone();
        let request = Request::Verify {
            flow: self.id.clone(),
            revision,
            action,
        };
        self.busy = true;
        self.error = None;
        cx.spawn_in(w, async move |view, cx| {
            let result = security::request(tx, account, request).await;
            let _ = view.update(cx, |this, cx| {
                if this.revision == revision && !this.finished() {
                    this.busy = false;
                    this.error = result.err();
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn scan(&self, w: &mut Window, cx: &mut Context<Self>) {
        let revision = self.revision;
        let chosen = super::files::choose(cx, "选择另一台设备上的验证二维码");
        cx.spawn_in(w, async move |view, cx| {
            if let Some(Some(file)) = chosen.await {
                let _ = view.update_in(cx, |this, w, cx| {
                    this.act(revision, Action::Scan(file), w, cx)
                });
            }
        })
        .detach();
    }
}

fn qr_image(qr: QrCodeView) -> impl IntoElement {
    let width = qr.width as usize;
    let block = px((260. / (width + 8) as f32).floor().max(1.));
    let size = block * ((width + 8) as f32);
    canvas(
        |_, _, _| (),
        move |bounds, _, w, _| {
            w.paint_quad(fill(bounds, white()));
            for (y, line) in qr.modules.as_bytes().chunks_exact(width).enumerate() {
                for (x, &value) in line.iter().enumerate() {
                    if value == b'1' {
                        let origin = bounds.origin
                            + point(block * ((x + 4) as f32), block * ((y + 4) as f32));
                        w.paint_quad(fill(Bounds::new(origin, gpui::size(block, block)), black()));
                    }
                }
            }
        },
    )
    .size(size)
    .flex_none()
}

impl Render for Flow {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme().colors;
        let revision = self.revision;
        let button = |name: &'static str, text: &'static str, action: fn() -> Action| {
            Button::new(name)
                .debug_selector(|| name.into())
                .label(text)
                .disabled(self.busy)
                .on_click(cx.listener(move |this, _, w, cx| this.act(revision, action(), w, cx)))
        };
        let mut body = col()
            .gap_3()
            .w_full()
            .flex_none()
            .child(title(self.user.clone(), 14., cx));
        let mut actions = row().flex_wrap().gap_2().justify_end();
        if !self.finished() {
            actions =
                actions.child(button("verification-cancel", "取消验证", || Action::Cancel).ghost());
        } else {
            let owner = self.owner.clone();
            let key = self.id.clone();
            actions = actions.child(
                Button::new("verification-close")
                    .debug_selector(|| "verification-close".into())
                    .label("关闭")
                    .on_click(move |_, w, cx| {
                        w.close_dialog(cx);
                        let _ = owner.update(cx, |this, cx| {
                            if let Screen::Chat(chat) = &mut this.screen {
                                chat.verifications.retain(|v| v.read(cx).id != key);
                            }
                            cx.notify();
                        });
                    }),
            );
        }
        let prompt = match &self.state {
            State::Requested {
                initiated_by_us: false,
                ..
            } => {
                actions = actions
                    .child(button("verification-accept", "接受", || Action::Accept).primary());
                "只有在你刚刚从自己的另一台设备发起验证时才接受。"
            }
            State::Requested { .. } => "请在另一台设备上接受验证请求。",
            State::Waiting => "正在与另一台设备建立验证连接…",
            State::Choose {
                qr,
                can_scan,
                can_compare,
            } => {
                if let Some(code) = qr.as_ref().filter(|q| valid_code(q)) {
                    body = body.child(row().justify_center().child(qr_image(code.clone())));
                }
                if *can_scan {
                    actions = actions.child(
                        Button::new("verification-scan")
                            .debug_selector(|| "verification-scan".into())
                            .label("读取二维码图片")
                            .disabled(self.busy)
                            .on_click(cx.listener(|this, _, w, cx| this.scan(w, cx))),
                    );
                }
                if *can_compare {
                    actions = actions.child(
                        button("verification-sas", "比对表情", || {
                            Action::StartComparison
                        })
                        .primary(),
                    );
                }
                "使用自己的另一台设备扫码，或在两端比对表情。"
            }
            State::Compare { emojis, decimals } => {
                let codes = format!(
                    "{:04}    {:04}    {:04}",
                    decimals.0, decimals.1, decimals.2
                );
                body = body
                    .child(
                        row().justify_center().flex_wrap().gap_3().children(
                            emojis
                                .iter()
                                .map(|e| label(e.symbol.clone(), 28., t.foreground)),
                        ),
                    )
                    .child(row().justify_center().child(title(codes, 19., cx)));
                actions = actions
                    .child(button("verification-mismatch", "不一致", || Action::Mismatch).danger())
                    .child(button("verification-match", "完全一致", || Action::Confirm).primary());
                "按顺序核对两台设备上的全部表情或三组数字。"
            }
            State::Scanned => {
                actions = actions.child(
                    button("verification-qr-confirm", "确认扫码", || {
                        Action::Confirm
                    })
                    .primary(),
                );
                "请确认刚才是你自己的另一台设备扫描了此二维码。"
            }
            State::Reciprocated => "请在显示二维码的设备上确认。",
            State::Confirmed => "已在本机确认，等待另一台设备完成验证。",
            State::Done => "设备已通过验证。",
            State::Cancelled { .. } => "验证已取消或失效。请从设备列表重新发起。",
        };
        col()
            .w_full()
            .gap_3()
            .child(label(prompt, 14., t.foreground))
            .child(
                div()
                    .id("verify-body")
                    .max_h(w.viewport_size().height * 0.45)
                    .overflow_y_scroll()
                    .child(body),
            )
            .when_some(self.error.clone(), |s, message| {
                s.child(label(message, 13., t.danger))
            })
            .child(actions)
    }
}

#[cfg(all(test, feature = "ui-tests"))]
impl Flow {
    pub(super) fn cancelled(&self) -> bool {
        matches!(self.state, State::Cancelled { .. })
    }
}
