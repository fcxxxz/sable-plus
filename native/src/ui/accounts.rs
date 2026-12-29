use super::draft::Draft;
use super::*;
use sable_core::protocol::SessionInfo;
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct Directory {
    pub current: Option<SessionInfo>,
    saved: Vec<SessionInfo>,
    // Drafts are private to a saved identity, including when two users have
    // joined the same room. Never retain a workspace or its subscriptions.
    drafts: HashMap<(String, String), HashMap<String, Draft>>,
    pub adding: Option<Login>,
    pub switching: bool,
}

fn identity(account: &SessionInfo) -> (String, String) {
    (account.account_id.clone(), account.user_id.to_string())
}

impl Directory {
    pub fn set_accounts(&mut self, accounts: Vec<SessionInfo>) {
        self.drafts
            .retain(|key, _| accounts.iter().any(|a| &identity(a) == key));
        self.saved = accounts;
    }

    fn is_current(&self, id: &str) -> bool {
        self.current.as_ref().is_some_and(|a| a.account_id == id)
    }
}

impl Desktop {
    pub(super) fn change_session(
        &mut self,
        current: Option<SessionInfo>,
        accounts: Vec<SessionInfo>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if w.has_active_dialog(cx) {
            w.close_all_dialogs(cx);
        }
        self.reading = None;
        self.typing = None;
        self.security_panel = None;
        self.issue = None;
        self.directory.adding = None;
        self.directory.switching = false;
        let previous_server = match &mut self.screen {
            Screen::Chat(chat) => {
                if let Some(old) = self.directory.current.as_ref() {
                    chat.save_draft(cx);
                    self.directory
                        .drafts
                        .insert(identity(old), std::mem::take(&mut chat.drafts));
                }
                chat.server.clone()
            }
            Screen::Login(form) => form.server.read(cx).value().to_string(),
            _ => String::new(),
        };
        let count = self.prefs.sharing.len();
        self.prefs
            .sharing
            .retain(|id, _| accounts.iter().any(|a| a.account_id == *id));
        if count != self.prefs.sharing.len() {
            self.save_preferences(w, cx);
        }
        self.directory.set_accounts(accounts);
        self.screen = if let Some(active) = &current {
            let mut chat =
                Workspace::new(active.user_id.to_string(), active.homeserver.clone(), w, cx);
            chat.drawer.share = self.prefs.panel_share;
            chat.members.show_mxid = self.prefs.show_mxid;
            if self.prefs.show_room_events {
                let _ = self.tx.try_send(Command::RoomEvents(true));
            }
            chat.drafts = self
                .directory
                .drafts
                .remove(&identity(active))
                .unwrap_or_default();
            Screen::Chat(Box::new(chat))
        } else {
            let mut form = Login::new(previous_server, w, cx);
            form.has_accounts = !self.directory.saved.is_empty();
            Screen::Login(form)
        };
        self.directory.current = current;
    }

    pub(super) fn cancel_add(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.directory.adding.as_ref().is_none_or(|form| form.busy) {
            return;
        }
        self.directory.adding = None;
        self.issue = None;
        if let Screen::Chat(chat) = &self.screen {
            if let Some(room) = &chat.selected {
                room.compose.update(cx, |s, cx| s.focus(w, cx));
            } else {
                chat.focus.focus(w);
            }
        }
        cx.notify();
    }

    fn start_add(&mut self, account: Option<&SessionInfo>, w: &mut Window, cx: &mut Context<Self>) {
        self.issue = None;
        let server = account.map_or_else(String::new, |a| a.homeserver.clone());
        let mut form = Login::new(server, w, cx);
        if let Some(account) = account {
            form.user.update(cx, |input, cx| {
                input.set_value(account.user_id.to_string(), w, cx)
            });
            form.password.update(cx, |input, cx| input.focus(w, cx));
        }
        if matches!(self.screen, Screen::Chat(_)) {
            form.adding = true;
            self.directory.adding = Some(form);
            self.reading = None;
        } else {
            form.has_accounts = !self.directory.saved.is_empty();
            self.screen = Screen::Login(form);
        }
        cx.notify();
    }

    pub(super) fn account_picker(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if w.has_active_dialog(cx)
            || self.directory.switching
            || self.directory.adding.is_some()
            || matches!(&self.screen,Screen::Chat(chat) if chat.busy()||chat.forwarding.is_some())
        {
            return;
        }
        let view = cx.entity();
        let picker = cx.new(|cx: &mut Context<Picker>| {
            cx.observe(&view, |_, _, cx| cx.notify()).detach();
            Picker(view.downgrade())
        });
        w.open_dialog(cx, move |dialog, _, _| {
            dialog.title("管理账号").w(px(460.)).child(picker.clone())
        });
        self.command(Command::Accounts, w, cx);
    }

    fn choose_account(&mut self, id: &str, w: &mut Window, cx: &mut Context<Self>) {
        if self.directory.switching {
            return;
        }
        let Some(next) = self
            .directory
            .saved
            .iter()
            .find(|a| a.account_id == id)
            .cloned()
        else {
            return;
        };
        w.close_dialog(cx);
        if self.directory.is_current(id) {
            return;
        }
        if next.needs_reauth {
            self.start_add(Some(&next), w, cx);
        } else {
            self.directory.switching = true;
            self.reading = None;
            self.command(Command::SwitchAccount(next.account_id), w, cx);
        }
    }

    fn confirm_remove(&mut self, id: &str, w: &mut Window, cx: &mut Context<Self>) {
        if self.directory.is_current(id) {
            return;
        }
        let Some(account) = self
            .directory
            .saved
            .iter()
            .find(|a| a.account_id == id)
            .cloned()
        else {
            return;
        };
        let desktop = cx.weak_entity();
        w.open_dialog(cx, move |dialog, _, _| {
            let target = account.clone();
            let view = desktop.clone();
            dialog
                .confirm()
                .title("移除本机账号？")
                .child(format!(
                    "将退出 {} 的设备 {} 并清除本机缓存和草稿。没有备份的加密历史可能无法恢复。",
                    target.user_id, target.device_id
                ))
                .button_props(
                    DialogButtonProps::default()
                        .cancel_text("取消")
                        .ok_text("移除账号")
                        .ok_variant(ButtonVariant::Danger),
                )
                .on_ok(move |_, w, cx| {
                    let _ = view.update(cx, |this, cx| {
                        if !this.directory.is_current(&target.account_id)
                            && this.directory.saved.iter().any(|a| {
                                identity(a) == identity(&target) && a.device_id == target.device_id
                            })
                        {
                            this.command(Command::RemoveAccount(target.account_id.clone()), w, cx);
                        }
                    });
                    true
                })
        });
    }
}

struct Picker(WeakEntity<Desktop>);
impl Render for Picker {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(view) = self.0.upgrade() else {
            return col();
        };
        let desktop = view.read(cx);
        let colors = cx.theme().colors;
        let rows = desktop
            .directory
            .saved
            .iter()
            .enumerate()
            .map(|(index, account)| {
                let user = account.user_id.to_string();
                let active = desktop.directory.is_current(&account.account_id);
                let id = account.account_id.clone();
                let remove = id.clone();
                let choose = self.0.clone();
                let forget = self.0.clone();
                let detail = format!(
                    "{} · {}",
                    account.homeserver.trim_end_matches('/'),
                    account.device_id
                );
                row()
                    .w_full()
                    .gap_1()
                    .flex_none()
                    .child(
                        row()
                            .id(("select-account", index))
                            .debug_selector(|| format!("switch-{}", account.account_id))
                            .flex_1()
                            .min_w_0()
                            .gap_2()
                            .p_2()
                            .rounded_lg()
                            .cursor_pointer()
                            .tab_index(0)
                            .when(active, |s| s.bg(colors.accent))
                            .hover(move |s| s.bg(colors.list_hover))
                            .focus(move |s| s.bg(colors.accent))
                            .child(avatar(&user, &user, 34., cx))
                            .child(
                                col()
                                    .flex_1()
                                    .min_w_0()
                                    .gap_1()
                                    .child(title(user, 14., cx).truncate())
                                    .child(
                                        label(detail.clone(), 12., colors.muted_foreground)
                                            .truncate(),
                                    ),
                            )
                            .when(active, |s| {
                                s.child(icon("icons/check.svg", 16., colors.link))
                            })
                            .when(account.needs_reauth, |s| {
                                s.child(label("重新登录", 12., colors.danger))
                            })
                            .tooltip(move |w, cx| Tooltip::new(detail.clone()).build(w, cx))
                            .on_click(move |_, w, cx| {
                                let _ =
                                    choose.update(cx, |this, cx| this.choose_account(&id, w, cx));
                            }),
                    )
                    .when(!active, |s| {
                        s.child(
                            tool(("remove-account", index), "trash", "移除账号")
                                .small()
                                .on_click(move |_, w, cx| {
                                    let _ = forget
                                        .update(cx, |this, cx| this.confirm_remove(&remove, w, cx));
                                }),
                        )
                    })
            });
        let add = self.0.clone();
        col()
            .gap_3()
            .child(
                col()
                    .id("account-list")
                    .overflow_y_scroll()
                    .max_h(w.viewport_size().height * 0.52)
                    .gap_1()
                    .children(rows),
            )
            .when_some(
                desktop.issue.as_ref().filter(|(a, _)| *a == "accounts"),
                |s, (_, msg)| s.child(label(msg.clone(), 13., colors.danger)),
            )
            .child(
                Button::new("add-account")
                    .debug_selector(|| "add-account".into())
                    .primary()
                    .w_full()
                    .label("添加账号")
                    .on_click(move |_, w, cx| {
                        w.close_dialog(cx);
                        let _ = add.update(cx, |this, cx| this.start_add(None, w, cx));
                    }),
            )
    }
}
