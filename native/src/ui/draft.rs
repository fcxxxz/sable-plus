use sable_plus_native::bridge::{Command, Line, Quote};

/// Text is owned by the GPUI input while the room is open. Preserve both the
/// operation and its text across room changes and jumps into message history.
#[derive(Default)]
pub(super) struct Draft {
    pub text: String,
    pub mode: ComposeMode,
}

#[derive(Default)]
pub(super) struct ComposeMode {
    pub reply: Option<Quote>,
    pub edit: Option<Edit>,
}

pub(super) struct Edit {
    pub event: String,
    pub original: String,
    pub preview: String,
    pub revision: Option<String>,
    pub draft: String,
}

impl ComposeMode {
    pub fn active(&self) -> bool {
        self.edit.is_some() || self.reply.is_some()
    }

    pub fn matches(&self, edit: Option<&str>) -> bool {
        self.edit.as_ref().map(|e| e.event.as_str()) == edit
    }

    pub fn can_send(&self, text: &str) -> bool {
        !text.trim().is_empty() && self.edit.as_ref().is_none_or(|edit| edit.original != text)
    }

    pub fn command(&self, room: String, body: String) -> Command {
        if let Some(edit) = &self.edit {
            Command::Edit {
                room,
                event: edit.event.clone(),
                revision: edit.revision.clone(),
                body,
            }
        } else if let Some(quote) = &self.reply {
            Command::Reply {
                room,
                event: quote.event.clone(),
                body,
            }
        } else {
            Command::Send { room, body }
        }
    }

    pub fn issue(&self, lines: &[Line]) -> Option<&'static str> {
        let lookup = |event: &str| {
            lines
                .iter()
                .find(|line| line.event.as_deref() == Some(event))
        };
        if let Some(edit) = &self.edit {
            return match lookup(&edit.event) {
                None => Some("请先定位原消息"),
                Some(line) if line.removed => Some("原消息已撤回"),
                Some(line) if !line.editable => Some("原消息无法编辑"),
                Some(line) if line.body != edit.preview || line.revision != edit.revision => {
                    Some("原消息已更改，请重新编辑")
                }
                _ => None,
            };
        }
        // A reply can point outside the live window. Only reject it if the
        // timeline explicitly tells us the referenced event was removed.
        let quote = self.reply.as_ref()?;
        lookup(&quote.event)
            .is_some_and(|line| line.removed)
            .then_some("原消息已撤回")
    }

    /// Editing temporarily suspends the original draft, including its reply.
    /// Cancelling a reply only removes the reference and keeps the typed text.
    pub fn cancel(&mut self) -> Option<String> {
        if let Some(edit) = self.edit.take() {
            Some(edit.draft)
        } else {
            self.reply = None;
            None
        }
    }
}

impl Draft {
    pub fn empty(&self) -> bool {
        self.text.is_empty() && !self.mode.active()
    }

    pub fn sent(&mut self, body: &str, edit: Option<&str>) {
        if self.text == body && self.mode.matches(edit) {
            self.text = self.mode.cancel().unwrap_or_default();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn editing_a_reply() -> Draft {
        Draft {
            text: "新正文".into(),
            mode: ComposeMode {
                edit: Some(Edit {
                    event: "$edit".into(),
                    original: "原正文".into(),
                    preview: "原正文".into(),
                    revision: None,
                    draft: "未发出的回复".into(),
                }),
                reply: Some(Quote {
                    event: "$reply".into(),
                    name: "同事".into(),
                    body: "提问".into(),
                }),
            },
        }
    }

    #[test]
    fn edit_acknowledgement_restores_draft_and_reply_even_in_another_room() {
        let mut draft = editing_a_reply();
        assert!(!draft.mode.can_send("原正文"));
        assert!(!draft.mode.can_send(" \n"));
        assert!(draft.mode.can_send("新正文"));
        draft.sent("旧回执", Some("$edit"));
        draft.sent("新正文", Some("$other"));
        draft.sent("新正文", None);
        assert!(draft.mode.edit.is_some());
        draft.sent("新正文", Some("$edit"));
        assert_eq!(draft.text, "未发出的回复");
        assert!(draft.mode.edit.is_none());
        assert_eq!(draft.mode.reply.as_ref().unwrap().event, "$reply");
        draft.sent("未发出的回复", None);
        assert!(draft.empty());
    }

    #[test]
    fn editing_a_reply_uses_only_the_edit_event_then_reinstates_the_reply() {
        let mut draft = editing_a_reply();
        let room = "!room:example.org".to_string();
        assert!(draft.mode.issue(&[]).is_some());
        assert!(matches!(
            draft.mode.command(room.clone(), draft.text.clone()),
            Command::Edit { event, .. } if event == "$edit"
        ));
        draft.text = draft.mode.cancel().unwrap();
        assert!(draft.mode.issue(&[]).is_none());
        assert!(matches!(
            draft.mode.command(room.clone(), draft.text.clone()),
            Command::Reply { event, body, .. } if event == "$reply" && body == "未发出的回复"
        ));
        draft.mode.cancel();
        assert!(matches!(
            draft.mode.command(room, draft.text),
            Command::Send { .. }
        ));
    }

    #[test]
    fn concurrent_edits_and_removed_messages_cannot_be_overwritten() {
        let mut draft = editing_a_reply();
        let mut lines = [crate::ui::sample_message()];
        assert!(draft.mode.issue(&lines).is_none());
        lines[0].revision = Some("$another-device".into());
        assert!(draft.mode.issue(&lines).is_some());
        lines[0].revision = None;
        lines[0].body = "另一台设备修改的内容".into();
        assert!(draft.mode.issue(&lines).is_some());
        lines[0].body = "原正文".into();
        lines[0].editable = false;
        assert!(draft.mode.issue(&lines).is_some());
        lines[0].removed = true;
        draft.mode.cancel();
        assert!(draft.mode.issue(&lines).is_none());
        lines[0].event = Some("$reply".into());
        assert!(draft.mode.issue(&lines).is_some());
    }

    #[test]
    fn cancelling_edit_and_reply_does_not_discard_text() {
        let mut draft = editing_a_reply();
        draft.text = draft.mode.cancel().unwrap();
        assert!(draft.mode.reply.is_some());
        assert_eq!(draft.mode.cancel(), None);
        assert!(!draft.mode.active());
        assert_eq!(draft.text, "未发出的回复");
    }
}
