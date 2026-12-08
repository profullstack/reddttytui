//! Events flowing into the UI. Every asynchronous result carries the view and
//! request id it belongs to, so a late response can never corrupt a new screen.

use crate::media::Encoded;
use crate::tui::input::{KeyEvent, MouseEvent};

use crate::error::ProviderError;
use crate::media::ImageKey;
use crate::models::{Comment, FeedPage, Post, Subreddit};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ViewId(pub u64);

pub enum AppEvent {
    Key(KeyEvent),
    Mouse(MouseEvent),
    Resize(u16, u16),
    Paste(String),
    Tick,
    FeedLoaded {
        view: ViewId,
        request: u64,
        append: bool,
        result: Result<FeedPage, ProviderError>,
    },
    PostLoaded {
        view: ViewId,
        request: u64,
        result: Result<Post, ProviderError>,
    },
    CommentsLoaded {
        view: ViewId,
        request: u64,
        result: Result<Vec<Comment>, ProviderError>,
    },
    MoreCommentsLoaded {
        view: ViewId,
        request: u64,
        more_id: String,
        result: Result<Vec<Comment>, ProviderError>,
    },
    SubredditLoaded {
        view: ViewId,
        request: u64,
        name: String,
        result: Result<Subreddit, ProviderError>,
    },
    ImageReady {
        key: ImageKey,
        result: Result<Encoded, String>,
    },
    /// Result of an explicit, bounded source-health probe. It never mutates
    /// the active feed or navigation state.
    ProbeFinished {
        request: u64,
        result: Result<FeedPage, ProviderError>,
    },
    /// Result of the bounded pre-flight test performed before replacing the
    /// active provider configuration.
    SwitchProbeFinished {
        request: u64,
        result: Result<FeedPage, ProviderError>,
    },
    /// The signed-in account's subscriptions arrived (or could not be listed).
    SubscriptionsLoaded {
        generation: u64,
        result: Result<Vec<String>, ProviderError>,
    },
    /// A login started from the Accounts panel finished.
    AccountLoggedIn {
        result: Result<crate::accounts::Account, String>,
    },
    /// pit.world groups sign-in: the CoinPay code to show (user code, URL).
    PitDeviceCode {
        result: Result<(String, String), String>,
    },
    /// Join-groups suggestions or matches arrived.
    GroupsDiscovered {
        request: u64,
        result: Result<Vec<crate::providers::GroupInfo>, ProviderError>,
    },
    /// A server-side join / leave finished.
    GroupJoined {
        name: String,
        on: bool,
        result: Result<(), ProviderError>,
    },
    /// A reply sent from the compose box was accepted (or refused).
    CommentSubmitted {
        view: ViewId,
        request: u64,
        /// What was replied to: `t3_…` (the post) or `t1_…` (a comment).
        parent: String,
        result: Result<Comment, ProviderError>,
    },
    /// A new post sent from the compose box was accepted (or refused).
    PostSubmitted {
        request: u64,
        subreddit: String,
        result: Result<crate::providers::SubmittedPost, ProviderError>,
    },
}
