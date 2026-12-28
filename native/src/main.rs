#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod ui;

use gpui::{prelude::*, *};
use gpui_component::{Root, input::Enter};
use sable_plus_native::bridge::start;
use ui::{Assets, CloseSearch, Desktop, FindMessages, FindRoom, OpenSearchResult};

actions!(sable_plus, [Quit]);

fn shortcuts() -> Vec<KeyBinding> {
    vec![
        KeyBinding::new("secondary-q", Quit, None),
        KeyBinding::new("secondary-k", FindRoom, Some("SableWorkspace")),
        KeyBinding::new("secondary-f", FindMessages, Some("SableWorkspace")),
        KeyBinding::new("secondary-f", FindMessages, Some("SableWorkspace > Input")),
        KeyBinding::new("secondary-f", FindMessages, Some("SableComposer > Input")),
        KeyBinding::new(
            "secondary-enter",
            OpenSearchResult,
            Some("SableHistory > Input"),
        ),
        KeyBinding::new("escape", CloseSearch, Some("SableWorkspace")),
        KeyBinding::new("escape", CloseSearch, Some("SableHistory > Input")),
        KeyBinding::new(
            "shift-enter",
            Enter { secondary: true },
            Some("SableComposer > Input"),
        ),
    ]
}

fn main() {
    let (tx, rx, worker) = start();
    Application::new().with_assets(Assets).run(move |cx| {
        gpui_component::init(cx);
        // NSApplication may terminate without returning from run. Join the core
        // here, before GPUI applies its timeout to asynchronous quit handlers.
        let mut worker = Some(worker);
        cx.on_app_quit(move |_| {
            drop(worker.take());
            std::future::ready(())
        })
        .detach();
        cx.bind_keys(shortcuts());
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        let bounds = Bounds::centered(None, size(px(1140.), px(760.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(540.), px(520.))),
                titlebar: Some(TitlebarOptions {
                    title: Some("Sable Plus Native".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            move |window, cx| {
                let view = cx.new(|cx| Desktop::new(tx, rx, window, cx));
                cx.new(|cx| Root::new(view, window, cx))
            },
        )
        .expect("无法打开 Sable Plus 窗口");
        cx.activate(true);
    });
}

#[cfg(test)]
mod tests {
    use super::{CloseSearch, Enter, FindMessages, FindRoom, OpenSearchResult, shortcuts};
    use gpui::{Action, KeyBinding, KeyContext, Keymap, Keystroke};
    use gpui_component::input::Search;

    #[test]
    fn chat_shortcuts_take_precedence_in_the_composer_but_not_at_login() {
        let mut map = Keymap::new(vec![
            KeyBinding::new("secondary-f", Search, Some("Input")),
            KeyBinding::new("secondary-enter", Enter { secondary: true }, Some("Input")),
            KeyBinding::new("escape", gpui_component::input::Escape, Some("Input")),
        ]);
        map.add_bindings(shortcuts());
        let check = |key: &str, contexts: &[&str], expected: &dyn Action| {
            let contexts: Vec<_> = contexts
                .iter()
                .map(|name| KeyContext::parse(name).unwrap())
                .collect();
            let (matched, pending) =
                map.bindings_for_input(&[Keystroke::parse(key).unwrap()], &contexts);
            assert!(!pending);
            assert!(matched[0].action().partial_eq(expected));
        };
        let chat = ["Root", "SableWorkspace", "SableComposer", "Input"];
        check("secondary-f", &chat, &FindMessages);
        check(
            "secondary-f",
            &["Root", "SableWorkspace", "Input"],
            &FindMessages,
        );
        check("secondary-k", &chat, &FindRoom);
        check("shift-enter", &chat, &Enter { secondary: true });
        check("secondary-f", &["Root", "Input"], &Search);
        let search = ["Root", "SableWorkspace", "SableHistory", "Input"];
        check("secondary-enter", &search, &OpenSearchResult);
        check("secondary-enter", &chat, &Enter { secondary: true });
        check("escape", &search, &CloseSearch);
        check("escape", &["Root", "SableWorkspace"], &CloseSearch);
    }
}
