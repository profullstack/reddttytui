//! pit.world groups: the newsgroups at `social.<name>.pit.world`
//! (pit-usenet), read like a Usenet reader.
//!
//! How they map onto the app:
//! - the sidebar lists your subscribed groups (or every active group),
//! - a group (`FeedSpec::Subreddit("sci.math.help")`) is a list of threads,
//! - a thread's first post is the post body; the rest are its comment tree,
//! - Home merges the newest threads of your groups.
//!
//! A group belongs to the name it starts with (`sci.math.help` lives on
//! `social.sci.math.pit.world`), and post ids only count within one name, so
//! ids here carry the name: posts are `<name>~<thread>`, replies
//! `<name>~<thread>~<post>`.
//!
//! Reads need no account. Writes send `Authorization: Bearer pn_…`.

use std::sync::Mutex;
use std::time::Duration;

use async_trait::async_trait;
use serde_json::{Value, json};

use crate::error::ProviderError;
use crate::models::{
    Comment, CommentSort, FeedPage, FeedRequest, FeedSort, FeedSpec, Post, PostContent,
    SearchScope, Subreddit,
};
use crate::providers::traits::{
    ContentProvider, GroupInfo, NewPost, ProviderCapabilities, SubmittedPost,
};

/// Where every name's site lives; `{name}` is replaced.
pub const DEFAULT_HOST_TEMPLATE: &str = "https://social.{name}.pit.world";
/// Suggested hierarchies: classic Usenet plus what terminal people read.
/// A name that does not exist yet is created (with default groups) on its
/// first visit.
pub const DEFAULT_HIERARCHIES: [&str; 12] = [
    "alt.2600",
    "alt.binaries.movies",
    "sci.astro",
    "comp.lang",
    "comp.unix",
    "comp.os",
    "code.cli",
    "sci.crypt",
    "alt.cyberpunk",
    "rec.humor",
    "talk.bizarre",
    "news.announce",
];

/// Any name works for the network-wide endpoints (`/meta`, `/network/search`).
pub const BOOTSTRAP_NAME: &str = "comp.os";
const TIMEOUT: Duration = Duration::from_secs(15);
const MAX_BODY: usize = 4 * 1024 * 1024;

#[derive(Clone, Debug)]
pub struct PitNewsConfig {
    pub host_template: String,
    pub token: Option<String>,
    pub handle: Option<String>,
    pub user_agent: String,
}

impl PitNewsConfig {
    pub fn new(token: Option<String>, handle: Option<String>) -> Self {
        Self {
            host_template: DEFAULT_HOST_TEMPLATE.into(),
            token,
            handle,
            user_agent: format!(
                "reddttytui/{} (pit.world groups)",
                env!("CARGO_PKG_VERSION")
            ),
        }
    }
}

pub struct PitNewsProvider {
    http: reqwest::Client,
    config: PitNewsConfig,
    names: Mutex<Option<Vec<String>>>,
}

impl PitNewsProvider {
    pub fn new(config: PitNewsConfig) -> Result<Self, ProviderError> {
        let http = reqwest::Client::builder()
            .user_agent(config.user_agent.clone())
            .timeout(TIMEOUT)
            .connect_timeout(Duration::from_secs(10))
            .build()
            .map_err(|e| ProviderError::Network(format!("could not build HTTP client: {e}")))?;
        Ok(Self {
            http,
            config,
            names: Mutex::new(None),
        })
    }

    fn base(&self, name: &str) -> String {
        self.config.host_template.replace("{name}", name)
    }

    fn token(&self) -> Option<&str> {
        self.config
            .token
            .as_deref()
            .filter(|t| !t.trim().is_empty())
    }

    async fn get(&self, name: &str, path: &str) -> Result<Value, ProviderError> {
        let url = format!("{}/api/v1{path}", self.base(name));
        let mut request = self.http.get(url).header("Accept", "application/json");
        if let Some(token) = self.token() {
            request = request.bearer_auth(token);
        }
        read_json(request.send().await.map_err(network)?).await
    }

    async fn post(&self, name: &str, path: &str, body: Value) -> Result<Value, ProviderError> {
        let Some(token) = self.token() else {
            return Err(ProviderError::LoginRequired(
                "posting needs a pit.world account: press L and add \"pit.world groups\", or run `reddttytui login pit`.".into(),
            ));
        };
        let url = format!("{}/api/v1{path}", self.base(name));
        let response = self
            .http
            .post(url)
            .bearer_auth(token)
            .header("Accept", "application/json")
            .json(&body)
            .send()
            .await
            .map_err(network)?;
        read_json(response).await
    }

    /// Every name that has newsgroups (cached).
    pub async fn names(&self) -> Result<Vec<String>, ProviderError> {
        if let Some(names) = self.names.lock().ok().and_then(|n| n.clone()) {
            return Ok(names);
        }
        let meta = self.get(BOOTSTRAP_NAME, "/meta").await?;
        let names: Vec<String> = meta
            .get("names")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        if let Ok(mut cache) = self.names.lock() {
            *cache = Some(names.clone());
        }
        Ok(names)
    }

    /// The name a group lives on: the longest known name it starts with.
    async fn name_for_group(&self, group: &str) -> String {
        let names = self.names().await.unwrap_or_default();
        name_for_group(&names, group)
    }

    /// `Some(name)` when `spec` is a whole hierarchy rather than one group:
    /// a known name, or something that is not a group of any known name
    /// (it is made on first visit).
    async fn hierarchy_of(&self, spec: &str) -> Option<String> {
        let spec = spec.to_ascii_lowercase();
        let names = self.names().await.unwrap_or_default();
        if names.iter().any(|n| n.eq_ignore_ascii_case(&spec)) {
            return Some(spec);
        }
        let owner = name_for_group(&names, &spec);
        let is_group = self
            .groups_on(&owner)
            .await
            .map(|groups| groups.iter().any(|g| g.eq_ignore_ascii_case(&spec)))
            .unwrap_or(true);
        (!is_group && valid_name(&spec)).then_some(spec)
    }

    /// Group names on one name.
    async fn groups_on(&self, name: &str) -> Result<Vec<String>, ProviderError> {
        let json = self.get(name, "/groups").await?;
        Ok(json
            .get("groups")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|g| g.get("name").and_then(Value::as_str).map(str::to_string))
            .collect())
    }

    /// Threads of several groups at once, newest activity first.
    async fn threads_of(&self, groups: Vec<(String, String)>, limit: usize) -> Vec<Post> {
        let mut set = tokio::task::JoinSet::new();
        for (name, group) in groups {
            let url = format!(
                "{}/api/v1/groups/{}/threads?limit={limit}",
                self.base(&name),
                encode(&group)
            );
            let http = self.http.clone();
            set.spawn(async move {
                let response = http
                    .get(url)
                    .header("Accept", "application/json")
                    .send()
                    .await
                    .ok()?;
                let json = read_json(response).await.ok()?;
                Some((name, json))
            });
        }
        let mut posts = Vec::new();
        while let Some(joined) = set.join_next().await {
            if let Ok(Some((name, json))) = joined {
                posts.extend(thread_list(&name, &json));
            }
        }
        posts.sort_by_key(|p| std::cmp::Reverse(p.created_utc));
        posts
    }

    /// `(name, group)` for every group that has threads, busiest first.
    async fn active_groups(&self) -> Result<Vec<(String, String, i64)>, ProviderError> {
        let names = self.names().await?;
        let mut set = tokio::task::JoinSet::new();
        for name in names {
            let url = format!("{}/api/v1/groups", self.base(&name));
            let http = self.http.clone();
            set.spawn(async move {
                let response = http
                    .get(url)
                    .header("Accept", "application/json")
                    .send()
                    .await
                    .ok()?;
                Some((name, read_json(response).await.ok()?))
            });
        }
        let mut groups = Vec::new();
        while let Some(joined) = set.join_next().await {
            let Ok(Some((name, json))) = joined else {
                continue;
            };
            for g in json
                .get("groups")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let threads = g.get("threads").and_then(Value::as_i64).unwrap_or(0);
                if threads > 0
                    && let Some(group) = g.get("name").and_then(Value::as_str)
                {
                    let last = g
                        .get("last")
                        .and_then(Value::as_str)
                        .map(parse_date)
                        .unwrap_or(0);
                    groups.push((name.clone(), group.to_string(), last));
                }
            }
        }
        groups.sort_by_key(|g| std::cmp::Reverse(g.2));
        Ok(groups)
    }

    /// The signed-in account's subscriptions as `(name, group)`.
    async fn subscribed(&self) -> Result<Vec<(String, String)>, ProviderError> {
        if self.token().is_none() {
            return Ok(Vec::new());
        }
        let me = self.get(BOOTSTRAP_NAME, "/me").await?;
        Ok(me
            .get("subscriptions")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|s| {
                Some((
                    s.get("name")?.as_str()?.to_string(),
                    s.get("group")?.as_str()?.to_string(),
                ))
            })
            .collect())
    }
}

#[async_trait]
impl ContentProvider for PitNewsProvider {
    fn name(&self) -> &'static str {
        "pit.world groups"
    }

    fn short_name(&self) -> &'static str {
        "GROUPS"
    }

    fn display_name(&self) -> String {
        match &self.config.handle {
            Some(handle) => format!("pit.world groups · {handle}"),
            None => "pit.world groups".into(),
        }
    }

    fn is_demo(&self) -> bool {
        false
    }

    fn capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities {
            search: true,
            search_in_subreddit: true,
            saved: false,
            images: false,
            oauth: false,
            demo: false,
        }
    }

    /// Newsgroups are newest-activity first; there is nothing else to sort by.
    fn supported_sorts(&self, _spec: &FeedSpec) -> Vec<FeedSort> {
        vec![FeedSort::New]
    }

    async fn get_feed(&self, request: FeedRequest) -> Result<FeedPage, ProviderError> {
        let limit = request.limit.clamp(1, 100) as usize;
        match &request.spec {
            FeedSpec::Subreddit(group) => {
                if let Some(hierarchy) = self.hierarchy_of(group).await {
                    if request.after.is_some() {
                        return Ok(FeedPage::default());
                    }
                    let groups = self.groups_on(&hierarchy).await?;
                    let mut posts = self
                        .threads_of(
                            groups.into_iter().map(|g| (hierarchy.clone(), g)).collect(),
                            25,
                        )
                        .await;
                    posts.truncate(limit);
                    return Ok(FeedPage {
                        posts,
                        after: None,
                        has_more: false,
                    });
                }
                let name = self.name_for_group(group).await;
                let mut path = format!("/groups/{}/threads?limit={limit}", encode(group));
                if let Some(before) = &request.after {
                    path.push_str(&format!("&before={}", encode(before)));
                }
                let json = self.get(&name, &path).await?;
                let posts = thread_list(&name, &json);
                let after = (posts.len() >= limit)
                    .then(|| posts.last().and_then(|p| thread_number(&p.id)))
                    .flatten();
                Ok(FeedPage {
                    has_more: after.is_some(),
                    after,
                    posts,
                })
            }
            FeedSpec::Home | FeedSpec::Popular => {
                if request.after.is_some() {
                    return Ok(FeedPage::default());
                }
                let mut groups = if matches!(request.spec, FeedSpec::Home) {
                    self.subscribed().await.unwrap_or_default()
                } else {
                    Vec::new()
                };
                if groups.is_empty() {
                    groups = self
                        .active_groups()
                        .await?
                        .into_iter()
                        .take(20)
                        .map(|(name, group, _)| (name, group))
                        .collect();
                }
                let mut posts = self.threads_of(groups, 25).await;
                posts.truncate(limit);
                Ok(FeedPage {
                    posts,
                    after: None,
                    has_more: false,
                })
            }
            FeedSpec::Search { query, scope } => {
                if request.after.is_some() || query.trim().is_empty() {
                    return Ok(FeedPage::default());
                }
                let json = self
                    .get(
                        BOOTSTRAP_NAME,
                        &format!("/network/search?q={}&limit=50", encode(query)),
                    )
                    .await?;
                let only = match scope {
                    SearchScope::Subreddit(group) => Some(group.to_ascii_lowercase()),
                    SearchScope::All => None,
                };
                let posts = search_hits(&json)
                    .into_iter()
                    .filter(|p| {
                        only.as_deref().is_none_or(|g| {
                            let sub = p.subreddit.to_ascii_lowercase();
                            sub == g || sub.starts_with(&format!("{g}."))
                        })
                    })
                    .collect();
                Ok(FeedPage {
                    posts,
                    after: None,
                    has_more: false,
                })
            }
        }
    }

    async fn get_post(&self, post_id: &str) -> Result<Post, ProviderError> {
        let (name, thread) = split_post_id(post_id)?;
        let json = self.get(&name, &format!("/threads/{thread}")).await?;
        let (post, _) = thread_detail(&name, &json)?;
        Ok(post)
    }

    async fn get_comments(
        &self,
        post_id: &str,
        _sort: CommentSort,
    ) -> Result<Vec<Comment>, ProviderError> {
        let (name, thread) = split_post_id(post_id)?;
        let json = self.get(&name, &format!("/threads/{thread}")).await?;
        let (_, comments) = thread_detail(&name, &json)?;
        Ok(comments)
    }

    async fn get_subreddit(&self, group: &str) -> Result<Subreddit, ProviderError> {
        if let Some(hierarchy) = self.hierarchy_of(group).await {
            let meta = self.get(&hierarchy, "/meta").await?;
            let mut sub = Subreddit::new(&hierarchy);
            sub.title = hierarchy.clone();
            sub.description = str_of(&meta, "tagline");
            return Ok(sub);
        }
        let name = self.name_for_group(group).await;
        let json = self.get(&name, "/groups").await?;
        let found = json
            .get("groups")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .find(|g| {
                g.get("name")
                    .and_then(Value::as_str)
                    .is_some_and(|n| n.eq_ignore_ascii_case(group))
            })
            .ok_or_else(|| ProviderError::NotFound(format!("no group named {group}")))?;
        let mut sub = Subreddit::new(group);
        sub.title = group.to_string();
        sub.description = found
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        sub.subscribers = found.get("posts").and_then(Value::as_u64).unwrap_or(0);
        Ok(sub)
    }

    /// Your subscribed groups; without any, every group that has threads.
    async fn subscriptions(&self) -> Result<Vec<String>, ProviderError> {
        let mut groups: Vec<String> = self
            .subscribed()
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|(_, group)| group)
            .collect();
        if groups.is_empty() {
            // Nothing joined yet: the suggested hierarchies, plus every
            // group where something is happening.
            groups = DEFAULT_HIERARCHIES.iter().map(|s| s.to_string()).collect();
            groups.extend(
                self.active_groups()
                    .await
                    .unwrap_or_default()
                    .into_iter()
                    .map(|(_, group, _)| group),
            );
        }
        groups.sort();
        groups.dedup();
        Ok(groups)
    }

    fn can_write(&self) -> bool {
        self.token().is_some()
    }

    fn plain_names(&self) -> bool {
        true
    }

    async fn discover_groups(
        &self,
        query: &str,
        limit: usize,
    ) -> Result<Vec<GroupInfo>, ProviderError> {
        let limit = limit.clamp(1, 50);
        let joined: std::collections::HashSet<String> = self
            .subscribed()
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|(_, g)| g.to_ascii_lowercase())
            .collect();
        let query = query.trim().trim_start_matches("r/").to_ascii_lowercase();
        let names = self.names().await.unwrap_or_default();
        let mut out: Vec<GroupInfo> = Vec::new();
        let hierarchy = |name: &str| GroupInfo {
            name: name.to_string(),
            description: String::new(),
            kind: "hierarchy".into(),
            threads: 0,
            joined: false,
        };
        if query.is_empty() {
            // Instant: the suggested hierarchies, no network scan.
            out.extend(DEFAULT_HIERARCHIES.iter().map(|n| hierarchy(n)));
        } else {
            // Whole hierarchies whose name matches, then groups anywhere.
            let mut hierarchies: Vec<&String> = names
                .iter()
                .filter(|n| n.contains(query.as_str()))
                .collect();
            hierarchies.sort_by_key(|n| (!n.starts_with(query.as_str()), n.len()));
            out.extend(hierarchies.into_iter().map(|n| hierarchy(n)));
            out.extend(
                DEFAULT_HIERARCHIES
                    .iter()
                    .filter(|n| n.contains(query.as_str()))
                    .map(|n| hierarchy(n)),
            );
            let json = self
                .get(
                    BOOTSTRAP_NAME,
                    &format!("/network/search?q={}&limit={limit}", encode(&query)),
                )
                .await?;
            for g in json
                .get("groups")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let name = str_of(g, "name");
                if name.is_empty() {
                    continue;
                }
                out.push(GroupInfo {
                    joined: joined.contains(&name.to_ascii_lowercase()),
                    description: str_of(g, "description"),
                    threads: g.get("threads").and_then(Value::as_u64).unwrap_or(0),
                    kind: "group".into(),
                    name,
                });
            }
            // A new hierarchy is made on its first visit: offer what was typed.
            if valid_name(&query) && !out.iter().any(|g| g.name == query) {
                let mut new = hierarchy(&query);
                new.description = "new: opening it creates it".into();
                out.push(new);
            }
        }
        let mut seen = std::collections::HashSet::new();
        out.retain(|g| seen.insert(g.name.to_ascii_lowercase()));
        out.truncate(limit);
        Ok(out)
    }

    async fn join_group(&self, group: &str, on: bool) -> Result<(), ProviderError> {
        let name = self.name_for_group(group).await;
        self.post(
            &name,
            &format!("/groups/{}/subscribe", encode(group)),
            json!({ "on": on }),
        )
        .await?;
        Ok(())
    }

    async fn submit_comment(&self, parent: &str, text: &str) -> Result<Comment, ProviderError> {
        if text.trim().is_empty() {
            return Err(ProviderError::InvalidInput("the reply is empty".into()));
        }
        let (name, thread, post) = split_parent(parent)?;
        let mut body = json!({ "body": text });
        if let Some(post) = post {
            body["parent"] = json!(post);
        }
        let created = self
            .post(&name, &format!("/threads/{thread}/replies"), body)
            .await?;
        Ok(comment_from(&name, &created))
    }

    async fn submit_post(&self, post: &NewPost) -> Result<SubmittedPost, ProviderError> {
        let group = post.subreddit.trim().trim_start_matches("r/").to_string();
        if group.is_empty() || post.title.trim().is_empty() {
            return Err(ProviderError::InvalidInput(
                "a thread needs a group and a subject".into(),
            ));
        }
        // Newsgroups are plain text: a link post becomes a body that starts
        // with the link.
        let body = match &post.url {
            Some(url) if post.body.trim().is_empty() => url.clone(),
            Some(url) => format!("{url}\n\n{}", post.body),
            None => post.body.clone(),
        };
        if body.trim().is_empty() {
            return Err(ProviderError::InvalidInput(
                "a thread needs some text".into(),
            ));
        }
        // A whole hierarchy is open: start the thread in its catch-all group.
        let (name, group) = match self.hierarchy_of(&group).await {
            Some(hierarchy) => (hierarchy.clone(), format!("{hierarchy}.misc")),
            None => (self.name_for_group(&group).await, group),
        };
        let created = self
            .post(
                &name,
                &format!("/groups/{}/threads", encode(&group)),
                json!({ "subject": post.title.trim(), "body": body }),
            )
            .await?;
        let thread = created
            .get("thread")
            .or_else(|| created.get("id"))
            .and_then(Value::as_i64)
            .ok_or_else(|| {
                ProviderError::Parse("the server did not return the new thread".into())
            })?;
        Ok(SubmittedPost {
            id: format!("{name}~{thread}"),
            url: str_of(&created, "url"),
        })
    }
}

/// `a.b` style: lowercase labels of letters, digits and hyphens.
pub fn valid_name(name: &str) -> bool {
    let labels: Vec<&str> = name.split('.').collect();
    labels.len() >= 2
        && labels.iter().all(|l| {
            !l.is_empty()
                && l.len() <= 30
                && l.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        })
}

/// The longest name in `names` that `group` belongs to; without one, the
/// first two labels (`sci.math.help` → `sci.math`).
pub fn name_for_group(names: &[String], group: &str) -> String {
    let lower = group.to_ascii_lowercase();
    names
        .iter()
        .filter(|n| {
            let n = n.to_ascii_lowercase();
            lower == n || lower.starts_with(&format!("{n}."))
        })
        .max_by_key(|n| n.len())
        .cloned()
        .unwrap_or_else(|| lower.split('.').take(2).collect::<Vec<_>>().join("."))
}

fn split_post_id(id: &str) -> Result<(String, i64), ProviderError> {
    let mut parts = id.split('~');
    let name = parts.next().unwrap_or_default();
    let thread = parts.next().and_then(|t| t.parse::<i64>().ok());
    match thread {
        Some(thread) if !name.is_empty() => Ok((name.to_string(), thread)),
        _ => Err(ProviderError::InvalidInput(format!(
            "not a pit.world thread id: {id}"
        ))),
    }
}

/// `t3_<name>~<thread>` (reply to the thread) or `t1_<name>~<thread>~<post>`.
fn split_parent(parent: &str) -> Result<(String, i64, Option<i64>), ProviderError> {
    let id = parent
        .strip_prefix("t3_")
        .or_else(|| parent.strip_prefix("t1_"))
        .unwrap_or(parent);
    let (name, thread) = split_post_id(id)?;
    let post = id.split('~').nth(2).and_then(|p| p.parse::<i64>().ok());
    Ok((name, thread, post))
}

fn thread_number(id: &str) -> Option<String> {
    id.split('~').nth(1).map(str::to_string)
}

fn str_of(v: &Value, key: &str) -> String {
    v.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn parse_date(s: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(s)
        .map(|d| d.timestamp())
        .unwrap_or(0)
}

fn encode(s: &str) -> String {
    url::form_urlencoded::byte_serialize(s.as_bytes()).collect()
}

fn post_from(name: &str, p: &Value, body: String) -> Post {
    let thread = p
        .get("thread")
        .or_else(|| p.get("id"))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let date = p
        .get("last")
        .or_else(|| p.get("date"))
        .and_then(Value::as_str)
        .map(parse_date)
        .unwrap_or(0);
    let deleted = p.get("deleted").and_then(Value::as_bool).unwrap_or(false);
    Post {
        id: format!("{name}~{thread}"),
        subreddit: str_of(p, "group"),
        author: p
            .get("from")
            .and_then(Value::as_str)
            .unwrap_or("[unknown]")
            .to_string(),
        title: str_of(p, "subject"),
        body,
        created_utc: date,
        score: 0,
        num_comments: p.get("replies").and_then(Value::as_u64).unwrap_or(0) as u32,
        permalink: str_of(p, "url"),
        content: PostContent::Text,
        flair: p
            .get("supporter")
            .and_then(Value::as_bool)
            .filter(|s| *s)
            .map(|_| "supporter".into()),
        nsfw: false,
        spoiler: false,
        stickied: false,
        locked: false,
        removed: deleted,
        is_self: true,
        domain: None,
        thumbnail: None,
    }
}

/// `{"threads": [...]}` from `/groups/{g}/threads`.
fn thread_list(name: &str, json: &Value) -> Vec<Post> {
    json.get("threads")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|t| post_from(name, t, String::new()))
        .collect()
}

/// `{"threads": [...]}` from `/network/search`: hits carry their name.
fn search_hits(json: &Value) -> Vec<Post> {
    json.get("threads")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|hit| {
            let name = hit.get("hierarchy").and_then(Value::as_str)?;
            let url = str_of(hit, "url");
            let thread: i64 = url.rsplit("/t/").next()?.split('#').next()?.parse().ok()?;
            let mut value = hit.clone();
            value["thread"] = json!(thread);
            Some(post_from(name, &value, str_of(hit, "snippet")))
        })
        .collect()
}

fn comment_from(name: &str, p: &Value) -> Comment {
    let thread = p.get("thread").and_then(Value::as_i64).unwrap_or(0);
    let id = p.get("id").and_then(Value::as_i64).unwrap_or(0);
    let deleted = p.get("deleted").and_then(Value::as_bool).unwrap_or(false);
    let mut comment = Comment::new(
        format!("{name}~{thread}~{id}"),
        p.get("from").and_then(Value::as_str).unwrap_or("[unknown]"),
        if deleted {
            "[deleted]".to_string()
        } else {
            str_of(p, "body")
        },
    );
    comment.parent_id = p
        .get("parent")
        .and_then(Value::as_i64)
        .map(|parent| format!("{name}~{thread}~{parent}"));
    comment.created_utc = p
        .get("date")
        .and_then(Value::as_str)
        .map(parse_date)
        .unwrap_or(0);
    comment.deleted = deleted;
    comment
}

/// `/threads/{id}`: the first post is the post; the others nest under it.
fn thread_detail(name: &str, json: &Value) -> Result<(Post, Vec<Comment>), ProviderError> {
    let posts = json
        .get("posts")
        .and_then(Value::as_array)
        .filter(|p| !p.is_empty())
        .ok_or_else(|| ProviderError::NotFound("that thread is empty or gone".into()))?;
    let root = posts
        .iter()
        .find(|p| p.get("parent").is_none_or(Value::is_null))
        .unwrap_or(&posts[0]);
    let root_id = root.get("id").and_then(Value::as_i64).unwrap_or(0);
    let mut post = post_from(name, root, str_of(root, "body"));
    post.num_comments = posts.len().saturating_sub(1) as u32;

    let replies: Vec<Comment> = posts
        .iter()
        .filter(|p| p.get("id").and_then(Value::as_i64) != Some(root_id))
        .map(|p| comment_from(name, p))
        .collect();
    let root_full = format!(
        "{name}~{}~{root_id}",
        root.get("thread").and_then(Value::as_i64).unwrap_or(0)
    );
    Ok((post, nest(replies, &root_full)))
}

/// Build the reply tree: replies to the root (or to a missing post) are
/// top level; the rest hang under their parent.
fn nest(comments: Vec<Comment>, root: &str) -> Vec<Comment> {
    use std::collections::HashMap;
    let ids: std::collections::HashSet<String> = comments.iter().map(|c| c.id.clone()).collect();
    let mut children: HashMap<String, Vec<Comment>> = HashMap::new();
    let mut top = Vec::new();
    for comment in comments {
        match comment.parent_id.clone() {
            Some(parent) if parent != root && ids.contains(&parent) => {
                children.entry(parent).or_default().push(comment)
            }
            _ => top.push(comment),
        }
    }
    fn attach(mut c: Comment, children: &mut HashMap<String, Vec<Comment>>) -> Comment {
        if let Some(kids) = children.remove(&c.id) {
            c.replies = kids.into_iter().map(|k| attach(k, children)).collect();
        }
        c
    }
    top.into_iter().map(|c| attach(c, &mut children)).collect()
}

fn network(error: reqwest::Error) -> ProviderError {
    if error.is_timeout() {
        ProviderError::Timeout(TIMEOUT.as_secs())
    } else {
        ProviderError::Network(error.to_string())
    }
}

async fn read_json(response: reqwest::Response) -> Result<Value, ProviderError> {
    let status = response.status();
    let mut bytes = Vec::new();
    let mut response = response;
    while let Some(chunk) = response.chunk().await.map_err(network)? {
        if bytes.len() + chunk.len() > MAX_BODY {
            return Err(ProviderError::Parse("response too large".into()));
        }
        bytes.extend_from_slice(&chunk);
    }
    let text = String::from_utf8_lossy(&bytes);
    let json: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    if status.is_success() {
        return if json.is_null() {
            Err(ProviderError::Parse("expected JSON from pit.world".into()))
        } else {
            Ok(json)
        };
    }
    let message = json
        .get("error")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| text.chars().take(200).collect());
    Err(match status.as_u16() {
        401 => ProviderError::LoginRequired(format!(
            "{message}. Sign in again: press L, or run `reddttytui login pit`."
        )),
        403 => ProviderError::Forbidden(message),
        404 => ProviderError::NotFound(message),
        429 => ProviderError::RateLimited { retry_after: None },
        400 | 422 => ProviderError::InvalidInput(message),
        code => ProviderError::Server(code, message),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_belong_to_the_longest_matching_name() {
        let names = vec![
            "comp.os".to_string(),
            "comp".to_string(),
            "sci.math".to_string(),
        ];
        assert_eq!(name_for_group(&names, "comp.os.misc"), "comp.os");
        assert_eq!(name_for_group(&names, "sci.math"), "sci.math");
        assert_eq!(name_for_group(&[], "alt.drugs.misc"), "alt.drugs");
    }

    #[test]
    fn ids_carry_the_name() {
        assert_eq!(split_post_id("comp.os~12").unwrap(), ("comp.os".into(), 12));
        assert_eq!(
            split_parent("t1_comp.os~12~30").unwrap(),
            ("comp.os".into(), 12, Some(30))
        );
        assert_eq!(
            split_parent("t3_comp.os~12").unwrap(),
            ("comp.os".into(), 12, None)
        );
        assert!(split_post_id("abc").is_err());
    }

    #[test]
    fn a_thread_becomes_a_post_and_a_reply_tree() {
        let json = json!({"thread": 5, "group": "comp.os.misc", "posts": [
            {"id": 5, "thread": 5, "parent": null, "group": "comp.os.misc", "from": "ann", "subject": "Hi", "date": "2026-12-07T08:34:54.794Z", "body": "root", "deleted": false, "url": "https://x/t/5"},
            {"id": 6, "thread": 5, "parent": 5, "group": "comp.os.misc", "from": "bob", "subject": "Re: Hi", "date": "2026-12-07T09:00:00Z", "body": "one", "deleted": false},
            {"id": 7, "thread": 5, "parent": 6, "group": "comp.os.misc", "from": "cy", "subject": "Re: Hi", "date": "2026-12-07T10:00:00Z", "body": "two", "deleted": false},
            {"id": 8, "thread": 5, "parent": 5, "group": "comp.os.misc", "from": "di", "subject": "Re: Hi", "date": "2026-12-07T11:00:00Z", "body": "x", "deleted": true}
        ]});
        let (post, comments) = thread_detail("comp.os", &json).unwrap();
        assert_eq!(post.id, "comp.os~5");
        assert_eq!(post.title, "Hi");
        assert_eq!(post.body, "root");
        assert_eq!(post.num_comments, 3);
        assert_eq!(comments.len(), 2);
        assert_eq!(comments[0].id, "comp.os~5~6");
        assert_eq!(comments[0].replies[0].id, "comp.os~5~7");
        assert_eq!(comments[1].body, "[deleted]");
    }

    #[test]
    fn search_hits_find_their_thread_from_the_url() {
        let json = json!({"threads": [{"id": 9, "group": "comp.os.misc", "hierarchy": "comp.os", "subject": "S", "from": "a", "date": "2026-12-07T08:34:54Z", "url": "https://social.comp.os.pit.world/t/4#p9", "snippet": "…"}]});
        let posts = search_hits(&json);
        assert_eq!(posts[0].id, "comp.os~4");
        assert_eq!(posts[0].subreddit, "comp.os.misc");
    }
}
