//! Arctic Shift (<https://arctic-shift.photon-reddit.com>): an open archive of
//! public Reddit posts and comments with an anonymous JSON API.
//!
//! This is what the public web instance reads from. It needs no Reddit
//! account or API key and is not Reddit's API. Its records are Reddit's own
//! JSON shape, so the Reddit mappers are reused as-is.
//!
//! Limits, stated honestly in the UI: posts can only be listed newest-first,
//! and scores/comment counts are as of when the archive fetched them. "Top"
//! is therefore ranked over a recent window of fetched posts.

use std::time::Duration;

use async_trait::async_trait;
use serde_json::Value;

use super::reddit::{build_comment_forest_pub, map_comment_pub, map_post_pub};
use super::traits::{ContentProvider, ProviderCapabilities};
use crate::error::ProviderError;
use crate::models::{
    Comment, CommentSort, FeedPage, FeedRequest, FeedSort, FeedSpec, Post, Subreddit, TopRange,
};

pub const DEFAULT_BASE: &str = "https://arctic-shift.photon-reddit.com/api";

/// Subreddits merged for Home and Popular (Arctic Shift has no front page).
pub const HOME_SUBREDDITS: &[&str] = &[
    "technology",
    "programming",
    "rust",
    "linux",
    "selfhosted",
    "opensource",
    "science",
    "worldnews",
    "askscience",
    "space",
    "gaming",
    "movies",
    "music",
    "books",
    "dataisbeautiful",
];

pub struct ArcticShiftProvider {
    http: reqwest::Client,
    base: String,
    home: Vec<String>,
}

impl ArcticShiftProvider {
    pub fn new(user_agent: &str) -> Result<Self, ProviderError> {
        Self::with_base(user_agent, DEFAULT_BASE)
    }

    pub fn with_base(user_agent: &str, base: &str) -> Result<Self, ProviderError> {
        let http = reqwest::Client::builder()
            .user_agent(user_agent.to_string())
            .timeout(Duration::from_secs(20))
            .connect_timeout(Duration::from_secs(8))
            .build()
            .map_err(|e| ProviderError::Other(format!("could not build HTTP client: {e}")))?;
        Ok(Self {
            http,
            base: base.trim_end_matches('/').to_string(),
            home: HOME_SUBREDDITS.iter().map(|s| s.to_string()).collect(),
        })
    }

    async fn get(&self, path: &str, query: &[(&str, String)]) -> Result<Value, ProviderError> {
        let url = format!("{}{path}", self.base);
        let response = self.http.get(&url).query(query).send().await.map_err(|e| {
            if e.is_timeout() {
                ProviderError::Timeout(20)
            } else {
                ProviderError::Network(format!("Arctic Shift unreachable: {e}"))
            }
        })?;
        let status = response.status();
        if status.as_u16() == 429 {
            return Err(ProviderError::RateLimited {
                retry_after: Some(10),
            });
        }
        let body: Value = response
            .json()
            .await
            .map_err(|e| ProviderError::Parse(format!("Arctic Shift sent invalid JSON: {e}")))?;
        if let Some(error) = body.get("error").and_then(Value::as_str) {
            return Err(if status.is_server_error() {
                ProviderError::Server(status.as_u16(), error.to_string())
            } else {
                ProviderError::InvalidInput(error.to_string())
            });
        }
        if !status.is_success() {
            return Err(ProviderError::Server(
                status.as_u16(),
                format!("Arctic Shift HTTP {status}"),
            ));
        }
        Ok(body)
    }

    /// Newest posts of one subreddit (or a search), older than `before`.
    async fn posts(
        &self,
        subreddit: Option<&str>,
        query: Option<&str>,
        before: Option<i64>,
        after: Option<i64>,
        limit: u32,
    ) -> Result<Vec<Post>, ProviderError> {
        let mut q: Vec<(&str, String)> = vec![
            ("limit", limit.clamp(1, 100).to_string()),
            ("sort", "desc".into()),
        ];
        if let Some(sub) = subreddit {
            q.push(("subreddit", sub.to_string()));
        }
        if let Some(text) = query {
            q.push(("title", text.to_string()));
        }
        if let Some(ts) = before {
            q.push(("before", ts.to_string()));
        }
        if let Some(ts) = after {
            q.push(("after", ts.to_string()));
        }
        let json = self.get("/posts/search", &q).await?;
        Ok(json
            .get("data")
            .and_then(Value::as_array)
            .map(|items| items.iter().map(map_post_pub).collect())
            .unwrap_or_default())
    }

    fn window_secs(range: TopRange) -> i64 {
        match range {
            TopRange::Hour => 3_600,
            TopRange::Day => 86_400,
            TopRange::Week => 7 * 86_400,
            TopRange::Month => 30 * 86_400,
            TopRange::Year | TopRange::All => 365 * 86_400,
        }
    }
}

/// The paging cursor is the creation time of the last post shown.
fn cursor_of(posts: &[Post]) -> Option<String> {
    posts
        .iter()
        .map(|p| p.created_utc)
        .min()
        .map(|ts| ts.to_string())
}

#[async_trait]
impl ContentProvider for ArcticShiftProvider {
    fn name(&self) -> &'static str {
        "Arctic Shift archive"
    }

    fn short_name(&self) -> &'static str {
        "ARCHIVE"
    }

    fn is_demo(&self) -> bool {
        false
    }

    fn capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities {
            search: true,
            search_in_subreddit: true,
            saved: false,
            images: true,
            oauth: false,
            demo: false,
        }
    }

    fn supported_sorts(&self, _spec: &FeedSpec) -> Vec<FeedSort> {
        vec![FeedSort::New, FeedSort::Top]
    }

    async fn get_feed(&self, request: FeedRequest) -> Result<FeedPage, ProviderError> {
        let limit = request.limit.clamp(5, 50);
        let before = request.after.as_deref().and_then(|c| c.parse::<i64>().ok());
        let (subreddit, query) = match &request.spec {
            FeedSpec::Subreddit(name) => (Some(name.as_str()), None),
            FeedSpec::Search { query, scope } => {
                if query.trim().is_empty() {
                    return Err(ProviderError::InvalidInput("search query is empty".into()));
                }
                let sub = match scope {
                    crate::models::SearchScope::Subreddit(name) => Some(name.as_str()),
                    _ => None,
                };
                (sub, Some(query.as_str()))
            }
            FeedSpec::Home | FeedSpec::Popular => (None, None),
        };

        let mut posts = if subreddit.is_none() && query.is_none() {
            // Merge the newest from each home subreddit; small per-sub pages
            // keep this to a handful of fast requests.
            let per = (limit / 5).max(4);
            let mut merged = Vec::new();
            let fetches = self.home.iter().map(|sub| {
                let this = ArcticShiftProvider {
                    http: self.http.clone(),
                    base: self.base.clone(),
                    home: Vec::new(),
                };
                let sub = sub.clone();
                async move { this.posts(Some(&sub), None, before, None, per).await }
            });
            for mut batch in futures_join_all(fetches).await.into_iter().flatten() {
                merged.append(&mut batch);
            }
            if merged.is_empty() {
                return Err(ProviderError::Network(
                    "Arctic Shift returned nothing for the home feed".into(),
                ));
            }
            merged.sort_by_key(|p| std::cmp::Reverse(p.created_utc));
            merged.truncate(limit as usize);
            merged
        } else if request.sort == FeedSort::Top && request.after.is_none() {
            let since = chrono::Utc::now().timestamp() - Self::window_secs(request.top_range);
            let mut window = self.posts(subreddit, query, None, Some(since), 100).await?;
            window.sort_by_key(|p| std::cmp::Reverse(p.score));
            window.truncate(limit as usize);
            window
        } else {
            self.posts(subreddit, query, before, None, limit).await?
        };
        posts.dedup_by(|a, b| a.id == b.id);
        let top_page = request.sort == FeedSort::Top
            && !matches!(request.spec, FeedSpec::Home | FeedSpec::Popular);
        let after = if top_page { None } else { cursor_of(&posts) };
        Ok(FeedPage {
            has_more: after.is_some() && !posts.is_empty(),
            after,
            posts,
        })
    }

    async fn get_post(&self, post_id: &str) -> Result<Post, ProviderError> {
        let id = post_id.trim_start_matches("t3_");
        let json = self.get("/posts/ids", &[("ids", id.to_string())]).await?;
        json.get("data")
            .and_then(Value::as_array)
            .and_then(|items| items.first())
            .map(map_post_pub)
            .ok_or_else(|| ProviderError::NotFound(format!("post {id} is not in the archive")))
    }

    async fn get_comments(
        &self,
        post_id: &str,
        sort: CommentSort,
    ) -> Result<Vec<Comment>, ProviderError> {
        let id = post_id.trim_start_matches("t3_");
        let json = self
            .get(
                "/comments/tree",
                &[("link_id", id.to_string()), ("limit", "500".into())],
            )
            .await?;
        let mut roots: Vec<Comment> = json
            .get("data")
            .and_then(Value::as_array)
            .map(|items| items.iter().filter_map(map_comment_pub).collect())
            .unwrap_or_default();
        if roots.iter().all(|c| c.replies.is_empty())
            && roots
                .iter()
                .any(|c| c.parent_id.as_deref().is_some_and(|p| p.starts_with("t1_")))
        {
            roots = build_comment_forest_pub(roots);
        }
        sort_comments(&mut roots, sort);
        Ok(roots)
    }

    async fn get_subreddit(&self, name: &str) -> Result<Subreddit, ProviderError> {
        let json = self
            .get(
                "/subreddits/search",
                &[("subreddit", name.to_string()), ("limit", "1".into())],
            )
            .await?;
        let data = json
            .get("data")
            .and_then(Value::as_array)
            .and_then(|items| items.first())
            .ok_or_else(|| ProviderError::NotFound(format!("r/{name} is not in the archive")))?;
        let s = |k: &str| {
            data.get(k)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        Ok(Subreddit {
            name: data
                .get("display_name")
                .and_then(Value::as_str)
                .unwrap_or(name)
                .to_string(),
            title: s("title"),
            description: s("public_description"),
            subscribers: data.get("subscribers").and_then(Value::as_u64).unwrap_or(0),
            active_users: 0,
            over18: data.get("over18").and_then(Value::as_bool).unwrap_or(false),
            created_utc: data
                .get("created_utc")
                .and_then(Value::as_f64)
                .unwrap_or(0.0) as i64,
        })
    }
}

fn sort_comments(comments: &mut [Comment], sort: CommentSort) {
    match sort {
        CommentSort::New => comments.sort_by_key(|c| std::cmp::Reverse(c.created_utc)),
        CommentSort::Old => comments.sort_by_key(|c| c.created_utc),
        _ => comments.sort_by_key(|c| std::cmp::Reverse(c.score)),
    }
    for comment in comments.iter_mut() {
        sort_comments(&mut comment.replies, sort);
    }
}

/// Run futures concurrently without pulling in the `futures` crate.
async fn futures_join_all<F, T>(futures: impl Iterator<Item = F>) -> Vec<T>
where
    F: std::future::Future<Output = T> + Send + 'static,
    T: Send + 'static,
{
    let handles: Vec<_> = futures.map(tokio::spawn).collect();
    let mut out = Vec::with_capacity(handles.len());
    for handle in handles {
        if let Ok(value) = handle.await {
            out.push(value);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_an_archive_post_with_the_reddit_mapper() {
        let raw = serde_json::json!({
            "id": "abc", "title": "Hello", "subreddit": "rust", "author": "ferris",
            "score": 12, "num_comments": 3, "created_utc": 1796663966, "is_self": true,
            "selftext": "body", "permalink": "/r/rust/comments/abc/hello/", "url": "https://www.reddit.com/r/rust/comments/abc/hello/"
        });
        let post = map_post_pub(&raw);
        assert_eq!(post.id, "abc");
        assert_eq!(post.subreddit, "rust");
        assert_eq!(cursor_of(&[post]), Some("1796663966".into()));
    }

    #[test]
    fn only_new_and_top_are_offered() {
        let p = ArcticShiftProvider::new("reddttytui-test").unwrap();
        assert_eq!(
            p.supported_sorts(&FeedSpec::Home),
            vec![FeedSort::New, FeedSort::Top]
        );
    }
}
