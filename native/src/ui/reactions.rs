use super::menu::MessageMenu;
use super::*;
use gpui_component::popover::Popover;
use std::rc::Rc;

const EMOJI: [&str; 24] = [
    "👍", "❤️", "😂", "🎉", "😮", "😢", "🙏", "👏", "👌", "🔥", "💯", "✅", "🤔", "👀", "🙌", "🤝",
    "💪", "💡", "🥰", "😅", "🤣", "😍", "😭", "👎",
];

fn participants(senders: &[String], user: &str) -> String {
    let mut text = senders
        .iter()
        .take(12)
        .map(|id| if id == user { "我" } else { id.as_str() })
        .collect::<Vec<_>>()
        .join("\n");
    if senders.len() > 12 {
        text.push_str(&format!("\n等 {} 人", senders.len()));
    }
    text
}

fn permitted(line: &Line, mine: bool) -> bool {
    if mine {
        line.can_remove_reaction
    } else {
        line.can_react
    }
}

// A permission or another device's reaction may have changed after the picker
// opened. Don't let an intended removal turn into an addition, or vice versa.
fn can_toggle(line: &Line, user: &str, key: &str, removing: bool) -> bool {
    let mine = line
        .reactions
        .iter()
        .any(|r| r.key == key && r.senders.iter().any(|id| id == user));
    !line.removed
        && !line.pending
        && !line.failed
        && line.event.is_some()
        && mine == removing
        && permitted(line, mine)
}

impl MessageMenu {
    pub fn picker(self: &Rc<Self>, line: &Line, user: &str, anchor: Corner) -> Popover {
        let target = self.clone();
        let can_remove = line.can_remove_reaction;
        let used: Vec<_> = line
            .reactions
            .iter()
            .filter(|r| r.senders.iter().any(|sender| sender == user))
            .map(|r| r.key.clone())
            .collect();
        Popover::new("reaction-picker")
            .anchor(anchor)
            .trigger(
                tool("add-reaction", "reaction", "添加回应")
                    .xsmall()
                    .tab_stop(false),
            )
            .content(move |_, _, cx| {
                let t = cx.theme().colors;
                row()
                    .w(px(204.))
                    .flex_wrap()
                    .children(EMOJI.into_iter().map(|emoji| {
                        let target = target.clone();
                        let popup = cx.entity();
                        let mine = used.iter().any(|key| key == emoji);
                        row()
                            .id(emoji)
                            .size(px(34.))
                            .rounded_md()
                            .justify_center()
                            .when(mine, |s| s.bg(t.accent).border_1().border_color(t.ring))
                            .child(label(emoji, 20., t.foreground))
                            .when(mine && !can_remove, |s| s.opacity(0.55))
                            .when(!mine || can_remove, |s| {
                                s.cursor_pointer()
                                    .hover(move |s| s.bg(t.list_hover))
                                    .tooltip(move |w, cx| {
                                        Tooltip::new(if mine {
                                            "取消回应"
                                        } else {
                                            "添加回应"
                                        })
                                        .build(w, cx)
                                    })
                                    .on_click(move |_, w, cx| {
                                        popup.update(cx, |state, cx| state.dismiss(w, cx));
                                        target.toggle(emoji, mine, w, cx);
                                    })
                            })
                    }))
            })
    }

    pub fn reactions(self: &Rc<Self>, line: &Line, user: &str, selecting: bool, cx: &App) -> Div {
        let t = cx.theme().colors;
        row()
            .w_full()
            .flex_wrap()
            .gap_1()
            .when(line.sender == user, |s| s.justify_end())
            .children(
                line.reactions
                    .iter()
                    .enumerate()
                    .filter(|(_, r)| !r.senders.is_empty())
                    .map(|(i, reaction)| {
                        let mine = reaction.senders.iter().any(|id| id == user);
                        let tip = participants(&reaction.senders, user);
                        let key = reaction.key.clone();
                        let target = self.clone();
                        row()
                            .id(("reaction", i))
                            .gap_1()
                            .px_2()
                            .py_0p5()
                            .rounded_full()
                            .border_1()
                            .border_color(if mine { t.ring } else { t.border })
                            .bg(if mine { t.accent } else { t.background })
                            .child(
                                label(key.clone(), 14., t.foreground)
                                    .max_w(px(110.))
                                    .truncate(),
                            )
                            .child(label(
                                reaction.senders.len().to_string(),
                                12.,
                                if mine { t.link } else { t.muted_foreground },
                            ))
                            .tooltip(move |w, cx| {
                                Tooltip::new(tip.clone()).max_w(px(380.)).build(w, cx)
                            })
                            .when(self.react && !selecting && permitted(line, mine), |s| {
                                s.cursor_pointer()
                                    .hover(move |s| s.bg(t.list_hover).border_color(t.ring))
                                    .on_click(move |_, w, cx| target.toggle(&key, mine, w, cx))
                            })
                    }),
            )
    }

    fn toggle(&self, key: &str, removing: bool, window: &mut Window, cx: &mut App) {
        let _ = self.view.update(cx, |this, cx| {
            let Screen::Chat(chat) = &this.screen else {
                return;
            };
            let Some(active) = chat
                .selected
                .as_ref()
                .filter(|s| s.compose.entity_id() == self.editor)
            else {
                return;
            };
            if chat.locked || chat.busy() || active.unavailable || !active.selection.is_empty() {
                return;
            }
            if let Some(event) = active
                .lines
                .iter()
                .find(|l| l.id == self.id && can_toggle(l, &chat.user, key, removing))
                .and_then(|l| l.event.clone())
            {
                this.command(
                    Command::React {
                        room: active.id.clone(),
                        event,
                        key: key.to_owned(),
                    },
                    window,
                    cx,
                );
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{can_toggle, participants};
    use sable_plus_native::bridge::Reaction;

    #[test]
    fn reactions_honor_add_and_remove_permissions_at_click_time() {
        let mut line = crate::ui::sample_message();
        let user = "@me:example.org";
        let key = "👍";
        line.can_react = false;
        assert!(!can_toggle(&line, user, key, false));
        line.reactions.push(Reaction {
            key: key.into(),
            senders: vec![user.into()],
        });
        assert!(can_toggle(&line, user, key, true));
        assert!(!can_toggle(&line, user, key, false));
        line.can_remove_reaction = false;
        line.can_react = true;
        assert!(!can_toggle(&line, user, key, true));
        assert!(can_toggle(&line, user, "❤️", false));
        line.reactions.clear();
        assert!(!can_toggle(&line, user, key, true));
        line.removed = true;
        assert!(!can_toggle(&line, user, key, false));
    }

    #[test]
    fn reaction_tooltip_names_self_and_bounds_long_lists() {
        let ids = (0..18)
            .map(|i| format!("@u{i}:example.org"))
            .collect::<Vec<_>>();
        assert_eq!(participants(&ids[..2], &ids[1]), "@u0:example.org\n我");
        let long = participants(&ids, &ids[0]);
        assert_eq!(long.lines().count(), 13);
        assert!(long.ends_with("等 18 人"));
    }
}
