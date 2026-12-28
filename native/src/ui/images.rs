use super::*;
use std::path::PathBuf;

impl Desktop {
    pub(super) fn choose_image(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Screen::Chat(chat) = &self.screen else {
            return;
        };
        let Some(active) = chat.selected.as_ref() else {
            return;
        };
        if chat.busy() || chat.locked || active.context.is_some() || active.unavailable {
            return;
        }

        // Bind the chooser and confirmation to the same composer. Even returning
        // to a previously selected room creates a new editor.
        let editor = active.compose.entity_id();
        let pick = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("选择图片".into()),
        });
        cx.spawn_in(window, async move |view, cx| {
            let file = match pick.await {
                Ok(Ok(Some(paths))) => paths.into_iter().next(),
                Ok(Ok(None)) => return,
                _ => None,
            };
            let _ = view.update_in(cx, |this, window, cx| {
                let Screen::Chat(chat) = &this.screen else {
                    return;
                };
                let Some(room) = chat.recipient(editor) else {
                    return;
                };
                let Some(file) = file else {
                    this.issue = Some(("upload", "无法选择图片，请检查文件访问权限。".into()));
                    cx.notify();
                    return;
                };
                let extension = file
                    .extension()
                    .and_then(|s| s.to_str())
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                if !matches!(
                    extension.as_str(),
                    "jpg" | "jpeg" | "png" | "gif" | "webp" | "heic" | "avif"
                ) {
                    this.issue = Some((
                        "upload",
                        "请选择 PNG、JPEG、GIF、WebP、HEIC 或 AVIF 图片。".into(),
                    ));
                    cx.notify();
                    return;
                }
                this.confirm_image(file, room, editor, window, cx);
            });
        })
        .detach();
    }

    fn confirm_image(
        &self,
        path: PathBuf,
        room: &Room,
        editor: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let filename = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        let room_name = room.name.clone();
        let view = cx.weak_entity();
        window.open_dialog(cx, move |dialog, _, cx| {
            let path = path.clone();
            let source = ImageSource::from(path.clone());
            let view = view.clone();
            let t = cx.theme().colors;
            let preview = row()
                .w_full()
                .h(px(172.))
                .justify_center()
                .rounded_lg()
                .overflow_hidden()
                .bg(t.muted)
                .child(
                    img(path.clone())
                        .size_full()
                        .object_fit(ObjectFit::Contain)
                        .with_loading(|| Spinner::new().into_any_element())
                        .with_fallback(move || {
                            label("此图片无法预览，请核对文件名。", 13., t.muted_foreground)
                                .into_any_element()
                        }),
                );
            dialog
                .confirm()
                .title("发送图片？")
                .child(
                    col()
                        .gap_2()
                        .child(title(format!("发送至「{}」", room_name), 15., cx).truncate())
                        .child(preview)
                        .child(label(filename.clone(), 14., t.foreground).truncate()),
                )
                .button_props(
                    DialogButtonProps::default()
                        .ok_text("发送图片")
                        .cancel_text("取消"),
                )
                .on_close(move |_, _, cx| source.remove_asset(cx))
                .on_ok(move |_, w, cx| {
                    let _ = view.update(cx, |this, cx| {
                        let Screen::Chat(chat) = &mut this.screen else {
                            return;
                        };
                        let Some(room) = chat.recipient(editor) else {
                            this.issue = Some(("upload", "当前会话已变化，图片未发送。".into()));
                            cx.notify();
                            return;
                        };
                        let room = room.id.clone();
                        chat.uploading = Some(room.clone());
                        this.command(
                            Command::AttachImage {
                                room,
                                path: path.clone(),
                            },
                            w,
                            cx,
                        );
                    });
                    true
                })
        });
    }
}
