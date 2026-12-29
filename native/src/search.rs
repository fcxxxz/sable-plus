//! Retain the source of the first page. In particular an empty successful server
//! response must not hide results in the local encrypted index.
use std::sync::Arc;

use crate::client::failure;
use anyhow::{Result, ensure};
use chrono::{Local, TimeZone};
use sable_core::{
    Core,
    api::{rooms::RoomKind, search::MessagesParams},
    protocol::{RoomListItemView, RoomStateView, SearchFilter, SearchHitView},
    ruma::UserId,
};
use sable_model::{
    search_filter::{self, SearchDirectory, SearchRoom},
    search_query::parse_search_query,
};

pub use sable_core::api::search::SearchOrder;

const PAGE: u32 = 30;

#[derive(Clone, Debug)]
pub struct SearchRequest {
    pub token: u64,
    pub room: Option<String>,
    pub sender: String,
    pub query: String,
    pub order: SearchOrder,
    pub page: u32,
    pub server: bool,
}

#[derive(Clone, Debug)]
pub struct SearchHit {
    pub room: String,
    pub event: String,
    pub sender: String,
    pub body: String,
    pub timestamp: u64,
}

impl From<SearchHitView> for SearchHit {
    fn from(hit: SearchHitView) -> Self {
        Self {
            room: hit.room_id.to_string(),
            event: hit.event_id.to_string(),
            sender: hit.sender.to_string(),
            body: hit.body,
            timestamp: hit.origin_server_ts,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Query {
    text: String,
    filter: SearchFilter,
    order: SearchOrder,
    allow_server: bool,
}

impl Query {
    pub fn new(request: &SearchRequest, rooms: &[RoomListItemView]) -> Result<Self> {
        let mut parsed = parse_search_query(&request.query);
        // Keep literal punctuation in the same phrase filter as quoted terms.
        // The word index intentionally discards separators such as ， and 。
        let mut words = Vec::new();
        for part in parsed.text.split_whitespace() {
            if !part.chars().any(char::is_alphanumeric)
                || part.contains(['，', '。', '！', '？', '、', '；', '：', '…'])
            {
                parsed.phrases.push(part.to_owned());
            } else {
                words.push(part);
            }
        }
        parsed.text = words.join(" ");
        let sender = request.sender.trim();
        ensure!(
            !request.query.trim().is_empty() || !sender.is_empty(),
            "请输入关键词或发送者"
        );
        ensure!(parsed.unsupported.is_empty(), "搜索条件不受支持");
        let mut directory = SearchDirectory {
            rooms: vec![],
            people: vec![],
        };
        if !parsed.tokens.is_empty() {
            directory.rooms = rooms
                .iter()
                .map(|r| SearchRoom {
                    room_id: r.room_id.to_string(),
                    name: Some(r.display_name.clone()),
                    canonical_alias: r.canonical_alias.clone(),
                    joined: matches!(r.state, RoomStateView::Joined),
                    is_tombstoned: r.is_tombstoned,
                    is_space: matches!(r.room_kind, Some(RoomKind::Space)),
                    is_direct: r.is_direct,
                    direct_targets: r.direct_targets.iter().map(ToString::to_string).collect(),
                    space_children: r.space_children.clone(),
                })
                .collect();
        }
        let resolved = search_filter::resolve(&parsed, &directory, |y, m, d| {
            Local
                .with_ymd_and_hms(y, m, d, 0, 0, 0)
                .earliest()
                .map(|date| date.timestamp_millis())
        });
        ensure!(
            resolved.unresolved.is_empty() && !resolved.matches_nothing,
            "无法匹配搜索条件，请检查房间或完整的 Matrix ID"
        );
        let mut filter = resolved.filter;
        if !sender.is_empty() {
            ensure!(
                UserId::parse(sender).is_ok(),
                "请填写发送者的完整 Matrix ID"
            );
            ensure!(
                filter.senders.is_empty() || filter.senders.iter().any(|s| s == sender),
                "发送者条件有冲突"
            );
            filter.senders = vec![sender.into()];
        }
        if let Some(room) = request.room.as_ref() {
            ensure!(
                filter.rooms.is_empty() || filter.rooms.contains(room),
                "房间条件有冲突"
            );
            filter.rooms = vec![room.clone()];
        }
        let allow_server = request.server
            && request.order != SearchOrder::Oldest
            && !parsed.text.trim().is_empty()
            && parsed.tokens.is_empty()
            && parsed.phrases.is_empty()
            && parsed.exclude.is_empty()
            && request.room.as_ref().is_some_and(|id| {
                rooms.iter().any(|row| {
                    row.room_id.as_str() == id
                        && row.encrypted == Some(false)
                        && matches!(row.state, RoomStateView::Joined)
                })
            });
        Ok(Self {
            text: parsed.text,
            filter,
            order: request.order,
            allow_server,
        })
    }

    fn params(&self, page: u32, local: bool) -> Result<MessagesParams> {
        let mut filter = self.filter.clone();
        if local {
            // Explicit state-event filters are local-only in this core. Ordinary
            // messages imply false. Preserve an explicit state query.
            filter.state_events.get_or_insert(false);
        }
        Ok(MessagesParams {
            query: self.text.clone(),
            filter,
            order: self.order,
            limit: PAGE + 1,
            offset: page
                .checked_mul(PAGE)
                .ok_or_else(|| anyhow::anyhow!("页码无效"))?,
            context: 0,
            words: self.text.split_whitespace().map(str::to_owned).collect(),
        })
    }
}

#[derive(Clone, Default)]
pub struct Search {
    previous: Option<(Query, bool)>,
}

impl Search {
    pub async fn page(
        &mut self,
        core: &Arc<Core>,
        request: &SearchRequest,
        rooms: &[RoomListItemView],
    ) -> Result<(Vec<SearchHit>, bool)> {
        let query = Query::new(request, rooms)?;
        self.execute(core, query, request.page).await
    }

    pub(crate) async fn execute(
        &mut self,
        core: &Arc<Core>,
        query: Query,
        page: u32,
    ) -> Result<(Vec<SearchHit>, bool)> {
        self.read(query, page, async |params| {
            core.run(params)
                .await
                .map(|result| result.hits)
                .map_err(failure)
        })
        .await
    }

    async fn read(
        &mut self,
        query: Query,
        page: u32,
        mut fetch: impl AsyncFnMut(MessagesParams) -> Result<Vec<SearchHitView>>,
    ) -> Result<(Vec<SearchHit>, bool)> {
        let mut local = !query.allow_server
            || (page > 0
                && self
                    .previous
                    .as_ref()
                    .is_some_and(|(old, local)| old == &query && *local));
        let mut hits = fetch(query.params(page, local)?).await?;
        if !local && page == 0 && hits.is_empty() {
            local = true;
            hits = fetch(query.params(0, true)?).await?;
        }
        self.previous = Some((query, local));
        let more = hits.len() > PAGE as usize;
        hits.truncate(PAGE as usize);
        Ok((hits.into_iter().map(SearchHit::from).collect(), more))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn request() -> SearchRequest {
        SearchRequest {
            token: 1,
            room: Some("!test:example.org".into()),
            sender: "@alice:example.org".into(),
            query: "搜索 中文".into(),
            order: SearchOrder::Recent,
            page: 0,
            server: true,
        }
    }

    #[test]
    fn local_search_retains_scope_and_sort_for_every_page() {
        let request = request();
        let query = Query::new(&request, &[]).unwrap();
        assert!(!query.allow_server, "unknown encryption state");
        let params = query.params(2, true).unwrap();
        assert_eq!(params.offset, 60);
        assert_eq!(params.order, SearchOrder::Recent);
        assert_eq!(params.filter.state_events, Some(false));
        assert_eq!(params.filter.rooms, ["!test:example.org"]);
        assert_eq!(params.filter.senders, ["@alice:example.org"]);
        assert_eq!(params.words, ["搜索", "中文"]);
    }

    fn hit(index: u32) -> SearchHitView {
        SearchHitView {
            room_id: sable_core::ruma::RoomId::parse("!test:example.org").unwrap(),
            event_id: sable_core::ruma::EventId::parse(format!("$hit{index}")).unwrap(),
            body: "搜索 中文".into(),
            sender: UserId::parse("@alice:example.org").unwrap(),
            origin_server_ts: u64::from(100 - index),
            score: 1.,
            matched: vec![],
            context_before: vec![],
            context_after: vec![],
        }
    }

    #[tokio::test]
    async fn empty_server_first_page_falls_back_once_and_keeps_the_index() {
        let mut query = Query::new(&request(), &[]).unwrap();
        query.allow_server = true;
        let mut calls = vec![];
        let mut fetch = async |p: MessagesParams| {
            calls.push((p.filter.state_events, p.offset));
            assert_eq!(p.order, SearchOrder::Recent);
            assert_eq!(p.filter.rooms, ["!test:example.org"]);
            assert_eq!(p.filter.senders, ["@alice:example.org"]);
            if p.filter.state_events.is_none() {
                return Ok(vec![]);
            }
            Ok((p.offset..(p.offset + p.limit).min(32)).map(hit).collect())
        };
        let mut search = Search::default();
        let (first, more) = search.read(query.clone(), 0, &mut fetch).await.unwrap();
        assert_eq!(first.len(), 30);
        assert_eq!(first[0].timestamp, 100);
        assert!(more);
        let (second, more) = search.read(query, 1, &mut fetch).await.unwrap();
        assert_eq!(second.len(), 2);
        assert_eq!(second[0].timestamp, 70);
        assert!(!more);
        assert_eq!(calls, [(None, 0), (Some(false), 0), (Some(false), 30)]);
    }

    #[tokio::test]
    async fn end_of_server_results_is_not_an_empty_first_page() {
        let mut query = Query::new(&request(), &[]).unwrap();
        query.allow_server = true;
        let mut search = Search::default();
        let mut calls = vec![];
        let mut fetch = async |p: MessagesParams| {
            calls.push((p.filter.state_events, p.offset));
            Ok(if p.offset == 0 { vec![hit(0)] } else { vec![] })
        };
        search.read(query.clone(), 0, &mut fetch).await.unwrap();
        search.read(query, 1, &mut fetch).await.unwrap();
        assert_eq!(calls, [(None, 0), (None, 30)]);
    }

    #[test]
    fn punctuation_is_a_literal_local_filter_not_an_empty_fts_expression() {
        for text in ["，", "。", "，。", "！？", "...", ".*", "你好，世界。"] {
            let mut request = request();
            request.query = text.to_owned();
            let query = Query::new(&request, &[]).unwrap();
            assert!(query.text.is_empty(), "{text}");
            assert_eq!(query.filter.phrases, [text]);
            assert_eq!(query.filter.pattern, None);
            assert!(!query.allow_server);
        }
    }

    #[test]
    fn cannot_inadvertently_widen_sender_filter() {
        let mut request = request();
        request.query = "from:@bob:example.org".into();
        assert!(Query::new(&request, &[]).is_err());
        request.query.clear();
        assert!(Query::new(&request, &[]).is_ok());
        request.sender = "bob".into();
        assert!(Query::new(&request, &[]).is_err());
    }
}
