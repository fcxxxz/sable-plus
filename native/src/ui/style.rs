use gpui::{prelude::*, *};
use gpui_component::{
    ActiveTheme, Icon, Theme,
    button::{Button, ButtonVariants},
};
use std::borrow::Cow;

pub struct Assets;

macro_rules! stroke {
    ($path:literal) => {
        concat!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="1.8" stroke-linejoin="round" stroke-linecap="round"><path d=""#,
            $path,
            r#""/></svg>"#
        ).as_bytes()
    };
}

impl AssetSource for Assets {
    fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
        let bytes: &'static [u8] = match path {
            "sable.png" => include_bytes!("../../../static/icons/logo-192x192.png"),
            "evening.svg" => include_bytes!("evening.svg"),
            "icons/circle-x.svg" => {
                stroke!("M2 12a10 10 0 1 0 20 0a10 10 0 1 0-20 0M9 9l6 6M15 9l-6 6")
            }
            "icons/circle-check.svg" => {
                stroke!("M2 12a10 10 0 1 0 20 0a10 10 0 1 0-20 0M7.5 12l3 3 6-6")
            }
            "icons/check.svg" => stroke!("M4 12l5 5 11-11"),
            "icons/loader.svg" => stroke!("M21 12a9 9 0 1 1-9-9"),
            "server" => stroke!(
                "M2 12a10 10 0 1 0 20 0a10 10 0 1 0-20 0M2 12h20M12 2C6 7 6 17 12 22C18 17 18 7 12 2Z"
            ),
            "group-presence" => stroke!(
                "M3 6a2 2 0 1 0 4 0a2 2 0 1 0-4 0M11 6h10M3 12a2 2 0 1 0 4 0a2 2 0 1 0-4 0M11 12h8M3 18a2 2 0 1 0 4 0a2 2 0 1 0-4 0M11 18h6"
            ),
            "members" => stroke!(
                "M4 7a4 4 0 1 0 8 0a4 4 0 1 0-8 0M1 21v-2a5 5 0 0 1 5-5h4a5 5 0 0 1 5 5v2M16 4a3.5 3.5 0 0 1 0 7M18 14q5 1 5 6v1"
            ),
            "plus" => stroke!("M5 12h14M12 5v14"),
            "inbox" => stroke!("M3 13L6 4h12l3 9v6H3ZM3 13h6l1 3h4l1-3h6"),
            "bookmark" => stroke!("M6 21V4q0-1 1-1h10q1 0 1 1v17l-6-4Z"),
            "pin" => stroke!("M15 3l6 6-3 1-4 4-1 5-8-8 5-1 4-4ZM3 21l6-6"),
            "account" => {
                stroke!("M8 7a4 4 0 1 0 8 0a4 4 0 1 0-8 0M4 21v-1a6 6 0 0 1 6-6h4a6 6 0 0 1 6 6v1")
            }
            "lock" => stroke!(
                "M7 10V7a5 5 0 0 1 10 0v3M6 10h12q2 0 2 2v7q0 2-2 2H6q-2 0-2-2v-7q0-2 2-2ZM12 15v1.5"
            ),
            "unlock" => stroke!(
                "M7 10V7a5 5 0 0 1 9.6-2M6 10h12q2 0 2 2v7q0 2-2 2H6q-2 0-2-2v-7q0-2 2-2ZM12 15v1.5"
            ),
            "settings" => stroke!(
                "M3 5h6M13 5h8M9 3v4h4V3ZM3 12h11M18 12h3M14 10v4h4v-4ZM3 19h3M10 19h11M6 17v4h4v-4Z"
            ),
            "eye" => stroke!("M2 12Q12-4 22 12Q12 28 2 12ZM9 12a3 3 0 1 0 6 0a3 3 0 1 0-6 0"),
            "hide" => stroke!(
                "M3 3l18 18M7 7Q4 9 2 12Q8 21 16 18M10 5Q17 4 22 12L19 16M9 10a3 3 0 0 0 5 5"
            ),
            "send" => stroke!("M3 10L21 3l-7 18-3-8-8-3ZM11 13L21 3"),
            "search" => stroke!("M3 10a7 7 0 1 0 14 0a7 7 0 1 0-14 0M15 15l6 6"),
            "close" | "icons/close.svg" => stroke!("M6 6l12 12M18 6L6 18"),
            "refresh" => stroke!("M20 10a8 8 0 1 0 0 5M20 4v6h-6"),
            "logout" => stroke!("M10 4H5q-2 0-2 2v12q0 2 2 2h5M9 12h12M16 7l5 5-5 5"),
            "older" => stroke!("M4 10a8 8 0 1 1 1 7M4 5v5h5M12 8v5l3 2"),
            "copy" => {
                stroke!("M8 8h11q2 0 2 2v9q0 2-2 2h-9q-2 0-2-2ZM5 16q-2 0-2-2V5q0-2 2-2h9q2 0 2 2")
            }
            "reply" => stroke!("M10 5L3 12l7 7v-4c5 0 9 1 11 5 0-8-4-11-11-11Z"),
            "forward" => stroke!("M14 5l7 7-7 7v-4c-5 0-9 1-11 5 0-8 4-11 11-11Z"),
            "edit" => stroke!("M4 15L16 3q1-1 2 0l3 3q1 1 0 2L9 20l-6 1ZM14 5l5 5M13 21h8"),
            "reaction" => {
                stroke!("M21 12a9 9 0 1 1-9-9M8.5 10v.5M15.5 10v.5M8 14q4 5 8 0M18 2v6M15 5h6")
            }
            "more" => stroke!(
                "M4.5 12a.75.75 0 1 0 1.5 0 .75.75 0 1 0-1.5 0M11.25 12a.75.75 0 1 0 1.5 0 .75.75 0 1 0-1.5 0M18 12a.75.75 0 1 0 1.5 0 .75.75 0 1 0-1.5 0"
            ),
            "link" => stroke!(
                "M10 13a5 5 0 0 0 7 0l3-3a5 5 0 0 0-7-7l-2 2M14 11a5 5 0 0 0-7 0l-3 3a5 5 0 0 0 7 7l2-2"
            ),
            "line-numbers" => stroke!(
                "M3 5l1-1v5M3 9h2M3 15a1.5 1.5 0 0 1 3 0c0 1-3 3-3 4h3M10 6h11M10 12h11M10 18h11"
            ),
            "wrap" => stroke!("M3 5h18M3 11h14a3.5 3.5 0 0 1 0 7h-5M15 15l-3 3 3 3M3 18h4"),
            "up" => stroke!("M12 20V4M5 11l7-7 7 7"),
            "select" => stroke!(
                "M4 6a2 2 0 0 1 2-2h8M20 11v7a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V6M9 11l3 3 9-10"
            ),
            "trash" => stroke!("M3 6h18M9 6V3h6v3M5 6l1 13q0 2 2 2h8q2 0 2-2l1-13M10 10v7M14 10v7"),
            "photo" => stroke!(
                "M5 4h14q2 0 2 2v12q0 2-2 2H5q-2 0-2-2V6q0-2 2-2ZM3 17l5-5 4 4 4-5 5 6M13 8h1"
            ),
            "back" => stroke!("M20 12H4M11 5l-7 7 7 7"),
            "down" => stroke!("M12 4v16M5 13l7 7 7-7"),
            "message" => {
                stroke!("M7 4h10q5 0 5 5v5q0 5-5 5H9l-6 3v-5q-1-1-1-3V9q0-5 5-5ZM7 10h10M7 14h6")
            }
            "error" => stroke!("M2 12a10 10 0 1 0 20 0a10 10 0 1 0-20 0M12 7v6M12 17v.2"),
            _ => return Ok(None),
        };
        Ok(Some(Cow::Borrowed(bytes)))
    }

    fn list(&self, _: &str) -> anyhow::Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}

pub(super) fn sync_theme(window: &mut Window, cx: &mut App) {
    Theme::sync_system_appearance(Some(window), cx);
    let theme = Theme::global_mut(cx);
    let dark = theme.is_dark();
    let color = |light, night| Hsla::from(rgb(if dark { night } else { light }));
    theme.radius = px(9.);
    theme.background = color(0xffffff, 0x1d1e2a);
    theme.foreground = color(0x212238, 0xf2f0ff);
    theme.muted = color(0xf4f5fb, 0x171823);
    theme.muted_foreground = color(0x666984, 0xabaec6);
    theme.border = color(0xe3e5f0, 0x333548);
    theme.input = color(0xd5d8e8, 0x46475d);
    theme.primary = color(0x6151d6, 0x7563e7);
    theme.primary_hover = color(0x5444bd, 0x806ff5);
    theme.primary_active = color(0x4837a6, 0x6452c7);
    theme.primary_foreground = white();
    theme.ring = color(0x8072e2, 0xa596ff);
    theme.caret = theme.ring;
    theme.link = color(0x5644c7, 0xbaafff);
    theme.accent = color(0xe8e5ff, 0x353055);
    theme.accent_foreground = color(0x3e328f, 0xe5deff);
    theme.list_hover = color(0xecedf6, 0x282939);
    theme.danger = color(0xb73750, 0xd44e65);
}

pub(super) fn row() -> Div {
    div().flex().items_center()
}

pub(super) fn col() -> Div {
    div().flex().flex_col()
}

pub(super) fn label(text: impl Into<SharedString>, size: f32, color: Hsla) -> Div {
    div()
        .text_size(px(size))
        .line_height(px(size + 6.))
        .text_color(color)
        .child(text.into())
}

pub(super) fn title(text: impl Into<SharedString>, size: f32, cx: &App) -> Div {
    label(text, size, cx.theme().foreground).font_weight(FontWeight::SEMIBOLD)
}

pub(super) fn icon(name: &'static str, size: f32, color: Hsla) -> Svg {
    svg()
        .path(name)
        .size(px(size))
        .flex_none()
        .text_color(color)
}

pub(super) fn tool(
    id: impl Into<ElementId>,
    path: &'static str,
    tip: impl Into<SharedString>,
) -> Button {
    Button::new(id)
        .ghost()
        .icon(Icon::default().path(path))
        .tooltip(tip)
}

pub(super) fn avatar(name: &str, id: &str, size: f32, cx: &App) -> Div {
    let first = name
        .trim()
        .trim_start_matches(['@', '!', '#'])
        .chars()
        .next()
        .unwrap_or('·');
    let hue = id
        .bytes()
        .fold(0u32, |v, b| v.wrapping_mul(31).wrapping_add(u32::from(b)))
        % 360;
    let dark = cx.theme().is_dark();
    let tint = |day, night| hsla(hue as f32 / 360., 0.52, if dark { night } else { day }, 1.);
    row()
        .justify_center()
        .size(px(size))
        .flex_none()
        .rounded_full()
        .bg(tint(0.92, 0.23))
        .text_color(tint(0.34, 0.8))
        .text_size(px(size * 0.42))
        .font_weight(FontWeight::SEMIBOLD)
        .child(first.to_uppercase().to_string())
}

pub(super) fn artwork(path: &'static str) -> Img {
    // A bare filename is a valid URI authority in GPUI. Explicitly request
    // the embedded bytes so the logo and illustration also work offline.
    img(ImageSource::Resource(Resource::Embedded(path.into())))
}

pub(super) fn brand(size: f32, color: Hsla) -> Div {
    row()
        .gap_2p5()
        .child(artwork("sable.png").size(px(size * 1.65)))
        .child(label("Sable Plus", size, color).font_weight(FontWeight::BOLD))
}
