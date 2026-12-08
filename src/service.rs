//! Shared read service for the CLI, MCP server and HTTP API.
//!
//! Holds the settings, the account store and the provider for the active
//! account, and turns loose user input (`r/rust`, `top`, `week`) into typed
//! provider requests.

use std::sync::{Arc, RwLock};

use anyhow::{Result, anyhow, bail};
use serde::Serialize;

use crate::accounts::{self, Account, AccountStore, AccountSummary};
use crate::config::Settings;
use crate::models::{
    Comment, CommentSort, FeedRequest, FeedSort, FeedSpec, Post, SearchScope, Subreddit, TopRange,
};
use crate::providers::ContentProvider;
use crate::utils::text::normalize_subreddit;

/// One page of posts, ready to serialise.
#[derive(Clone, Debug, Serialize)]
pub struct FeedOut {
    pub feed: String,
    pub sort: FeedSort,
    pub posts: Vec<Post>,
    pub after: Option<String>,
    pub has_more: bool,
}

/// Loose feed query (CLI flags, MCP arguments, API query string).
#[derive(Clone, Debug, Default)]
pub struct FeedQuery {
    pub sub: Option<String>,
    pub sort: Option<String>,
    pub time: Option<String>,
    pub after: Option<String>,
    pub limit: Option<u32>,
}

#[derive(Clone, Debug, Default)]
pub struct SearchQuery {
    pub query: String,
    pub sub: Option<String>,
    pub sort: Option<String>,
    pub time: Option<String>,
    pub after: Option<String>,
    pub limit: Option<u32>,
}

/// Source status for health checks and `whoami`.
#[derive(Clone, Debug, Serialize)]
pub struct SourceInfo {
    pub provider: String,
    pub demo: bool,
    pub account: AccountSummary,
    pub notices: Vec<String>,
    pub search: bool,
    /// The shared public instance: read-only, no accounts.
    pub public: bool,
}

struct State {
    store: AccountStore,
    /// Session override (`--account`); `None` follows the store's active one.
    pinned: Option<String>,
    provider: Arc<dyn ContentProvider>,
    demo: bool,
    notices: Vec<String>,
}

pub struct Service {
    settings: Settings,
    force_demo: bool,
    public: bool,
    state: RwLock<State>,
}

impl Service {
    /// `account` pins a saved account for this process; `force_demo` ignores
    /// accounts entirely.
    pub fn new(
        settings: Settings,
        store: AccountStore,
        account: Option<&str>,
        force_demo: bool,
    ) -> Result<Self> {
        let selected = accounts::resolve_account(&store, account)?;
        let setup = accounts::build_provider_for(selected.as_ref(), &settings, force_demo);
        Ok(Self {
            settings,
            force_demo,
            public: false,
            state: RwLock::new(State {
                store,
                pinned: account.map(str::to_string),
                provider: setup.provider,
                demo: setup.demo,
                notices: setup.notices,
            }),
        })
    }

    /// The shared public web instance: reads the Arctic Shift archive, keeps
    /// no accounts and refuses every account change. Nothing a visitor does
    /// is stored on the server.
    pub fn public(settings: Settings) -> Result<Self> {
        let provider =
            crate::providers::arctic::ArcticShiftProvider::new(&settings.reddit.user_agent)
                .map_err(|e| anyhow::anyhow!("{e}"))?;
        // A store path that is never written: `save` is never reached because
        // every mutator refuses first.
        let store =
            AccountStore::load(&std::env::temp_dir().join("reddttytui-public-never-saved.toml"))?;
        Ok(Self {
            settings,
            force_demo: false,
            public: true,
            state: RwLock::new(State {
                store,
                pinned: Some(accounts::IMPLICIT_ID.to_string()),
                provider: Arc::new(provider),
                demo: false,
                notices: Vec::new(),
            }),
        })
    }

    /// A public instance over any provider (tests use demo data instead of
    /// the network).
    pub fn public_with(settings: Settings, provider: Arc<dyn ContentProvider>) -> Self {
        Self {
            settings,
            force_demo: false,
            public: true,
            state: RwLock::new(State {
                store: AccountStore::unsaved(),
                pinned: Some(accounts::IMPLICIT_ID.to_string()),
                provider,
                demo: false,
                notices: Vec::new(),
            }),
        }
    }

    /// A short-lived view for one request on the public instance: same
    /// settings, the given provider (a paired account), no store, every
    /// account change refused. Dropped when the request ends.
    pub fn for_provider(&self, provider: Arc<dyn ContentProvider>) -> Self {
        Self::public_with(self.settings.clone(), provider)
    }

    pub fn is_public(&self) -> bool {
        self.public
    }

    fn refuse_if_public(&self) -> Result<()> {
        if self.public {
            anyhow::bail!(
                "accounts are disabled on the public instance; install reddttytui to sign in"
            );
        }
        Ok(())
    }

    /// Demo-only service with an in-memory store at `path` (tests, previews).
    pub fn demo(store_path: &std::path::Path) -> Result<Self> {
        let store = AccountStore::load(store_path)?;
        Self::new(Settings::default(), store, None, true)
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    fn read(&self) -> std::sync::RwLockReadGuard<'_, State> {
        self.state.read().unwrap_or_else(|e| e.into_inner())
    }

    fn write(&self) -> std::sync::RwLockWriteGuard<'_, State> {
        self.state.write().unwrap_or_else(|e| e.into_inner())
    }

    pub fn provider(&self) -> Arc<dyn ContentProvider> {
        self.read().provider.clone()
    }

    fn current_id(state: &State) -> Option<String> {
        match state.pinned.as_deref() {
            Some(accounts::IMPLICIT_ID) => None,
            Some(id) => Some(id.to_string()),
            None => state.store.active_id().map(str::to_string),
        }
    }

    pub fn accounts(&self) -> Vec<AccountSummary> {
        let state = self.read();
        let current = Self::current_id(&state);
        let mut rows = state.store.summaries(&self.settings);
        for row in &mut rows {
            row.active = if row.implicit {
                current.is_none()
            } else {
                current.as_deref() == Some(row.id.as_str())
            };
        }
        if !rows.iter().any(|r| r.implicit) && current.is_none() {
            rows.push(accounts::implicit_summary(&self.settings, true));
        }
        rows
    }

    pub fn active_summary(&self) -> AccountSummary {
        let state = self.read();
        match Self::current_id(&state).and_then(|id| state.store.get(&id).cloned()) {
            Some(account) => account.summary(true),
            None => accounts::implicit_summary(&self.settings, true),
        }
    }

    /// Hosts of every configured Redlib instance (media proxy allowlist).
    pub fn redlib_hosts(&self) -> Vec<String> {
        let state = self.read();
        let mut instances: Vec<String> = state
            .store
            .list()
            .iter()
            .filter_map(|a| match &a.kind {
                accounts::AccountKind::Redlib { instance } => Some(instance.clone()),
                _ => None,
            })
            .collect();
        instances.push(self.settings.provider.html.redlib_instance.clone());
        instances
            .iter()
            .filter_map(|i| url::Url::parse(i).ok())
            .filter_map(|u| u.host_str().map(str::to_ascii_lowercase))
            .collect()
    }

    pub fn info(&self) -> SourceInfo {
        let account = self.active_summary();
        let state = self.read();
        SourceInfo {
            provider: state.provider.display_name(),
            demo: state.demo,
            account,
            notices: state.notices.clone(),
            search: state.provider.capabilities().search,
            public: self.public,
        }
    }

    fn rebuild(&self, state: &mut State) {
        let selected = Self::current_id(state).and_then(|id| state.store.get(&id).cloned());
        let setup =
            accounts::build_provider_for(selected.as_ref(), &self.settings, self.force_demo);
        state.provider = setup.provider;
        state.demo = setup.demo;
        state.notices = setup.notices;
    }

    /// Make `id` active (persisted) and rebuild the provider. `config`
    /// selects the implicit config.toml source for this process.
    pub fn switch(&self, id: &str) -> Result<AccountSummary> {
        self.refuse_if_public()?;
        {
            let mut state = self.write();
            if id == accounts::IMPLICIT_ID {
                state.pinned = Some(id.to_string());
            } else {
                state.store.set_active(id)?;
                state.store.save()?;
                state.pinned = None;
            }
            self.rebuild(&mut state);
        }
        Ok(self.active_summary())
    }

    /// Save a new or updated account and make it active.
    pub fn add(&self, account: Account) -> Result<AccountSummary> {
        self.refuse_if_public()?;
        let id = account.id.clone();
        {
            let mut state = self.write();
            state.store.upsert(account);
            state.store.set_active(&id)?;
            state.store.save()?;
            state.pinned = None;
            self.rebuild(&mut state);
        }
        Ok(self.active_summary())
    }

    pub fn remove(&self, id: &str) -> Result<()> {
        self.refuse_if_public()?;
        let mut state = self.write();
        state.store.remove(id)?;
        state.store.save()?;
        if state.pinned.as_deref() == Some(id) {
            state.pinned = None;
        }
        self.rebuild(&mut state);
        Ok(())
    }

    pub async fn feed(&self, query: FeedQuery) -> Result<FeedOut> {
        let spec = parse_feed_spec(query.sub.as_deref())?;
        self.run_feed(spec, query.sort, query.time, query.after, query.limit)
            .await
    }

    pub async fn search(&self, query: SearchQuery) -> Result<FeedOut> {
        let text = query.query.trim();
        if text.is_empty() {
            bail!("the search query is empty");
        }
        let provider = self.provider();
        if !provider.capabilities().search {
            bail!("{} does not support search", provider.name());
        }
        let scope = match query
            .sub
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(raw) => SearchScope::Subreddit(
                normalize_subreddit(raw).ok_or_else(|| anyhow!("invalid subreddit `{raw}`"))?,
            ),
            None => SearchScope::All,
        };
        let spec = FeedSpec::Search {
            query: text.to_string(),
            scope,
        };
        self.run_feed(spec, query.sort, query.time, query.after, query.limit)
            .await
    }

    async fn run_feed(
        &self,
        spec: FeedSpec,
        sort: Option<String>,
        time: Option<String>,
        after: Option<String>,
        limit: Option<u32>,
    ) -> Result<FeedOut> {
        let provider = self.provider();
        let supported = provider.supported_sorts(&spec);
        let sort = match sort.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(raw) => {
                let sort = FeedSort::from_str_loose(raw).ok_or_else(|| {
                    anyhow!("unknown sort `{raw}` (best, hot, new, top, rising, controversial)")
                })?;
                if !supported.contains(&sort) {
                    bail!(
                        "{} does not support `{}` here (try: {})",
                        provider.name(),
                        sort.api_value(),
                        supported
                            .iter()
                            .map(|s| s.api_value())
                            .collect::<Vec<_>>()
                            .join(", ")
                    );
                }
                sort
            }
            None => {
                let preferred = spec.default_sort();
                if supported.contains(&preferred) {
                    preferred
                } else {
                    supported.first().copied().unwrap_or(FeedSort::Hot)
                }
            }
        };
        let top_range = match time.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(raw) => TopRange::from_str_loose(raw).ok_or_else(|| {
                anyhow!("unknown time range `{raw}` (hour, day, week, month, year, all)")
            })?,
            None => TopRange::Day,
        };
        let mut request = FeedRequest::first(spec.clone(), sort, top_range, limit.unwrap_or(25));
        request.after = after.filter(|a| !a.trim().is_empty());
        let page = provider
            .get_feed(request)
            .await
            .map_err(|e| anyhow!("{e}"))?;
        Ok(FeedOut {
            feed: spec.title(),
            sort,
            posts: page.posts,
            after: page.after,
            has_more: page.has_more,
        })
    }

    pub async fn post(&self, id: &str) -> Result<Post> {
        let id = clean_post_id(id)?;
        self.provider()
            .get_post(&id)
            .await
            .map_err(|e| anyhow!("{e}"))
    }

    pub async fn comments(&self, id: &str, sort: Option<&str>) -> Result<Vec<Comment>> {
        let id = clean_post_id(id)?;
        let sort = sort
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(parse_comment_sort)
            .transpose()?
            .unwrap_or(CommentSort::Best);
        self.provider()
            .get_comments(&id, sort)
            .await
            .map_err(|e| anyhow!("{e}"))
    }

    /// Comments behind a "load more" stub: `children` are the stub's comment
    /// ids. Reddit answers at most 100 per request, so more is refused.
    pub async fn more_comments(
        &self,
        id: &str,
        children: &[String],
        sort: Option<&str>,
    ) -> Result<Vec<Comment>> {
        let id = clean_post_id(id)?;
        let children = clean_comment_ids(children)?;
        let sort = sort
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(parse_comment_sort)
            .transpose()?
            .unwrap_or(CommentSort::Best);
        self.provider()
            .get_more_comments(&id, &children, sort)
            .await
            .map_err(|e| anyhow!("{e}"))
    }

    /// The active account's subscriptions (empty on the public instance).
    pub async fn subscriptions(&self) -> Result<Vec<String>> {
        if self.public {
            return Ok(Vec::new());
        }
        self.provider()
            .subscriptions()
            .await
            .map_err(|e| anyhow!("{e}"))
    }

    /// Where pit.world groups calls go: the active source when it is the
    /// groups, else the saved groups account, else a read-only reader.
    fn groups_provider(&self) -> Result<Arc<dyn ContentProvider>> {
        let active = self.provider();
        if active.plain_names() {
            return Ok(active);
        }
        let state = self.read();
        let token = state.store.list().iter().find_map(|a| match &a.kind {
            accounts::AccountKind::PitNews { token } => Some((token.clone(), a.username.clone())),
            _ => None,
        });
        drop(state);
        let (token, handle) = token.unwrap_or((None, None));
        let config = crate::providers::pitnews::PitNewsConfig::new(
            if self.public { None } else { token },
            handle,
        );
        Ok(Arc::new(
            crate::providers::pitnews::PitNewsProvider::new(config).map_err(|e| anyhow!("{e}"))?,
        ))
    }

    /// pit.world groups to join: suggestions for an empty query, else matches.
    pub async fn discover_groups(
        &self,
        query: &str,
        limit: Option<u32>,
    ) -> Result<Vec<crate::providers::GroupInfo>> {
        self.groups_provider()?
            .discover_groups(query, limit.unwrap_or(10).clamp(1, 50) as usize)
            .await
            .map_err(|e| anyhow!("{e}"))
    }

    /// Join (or leave) a pit.world group on the server; needs a signed-in
    /// groups account (`reddttytui login pit`).
    pub async fn join_group(&self, name: &str, on: bool) -> Result<()> {
        if self.public {
            bail!("joining groups is off on the public instance");
        }
        let provider = self.groups_provider()?;
        if !provider.can_write() {
            bail!("joining needs a signed-in pit.world groups account: run `reddttytui login pit`");
        }
        provider
            .join_group(name.trim(), on)
            .await
            .map_err(|e| anyhow!("{e}"))
    }

    pub async fn subreddit(&self, name: &str) -> Result<Subreddit> {
        let name =
            normalize_subreddit(name).ok_or_else(|| anyhow!("invalid subreddit `{name}`"))?;
        self.provider()
            .get_subreddit(&name)
            .await
            .map_err(|e| anyhow!("{e}"))
    }
}

/// `home`/empty, `popular`/`all`, or a subreddit in any accepted form.
pub fn parse_feed_spec(raw: Option<&str>) -> Result<FeedSpec> {
    let raw = raw.map(str::trim).unwrap_or("");
    match raw.to_ascii_lowercase().as_str() {
        "" | "home" | "front" | "frontpage" | "/" => Ok(FeedSpec::Home),
        "popular" | "r/popular" | "all" | "r/all" => Ok(FeedSpec::Popular),
        _ => normalize_subreddit(raw)
            .map(FeedSpec::Subreddit)
            .ok_or_else(|| anyhow!("invalid subreddit `{raw}`")),
    }
}

pub fn parse_comment_sort(raw: &str) -> Result<CommentSort> {
    let value = raw.trim().to_ascii_lowercase();
    let known = ["confidence", "best", "top", "new", "controversial", "old"];
    if !known.contains(&value.as_str()) {
        bail!("unknown comment sort `{raw}` (best, top, new, controversial, old)");
    }
    Ok(CommentSort::from_api(if value == "best" {
        "confidence"
    } else {
        &value
    }))
}

/// Accept `abc123`, `t3_abc123` or a Reddit permalink.
pub fn clean_post_id(raw: &str) -> Result<String> {
    let raw = raw.trim();
    let candidate = if raw.contains('/') {
        let parts: Vec<&str> = raw.split('/').collect();
        parts
            .iter()
            .position(|p| *p == "comments")
            .and_then(|i| parts.get(i + 1))
            .copied()
            .unwrap_or("")
    } else {
        raw
    };
    let candidate = candidate.trim_start_matches("t3_");
    if candidate.is_empty()
        || candidate.len() > 80
        || !candidate
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '~'))
    {
        bail!("invalid post id `{raw}`");
    }
    Ok(candidate.to_string())
}

/// Most comment ids one "load more" request may name (Reddit's own limit).
pub const MAX_MORE_CHILDREN: usize = 100;

/// Comment ids for a "load more" request: `abc` or `t1_abc`, 1 to 100 of them.
pub fn clean_comment_ids(raw: &[String]) -> Result<Vec<String>> {
    let ids: Vec<String> = raw
        .iter()
        .flat_map(|s| s.split(','))
        .map(|s| s.trim().trim_start_matches("t1_").to_string())
        .filter(|s| !s.is_empty())
        .collect();
    if ids.is_empty() {
        bail!("invalid comment ids: none given");
    }
    if ids.len() > MAX_MORE_CHILDREN {
        bail!("invalid comment ids: at most {MAX_MORE_CHILDREN} per request");
    }
    if let Some(bad) = ids.iter().find(|id| {
        id.len() > 40
            || !id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    }) {
        bail!("invalid comment id `{bad}`");
    }
    Ok(ids)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comment_ids_for_load_more() {
        assert_eq!(
            clean_comment_ids(&["t1_abc,def".into(), " ghi ".into()]).unwrap(),
            vec!["abc", "def", "ghi"]
        );
        assert!(clean_comment_ids(&[]).is_err());
        assert!(clean_comment_ids(&[",,".into()]).is_err());
        assert!(clean_comment_ids(&["a/b".into()]).is_err());
        let many = (0..=MAX_MORE_CHILDREN)
            .map(|i| i.to_string())
            .collect::<Vec<_>>();
        assert!(clean_comment_ids(&many).is_err());
        assert_eq!(
            clean_comment_ids(&many[..MAX_MORE_CHILDREN]).unwrap().len(),
            100
        );
    }

    #[test]
    fn feed_specs_and_ids() {
        assert_eq!(parse_feed_spec(None).unwrap(), FeedSpec::Home);
        assert_eq!(parse_feed_spec(Some("popular")).unwrap(), FeedSpec::Popular);
        assert_eq!(
            parse_feed_spec(Some("r/rust")).unwrap(),
            FeedSpec::Subreddit("rust".into())
        );
        assert!(parse_feed_spec(Some("bad name!")).is_err());
        assert_eq!(clean_post_id("t3_abc").unwrap(), "abc");
        assert_eq!(
            clean_post_id("https://old.reddit.com/r/rust/comments/xyz9/title/").unwrap(),
            "xyz9"
        );
        assert!(clean_post_id("../x").is_err());
        assert!(parse_comment_sort("best").is_ok());
        assert!(parse_comment_sort("weird").is_err());
    }

    #[tokio::test]
    async fn demo_service_reads_and_switches() {
        let dir = tempfile::tempdir().unwrap();
        let service = Service::demo(&dir.path().join("accounts.toml")).unwrap();
        let page = service.feed(FeedQuery::default()).await.unwrap();
        assert!(!page.posts.is_empty());
        let id = page.posts[0].id.clone();
        assert_eq!(service.post(&id).await.unwrap().id, id);
        service.comments(&id, Some("top")).await.unwrap();
        let found = service
            .search(SearchQuery {
                query: "rust".into(),
                ..Default::default()
            })
            .await
            .unwrap();
        assert!(found.feed.contains("rust"));
        assert!(
            service
                .feed(FeedQuery {
                    sort: Some("nope".into()),
                    ..Default::default()
                })
                .await
                .is_err()
        );

        assert_eq!(service.accounts().len(), 1);
        service.add(Account::demo()).unwrap();
        let rows = service.accounts();
        assert_eq!(rows.len(), 1);
        assert!(rows[0].active && rows[0].id == "demo");
        service.switch(accounts::IMPLICIT_ID).unwrap();
        let rows = service.accounts();
        assert!(rows.iter().any(|r| r.implicit && r.active));
        service.remove("demo").unwrap();
        assert!(service.switch("demo").is_err());
    }
}
