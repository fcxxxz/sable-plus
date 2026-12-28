use super::*;

const INITIAL_SHARE: f32 = 0.46;
const HANDLE: f32 = 6.;
const MIN_PANEL: f32 = 320.;
const MIN_CHAT: f32 = 400.;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Panel {
    History,
    Members,
}

pub(super) struct Drawer {
    pub active: Option<Panel>,
    pub dragging: bool,
    share: f32,
}

impl Default for Drawer {
    fn default() -> Self {
        Self {
            active: None,
            dragging: false,
            share: INITIAL_SHARE,
        }
    }
}

fn available(width: Pixels) -> Pixels {
    width - workspace::sidebar_width(width).unwrap_or_default()
}

fn split(width: Pixels, share: f32) -> Option<Pixels> {
    let area = available(width);
    if area < px(MIN_PANEL + MIN_CHAT + HANDLE) || workspace::sidebar_width(width).is_none() {
        return None;
    }
    Some((area * share).clamp(px(MIN_PANEL), area - px(MIN_CHAT + HANDLE)))
}

impl Drawer {
    pub fn show(&mut self, panel: Panel) {
        self.active = Some(panel);
        self.dragging = false;
    }

    pub fn hide(&mut self) {
        self.active = None;
        self.dragging = false;
    }

    pub fn split_width(&self, width: Pixels) -> Option<Pixels> {
        self.active?;
        split(width, self.share)
    }

    pub fn timeline_width(&self, width: Pixels) -> Pixels {
        let area = available(width);
        self.split_width(width)
            .map_or(area, |panel| area - panel - px(HANDLE))
    }

    pub fn handle(&self, cx: &mut Context<Desktop>) -> Stateful<Div> {
        let t = cx.theme().colors;
        row()
            .id("drawer-handle")
            .flex_none()
            .h_full()
            .w(px(HANDLE))
            .justify_center()
            .cursor_col_resize()
            .child(div().h_full().w(px(1.)).bg(t.border))
            .hover(move |s| s.bg(t.accent))
            .when(self.dragging, |s| s.bg(t.accent))
            .tooltip(|w, cx| Tooltip::new("拖动调整宽度，双击恢复默认").build(w, cx))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, w, cx| {
                    if let Screen::Chat(chat) = &mut this.screen {
                        w.prevent_default();
                        if event.click_count > 1 {
                            chat.drawer.share = INITIAL_SHARE;
                        } else {
                            chat.drawer.dragging = true;
                        }
                        cx.notify();
                    }
                }),
            )
    }
}

pub(super) fn drag_overlay(cx: &mut Context<Desktop>) -> Stateful<Div> {
    div()
        .id("drawer-drag")
        .absolute()
        .inset_0()
        .occlude()
        .cursor_col_resize()
        .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, w, cx| {
            let Screen::Chat(chat) = &mut this.screen else {
                return;
            };
            let width = w.viewport_size().width;
            chat.drawer.dragging = event.dragging();
            if chat.drawer.dragging {
                let x = width - event.position.x - px(HANDLE / 2.);
                chat.drawer.share = (f32::from(x) / f32::from(available(width))).clamp(0., 1.);
            }
            cx.notify();
        }))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| {
                if let Screen::Chat(chat) = &mut this.screen {
                    chat.drawer.dragging = false;
                    cx.notify();
                }
            }),
        )
}

impl Desktop {
    pub(super) fn close_drawer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Screen::Chat(chat) = &mut self.screen else {
            return;
        };
        if chat.drawer.active.is_none() {
            cx.propagate();
            return;
        }
        chat.drawer.hide();
        if let Some(active) = &chat.selected
            && active.context.is_none()
            && !chat.show_list
        {
            active.compose.update(cx, |s, cx| s.focus(window, cx));
        } else if chat.selected.is_none() || chat.show_list {
            chat.search.update(cx, |s, cx| s.focus(window, cx));
        } else {
            chat.focus.focus(window);
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{HANDLE, INITIAL_SHARE, MIN_CHAT, MIN_PANEL, available, px, split};
    #[test]
    fn drawer_keeps_both_columns_usable() {
        let width = px(1140.);
        assert_eq!(split(width, INITIAL_SHARE), Some(available(width) * 0.46));
        assert_eq!(split(width, 0.), Some(px(MIN_PANEL)));
        assert_eq!(
            split(width, 1.),
            Some(available(width) - px(MIN_CHAT + HANDLE))
        );
        assert_eq!(split(px(850.), INITIAL_SHARE), None);
        assert_eq!(split(px(540.), INITIAL_SHARE), None);
    }
}
