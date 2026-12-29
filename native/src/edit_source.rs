//! Reconstruct a source string only if the same Sable composer and sanitizer
//! can reproduce the original rich content. Plain Matrix fallbacks may hide
//! spoilers, links or entire images, so they are not safe edit sources.
use html5ever::{parse_document, tendril::TendrilSink};
use markup5ever_rcdom::{Handle, NodeData, RcDom};
use sable_core::matrix_html::display_html;
use sable_model::markdown::markdown_to_content;

use crate::rich::{attribute, tag};

fn renders_as(candidate: &str, html: &str) -> bool {
    let result = markdown_to_content(candidate, &[], None);
    display_html(&result.body, result.formatted_body.as_deref()) == html
}

pub(crate) fn restore(plain: &str, html: &str) -> Option<String> {
    if html.is_empty() || html.starts_with("<span data-plain-body>") {
        return Some(plain.to_owned());
    }
    if html.len() > 256 * 1024 || sable_model::html::nests_too_deeply(html) {
        return None;
    }
    if renders_as(plain, html) {
        return Some(plain.to_owned());
    }
    let doc = parse_document(RcDom::default(), Default::default()).one(html);
    let source = convert(&doc.document, 0)?;
    let source = source.trim();
    (!source.is_empty() && renders_as(source, html)).then(|| source.into())
}

fn convert(node: &Handle, depth: usize) -> Option<String> {
    if depth > 20 {
        return None;
    }
    if let NodeData::Text { contents } = &node.data {
        return Some(contents.borrow().to_string());
    }
    let mut inner = String::new();
    for child in node.children.borrow().iter() {
        inner.push_str(&convert(child, depth + 1)?);
    }
    Some(match tag(node) {
        "" | "html" | "body" | "head" => inner,
        "p" => format!("{inner}\n\n"),
        "br" => "\n".into(),
        "strong" | "b" => format!("**{inner}**"),
        "em" | "i" => format!("*{inner}*"),
        "s" | "del" => format!("~~{inner}~~"),
        "span" if attribute(node, "data-mx-spoiler").as_deref() == Some("") => {
            format!("||{inner}||")
        }
        "a" => format!("[{inner}]({})", attribute(node, "href")?),
        "blockquote" => {
            inner
                .trim_end()
                .lines()
                .map(|line| format!("> {line}\n"))
                .collect::<String>()
                + "\n"
        }
        "code" if !inner.contains('`') => format!("`{inner}`"),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render(s: &str) -> (String, String) {
        let result = markdown_to_content(s, &[], None);
        let html = display_html(&result.body, result.formatted_body.as_deref());
        (result.body, html)
    }

    #[test]
    fn a_spoiler_survives_an_edit_to_the_surrounding_message() {
        let (plain, html) = render("开头 ||秘密|| 结尾");
        assert!(!plain.contains("秘密"));
        let source = restore(&plain, &html).unwrap_or_else(|| panic!("{html}"));
        assert!(source.contains("||秘密||"));
        let (body, changed) = render(&format!("{source}。"));
        assert!(changed.contains("秘密") && changed.contains("data-mx-spoiler"));
        assert!(body.ends_with("结尾。") && !body.contains("秘密"));
    }

    #[test]
    fn reject_lossy_edits_and_keep_original_markdown_when_possible() {
        assert!(
            restore(
                "占位",
                "<img src=\"mxc://example.org/secret\" alt=\"占位\">"
            )
            .is_none()
        );
        assert!(
            restore("link", "<a href=\"https://example.org/private\">link</a>")
                .is_none_or(|md| md.contains("https://example.org/private"))
        );
        let s = "**格式** 与 [链接](https://example.org/)";
        let (plain, html) = render(s);
        assert_eq!(restore(&plain, &html).as_deref(), Some(s));
    }
}
