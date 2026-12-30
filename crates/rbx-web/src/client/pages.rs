//! Reads a list to its end, whichever of Roblox's names it uses for the next page.
//!
//! The document has no one style. A list takes `pageToken`, `cursor`, `Cursor`, `page_token` or one of
//! a few others, and answers with `nextPageToken`, `nextPageCursor`, `NextCursor` or another. Case and
//! underscores aside there are few of each, no operation uses two, and that is what is matched here. A
//! list that pages by an offset (`skip`) says no next page in its answer, and is read as one page.
//!
//! One list was seen live to have no last page: Roblox's list of secrets goes round, through an empty
//! page and back to the first. So a page asked for before ends the list when it brings nothing new and
//! an empty page was passed on the way. Without an empty page it may be a server that ignores the
//! parameter, and the list is not called whole.

use std::collections::{HashMap, HashSet};

use serde_json::{Map, Value};

use super::{CallBody, CallOptions, CallOutcome, Client, ClientError, find_key, squash};
use crate::http::{Clock, Transport};
use crate::spec::{Operation, ParamLocation};

/// Request parameters that name a page, in lower case and without underscores.
const PAGE_PARAMETERS: &[&str] = &[
    "pagetoken",
    "cursor",
    "pagecursor",
    "nextcursor",
    "exclusivestartcursor",
    "exclusivestartkeycursor",
];

/// Members of an answer that name the next page, in lower case and without underscores.
const NEXT_MEMBERS: &[&str] = &["nextpagetoken", "nextpagecursor", "nextcursor"];

/// The most pages one call of [`Client::call_pages`] reads.
pub const MAX_PAGES: usize = 1_000;

/// Why the reading of a list stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PagesEnd {
    /// The list was read to its end.
    Reached,
    /// The caller had enough. The last page names the next one.
    Enough,
    /// [`MAX_PAGES`] pages were read and there are more.
    TooLong,
    /// Roblox named a page already asked for, and the list did not end there.
    GoesRound,
}

/// The pages of a list, in order.
#[derive(Debug, Clone, PartialEq)]
pub struct Pages {
    pub outcomes: Vec<CallOutcome>,
    pub end: PagesEnd,
}

impl Pages {
    /// Whether these are all the pages of the list.
    pub fn is_complete(&self) -> bool {
        self.end == PagesEnd::Reached
    }

    /// The pages as one answer. See [`merge_pages`].
    pub fn merged(&self) -> Option<Value> {
        merge_pages(self.outcomes.iter().filter_map(|page| page.json.as_ref()))
    }
}

/// The parameter that asks this operation for a page, as the document spells it.
fn page_parameter(operation: &Operation) -> Option<&str> {
    operation
        .transports
        .iter()
        .flat_map(|transport| &transport.parameters)
        .filter(|parameter| parameter.location == ParamLocation::Query)
        .map(|parameter| parameter.name.as_str())
        .find(|name| PAGE_PARAMETERS.contains(&squash(name).as_str()))
}

/// The next page an answer names. An empty text is no page: some lists end with one.
fn next_page(answer: Option<&Value>) -> Option<String> {
    answer?
        .as_object()?
        .iter()
        .filter(|(name, _)| NEXT_MEMBERS.contains(&squash(name).as_str()))
        .find_map(|(_, value)| match value {
            Value::String(text) if !text.is_empty() => Some(text.clone()),
            Value::Number(number) => Some(number.to_string()),
            _ => None,
        })
}

/// The rows of a page: what is in its lists, as text. An answer that is no object or list has none.
fn rows(answer: Option<&Value>) -> Vec<String> {
    let lists: Vec<&Vec<Value>> = match answer {
        Some(Value::Array(items)) => vec![items],
        Some(Value::Object(members)) => members.values().filter_map(Value::as_array).collect(),
        _ => Vec::new(),
    };
    lists.into_iter().flatten().map(Value::to_string).collect()
}

/// The pages of a list as one answer: arrays joined in order, and every other member as the last
/// page has it. A next-page member survives only if the last page has one, so a list read in part
/// still says where the rest starts. `None` when there is no page.
pub fn merge_pages<'a>(pages: impl IntoIterator<Item = &'a Value>) -> Option<Value> {
    let mut pages = pages.into_iter();
    let mut merged = pages.next()?.clone();
    for page in pages {
        match (&mut merged, page) {
            (Value::Array(all), Value::Array(more)) => all.extend(more.iter().cloned()),
            (Value::Object(all), Value::Object(more)) => {
                all.retain(|name, _| {
                    more.contains_key(name) || !NEXT_MEMBERS.contains(&squash(name).as_str())
                });
                for (name, value) in more {
                    match (all.get_mut(name), value) {
                        (Some(Value::Array(items)), Value::Array(more)) => {
                            items.extend(more.iter().cloned());
                        }
                        // A page with no items may leave the list out or say null.
                        (Some(Value::Array(_)), Value::Null) => {}
                        _ => {
                            all.insert(name.clone(), value.clone());
                        }
                    }
                }
            }
            (all, more) => *all = more.clone(),
        }
    }
    Some(merged)
}

impl<T: Transport, C: Clock> Client<T, C> {
    /// Call a list and the pages after it, until the list ends or `enough` says to stop.
    ///
    /// `enough` is asked after each page. An operation with no page parameter is called once. The
    /// first failure ends the reading and is the result: a list read in part is never passed off as
    /// the list.
    pub async fn call_pages(
        &self,
        operation: &str,
        params: &Map<String, Value>,
        options: &CallOptions,
        mut enough: impl FnMut(&CallOutcome) -> bool,
    ) -> Result<Pages, ClientError> {
        let parameter = self
            .spec()
            .operation(operation)
            .and_then(page_parameter)
            .map(str::to_owned);
        let mut params = params.clone();
        let mut outcomes: Vec<CallOutcome> = Vec::new();
        let mut known_rows = HashSet::new();
        // For each page asked for, how many pages had been read by then.
        let mut asked: HashMap<String, usize> = HashMap::new();
        // The number of the last page that had no rows.
        let mut last_empty = 0;
        let end = loop {
            let outcome = self
                .call(operation, &params, CallBody::None, options)
                .await?;
            let next = next_page(outcome.json.as_ref());
            let page_rows = rows(outcome.json.as_ref());
            let empty = page_rows.is_empty();
            // Not `any`: every row has to be remembered.
            let news = page_rows
                .into_iter()
                .filter(|row| known_rows.insert(row.clone()))
                .count();
            let enough = enough(&outcome);
            outcomes.push(outcome);
            if empty {
                last_empty = outcomes.len();
            }
            let (Some(next), Some(parameter)) = (next, &parameter) else {
                break PagesEnd::Reached;
            };
            if let Some(read_before) = asked.get(&next) {
                if news > 0 || last_empty <= *read_before {
                    break PagesEnd::GoesRound;
                }
                // Round again: this page is one the list already gave.
                if !empty {
                    outcomes.pop();
                }
                break PagesEnd::Reached;
            }
            if enough {
                break PagesEnd::Enough;
            }
            if outcomes.len() >= MAX_PAGES {
                break PagesEnd::TooLong;
            }
            // The caller may have named the first page, in a spelling of their own.
            if let Some(given) = find_key(&params, parameter).map(str::to_owned) {
                params.shift_remove(&given);
            }
            params.insert(parameter.clone(), Value::String(next.clone()));
            asked.insert(next, outcomes.len());
        };
        Ok(Pages { outcomes, end })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use serde_json::json;

    use super::*;
    use crate::client::Credentials;
    use crate::http::testing::{FakeClock, FakeTransport};
    use crate::http::{RetryPolicy, Sender};
    use crate::spec::Spec;

    fn spec(parameter: &str) -> Arc<Spec> {
        Arc::new(
            Spec::from_value(json!({
                "servers": [{"url": "https://apis.roblox.com"}],
                "paths": {"/things/v1/things": {"get": {
                    "security": [],
                    "parameters": [{"name": parameter, "in": "query"}]
                }}}
            }))
            .unwrap(),
        )
    }

    fn answers(pages: &[Value]) -> FakeTransport {
        let transport = FakeTransport::new();
        for page in pages {
            transport.push_json(200, page.clone());
        }
        transport
    }

    fn client(parameter: &str, transport: FakeTransport) -> Client<FakeTransport, FakeClock> {
        let sender = Sender::new(transport, FakeClock::new(), RetryPolicy::default());
        Client::new(spec(parameter), sender, Credentials::none())
    }

    const LIST: &str = "GET apis/things/v1/things";

    #[tokio::test]
    async fn every_spelling_of_the_page_parameter_is_followed_to_the_end() {
        for (parameter, next) in [
            ("pageToken", "nextPageToken"),
            ("PageToken", "nextPageToken"),
            ("page_token", "nextPageToken"),
            ("cursor", "nextPageCursor"),
            ("Cursor", "nextPageCursor"),
            ("cursor", "NextCursor"),
            ("cursor", "next_cursor"),
            ("pageCursor", "nextPageCursor"),
            ("nextCursor", "nextCursor"),
            ("exclusiveStartCursor", "nextPageCursor"),
        ] {
            let transport = answers(&[
                json!({"data": [1, 2], next: "b&c"}),
                json!({"data": [3], next: null}),
            ]);
            let client = client(parameter, transport.clone());
            let pages = client
                .call_pages(LIST, &Map::new(), &CallOptions::default(), |_| false)
                .await
                .unwrap();
            assert!(pages.is_complete(), "{parameter}");
            assert_eq!(pages.merged().unwrap()["data"], json!([1, 2, 3]));
            let urls: Vec<String> = transport.requests().into_iter().map(|r| r.url).collect();
            assert_eq!(
                urls,
                [
                    "https://apis.roblox.com/things/v1/things".to_owned(),
                    format!("https://apis.roblox.com/things/v1/things?{parameter}=b%26c"),
                ]
            );
        }
    }

    async fn read(pages: &[Value], enough: bool) -> (Pages, usize) {
        let transport = answers(pages);
        let read = client("pageToken", transport.clone())
            .call_pages(LIST, &Map::new(), &CallOptions::default(), |_| enough)
            .await
            .unwrap();
        (read, transport.requests().len())
    }

    #[tokio::test]
    async fn a_list_read_in_part_says_so_and_where_the_rest_starts() {
        let (pages, _) = read(&[json!({"data": [1], "nextPageToken": "b"})], true).await;
        assert_eq!(pages.end, PagesEnd::Enough);
        assert_eq!(pages.merged().unwrap()["nextPageToken"], "b");
    }

    /// Roblox's list of secrets, as rollout saw it live on 2026-12-01.
    #[tokio::test]
    async fn a_list_that_goes_round_through_an_empty_page_ends_and_repeats_no_row() {
        let first = json!({"secrets": [{"id": "a"}], "nextPageToken": "A"});
        let (pages, requests) = read(
            &[
                first.clone(),
                json!({"secrets": [], "nextPageToken": "B"}),
                first,
            ],
            false,
        )
        .await;
        assert_eq!((pages.end, requests), (PagesEnd::Reached, 3));
        assert_eq!(pages.merged().unwrap()["secrets"], json!([{"id": "a"}]));

        // With no secrets every page is empty and names the same next page.
        let none = json!({"secrets": [], "nextPageToken": "A"});
        let (pages, requests) = read(&[none.clone(), none], false).await;
        assert_eq!((pages.end, requests), (PagesEnd::Reached, 2));
        assert_eq!(pages.merged().unwrap()["secrets"], json!([]));
    }

    #[tokio::test]
    async fn a_list_that_goes_round_without_an_empty_page_is_not_called_whole() {
        let page = json!({"data": [1], "nextPageToken": "same"});
        let (pages, requests) = read(&[page.clone(), page], false).await;
        assert_eq!((pages.end, requests), (PagesEnd::GoesRound, 2));

        // New rows under a page already asked for: it goes on, and there is no telling how far.
        let (pages, _) = read(
            &[
                json!({"data": [], "nextPageToken": "same"}),
                json!({"data": [2], "nextPageToken": "same"}),
            ],
            false,
        )
        .await;
        assert_eq!(pages.end, PagesEnd::GoesRound);
    }

    #[tokio::test]
    async fn a_first_page_given_in_another_spelling_is_replaced_and_not_sent_twice() {
        let transport = answers(&[json!({"nextPageToken": "b"}), json!({})]);
        let mut params = Map::new();
        params.insert("page_token".to_owned(), json!("a"));
        client("pageToken", transport.clone())
            .call_pages(LIST, &params, &CallOptions::default(), |_| false)
            .await
            .unwrap();
        let last = transport.requests().pop().unwrap().url;
        assert!(last.ends_with("?pageToken=b"), "{last}");
    }

    #[tokio::test]
    async fn a_failure_after_the_first_page_is_the_result() {
        let transport = answers(&[json!({"data": [1], "nextPageToken": "b"})]);
        transport.push_json(404, json!({"message": "gone"}));
        let result = client("pageToken", transport)
            .call_pages(LIST, &Map::new(), &CallOptions::default(), |_| false)
            .await;
        assert!(matches!(result, Err(ClientError::Http { status: 404, .. })));
    }

    #[test]
    fn pages_that_are_arrays_are_joined_and_no_page_is_nothing() {
        assert_eq!(
            merge_pages([&json!([1]), &json!([2, 3])]),
            Some(json!([1, 2, 3]))
        );
        assert_eq!(merge_pages([]), None);
    }

    #[test]
    fn a_page_without_the_list_does_not_lose_the_items_before_it() {
        let merged = merge_pages([
            &json!({"data": [1], "nextPageToken": "b"}),
            &json!({"data": null}),
        ]);
        assert_eq!(merged, Some(json!({"data": [1]})));
    }
}
