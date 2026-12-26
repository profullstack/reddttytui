//! Old Reddit (`old.reddit.com`) HTML provider.

use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};

use async_trait::async_trait;
use chrono::Utc;
use scraper::{ElementRef, Html};
use url::Url;

use crate::error::ProviderError;
use crate::models::{
    Comment, CommentSort, FeedPage, FeedRequest, FeedSort, FeedSpec, MediaItem, Post, PostContent,
    Subreddit,
};
use crate::providers::traits::{ContentProvider, NewPost, ProviderCapabilities, SubmittedPost};

use super::client::{HtmlClient, HtmlClientConfig};
use super::parser::{
    absolute_url, all_in, attr, detect_gate, direct_child, direct_children, first_in,
    has_any_class, has_class, html_to_text, is_gallery_url, is_image_url, is_video_url,
    meta_content, next_page_url, parse_count, parse_timestamp, selector, structure_error, text,
};
use super::{HtmlState, comments_url, listing_url, sort_options};

pub struct OldRedditProvider {
    client: HtmlClient,
    state: HtmlState,
}

impl OldRedditProvider {
    pub fn new(config: HtmlClientConfig) -> Result<Self, ProviderError> {
        Ok(Self {
            client: HtmlClient::new(&config)?,
            state: HtmlState::default(),
        })
    }

    fn parse_feed(&self, doc: &Html, page: &Url, now: i64) -> Result<Vec<Post>, ProviderError> {
        let listing_present = doc
            .select(&selector(
                "#siteTable, div.sitetable.linklisting, div.linklisting, div.thing.link",
            ))
            .next()
            .is_some();
        if !listing_present {
            if let Some(gate) = detect_gate(doc) {
                return Err(gate);
            }
            return Err(structure_error(
                "Old Reddit",
                "no post listing (#siteTable / .linklisting) was found",
            ));
        }

        let mut posts = Vec::new();
        let mut seen = HashSet::new();
        let mut promoted_skipped = 0usize;
        for element in doc.select(&selector("div.thing")) {
            if has_class(element, "comment") || has_class(element, "morechildren") {
                continue;
            }
            if has_any_class(element, &["promoted", "promotedlink"]) {
                promoted_skipped += 1;
                continue;
            }
            let Some(post) = parse_post(element, page, now) else {
                continue;
            };
            if seen.insert(post.id.clone()) {
                posts.push(post);
            }
        }
        if posts.is_empty() && promoted_skipped == 0 {
            // A listing container with no posts is a legitimate empty feed.
            return Ok(posts);
        }
        Ok(posts)
    }

    fn parse_comments(
        &self,
        doc: &Html,
        page: &Url,
        now: i64,
    ) -> Result<Vec<Comment>, ProviderError> {
        let container = first_in(
            doc.root_element(),
            "div.commentarea div.nestedlisting, div.commentarea div.listing, div.nestedlisting",
        );
        let Some(container) = container else {
            if let Some(gate) = detect_gate(doc) {
                return Err(gate);
            }
            return Err(structure_error(
                "Old Reddit",
                "no comment listing was found",
            ));
        };
        let mut comments = Vec::new();
        let counter = AtomicU64::new(0);
        for comment in direct_children(container, "div", "thing") {
            // `morechildren` stubs need Reddit's JSON API, which an HTML
            // provider does not call. Ignore them rather than showing a fake
            // comment or a button that cannot work.
            if has_class(comment, "comment") {
                comments.push(parse_comment(comment, page, now, &counter));
            }
        }
        Ok(comments)
    }

    fn parse_subreddit(&self, doc: &Html, fallback_name: &str) -> Subreddit {
        let mut subreddit = Subreddit::new(fallback_name);
        if let Some(name) = first_in(doc.root_element(), "span.pagename a")
            .or_else(|| first_in(doc.root_element(), "span.redditname a"))
            .map(text)
        {
            let name = name.trim().trim_start_matches("r/").to_string();
            if !name.is_empty() {
                subreddit.name = name.clone();
                if subreddit.title.is_empty() || subreddit.title == fallback_name {
                    subreddit.title = name;
                }
            }
        }
        if let Some(title) = first_in(doc.root_element(), ".titlebox h1")
            .or_else(|| first_in(doc.root_element(), "title"))
            .map(text)
            .filter(|value| !value.is_empty())
        {
            let title = title.split('•').next().unwrap_or(&title).trim().to_string();
            if !title.is_empty() {
                subreddit.title = title;
            }
        }
        subreddit.description = first_in(doc.root_element(), ".side .usertext-body .md")
            .map(html_to_text)
            .filter(|value| !value.is_empty())
            .or_else(|| meta_content(doc, "description"))
            .unwrap_or_default();
        subreddit.subscribers = first_in(doc.root_element(), ".subscribers .number")
            .map(text)
            .map(|value| parse_count(&value) as u64)
            .unwrap_or(0);
        subreddit.active_users =
            first_in(doc.root_element(), ".users-online .number, .users-online")
                .map(text)
                .map(|value| parse_count(&value) as u64)
                .unwrap_or(0);
        subreddit.over18 = first_in(doc.root_element(), ".over18").is_some()
            || doc
                .select(&selector("body.over18, div.thing.over18"))
                .next()
                .is_some();
        subreddit
    }
}

impl OldRedditProvider {
    /// The session's anti-CSRF token, required by every legacy write.
    async fn modhash(&self) -> Result<String, ProviderError> {
        let me = self.client.session_json("/api/me.json", None, None).await?;
        me.pointer("/data/modhash")
            .and_then(serde_json::Value::as_str)
            .filter(|m| !m.is_empty())
            .map(str::to_string)
            .ok_or_else(|| {
                ProviderError::LoginRequired(
                    "Reddit did not recognise the session cookie. Log in again with `reddttytui login session`.".into(),
                )
            })
    }

    async fn write(
        &self,
        path: &str,
        mut form: Vec<(&str, String)>,
    ) -> Result<serde_json::Value, ProviderError> {
        let modhash = self.modhash().await?;
        form.push(("uh", modhash.clone()));
        form.push(("api_type", "json".into()));
        let json = self
            .client
            .session_json(path, Some(&form), Some(&modhash))
            .await?;
        crate::providers::reddit::write_result(&json)
    }

    async fn subscriptions_from_menu(&self) -> Result<Vec<String>, ProviderError> {
        let url = self
            .client
            .base()
            .join("/")
            .map_err(|e| ProviderError::InvalidInput(e.to_string()))?;
        let page = self.client.fetch(&url).await?;
        Ok(parse_subscription_menu(&page.body))
    }
}

/// Names from a `/subreddits/mine` JSON listing.
pub(crate) fn parse_subscription_listing(json: &serde_json::Value) -> Vec<String> {
    json.pointer("/data/children")
        .and_then(serde_json::Value::as_array)
        .map(|children| {
            children
                .iter()
                .filter_map(|c| {
                    c.pointer("/data/display_name")
                        .and_then(serde_json::Value::as_str)
                })
                .filter(|name| !name.starts_with("u_"))
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// Names from the "my subreddits" dropdown (`div.srdrop a.choice`) or the
/// subreddit bar (`#sr-header-area a`) of a signed-in old.reddit page.
pub(crate) fn parse_subscription_menu(html: &str) -> Vec<String> {
    let doc = Html::parse_document(html);
    let mut names = Vec::new();
    for selector in [
        "div.drop-choices.srdrop a.choice",
        "#sr-header-area .sr-list a",
    ] {
        let Ok(sel) = scraper::Selector::parse(selector) else {
            continue;
        };
        for a in doc.select(&sel) {
            let href = a.value().attr("href").unwrap_or_default();
            let Some(rest) = href.split("/r/").nth(1) else {
                continue;
            };
            let name: String = rest
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect();
            let lower = name.to_ascii_lowercase();
            if name.len() >= 2
                && !matches!(
                    lower.as_str(),
                    "all" | "popular" | "random" | "friends" | "mod" | "randnsfw"
                )
                && !names.iter().any(|n: &String| n.eq_ignore_ascii_case(&name))
            {
                names.push(name);
            }
        }
        if !names.is_empty() {
            break;
        }
    }
    names
}

#[async_trait]
impl ContentProvider for OldRedditProvider {
    fn name(&self) -> &'static str {
        "Old Reddit HTML"
    }

    async fn subscriptions(&self) -> Result<Vec<String>, ProviderError> {
        if !self.client.has_session() {
            return Err(ProviderError::Unsupported(
                "sign in with a session account to see your subscriptions".into(),
            ));
        }
        // The JSON listing pages through every subscription; old.reddit
        // answers it for a cookie session. If it is refused, fall back to the
        // "my subreddits" menu every signed-in page carries.
        let mut names = Vec::new();
        let mut after: Option<String> = None;
        for _ in 0..20 {
            let mut url = self
                .client
                .base()
                .join("/subreddits/mine/subscriber.json")
                .map_err(|e| ProviderError::InvalidInput(e.to_string()))?;
            {
                let mut q = url.query_pairs_mut();
                q.append_pair("limit", "100");
                q.append_pair("raw_json", "1");
                if let Some(cursor) = &after {
                    q.append_pair("after", cursor);
                }
            }
            let page = match self.client.fetch(&url).await {
                Ok(page) => page,
                Err(error) if names.is_empty() => {
                    tracing::info!(error = %error, "subscription JSON refused; reading the menu");
                    return self.subscriptions_from_menu().await;
                }
                Err(_) => break,
            };
            let Ok(json) = serde_json::from_str::<serde_json::Value>(&page.body) else {
                if names.is_empty() {
                    return self.subscriptions_from_menu().await;
                }
                break;
            };
            names.extend(parse_subscription_listing(&json));
            after = json
                .pointer("/data/after")
                .and_then(serde_json::Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            if after.is_none() {
                break;
            }
        }
        names.sort_by_key(|n| n.to_ascii_lowercase());
        names.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
        Ok(names)
    }

    fn short_name(&self) -> &'static str {
        "OLD REDDIT"
    }

    fn display_name(&self) -> String {
        format!(
            "OLD REDDIT · {}",
            self.client.base().host_str().unwrap_or("old.reddit.com")
        )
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

    fn can_write(&self) -> bool {
        self.client.has_session() && self.client.ensure_allowed().is_ok()
    }

    async fn submit_comment(&self, parent: &str, text: &str) -> Result<Comment, ProviderError> {
        if text.trim().is_empty() {
            return Err(ProviderError::InvalidInput("the comment is empty".into()));
        }
        let data = self
            .write(
                "/api/comment",
                vec![("thing_id", parent.to_string()), ("text", text.to_string())],
            )
            .await?;
        crate::providers::reddit::comment_from_write(&data, parent, text)
    }

    async fn submit_post(&self, post: &NewPost) -> Result<SubmittedPost, ProviderError> {
        let (subreddit, mut form) = crate::providers::reddit::submit_form(post)?;
        form.push(("sr", subreddit));
        let data = self.write("/api/submit", form).await?;
        crate::providers::reddit::submitted_post(&data)
    }

    fn supported_sorts(&self, spec: &FeedSpec) -> Vec<FeedSort> {
        sort_options(spec)
    }

    async fn get_feed(&self, request: FeedRequest) -> Result<FeedPage, ProviderError> {
        let url = if let Some(after) = &request.after {
            Url::parse(after).map_err(|_| {
                ProviderError::InvalidInput("invalid pagination URL from the HTML source".into())
            })?
        } else {
            listing_url(self.client.base(), &request, super::HtmlFlavor::OldReddit)?
        };
        let page = self.client.fetch(&url).await?;
        let doc = Html::parse_document(&page.body);
        let now = Utc::now().timestamp();
        let posts = self.parse_feed(&doc, &page.url, now)?;
        if let FeedSpec::Subreddit(name) = &request.spec
            && !posts.is_empty()
        {
            self.state
                .remember_subreddit(self.parse_subreddit(&doc, name));
        }
        self.state.remember_posts(&posts);
        let next = next_page_url(&doc, &page.url);
        Ok(FeedPage {
            posts,
            has_more: next.is_some(),
            after: next,
        })
    }

    async fn get_post(&self, post_id: &str) -> Result<Post, ProviderError> {
        let lookup_id = post_id.trim().trim_start_matches("t3_");
        if self.state.is_post_detailed(lookup_id)
            && let Some(post) = self.state.cached_post(lookup_id)
        {
            return Ok(post);
        }
        let url = match self.state.post_url(lookup_id) {
            Some(url) => Url::parse(&url)
                .map_err(|e| ProviderError::Parse(format!("invalid post URL: {e}")))?,
            // Not seen in a feed yet (CLI, MCP and API callers open posts by
            // id): use the source's canonical short comments route.
            None => {
                let id = post_id.trim().trim_start_matches("t3_");
                if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric()) {
                    return Err(ProviderError::InvalidInput(format!(
                        "invalid post id `{post_id}`"
                    )));
                }
                self.client.base().join(&format!("/comments/{id}/"))?
            }
        };
        let page = self.client.fetch(&url).await?;
        let doc = Html::parse_document(&page.body);
        let now = Utc::now().timestamp();
        let posts = self.parse_feed(&doc, &page.url, now)?;
        let post = posts
            .into_iter()
            .find(|post| post.id == lookup_id)
            .ok_or_else(|| {
                ProviderError::NotFound(format!("post {post_id} was not on the HTML page"))
            })?;
        self.state.remember_posts(std::slice::from_ref(&post));
        self.state.mark_post_detailed(&post.id);
        Ok(post)
    }

    async fn get_comments(
        &self,
        post_id: &str,
        sort: CommentSort,
    ) -> Result<Vec<Comment>, ProviderError> {
        let url = comments_url(
            &self.state,
            self.client.base(),
            post_id,
            sort,
            true,
            super::HtmlFlavor::OldReddit,
        )?;
        let page = self.client.fetch(&url).await?;
        let doc = Html::parse_document(&page.body);
        let now = Utc::now().timestamp();
        self.parse_comments(&doc, &page.url, now)
    }

    async fn get_subreddit(&self, name: &str) -> Result<Subreddit, ProviderError> {
        let name = crate::utils::text::normalize_subreddit(name)
            .ok_or_else(|| ProviderError::InvalidInput("invalid subreddit name".into()))?;
        if let Some(subreddit) = self.state.cached_subreddit(&name) {
            return Ok(subreddit);
        }
        let url = self.client.base().join(&format!("/r/{name}/"))?;
        let page = self.client.fetch(&url).await?;
        let doc = Html::parse_document(&page.body);
        let subreddit = self.parse_subreddit(&doc, &name);
        self.state.remember_subreddit(subreddit.clone());
        Ok(subreddit)
    }
}

fn parse_post(element: ElementRef<'_>, page: &Url, now: i64) -> Option<Post> {
    let id = post_id(element)?;
    let title = first_in(element, "a.title")
        .or_else(|| first_in(element, "p.title a"))
        .map(text)
        .unwrap_or_default();
    let author = attr(element, "data-author")
        .map(str::to_string)
        .or_else(|| first_in(element, "a.author").map(text))
        .unwrap_or_else(|| "[deleted]".into());
    let subreddit = attr(element, "data-subreddit")
        .map(str::to_string)
        .or_else(|| {
            first_in(element, "a.subreddit")
                .map(|node| text(node).trim_start_matches("r/").to_string())
        })
        .unwrap_or_default();
    let score = attr(element, "data-score")
        .and_then(|value| value.parse::<i64>().ok())
        .unwrap_or_else(|| {
            first_in(element, "div.score, span.score")
                .map(text)
                .map(|value| parse_count(&value))
                .unwrap_or(0)
        });
    let num_comments = attr(element, "data-comments-count")
        .and_then(|value| value.parse::<u32>().ok())
        .unwrap_or_else(|| {
            first_in(element, "a.comments")
                .map(text)
                .map(|value| parse_count(&value).max(0) as u32)
                .unwrap_or(0)
        });
    let created_utc = attr(element, "data-timestamp")
        .and_then(|value| parse_timestamp(value, now))
        .or_else(|| {
            first_in(element, "time.live-timestamp, time").and_then(|node| {
                attr(node, "datetime")
                    .and_then(|value| parse_timestamp(value, now))
                    .or_else(|| attr(node, "title").and_then(|value| parse_timestamp(value, now)))
                    .or_else(|| Some(parse_timestamp(&text(node), now)).flatten())
            })
        })
        .unwrap_or(0);

    let permalink = attr(element, "data-permalink")
        .and_then(|value| absolute_url(page, value))
        .or_else(|| {
            first_in(element, "a.comments")
                .and_then(|node| attr(node, "href"))
                .and_then(|href| absolute_url(page, href))
        })
        .unwrap_or_default();
    let external = attr(element, "data-url")
        .and_then(|value| absolute_url(page, value))
        .or_else(|| {
            first_in(element, "a.title")
                .and_then(|node| attr(node, "href"))
                .and_then(|href| absolute_url(page, href))
        });
    let domain = attr(element, "data-domain")
        .map(str::to_string)
        .or_else(|| first_in(element, "span.domain a, span.domain").map(text));

    let body_md = first_in(element, "div.expando div.usertext-body div.md")
        .or_else(|| first_in(element, "div.usertext-body div.md"));
    let body = body_md.map(html_to_text).unwrap_or_default();
    let thumbnail = thumbnail(element, page);
    let nsfw = attr(element, "data-nsfw").is_some_and(|value| value.eq_ignore_ascii_case("true"))
        || has_any_class(element, &["over18", "nsfw"]);
    let spoiler = attr(element, "data-spoiler")
        .is_some_and(|value| value.eq_ignore_ascii_case("true"))
        || has_class(element, "spoiler");
    let stickied = attr(element, "data-stickied")
        .is_some_and(|value| value.eq_ignore_ascii_case("true"))
        || has_class(element, "stickied");
    let locked = has_class(element, "locked");
    let removed = has_any_class(element, &["removed", "deleted"])
        || title.eq_ignore_ascii_case("[removed]")
        || title.eq_ignore_ascii_case("[deleted]");

    let content = if removed {
        PostContent::Removed
    } else {
        infer_content(
            element,
            page,
            external.as_deref(),
            thumbnail.as_deref(),
            &body,
        )
    };
    let is_self = matches!(content, PostContent::Text);
    let flair = first_in(element, "span.flair, a.flair")
        .map(text)
        .filter(|value| !value.is_empty());

    Some(Post {
        id,
        subreddit,
        author,
        title,
        body,
        created_utc,
        score,
        num_comments,
        permalink,
        content,
        flair,
        nsfw,
        spoiler,
        stickied,
        locked,
        removed,
        is_self,
        domain,
        thumbnail,
    })
}

fn infer_content(
    element: ElementRef<'_>,
    page: &Url,
    external: Option<&str>,
    thumbnail: Option<&str>,
    body: &str,
) -> PostContent {
    let gallery = gallery_items(element, page);
    let gallery_marked =
        has_class(element, "gallery") || attr(element, "data-gallery-items").is_some();
    if gallery_marked {
        if gallery.len() > 1 {
            return PostContent::Gallery { items: gallery };
        }
        if let Some(url) = gallery.into_iter().next() {
            return PostContent::Image { url: url.url };
        }
        if let Some(url) = external {
            return PostContent::Link {
                url: url.to_string(),
                thumbnail: thumbnail.map(str::to_string),
            };
        }
    }
    if has_class(element, "self") {
        return PostContent::Text;
    }
    if let Some(url) = external {
        if is_image_url(url) {
            return PostContent::Image {
                url: url.to_string(),
            };
        }
        if is_video_url(url) {
            return PostContent::Video {
                url: url.to_string(),
                thumbnail: thumbnail.map(str::to_string),
                duration: None,
            };
        }
    }
    if !body.trim().is_empty() {
        return PostContent::Text;
    }
    if let Some(url) = external {
        if is_gallery_url(url) {
            return PostContent::Link {
                url: url.to_string(),
                thumbnail: thumbnail.map(str::to_string),
            };
        }
        return PostContent::Link {
            url: url.to_string(),
            thumbnail: thumbnail.map(str::to_string),
        };
    }
    PostContent::Text
}

fn gallery_items(element: ElementRef<'_>, page: &Url) -> Vec<MediaItem> {
    let mut items = Vec::new();
    let mut seen = HashSet::new();
    if let Some(raw) = attr(element, "data-gallery-items")
        && let Ok(value) = serde_json::from_str::<serde_json::Value>(raw)
        && let Some(array) = value.as_array()
    {
        for item in array {
            let (raw_url, width, height) = match item {
                serde_json::Value::String(url) => (url.as_str(), None, None),
                serde_json::Value::Object(map) => (
                    map.get("url").and_then(|v| v.as_str()).unwrap_or(""),
                    map.get("width").and_then(|v| v.as_u64()).map(|v| v as u32),
                    map.get("height").and_then(|v| v.as_u64()).map(|v| v as u32),
                ),
                _ => continue,
            };
            let Some(url) = absolute_url(page, raw_url) else {
                continue;
            };
            if seen.insert(url.clone()) {
                items.push(match (width, height) {
                    (Some(width), Some(height)) => MediaItem::with_size(url, width, height),
                    _ => MediaItem::new(url),
                });
            }
        }
    }
    if items.is_empty() {
        collect_preview_images(element, page, &mut items, &mut seen);
    }
    items
}

fn collect_preview_images(
    element: ElementRef<'_>,
    page: &Url,
    items: &mut Vec<MediaItem>,
    seen: &mut HashSet<String>,
) {
    for image in all_in(
        element,
        "div.gallery-preview img, div.media-preview img, a.thumbnail img",
    ) {
        let Some(raw) = attr(image, "src") else {
            continue;
        };
        let Some(url) = absolute_url(page, raw) else {
            continue;
        };
        if seen.insert(url.clone()) {
            items.push(MediaItem::new(url));
        }
    }
}

fn thumbnail(element: ElementRef<'_>, page: &Url) -> Option<String> {
    let raw = first_in(element, "img.thumbnail")
        .and_then(|node| attr(node, "src"))
        .or_else(|| attr(element, "data-thumbnail"))?;
    if matches!(
        raw.to_ascii_lowercase().as_str(),
        "self" | "default" | "nsfw" | "spoiler" | "image" | "link"
    ) {
        return None;
    }
    absolute_url(page, raw).filter(|url| is_image_url(url))
}

fn post_id(element: ElementRef<'_>) -> Option<String> {
    if let Some(id) = attr(element, "data-fullname").and_then(|value| value.strip_prefix("t3_")) {
        return Some(id.to_string());
    }
    if let Some(id) = attr(element, "id").and_then(|value| value.strip_prefix("thing_t3_")) {
        return Some(id.to_string());
    }
    first_in(element, "a.comments")
        .and_then(|node| attr(node, "href"))
        .and_then(|href| Url::parse(href).ok())
        .and_then(|url| {
            let mut parts = url.path_segments()?;
            parts.find(|part| *part == "comments")?;
            parts.next().map(str::to_string)
        })
}

fn parse_comment(element: ElementRef<'_>, page: &Url, now: i64, counter: &AtomicU64) -> Comment {
    let id = comment_id(element, counter);
    let entry = first_in(element, "div.entry").unwrap_or(element);
    let author = first_in(entry, "a.author")
        .map(text)
        .or_else(|| attr(element, "data-author").map(str::to_string))
        .unwrap_or_else(|| "[deleted]".into());
    let score = attr(element, "data-score")
        .and_then(|value| value.parse::<i64>().ok())
        .unwrap_or_else(|| {
            first_in(entry, "span.score, p.tagline span.score")
                .map(text)
                .map(|value| parse_count(&value))
                .unwrap_or(0)
        });
    let created_utc = first_in(entry, "time.live-timestamp, time")
        .and_then(|node| {
            attr(node, "datetime")
                .and_then(|value| parse_timestamp(value, now))
                .or_else(|| attr(node, "title").and_then(|value| parse_timestamp(value, now)))
                .or_else(|| parse_timestamp(&text(node), now))
        })
        .unwrap_or(0);
    let body = first_in(entry, "div.usertext-body div.md")
        .map(|node| html_to_text(node))
        .unwrap_or_default();
    let deleted = has_any_class(element, &["deleted", "removed"])
        || author == "[deleted]"
        || body == "[deleted]";
    let removed = has_class(element, "removed") || body == "[removed]";
    let mut comment = Comment::new(
        id,
        author,
        if body.is_empty() && deleted {
            "[deleted]".into()
        } else {
            body
        },
    );
    comment.score = score;
    comment.created_utc = created_utc;
    comment.deleted = deleted;
    comment.removed = removed;

    if let Some(child) = direct_child(element, "div", "child") {
        let listing = first_in(child, "div.sitetable, div.listing").unwrap_or(child);
        for reply in direct_children(listing, "div", "thing") {
            if has_class(reply, "comment") {
                let mut parsed = parse_comment(reply, page, now, counter);
                if parsed.parent_id.is_none() {
                    parsed.parent_id = Some(comment.id.clone());
                }
                comment.replies.push(parsed);
            }
        }
    }
    let _ = page;
    comment
}

fn comment_id(element: ElementRef<'_>, counter: &AtomicU64) -> String {
    if let Some(id) = attr(element, "data-fullname").and_then(|value| value.strip_prefix("t1_")) {
        return id.to_string();
    }
    if let Some(id) = attr(element, "id") {
        if let Some(id) = id.strip_prefix("thing_t1_") {
            return id.to_string();
        }
        if !id.is_empty() {
            return id.to_string();
        }
    }
    if let Some(id) = first_in(element, "a.bylink")
        .and_then(|node| attr(node, "href"))
        .and_then(|href| Url::parse(href).ok())
        .and_then(|url| {
            url.path_segments()
                .and_then(|mut parts| parts.next_back().map(str::to_string))
        })
    {
        return id;
    }
    format!(
        "oldreddit_comment_{}",
        counter.fetch_add(1, Ordering::Relaxed)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const FEED: &str = include_str!("../../../fixtures/html/old_reddit_feed.html");
    const COMMENTS: &str = include_str!("../../../fixtures/html/old_reddit_comments.html");
    const LOGIN: &str = include_str!("../../../fixtures/html/login_wall.html");
    const BROKEN: &str = include_str!("../../../fixtures/html/structure_changed.html");

    fn page() -> Url {
        Url::parse("https://old.reddit.com/r/rust/").unwrap()
    }

    #[test]
    fn parses_feed_posts_content_and_pagination() {
        let doc = Html::parse_document(FEED);
        let provider = OldRedditProvider::new(HtmlClientConfig::new(
            "https://old.reddit.com",
            "reddttytui/test",
        ))
        .unwrap();
        let posts = provider.parse_feed(&doc, &page(), 1_700_000_000).unwrap();
        assert_eq!(posts.len(), 6);
        assert_eq!(posts[0].id, "aaa");
        assert_eq!(posts[0].author, "alice");
        assert_eq!(posts[0].subreddit, "rust");
        assert_eq!(posts[0].score, 1234);
        assert_eq!(posts[0].num_comments, 56);
        assert!(matches!(posts[0].content, PostContent::Text));
        assert!(posts[0].body.contains("Body paragraph"));
        assert!(matches!(posts[1].content, PostContent::Image { .. }));
        match &posts[2].content {
            PostContent::Gallery { items } => {
                assert_eq!(items.len(), 2);
                assert!(items[0].url.ends_with("gallery-one.jpg"));
            }
            other => panic!("expected gallery, got {other:?}"),
        }
        assert!(matches!(posts[3].content, PostContent::Link { .. }));
        assert!(matches!(posts[4].content, PostContent::Video { .. }));
        assert!(posts[5].nsfw);
        assert!(posts[5].spoiler);
        assert_eq!(
            next_page_url(&doc, &page()).as_deref(),
            Some("https://old.reddit.com/r/rust/?count=25&after=t3_next")
        );
    }

    #[test]
    fn parses_nested_and_deleted_comments_without_wrong_parents() {
        let doc = Html::parse_document(COMMENTS);
        let provider = OldRedditProvider::new(HtmlClientConfig::new(
            "https://old.reddit.com",
            "reddttytui/test",
        ))
        .unwrap();
        let comments = provider
            .parse_comments(&doc, &page(), 1_700_000_000)
            .unwrap();
        // The `morechildren` stub is ignored because HTML mode has no
        // documented load-more mechanism.
        assert_eq!(comments.len(), 2);
        assert_eq!(comments[0].id, "c1");
        assert_eq!(comments[0].author, "bob");
        assert_eq!(comments[0].score, 12);
        assert_eq!(comments[0].replies.len(), 1);
        assert_eq!(comments[0].replies[0].id, "c2");
        assert_eq!(comments[0].replies[0].parent_id.as_deref(), Some("c1"));
        assert_eq!(comments[0].replies[0].replies.len(), 1);
        assert_eq!(comments[0].replies[0].replies[0].id, "c3");
        assert!(comments[1].deleted);
    }

    #[test]
    fn login_and_structure_pages_are_not_empty_feeds() {
        let login = Html::parse_document(LOGIN);
        let provider = OldRedditProvider::new(HtmlClientConfig::new(
            "https://old.reddit.com",
            "reddttytui/test",
        ))
        .unwrap();
        assert!(matches!(
            provider.parse_feed(&login, &page(), 1_700_000_000),
            Err(ProviderError::LoginRequired(_))
        ));
        let broken = Html::parse_document(BROKEN);
        assert!(matches!(
            provider.parse_feed(&broken, &page(), 1_700_000_000),
            Err(ProviderError::HtmlStructureChanged(_))
        ));
    }

    #[test]
    fn missing_fields_do_not_panic() {
        let doc = Html::parse_document(
            r#"<div id="siteTable"><div class="thing link" data-fullname="t3_x"></div></div>"#,
        );
        let provider = OldRedditProvider::new(HtmlClientConfig::new(
            "https://old.reddit.com",
            "reddttytui/test",
        ))
        .unwrap();
        let posts = provider.parse_feed(&doc, &page(), 1_700_000_000).unwrap();
        assert_eq!(posts.len(), 1);
        assert_eq!(posts[0].title, "");
        assert_eq!(posts[0].author, "[deleted]");
        assert_eq!(posts[0].created_utc, 0);
    }

    #[test]
    fn subscription_listing_and_menu_parse() {
        let json = serde_json::json!({"data": {"after": null, "children": [
            {"data": {"display_name": "rust"}},
            {"data": {"display_name": "u_someone"}},
            {"data": {"display_name": "selfhosted"}}
        ]}});
        assert_eq!(
            parse_subscription_listing(&json),
            vec!["rust", "selfhosted"]
        );

        let html = r#"<div class="drop-choices srdrop">
            <a class="choice" href="https://old.reddit.com/r/linux/">linux</a>
            <a class="choice" href="https://old.reddit.com/r/AskScience/">AskScience</a>
            <a class="choice" href="https://old.reddit.com/subreddits/">edit subscriptions</a>
        </div>"#;
        assert_eq!(parse_subscription_menu(html), vec!["linux", "AskScience"]);

        let bar = r#"<div id="sr-header-area"><ul class="sr-list"><li><a href="/r/popular/">popular</a></li>
            <li><a href="/r/gaming/">gaming</a></li></ul></div>"#;
        assert_eq!(parse_subscription_menu(bar), vec!["gaming"]);
    }
}
