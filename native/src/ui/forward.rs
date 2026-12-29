use super::*;
use gpui_component::{checkbox::Checkbox, notification::Notification, switch::Switch};
use sable_plus_native::bridge::{ForwardConfirmation, ForwardReport, ForwardRequest};
use std::{collections::HashSet, ops::Range};

struct ForwardDialog {
    desktop: WeakEntity<Desktop>,
    account: String,
    editor: EntityId,
    request: ForwardRequest,
    query: Entity<InputState>,
    scroll: UniformListScrollHandle,
}

struct Review<'a> {
    rooms: &'a [Room],
    messages: Vec<&'a Line>,
    metadata_locked: bool,
    risk: Option<ForwardConfirmation>,
    can_send: bool,
}

impl Desktop {
    pub(super) fn show_forward(
        &mut self,
        events: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Screen::Chat(chat) = &self.screen else {
            return;
        };
        let Some(active) = &chat.selected else { return };
        if chat.busy()
            || chat.forwarding.is_some()
            || chat.locked
            || active.unavailable
            || events.is_empty()
            || window.has_active_dialog(cx)
        {
            return;
        }
        let revisions = active
            .lines
            .iter()
            .filter_map(|line| {
                let event = line.event.as_ref()?;
                if !events.contains(event) {
                    return None;
                }
                Some((event.clone(), line.revision.clone()?))
            })
            .collect();
        let desktop = cx.entity();
        let query = cx.new(|cx| {
            InputState::new(window, cx).placeholder("搜索房间名称、别名、房间 ID 或私聊对象")
        });
        let dialog = cx.new(|cx: &mut Context<ForwardDialog>| {
            cx.subscribe(&query, |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.scroll.scroll_to_item_strict(0, ScrollStrategy::Top);
                    cx.notify();
                }
            })
            .detach();
            // Changing the room list can invalidate consent even when the search
            // and selected IDs stay unchanged. Never restore an old confirmation.
            cx.observe(&desktop, |this, desktop, cx| {
                if this.request.confirmation.is_some()
                    && !this
                        .review(desktop.read(cx))
                        .is_some_and(|review| review.can_send)
                {
                    this.request.confirmation = None;
                }
                cx.notify();
            })
            .detach();
            ForwardDialog {
                desktop: desktop.downgrade(),
                account: chat.user.clone(),
                editor: active.compose.entity_id(),
                request: ForwardRequest {
                    room: active.id.clone(),
                    events,
                    revisions,
                    targets: Vec::new(),
                    include_metadata: true,
                    confirmation: None,
                },
                query: query.clone(),
                scroll: UniformListScrollHandle::new(),
            }
        });
        window.open_dialog(cx, move |frame, window, _| {
            let size = window.viewport_size();
            frame
                .close_button(false)
                .p_4()
                .w(px(480.).min(size.width - px(40.)))
                .margin_top(((size.height - px(600.)) / 2.).max(px(0.)))
                .max_h(size.height - px(48.))
                .child(dialog.clone())
        });
        // A popup menu can restore its previous focus after running this action.
        let query = query.downgrade();
        window.on_next_frame(move |window, cx| {
            if window.has_active_dialog(cx) {
                let _ = query.update(cx, |input, cx| input.focus(window, cx));
            }
        });
    }

    pub(super) fn forward_result(
        &mut self,
        result: Result<ForwardReport, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Screen::Chat(chat) = &mut self.screen else {
            return;
        };
        let Some(editor) = chat.forwarding.take() else {
            return;
        };
        let report = match result {
            Ok(report) => report,
            Err(message) => {
                self.issue = Some(("forward", message));
                return;
            }
        };
        if report.sent > 0
            && let Some(active) = chat
                .selected
                .as_mut()
                .filter(|active| active.id == report.room && active.compose.entity_id() == editor)
        {
            active.selection.clear();
        }
        if report.failures.is_empty() {
            window.push_notification(Notification::success("转发成功"), cx);
            return;
        }

        // Do not resend a whole batch on partial failure. Identify each failed
        // event/room pair so the user can retry exactly what was missed.
        let summary = format!(
            "转发成功 {} 次，失败 {} 次",
            report.sent,
            report.failures.len()
        );
        let failures: Vec<_> = report
            .failures
            .into_iter()
            .map(|failure| {
                let target = chat
                    .rooms
                    .iter()
                    .find(|r| r.id == failure.target)
                    .map_or_else(
                        || failure.target.clone(),
                        |r| format!("{} · {}", r.name, r.id),
                    );
                let preview = chat
                    .selected
                    .as_ref()
                    .filter(|active| active.id == report.room)
                    .and_then(|active| {
                        active
                            .lines
                            .iter()
                            .find(|line| line.event.as_ref() == Some(&failure.event))
                    })
                    .map(|line| format!("{} · {}", line.name, actions::excerpt(&line.body)))
                    .unwrap_or_else(|| failure.event.clone());
                (target, preview, failure.event, failure.message)
            })
            .collect();
        window.open_dialog(cx, move |dialog, window, cx| {
            let t = cx.theme().colors;
            dialog
                .alert()
                .title(summary.clone())
                .button_props(DialogButtonProps::default().ok_text("知道了"))
                .child(
                    col()
                        .gap_2()
                        .child(label(
                            "以下消息未能转发，请只重试失败的消息和会话。",
                            13.,
                            t.muted_foreground,
                        ))
                        .child(
                            col()
                                .id("forward-errors")
                                .overflow_y_scroll()
                                .max_h(window.viewport_size().height * 0.45)
                                .children(failures.iter().enumerate().map(
                                    |(index, (target, preview, event, message))| {
                                        let event = event.clone();
                                        col()
                                            .id(("forward-error", index))
                                            .flex_none()
                                            .tooltip(move |w, cx| {
                                                Tooltip::new(event.clone()).build(w, cx)
                                            })
                                            .gap_1()
                                            .py_2()
                                            .border_t_1()
                                            .border_color(t.border)
                                            .child(title(target.clone(), 13., cx))
                                            .child(
                                                label(preview.clone(), 13., t.muted_foreground)
                                                    .truncate(),
                                            )
                                            .child(label(message.clone(), 13., t.foreground))
                                    },
                                )),
                        ),
                )
        });
    }
}

// Show the matching alias or DM participant, including non-primary targets.
fn target_note<'a>(room: &'a Room, needle: &str) -> Option<&'a str> {
    let mut addresses = room
        .alias
        .iter()
        .chain(&room.direct_targets)
        .chain([&room.id]);
    if needle.is_empty() || room.name.to_lowercase().contains(needle) {
        addresses.next().map(String::as_str)
    } else {
        addresses
            .find(|value| value.to_lowercase().contains(needle))
            .map(String::as_str)
    }
}

fn toggle_target(request: &mut ForwardRequest, id: &str) {
    if let Some(index) = request.targets.iter().position(|selected| selected == id) {
        request.targets.remove(index);
    } else {
        request.targets.push(id.to_owned());
    }
    request.confirmation = None;
}

impl ForwardDialog {
    fn review<'a>(&self, desktop: &'a Desktop) -> Option<Review<'a>> {
        let Screen::Chat(chat) = &desktop.screen else {
            return None;
        };
        let active = chat.selected.as_ref()?;
        let request = &self.request;
        if chat.user != self.account
            || active.id != request.room
            || active.compose.entity_id() != self.editor
            || !chat.rooms.iter().any(|room| room.id == active.id)
        {
            return None;
        }
        let mut events: HashSet<_> = request.events.iter().collect();
        let messages: Vec<_> = active
            .lines
            .iter()
            .filter(|line| line.event.as_ref().is_some_and(|id| events.remove(id)))
            .collect();
        let metadata_locked = messages.iter().any(|line| line.forwarded);
        if messages.len() != request.events.len()
            || messages.iter().any(|m| {
                m.event.as_ref().and_then(|id| request.revisions.get(id)) != m.revision.as_ref()
            })
            || messages
                .iter()
                .any(|line| !menu::Operation::Forward.allowed(line, chat, active))
            || (metadata_locked && !request.include_metadata)
        {
            return None;
        }
        let required = request.required_confirmation(&chat.rooms);
        let can_send = !request.targets.is_empty()
            && required
                .as_ref()
                .is_ok_and(|key| key == &request.confirmation);
        Some(Review {
            rooms: &chat.rooms,
            messages,
            metadata_locked,
            risk: required.ok().flatten(),
            can_send,
        })
    }

    fn submit(&self, window: &mut Window, cx: &mut Context<Self>) {
        let _ = self.desktop.update(cx, |desktop, cx| {
            if !self.review(desktop).is_some_and(|review| review.can_send) {
                return;
            }
            let Screen::Chat(chat) = &mut desktop.screen else {
                return;
            };
            chat.forwarding = Some(self.editor);
            window.close_dialog(cx);
            desktop.command(Command::Forward(self.request.clone()), window, cx);
        });
    }

    fn toggle(&mut self, id: &str, cx: &mut Context<Self>) {
        toggle_target(&mut self.request, id);
        cx.notify();
    }

    fn target(&self, index: usize, room: &Room, note: &str, cx: &Context<Self>) -> Div {
        let t = cx.theme().colors;
        let id = room.id.clone();
        let selected = self.request.targets.contains(&id);
        let details = format!("{}\n{}", room.name, id);
        let (glyph, protection) = match room.encrypted {
            Some(true) => ("lock", "已加密"),
            Some(false) => ("unlock", "未加密"),
            None => ("error", "加密状态未知"),
        };
        div().w_full().h(px(52.)).py_0p5().child(
            Checkbox::new(("forward-room", index))
                .debug_selector(|| format!("recipient-{index}"))
                .w_full()
                .h_full()
                .items_center()
                .gap_2p5()
                .px_2()
                .rounded_lg()
                .cursor_pointer()
                .checked(selected)
                .when(selected, |s| s.bg(t.accent))
                .hover(move |s| s.bg(if selected { t.accent } else { t.list_hover }))
                .child(
                    row()
                        .w_full()
                        .gap_2p5()
                        .child(avatar(&room.name, &id, 32., cx))
                        .child(
                            col()
                                .flex_1()
                                .min_w_0()
                                .child(title(room.name.clone(), 14., cx).truncate())
                                .child(label(note.to_owned(), 12., t.muted_foreground).truncate()),
                        )
                        .child(icon(glyph, 14., t.muted_foreground)),
                )
                .tooltip(move |w, cx| Tooltip::new(format!("{details}\n{protection}")).build(w, cx))
                .on_click(cx.listener(move |this, _, _, cx| this.toggle(&id, cx))),
        )
    }

    fn targets(&self, rooms: &[Room], height: Pixels, cx: &Context<Self>) -> Div {
        let needle = self.query.read(cx).value().trim().to_lowercase();
        let visible: Vec<_> = rooms
            .iter()
            .enumerate()
            .filter(|(_, room)| target_note(room, &needle).is_some())
            .map(|(i, _)| i)
            .collect();
        let container = col().h(height).w_full().flex_none();
        if visible.is_empty() {
            return container
                .items_center()
                .justify_center()
                .gap_2()
                .child(icon("search", 20., cx.theme().muted_foreground))
                .child(label("没有匹配的会话", 14., cx.theme().muted_foreground));
        }
        container.child(
            uniform_list(
                "forward-rooms",
                visible.len(),
                cx.processor(move |this, range: Range<usize>, _, cx| {
                    let Some(desktop) = this.desktop.upgrade() else {
                        return Vec::new();
                    };
                    let Screen::Chat(chat) = &desktop.read(cx).screen else {
                        return Vec::new();
                    };
                    range
                        .filter_map(|index| {
                            let i = *visible.get(index)?;
                            let room = chat.rooms.get(i)?;
                            Some(this.target(i, room, target_note(room, &needle)?, cx))
                        })
                        .collect::<Vec<_>>()
                }),
            )
            .track_scroll(self.scroll.clone())
            .size_full(),
        )
    }

    fn recipients(
        &self,
        rooms: &[Room],
        risk: Option<&ForwardConfirmation>,
        cx: &Context<Self>,
    ) -> Div {
        let t = cx.theme().colors;
        let amber = Hsla::from(rgb(if cx.theme().is_dark() {
            0xffc66d
        } else {
            0x94500b
        }));
        let mut targets: Vec<_> = self
            .request
            .targets
            .iter()
            .enumerate()
            .map(|(i, id)| {
                let room = rooms.iter().find(|room| room.id == *id);
                let unsafe_target = risk.is_some_and(|r| r.unprotected.contains(id));
                (i, id, room, unsafe_target)
            })
            .collect();
        targets.sort_by_key(|(_, _, room, unsafe_target)| room.is_some() && !unsafe_target);
        let rows = targets.into_iter().map(|(index, id, room, unsafe_target)| {
            let id = id.clone();
            let name = room
                .map_or("已不可用", |room| room.name.as_str())
                .to_owned();
            let detail = format!("{name}\n{id}");
            row()
                .id(("recipient", index))
                .flex_none()
                .gap_2()
                .when(unsafe_target, |s| {
                    let status = if room.and_then(|r| r.encrypted).is_none() {
                        "加密状态未知"
                    } else {
                        "明文"
                    };
                    s.child(icon("unlock", 13., amber))
                        .child(label(status, 12., amber).flex_none())
                })
                .child(title(name, 13., cx).max_w(relative(0.42)).truncate())
                .child(
                    label(id.clone(), 12., t.muted_foreground)
                        .truncate()
                        .min_w_0()
                        .flex_1(),
                )
                .tooltip(move |w, cx| Tooltip::new(detail.clone()).build(w, cx))
                .child(
                    tool(("remove-recipient", index), "close", "移除会话")
                        .xsmall()
                        .on_click(cx.listener(move |this, _, _, cx| this.toggle(&id, cx))),
                )
        });
        col()
            .rounded_lg()
            .px_2()
            .py_1()
            .gap_1()
            .bg(if risk.is_some() {
                amber.opacity(0.08)
            } else {
                t.muted
            })
            .child(
                col()
                    .id("forward-recipients")
                    .max_h(px(76.))
                    .overflow_y_scroll()
                    .children(rows),
            )
            .when_some(risk.cloned(), |s, required| {
                let count = required.unprotected.len();
                s.child(
                    Checkbox::new("forward-confirm")
                        .debug_selector(|| "forward-confirm".into())
                        .small()
                        .my_1()
                        .cursor_pointer()
                        .label(format!("我同意转发到这 {count} 个可能以明文接收消息的会话"))
                        .checked(self.request.confirmation.as_ref() == Some(&required))
                        .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                            this.request.confirmation = checked.then(|| required.clone());
                            cx.notify();
                        })),
                )
            })
    }
}

impl Render for ForwardDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme().colors;
        let close = Button::new("cancel-forward")
            .debug_selector(|| "cancel-forward".into())
            .ghost()
            .label("取消")
            .on_click(|_, window, cx| window.close_dialog(cx));
        let body = col().w_full().gap_2p5().child(
            row()
                .gap_2()
                .child(icon("forward", 19., t.link))
                .child(title(
                    format!("转发 {} 条消息", self.request.events.len()),
                    17.,
                    cx,
                )),
        );
        let Some(desktop) = self.desktop.upgrade() else {
            return body.child(close);
        };
        let Some(review) = self.review(desktop.read(cx)) else {
            return body
                .debug_selector(|| "stale-forward".into())
                .child(label(
                    "会话或消息已变化，请重新选择要转发的消息。",
                    14.,
                    t.foreground,
                ))
                .child(close);
        };
        let Review {
            rooms,
            messages,
            metadata_locked: locked,
            risk,
            can_send,
        } = review;
        let count = self.request.targets.len();
        // Reserve the header, preview and footer even at the 520 px minimum height.
        let reserved = if count == 0 {
            300.
        } else if risk.is_none() {
            378.
        } else {
            406.
        };
        let height = (window.viewport_size().height - px(reserved)).clamp(px(104.), px(286.));
        let previews = messages.into_iter().map(|line| {
            row()
                .gap_2()
                .flex_none()
                .child(
                    label(line.name.clone(), 13., t.link)
                        .max_w(relative(0.3))
                        .truncate(),
                )
                .when(line.image, |s| {
                    s.child(icon("photo", 14., t.muted_foreground))
                })
                .child(
                    label(actions::excerpt(&line.body), 13., t.muted_foreground)
                        .truncate()
                        .min_w_0()
                        .flex_1(),
                )
        });
        body.child(
            col()
                .id("forward-preview")
                .pl_2()
                .border_l_2()
                .border_color(t.primary)
                .max_h(px(40.))
                .overflow_y_scroll()
                .children(previews),
        )
        .child(
            Input::new(&self.query)
                .prefix(icon("search", 16., t.muted_foreground))
                .cleanable(true),
        )
        .child(self.targets(rooms, height, cx))
        .when(count > 0, |s| {
            s.child(self.recipients(rooms, risk.as_ref(), cx))
        })
        .child(
            row()
                .gap_2()
                .child(icon(
                    if locked { "lock" } else { "link" },
                    15.,
                    t.muted_foreground,
                ))
                .child(
                    label(
                        if locked {
                            "已转发的消息须保留原始来源"
                        } else {
                            "附带消息来源"
                        },
                        13.,
                        t.foreground,
                    )
                    .flex_1(),
                )
                .child(
                    Switch::new("forward-metadata")
                        .small()
                        .checked(locked || self.request.include_metadata)
                        .disabled(locked)
                        .on_click(cx.listener(|this, include: &bool, _, cx| {
                            this.request.include_metadata = *include;
                            this.request.confirmation = None;
                            cx.notify();
                        })),
                ),
        )
        .child(
            row()
                .gap_2()
                .pt_2()
                .border_t_1()
                .border_color(t.border)
                .child(label(format!("已选 {count} 个会话"), 13., t.muted_foreground).flex_1())
                .child(close)
                .child(
                    Button::new("submit-forward")
                        .debug_selector(|| "submit-forward".into())
                        .primary()
                        .icon(Icon::default().path("forward"))
                        .label("转发")
                        .disabled(!can_send)
                        .on_click(cx.listener(|this, _, w, cx| this.submit(w, cx))),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{ForwardRequest, Room, target_note, toggle_target};

    fn room(id: &str, encrypted: Option<bool>) -> Room {
        Room {
            id: format!("!{id}:example.org"),
            name: "上海 Team".into(),
            alias: Some("#Example:example.org".into()),
            direct_targets: vec!["@first:example.org".into(), "@Alex:example.org".into()],
            preview: "最近的消息".into(),
            unread: 0,
            encrypted,
            timestamp: 0,
        }
    }

    #[test]
    fn targets_match_display_names_aliases_ids_and_all_direct_participants() {
        let target = room("Office", Some(true));
        for value in ["上海", "team", "#example:", "!office:", "@alex:"] {
            assert!(target_note(&target, value).is_some(), "{value}");
        }
        assert_eq!(target_note(&target, "@alex"), Some("@Alex:example.org"));
        assert_eq!(target_note(&target, "最近的消息"), None);
    }

    #[test]
    fn selecting_across_filters_and_undoing_a_change_does_not_restore_consent() {
        let rooms = [
            room("source", None),
            room("plain", Some(false)),
            room("secure", Some(true)),
        ];
        let mut request = ForwardRequest {
            room: rooms[0].id.clone(),
            events: vec!["$event".into()],
            revisions: Default::default(),
            targets: vec![],
            include_metadata: true,
            confirmation: None,
        };
        toggle_target(&mut request, &rooms[1].id);
        request.confirmation = request.required_confirmation(&rooms).unwrap();
        assert!(request.confirmation.is_some());

        let next = rooms
            .iter()
            .find(|r| target_note(r, "!secure").is_some())
            .unwrap();
        toggle_target(&mut request, &next.id);
        assert_eq!(request.targets, [rooms[1].id.clone(), next.id.clone()]);
        assert!(request.confirmation.is_none());
        toggle_target(&mut request, &next.id);
        assert_eq!(request.targets, [rooms[1].id.clone()]);
        assert!(request.confirmation.is_none());
        assert!(request.required_confirmation(&rooms).unwrap().is_some());
    }
}
