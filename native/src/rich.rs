//! A small native presentation model for the *sanitized* HTML exposed by
//! sable-core. No browser, scripts, remote image requests or arbitrary file URLs.
use html5ever::{parse_document, tendril::TendrilSink};
use markup5ever_rcdom::{Handle, NodeData, RcDom};
use sable_core::ruma::MxcUri;
use std::{collections::HashMap, ops::Range, sync::Arc};
use tokio::{sync::Semaphore, task::JoinSet};

use crate::syntax::{Paint, highlight};

const MAX_HTML: usize = 256 * 1024;
const DEPTH: usize = 20;
const LIMIT: usize = 512;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Span {
    pub range: Range<usize>,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub code: bool,
    pub link: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Block {
    Text {
        text: String,
        spans: Vec<Span>,
        quote: u8,
        heading: u8,
    },
    Image {
        source: String,
        alt: String,
        link: Option<String>,
    },
    Code {
        code: String,
        language: String,
        paint: Vec<Paint>,
    },
    Spoiler {
        reason: String,
        blocks: Vec<Block>,
    },
    Rule,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RichBody {
    pub blocks: Vec<Block>,
}

pub(crate) fn bridge_placeholder(sender: &str, body: &str, html: &str) -> bool {
    sender.starts_with("@pylon_")
        && body.trim() == "[Chat History]"
        && matches!(
            html.trim(),
            "" | "[Chat History]"
                | "<p>[Chat History]</p>"
                | "<span data-plain-body>[Chat History]</span>"
        )
}

pub(crate) fn tag(node: &Handle) -> &str {
    match &node.data {
        NodeData::Element { name, .. } => name.local.as_ref(),
        _ => "",
    }
}

pub(crate) fn attribute(node: &Handle, key: &str) -> Option<String> {
    let NodeData::Element { attrs, .. } = &node.data else {
        return None;
    };
    attrs
        .borrow()
        .iter()
        .find(|a| a.name.local.as_ref() == key)
        .map(|a| a.value.to_string())
}

fn code_text(node: &Handle, depth: usize, out: &mut String) -> Option<()> {
    if depth > DEPTH {
        return None;
    }
    if attribute(node, "data-mx-spoiler").is_some() {
        out.push_str("[隐藏内容]");
    } else if let NodeData::Text { contents } = &node.data {
        out.push_str(&contents.borrow());
    } else if tag(node) == "br" {
        out.push('\n');
    } else {
        for child in node.children.borrow().iter() {
            code_text(child, depth + 1, out)?;
        }
    }
    Some(())
}

#[derive(Default)]
struct Builder {
    blocks: Vec<Block>,
    text: String,
    spans: Vec<Span>,
    quote: u8,
    heading: u8,
    lists: Vec<Option<usize>>,
}

impl Builder {
    fn append(&mut self, text: &str, style: &Span) {
        let start = self.text.len();
        self.text.push_str(text);
        if start != self.text.len() && style != &Span::default() {
            self.spans.push(Span {
                range: start..self.text.len(),
                ..style.clone()
            });
        }
    }
    fn flush(&mut self) {
        if !self.text.trim().is_empty() {
            self.blocks.push(Block::Text {
                text: std::mem::take(&mut self.text),
                spans: std::mem::take(&mut self.spans),
                quote: self.quote,
                heading: self.heading,
            });
        } else {
            self.text.clear();
            self.spans.clear();
        }
    }

    fn walk(
        &mut self,
        node: &Handle,
        style: &Span,
        depth: usize,
        budget: &mut usize,
    ) -> Option<()> {
        if depth > DEPTH || self.blocks.len() >= LIMIT {
            return None;
        }
        *budget = budget.checked_sub(1)?;
        if let NodeData::Text { contents } = &node.data {
            self.append(&contents.borrow(), style);
            return Some(());
        }
        let element = tag(node);
        if matches!(
            element,
            "head"
                | "script"
                | "style"
                | "mx-reply"
                | "iframe"
                | "object"
                | "template"
                | "noscript"
        ) {
            return Some(());
        }
        if let Some(reason) = attribute(node, "data-mx-spoiler") {
            self.flush();
            let mut inner = Builder::default();
            for child in node.children.borrow().iter() {
                inner.walk(child, style, depth + 1, budget)?;
            }
            inner.flush();
            self.blocks.push(Block::Spoiler {
                reason,
                blocks: inner.blocks,
            });
            return Some(());
        }
        match element {
            "pre" => {
                self.flush();
                let code_tag = node
                    .children
                    .borrow()
                    .iter()
                    .find(|c| tag(c) == "code")
                    .cloned();
                let class = code_tag
                    .as_ref()
                    .and_then(|c| attribute(c, "class"))
                    .or_else(|| attribute(node, "class"))
                    .unwrap_or_default();
                let language = class
                    .split_whitespace()
                    .find_map(|c| {
                        c.strip_prefix("language-")
                            .or_else(|| c.strip_prefix("lang-"))
                    })
                    .filter(|s| {
                        s.len() <= 64
                            && s.chars().all(|c| {
                                c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '_' | '#')
                            })
                    })
                    .unwrap_or("")
                    .to_owned();
                let mut code = String::new();
                code_text(node, depth, &mut code)?;
                self.blocks.push(Block::Code {
                    code,
                    language,
                    paint: vec![],
                });
                return Some(());
            }
            "br" => {
                self.append("\n", style);
                return Some(());
            }
            "hr" => {
                self.flush();
                self.blocks.push(Block::Rule);
                return Some(());
            }
            "img" => {
                let source = attribute(node, "src").unwrap_or_default();
                let alt = attribute(node, "alt")
                    .filter(|s| !s.is_empty())
                    .or_else(|| attribute(node, "title"))
                    .unwrap_or_else(|| "图片".into());
                if attribute(node, "data-mx-emoticon").is_none()
                    && <&MxcUri>::from(source.as_str()).is_valid()
                {
                    self.flush();
                    self.blocks.push(Block::Image {
                        source,
                        alt,
                        link: style.link.clone(),
                    });
                } else {
                    self.append(&alt, style);
                }
                return Some(());
            }
            _ => {}
        }
        let block = matches!(
            element,
            "p" | "div"
                | "blockquote"
                | "ul"
                | "ol"
                | "li"
                | "h1"
                | "h2"
                | "h3"
                | "h4"
                | "h5"
                | "h6"
                | "tr"
                | "dt"
                | "dd"
        );
        if block {
            self.flush();
        }
        let mut next = style.clone();
        let (quote, heading) = (self.quote, self.heading);
        match element {
            "a" => {
                next.link = attribute(node, "href").filter(|href| href.len() <= 4096);
            }
            "strong" | "b" | "th" => next.bold = true,
            "i" | "em" => next.italic = true,
            "s" | "del" | "strike" => next.strike = true,
            "u" | "ins" => next.underline = true,
            "code" | "kbd" => next.code = true,
            "blockquote" => self.quote = self.quote.saturating_add(1),
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                self.heading = element[1..].parse().unwrap_or(0)
            }
            "ol" => self.lists.push(Some(
                attribute(node, "start")
                    .and_then(|a| a.parse().ok())
                    .unwrap_or(1),
            )),
            "ul" => self.lists.push(None),
            "li" => {
                self.text
                    .push_str(&"  ".repeat(self.lists.len().saturating_sub(1)));
                if let Some(Some(n)) = self.lists.last_mut() {
                    self.text.push_str(&format!("{n}. "));
                    *n = n.saturating_add(1);
                } else {
                    self.text.push_str("• ");
                }
            }
            "td" if !self.text.is_empty() => self.text.push_str("  │  "),
            _ => {}
        }
        for child in node.children.borrow().iter() {
            self.walk(child, &next, depth + 1, budget)?;
        }
        if block {
            self.flush();
        }
        if matches!(element, "ul" | "ol") {
            self.lists.pop();
        }
        self.quote = quote;
        self.heading = heading;
        Some(())
    }
}

pub(crate) fn parse(html: &str) -> Option<RichBody> {
    if html.is_empty() || html.len() > MAX_HTML || sable_model::html::nests_too_deeply(html) {
        return None;
    }
    let dom = parse_document(RcDom::default(), Default::default()).one(html);
    let mut builder = Builder::default();
    let mut budget = 8192;
    builder.walk(&dom.document, &Span::default(), 0, &mut budget)?;
    builder.flush();
    fn total(blocks: &[Block]) -> usize {
        blocks.len()
            + blocks
                .iter()
                .map(|b| match b {
                    Block::Spoiler { blocks, .. } => total(blocks),
                    _ => 0,
                })
                .sum::<usize>()
    }
    if builder.blocks.is_empty() || total(&builder.blocks) > LIMIT {
        return None;
    }
    Some(RichBody {
        blocks: builder.blocks,
    })
}

fn has_code(blocks: &[Block]) -> bool {
    blocks.iter().any(|block| match block {
        Block::Code { language, .. } => !language.is_empty(),
        Block::Spoiler { blocks, .. } => has_code(blocks),
        _ => false,
    })
}

fn color(blocks: &mut [Block]) {
    for block in blocks {
        match block {
            Block::Code {
                paint,
                code,
                language,
            } => *paint = highlight(code, language),
            Block::Spoiler { blocks, .. } => color(blocks),
            _ => {}
        }
    }
}

fn has_image(blocks: &[Block], mxc: &str) -> bool {
    blocks.iter().any(|block| match block {
        Block::Image {
            source, link: None, ..
        } => source == mxc,
        Block::Spoiler { blocks, .. } => has_image(blocks, mxc),
        _ => false,
    })
}

pub(crate) fn inline_image(html: &str, source: &str) -> bool {
    <&MxcUri>::from(source).is_valid() && parse(html).is_some_and(|b| has_image(&b.blocks, source))
}

// One cache per subscription. Dropping a timeline cancels any queued jobs and
// prevents a late highlight from being applied to a different room or session.
#[derive(Default)]
pub(crate) struct Cache {
    bodies: HashMap<Arc<str>, Option<Arc<RichBody>>>,
    jobs: JoinSet<(Arc<str>, Arc<RichBody>)>,
}

impl Cache {
    pub fn project(&mut self, html: &str) -> Option<Arc<RichBody>> {
        if html.is_empty() || html.len() > MAX_HTML {
            return None;
        }
        if let Some(plain) = html
            .strip_prefix("<span data-plain-body>")
            .and_then(|s| s.strip_suffix("</span>"))
            && !plain.contains('<')
        {
            return None;
        }
        if let Some(body) = self.bodies.get(html) {
            return body.clone();
        }
        let key = Arc::<str>::from(html);
        let body = parse(html).map(Arc::new);
        if let Some(parsed) = &body
            && has_code(&parsed.blocks)
        {
            static SLOTS: Semaphore = Semaphore::const_new(2);
            let mut work = parsed.as_ref().clone();
            let key = key.clone();
            let fallback = parsed.clone();
            self.jobs.spawn(async move {
                let Ok(permit) = SLOTS.acquire().await else {
                    return (key, fallback);
                };
                let painted = tokio::task::spawn_blocking(move || {
                    let _permit = permit;
                    color(&mut work.blocks);
                    Arc::new(work)
                });
                let result = painted.await.unwrap_or(fallback);
                (key, result)
            });
        }
        self.bodies.insert(key, body.clone());
        body
    }

    pub fn prune(&mut self, present: &std::collections::HashSet<&str>) {
        self.bodies.retain(|key, _| present.contains(key.as_ref()));
    }

    pub async fn finish(&mut self) {
        while !self.jobs.is_empty() {
            if let Some(Ok((key, updated))) = self.jobs.join_next().await
                && let Some(Some(entry)) = self.bodies.get_mut(&key)
                && **entry != *updated
            {
                *entry = updated;
                return;
            }
        }
        std::future::pending::<()>().await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sable_core::matrix_html::display_html;

    #[test]
    fn only_empty_pylon_records_become_a_notice() {
        let sender = "@pylon_42:example.org";
        let text = "[Chat History]";
        let plain = display_html(text, None);
        assert!(bridge_placeholder(sender, text, &plain));
        assert!(!bridge_placeholder("@friend:example.org", text, &plain));
        let linked = display_html(
            text,
            Some("<p><a href=\"https://example.org/record\">[Chat History]</a></p>"),
        );
        assert!(!bridge_placeholder(sender, text, &linked));
        let rich = parse(&linked).unwrap();
        assert!(
            matches!(&rich.blocks[..],[Block::Text{spans,..}] if spans[0].link.as_deref()==Some("https://example.org/record"))
        );
        assert!(!bridge_placeholder(
            sender,
            text,
            "<blockquote>聊天内容</blockquote>"
        ));
    }

    #[test]
    fn sanitized_inline_media_never_turns_links_and_emoji_into_viewer_items() {
        let source = "mxc://example.org/photo";
        let html = display_html(
            "照片",
            Some("<p><img src=\"mxc://example.org/photo\" alt=\"照片\"></p>"),
        );
        assert!(inline_image(&html, source));
        assert!(!inline_image(&html, "mxc://example.org/other"));
        assert!(!inline_image(
            "<img src=\"file:///tmp/photo.png\">",
            "file:///tmp/photo.png"
        ));
        assert!(!inline_image(
            "<img src=\"https://example.org/photo.png\">",
            "https://example.org/photo.png"
        ));
        assert!(!inline_image(
            "<img src=\"mxc://example.org/photo\" data-mx-emoticon alt=\"hi\">",
            source
        ));
        assert!(!inline_image(
            "<a href=\"https://example.org\"><img src=\"mxc://example.org/photo\"></a>",
            source
        ));
    }

    #[test]
    fn nested_markup_preserves_utf8_and_skips_the_native_reply_fallback() {
        let rich=parse("<mx-reply>skip</mx-reply><blockquote><p>文<b>字<i>体</i></b> &amp; <code>code</code></p></blockquote><span data-mx-spoiler=\"结局\"><b>答案</b></span>").unwrap();
        let Block::Text {
            text, spans, quote, ..
        } = &rich.blocks[0]
        else {
            panic!()
        };
        assert_eq!(text, "文字体 & code");
        assert_eq!(*quote, 1);
        assert!(
            spans
                .iter()
                .any(|span| span.bold && span.italic && &text[span.range.clone()] == "体")
        );
        assert!(
            spans
                .iter()
                .any(|span| span.code && &text[span.range.clone()] == "code")
        );
        assert!(
            matches!(&rich.blocks[1],Block::Spoiler{reason,blocks} if reason=="结局" && blocks.len()==1)
        );
        let embedded =
            parse("<pre><code><span data-mx-spoiler>secret</span></code></pre>").unwrap();
        assert!(matches!(&embedded.blocks[0],Block::Code{code,..} if !code.contains("secret")));
    }

    #[test]
    fn pathological_html_does_not_expand_without_limit() {
        assert!(parse(&"x".repeat(MAX_HTML + 1)).is_none());
        assert!(parse(&format!("{}x{}", "<b>".repeat(32), "</b>".repeat(32))).is_none());
        assert!(parse(&"<hr>".repeat(513)).is_none());
    }

    #[tokio::test]
    async fn markdown_goes_through_the_shared_model_then_highlights_off_thread() {
        let content = sable_model::markdown::markdown_to_content(
            "**示例**\n\n```rust\nfn main() { println!(\"牛奶 & 茶\"); }\n```",
            &[],
            None,
        );
        let html = display_html(&content.body, content.formatted_body.as_deref());
        let mut cache = Cache::default();
        let plain = cache.project(&html).unwrap();
        assert!(matches!(&plain.blocks[0],Block::Text{spans,..} if spans[0].bold));
        assert!(
            matches!(&plain.blocks[1],Block::Code{code,language,paint} if language=="rust" && code.contains("牛奶 & 茶") && paint.is_empty()),
            "{plain:?}"
        );
        tokio::time::timeout(std::time::Duration::from_secs(12), cache.finish())
            .await
            .unwrap();
        let painted = cache.project(&html).unwrap();
        assert!(matches!(&painted.blocks[1],Block::Code{paint,..} if !paint.is_empty()));
        assert!(Arc::ptr_eq(&painted, &cache.project(&html).unwrap()));
        cache.prune(&Default::default());
        assert!(cache.bodies.is_empty());
    }
}
