use async_trait::async_trait;

use crate::error::ProviderError;
use crate::models::{
    Comment, CommentSort, FeedPage, FeedRequest, FeedSort, FeedSpec, Post, Subreddit,
};

/// Health of the active provider, shown in the top bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProviderStatus {
    Available,
    Unavailable,
    AccessDenied,
    LoginRequired,
    RateLimited,
    HtmlStructureChanged,
    ParseError,
    UnsupportedFeature,
    AccessDisabled,
}

impl ProviderStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Available => "Available",
            Self::Unavailable => "Unavailable",
            Self::AccessDenied => "Access denied",
            Self::LoginRequired => "Login required",
            Self::RateLimited => "Rate limited",
            Self::HtmlStructureChanged => "HTML changed",
            Self::ParseError => "Parse error",
            Self::UnsupportedFeature => "Unsupported",
            Self::AccessDisabled => "Access disabled",
        }
    }

    pub fn from_error(error: &ProviderError) -> Self {
        match error {
            ProviderError::AuthRequired(_) | ProviderError::LoginRequired(_) => Self::LoginRequired,
            ProviderError::Forbidden(_) => Self::AccessDenied,
            ProviderError::RateLimited { .. } => Self::RateLimited,
            ProviderError::HtmlStructureChanged(_) => Self::HtmlStructureChanged,
            ProviderError::Parse(_) => Self::ParseError,
            ProviderError::Unsupported(_) => Self::UnsupportedFeature,
            ProviderError::Disabled(_) => Self::AccessDisabled,
            ProviderError::Network(_)
            | ProviderError::Timeout(_)
            | ProviderError::Server(..)
            | ProviderError::NotFound(_)
            | ProviderError::InvalidInput(_)
            | ProviderError::Other(_) => Self::Unavailable,
        }
    }
}

/// What a provider can do. The UI uses this to avoid offering dead actions.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ProviderCapabilities {
    pub search: bool,
    pub search_in_subreddit: bool,
    pub saved: bool,
    pub images: bool,
    pub oauth: bool,
    pub demo: bool,
}

/// The UI depends only on this trait, never on Reddit's wire format.
#[async_trait]
pub trait ContentProvider: Send + Sync {
    fn name(&self) -> &'static str;

    /// Short uppercase label for the top bar (for example `OLD REDDIT`).
    fn short_name(&self) -> &'static str {
        "LIVE"
    }

    /// Provider label with the configured source, shown in the top bar.
    fn display_name(&self) -> String {
        self.short_name().to_string()
    }

    fn is_demo(&self) -> bool;

    fn capabilities(&self) -> ProviderCapabilities;

    /// Sorts supported by this provider for a given feed. Defaults to the
    /// documented Reddit capability matrix.
    fn supported_sorts(&self, spec: &FeedSpec) -> Vec<FeedSort> {
        spec.sort_options()
    }

    /// Map a logical media URL to something the image downloader understands.
    /// The demo provider uses this to point at local fixture files.
    fn resolve_media_url(&self, url: &str) -> String {
        url.to_string()
    }

    async fn get_feed(&self, request: FeedRequest) -> Result<FeedPage, ProviderError>;

    async fn get_post(&self, post_id: &str) -> Result<Post, ProviderError>;

    async fn get_comments(
        &self,
        post_id: &str,
        sort: CommentSort,
    ) -> Result<Vec<Comment>, ProviderError>;

    async fn get_subreddit(&self, name: &str) -> Result<Subreddit, ProviderError>;

    /// The signed-in account's subscribed subreddits (names without `r/`).
    /// Sources without a signed-in account say so.
    async fn subscriptions(&self) -> Result<Vec<String>, ProviderError> {
        Err(ProviderError::Unsupported(
            "listing subscriptions needs a signed-in account".into(),
        ))
    }

    async fn get_more_comments(
        &self,
        _post_id: &str,
        _children: &[String],
        _sort: CommentSort,
    ) -> Result<Vec<Comment>, ProviderError> {
        Err(ProviderError::Unsupported(
            "loading additional comment branches".into(),
        ))
    }

    /// Groups to join: suggestions for an empty `query`, else matches.
    async fn discover_groups(
        &self,
        _query: &str,
        _limit: usize,
    ) -> Result<Vec<GroupInfo>, ProviderError> {
        Err(ProviderError::Unsupported("discovering groups".into()))
    }

    /// Subscribe to (or leave) a group on the server, as the signed-in user.
    async fn join_group(&self, _name: &str, _on: bool) -> Result<(), ProviderError> {
        Err(ProviderError::Unsupported("joining groups".into()))
    }

    /// Communities and people are shown without `r/` / `u/` (newsgroups).
    fn plain_names(&self) -> bool {
        false
    }

    /// Whether this source can post and comment as a signed-in user.
    fn can_write(&self) -> bool {
        false
    }

    /// Reply to a post (`parent` = `t3_<id>`) or a comment (`t1_<id>`) with
    /// Markdown `text`. Returns the new comment.
    async fn submit_comment(&self, _parent: &str, _text: &str) -> Result<Comment, ProviderError> {
        Err(ProviderError::Unsupported(
            "commenting (sign in with a Reddit account)".into(),
        ))
    }

    /// Create a post. Returns the new post's id (without `t3_`) and URL.
    async fn submit_post(&self, _post: &NewPost) -> Result<SubmittedPost, ProviderError> {
        Err(ProviderError::Unsupported(
            "posting (sign in with a Reddit account)".into(),
        ))
    }
}

/// A group (or a whole hierarchy of groups) that can be joined.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct GroupInfo {
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// `group` (subscribe on the server) or `hierarchy` (every group under a
    /// name; joining keeps it as a favorite).
    pub kind: String,
    #[serde(default)]
    pub threads: u64,
    /// Already subscribed on the server.
    #[serde(default)]
    pub joined: bool,
}

/// A post to create.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NewPost {
    pub subreddit: String,
    pub title: String,
    /// `Some(url)` makes a link post; otherwise `body` is the self text.
    pub url: Option<String>,
    pub body: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SubmittedPost {
    pub id: String,
    pub url: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_errors_map_to_top_bar_statuses() {
        assert_eq!(
            ProviderStatus::from_error(&ProviderError::Forbidden("blocked".into())),
            ProviderStatus::AccessDenied
        );
        assert_eq!(
            ProviderStatus::from_error(&ProviderError::LoginRequired("sign in".into())),
            ProviderStatus::LoginRequired
        );
        assert_eq!(
            ProviderStatus::from_error(&ProviderError::HtmlStructureChanged("changed".into())),
            ProviderStatus::HtmlStructureChanged
        );
        assert_eq!(
            ProviderStatus::from_error(&ProviderError::RateLimited {
                retry_after: Some(3)
            }),
            ProviderStatus::RateLimited
        );
        assert_eq!(
            ProviderStatus::from_error(&ProviderError::Unsupported("no".into())),
            ProviderStatus::UnsupportedFeature
        );
        assert_eq!(
            ProviderStatus::from_error(&ProviderError::Disabled("off".into())),
            ProviderStatus::AccessDisabled
        );
        assert_eq!(ProviderStatus::AccessDenied.label(), "Access denied");
        assert_eq!(ProviderStatus::HtmlStructureChanged.label(), "HTML changed");
    }
}
