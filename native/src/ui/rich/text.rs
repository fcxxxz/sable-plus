use super::*;
use std::{cell::Cell, ops::Range};

/// GPUI validates that every run starts and ends on a UTF-8 boundary and all
/// runs together cover the text, including unstyled whitespace and newlines.
pub(super) fn runs(
    text: &str,
    base: &TextRun,
    styled: impl IntoIterator<Item = (Range<usize>, TextRun)>,
) -> Vec<TextRun> {
    let mut result = Vec::new();
    let mut cursor = 0;
    for (range, mut run) in styled {
        if range.start < cursor || range.is_empty() || text.get(range.clone()).is_none() {
            continue;
        }
        if range.start > cursor {
            result.push(TextRun {
                len: range.start - cursor,
                ..base.clone()
            });
        }
        run.len = range.len();
        result.push(run);
        cursor = range.end;
    }
    if cursor < text.len() {
        result.push(TextRun {
            len: text.len() - cursor,
            ..base.clone()
        });
    }
    result
}

impl Renderer<'_> {
    pub(super) fn paragraph(
        &self,
        text: &str,
        spans: &[Span],
        quote: u8,
        heading: u8,
        path: &[usize],
    ) -> (Div, Pixels) {
        let theme = self.cx.theme();
        let size = match heading {
            1 => 22.,
            2 => 20.,
            3 => 18.,
            4..=6 => 16.,
            _ => 15.,
        };
        let mut base = self.window.text_style().to_run(text.len());
        base.color = if quote > 0 {
            theme.muted_foreground
        } else {
            self.color
        };
        if heading > 0 {
            base.font.weight = FontWeight::SEMIBOLD;
        }
        let mut targets = Vec::new();
        let decorated = spans.iter().map(|span| {
            let mut run = base.clone();
            if span.bold {
                run.font.weight = FontWeight::BOLD;
            }
            if span.italic {
                run.font.style = FontStyle::Italic;
            }
            if span.strike {
                run.strikethrough = Some(StrikethroughStyle {
                    thickness: px(1.),
                    color: None,
                });
            }
            if span.code {
                run.font.family = theme.mono_font_family.clone();
                run.background_color = Some(theme.foreground.opacity(0.09));
            }
            let url = span.link.as_deref().and_then(links::destination);
            if span.underline || url.is_some() {
                run.underline = Some(UnderlineStyle {
                    thickness: px(1.),
                    ..Default::default()
                });
            }
            if let Some(url) = url {
                run.color = theme.link;
                if self.interactive
                    && !span.range.is_empty()
                    && text.get(span.range.clone()).is_some()
                {
                    targets.push((span.range.clone(), url));
                }
            }
            (span.range.clone(), run)
        });
        let runs = runs(text, &base, decorated);
        let text: SharedString = text.to_owned().into();
        let indentation = if quote == 0 {
            px(0.)
        } else {
            px(8. * f32::from(quote.min(4)) + 2.)
        };
        let width = self.measure(text.clone(), size, &runs) + indentation;
        let paragraph = div()
            .w_full()
            .flex_none()
            .text_size(px(size))
            .line_height(px(size + 8.))
            .when(quote > 0, |s| {
                s.pl(indentation - px(2.))
                    .border_l_2()
                    .border_color(theme.ring)
            });
        let styled = StyledText::new(text).with_runs(runs);
        if targets.is_empty() {
            return (paragraph.child(styled), width);
        }
        // InteractiveText also emits clicks for the secondary button. Let
        // those reach the message context menu without opening a link.
        let primary = Rc::new(Cell::new(false));
        let capture = primary.clone();
        let target = self.target.clone();
        let path = path.to_vec();
        let targets = Rc::new(targets);
        let tips = targets.clone();
        let interactive = InteractiveText::new("rich-text", styled)
            .on_click(
                targets.iter().map(|(range, _)| range.clone()).collect(),
                move |index, w, cx| {
                    if primary.get()
                        && let Some((_, url)) = targets.get(index)
                    {
                        target.activate(&path, &Action::Link(url.clone()), w, cx);
                    }
                },
            )
            .tooltip(move |index, w, cx| {
                let (_, url) = tips.iter().find(|(range, _)| range.contains(&index))?;
                Some(
                    Tooltip::new(actions::excerpt(url.as_str()))
                        .max_w(px(360.))
                        .build(w, cx),
                )
            });
        (
            paragraph
                .capture_any_mouse_up(move |e, _, _| capture.set(e.button == MouseButton::Left))
                .child(interactive),
            width,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{StyledText, TextStyle, runs};

    #[test]
    fn styled_runs_cover_unstyled_gaps_and_ignore_invalid_byte_boundaries() {
        let text = "a猫😺\n尾";
        let base = TextStyle::default().to_run(text.len());
        let ranges = [1..4, 4..5, 4..8, 5..8, 9..99];
        let styles = runs(
            text,
            &base,
            ranges.into_iter().map(|range| (range, base.clone())),
        );
        assert_eq!(
            styles.iter().map(|s| s.len).collect::<Vec<_>>(),
            [1, 3, 4, 4]
        );
        let _ = StyledText::new(text).with_runs(styles);
    }
}
