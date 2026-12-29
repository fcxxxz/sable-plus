use super::*;
use std::path::PathBuf;

#[derive(Clone)]
pub(super) enum Scope {
    All,
    Room(String, String),
    Import,
}

pub(super) struct Form {
    pub file: PathBuf,
    pub scope: Scope,
    phrase: Entity<InputState>,
    repeat: Option<Entity<InputState>>,
}

impl Form {
    pub fn new(file: PathBuf, scope: Scope, w: &mut Window, cx: &mut Context<Panel>) -> Self {
        let repeat =
            (!matches!(scope, Scope::Import)).then(|| Panel::password("再次输入相同口令", w, cx));
        let phrase = Panel::password("密钥文件口令", w, cx);
        Self {
            file,
            scope,
            phrase,
            repeat,
        }
    }

    pub fn request(&self, cx: &App) -> Result<Request, &'static str> {
        let passphrase = self.phrase.read(cx).value().to_string();
        if passphrase.is_empty() {
            return Err("请输入密钥文件口令");
        }
        let file = self.file.clone();
        if let Some(repeat) = &self.repeat
            && repeat.read(cx).value().as_ref() != passphrase
        {
            return Err("两次输入的口令不一致");
        }
        Ok(match &self.scope {
            Scope::All => Request::Export {
                room: None,
                file,
                passphrase,
            },
            Scope::Room(id, _) => Request::Export {
                room: Some(id.clone()),
                file,
                passphrase,
            },
            Scope::Import => Request::Import { file, passphrase },
        })
    }
}

impl Panel {
    pub(super) fn file_controls(&self, cx: &mut Context<Self>) -> Div {
        let button = |id: &'static str, label: &'static str, scope: Scope| {
            Button::new(id)
                .debug_selector(|| id.into())
                .small()
                .disabled(self.busy)
                .label(label)
                .on_click(cx.listener(move |this, _, w, cx| this.choose_file(scope.clone(), w, cx)))
        };
        row()
            .gap_2()
            .flex_wrap()
            .child(button("export-all", "导出全部密钥", Scope::All))
            .when_some(self.room.clone(), |s, (id, name)| {
                s.child(button("export-room", "导出当前房间", Scope::Room(id, name)))
            })
            .child(button("import-keys", "导入密钥", Scope::Import))
    }

    fn choose_file(&mut self, scope: Scope, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.error = None;
        self.message = None;
        self.busy = true;
        let import = matches!(scope, Scope::Import);
        let picker = if import {
            let chosen = cx.prompt_for_paths(PathPromptOptions {
                files: true,
                directories: false,
                multiple: false,
                prompt: Some("选择加密密钥文件".into()),
            });
            cx.spawn(async move |_, _| {
                chosen
                    .await
                    .ok()
                    .and_then(Result::ok)
                    .map(|files| files.and_then(|mut files| files.pop()))
            })
        } else {
            let home = directories::UserDirs::new()
                .map(|d| d.document_dir().unwrap_or(d.home_dir()).to_owned())
                .unwrap_or_default();
            let chosen = cx.prompt_for_new_path(&home, Some("sable-room-keys.txt"));
            cx.spawn(async move |_, _| chosen.await.ok().and_then(Result::ok))
        };
        cx.spawn_in(w, async move |panel, cx| {
            let chosen = picker.await;
            let _ = panel.update_in(cx, |this, w, cx| {
                this.busy = false;
                match chosen {
                    Some(Some(file)) => this.mode = Mode::File(Form::new(file, scope, w, cx)),
                    Some(None) => (),
                    None => this.error = Some("无法选择密钥文件".into()),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn file_form(&self, form: &Form, cx: &mut Context<Self>) -> Div {
        let t = cx.theme().colors;
        let (heading, button) = match &form.scope {
            Scope::Room(id, name) => (format!("导出当前房间 · {name}\n{id}"), "加密导出"),
            Scope::All => ("导出本机此账号的全部房间密钥".into(), "加密导出"),
            Scope::Import => ("向当前账号导入密钥".into(), "导入"),
        };
        col()
            .w_full()
            .gap_3()
            .child(title(heading, 14., cx))
            .child(label(
                form.file.display().to_string(),
                12.,
                t.muted_foreground,
            ))
            .child(Input::new(&form.phrase).disabled(self.busy).tab_index(1))
            .when_some(form.repeat.as_ref(), |s, field| {
                s.child(Input::new(field).disabled(self.busy).tab_index(2))
            })
            .child(
                row()
                    .gap_2()
                    .justify_end()
                    .child(self.cancel_button(cx))
                    .child(
                        Button::new("file-apply")
                            .debug_selector(|| "file-apply".into())
                            .primary()
                            .label(button)
                            .loading(self.busy)
                            .on_click(cx.listener(|this, _, w, cx| this.apply(w, cx))),
                    ),
            )
    }
}
