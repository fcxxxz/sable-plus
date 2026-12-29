use super::*;
use url::Url;

/// Use the same canonical destination for the confirmation and the browser.
/// Reject ambiguous authority syntax that URL parsers otherwise normalize.
pub(in crate::ui) fn destination(raw: &str) -> Option<Url> {
    if raw
        .chars()
        .any(|ch| ch.is_control() || ch.is_whitespace() || ch == '\\')
    {
        return None;
    }
    if raw.starts_with("matrix:") && sable_plus_native::discovery::Address::parse(raw).is_ok() {
        return Url::parse(raw).ok();
    }
    let (scheme, rest) = raw.split_once("://")?;
    if !(scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http"))
        || rest.starts_with('/')
    {
        return None;
    }
    let url = Url::parse(raw).ok()?;
    (url.has_host() && url.username().is_empty() && url.password().is_none()).then_some(url)
}

pub(in crate::ui) fn confirm(url: &Url, window: &mut Window, cx: &mut App) {
    let origin = if url.scheme() == "matrix" {
        "Matrix".to_owned()
    } else {
        url.origin().ascii_serialization()
    };
    let address = url.as_str().to_owned();
    window.open_dialog(cx, move |dialog, _, cx| {
        let address = address.clone();
        let t = cx.theme().colors;
        dialog
            .confirm()
            .title("在浏览器中打开链接？")
            .child(
                col()
                    .gap_2()
                    .child(
                        label(origin.clone(), 15., t.foreground).font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(
                        div()
                            .id("link-address")
                            .max_h(px(144.))
                            .overflow_y_scroll()
                            .rounded_md()
                            .bg(t.muted)
                            .p_2()
                            .child(label(address.clone(), 13., t.muted_foreground).w_full()),
                    ),
            )
            .button_props(
                DialogButtonProps::default()
                    .cancel_text("取消")
                    .ok_text("打开链接"),
            )
            .on_ok(move |_, _, cx| {
                cx.open_url(&address);
                true
            })
    });
}

#[cfg(test)]
mod tests {
    use super::destination;

    #[test]
    fn external_links_show_the_canonical_destination_and_reject_other_schemes() {
        let link = destination("HTTPS://EXAMPLE.org:8443/路径?q=1#part").unwrap();
        assert_eq!(
            link.origin().ascii_serialization(),
            "https://example.org:8443"
        );
        assert!(link.as_str().ends_with("?q=1#part"));
        assert!(destination("http://localhost:8080/").is_some());
        for forbidden in [
            "//example.org",
            "/local",
            "javascript:alert(1)",
            "file:///private",
            "data:text/plain,test",
            "mxc://example.org/image",
            "https://one.org@two.org",
            "https://one.org\\@two.org",
            "http:\n//example.org",
            "https:///example.org",
        ] {
            assert!(destination(forbidden).is_none(), "{forbidden}");
        }
    }
}
