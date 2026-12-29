mod files;
use super::*;
use gpui_component::checkbox::Checkbox;
use sable_core::protocol::{
    KeyBackupDownloadState, KeyBackupDownloadView, RecoveryStateView, VerificationStateView,
};
use sable_plus_native::security::{Overview, Request, Response};
use std::collections::BTreeSet;
use tokio::sync::oneshot;

pub(super) async fn request(
    tx: Sender<Command>,
    account: String,
    request: Request,
) -> Result<Response, String> {
    let (reply, rx) = oneshot::channel();
    tx.try_send(Command::Security {
        account,
        request,
        reply,
    })
    .map_err(|_| "会话不可用，请重试".to_owned())?;
    rx.await.map_err(|_| "会话已结束，请重新登录".to_owned())?
}

impl Desktop {
    pub(super) fn confirm_logout(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(account) = &self.directory.current else {
            return;
        };
        let Screen::Chat(chat) = &mut self.screen else {
            return;
        };
        if chat.busy() || chat.forwarding.is_some() || w.has_active_dialog(cx) {
            return;
        }
        chat.checking_logout = true;
        let id = account.account_id.clone();
        let tx = self.tx.clone();
        cx.spawn_in(w, async move |view, cx| {
            let risk = match request(tx.clone(), id.clone(), Request::CheckLogout).await {
                Ok(Response::LogoutRisk(message)) => message,
                _ => Some("无法确认密钥备份情况，退出后可能无法恢复加密历史。"),
            };
            let _ = view.update_in(cx, |this, w, cx| {
                if !this.tx.same_channel(&tx) {
                    return;
                }
                let Screen::Chat(chat) = &mut this.screen else {
                    return;
                };
                chat.checking_logout = false;
                cx.notify();
                if !w.has_active_dialog(cx) && this.directory.adding.is_none() {
                    this.sign_out_warning(risk, w, cx);
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn sign_out_warning(&self, risk: Option<&'static str>, w: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = &self.directory.current else {
            return;
        };
        let note = format!("退出 {} 在本机的登录并清除该账号的草稿。", session.user_id);
        let view = cx.weak_entity();
        let channel = self.tx.clone();
        w.open_dialog(cx, move |d, _, cx| {
            let safety = view.clone();
            let confirm = view.clone();
            let owner = channel.clone();
            d.title("退出登录？").w(px(440.)).child(
                col()
                    .gap_3()
                    .debug_selector(|| "sign-out-warning".into())
                    .child(label(note.clone(), 14., cx.theme().foreground))
                    .when_some(risk, |s, warning| {
                        s.child(label(warning, 14., cx.theme().danger)).child(
                            Button::new("review-security")
                                .debug_selector(|| "review-security".into())
                                .label("检查设备与备份")
                                .on_click(move |_, w, cx| {
                                    w.close_dialog(cx);
                                    let _ = safety.update(cx, |this, cx| this.security(w, cx));
                                }),
                        )
                    })
                    .child(
                        row()
                            .justify_end()
                            .gap_2()
                            .child(
                                Button::new("cancel-logout")
                                    .debug_selector(|| "cancel-logout".into())
                                    .label("取消")
                                    .on_click(|_, w, cx| w.close_dialog(cx)),
                            )
                            .child(
                                Button::new("confirm-logout")
                                    .debug_selector(|| "confirm-logout".into())
                                    .danger()
                                    .label("退出登录")
                                    .on_click(move |_, w, cx| {
                                        w.close_dialog(cx);
                                        let _ = confirm.update(cx, |this, cx| {
                                            if !this.tx.same_channel(&owner) {
                                                return;
                                            }
                                            if let Screen::Chat(chat) = &mut this.screen
                                                && !chat.busy()
                                                && chat.forwarding.is_none()
                                            {
                                                chat.signing_out = true;
                                                this.command(Command::Logout, w, cx);
                                            }
                                        });
                                    }),
                            ),
                    ),
            )
        });
    }

    pub(super) fn security(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = &self.directory.current else {
            return;
        };
        if w.has_active_dialog(cx) {
            return;
        }
        let desktop = cx.weak_entity();
        let panel = cx.new(|cx| {
            let mut panel = Panel {
                desktop,
                account: session.account_id.clone(),
                room: match &self.screen {
                    Screen::Chat(chat) => chat
                        .selected
                        .as_ref()
                        .and_then(|active| {
                            chat.rooms
                                .iter()
                                .find(|r| r.id == active.id && r.encrypted == Some(true))
                        })
                        .map(|r| (r.id.clone(), r.name.clone())),
                    _ => None,
                },
                tx: self.tx.clone(),
                status: None,
                mode: Mode::Overview,
                busy: false,
                message: None,
                error: None,
                progress: None,
                selected: BTreeSet::new(),
            };
            panel.send(Request::Overview, w, cx);
            panel
        });
        self.security_panel = Some(panel.downgrade());
        w.open_dialog(cx, move |d, w, cx| {
            let locked = panel.read(cx).locked();
            d.title("设备与加密恢复")
                .w(px(512.).min(w.viewport_size().width - px(32.)))
                .keyboard(!locked)
                .close_button(!locked)
                .overlay_closable(!locked)
                .child(panel.clone())
        });
    }
}

enum Mode {
    Overview,
    File(files::Form),
    Rename(String, Entity<InputState>),
    Delete,
    Password(Entity<InputState>),
    Recover(Entity<InputState>),
    Enable,
    Key {
        value: String,
        revealed: bool,
        confirmed: bool,
    },
}
pub(super) struct Panel {
    desktop: WeakEntity<Desktop>,
    account: String,
    room: Option<(String, String)>,
    tx: Sender<Command>,
    status: Option<Box<Overview>>,
    mode: Mode,
    busy: bool,
    message: Option<String>,
    error: Option<String>,
    progress: Option<KeyBackupDownloadView>,
    selected: BTreeSet<String>,
}

impl Panel {
    fn locked(&self) -> bool {
        matches!(self.mode, Mode::Key { .. }) || (self.busy && !matches!(self.mode, Mode::Overview))
    }

    pub(super) fn progress(&mut self, progress: KeyBackupDownloadView, cx: &mut Context<Self>) {
        if progress.account_id == self.account {
            self.progress = Some(progress);
            cx.notify();
        }
    }

    fn password(hint: &'static str, w: &mut Window, cx: &mut Context<Self>) -> Entity<InputState> {
        let field = cx.new(|cx| InputState::new(w, cx).masked(true).placeholder(hint));
        field.update(cx, |s, cx| s.focus(w, cx));
        field
    }

    fn send(&mut self, action: Request, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        if !matches!(action, Request::Overview) {
            self.message = None;
        }
        self.error = None;
        let tx = self.tx.clone();
        let id = self.account.clone();
        cx.spawn_in(w, async move |view, cx| {
            let result = request(tx, id, action).await;
            let _ = view.update_in(cx, |this, w, cx| {
                this.busy = false;
                this.resolve(result, w, cx);
                cx.notify();
                w.refresh();
            });
        })
        .detach();
        cx.notify();
        w.refresh();
    }

    fn resolve(
        &mut self,
        result: Result<Response, String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let reply = match result {
            Ok(reply) => reply,
            Err(error) => {
                self.error = Some(error);
                return;
            }
        };
        match reply {
            Response::VerificationStarted(flow) => {
                w.close_dialog(cx);
                let _ = self
                    .desktop
                    .update(cx, |desktop, cx| desktop.open_verification(&flow, w, cx));
                return;
            }
            Response::VerificationSent => return,
            Response::Overview(overview) => {
                self.selected.retain(|id| {
                    overview
                        .devices
                        .iter()
                        .any(|d| !d.is_own && d.device_id.as_str() == id)
                });
                if let Ok(backup) = &overview.backup {
                    self.progress = backup.download.clone();
                }
                self.status = Some(overview);
                return;
            }
            Response::RecoveryKey(value) => {
                self.mode = Mode::Key {
                    value,
                    revealed: false,
                    confirmed: false,
                };
                return;
            }
            Response::Recovered => {
                self.message = Some("恢复方式已解锁，可下载备份中的密钥。".into())
            }
            Response::Download(report) => {
                self.progress = Some(report);
                self.message = Some("备份下载已结束".into());
            }
            Response::Renamed => self.message = Some("设备名称已更新".into()),
            Response::Revoke {
                remaining,
                challenge,
                account_page,
                error,
            } => {
                self.selected = remaining.into_iter().collect();
                self.error = error;
                if challenge {
                    self.mode = Mode::Password(Self::password("账号密码", w, cx));
                    return;
                }
                self.mode = Mode::Overview;
                if let Some(url) = account_page {
                    self.error =
                        Some("此账号需要到服务器的账号管理页面撤销设备，完成后请刷新。".into());
                    if let Some(url) =
                        super::rich::links::destination(&url).filter(|u| u.scheme() == "https")
                    {
                        super::rich::links::confirm(&url, w, cx);
                    }
                    return;
                }
                if self.error.is_some() {
                    return;
                }
                self.message = Some("所选设备已撤销".into());
            }
            Response::Exported => self.message = Some("密钥文件已加密保存".into()),
            Response::Imported { imported, total } => {
                self.message = Some(format!("读取 {total} 份密钥，新增 {imported} 份"))
            }
            Response::LogoutRisk(_) => return,
        }
        self.mode = Mode::Overview;
        self.send(Request::Overview, w, cx);
    }

    fn cancel(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.locked() {
            return;
        }
        self.mode = Mode::Overview;
        self.error = None;
        cx.notify();
    }
    fn cancel_button(&self, cx: &mut Context<Self>) -> Button {
        Button::new("cancel-security")
            .debug_selector(|| "cancel-security".into())
            .ghost()
            .disabled(self.busy)
            .label("取消")
            .on_click(cx.listener(Self::cancel))
    }
}

impl Panel {
    fn overview(&self, cx: &mut Context<Self>) -> Div {
        let t = cx.theme().colors;
        let mut root = col().w_full().gap_3().child(
            row()
                .justify_between()
                .child(title("加密与备份", 15., cx))
                .child(
                    tool("reload-security", "refresh", "刷新")
                        .small()
                        .loading(self.busy)
                        .on_click(
                            cx.listener(|this, _, w, cx| this.send(Request::Overview, w, cx)),
                        ),
                ),
        );
        let Some(status) = &self.status else {
            return root;
        };
        let verified = match status.encryption.verification {
            VerificationStateView::Verified => "已验证",
            VerificationStateView::Unverified => "未验证",
            VerificationStateView::Unknown => "验证状态未知",
        };
        let recovery = match status.encryption.recovery {
            RecoveryStateView::Enabled => "已设置恢复",
            RecoveryStateView::Disabled => "未设置恢复",
            RecoveryStateView::Incomplete => "缺少恢复密钥",
            RecoveryStateView::Unknown => "恢复状态未知",
        };
        let local = match &status.backup {
            Ok(b) => format!(
                "本机 {} 份密钥 · 已备份 {} · 云端 {}",
                b.local_keys,
                b.backed_up_keys,
                b.cloud_keys
                    .map_or_else(|| "未知".into(), |n| n.to_string())
            ),
            Err(msg) => format!("备份状态不可用 · {msg}"),
        };
        root = root.child(
            col()
                .p_3()
                .rounded_lg()
                .bg(t.muted)
                .gap_2()
                .child(label(
                    format!("本机{verified} · {recovery}"),
                    14.,
                    t.foreground,
                ))
                .child(label(local, 13., t.muted_foreground))
                .when_some(self.progress.as_ref(), |s, p| {
                    let state = match p.state {
                        KeyBackupDownloadState::Downloading => "正在下载",
                        KeyBackupDownloadState::Importing => "正在导入",
                        KeyBackupDownloadState::Complete => "已完成",
                        KeyBackupDownloadState::Failed => "下载失败",
                    };
                    s.child(
                        label(
                            format!(
                                "{state} · {}/{} · 导入 {} · 失败 {}",
                                p.processed,
                                p.total.map_or_else(|| "…".into(), |n| n.to_string()),
                                p.imported,
                                p.failed
                            ),
                            13.,
                            if p.failed > 0 || p.state == KeyBackupDownloadState::Failed {
                                t.danger
                            } else {
                                t.link
                            },
                        )
                        .debug_selector(|| {
                            if p.failed > 0 {
                                "backup-partial".into()
                            } else {
                                "backup-progress".into()
                            }
                        }),
                    )
                })
                .child(
                    row()
                        .gap_2()
                        .flex_wrap()
                        .when(
                            matches!(status.encryption.recovery, RecoveryStateView::Disabled),
                            |s| {
                                s.child(
                                    Button::new("enable-recovery")
                                        .debug_selector(|| "enable-recovery".into())
                                        .small()
                                        .label("设置恢复密钥")
                                        .disabled(self.busy)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.mode = Mode::Enable;
                                            cx.notify();
                                        })),
                                )
                            },
                        )
                        .child(
                            Button::new("unlock")
                                .debug_selector(|| "unlock".into())
                                .small()
                                .disabled(self.busy)
                                .label("输入密钥或口令")
                                .on_click(cx.listener(|this, _, w, cx| {
                                    this.mode =
                                        Mode::Recover(Self::password("恢复密钥或口令", w, cx));
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("download-keys")
                                .debug_selector(|| "download-keys".into())
                                .small()
                                .label("下载备份")
                                .disabled(
                                    self.busy
                                        || !status.backup.as_ref().is_ok_and(|b| b.can_restore),
                                )
                                .on_click(cx.listener(|this, _, w, cx| {
                                    this.send(Request::Download, w, cx)
                                })),
                        ),
                ),
        );
        root = root.child(self.file_controls(cx));
        let devices = status.devices.iter().enumerate().map(|(index, d)| {
            let id = d.device_id.to_string();
            let picked = id.clone();
            let verify = id.clone();
            let name = d.display_name.clone().unwrap_or_else(|| id.clone());
            let mut hint = if d.is_own {
                "当前设备".to_owned()
            } else {
                String::new()
            };
            if !hint.is_empty() {
                hint.push_str(" · ");
            }
            hint.push_str(if d.is_verified {
                "已验证"
            } else {
                "未验证"
            });
            if let Some(date) = d.last_seen_ts.and_then(timeline::time) {
                hint.push_str(&date.format(" · %m/%d %H:%M").to_string());
            }
            let detail = format!("{} · {}", id, hint);
            let tip = d
                .last_seen_ip
                .as_ref()
                .map_or_else(|| detail.clone(), |ip| format!("{detail}\n{ip}"));
            row()
                .w_full()
                .gap_2()
                .flex_none()
                .py_2()
                .border_b_1()
                .border_color(t.border)
                .when(d.is_own, |s| s.child(icon("lock", 16., t.link)))
                .when(!d.is_own, |s| {
                    s.child(
                        Checkbox::new(("pick-device", index))
                            .debug_selector(|| format!("pick-device-{index}"))
                            .checked(self.selected.contains(&id))
                            .disabled(self.busy)
                            .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                                if *checked {
                                    this.selected.insert(picked.clone());
                                } else {
                                    this.selected.remove(&picked);
                                }
                                cx.notify();
                            })),
                    )
                })
                .child(
                    col()
                        .id(("device-info", index))
                        .min_w_0()
                        .flex_1()
                        .gap_1()
                        .child(label(name.clone(), 14., t.foreground).truncate())
                        .child(label(detail, 12., t.muted_foreground).truncate())
                        .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx)),
                )
                .when(!d.is_own && d.has_keys && !d.is_verified, |s| {
                    s.child(
                        tool(("verify-device", index), "unlock", "验证这台设备")
                            .debug_selector(|| format!("verify-device-{index}"))
                            .small()
                            .disabled(self.busy)
                            .on_click(cx.listener(move |this, _, w, cx| {
                                this.send(Request::StartVerification(verify.clone()), w, cx)
                            })),
                    )
                })
                .child(
                    tool(("rename-device", index), "edit", "修改设备名称")
                        .debug_selector(|| format!("rename-device-{index}"))
                        .small()
                        .disabled(self.busy)
                        .on_click(cx.listener(move |this, _, w, cx| {
                            let field =
                                cx.new(|cx| InputState::new(w, cx).default_value(name.clone()));
                            field.update(cx, |s, cx| s.focus(w, cx));
                            this.mode = Mode::Rename(id.clone(), field);
                            cx.notify();
                        })),
                )
        });
        root.child(
            row()
                .justify_between()
                .child(title(
                    format!("登录设备 · {}", status.devices.len()),
                    15.,
                    cx,
                ))
                .when(!self.selected.is_empty(), |s| {
                    s.child(
                        Button::new("remove-devices")
                            .debug_selector(|| "remove-devices".into())
                            .danger()
                            .small()
                            .label(format!("撤销 {} 台设备", self.selected.len()))
                            .disabled(self.busy)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.mode = Mode::Delete;
                                cx.notify();
                            })),
                    )
                }),
        )
        .when(status.devices.is_empty(), |s| {
            s.child(label(
                "暂时无法读取设备列表，请刷新。",
                13.,
                t.muted_foreground,
            ))
        })
        .children(devices)
    }

    fn form(&self, cx: &mut Context<Self>) -> Div {
        let t = cx.theme().colors;
        let mut body = col().w_full().gap_3();
        let (prompt, button, field, destructive) = match &self.mode {
            Mode::Overview => return self.overview(cx),
            Mode::File(form) => return self.file_form(form, cx),
            Mode::Enable => (
                "启用恢复和加密密钥备份。下一步会显示恢复密钥，请将它保存在安全的位置。",
                "生成密钥",
                None,
                false,
            ),
            Mode::Recover(field) => (
                "使用此账号已有的恢复密钥或口令解锁加密历史。",
                "解锁",
                Some(field),
                false,
            ),
            Mode::Rename(_, field) => ("设备名称", "保存", Some(field), false),
            Mode::Delete | Mode::Password(_) => {
                body = body.child(label(
                    self.selected.iter().cloned().collect::<Vec<_>>().join("、"),
                    13.,
                    t.muted_foreground,
                ));
                if let Mode::Password(field) = &self.mode {
                    (
                        "服务器要求验证此账号的密码。",
                        "确认撤销",
                        Some(field),
                        true,
                    )
                } else {
                    (
                        "撤销这些设备的登录？未备份的密钥可能无法恢复。",
                        "确认撤销",
                        None,
                        true,
                    )
                }
            }
            Mode::Key {
                value,
                revealed,
                confirmed,
            } => {
                return body
                    .child(title("请保存恢复密钥", 16., cx))
                    .child(label(
                        "关闭后无法再次查看这串密钥。不要发送给任何人。",
                        14.,
                        t.danger,
                    ))
                    .child(
                        row()
                            .gap_2()
                            .p_3()
                            .rounded_lg()
                            .bg(t.muted)
                            .child(
                                label(
                                    if *revealed {
                                        value.clone()
                                    } else {
                                        "••••  ••••  ••••  ••••".into()
                                    },
                                    14.,
                                    t.foreground,
                                )
                                .flex_1()
                                .min_w_0(),
                            )
                            .child(
                                tool(
                                    "reveal-key",
                                    if *revealed { "hide" } else { "eye" },
                                    "显示或隐藏密钥",
                                )
                                .debug_selector(|| "reveal-key".into())
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        if let Mode::Key { revealed, .. } = &mut this.mode {
                                            *revealed = !*revealed;
                                            cx.notify();
                                        }
                                    },
                                )),
                            )
                            .when(*revealed, |s| {
                                s.child(tool("copy-key", "copy", "复制恢复密钥").on_click(
                                    cx.listener(|this, _, _, cx| {
                                        if let Mode::Key {
                                            value,
                                            revealed: true,
                                            ..
                                        } = &this.mode
                                        {
                                            cx.write_to_clipboard(ClipboardItem::new_string(
                                                value.clone(),
                                            ));
                                        }
                                    }),
                                ))
                            }),
                    )
                    .child(
                        Checkbox::new("saved-key")
                            .debug_selector(|| "saved-key".into())
                            .label("我已安全保存这串密钥")
                            .checked(*confirmed)
                            .disabled(!*revealed && !*confirmed)
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                if let Mode::Key { confirmed, .. } = &mut this.mode {
                                    *confirmed = *checked;
                                    cx.notify();
                                }
                            })),
                    )
                    .child(
                        Button::new("done-key")
                            .debug_selector(|| "done-key".into())
                            .primary()
                            .label("完成")
                            .disabled(!*confirmed)
                            .on_click(cx.listener(|this, _, w, cx| {
                                if matches!(
                                    this.mode,
                                    Mode::Key {
                                        confirmed: true,
                                        ..
                                    }
                                ) {
                                    this.mode = Mode::Overview;
                                    this.send(Request::Overview, w, cx);
                                }
                            })),
                    );
            }
        };
        body.child(label(prompt, 14., t.foreground))
            .when_some(field, |s, field| {
                s.child(Input::new(field).disabled(self.busy))
            })
            .child(
                row()
                    .justify_end()
                    .gap_2()
                    .child(self.cancel_button(cx))
                    .child(
                        Button::new("security-apply")
                            .debug_selector(|| "security-apply".into())
                            .label(button)
                            .when(destructive, |s| s.danger())
                            .when(!destructive, |s| s.primary())
                            .loading(self.busy)
                            .on_click(cx.listener(|this, _, w, cx| this.apply(w, cx))),
                    ),
            )
    }

    fn apply(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let action = match &self.mode {
            Mode::Enable => Request::Enable,
            Mode::File(form) => match form.request(cx) {
                Ok(action) => {
                    self.mode = Mode::File(files::Form::new(
                        form.file.clone(),
                        form.scope.clone(),
                        w,
                        cx,
                    ));
                    action
                }
                Err(error) => {
                    self.error = Some(error.into());
                    cx.notify();
                    return;
                }
            },
            Mode::Rename(device, field) => Request::Rename {
                device: device.clone(),
                name: field.read(cx).value().to_string(),
            },
            Mode::Recover(field) => {
                let key = field.read(cx).value().to_string();
                self.mode = Mode::Recover(Self::password("恢复密钥或口令", w, cx));
                Request::Recover(key)
            }
            Mode::Password(_) | Mode::Delete => {
                let password = if let Mode::Password(field) = &self.mode {
                    let value = field.read(cx).value().to_string();
                    self.mode = Mode::Password(Self::password("账号密码", w, cx));
                    Some(value)
                } else {
                    None
                };
                Request::Revoke {
                    devices: self.selected.iter().cloned().collect(),
                    password,
                }
            }
            _ => return,
        };
        self.send(action, w, cx);
    }
}

impl Render for Panel {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme().colors;
        col()
            .id("security-panel")
            .debug_selector(|| "security-panel".into())
            .w_full()
            .max_h(w.viewport_size().height * 0.66)
            .overflow_y_scroll()
            .gap_3()
            .on_action(|_: &gpui_component::input::Enter, _, cx| cx.stop_propagation())
            .when_some(self.error.as_ref(), |s, error| {
                s.child(label(error.clone(), 13., t.danger))
            })
            .when_some(self.message.as_ref(), |s, message| {
                s.child(label(message.clone(), 13., t.link))
            })
            .child(self.form(cx).flex_none())
    }
}
