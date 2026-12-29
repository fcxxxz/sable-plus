//! Render the core's safe block model using GPUI text runs. No HTML or media
//! source is handed to a browser or an automatic image loader.
mod code;
pub(super) mod links;
mod text;

use super::timeline::Conversation;
use super::*;
use sable_core::ruma::MxcUri;
use sable_plus_native::bridge::Version;
use sable_plus_native::rich::{Block, RichBody, Span};
use std::{cell::RefCell, collections::HashMap, rc::Rc, sync::Arc};
use url::Url;

#[derive(Clone, Copy, Default)]
struct Options {
    visible: bool,
    toggle_wrap: bool,
    toggle_numbers: bool,
}

struct Settings {
    body: Arc<RichBody>,
    blocks: HashMap<Vec<usize>, Options>,
}

#[derive(Default)]
pub(super) struct State(HashMap<String, Settings>);

impl State {
    pub fn reconcile(&mut self, lines: &[Line]) {
        if self.0.is_empty() {
            return;
        }
        // An SDK item ID can survive an edit. Never reveal the contents of
        // a new spoiler just because an earlier version was revealed.
        let mut old = std::mem::take(&mut self.0);
        for line in lines {
            if let Some(settings) = old.remove(&line.id)
                && !line.removed
                && line.rich.as_ref() == Some(&settings.body)
            {
                self.0.insert(line.id.clone(), settings);
            }
        }
    }

    fn toggle(&mut self, target: &Target, path: &[usize], action: &Action) -> bool {
        let settings = self.0.entry(target.id.clone()).or_insert_with(|| Settings {
            body: target.body.clone(),
            blocks: HashMap::new(),
        });
        let entry = settings.blocks.entry(path.to_vec()).or_default();
        let flag = match action {
            Action::Visibility => &mut entry.visible,
            Action::Wrap => &mut entry.toggle_wrap,
            Action::Numbers => &mut entry.toggle_numbers,
            _ => return false,
        };
        *flag = !*flag;
        matches!(action, Action::Visibility) && !entry.visible
    }

    fn options(&self, id: &str, path: &[usize]) -> Options {
        self.0
            .get(id)
            .and_then(|s| s.blocks.get(path))
            .copied()
            .unwrap_or_default()
    }
}

enum Action {
    Visibility,
    Wrap,
    Numbers,
    Copy,
    Link(Url),
    Image,
}

enum Surface {
    Timeline {
        desktop: WeakEntity<Desktop>,
        room: String,
        editor: EntityId,
    },
    History(Rc<RefCell<State>>),
}

struct Target {
    surface: Surface,
    id: String,
    body: Arc<RichBody>,
}

impl Target {
    fn click(
        self: &Rc<Self>,
        path: &[usize],
        action: Action,
    ) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        let target = self.clone();
        let path = path.to_vec();
        move |_, window, cx| target.activate(&path, &action, window, cx)
    }

    fn block(&self, path: &[usize], state: &State) -> Option<&Block> {
        let (&last, parents) = path.split_last()?;
        let mut children = &self.body.blocks;
        for (depth, parent) in parents.iter().enumerate() {
            let Block::Spoiler { blocks, .. } = children.get(*parent)? else {
                return None;
            };
            if !state.options(&self.id, &path[..=depth]).visible {
                return None;
            }
            children = blocks;
        }
        children.get(last)
    }

    fn activate(&self, path: &[usize], action: &Action, w: &mut Window, cx: &mut App) {
        let (desktop, room, editor) = match &self.surface {
            Surface::Timeline {
                desktop,
                room,
                editor,
            } if !w.has_active_dialog(cx) => (desktop, room, editor),
            Surface::History(state) if w.has_active_dialog(cx) => {
                // Versions are immutable snapshots. Keep disclosure local to this
                // dialog and never load attachments from a superseded revision.
                match action {
                    Action::Visibility | Action::Wrap | Action::Numbers => {
                        state.borrow_mut().toggle(self, path, action);
                        w.refresh();
                    }
                    Action::Copy => {
                        if let Some(Block::Code { code, .. }) = self.block(path, &state.borrow()) {
                            cx.write_to_clipboard(ClipboardItem::new_string(code.clone()));
                        }
                    }
                    Action::Link(url) if self.block(path, &state.borrow()).is_some() => {
                        links::confirm(url, w, cx);
                    }
                    _ => {}
                }
                return;
            }
            _ => return,
        };
        let _ = desktop.update(cx, |desktop, cx| {
            let Screen::Chat(chat) = &mut desktop.screen else {
                return;
            };
            let Some(active) = chat.selected.as_mut().filter(|s| {
                s.id == *room && s.compose.entity_id() == *editor && s.selection.is_empty()
            }) else {
                return;
            };
            let Some(index) = active.lines.iter().position(|line| {
                line.id == self.id && !line.removed && line.rich.as_ref() == Some(&self.body)
            }) else {
                return;
            };
            let Some(block) = self.block(path, &active.rich) else {
                return;
            };
            match (action, block) {
                (Action::Copy, Block::Code { code, .. }) => {
                    cx.write_to_clipboard(ClipboardItem::new_string(code.clone()));
                    w.push_notification(
                        gpui_component::notification::Notification::success("已复制代码"),
                        cx,
                    );
                }
                (Action::Link(url), _) => {
                    if let Ok(target) = sable_plus_native::discovery::Address::parse(url.as_str()) {
                        desktop.explore(Some(target), w, cx);
                    } else {
                        links::confirm(url, w, cx);
                    }
                }
                (
                    Action::Image,
                    Block::Image {
                        source, link: None, ..
                    },
                ) if !chat.stopped
                    && !chat.signing_out
                    && !active.unavailable
                    && valid_image(source) =>
                {
                    desktop.command(
                        Command::OpenInline {
                            room: room.clone(),
                            id: self.id.clone(),
                            source: source.clone(),
                        },
                        w,
                        cx,
                    );
                }
                (Action::Visibility | Action::Wrap | Action::Numbers, _) => {
                    let collapsing = active.rich.toggle(self, path, action);
                    active.resize_message(index, collapsing);
                    cx.notify();
                }
                _ => {}
            }
        });
    }
}

fn valid_image(source: &str) -> bool {
    source.starts_with("mxc://")
        && <&MxcUri>::from(source)
            .parts()
            .is_ok_and(|(_, media)| !media.is_empty())
}

struct Renderer<'a> {
    target: Rc<Target>,
    state: &'a State,
    interactive: bool,
    media: bool,
    window: &'a Window,
    cx: &'a App,
    color: Hsla,
}

impl Conversation {
    pub(super) fn rich_message(
        &self,
        line: &Line,
        chat: &Workspace,
        window: &Window,
        cx: &Context<Desktop>,
    ) -> Option<(Div, Pixels)> {
        let body = line
            .rich
            .as_ref()
            .filter(|rich| !line.removed && !rich.blocks.is_empty())?;
        let target = Rc::new(Target {
            surface: Surface::Timeline {
                desktop: cx.weak_entity(),
                room: self.id.clone(),
                editor: self.compose.entity_id(),
            },
            id: line.id.clone(),
            body: body.clone(),
        });
        let renderer = Renderer {
            target,
            state: &self.rich,
            interactive: self.selection.is_empty(),
            media: !chat.stopped && !chat.signing_out && !line.pending && !line.failed,
            window,
            cx,
            color: if line.sender == chat.user {
                cx.theme().accent_foreground
            } else {
                cx.theme().foreground
            },
        };
        Some(renderer.blocks(&body.blocks, &mut Vec::new()))
    }
}

#[derive(Default)]
pub(super) struct History(Rc<RefCell<State>>);

impl History {
    pub(super) fn render(&self, index: usize, version: &Version, window: &Window, cx: &App) -> Div {
        let Some(body) = &version.rich else {
            return label(version.body.clone(), 14., cx.theme().foreground).w_full();
        };
        let state = self.0.borrow();
        let renderer = Renderer {
            target: Rc::new(Target {
                surface: Surface::History(self.0.clone()),
                id: index.to_string(),
                body: body.clone(),
            }),
            state: &state,
            interactive: true,
            media: false,
            window,
            cx,
            color: cx.theme().foreground,
        };
        renderer.blocks(&body.blocks, &mut Vec::new()).0
    }
}

impl Renderer<'_> {
    fn measure(&self, text: SharedString, size: f32, runs: &[TextRun]) -> Pixels {
        self.window
            .text_system()
            .shape_text(text, px(size), runs, None, None)
            .ok()
            .and_then(|rows| rows.iter().map(|row| row.width()).max())
            .unwrap_or_default()
            .ceil()
    }

    fn width(&self, text: &str, size: f32) -> Pixels {
        self.measure(
            text.to_owned().into(),
            size,
            &[self.window.text_style().to_run(text.len())],
        )
    }

    fn blocks(&self, blocks: &[Block], path: &mut Vec<usize>) -> (Div, Pixels) {
        let t = self.cx.theme().colors;
        if path.len() > 20 {
            return (
                label("无法显示更深层的内容", 13., t.muted_foreground),
                px(140.),
            );
        }
        let mut body = col().w_full().flex_none().gap_1p5();
        let mut width = px(0.);
        for (index, block) in blocks.iter().enumerate() {
            path.push(index);
            let options = self.state.options(&self.target.id, path);
            let (content, natural) = match block {
                Block::Text {
                    text,
                    spans,
                    quote,
                    heading,
                } => self.paragraph(text, spans, *quote, *heading, path),
                Block::Code {
                    code,
                    language,
                    paint,
                } => self.code(code, language, paint, options, path),
                Block::Image { source, alt, link } => {
                    self.image(source, alt, link.as_deref(), path)
                }
                Block::Spoiler { reason, blocks } => {
                    let title = if reason.is_empty() {
                        "剧透".to_owned()
                    } else {
                        actions::excerpt(reason)
                    };
                    let show = options.visible;
                    let mut w = self.width(&title, 13.) + px(38.);
                    let mut spoiler = col().w_full().flex_none().gap_1().child(
                        row()
                            .id("toggle-spoiler")
                            .debug_selector(|| "spoiler".into())
                            .w_full()
                            .gap_1p5()
                            .rounded_md()
                            .px_2()
                            .py_1()
                            .bg(t.foreground.opacity(0.08))
                            .child(icon(if show { "hide" } else { "eye" }, 14., t.link))
                            .child(label(title, 13., t.link).min_w_0().truncate())
                            .when(self.interactive, |s| {
                                s.tab_index(0)
                                    .focus(move |s| s.bg(t.ring.opacity(0.25)))
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(t.foreground.opacity(0.14)))
                                    .tooltip(move |w, cx| {
                                        Tooltip::new(if show {
                                            "隐藏剧透"
                                        } else {
                                            "显示剧透"
                                        })
                                        .build(w, cx)
                                    })
                                    .on_click(self.target.click(path, Action::Visibility))
                            }),
                    );
                    if show {
                        let (nested, child_width) = self.blocks(blocks, path);
                        w = w.max(child_width);
                        spoiler = spoiler.child(nested);
                    }
                    (spoiler, w)
                }
                Block::Rule => (
                    div()
                        .w_full()
                        .h(px(1.))
                        .my_1()
                        .bg(t.muted_foreground.opacity(0.4)),
                    px(100.),
                ),
            };
            body = body.child(
                div()
                    .id(("rich-block", index))
                    .w_full()
                    .flex_none()
                    .child(content),
            );
            width = width.max(natural);
            path.pop();
        }
        (body, width)
    }

    fn image(&self, source: &str, alt: &str, link: Option<&str>, path: &[usize]) -> (Div, Pixels) {
        let t = self.cx.theme().colors;
        let title = if alt.trim().is_empty() {
            if link.is_some() {
                "打开链接".to_owned()
            } else {
                "查看图片".to_owned()
            }
        } else {
            actions::excerpt(alt)
        };
        let width = self.width(&title, 13.) + px(46.);
        let destination = link.and_then(links::destination);
        let action = match (link, destination) {
            (_, Some(url)) => Some((
                if url.scheme() == "matrix" {
                    "查看 Matrix 链接".into()
                } else {
                    format!("打开链接\n{}", url.origin().ascii_serialization())
                },
                Action::Link(url),
            )),
            (None, None) if self.media && valid_image(source) => {
                Some(("查看图片".to_owned(), Action::Image))
            }
            _ => None,
        };
        if action.is_none() {
            let title = if alt.trim().is_empty() {
                "图片".to_owned()
            } else {
                title
            };
            return (label(title, 13., t.muted_foreground).truncate(), width);
        }
        let picture = row()
            .id("inline-image")
            .debug_selector(|| "inline-image".into())
            .w_full()
            .gap_1p5()
            .rounded_md()
            .px_2()
            .py_1()
            .bg(t.background.opacity(0.7))
            .child(icon(
                if link.is_some() { "link" } else { "photo" },
                15.,
                t.link,
            ))
            .child(label(title, 13., self.color).min_w_0().truncate())
            .when_some(action.filter(|_| self.interactive), |s, (tip, action)| {
                s.tab_index(0)
                    .focus(move |s| s.bg(t.ring.opacity(0.25)))
                    .cursor_pointer()
                    .hover(move |s| s.bg(t.background))
                    .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
                    .on_click(self.target.click(path, action))
            });
        (div().w_full().child(picture), width)
    }
}

#[cfg(test)]
mod tests {
    use super::{Arc, Block, Options, RichBody, Settings, State, valid_image};

    #[test]
    fn spoiler_visibility_survives_reordering_but_not_an_edit_or_redaction() {
        let mut state = State::default();
        let mut line = crate::ui::sample_message();
        let body = Arc::new(RichBody {
            blocks: vec![Block::Spoiler {
                reason: "剧情".into(),
                blocks: vec![Block::Rule],
            }],
        });
        line.rich = Some(body.clone());
        let settings = || Settings {
            body: body.clone(),
            blocks: [(
                vec![0],
                Options {
                    visible: true,
                    ..Default::default()
                },
            )]
            .into(),
        };
        state.0.insert(line.id.clone(), settings());
        let mut earlier = crate::ui::sample_message();
        earlier.id = "older".into();
        state.reconcile(&[earlier, line.clone()]);
        assert!(state.options(&line.id, &[0]).visible);
        assert!(!state.options(&line.id, &[0, 0]).visible);
        line.rich = Some(Arc::new(RichBody {
            blocks: vec![Block::Rule],
        }));
        state.reconcile(std::slice::from_ref(&line));
        assert!(!state.options(&line.id, &[0]).visible);
        state.0.insert(line.id.clone(), settings());
        line.rich = Some(body);
        line.removed = true;
        state.reconcile(std::slice::from_ref(&line));
        assert!(state.0.is_empty());
    }

    #[test]
    fn only_matrix_media_can_reach_the_inline_image_command() {
        assert!(valid_image("mxc://example.org/photo"));
        for source in [
            "https://example.org/a.png",
            "file:///a.png",
            "mxc://example.org/",
            "data:image/png;base64,AA",
        ] {
            assert!(!valid_image(source), "{source}");
        }
    }
}
