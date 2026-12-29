use super::*;
use gpui_component::Selectable;
use sable_plus_native::syntax::Paint;
use std::{fmt::Write, ops::Range};

// Match the conversation's initial code preview. Expansion and wrapping are
// per block and never affect the original source copied to the clipboard.
const PREVIEW: usize = 14;

struct Display {
    text: String,
    colors: Vec<(Range<usize>, Hsla)>,
}

fn display(
    code: &str,
    marks: &[Paint],
    numbering: Option<Hsla>,
    dark: bool,
    count: usize,
    expanded: bool,
) -> Display {
    let mut text = String::new();
    let mut colors = Vec::new();
    let digits = count.to_string().len().max(2);
    let limit = if expanded { count } else { PREVIEW.min(count) };
    let mut offset = 0;
    let mut marks = marks.iter().peekable();
    for (i, line) in code.split('\n').take(limit).enumerate() {
        if i > 0 {
            text.push('\n');
        }
        if let Some(color) = numbering {
            let start = text.len();
            let _ = write!(text, "{:>digits$}  ", i + 1);
            colors.push((start..text.len(), color));
        }
        let start = text.len();
        let line_text = line.strip_suffix('\r').unwrap_or(line);
        let end = offset + line_text.len();
        text.push_str(line_text);
        // A token (especially a block comment) may straddle line endings.
        // Split the paint at those boundaries so it never colors the numbers.
        while let Some(mark) = marks.peek() {
            if mark.range.start >= end {
                break;
            }
            let left = mark.range.start.max(offset);
            let right = mark.range.end.min(end);
            if left < right {
                let color = if dark { mark.dark } else { mark.light };
                colors.push((
                    (start + left - offset)..(start + right - offset),
                    rgb(color).into(),
                ));
            }
            if mark.range.end > end {
                break;
            }
            marks.next();
        }
        offset += line.len() + 1;
    }
    Display { text, colors }
}

impl Renderer<'_> {
    pub(super) fn code(
        &self,
        source: &str,
        language: &str,
        paint: &[Paint],
        options: Options,
        path: &[usize],
    ) -> (Div, Pixels) {
        let t = self.cx.theme();
        let count = source
            .strip_suffix('\n')
            .unwrap_or(source)
            .split('\n')
            .count();
        let numbered = (count > 1) != options.toggle_numbers;
        let wrap = language.is_empty() != options.toggle_wrap;
        let expanded = options.visible;
        let display = display(
            source,
            paint,
            numbered.then_some(t.muted_foreground),
            t.is_dark(),
            count,
            expanded,
        );
        let mut base = self.window.text_style().to_run(display.text.len());
        base.font = font(t.mono_font_family.clone());
        base.color = t.foreground;
        let styled = display.colors.into_iter().map(|(range, color)| {
            (
                range,
                TextRun {
                    color,
                    ..base.clone()
                },
            )
        });
        let runs = text::runs(&display.text, &base, styled);
        let text: SharedString = display.text.into();
        let width = self.measure(text.clone(), 13., &runs).max(px(1.));
        let body = div()
            .flex_none()
            .min_h(px(20.))
            .text_size(px(13.))
            .line_height(px(20.))
            .when(wrap, |s| s.w_full())
            .when(!wrap, |s| s.w(width).whitespace_nowrap())
            .child(StyledText::new(text).with_runs(runs));
        let language = if language.is_empty() {
            "代码"
        } else {
            language
        };
        let button = |name: &'static str, hint: &'static str, action| {
            tool(name, name, hint)
                .xsmall()
                .tab_stop(self.interactive)
                .disabled(!self.interactive)
                .on_click(self.target.click(path, action))
        };
        let bar = row()
            .flex_none()
            .px_2()
            .py_1()
            .gap_1()
            .bg(t.foreground.opacity(0.05))
            .child(
                label(language.to_owned(), 12., t.muted_foreground)
                    .font_weight(FontWeight::MEDIUM)
                    .flex_1()
                    .min_w_0()
                    .truncate(),
            )
            .child(
                button(
                    "line-numbers",
                    if numbered {
                        "隐藏行号"
                    } else {
                        "显示行号"
                    },
                    Action::Numbers,
                )
                .selected(numbered),
            )
            .child(
                button(
                    "wrap",
                    if wrap {
                        "关闭自动换行"
                    } else {
                        "自动换行"
                    },
                    Action::Wrap,
                )
                .selected(wrap),
            )
            .child(button("copy", "复制完整代码", Action::Copy));
        let code = col()
            .w_full()
            .flex_none()
            .rounded_lg()
            .overflow_hidden()
            .bg(t.background)
            .border_1()
            .border_color(t.border)
            .child(bar)
            .child(
                div().px_2().py_1p5().w_full().child(
                    row()
                        .id("code-scroll")
                        .w_full()
                        .min_w_0()
                        .when(!wrap, |s| s.overflow_x_scroll())
                        .child(body),
                ),
            )
            .when(count > PREVIEW, |s| {
                let (glyph, title) = if expanded {
                    ("up", "收起代码".to_owned())
                } else {
                    ("down", format!("展开剩余 {} 行", count - PREVIEW))
                };
                s.child(
                    row()
                        .justify_center()
                        .border_t_1()
                        .border_color(t.border)
                        .child(
                            tool("expand-code", glyph, title.clone())
                                .small()
                                .label(title)
                                .w_full()
                                .tab_stop(self.interactive)
                                .text_color(t.link)
                                .disabled(!self.interactive)
                                .on_click(self.target.click(path, Action::Visibility)),
                        ),
                )
            });
        let header = (self.width(language, 12.) + px(108.)).clamp(px(170.), px(260.));
        (code, (width + px(20.)).max(header))
    }
}

#[cfg(test)]
mod tests {
    use super::{PREVIEW, Paint, display, rgb};

    #[test]
    fn syntax_ranges_skip_number_gutters_and_follow_multibyte_text_across_lines() {
        let raw = "猫\r\n🐾\n";
        let marks = [Paint {
            range: 0..raw.len(),
            light: 0x112233,
            dark: 0xabcdef,
        }];
        let dark = display(raw, &marks, Some(rgb(0x999999).into()), true, 2, false);
        assert_eq!(dark.text, " 1  猫\n 2  🐾");
        let tokens = dark
            .colors
            .iter()
            .filter(|(_, c)| *c == rgb(0xabcdef).into())
            .map(|(r, _)| &dark.text[r.clone()])
            .collect::<Vec<_>>();
        assert_eq!(tokens, ["猫", "🐾"]);
        let light = display(raw, &marks, None, false, 2, false);
        assert_eq!(light.text, "猫\n🐾");
        assert!(light.colors.iter().all(|(_, c)| *c == rgb(0x112233).into()));
    }

    #[test]
    fn preview_and_expansion_leave_the_source_intact() {
        let raw = "a\n\n".repeat(PREVIEW);
        let count = PREVIEW * 2;
        let short = display(&raw, &[], None, false, count, false);
        let expanded = display(&raw, &[], None, false, count, true);
        assert_eq!(short.text.split('\n').count(), PREVIEW);
        assert_eq!(expanded.text, raw.strip_suffix('\n').unwrap());
    }
}
