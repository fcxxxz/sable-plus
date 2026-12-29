use super::*;
use gpui_component::switch::Switch;
use sable_plus_native::preferences::Preferences;

impl Desktop {
    pub(super) fn restore_preferences(&mut self, prefs: Preferences) {
        self.prefs = prefs;
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        if let Err(error) = self.hotkey.enable(self.prefs.window_hotkey) {
            self.hotkey_error = Some(error);
        }
    }

    pub(super) fn save_preferences(&self, window: &mut Window, cx: &mut App) {
        #[cfg(not(test))]
        let saved = self.prefs.save();
        #[cfg(test)]
        let saved = self.prefs.write(self.test_profile.path());
        if saved.is_err() {
            window.push_notification(
                gpui_component::notification::Notification::error(
                    "无法保存桌面偏好，本次更改仅在退出前有效。",
                ),
                cx,
            );
        }
    }

    pub(super) fn set_ids(&mut self, enabled: bool, w: &mut Window, cx: &mut Context<Self>) {
        self.prefs.show_mxid = enabled;
        if let Screen::Chat(chat) = &mut self.screen {
            chat.members.show_mxid = enabled;
        }
        self.save_preferences(w, cx);
        cx.notify();
    }

    pub(super) fn set_share(&mut self, fraction: f32, w: &mut Window, cx: &mut Context<Self>) {
        self.prefs.panel_share = fraction;
        if let Screen::Chat(chat) = &mut self.screen {
            chat.drawer.share = fraction;
        }
        self.save_preferences(w, cx);
        cx.notify();
    }

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    fn shortcut_row(&self, cx: &App, view: WeakEntity<Desktop>) -> Div {
        let t = cx.theme().colors;
        let enabled = self.hotkey.enabled();
        let requested = self.prefs.window_hotkey;
        let toggle_view = view.clone();
        col()
            .gap_2()
            .child(
                row()
                    .gap_2()
                    .child(label("全局唤起或隐藏窗口", 14., t.foreground).flex_1())
                    .child(
                        label(hotkey::NAME, 13., t.muted_foreground)
                            .rounded_md()
                            .bg(t.muted)
                            .px_2()
                            .py_1(),
                    )
                    .child(Switch::new("window-shortcut").checked(requested).on_click(
                        move |value, w, cx| {
                            let _ =
                                toggle_view.update(cx, |this, cx| this.set_shortcut(*value, w, cx));
                        },
                    )),
            )
            .when_some(self.hotkey_error, |s, message| {
                s.child(
                    row()
                        .gap_2()
                        .child(label(message, 13., t.danger).flex_1().min_w_0())
                        .when(requested && !enabled, |s| {
                            s.child(
                                Button::new("retry-shortcut")
                                    .small()
                                    .label("重试")
                                    .on_click(move |_, w, cx| {
                                        let _ = view
                                            .update(cx, |this, cx| this.set_shortcut(true, w, cx));
                                    }),
                            )
                        }),
                )
            })
    }

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    fn set_shortcut(&mut self, enabled: bool, w: &mut Window, cx: &mut Context<Self>) {
        self.hotkey_error = self.hotkey.enable(enabled).err();
        if self.hotkey_error.is_none() {
            self.prefs.window_hotkey = enabled;
            self.save_preferences(w, cx);
        }
        cx.notify();
        w.refresh();
    }

    pub(super) fn settings(&self, window: &mut Window, cx: &mut Context<Self>) {
        if window.has_active_dialog(cx) {
            return;
        }
        // Desktop builds the dialog layer from inside its render callback.
        // Render the panel as a separate entity so it can read live settings
        // only after the outer Desktop borrow has been released.
        let desktop = cx.entity();
        let panel = cx.new(|cx: &mut Context<SettingsPanel>| {
            cx.observe(&desktop, |_, _, cx| cx.notify()).detach();
            SettingsPanel(desktop.downgrade())
        });
        window.open_dialog(cx, move |dialog, w, _| {
            dialog.title("桌面设置").w(px(440.)).child(
                col()
                    .id("settings-scroll")
                    .max_h(w.viewport_size().height * 0.64)
                    .overflow_y_scroll()
                    .child(div().flex_none().w_full().child(panel.clone())),
            )
        });
    }
}

struct SettingsPanel(WeakEntity<Desktop>);

impl Render for SettingsPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let desktop = &self.0;
        let Some(view) = desktop.upgrade() else {
            return col();
        };
        let this = view.read(cx);
        let ids = desktop.clone();
        let events = desktop.clone();
        let reset = desktop.clone();
        let security = desktop.clone();
        let prefs = &this.prefs;
        let t = cx.theme().colors;
        let content = col().debug_selector(|| "desktop-panel".into()).gap_4();
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        let content = content.child(this.shortcut_row(cx, desktop.clone()));
        content
            .children(this.sharing_controls(cx, desktop.clone()))
            .child(
                Button::new("security")
                    .debug_selector(|| "security".into())
                    .w_full()
                    .icon(Icon::default().path("lock"))
                    .label("设备与加密恢复")
                    .on_click(move |_, w, cx| {
                        w.close_dialog(cx);
                        let _ = security.update(cx, |this, cx| this.security(w, cx));
                    }),
            )
            .child(
                row()
                    .debug_selector(|| "mxid-setting".into())
                    .child(label("在成员列表中显示 Matrix ID", 14., t.foreground).flex_1())
                    .child(Switch::new("show-mxid").checked(prefs.show_mxid).on_click(
                        move |value, w, cx| {
                            let _ = ids.update(cx, |this, cx| this.set_ids(*value, w, cx));
                            w.refresh();
                        },
                    )),
            )
            .child(
                row()
                    .debug_selector(|| "show-room-events".into())
                    .child(label("合并显示入退群和房间变更", 14., t.foreground).flex_1())
                    .child(
                        Switch::new("show-events")
                            .checked(prefs.show_room_events)
                            .on_click(move |checked, w, cx| {
                                let _ = events.update(cx, |this, cx| {
                                    this.prefs.show_room_events = *checked;
                                    this.save_preferences(w, cx);
                                    this.command(Command::RoomEvents(*checked), w, cx);
                                });
                            }),
                    ),
            )
            .child(
                row()
                    .gap_2()
                    .child(label("侧面板宽度", 14., t.foreground).flex_1())
                    .child(label(
                        format!("{:.0}%", prefs.panel_share * 100.),
                        13.,
                        t.muted_foreground,
                    ))
                    .child(
                        Button::new("panel-default")
                            .small()
                            .label("恢复默认")
                            .on_click(move |_, w, cx| {
                                let _ = reset.update(cx, |this, cx| {
                                    this.set_share(Preferences::default().panel_share, w, cx)
                                });
                                w.refresh();
                            }),
                    ),
            )
            .child(
                row()
                    .gap_2()
                    .border_t_1()
                    .border_color(t.border)
                    .pt_3()
                    .child(label("Sable Plus Native", 13., t.muted_foreground).flex_1())
                    .child(label(env!("CARGO_PKG_VERSION"), 13., t.muted_foreground))
                    .child(
                        tool("copy-version", "copy", "复制版本")
                            .small()
                            .on_click(|_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    env!("CARGO_PKG_VERSION").into(),
                                ))
                            }),
                    )
                    .child(tool("source-code", "link", "查看源代码").small().on_click(
                        |_, _, cx| {
                            cx.open_url("https://github.com/fcxxxz/sable-plus/tree/native/gpui")
                        },
                    )),
            )
    }
}
