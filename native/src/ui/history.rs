mod panel;

use super::*;
use sable_plus_native::bridge::{SearchHit, SearchOrder, SearchRequest};

pub(super) use panel::open_button;

pub(super) struct History {
    query: Entity<InputState>,
    sender: Entity<InputState>,
    all_rooms: bool,
    order: SearchOrder,
    server: bool,
    results: Results,
    scroll: ScrollHandle,
}

struct Page {
    index: u32,
    hits: Vec<SearchHit>,
    more: bool,
}

#[derive(Default)]
struct Results {
    pending: Option<(u64, u32)>,
    pages: Vec<Page>,
    current: usize,
    seen: std::collections::HashSet<(String, String)>,
    stale: bool,
    error: Option<(u32, String)>,
}

impl Results {
    fn page(&self) -> Option<&Page> {
        self.pages.get(self.current)
    }

    fn revisit(&mut self, index: u32) -> bool {
        if self.pending.is_some() || index as usize >= self.pages.len() {
            return false;
        }
        self.error = None;
        self.current = index as usize;
        true
    }

    fn complete(
        &mut self,
        token: u64,
        hits: Vec<SearchHit>,
        more: bool,
        error: Option<String>,
    ) -> bool {
        let Some((current, index)) = self.pending else {
            return false;
        };
        if current != token {
            return false;
        }
        self.pending = None;
        self.error = error.map(|message| (index, message));
        if self.error.is_some() {
            return false;
        }
        // Keep earlier pages on a failed fetch and allow instant navigation
        // back. A newly indexed message can shift offsets between requests.
        if index == 0 {
            self.pages.clear();
            self.seen.clear();
            self.stale = false;
        } else if index as usize != self.pages.len() {
            return false;
        }
        let mut hits = hits;
        hits.retain(|hit| self.seen.insert((hit.room.clone(), hit.event.clone())));
        self.current = self.pages.len();
        self.pages.push(Page { index, hits, more });
        true
    }
}

impl History {
    pub fn new(window: &mut Window, cx: &mut Context<Desktop>) -> Self {
        let query = cx.new(|cx| InputState::new(window, cx).placeholder("搜索消息内容"));
        let sender =
            cx.new(|cx| InputState::new(window, cx).placeholder("发送者 ID（可选） @用户:服务器"));
        for input in [&query, &sender] {
            cx.subscribe_in(input, window, |this, _, event: &InputEvent, w, cx| {
                let Screen::Chat(chat) = &mut this.screen else {
                    return;
                };
                match event {
                    InputEvent::Change => {
                        chat.history.clear_results();
                        cx.notify();
                    }
                    InputEvent::PressEnter { .. } => this.run_search(0, w, cx),
                    _ => {}
                }
            })
            .detach();
        }
        Self {
            query,
            sender,
            all_rooms: false,
            order: SearchOrder::Recent,
            server: false,
            results: Results::default(),
            scroll: ScrollHandle::new(),
        }
    }

    fn clear_results(&mut self) {
        self.results = Results::default();
        self.server = false;
    }

    pub fn coverage_changed(&mut self) {
        self.results.stale |= self.results.page().is_some();
    }

    pub fn stop(&mut self) {
        self.results.pending = None;
    }

    pub fn changed_room(&mut self) {
        if !self.all_rooms {
            self.clear_results();
        }
    }

    pub fn results(&mut self, token: u64, hits: Vec<SearchHit>, more: bool, error: Option<String>) {
        if self.results.complete(token, hits, more, error) {
            self.scroll.set_offset(point(px(0.), px(0.)));
        }
    }

    fn scope<'a>(&self, chat: &'a Workspace) -> Option<&'a Room> {
        if self.all_rooms {
            return None;
        }
        let active = chat.selected.as_ref()?;
        chat.rooms.iter().find(|room| room.id == active.id)
    }

    fn server_available(&self, chat: &Workspace, cx: &App) -> bool {
        self.order != SearchOrder::Oldest
            && !self.query.read(cx).value().trim().is_empty()
            && self
                .scope(chat)
                .is_some_and(|room| room.encrypted == Some(false))
    }

    fn empty(&self, cx: &App) -> bool {
        self.query.read(cx).value().trim().is_empty()
            && self.sender.read(cx).value().trim().is_empty()
    }
}

impl Desktop {
    pub(super) fn show_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Screen::Chat(chat) = &mut self.screen else {
            return;
        };
        if chat.stopped || chat.signing_out {
            return;
        }
        if chat.selected.is_none() {
            chat.history.all_rooms = true;
        }
        chat.drawer.show(Panel::History);
        chat.history.query.update(cx, |s, cx| s.focus(window, cx));
        cx.notify();
    }

    fn jump_to_first(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Screen::Chat(chat) = &self.screen else {
            return;
        };
        let results = &chat.history.results;
        if results.pending.is_some() || results.error.is_some() {
            return;
        }
        if let Some(hit) = results.page().and_then(|page| page.hits.first()) {
            let room = hit.room.clone();
            let event = hit.event.clone();
            self.navigate(&room, Some(event), window, cx);
        }
    }

    fn change_page(&mut self, page: u32, window: &mut Window, cx: &mut Context<Self>) {
        if let Screen::Chat(chat) = &mut self.screen
            && chat.history.results.revisit(page)
        {
            chat.history.scroll.set_offset(point(px(0.), px(0.)));
            cx.notify();
            return;
        }
        self.run_search(page, window, cx);
    }

    fn run_search(&mut self, page: u32, window: &mut Window, cx: &mut Context<Self>) {
        let Screen::Chat(chat) = &mut self.screen else {
            return;
        };
        if chat.stopped
            || chat.signing_out
            || chat.drawer.active != Some(Panel::History)
            || chat.history.results.pending.is_some()
        {
            return;
        }
        let history = &chat.history;
        if history.empty(cx) {
            history.query.update(cx, |s, cx| s.focus(window, cx));
            return;
        }
        self.next_search = self.next_search.wrapping_add(1);
        let token = self.next_search;
        let request = SearchRequest {
            token,
            page,
            room: history.scope(chat).map(|room| room.id.clone()),
            query: history.query.read(cx).value().trim().to_owned(),
            sender: history.sender.read(cx).value().trim().to_owned(),
            server: history.server && history.server_available(chat, cx),
            order: history.order,
        };
        chat.history.results.pending = Some((token, page));
        chat.history.results.error = None;
        self.command(Command::Search(request), window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::{Results, SearchHit};

    #[test]
    fn paging_deduplicates_and_keeps_the_last_good_page_until_refresh_succeeds() {
        let hit = |id: &str| SearchHit {
            room: "!room".into(),
            event: id.into(),
            body: "相同正文".into(),
            sender: "@a:server".into(),
            timestamp: 1,
        };
        let mut results = Results {
            pending: Some((1, 0)),
            ..Default::default()
        };
        assert!(results.complete(1, vec![hit("a"), hit("a"), hit("b")], true, None));
        assert_eq!(results.page().unwrap().hits.len(), 2);
        results.pending = Some((2, 1));
        assert!(!results.complete(2, vec![], false, Some("offline".into())));
        assert_eq!(results.error.as_ref().unwrap().0, 1);
        assert_eq!(results.page().unwrap().index, 0);
        results.pending = Some((3, 1));
        assert!(results.complete(3, vec![hit("b"), hit("c")], false, None));
        assert_eq!(results.page().unwrap().hits.len(), 1);
        assert_eq!(results.page().unwrap().hits[0].event, "c");
        assert!(results.revisit(0));
        assert!(results.revisit(1));
        assert!(!results.revisit(2));
        results.stale = true;
        results.pending = Some((4, 0));
        assert!(!results.complete(4, vec![], false, Some("offline".into())));
        assert_eq!(results.page().unwrap().index, 1);
        assert!(results.stale);
        results.pending = Some((5, 0));
        assert!(results.complete(5, vec![hit("b")], false, None));
        assert!(!results.stale);
        assert_eq!(results.page().unwrap().hits[0].event, "b");
        assert!(!results.revisit(1));
    }

    #[test]
    fn stale_results_do_not_replace_newer_queries_or_errors() {
        let mut state = Results {
            pending: Some((2, 0)),
            ..Default::default()
        };
        assert!(!state.complete(1, vec![], false, Some("stale".into())));
        assert_eq!(state.pending, Some((2, 0)));
        assert!(state.complete(2, vec![], true, None));
        state.pending = Some((3, 1));
        assert!(!state.complete(3, vec![], false, Some("offline".into())));
        assert_eq!(state.page().unwrap().index, 0);
        assert!(state.page().unwrap().more);
        assert_eq!(state.error.as_ref().unwrap().0, 1);
        assert!(!state.complete(2, vec![], false, None));
    }
}
