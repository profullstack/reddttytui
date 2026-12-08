pub mod accounts_panel;
pub mod compose;
pub mod context;
pub mod feed;
pub mod gallery;
pub mod health;
pub mod help;
pub mod hit;
pub mod join;
pub mod modal;
pub mod post;
pub mod sidebar;

use std::collections::{HashMap, HashSet, VecDeque};
use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::tui::Rect;
use crate::tui::input::{
    KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use tokio::sync::mpsc::UnboundedSender;

use crate::config::Settings;
use crate::error::ProviderError;
use crate::event::{AppEvent, ViewId};
use crate::library::{FilterKind, Library};
use crate::media::renderer::ImageManager;
use crate::models::{
    Comment, CommentSort, FeedPage, FeedRequest, FeedSort, FeedSpec, Post, Subreddit, TopRange,
};
use crate::providers::ContentProvider;
use crate::ui::layout;
use crate::ui::theme::Theme;
use crate::ui::widgets::post_card;
use crate::utils::browser;
use crate::utils::text::{normalize_subreddit, sanitize};

use feed::FeedView;
use gallery::GalleryView;
use health::SourceHealth;
use help::HelpModal;
use hit::{HitMap, HitTarget, Pane};
pub use modal::Modal;
use modal::{
    AppearanceModal, BookmarksModal, CommandId, CommandPaletteModal, ConfigPickerModal,
    ConfirmAction, ConfirmModal, FiltersModal, ImageProtocolModal, InfoModal, InfoSnapshot,
    RangeModal, RecoveryModal, SettingsModal, SortChoice, SortContext, SortModal, SourceModal,
    TextKind, TextModal, ThemePickerModal,
};
use post::{PostView, ToggleOutcome};
use sidebar::{SidebarEntry, SidebarState};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    Sidebar,
    Feed,
    PostBody,
    Comments,
}

#[derive(Clone, Debug)]
#[allow(clippy::large_enum_variant)] // The nav stack is tiny; boxing complicates every access.
pub enum View {
    Feed(FeedView),
    Post(PostView),
    Gallery(GalleryView),
}

impl View {
    pub fn id(&self) -> ViewId {
        match self {
            Self::Feed(v) => v.id,
            Self::Post(v) => v.id,
            Self::Gallery(v) => v.id,
        }
    }

    pub fn title(&self) -> String {
        match self {
            Self::Feed(v) => v.spec.title(),
            Self::Post(v) => format!("Post · r/{}", v.post.subreddit),
            Self::Gallery(_) => "Image Viewer".into(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoticeKind {
    Info,
    Success,
    Warning,
    Error,
}

#[derive(Clone, Debug)]
pub struct Notification {
    pub text: String,
    pub kind: NoticeKind,
    pub at: Instant,
}

impl Notification {
    fn lifetime(&self) -> Duration {
        match self.kind {
            NoticeKind::Error => Duration::from_secs(9),
            NoticeKind::Warning => Duration::from_secs(7),
            _ => Duration::from_secs(4),
        }
    }

    fn expired(&self, now: Instant) -> bool {
        now.duration_since(self.at) > self.lifetime()
    }
}

struct PendingSwitch {
    request: u64,
    name: String,
    settings: Settings,
}

pub struct App {
    pub provider: Arc<dyn ContentProvider>,
    pub settings: Settings,
    pub config_path: PathBuf,
    pub tx: UnboundedSender<AppEvent>,
    pub nav: Vec<View>,
    pub focus: Focus,
    pub sidebar: SidebarState,
    pub modal: Option<Modal>,
    pub notifications: VecDeque<Notification>,
    pub images: ImageManager,
    pub spinner: usize,
    pub should_quit: bool,
    pub size: Rect,
    pub hit_map: HitMap,
    pub force_clear: bool,
    pub last_click: Option<(Instant, HitTarget)>,
    /// What the mouse is over, for hover highlights.
    pub hover: Option<HitTarget>,
    /// The open right-click menu, drawn above everything else.
    pub context_menu: Option<context::ContextMenu>,
    /// A closed compose box with unsent text, restored when reopened on the
    /// same target.
    pub compose_draft: Option<compose::ComposeModal>,
    /// Saved accounts, shared with the CLI/MCP/API; loaded on first use.
    pub accounts: Option<crate::accounts::AccountStore>,
    /// The open Accounts panel.
    pub accounts_panel: Option<accounts_panel::AccountsPanel>,
    /// The active account, shown in the top bar ("u/name · Old Reddit").
    pub account_label: Option<String>,
    /// Bumped per provider so a late subscription list from the previous
    /// account is ignored.
    pub subscriptions_generation: u64,
    pub revealed: HashSet<String>,
    pub next_view_id: u64,
    pub next_request_id: u64,
    pub dirty: bool,
    pub demo: bool,
    /// Short badge shown in the top bar (`DEMO`, `REDDIT`, `OLD REDDIT`, ...).
    pub provider_label: String,
    /// Last provider health observed by the UI. `None` means no request has
    /// completed yet in this session.
    pub provider_status: Option<crate::providers::ProviderStatus>,
    pub persist_error_shown: bool,
    /// Session-only strict no-colour mode (`--no-color` / `NO_COLOR`).
    pub no_color: bool,
    /// The existing config could not be parsed. Saves stay blocked until an
    /// explicit recovery action.
    pub config_corrupt: bool,
    pub config_recovery: Option<PathBuf>,
    /// Last Settings row, restored when returning from a submenu.
    pub settings_cursor: usize,
    /// Set after an explicit recovery action so the normal exit save cannot
    /// overwrite the file that was just restored/created.
    pub skip_exit_persist: bool,
    /// Values from the config file, before CLI session overrides. These are
    /// what gets written back unless the user changes them in-app.
    pub persist_theme: crate::config::ThemeMode,
    pub persist_images_enabled: bool,
    pub persist_images_protocol: crate::config::ImageProtocolSetting,
    /// Provider settings from the config file, before CLI session overrides.
    pub persist_provider: crate::config::ProviderSettings,
    /// Local bookmarks, read state and filters. Never sent to a provider.
    pub library: Library,
    pub library_path: PathBuf,
    /// A corrupt library is kept read-only so automatic saves cannot replace it.
    pub library_corrupt: bool,
    pub library_recovery: Option<PathBuf>,
    /// In-memory source health shown on the Source screen.
    pub health: SourceHealth,
    /// Start time for each in-flight request, used for latency reporting.
    pub request_starts: HashMap<u64, Instant>,
    /// Recently executed palette actions; session-only.
    pub recent_commands: Vec<CommandId>,
    /// Last quick-mute rule, so `u` can undo it.
    pub last_filter_undo: Option<(FilterKind, String)>,
    /// In-flight source-health probe, if any.
    pub probe_request: Option<u64>,
    /// Candidate provider awaiting its pre-flight probe.
    pending_switch: Option<PendingSwitch>,
    /// Bookmark list state to restore after reading a bookmarked post.
    pub return_to_bookmarks: Option<BookmarksModal>,
    /// The post view that owns `return_to_bookmarks`.
    pub bookmark_return_view: Option<crate::event::ViewId>,
    /// Bookmark list state to restore when a delete confirmation is cancelled.
    pub bookmark_delete_return: Option<BookmarksModal>,
    /// Custom-instance form to restore when network consent is cancelled.
    pub custom_redlib_return: Option<TextModal>,
}

impl App {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        provider: Arc<dyn ContentProvider>,
        settings: Settings,
        config_path: PathBuf,
        images: ImageManager,
        tx: UnboundedSender<AppEvent>,
        initial_spec: Option<FeedSpec>,
        initial_sort: Option<FeedSort>,
        mut notices: Vec<String>,
    ) -> Self {
        let demo = provider.is_demo();
        crate::utils::text::set_plain_names(provider.plain_names());
        let provider_label = provider.display_name();
        let library_path = Library::path_for(&config_path);
        let loaded = Library::load_checked(&library_path);
        let library = loaded.library;
        let library_corrupt = loaded.corrupt;
        let library_recovery = loaded.recovery;
        notices.extend(loaded.warnings);
        let explicit_feed = initial_spec.is_some();
        let restored_feed = if explicit_feed {
            None
        } else {
            library.last_feed.clone()
        };
        let spec = initial_spec
            .or(restored_feed)
            .unwrap_or_else(|| default_spec(&settings));
        let requested_sort = initial_sort
            .or(if explicit_feed {
                None
            } else {
                library.last_sort
            })
            .or_else(|| FeedSort::from_str_loose(&settings.general.default_sort));
        let mut sort = requested_sort.unwrap_or_else(|| spec.default_sort());
        let options = provider.supported_sorts(&spec);
        let sort_supported = options.contains(&sort);
        if !sort_supported {
            sort = options.first().copied().unwrap_or(spec.default_sort());
        }
        let view_id = ViewId(1);
        let restored_range = if explicit_feed {
            TopRange::Week
        } else {
            library.last_top_range.unwrap_or(TopRange::Week)
        };
        let mut feed = FeedView::new(view_id, spec.clone(), sort, restored_range);
        if !explicit_feed {
            feed.pending_selected_id = library.last_selected_post.clone();
        }
        feed.loading_initial = true;
        let persist_theme = settings.general.theme;
        let persist_images_enabled = settings.images.enabled;
        let persist_images_protocol = settings.images.protocol;
        let persist_provider = settings.provider.clone();

        let mut app = Self {
            provider,
            settings,
            config_path,
            tx,
            nav: vec![View::Feed(feed)],
            focus: Focus::Feed,
            sidebar: SidebarState::default(),
            modal: None,
            notifications: VecDeque::new(),
            images,
            spinner: 0,
            should_quit: false,
            size: Rect::new(0, 0, 100, 30),
            hit_map: HitMap::default(),
            force_clear: false,
            last_click: None,
            hover: None,
            context_menu: None,
            compose_draft: None,
            accounts: None,
            accounts_panel: None,
            account_label: None,
            subscriptions_generation: 0,
            revealed: HashSet::new(),
            next_view_id: 2,
            next_request_id: 1,
            dirty: true,
            demo,
            provider_label,
            provider_status: None,
            persist_error_shown: false,
            no_color: false,
            config_corrupt: false,
            config_recovery: None,
            settings_cursor: 0,
            skip_exit_persist: false,
            persist_theme,
            persist_images_enabled,
            persist_images_protocol,
            persist_provider,
            library,
            library_path,
            library_corrupt,
            library_recovery,
            health: SourceHealth::default(),
            request_starts: HashMap::new(),
            recent_commands: Vec::new(),
            last_filter_undo: None,
            probe_request: None,
            pending_switch: None,
            return_to_bookmarks: None,
            bookmark_return_view: None,
            bookmark_delete_return: None,
            custom_redlib_return: None,
        };
        for notice in notices {
            let kind = if notice.to_ascii_lowercase().contains("demo") {
                NoticeKind::Info
            } else {
                NoticeKind::Warning
            };
            app.notify(kind, notice);
        }
        if let FeedSpec::Subreddit(name) = &spec {
            app.settings.add_recent(name);
        }
        if let Some(requested) = requested_sort
            && !sort_supported
        {
            app.notify(
                NoticeKind::Warning,
                format!(
                    "{} is not available for {}; using {}.",
                    requested.label(),
                    spec.title(),
                    sort.label()
                ),
            );
        }
        app.request_feed_initial(view_id);
        app.request_subreddit_if_needed(view_id);
        app
    }

    // ------------------------------------------------------------------
    // Basic accessors
    // ------------------------------------------------------------------

    pub fn theme(&self) -> Theme {
        if self.no_color {
            Theme::no_color()
        } else {
            Theme::from_mode(self.settings.general.theme)
        }
    }

    /// Compact navigation trail for the top bar.
    pub fn breadcrumb(&self) -> String {
        let mut parts = Vec::new();
        for (index, view) in self.nav.iter().enumerate() {
            match view {
                View::Feed(feed) => parts.push(feed.spec.short_title()),
                View::Post(post) => {
                    let same_subreddit = index
                        .checked_sub(1)
                        .and_then(|index| self.nav.get(index))
                        .and_then(|view| match view {
                            View::Feed(feed) => feed.spec.subreddit_name(),
                            _ => None,
                        })
                        .is_some_and(|name| name.eq_ignore_ascii_case(&post.post.subreddit));
                    if same_subreddit {
                        parts.push("Post".into());
                    } else {
                        parts.push(format!(
                            "{} · Post",
                            crate::utils::text::community(&post.post.subreddit)
                        ));
                    }
                }
                View::Gallery(gallery) => {
                    let same_subreddit = index
                        .checked_sub(1)
                        .and_then(|index| self.nav.get(index))
                        .and_then(|view| match view {
                            View::Feed(feed) => feed.spec.subreddit_name(),
                            View::Post(post) => Some(post.post.subreddit.as_str()),
                            _ => None,
                        })
                        .is_some_and(|name| name.eq_ignore_ascii_case(&gallery.post.subreddit));
                    if same_subreddit {
                        parts.push("Image".into());
                    } else {
                        parts.push(format!(
                            "{} · Image",
                            crate::utils::text::community(&gallery.post.subreddit)
                        ));
                    }
                }
            }
        }
        if parts.is_empty() {
            "Home".into()
        } else {
            parts.join(" › ")
        }
    }

    pub fn current(&self) -> Option<&View> {
        self.nav.last()
    }

    pub fn current_id(&self) -> Option<ViewId> {
        self.nav.last().map(View::id)
    }

    pub fn current_feed(&self) -> Option<&FeedView> {
        self.nav.last().and_then(|v| match v {
            View::Feed(f) => Some(f),
            _ => None,
        })
    }

    pub fn current_feed_mut(&mut self) -> Option<&mut FeedView> {
        self.nav.last_mut().and_then(|v| match v {
            View::Feed(f) => Some(f),
            _ => None,
        })
    }

    pub fn current_post(&self) -> Option<&PostView> {
        self.nav.last().and_then(|v| match v {
            View::Post(p) => Some(p),
            _ => None,
        })
    }

    pub fn current_post_mut(&mut self) -> Option<&mut PostView> {
        self.nav.last_mut().and_then(|v| match v {
            View::Post(p) => Some(p),
            _ => None,
        })
    }

    pub fn current_gallery(&self) -> Option<&GalleryView> {
        self.nav.last().and_then(|v| match v {
            View::Gallery(g) => Some(g),
            _ => None,
        })
    }

    pub fn current_gallery_mut(&mut self) -> Option<&mut GalleryView> {
        self.nav.last_mut().and_then(|v| match v {
            View::Gallery(g) => Some(g),
            _ => None,
        })
    }

    pub fn feed_mut(&mut self, id: ViewId) -> Option<&mut FeedView> {
        self.nav.iter_mut().find_map(|v| match v {
            View::Feed(f) if f.id == id => Some(f),
            _ => None,
        })
    }

    pub fn post_mut(&mut self, id: ViewId) -> Option<&mut PostView> {
        self.nav.iter_mut().find_map(|v| match v {
            View::Post(p) if p.id == id => Some(p),
            _ => None,
        })
    }

    pub fn active_feed_spec(&self) -> Option<&FeedSpec> {
        self.nav.iter().rev().find_map(|v| match v {
            View::Feed(f) => Some(&f.spec),
            _ => None,
        })
    }

    pub fn active_subreddit(&self) -> Option<String> {
        if let Some(View::Post(p)) = self.nav.last() {
            return Some(p.post.subreddit.clone());
        }
        if let Some(View::Gallery(g)) = self.nav.last() {
            return Some(g.post.subreddit.clone());
        }
        self.active_feed_spec()
            .and_then(|s| s.subreddit_name().map(str::to_string))
    }

    fn alloc_view(&mut self) -> ViewId {
        let id = ViewId(self.next_view_id);
        self.next_view_id += 1;
        id
    }

    fn alloc_request(&mut self) -> u64 {
        let id = self.next_request_id;
        self.next_request_id += 1;
        id
    }

    fn begin_request(&mut self) -> u64 {
        let id = self.alloc_request();
        self.request_starts.insert(id, Instant::now());
        id
    }

    /// Record a completed request for the Source screen and the top-bar status.
    fn finish_request(
        &mut self,
        request: u64,
        status: crate::providers::ProviderStatus,
        error: Option<String>,
    ) {
        let latency = self.request_starts.remove(&request).map(|at| at.elapsed());
        self.health.record(status, error, latency);
        self.provider_status = Some(status);
    }

    // ------------------------------------------------------------------
    // Local library
    // ------------------------------------------------------------------

    /// Persist the local library. Returns false and leaves the in-memory state
    /// untouched when a corrupt original file is being protected or a write
    /// fails. Callers must not emit success notifications when this is false.
    pub fn save_library(&mut self) -> bool {
        if self.library_corrupt {
            let recovery = self
                .library_recovery
                .as_ref()
                .map(|path| format!(" Recovery copy: {}.", path.display()))
                .unwrap_or_default();
            self.notify(
                NoticeKind::Error,
                format!(
                    "Local library is corrupt; changes were not saved.{recovery} Repair or remove {} and restart.",
                    self.library_path.display()
                ),
            );
            return false;
        }
        match self.library.save_merged(&self.library_path) {
            Ok(()) => true,
            Err(error) => {
                self.notify(
                    NoticeKind::Error,
                    format!("Could not save local library: {error}"),
                );
                false
            }
        }
    }

    fn persist_library_or_revert(&mut self, before: Library) -> bool {
        if self.save_library() {
            true
        } else {
            self.library = before;
            false
        }
    }

    fn remember_last_view(&mut self) {
        let Some((spec, sort)) = self
            .current_feed()
            .map(|feed| (feed.spec.clone(), feed.sort))
        else {
            return;
        };
        let top_range = self
            .current_feed()
            .map(|feed| feed.top_range)
            .unwrap_or(TopRange::Week);
        let selected = self.current_feed().and_then(FeedView::selected_id);
        let before = (
            self.library.last_feed.clone(),
            self.library.last_sort,
            self.library.last_top_range,
            self.library.last_selected_post.clone(),
        );
        self.library.last_feed = Some(spec);
        self.library.last_sort = Some(sort);
        self.library.last_top_range = Some(top_range);
        self.library.last_selected_post = selected;
        if !self.save_library() {
            self.library.last_feed = before.0;
            self.library.last_sort = before.1;
            self.library.last_top_range = before.2;
            self.library.last_selected_post = before.3;
        }
    }

    /// Rebuild the provider from the current settings and restart navigation
    /// without leaving the app. Favorites, recents, themes and the local
    /// library are never touched. Old in-flight requests are ignored because
    /// the navigation stack is replaced with new view ids.
    pub fn reload_provider(&mut self) {
        let setup = crate::providers::build_provider(&self.settings, false);
        self.reload_provider_with(setup);
    }

    /// Fetch the signed-in account's subscriptions in the background; the
    /// sidebar shows them instead of the suggested communities.
    pub fn request_subscriptions(&mut self) {
        self.subscriptions_generation += 1;
        self.sidebar.subscriptions.clear();
        let generation = self.subscriptions_generation;
        let provider = self.provider.clone();
        let tx = self.tx.clone();
        // Unit tests drive the app without a runtime; nothing to fetch there.
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        runtime.spawn(async move {
            let result = provider.subscriptions().await;
            let _ = tx.send(AppEvent::SubscriptionsLoaded { generation, result });
        });
    }

    /// Install an already-built provider (an account switch builds one for
    /// the chosen account) and restart navigation on it.
    pub fn reload_provider_with(&mut self, setup: crate::providers::ProviderSetup) {
        self.provider = setup.provider;
        crate::utils::text::set_plain_names(self.provider.plain_names());
        self.request_subscriptions();
        self.demo = setup.demo;
        self.provider_label = self.provider.display_name();
        self.provider_status = None;
        self.health.reset();
        self.request_starts.clear();
        // Any probe from the previous provider generation must not mutate the
        // new provider's health or status.
        self.probe_request = None;
        self.pending_switch = None;
        self.images.clear_failures();

        let context = self.nav.iter().rev().find_map(|view| match view {
            View::Feed(feed) => Some((feed.spec.clone(), feed.sort, feed.top_range)),
            _ => None,
        });
        let (spec, requested_sort, top_range) = context.unwrap_or_else(|| {
            let sort = FeedSort::from_str_loose(&self.settings.general.default_sort)
                .unwrap_or(FeedSort::Hot);
            (default_spec(&self.settings), sort, TopRange::Week)
        });
        let mut sort = requested_sort;
        let options = self.provider.supported_sorts(&spec);
        if !options.contains(&sort) {
            sort = options.first().copied().unwrap_or(spec.default_sort());
        }

        let id = self.alloc_view();
        let mut feed = FeedView::new(id, spec.clone(), sort, top_range);
        feed.loading_initial = true;
        self.nav.clear();
        self.nav.push(View::Feed(feed));
        self.focus = Focus::Feed;
        self.modal = None;
        self.force_clear = true;
        self.dirty = true;
        self.request_feed_initial(id);
        self.request_subreddit_if_needed(id);

        for notice in setup.notices {
            self.notify(NoticeKind::Warning, notice);
        }
        self.notify(
            NoticeKind::Success,
            format!("Switched source to {}.", self.provider_label),
        );
    }

    // ------------------------------------------------------------------
    // Notifications
    // ------------------------------------------------------------------

    pub fn notify(&mut self, kind: NoticeKind, text: impl Into<String>) {
        let text = sanitize(&text.into());
        let text = crate::utils::text::ellipsize(&text, 240);
        self.notifications.push_back(Notification {
            text,
            kind,
            at: Instant::now(),
        });
        while self.notifications.len() > 5 {
            self.notifications.pop_front();
        }
        self.dirty = true;
    }

    pub fn notify_error(&mut self, error: &ProviderError) {
        self.notify(NoticeKind::Error, error.to_string());
    }

    pub fn animating(&self) -> bool {
        if self.images.animating() || !self.notifications.is_empty() {
            return true;
        }
        match self.nav.last() {
            Some(View::Feed(f)) => {
                f.loading_initial
                    || f.loading_more
                    || f.refreshing
                    || f.request.is_some()
                    || f.scroll_animating()
            }
            Some(View::Post(p)) => {
                p.comments_loading || p.post_loading || p.comments_request.is_some()
            }
            _ => false,
        }
    }

    // ------------------------------------------------------------------
    // Navigation
    // ------------------------------------------------------------------

    pub fn open_feed(&mut self, spec: FeedSpec, sort_override: Option<FeedSort>, push: bool) {
        if let FeedSpec::Subreddit(name) = &spec {
            if name == sidebar::SWITCH_TO_GROUPS {
                self.switch_to_groups();
                return;
            }
            if name == sidebar::SWITCH_TO_REDDIT {
                self.switch_to_reddit();
                return;
            }
            if name == sidebar::ACCOUNTS {
                self.open_accounts_panel();
                return;
            }
            if name == sidebar::JOIN_GROUPS {
                self.open_join_groups();
                return;
            }
        }
        if !push {
            self.nav.clear();
        } else if let Some(View::Feed(current)) = self.nav.last()
            && current.spec == spec
        {
            self.focus = Focus::Feed;
            self.dirty = true;
            return;
        }

        let id = self.alloc_view();
        let mut sort = sort_override.unwrap_or_else(|| spec.default_sort());
        let options = self.provider.supported_sorts(&spec);
        if !options.contains(&sort) {
            sort = options.first().copied().unwrap_or(spec.default_sort());
        }
        let view = FeedView::new(id, spec.clone(), sort, TopRange::Week);
        if let FeedSpec::Subreddit(name) = &spec {
            self.settings.add_recent(name);
            self.persist();
        }
        self.nav.push(View::Feed(view));
        self.modal = None;
        self.focus = Focus::Feed;
        self.force_clear = true;
        self.dirty = true;
        self.request_feed_initial(id);
        self.request_subreddit_if_needed(id);
        self.remember_last_view();
    }

    pub fn back(&mut self) {
        if self.nav.len() <= 1 {
            self.notify(NoticeKind::Info, "Already at the top level.");
            return;
        }
        let popped = self.nav.last().map(|view| match view {
            View::Feed(feed) => feed.id,
            View::Post(post) => post.id,
            View::Gallery(gallery) => gallery.id,
        });
        self.nav.pop();
        self.force_clear = true;
        self.modal = None;
        self.focus = match self.nav.last() {
            Some(View::Post(_)) => Focus::Comments,
            _ => Focus::Feed,
        };
        if self.library.filters.hide_read {
            self.prune_current_feed();
        }
        if matches!(self.nav.last(), Some(View::Feed(_))) {
            self.remember_last_view();
        }
        if popped == self.bookmark_return_view {
            self.bookmark_return_view = None;
            if let Some(modal) = self.return_to_bookmarks.take() {
                self.modal = Some(Modal::Bookmarks(modal));
            }
        }
        self.dirty = true;
    }

    pub fn open_post(&mut self) {
        let post = match self.current_feed().and_then(FeedView::selected_post) {
            Some(post) => post.clone(),
            None => return,
        };
        self.open_post_object(post);
    }

    /// Open a post from any source, including a locally saved bookmark
    /// snapshot. Opening marks the post read and persists that state.
    fn open_post_object(&mut self, post: Post) {
        let id = self.alloc_view();
        let post_removed = post.is_deleted();
        let initial_subreddit = self
            .current_feed()
            .and_then(|feed| feed.subreddit.clone())
            .filter(|subreddit| subreddit.name.eq_ignore_ascii_case(&post.subreddit));
        let mut view = PostView::new(id, post.clone(), CommentSort::Best);
        view.subreddit = initial_subreddit;
        if post_removed {
            view.comments_loading = false;
        }
        let before = self.library.clone();
        if self.library.mark_post_read(&post.id) && !self.persist_library_or_revert(before) {
            // The post still opens, but the read marker was rolled back.
        }
        self.nav.push(View::Post(view));
        self.focus = Focus::Comments;
        self.force_clear = true;
        self.dirty = true;
        self.modal = None;
        self.request_post(id);
        if !post_removed {
            self.request_comments(id);
        }
        self.request_post_subreddit(id);
    }

    pub fn open_gallery(&mut self) {
        let post = self.action_post().cloned();
        let Some(post) = post else {
            return;
        };
        if self.is_hidden(&post) {
            self.notify(
                NoticeKind::Warning,
                "Content is hidden. Press x to reveal it first.",
            );
            return;
        }
        let id = self.alloc_view();
        let Some(gallery) = GalleryView::new(id, post) else {
            self.notify(NoticeKind::Info, "This post has no images.");
            return;
        };
        self.nav.push(View::Gallery(gallery));
        self.force_clear = true;
        self.dirty = true;
        self.modal = None;
    }

    fn action_post(&self) -> Option<&Post> {
        match self.nav.last() {
            Some(View::Feed(f)) => f.selected_post(),
            Some(View::Post(p)) => Some(&p.post),
            Some(View::Gallery(g)) => Some(&g.post),
            None => None,
        }
    }

    pub fn open_url(&mut self) {
        let Some(post) = self.action_post().cloned() else {
            return;
        };
        let url = if let Some(View::Gallery(g)) = self.nav.last() {
            g.current().map(|m| m.url.clone())
        } else {
            post.open_url()
        };
        let Some(url) = url else {
            self.notify(NoticeKind::Info, "This post has no external URL.");
            return;
        };
        if url.starts_with("demo://") {
            self.notify(
                NoticeKind::Info,
                "Demo images are local fixtures; there is no external page to open.",
            );
            return;
        }
        if self.demo && matches!(post.content, crate::models::PostContent::Text) {
            self.notify(
                NoticeKind::Info,
                "Demo text posts do not link to a real Reddit thread.",
            );
            return;
        }
        match browser::open_url(&url) {
            Ok(()) => self.notify(NoticeKind::Success, "Opened in your browser."),
            Err(error) => self.notify(NoticeKind::Error, error),
        }
    }

    pub fn reveal_current(&mut self) {
        let Some(post) = self.action_post().cloned() else {
            return;
        };
        let id = post.id.clone();
        let hidden = self.is_hidden(&post);
        if !post.nsfw && !post.spoiler {
            self.notify(NoticeKind::Info, "This post is not marked NSFW or spoiler.");
            return;
        }
        if !hidden {
            self.notify(NoticeKind::Info, "This content is already visible.");
            return;
        }
        self.revealed.insert(id);
        for view in &mut self.nav {
            match view {
                View::Feed(f) => f.invalidate_heights(),
                View::Post(p) => p.invalidate_body(),
                View::Gallery(_) => {}
            }
        }
        self.notify(NoticeKind::Info, "Content revealed for this session.");
    }

    /// The subreddit an action should target: the selected sidebar entry when
    /// the sidebar is focused, otherwise the open post/feed, falling back to
    /// the selected feed card for Home/Popular.
    pub fn current_subreddit_name(&self) -> Option<String> {
        if self.focus == Focus::Sidebar {
            return self
                .sidebar_selected_entry()
                .and_then(|entry| entry.spec.subreddit_name().map(str::to_string));
        }
        self.active_subreddit().or_else(|| {
            self.current_feed()
                .and_then(|feed| feed.selected_post())
                .map(|post| post.subreddit.clone())
        })
    }

    pub fn toggle_favorite(&mut self) {
        let name = self.current_subreddit_name();
        let Some(name) = name else {
            self.notify(
                NoticeKind::Info,
                "Open a subreddit or select a sidebar entry first.",
            );
            return;
        };
        if self.settings.is_favorite(&name) {
            self.modal = Some(Modal::Confirm(
                crate::app::modal::ConfirmModal::remove_favorite(&name),
            ));
            self.dirty = true;
            return;
        }
        let before = self.settings.clone();
        let added = self.settings.toggle_favorite(&name);
        if !self.persist() {
            self.settings = before;
            return;
        }
        self.clamp_sidebar();
        if added {
            self.notify(
                NoticeKind::Success,
                format!(
                    "{} added to favorites.",
                    crate::utils::text::community(&name)
                ),
            );
        }
    }

    fn remove_favorite_now(&mut self, name: &str) {
        if self.settings.is_favorite(name) {
            let before = self.settings.clone();
            self.settings.toggle_favorite(name);
            if !self.persist() {
                self.settings = before;
                return;
            }
            self.clamp_sidebar();
            self.notify(
                NoticeKind::Info,
                format!("r/{name} removed from favorites."),
            );
        }
        self.dirty = true;
    }

    // ------------------------------------------------------------------
    // Local bookmarks and read state
    // ------------------------------------------------------------------

    pub fn toggle_bookmark_current(&mut self) {
        let Some(post) = self.action_post().cloned() else {
            self.notify(NoticeKind::Info, "Select a post first.");
            return;
        };
        let before = self.library.clone();
        let saved = self.library.toggle_bookmark(&post);
        if !self.persist_library_or_revert(before) {
            return;
        }
        if saved {
            self.notify(
                NoticeKind::Success,
                format!("Saved “{}” with an offline snapshot.", post.title),
            );
        } else {
            self.notify(NoticeKind::Info, "Removed from bookmarks.");
        }
        self.dirty = true;
    }

    pub fn toggle_read_current(&mut self) {
        let Some(post) = self.action_post().cloned() else {
            self.notify(NoticeKind::Info, "Select a post first.");
            return;
        };
        let before = self.library.clone();
        let read = self.library.toggle_post_read(&post.id);
        if !self.persist_library_or_revert(before) {
            return;
        }
        if self.library.filters.hide_read && read {
            self.prune_current_feed();
        }
        self.notify(
            NoticeKind::Info,
            if read {
                "Marked as read."
            } else {
                "Marked as unread."
            },
        );
        self.dirty = true;
    }

    pub fn open_bookmarks(&mut self) {
        self.return_to_bookmarks = None;
        self.bookmark_return_view = None;
        self.modal = Some(Modal::Bookmarks(BookmarksModal::default()));
        self.dirty = true;
    }

    fn remove_bookmark_item(&mut self, index: usize) {
        let Some(saved) = self.library.bookmarks.get(index) else {
            return;
        };
        let title = saved.post.title.clone();
        let id = saved.post.id.clone();
        let before = self.library.clone();
        self.library.remove_bookmark(&id);
        if !self.persist_library_or_revert(before) {
            return;
        }
        if let Some(Modal::Bookmarks(modal)) = &mut self.modal {
            let total = modal.filtered(&self.library).len();
            modal.clamp(total);
        }
        self.notify(
            NoticeKind::Info,
            format!("Removed “{title}” from bookmarks."),
        );
        self.dirty = true;
    }

    fn open_bookmark_item(&mut self, index: usize) {
        let Some(post) = self.library.saved_post(index).cloned() else {
            return;
        };
        if let Some(Modal::Bookmarks(modal)) = &self.modal {
            self.return_to_bookmarks = Some(modal.clone());
        }
        self.modal = None;
        self.open_post_object(post);
        if let Some(View::Post(view)) = self.nav.last() {
            self.bookmark_return_view = Some(view.id);
        }
    }

    fn remove_bookmark_by_id(&mut self, id: &str) {
        if let Some(index) = self
            .library
            .bookmarks
            .iter()
            .position(|saved| saved.post.id == id)
        {
            self.remove_bookmark_item(index);
        }
    }

    /// Remove posts hidden by the current local filters from the visible feed.
    /// Reduces selection safely; a refresh restores posts when filters change.
    fn prune_current_feed(&mut self) {
        let App { library, nav, .. } = self;
        if let Some(View::Feed(feed)) = nav.last_mut() {
            let before = feed.posts.len();
            feed.posts
                .retain(|post| !library.filters.hides(post, library.is_post_read(&post.id)));
            if feed.posts.len() != before {
                feed.heights_dirty = true;
                feed.clamp_offset();
                feed.selected = feed.selected.min(feed.posts.len().saturating_sub(1));
            }
        }
        self.request_more_if_needed();
        self.dirty = true;
    }

    pub fn toggle_theme(&mut self) {
        if self.no_color {
            self.notify(
                NoticeKind::Info,
                "NO_COLOR is active for this session; the saved theme is unchanged.",
            );
            return;
        }
        let next = self.settings.general.theme.toggle();
        self.commit_theme(next);
    }

    fn apply_theme_preview(&mut self, theme: crate::config::ThemeMode) {
        if self.settings.general.theme == theme {
            return;
        }
        self.settings.general.theme = theme;
        for view in &mut self.nav {
            if let View::Post(p) = view {
                p.invalidate_body();
            }
        }
        self.dirty = true;
    }

    fn commit_theme(&mut self, theme: crate::config::ThemeMode) {
        if self.no_color {
            self.notify(
                NoticeKind::Info,
                "NO_COLOR is active for this session; the saved theme is unchanged.",
            );
            return;
        }
        let previous = self.settings.general.theme;
        let previous_persist = self.persist_theme;
        self.apply_theme_preview(theme);
        self.persist_theme = theme;
        if !self.persist() {
            self.apply_theme_preview(previous);
            self.persist_theme = previous_persist;
            return;
        }
        self.notify(NoticeKind::Info, format!("Theme: {}", theme.label()));
    }

    pub fn toggle_sidebar(&mut self) {
        let previous = self.settings.general.show_sidebar;
        self.settings.general.show_sidebar = !previous;
        if !self.settings.general.show_sidebar && self.focus == Focus::Sidebar {
            self.focus = Focus::Feed;
        }
        if !self.persist() {
            self.settings.general.show_sidebar = previous;
            if previous && self.focus == Focus::Feed {
                self.focus = Focus::Sidebar;
            }
            return;
        }
        if self.settings.general.show_sidebar && self.size.width < 76 {
            self.notify(
                NoticeKind::Info,
                "The sidebar needs at least 76 columns; it will appear when the terminal is wider.",
            );
        }
        self.dirty = true;
    }

    pub fn persist(&mut self) -> bool {
        if self.config_corrupt {
            if !self.persist_error_shown {
                self.persist_error_shown = true;
                self.notify(
                    NoticeKind::Error,
                    "Configuration is corrupt; changes are session-only. Open Settings → Configuration recovery to create a new config or restore a backup.",
                );
            }
            return false;
        }
        let mut to_save = self.settings.clone();
        to_save.general.theme = self.persist_theme;
        to_save.images.enabled = self.persist_images_enabled;
        to_save.images.protocol = self.persist_images_protocol;
        to_save.provider = self.persist_provider.clone();
        match to_save.save(&self.config_path) {
            Ok(()) => {
                self.settings.revision = to_save.revision;
                self.persist_error_shown = false;
                true
            }
            Err(error) => {
                if !self.persist_error_shown {
                    self.persist_error_shown = true;
                    self.notify(
                        NoticeKind::Error,
                        format!("Could not save settings: {error}"),
                    );
                }
                tracing::warn!(error = %error, "failed to save settings");
                false
            }
        }
    }

    // ------------------------------------------------------------------
    // Requests
    // ------------------------------------------------------------------

    fn request_feed_initial(&mut self, view_id: ViewId) {
        let request_id = self.begin_request();
        let limit = self.settings.content.default_post_limit;
        let request = {
            let Some(view) = self.feed_mut(view_id) else {
                return;
            };
            let request = FeedRequest {
                spec: view.spec.clone(),
                sort: view.sort,
                top_range: view.top_range,
                after: None,
                limit,
            };
            let empty = view.posts.is_empty();
            view.request = Some(request_id);
            view.loading_initial = empty;
            view.refreshing = !empty;
            view.loading_more = false;
            view.more_request = None;
            view.error = None;
            if !empty {
                view.pending_selected_id = view.selected_id();
            }
            request
        };
        let provider = self.provider.clone();
        let tx = self.tx.clone();
        self.dirty = true;
        spawn_guarded(async move {
            tracing::debug!(request = request_id, "spawned initial feed request");
            let result = provider.get_feed(request).await;
            tracing::debug!(
                request = request_id,
                ok = result.is_ok(),
                "initial feed request finished"
            );
            let _ = tx.send(AppEvent::FeedLoaded {
                view: view_id,
                request: request_id,
                append: false,
                result,
            });
        });
    }

    fn request_more(&mut self) {
        self.request_more_with(false);
    }

    fn request_more_with(&mut self, force: bool) {
        let limit = self.settings.content.default_post_limit;
        let (view_id, request) = {
            let Some(view) = self.current_feed() else {
                return;
            };
            let viewport = view.last_viewport;
            if !force && !view.wants_more(viewport) {
                return;
            }
            if force && view.more_request.is_some() {
                return;
            }
            let Some(after) = view.after.clone() else {
                return;
            };
            (
                view.id,
                FeedRequest {
                    spec: view.spec.clone(),
                    sort: view.sort,
                    top_range: view.top_range,
                    after: Some(after),
                    limit,
                },
            )
        };
        let request_id = self.begin_request();
        if let Some(view) = self.feed_mut(view_id) {
            view.more_request = Some(request_id);
            view.loading_more = true;
        }
        let provider = self.provider.clone();
        let tx = self.tx.clone();
        self.dirty = true;
        spawn_guarded(async move {
            let result = provider.get_feed(request).await;
            let _ = tx.send(AppEvent::FeedLoaded {
                view: view_id,
                request: request_id,
                append: true,
                result,
            });
        });
    }

    /// Retry a failed append without refreshing or losing the current feed.
    fn retry_more(&mut self) {
        let Some(view) = self.current_feed() else {
            return;
        };
        if view.more_error.is_none() {
            self.notify(NoticeKind::Info, "No failed page to retry.");
            return;
        }
        if let Some(wait) = view.retry_wait_secs() {
            self.notify(
                NoticeKind::Info,
                format!("Rate limited by the source; retry available in {wait}s."),
            );
            return;
        }
        if let Some(view) = self.current_feed_mut() {
            view.more_error = None;
            view.retry_after_until = None;
        }
        self.request_more_with(true);
    }

    fn request_more_if_needed(&mut self) {
        let should = self
            .current_feed()
            .is_some_and(|view| view.wants_more(view.last_viewport));
        if should {
            self.request_more();
        }
    }

    fn request_subreddit_if_needed(&mut self, view_id: ViewId) {
        let name = {
            let Some(view) = self.feed_mut(view_id) else {
                return;
            };
            let Some(name) = view.spec.subreddit_name().map(str::to_string) else {
                return;
            };
            if view
                .subreddit
                .as_ref()
                .is_some_and(|s| s.name.eq_ignore_ascii_case(&name))
            {
                return;
            }
            if view.subreddit_request.is_some() {
                return;
            }
            name
        };
        let request_id = self.begin_request();
        let Some(view) = self.feed_mut(view_id) else {
            self.request_starts.remove(&request_id);
            return;
        };
        view.subreddit_request = Some(request_id);
        let provider = self.provider.clone();
        let tx = self.tx.clone();
        spawn_guarded(async move {
            let result = provider.get_subreddit(&name).await;
            let _ = tx.send(AppEvent::SubredditLoaded {
                view: view_id,
                request: request_id,
                name,
                result,
            });
        });
    }

    fn request_post_subreddit(&mut self, view_id: ViewId) {
        let name = {
            let Some(view) = self.post_mut(view_id) else {
                return;
            };
            let name = view.post.subreddit.clone();
            if view
                .subreddit
                .as_ref()
                .is_some_and(|subreddit| subreddit.name.eq_ignore_ascii_case(&name))
                && view.subreddit_error.is_none()
            {
                return;
            }
            if view.subreddit_request.is_some() {
                return;
            }
            name
        };
        let request_id = self.begin_request();
        let Some(view) = self.post_mut(view_id) else {
            self.request_starts.remove(&request_id);
            return;
        };
        view.subreddit_request = Some(request_id);
        let provider = self.provider.clone();
        let tx = self.tx.clone();
        spawn_guarded(async move {
            let result = provider.get_subreddit(&name).await;
            let _ = tx.send(AppEvent::SubredditLoaded {
                view: view_id,
                request: request_id,
                name,
                result,
            });
        });
    }

    fn request_post(&mut self, view_id: ViewId) {
        let request_id = self.begin_request();
        let provider = self.provider.clone();
        let tx = self.tx.clone();
        let post_id = {
            let Some(view) = self.post_mut(view_id) else {
                return;
            };
            view.post_request = Some(request_id);
            view.post_loading = true;
            view.post_error = None;
            view.post.id.clone()
        };
        spawn_guarded(async move {
            let result = provider.get_post(&post_id).await;
            let _ = tx.send(AppEvent::PostLoaded {
                view: view_id,
                request: request_id,
                result,
            });
        });
    }

    fn request_comments(&mut self, view_id: ViewId) {
        let request_id = self.begin_request();
        let provider = self.provider.clone();
        let tx = self.tx.clone();
        let (post_id, sort) = {
            let Some(view) = self.post_mut(view_id) else {
                return;
            };
            view.comments_request = Some(request_id);
            view.mark_comments_loading();
            (view.post.id.clone(), view.comments_sort)
        };
        self.dirty = true;
        spawn_guarded(async move {
            let result = provider.get_comments(&post_id, sort).await;
            let _ = tx.send(AppEvent::CommentsLoaded {
                view: view_id,
                request: request_id,
                result,
            });
        });
    }

    fn request_more_comments(&mut self, view_id: ViewId, more_id: String, children: Vec<String>) {
        let request_id = self.begin_request();
        let provider = self.provider.clone();
        let tx = self.tx.clone();
        let (post_id, sort) = {
            let Some(view) = self.post_mut(view_id) else {
                return;
            };
            let width = view.last_comment_width.max(40);
            view.pending_more.insert(more_id.clone(), request_id);
            view.mark_more_loading(&more_id, true, width);
            (view.post.id.clone(), view.comments_sort)
        };
        self.dirty = true;
        spawn_guarded(async move {
            let result = provider.get_more_comments(&post_id, &children, sort).await;
            let _ = tx.send(AppEvent::MoreCommentsLoaded {
                view: view_id,
                request: request_id,
                more_id,
                result,
            });
        });
    }

    pub fn refresh_current(&mut self) {
        self.images.clear_failures();
        match self.nav.last_mut() {
            Some(View::Feed(_)) => {
                let Some(id) = self.current_id() else {
                    return;
                };
                self.request_feed_initial(id);
                self.request_subreddit_if_needed(id);
                self.notify(NoticeKind::Info, "Refreshing feed…");
            }
            Some(View::Post(_)) => {
                let Some(id) = self.current_id() else {
                    return;
                };
                let removed = self
                    .current_post()
                    .is_some_and(|view| view.post.is_deleted());
                if let Some(view) = self.post_mut(id) {
                    view.post_loading = true;
                    view.post_error = None;
                    if removed {
                        view.comments_loading = false;
                    } else {
                        view.mark_comments_loading();
                    }
                }
                self.request_post(id);
                if !removed {
                    self.request_comments(id);
                }
                self.request_post_subreddit(id);
                self.notify(NoticeKind::Info, "Refreshing post…");
            }
            Some(View::Gallery(_)) => {
                self.force_clear = true;
                self.notify(NoticeKind::Info, "Image refreshed.");
            }
            None => {}
        }
    }

    // ------------------------------------------------------------------
    // Sorting and modals
    // ------------------------------------------------------------------

    pub fn open_sort_modal(&mut self) {
        match self.nav.last() {
            Some(View::Feed(_)) => {
                if let Some(feed) = self.current_feed() {
                    let sorts = self.provider.supported_sorts(&feed.spec);
                    self.modal = Some(Modal::Sort(SortModal::feed(
                        sorts,
                        feed.sort,
                        feed.top_range,
                    )));
                }
            }
            Some(View::Post(p)) => {
                self.modal = Some(Modal::Sort(SortModal::comments(
                    CommentSort::ALL.to_vec(),
                    p.comments_sort,
                )));
            }
            _ => {}
        }
    }

    pub fn open_range_modal(&mut self) {
        let top = self
            .current_feed()
            .map(|f| f.top_range)
            .unwrap_or(TopRange::Week);
        self.modal = Some(Modal::Range(RangeModal::current(top)));
    }

    pub fn open_goto_modal(&mut self) {
        self.modal = Some(Modal::Text(TextModal::goto()));
    }

    pub fn open_search_modal(&mut self) {
        let caps = self.provider.capabilities();
        if !caps.search {
            self.notify(
                NoticeKind::Info,
                "The active provider does not support search.",
            );
            return;
        }
        let current = if caps.search_in_subreddit {
            self.active_subreddit()
        } else {
            None
        };
        self.modal = Some(Modal::Text(TextModal::search(current)));
    }

    pub fn open_help(&mut self) {
        let context = match self.nav.last() {
            Some(View::Feed(_)) if self.focus == Focus::Sidebar => "SIDEBAR",
            Some(View::Feed(_)) => "FEED",
            Some(View::Post(_)) => "POST DETAIL",
            Some(View::Gallery(_)) => "IMAGE VIEWER",
            None => "GLOBAL",
        };
        self.modal = Some(Modal::Help(HelpModal {
            context: Some(context),
            ..HelpModal::default()
        }));
    }

    pub fn open_info(&mut self) {
        self.modal = Some(Modal::Info(InfoModal {
            info: self.info_snapshot(),
            scroll: 0,
        }));
        self.dirty = true;
    }

    fn info_snapshot(&self) -> InfoSnapshot {
        let mut info = InfoSnapshot::default();
        match self.nav.last() {
            Some(View::Feed(feed)) => {
                info.title = feed.spec.title();
                if let Some(subreddit) = &feed.subreddit {
                    info.subtitle = Some(subreddit.title.clone()).filter(|title| {
                        !title.is_empty() && !title.eq_ignore_ascii_case(&subreddit.name)
                    });
                    info.description = Some(subreddit.description.clone())
                        .filter(|description| !description.is_empty());
                    info.members = Some((subreddit.subscribers, subreddit.active_users));
                }
                info.error = feed.subreddit_error.clone();
                info.loading = feed.subreddit_request.is_some();
                info.post_lines = vec![
                    format!("{} posts", feed.posts.len()),
                    format!("Sort: {}", feed.sort.label()),
                ];
                info.actions = vec![
                    ("g".into(), "go to subreddit".into()),
                    ("f".into(), "favorite".into()),
                    ("r".into(), "refresh".into()),
                    ("Esc".into(), "close".into()),
                ];
            }
            Some(View::Post(post)) => {
                info.title = crate::utils::text::community(&post.post.subreddit);
                if let Some(subreddit) = &post.subreddit {
                    info.subtitle = Some(subreddit.title.clone()).filter(|title| {
                        !title.is_empty() && !title.eq_ignore_ascii_case(&subreddit.name)
                    });
                    info.description = Some(subreddit.description.clone())
                        .filter(|description| !description.is_empty());
                    info.members = Some((subreddit.subscribers, subreddit.active_users));
                }
                info.error = post.subreddit_error.clone();
                info.loading = post.subreddit_request.is_some();
                info.post_lines = vec![
                    crate::utils::text::user(&post.post.author),
                    format!("{} points", post.post.score),
                    format!("{} comments", post.post.num_comments),
                    post.post.content.kind_label().to_string(),
                ];
                info.actions = vec![
                    ("G".into(), "open subreddit".into()),
                    ("Y".into(), "open comments".into()),
                    ("b".into(), "bookmark".into()),
                    ("Esc".into(), "close".into()),
                ];
            }
            Some(View::Gallery(gallery)) => {
                info.title = crate::utils::text::community(&gallery.post.subreddit);
                info.post_lines = vec![
                    crate::utils::text::user(&gallery.post.author),
                    format!("{} points", gallery.post.score),
                    format!("{} / {} image", gallery.index + 1, gallery.images.len()),
                ];
                info.actions = vec![
                    ("G".into(), "open subreddit".into()),
                    ("Y".into(), "open comments".into()),
                    ("Esc".into(), "close".into()),
                ];
            }
            None => {}
        }
        info
    }

    pub fn open_command_palette(&mut self) {
        self.modal = Some(Modal::CommandPalette(CommandPaletteModal {
            recent: self.recent_commands.clone(),
            ..CommandPaletteModal::default()
        }));
        self.dirty = true;
    }

    fn execute_palette_query(&mut self, raw: &str) -> Result<bool, String> {
        let tokens: Vec<&str> = raw.split_whitespace().collect();
        let Some(command) = tokens.first().map(|token| token.to_ascii_lowercase()) else {
            return Ok(false);
        };
        let rest = tokens.get(1..).unwrap_or(&[]).join(" ");
        let arg = || rest.trim().to_string();
        match command.as_str() {
            "sort" => {
                let sort = FeedSort::from_str_loose(&rest).ok_or_else(|| {
                    "Usage: sort best|hot|new|top|rising|controversial".to_string()
                })?;
                self.apply_feed_sort(sort);
                Ok(true)
            }
            "theme" => {
                let theme = match rest.to_ascii_lowercase().as_str() {
                    "dark" => crate::config::ThemeMode::Dark,
                    "light" => crate::config::ThemeMode::Light,
                    "latte" | "catppuccin-latte" => crate::config::ThemeMode::Latte,
                    "frappe" | "catppuccin-frappe" => crate::config::ThemeMode::Frappe,
                    "macchiato" | "catppuccin-macchiato" => {
                        crate::config::ThemeMode::Macchiato
                    }
                    "mocha" | "catppuccin-mocha" => crate::config::ThemeMode::Mocha,
                    "high-contrast" | "contrast" => crate::config::ThemeMode::HighContrast,
                    "mono" | "monochrome" => crate::config::ThemeMode::Mono,
                    "next" => self.settings.general.theme.next(),
                    _ => return Err("Usage: theme dark|light|latte|frappe|macchiato|mocha|high-contrast|mono|next".into()),
                };
                self.commit_theme(theme);
                Ok(true)
            }
            "source" => {
                if rest.is_empty() {
                    self.open_source_health();
                } else {
                    self.modal = Some(Modal::ConfigPicker(ConfigPickerModal::for_settings(
                        &self.settings,
                    )));
                }
                Ok(true)
            }
            "bookmark" | "bookmarks" => {
                self.open_bookmarks();
                Ok(true)
            }
            "filter" | "filters" => {
                if rest.is_empty() {
                    self.open_filters();
                } else if rest == "clear" {
                    self.clear_all_filters();
                } else if let Some(expression) = rest.strip_prefix("add ") {
                    let before = self.library.clone();
                    let message = self.library.filters.add_expression(expression)?;
                    self.apply_filter_change(before, message);
                } else {
                    return Err("Usage: filter | filter add <kind:value> | filter clear".into());
                }
                Ok(true)
            }
            "mute" => {
                let Some((kind, value)) = rest.split_once(' ') else {
                    return Err("Usage: mute sub|author|domain|keyword <value>".into());
                };
                let kind = match kind.to_ascii_lowercase().as_str() {
                    "sub" | "subreddit" | "r" => FilterKind::Subreddit,
                    "author" | "user" | "u" => FilterKind::Author,
                    "domain" | "d" => FilterKind::Domain,
                    "keyword" | "word" => FilterKind::Keyword,
                    _ => return Err("Unknown mute kind".into()),
                };
                self.add_filter_rule(kind, value.trim());
                Ok(true)
            }
            "unmute" => {
                let Some((kind, value)) = rest.split_once(' ') else {
                    return Err("Usage: unmute sub|author|domain|keyword <value>".into());
                };
                let kind = match kind.to_ascii_lowercase().as_str() {
                    "sub" | "subreddit" | "r" => FilterKind::Subreddit,
                    "author" | "user" | "u" => FilterKind::Author,
                    "domain" | "d" => FilterKind::Domain,
                    "keyword" | "word" => FilterKind::Keyword,
                    _ => return Err("Unknown filter kind".into()),
                };
                let before = self.library.clone();
                if self.library.filters.remove_entry(kind, value.trim()) {
                    self.apply_filter_change(
                        before,
                        format!("Removed {} filter “{}”.", kind.label(), value.trim()),
                    );
                } else {
                    return Err("No matching local filter.".into());
                }
                Ok(true)
            }
            "open" => {
                match rest.to_ascii_lowercase().as_str() {
                    "comments" => self.open_comments(),
                    "subreddit" | "sub" => self.open_subreddit(),
                    "image" => self.open_gallery(),
                    "post" | "browser" | "" => self.open_url(),
                    _ => return Err("Usage: open comments|subreddit|image|post".into()),
                }
                Ok(true)
            }
            "copy" => {
                match rest.to_ascii_lowercase().as_str() {
                    "url" | "permalink" | "post" => self.copy_permalink(),
                    "image" => self.copy_image_url(),
                    "comments" => {
                        if let Some(url) = self.comments_url() {
                            match crate::utils::clipboard::copy(&url) {
                                Ok(()) => self.notify(
                                    NoticeKind::Success,
                                    "Comments URL copied to clipboard.",
                                ),
                                Err(error) => self.notify(NoticeKind::Error, error),
                            }
                        } else {
                            self.notify(NoticeKind::Info, "This item has no comments URL.");
                        }
                    }
                    _ => return Err("Usage: copy url|image|comments".into()),
                }
                Ok(true)
            }
            "images" => {
                let setting = crate::config::ImageProtocolSetting::from_str_loose(&rest)
                    .ok_or_else(|| {
                        "Usage: images auto|kitty|iterm2|sixel|halfblocks|disabled".to_string()
                    })?;
                self.commit_image_protocol(setting);
                Ok(true)
            }
            "info" => {
                self.open_info();
                Ok(true)
            }
            "settings" => {
                self.open_settings();
                Ok(true)
            }
            "help" => {
                self.open_help();
                Ok(true)
            }
            "refresh" => {
                self.refresh_current();
                Ok(true)
            }
            "sidebar" => {
                self.toggle_sidebar();
                Ok(true)
            }
            "quit" | "q" => {
                self.should_quit = true;
                Ok(true)
            }
            _ => {
                let _ = arg;
                Ok(false)
            }
        }
    }

    fn add_filter_rule(&mut self, kind: FilterKind, value: &str) {
        let expression = format!("{}:{}", kind.label(), value);
        let before = self.library.clone();
        match self.library.filters.add_expression(&expression) {
            Ok(message) => {
                if self.apply_filter_change(before, message) {
                    self.last_filter_undo = Some((kind, value.trim().to_string()));
                    self.notify(NoticeKind::Info, "Press u to undo the last filter.");
                }
            }
            Err(error) => self.notify(NoticeKind::Error, error),
        }
    }

    fn undo_last_filter(&mut self) {
        let Some((kind, value)) = self.last_filter_undo.take() else {
            self.notify(NoticeKind::Info, "No recent filter change to undo.");
            return;
        };
        let before = self.library.clone();
        if self.library.filters.remove_entry(kind, &value)
            && !self.apply_filter_change(
                before,
                format!("Removed {} filter “{value}”.", kind.label()),
            )
        {
            self.last_filter_undo = Some((kind, value));
        }
    }

    fn mute_current(&mut self, kind: FilterKind) {
        let Some(post) = self.action_post() else {
            self.notify(NoticeKind::Info, "Select a post first.");
            return;
        };
        let value = match kind {
            FilterKind::Subreddit => post.subreddit.clone(),
            FilterKind::Author => post.author.clone(),
            FilterKind::Domain => match post.external_domain() {
                Some(domain) => domain,
                None => {
                    self.notify(
                        NoticeKind::Info,
                        "This post has no external domain. Press M to mute the subreddit instead.",
                    );
                    return;
                }
            },
            FilterKind::Keyword => {
                self.notify(
                    NoticeKind::Info,
                    "Use :mute keyword <text> for keyword filters.",
                );
                return;
            }
        };
        self.add_filter_rule(kind, &value);
    }

    /// Persist the final reading context once, but never after an explicit
    /// config recovery action.
    pub fn finalize_on_exit(&mut self) {
        if !self.skip_exit_persist {
            self.persist();
        }
        if !self.library_corrupt {
            self.remember_last_view();
        }
    }

    fn execute_recovery_action(&mut self, index: usize) {
        match index {
            0 => {
                self.modal = None;
                self.notify(
                    NoticeKind::Info,
                    "Continuing with temporary defaults; changes will not be saved.",
                );
            }
            1 => {
                let backup = self.newest_recovery_backup();
                match backup {
                    Some(path) => match Settings::load_checked(&path) {
                        loaded if loaded.corrupt => {
                            self.notify(NoticeKind::Error, "That backup is also invalid.");
                        }
                        _ => match std::fs::read(&path) {
                            Ok(bytes) => {
                                match crate::persistence::write_private(&self.config_path, &bytes) {
                                    Ok(()) => {
                                        // Keep the corrupt guard active for the
                                        // rest of this process so the exit save
                                        // cannot overwrite the restored bytes.
                                        self.config_corrupt = true;
                                        self.config_recovery = Some(path.clone());
                                        self.skip_exit_persist = true;
                                        self.notify(
                                            NoticeKind::Success,
                                            format!(
                                                "Restored {}. Restart ReddTTYtui to load it.",
                                                path.display()
                                            ),
                                        );
                                        self.should_quit = true;
                                    }
                                    Err(error) => self.notify(NoticeKind::Error, error.to_string()),
                                }
                            }
                            Err(error) => self.notify(
                                NoticeKind::Error,
                                format!("Could not read backup: {error}"),
                            ),
                        },
                    },
                    None => self.notify(NoticeKind::Info, "No valid backup was found."),
                }
            }
            2 => {
                let recovery = self.config_recovery.clone();
                if self.config_path.exists() && recovery.is_none() {
                    self.notify(
                        NoticeKind::Error,
                        "No recovery copy exists; refusing to replace the original config.",
                    );
                    return;
                }
                let mut to_save = self.settings.clone();
                to_save.general.theme = self.persist_theme;
                to_save.images.enabled = self.persist_images_enabled;
                to_save.images.protocol = self.persist_images_protocol;
                to_save.provider = self.persist_provider.clone();
                match to_save.write_new(&self.config_path) {
                    Ok(()) => {
                        self.settings = to_save;
                        self.config_corrupt = false;
                        self.skip_exit_persist = true;
                        self.notify(
                            NoticeKind::Success,
                            format!(
                                "New configuration written.{}{}",
                                recovery
                                    .map(|path| format!(
                                        " Original preserved at {}.",
                                        path.display()
                                    ))
                                    .unwrap_or_default(),
                                " Restart ReddTTYtui to reload it."
                            ),
                        );
                        self.should_quit = true;
                    }
                    Err(error) => {
                        self.notify(NoticeKind::Error, error);
                    }
                }
            }
            3 => self.should_quit = true,
            _ => {}
        }
    }

    fn newest_recovery_backup(&self) -> Option<PathBuf> {
        let parent = self.config_path.parent()?;
        let stem = self
            .config_path
            .file_stem()
            .and_then(|name| name.to_str())
            .unwrap_or("config");
        let mut candidates: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(parent)
            .ok()?
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| {
                if self
                    .config_recovery
                    .as_ref()
                    .is_some_and(|known| known == path)
                {
                    return true;
                }
                let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
                name.starts_with(stem) && (name.contains(".bckp_") || name.contains(".corrupt-"))
            })
            .filter_map(|path| {
                let modified = std::fs::metadata(&path)
                    .and_then(|meta| meta.modified())
                    .ok()?;
                Some((modified, path))
            })
            .collect();
        candidates.retain(|(_, path)| !Settings::load_checked(path).corrupt);
        candidates.sort_by_key(|(modified, _)| *modified);
        candidates.pop().map(|(_, path)| path)
    }

    fn execute_command(&mut self, command: CommandId) {
        self.modal = None;
        self.recent_commands.retain(|recent| *recent != command);
        self.recent_commands.insert(0, command);
        self.recent_commands.truncate(8);
        match command {
            CommandId::Help => self.open_help(),
            CommandId::Settings => self.open_settings(),
            CommandId::Filters => self.open_filters(),
            CommandId::SourceHealth => self.open_source_health(),
            CommandId::Info => self.open_info(),
            CommandId::Bookmarks => self.open_bookmarks(),
            CommandId::Search => self.open_search_modal(),
            CommandId::GoToSubreddit => self.open_goto_modal(),
            CommandId::ChangeSource => {
                self.modal = Some(Modal::ConfigPicker(ConfigPickerModal::for_settings(
                    &self.settings,
                )));
            }
            CommandId::Refresh => self.refresh_current(),
            CommandId::ToggleSidebar => self.toggle_sidebar(),
            CommandId::SortBest => self.apply_feed_sort(FeedSort::Best),
            CommandId::SortHot => self.apply_feed_sort(FeedSort::Hot),
            CommandId::SortNew => self.apply_feed_sort(FeedSort::New),
            CommandId::SortTop => self.apply_feed_sort(FeedSort::Top),
            CommandId::RangeAll => self.apply_top_range(TopRange::All),
            CommandId::ThemeNext => self.toggle_theme(),
            CommandId::ThemeDark => self.commit_theme(crate::config::ThemeMode::Dark),
            CommandId::ThemeLight => self.commit_theme(crate::config::ThemeMode::Light),
            CommandId::ThemeLatte => self.commit_theme(crate::config::ThemeMode::Latte),
            CommandId::ThemeFrappe => self.commit_theme(crate::config::ThemeMode::Frappe),
            CommandId::ThemeMacchiato => self.commit_theme(crate::config::ThemeMode::Macchiato),
            CommandId::ThemeMocha => self.commit_theme(crate::config::ThemeMode::Mocha),
            CommandId::ThemeHighContrast => {
                self.commit_theme(crate::config::ThemeMode::HighContrast)
            }
            CommandId::ThemeMono => self.commit_theme(crate::config::ThemeMode::Mono),
            CommandId::CopyPermalink => self.copy_permalink(),
            CommandId::CopyImageUrl => self.copy_image_url(),
            CommandId::OpenComments => self.open_comments(),
            CommandId::OpenSubreddit => self.open_subreddit(),
            CommandId::MarkRead => self.toggle_read_current(),
            CommandId::AddFilter => {
                self.modal = Some(Modal::Text(TextModal::add_filter()));
            }
        }
    }

    pub fn open_settings(&mut self) {
        self.settings_cursor = 0;
        self.modal = Some(Modal::Settings(self.settings_modal()));
    }

    fn settings_modal(&self) -> SettingsModal {
        SettingsModal {
            selected: self.settings_cursor,
            theme: self.settings.general.theme,
        }
    }

    fn activate_settings_item(&mut self, index: usize) {
        self.settings_cursor = index;
        match index {
            0 => {
                self.modal = Some(Modal::ConfigPicker(ConfigPickerModal::for_settings(
                    &self.settings,
                )));
            }
            1 => {
                self.modal = Some(Modal::ThemePicker(ThemePickerModal::new(
                    self.settings.general.theme,
                )));
            }
            2 => {
                self.modal = Some(Modal::ImagePicker(ImageProtocolModal::new(
                    self.settings.images.protocol,
                )));
            }
            3 => {
                self.modal = Some(Modal::Appearance(AppearanceModal::default()));
            }
            4 => self.open_source_health(),
            5 => self.open_filters(),
            6 => {
                self.modal = Some(Modal::Confirm(ConfirmModal::clear_read_history()));
            }
            7 => {
                self.modal = Some(Modal::Recovery(RecoveryModal::default()));
            }
            _ => {}
        }
    }

    fn commit_image_protocol(&mut self, setting: crate::config::ImageProtocolSetting) {
        let enabled = setting != crate::config::ImageProtocolSetting::Disabled;
        if self.no_color && enabled {
            self.notify(
                NoticeKind::Info,
                "NO_COLOR is active for this session; images stay disabled.",
            );
            return;
        }
        let previous_protocol = self.settings.images.protocol;
        let previous_enabled = self.settings.images.enabled;
        let previous_persist_protocol = self.persist_images_protocol;
        let previous_persist_enabled = self.persist_images_enabled;
        if let Err(error) = self.images.set_protocol(setting, enabled) {
            self.notify(NoticeKind::Error, error);
            return;
        }
        self.settings.images.protocol = setting;
        self.settings.images.enabled = enabled;
        self.persist_images_protocol = setting;
        self.persist_images_enabled = enabled;
        if !self.persist() {
            self.settings.images.protocol = previous_protocol;
            self.settings.images.enabled = previous_enabled;
            self.persist_images_protocol = previous_persist_protocol;
            self.persist_images_enabled = previous_persist_enabled;
            let _ = self
                .images
                .set_protocol(previous_protocol, previous_enabled);
            return;
        }
        self.force_clear = true;
        self.dirty = true;
        if enabled {
            self.notify(
                NoticeKind::Success,
                format!("Image protocol: {}.", setting.label()),
            );
        } else {
            self.notify(NoticeKind::Info, "Images disabled for this configuration.");
        }
    }

    fn toggle_relative_time(&mut self) {
        let previous = self.settings.ui.relative_time;
        self.settings.ui.relative_time = !self.settings.ui.relative_time;
        if !self.persist() {
            self.settings.ui.relative_time = previous;
            return;
        }
        self.notify(
            NoticeKind::Info,
            if self.settings.ui.relative_time {
                "Timestamps: relative."
            } else {
                "Timestamps: absolute."
            },
        );
        self.dirty = true;
    }

    fn toggle_reduce_motion(&mut self) {
        let previous = self.settings.ui.reduce_motion;
        self.settings.ui.reduce_motion = !self.settings.ui.reduce_motion;
        if self.settings.ui.reduce_motion {
            self.spinner = 0;
        }
        if !self.persist() {
            self.settings.ui.reduce_motion = previous;
            return;
        }
        self.notify(
            NoticeKind::Info,
            if self.settings.ui.reduce_motion {
                "Reduced motion enabled."
            } else {
                "Reduced motion disabled."
            },
        );
        self.dirty = true;
    }

    pub fn open_custom_redlib(&mut self) {
        self.modal = Some(Modal::Text(TextModal::custom_redlib()));
        self.dirty = true;
    }

    pub fn open_filters(&mut self) {
        self.modal = Some(Modal::Filters(FiltersModal::default()));
        self.dirty = true;
    }

    fn filter_row_count(&self) -> usize {
        1 + self.library.filters.entries().len()
    }

    fn toggle_hide_read(&mut self) {
        let before = self.library.clone();
        self.library.filters.hide_read = !self.library.filters.hide_read;
        let enabled = self.library.filters.hide_read;
        self.apply_filter_change(
            before,
            if enabled {
                "Hiding read posts."
            } else {
                "Showing read posts again."
            },
        );
    }

    fn remove_filter_row(&mut self, index: usize) {
        if index == 0 {
            self.notify(NoticeKind::Info, "Press Enter to toggle hide-read.");
            return;
        }
        let Some(entry) = self.library.filters.entries().get(index - 1).cloned() else {
            return;
        };
        let before = self.library.clone();
        self.library.filters.remove_entry(entry.kind, &entry.value);
        let rows = self.filter_row_count().saturating_sub(1);
        if let Some(Modal::Filters(modal)) = &mut self.modal {
            modal.selected = modal.selected.min(rows);
        }
        self.apply_filter_change(
            before,
            format!("Removed {} filter “{}”.", entry.kind.label(), entry.value),
        );
    }

    fn clear_all_filters(&mut self) {
        if !self.library.filters.is_active() {
            self.notify(NoticeKind::Info, "No local filters are active.");
            return;
        }
        let before = self.library.clone();
        self.library.clear_filters();
        if let Some(Modal::Filters(modal)) = &mut self.modal {
            modal.selected = 0;
        }
        self.apply_filter_change(before, "Cleared all local filters.");
    }

    /// Persist filter changes, prune the visible feed immediately and refetch
    /// the current feed so the active rule set is applied consistently.
    fn apply_filter_change(&mut self, before: Library, message: impl Into<String>) -> bool {
        if !self.persist_library_or_revert(before) {
            return false;
        }
        self.prune_current_feed();
        if let Some(View::Feed(feed)) = self.nav.last() {
            let id = feed.id;
            self.request_feed_initial(id);
        }
        self.notify(NoticeKind::Info, message);
        self.dirty = true;
        true
    }

    pub fn open_source_health(&mut self) {
        self.modal = Some(Modal::Source(SourceModal::default()));
        self.dirty = true;
    }

    /// Run a bounded, independent probe against the current provider. Unlike
    /// `refresh_current`, this never replaces the visible feed or post.
    fn probe_source(&mut self) {
        if self.probe_request.is_some() {
            self.notify(NoticeKind::Info, "A source probe is already running.");
            return;
        }
        let request = self.begin_request();
        self.probe_request = Some(request);
        let feed_request = probe_feed_request(&self.settings, self.provider.as_ref());
        self.notify(
            NoticeKind::Info,
            format!(
                "Testing {} with a bounded feed request…",
                self.provider_label
            ),
        );
        if let Some(Modal::Source(modal)) = &mut self.modal {
            modal.selected = 0;
        }
        let provider = self.provider.clone();
        let tx = self.tx.clone();
        spawn_guarded(async move {
            let result = provider.get_feed(feed_request).await;
            let _ = tx.send(AppEvent::ProbeFinished { request, result });
        });
    }

    fn execute_source_action(&mut self, index: usize) {
        match index {
            0 => self.probe_source(),
            1 => {
                self.modal = Some(Modal::ConfigPicker(ConfigPickerModal::for_settings(
                    &self.settings,
                )));
            }
            _ => {}
        }
    }

    fn activate_config_picker_item(&mut self, index: usize) {
        if index >= crate::config::presets::PRESETS.len() {
            self.open_custom_redlib();
            return;
        }
        if self.pending_switch.is_some() {
            self.notify(NoticeKind::Info, "A source test is already running.");
            return;
        }
        let Some(preset) = crate::config::presets::PRESETS.get(index) else {
            return;
        };
        let preset_settings: Settings = match toml::from_str(preset.contents) {
            Ok(settings) => settings,
            Err(error) => {
                self.notify(
                    NoticeKind::Error,
                    format!("Could not read bundled config: {error}"),
                );
                return;
            }
        };
        // Build a temporary candidate and test it before touching the active
        // provider, navigation stack or persisted configuration.
        let mut candidate = self.settings.clone();
        candidate.provider = preset_settings.provider;
        self.start_provider_switch(candidate, preset.name.to_string());
    }

    fn start_provider_switch(&mut self, candidate: Settings, name: String) {
        let setup = crate::providers::build_provider(&candidate, false);
        let request = self.begin_request();
        self.pending_switch = Some(PendingSwitch {
            request,
            name: name.clone(),
            settings: candidate.clone(),
        });
        self.notify(
            NoticeKind::Info,
            format!("Testing {name} before switching…"),
        );
        let feed_request = probe_feed_request(&candidate, setup.provider.as_ref());
        let provider = setup.provider;
        let tx = self.tx.clone();
        spawn_guarded(async move {
            let result = provider.get_feed(feed_request).await;
            let _ = tx.send(AppEvent::SwitchProbeFinished { request, result });
        });
    }

    fn handle_switch_probe_finished(
        &mut self,
        request: u64,
        result: Result<FeedPage, ProviderError>,
    ) {
        let Some(pending) = self.pending_switch.take() else {
            self.request_starts.remove(&request);
            return;
        };
        if pending.request != request {
            self.pending_switch = Some(pending);
            self.request_starts.remove(&request);
            return;
        }
        let latency = self.request_starts.remove(&request).map(|at| at.elapsed());
        match result {
            Ok(page) => {
                let backup = match crate::config::presets::backup_existing(&self.config_path) {
                    Ok(backup) => backup,
                    Err(error) => {
                        self.notify(
                            NoticeKind::Error,
                            format!(
                                "Could not back up the current config; source was not changed: {error}"
                            ),
                        );
                        return;
                    }
                };
                let mut to_save = self.settings.clone();
                to_save.provider = pending.settings.provider.clone();
                to_save.general.theme = self.persist_theme;
                to_save.images.enabled = self.persist_images_enabled;
                to_save.images.protocol = self.persist_images_protocol;
                if let Err(error) = to_save.save(&self.config_path) {
                    self.notify(
                        NoticeKind::Error,
                        format!("Could not save the new source; keeping the current one: {error}"),
                    );
                    return;
                }
                self.settings.provider = pending.settings.provider.clone();
                self.settings.revision = to_save.revision;
                self.persist_provider = pending.settings.provider;
                self.reload_provider();
                let backup = backup
                    .map(|path| format!(" Previous config: {}.", path.display()))
                    .unwrap_or_default();
                self.notify(
                    NoticeKind::Success,
                    format!(
                        "Switched to {}. Probe returned {} in {}.{}",
                        pending.name,
                        if page.posts.is_empty() {
                            "a valid but empty listing".to_string()
                        } else {
                            format!("{} posts", page.posts.len())
                        },
                        latency
                            .map(|value| format!("{} ms", value.as_millis()))
                            .unwrap_or_else(|| "unknown time".into()),
                        backup
                    ),
                );
                if matches!(self.modal, Some(Modal::ConfigPicker(_))) {
                    self.modal = None;
                }
            }
            Err(error) => {
                self.notify(
                    NoticeKind::Error,
                    format!(
                        "Could not switch to {}: {error}. The current source was kept.",
                        pending.name
                    ),
                );
            }
        }
        self.dirty = true;
    }

    fn apply_feed_sort(&mut self, sort: FeedSort) {
        let Some(view) = self.current_feed() else {
            return;
        };
        let view_id = view.id;
        let current_sort = view.sort;
        let top = view.top_range;
        let spec = view.spec.clone();
        let supported = self.provider.supported_sorts(&spec);
        if !supported.contains(&sort) {
            self.notify(
                NoticeKind::Warning,
                format!("{} is not available for {}.", sort.label(), spec.title()),
            );
            return;
        }
        if current_sort == sort {
            self.modal = None;
            return;
        }
        if let Some(view) = self.feed_mut(view_id) {
            view.reset_for_query(sort, top);
        }
        self.modal = None;
        self.focus = Focus::Feed;
        self.force_clear = true;
        self.request_feed_initial(view_id);
        self.remember_last_view();
        self.notify(NoticeKind::Info, format!("Sorted by {}.", sort.label()));
    }

    fn apply_top_range(&mut self, range: TopRange) {
        let Some(view) = self.current_feed() else {
            self.modal = None;
            return;
        };
        let view_id = view.id;
        let top_changed = view.top_range != range;
        if let Some(view) = self.feed_mut(view_id) {
            view.reset_for_query(FeedSort::Top, range);
        }
        self.modal = None;
        self.focus = Focus::Feed;
        self.force_clear = true;
        self.request_feed_initial(view_id);
        self.remember_last_view();
        if top_changed {
            self.notify(NoticeKind::Info, format!("Top · {}", range.label()));
        }
    }

    fn apply_comment_sort(&mut self, sort: CommentSort) {
        let Some(view) = self.current_post() else {
            self.modal = None;
            return;
        };
        let id = view.id;
        if view.comments_sort == sort {
            self.modal = None;
            return;
        }
        if let Some(view) = self.post_mut(id) {
            view.comments_sort = sort;
        }
        self.modal = None;
        self.focus = Focus::Comments;
        self.request_comments(id);
        self.notify(
            NoticeKind::Info,
            format!("Comments sorted by {}.", sort.label()),
        );
    }

    fn submit_text_modal(&mut self) {
        let Some(Modal::Text(modal)) = self.modal.clone() else {
            return;
        };
        match modal.kind {
            TextKind::GoToSubreddit => {
                if modal.value.trim().is_empty() {
                    if let Some(Modal::Text(m)) = &mut self.modal {
                        m.error = Some("Type a subreddit name.".into());
                    }
                    return;
                }
                match normalize_subreddit(&modal.value) {
                    Some(name) => {
                        self.modal = None;
                        self.open_feed(FeedSpec::Subreddit(name), None, true);
                    }
                    None => {
                        if let Some(Modal::Text(m)) = &mut self.modal {
                            m.error =
                                Some("Invalid subreddit name (2–21 letters, digits or _).".into());
                        }
                    }
                }
            }
            TextKind::Search => {
                let query = modal.value.trim().to_string();
                if query.is_empty() {
                    if let Some(Modal::Text(m)) = &mut self.modal {
                        m.error = Some("Type something to search for.".into());
                    }
                    return;
                }
                let scope = modal.search_scope();
                self.modal = None;
                self.open_feed(
                    FeedSpec::Search { query, scope },
                    Some(FeedSort::Best),
                    true,
                );
            }
            TextKind::AddFilter => {
                let before = self.library.clone();
                match self.library.filters.add_expression(&modal.value) {
                    Ok(message) => {
                        self.modal = Some(Modal::Filters(FiltersModal { selected: 1 }));
                        self.apply_filter_change(before, message);
                    }
                    Err(error) => {
                        if let Some(Modal::Text(m)) = &mut self.modal {
                            m.error = Some(error);
                        }
                    }
                }
            }
            TextKind::CustomRedlib => {
                let raw = modal.value.trim();
                let raw = if raw.starts_with("http://") || raw.starts_with("https://") {
                    raw.to_string()
                } else {
                    format!("https://{raw}")
                };
                match crate::config::validate_html_base(&raw) {
                    Ok(url) => {
                        self.custom_redlib_return = Some(modal);
                        self.modal = Some(Modal::Confirm(ConfirmModal::enable_custom_redlib(&url)));
                    }
                    Err(error) => {
                        if let Some(Modal::Text(m)) = &mut self.modal {
                            m.error = Some(error);
                        }
                    }
                }
            }
        }
    }

    fn handle_modal_key(&mut self, key: KeyEvent) {
        if matches!(self.modal, Some(Modal::Compose(_))) {
            self.compose_key(key);
            return;
        }
        if matches!(self.modal, Some(Modal::JoinGroups(_))) {
            self.join_key(key);
            return;
        }
        let Some(modal) = self.modal.clone() else {
            return;
        };
        if modal_is_text(&modal) {
            match key.code {
                KeyCode::Esc => {
                    if matches!(&modal, Modal::Text(m) if m.kind == TextKind::AddFilter) {
                        self.modal = Some(Modal::Filters(FiltersModal::default()));
                    } else {
                        self.modal = None;
                    }
                    return;
                }
                KeyCode::Enter => {
                    self.submit_text_modal();
                    return;
                }
                KeyCode::Tab => {
                    if let Some(Modal::Text(m)) = &mut self.modal
                        && m.kind == TextKind::Search
                    {
                        m.toggle_scope();
                    }
                    return;
                }
                KeyCode::Backspace => {
                    if let Some(Modal::Text(m)) = &mut self.modal {
                        m.backspace();
                    }
                    return;
                }
                KeyCode::Delete => {
                    if let Some(Modal::Text(m)) = &mut self.modal {
                        m.delete();
                    }
                    return;
                }
                KeyCode::Left => {
                    if let Some(Modal::Text(m)) = &mut self.modal {
                        m.move_cursor(-1);
                    }
                    return;
                }
                KeyCode::Right => {
                    if let Some(Modal::Text(m)) = &mut self.modal {
                        m.move_cursor(1);
                    }
                    return;
                }
                KeyCode::Home => {
                    if let Some(Modal::Text(m)) = &mut self.modal {
                        m.cursor = 0;
                    }
                    return;
                }
                KeyCode::End => {
                    if let Some(Modal::Text(m)) = &mut self.modal {
                        m.cursor = m.value.chars().count();
                    }
                    return;
                }
                KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    if let Some(Modal::Text(m)) = &mut self.modal {
                        m.clear();
                    }
                    return;
                }
                KeyCode::Char(c)
                    if !key
                        .modifiers
                        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
                {
                    if let Some(Modal::Text(m)) = &mut self.modal {
                        m.push_char(c);
                    }
                    return;
                }
                _ => return,
            }
        }

        if let Modal::CommandPalette(mut palette) = modal.clone() {
            match key.code {
                KeyCode::Esc => self.modal = None,
                KeyCode::Up => {
                    palette.move_selection(-1);
                    self.modal = Some(Modal::CommandPalette(palette));
                }
                KeyCode::Down | KeyCode::Tab => {
                    palette.move_selection(1);
                    self.modal = Some(Modal::CommandPalette(palette));
                }
                KeyCode::Backspace => {
                    palette.backspace();
                    self.modal = Some(Modal::CommandPalette(palette));
                }
                KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    palette.clear();
                    self.modal = Some(Modal::CommandPalette(palette));
                }
                KeyCode::Enter => {
                    let selected = palette.selected_command();
                    let query = palette.query.clone();
                    let recent = palette.recent.clone();
                    self.modal = None;
                    if !query.trim().is_empty() {
                        match self.execute_palette_query(&query) {
                            Ok(true) => {}
                            Ok(false) => {
                                if let Some(command) = selected {
                                    self.execute_command(command);
                                }
                            }
                            Err(error) => {
                                // Filtered actions and text aliases overlap
                                // (`theme` vs `Theme: …`). If an action is
                                // highlighted, Enter runs it; otherwise show
                                // the alias error so the user can correct it.
                                if let Some(command) = selected {
                                    self.execute_command(command);
                                } else {
                                    self.modal = Some(Modal::CommandPalette(CommandPaletteModal {
                                        query,
                                        selected: palette.selected,
                                        recent,
                                        error: Some(error),
                                    }));
                                }
                            }
                        }
                    } else if let Some(command) = selected {
                        self.execute_command(command);
                    }
                }
                KeyCode::Char(c)
                    if !key
                        .modifiers
                        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
                {
                    palette.push_char(c);
                    self.modal = Some(Modal::CommandPalette(palette));
                }
                _ => {}
            }
            return;
        }

        match modal {
            Modal::Compose(_) | Modal::JoinGroups(_) => {}
            Modal::Help(mut help) => {
                let width = self.size.width;
                let height = self.size.height;
                if help.searching {
                    match key.code {
                        KeyCode::Esc => help.clear_query(),
                        KeyCode::Enter => help.searching = false,
                        KeyCode::Backspace => help.backspace(),
                        KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                            help.query.clear();
                            help.offset = 0;
                        }
                        KeyCode::Up => help.scroll_by(-1, width, height),
                        KeyCode::Down => help.scroll_by(1, width, height),
                        KeyCode::PageUp => help.page(false, width, height),
                        KeyCode::PageDown => help.page(true, width, height),
                        KeyCode::Home => help.home(),
                        KeyCode::End => help.end(width, height),
                        KeyCode::Char(c)
                            if !key
                                .modifiers
                                .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
                        {
                            help.push_char(c);
                        }
                        _ => {}
                    }
                    self.modal = Some(Modal::Help(help));
                    return;
                }
                match key.code {
                    KeyCode::Esc | KeyCode::Char('?') if help.query.is_empty() => {
                        self.modal = None;
                        return;
                    }
                    KeyCode::Esc => help.clear_query(),
                    KeyCode::Char('/') => {
                        help.searching = true;
                        help.offset = 0;
                    }
                    KeyCode::Char('j') | KeyCode::Down => help.scroll_by(1, width, height),
                    KeyCode::Char('k') | KeyCode::Up => help.scroll_by(-1, width, height),
                    KeyCode::PageDown => help.page(true, width, height),
                    KeyCode::PageUp => help.page(false, width, height),
                    KeyCode::Home => help.home(),
                    KeyCode::End => help.end(width, height),
                    _ => {}
                }
                self.modal = Some(Modal::Help(help));
            }
            Modal::Sort(mut sort_modal) => match key.code {
                KeyCode::Esc => self.modal = None,
                KeyCode::Char('j') | KeyCode::Down => {
                    sort_modal.move_selection(1);
                    self.modal = Some(Modal::Sort(sort_modal));
                }
                KeyCode::Char('k') | KeyCode::Up => {
                    sort_modal.move_selection(-1);
                    self.modal = Some(Modal::Sort(sort_modal));
                }
                KeyCode::Char('l') | KeyCode::Right => {
                    if sort_modal.is_range() {
                        sort_modal.cycle_range(true);
                        self.modal = Some(Modal::Sort(sort_modal));
                    }
                }
                KeyCode::Char('h') | KeyCode::Left => {
                    if sort_modal.is_range() {
                        sort_modal.cycle_range(false);
                        self.modal = Some(Modal::Sort(sort_modal));
                    }
                }
                KeyCode::Enter => {
                    let choice = sort_modal.current();
                    match (sort_modal.context, choice) {
                        (SortContext::Feed, Some(SortChoice::Feed(sort))) => {
                            self.apply_feed_sort(sort)
                        }
                        (SortContext::Feed, Some(SortChoice::Range)) => {
                            self.modal =
                                Some(Modal::Range(RangeModal::current(sort_modal.top_range)));
                        }
                        (SortContext::Comments, Some(SortChoice::Comment(sort))) => {
                            self.apply_comment_sort(sort)
                        }
                        _ => self.modal = None,
                    }
                }
                _ => {}
            },
            Modal::Range(mut range_modal) => match key.code {
                KeyCode::Esc => self.modal = None,
                KeyCode::Char('j') | KeyCode::Down => {
                    range_modal.move_selection(1);
                    self.modal = Some(Modal::Range(range_modal));
                }
                KeyCode::Char('k') | KeyCode::Up => {
                    range_modal.move_selection(-1);
                    self.modal = Some(Modal::Range(range_modal));
                }
                KeyCode::Enter => {
                    let range = range_modal.value();
                    self.apply_top_range(range);
                }
                _ => {}
            },
            Modal::Text(_) => {}
            Modal::Settings(settings) => match key.code {
                KeyCode::Esc => self.modal = None,
                KeyCode::Char('j') | KeyCode::Down => {
                    let max = if self.config_corrupt { 7 } else { 6 };
                    let next = (settings.selected + 1).min(max);
                    self.settings_cursor = next;
                    self.modal = Some(Modal::Settings(SettingsModal {
                        selected: next,
                        theme: settings.theme,
                    }));
                }
                KeyCode::Char('k') | KeyCode::Up => {
                    let next = settings.selected.saturating_sub(1);
                    self.settings_cursor = next;
                    self.modal = Some(Modal::Settings(SettingsModal {
                        selected: next,
                        theme: settings.theme,
                    }));
                }
                KeyCode::Enter => self.activate_settings_item(settings.selected),
                _ => {}
            },
            Modal::ThemePicker(picker) => match key.code {
                KeyCode::Esc => {
                    self.apply_theme_preview(picker.original);
                    self.modal = Some(Modal::Settings(SettingsModal {
                        selected: 1,
                        theme: picker.original,
                    }));
                }
                KeyCode::Char('j') | KeyCode::Down => {
                    let next = (picker.selected + 1).min(crate::config::ThemeMode::ALL.len() - 1);
                    let theme = crate::config::ThemeMode::ALL[next];
                    self.apply_theme_preview(theme);
                    self.modal = Some(Modal::ThemePicker(ThemePickerModal {
                        selected: next,
                        original: picker.original,
                    }));
                }
                KeyCode::Char('k') | KeyCode::Up => {
                    let next = picker.selected.saturating_sub(1);
                    let theme = crate::config::ThemeMode::ALL[next];
                    self.apply_theme_preview(theme);
                    self.modal = Some(Modal::ThemePicker(ThemePickerModal {
                        selected: next,
                        original: picker.original,
                    }));
                }
                KeyCode::Enter => {
                    let theme = crate::config::ThemeMode::ALL[picker.selected];
                    self.commit_theme(theme);
                    self.modal = Some(Modal::Settings(SettingsModal { selected: 1, theme }));
                }
                _ => {}
            },
            Modal::Bookmarks(mut bookmarks) => {
                if bookmarks.searching {
                    match key.code {
                        KeyCode::Esc => bookmarks.searching = false,
                        KeyCode::Enter => bookmarks.searching = false,
                        KeyCode::Backspace => {
                            bookmarks.query.pop();
                            bookmarks.selected = 0;
                        }
                        KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                            bookmarks.query.clear();
                            bookmarks.selected = 0;
                        }
                        KeyCode::Char(ch)
                            if !key
                                .modifiers
                                .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
                        {
                            bookmarks.query.push(ch);
                            bookmarks.selected = 0;
                        }
                        _ => {}
                    }
                    self.modal = Some(Modal::Bookmarks(bookmarks));
                } else {
                    let filtered = bookmarks.filtered(&self.library);
                    match key.code {
                        KeyCode::Esc => self.modal = None,
                        KeyCode::Char('/') => {
                            bookmarks.searching = true;
                            self.modal = Some(Modal::Bookmarks(bookmarks));
                        }
                        KeyCode::Char('j') | KeyCode::Down => {
                            bookmarks.selected =
                                (bookmarks.selected + 1).min(filtered.len().saturating_sub(1));
                            self.modal = Some(Modal::Bookmarks(bookmarks));
                        }
                        KeyCode::Char('k') | KeyCode::Up => {
                            bookmarks.selected = bookmarks.selected.saturating_sub(1);
                            self.modal = Some(Modal::Bookmarks(bookmarks));
                        }
                        KeyCode::PageDown => {
                            bookmarks.selected =
                                (bookmarks.selected + 8).min(filtered.len().saturating_sub(1));
                            self.modal = Some(Modal::Bookmarks(bookmarks));
                        }
                        KeyCode::PageUp => {
                            bookmarks.selected = bookmarks.selected.saturating_sub(8);
                            self.modal = Some(Modal::Bookmarks(bookmarks));
                        }
                        KeyCode::Home => {
                            bookmarks.selected = 0;
                            self.modal = Some(Modal::Bookmarks(bookmarks));
                        }
                        KeyCode::End => {
                            bookmarks.selected = filtered.len().saturating_sub(1);
                            self.modal = Some(Modal::Bookmarks(bookmarks));
                        }
                        KeyCode::Char('d') | KeyCode::Delete => {
                            if let Some(index) = bookmarks.selected_library_index(&self.library) {
                                let saved = &self.library.bookmarks[index];
                                self.bookmark_delete_return = Some(bookmarks.clone());
                                self.modal = Some(Modal::Confirm(ConfirmModal::remove_bookmark(
                                    &saved.post.title,
                                    &saved.post.id,
                                )));
                            }
                        }
                        KeyCode::Enter => {
                            if let Some(index) = bookmarks.selected_library_index(&self.library) {
                                self.open_bookmark_item(index);
                            }
                        }
                        _ => {}
                    }
                }
            }
            Modal::Filters(mut filters) => match key.code {
                KeyCode::Esc => {
                    self.modal = Some(Modal::Settings(self.settings_modal()));
                }
                KeyCode::Char('j') | KeyCode::Down => {
                    let max = self.filter_row_count().saturating_sub(1);
                    filters.selected = (filters.selected + 1).min(max);
                    self.modal = Some(Modal::Filters(filters));
                }
                KeyCode::Char('k') | KeyCode::Up => {
                    filters.selected = filters.selected.saturating_sub(1);
                    self.modal = Some(Modal::Filters(filters));
                }
                KeyCode::Enter => {
                    if filters.selected == 0 {
                        self.toggle_hide_read();
                    } else {
                        self.notify(
                            NoticeKind::Info,
                            "Press d to remove this filter, or a to add another.",
                        );
                    }
                }
                KeyCode::Char('a') => {
                    self.modal = Some(Modal::Text(TextModal::add_filter()));
                }
                KeyCode::Char('d') | KeyCode::Delete => {
                    self.remove_filter_row(filters.selected);
                }
                KeyCode::Char('C') => {
                    self.modal = Some(Modal::Confirm(ConfirmModal::clear_filters()));
                }
                _ => {}
            },
            Modal::Info(mut info) => match key.code {
                KeyCode::Esc | KeyCode::Char('i') | KeyCode::Char('I') => self.modal = None,
                KeyCode::Char('j') | KeyCode::Down => {
                    info.scroll = info.scroll.saturating_add(1);
                    self.modal = Some(Modal::Info(info));
                }
                KeyCode::Char('k') | KeyCode::Up => {
                    info.scroll = info.scroll.saturating_sub(1);
                    self.modal = Some(Modal::Info(info));
                }
                KeyCode::PageDown => {
                    info.scroll = info.scroll.saturating_add(8);
                    self.modal = Some(Modal::Info(info));
                }
                KeyCode::PageUp => {
                    info.scroll = info.scroll.saturating_sub(8);
                    self.modal = Some(Modal::Info(info));
                }
                // Advertised actions execute directly. Close the drawer first
                // so the action sees the same state as the underlying screen.
                KeyCode::Char('g') => {
                    self.modal = None;
                    self.open_goto_modal();
                }
                KeyCode::Char('G') => {
                    self.modal = None;
                    self.open_subreddit();
                }
                KeyCode::Char('f') => {
                    self.modal = None;
                    self.toggle_favorite();
                }
                KeyCode::Char('r') => {
                    self.modal = None;
                    self.refresh_current();
                }
                KeyCode::Char('Y') => {
                    self.modal = None;
                    self.open_comments();
                }
                KeyCode::Char('b') => {
                    self.modal = None;
                    self.toggle_bookmark_current();
                }
                _ => {}
            },
            Modal::ImagePicker(mut picker) => match key.code {
                KeyCode::Esc => {
                    self.modal = Some(Modal::Settings(self.settings_modal()));
                }
                KeyCode::Char('j') | KeyCode::Down => {
                    picker.move_selection(1);
                    self.modal = Some(Modal::ImagePicker(picker));
                }
                KeyCode::Char('k') | KeyCode::Up => {
                    picker.move_selection(-1);
                    self.modal = Some(Modal::ImagePicker(picker));
                }
                KeyCode::Enter => {
                    let setting = picker.current();
                    self.commit_image_protocol(setting);
                    self.modal = Some(Modal::Settings(SettingsModal {
                        selected: 2,
                        theme: self.settings.general.theme,
                    }));
                }
                _ => {}
            },
            Modal::Appearance(mut appearance) => match key.code {
                KeyCode::Esc => {
                    self.modal = Some(Modal::Settings(SettingsModal {
                        selected: 3,
                        theme: self.settings.general.theme,
                    }));
                }
                KeyCode::Char('j') | KeyCode::Down => {
                    appearance.selected = (appearance.selected + 1).min(AppearanceModal::ROWS - 1);
                    self.modal = Some(Modal::Appearance(appearance));
                }
                KeyCode::Char('k') | KeyCode::Up => {
                    appearance.selected = appearance.selected.saturating_sub(1);
                    self.modal = Some(Modal::Appearance(appearance));
                }
                KeyCode::Enter => {
                    match appearance.selected {
                        0 => self.toggle_relative_time(),
                        1 => self.toggle_reduce_motion(),
                        _ => {}
                    }
                    self.modal = Some(Modal::Appearance(appearance));
                }
                _ => {}
            },
            Modal::Source(mut source) => match key.code {
                KeyCode::Esc => {
                    if let Some(request) = self.probe_request.take() {
                        self.request_starts.remove(&request);
                    }
                    self.modal = Some(Modal::Settings(self.settings_modal()));
                }
                KeyCode::Char('j') | KeyCode::Down => {
                    source.move_selection(1);
                    self.modal = Some(Modal::Source(source));
                }
                KeyCode::Char('k') | KeyCode::Up => {
                    source.move_selection(-1);
                    self.modal = Some(Modal::Source(source));
                }
                KeyCode::Enter => self.execute_source_action(source.selected),
                KeyCode::Char('r') => self.execute_source_action(0),
                KeyCode::Char('c') => self.execute_source_action(1),
                _ => {}
            },
            Modal::ConfigPicker(picker) => {
                let last = crate::config::presets::PRESETS.len();
                match key.code {
                    KeyCode::Esc => {
                        if let Some(pending) = self.pending_switch.take() {
                            self.request_starts.remove(&pending.request);
                            self.notify(
                                NoticeKind::Info,
                                "Source test cancelled; the current source was kept.",
                            );
                        }
                        self.modal = Some(Modal::Settings(self.settings_modal()));
                    }
                    KeyCode::Char('j') | KeyCode::Down => {
                        let next = (picker.selected + 1).min(last);
                        self.modal = Some(Modal::ConfigPicker(ConfigPickerModal {
                            selected: next,
                            active: picker.active,
                        }));
                    }
                    KeyCode::Char('k') | KeyCode::Up => {
                        self.modal = Some(Modal::ConfigPicker(ConfigPickerModal {
                            selected: picker.selected.saturating_sub(1),
                            active: picker.active,
                        }));
                    }
                    KeyCode::PageDown => {
                        let next = (picker.selected + 4).min(last);
                        self.modal = Some(Modal::ConfigPicker(ConfigPickerModal {
                            selected: next,
                            active: picker.active,
                        }));
                    }
                    KeyCode::PageUp => {
                        self.modal = Some(Modal::ConfigPicker(ConfigPickerModal {
                            selected: picker.selected.saturating_sub(4),
                            active: picker.active,
                        }));
                    }
                    KeyCode::Home => {
                        self.modal = Some(Modal::ConfigPicker(ConfigPickerModal {
                            selected: 0,
                            active: picker.active,
                        }));
                    }
                    KeyCode::End => {
                        self.modal = Some(Modal::ConfigPicker(ConfigPickerModal {
                            selected: last,
                            active: picker.active,
                        }));
                    }
                    KeyCode::Enter => self.activate_config_picker_item(picker.selected),
                    _ => {}
                }
            }
            Modal::Confirm(confirm) => match key.code {
                KeyCode::Esc | KeyCode::Char('n') | KeyCode::Char('N') => {
                    if let Some(text) = self.custom_redlib_return.take() {
                        self.modal = Some(Modal::Text(text));
                    } else if matches!(confirm.action, ConfirmAction::ClearFilters) {
                        self.modal = Some(Modal::Filters(FiltersModal::default()));
                    } else if matches!(confirm.action, ConfirmAction::ClearReadHistory) {
                        self.modal = Some(Modal::Settings(self.settings_modal()));
                    } else {
                        self.modal = self.bookmark_delete_return.take().map(Modal::Bookmarks);
                    }
                }
                KeyCode::Enter | KeyCode::Char('y') | KeyCode::Char('Y') => {
                    match confirm.action.clone() {
                        ConfirmAction::RemoveFavorite(name) => {
                            self.remove_favorite_now(&name);
                            self.modal = None;
                        }
                        ConfirmAction::RemoveBookmark(id) => {
                            self.remove_bookmark_by_id(&id);
                            self.modal = self.bookmark_delete_return.take().map(|mut state| {
                                let total = state.filtered(&self.library).len();
                                state.clamp(total);
                                Modal::Bookmarks(state)
                            });
                        }
                        ConfirmAction::ClearFilters => {
                            self.clear_all_filters();
                            self.modal = Some(Modal::Filters(FiltersModal::default()));
                        }
                        ConfirmAction::ClearReadHistory => {
                            let before = self.library.clone();
                            self.library.read_posts.clear();
                            self.library.read_comments.clear();
                            if !self.persist_library_or_revert(before) {
                                self.modal = None;
                                return;
                            }
                            self.notify(NoticeKind::Info, "Read history cleared.");
                            if self.library.filters.hide_read
                                && let Some(feed) = self.current_feed()
                            {
                                let id = feed.id;
                                self.request_feed_initial(id);
                            }
                            self.modal = Some(Modal::Settings(self.settings_modal()));
                        }
                        ConfirmAction::EnableCustomRedlib(url) => {
                            if self.pending_switch.is_some() {
                                self.notify(NoticeKind::Info, "A source test is already running.");
                                return;
                            }
                            let mut candidate = self.settings.clone();
                            candidate.provider.kind = crate::config::ProviderKind::Redlib;
                            candidate.provider.html.redlib_instance = url.clone();
                            candidate.provider.html.allow_network = true;
                            self.custom_redlib_return = None;
                            self.modal = None;
                            self.start_provider_switch(candidate, format!("Custom Redlib · {url}"));
                        }
                    }
                }
                _ => {}
            },
            Modal::Recovery(mut recovery) => match key.code {
                KeyCode::Esc => {
                    self.settings_cursor = 7;
                    self.modal = Some(Modal::Settings(self.settings_modal()));
                }
                KeyCode::Char('j') | KeyCode::Down => {
                    recovery.move_selection(1);
                    self.modal = Some(Modal::Recovery(recovery));
                }
                KeyCode::Char('k') | KeyCode::Up => {
                    recovery.move_selection(-1);
                    self.modal = Some(Modal::Recovery(recovery));
                }
                KeyCode::Enter => self.execute_recovery_action(recovery.selected),
                _ => {}
            },
            Modal::CommandPalette(_) => {}
        }
    }

    fn activate_sort_modal_item(&mut self, index: usize) {
        let Some(Modal::Sort(mut modal)) = self.modal.clone() else {
            return;
        };
        if index >= modal.len() {
            return;
        }
        modal.selected = index;
        match (modal.context, modal.current()) {
            (SortContext::Feed, Some(SortChoice::Feed(sort))) => self.apply_feed_sort(sort),
            (SortContext::Feed, Some(SortChoice::Range)) => {
                self.modal = Some(Modal::Range(RangeModal::current(modal.top_range)));
            }
            (SortContext::Comments, Some(SortChoice::Comment(sort))) => {
                self.apply_comment_sort(sort)
            }
            _ => self.modal = Some(Modal::Sort(modal)),
        }
    }

    fn activate_range_modal_item(&mut self, index: usize) {
        let Some(Modal::Range(mut modal)) = self.modal.clone() else {
            return;
        };
        if index >= TopRange::ALL.len() {
            return;
        }
        modal.selected = index;
        let range = modal.value();
        self.apply_top_range(range);
    }

    // ------------------------------------------------------------------
    // Layout preparation and image requests
    // ------------------------------------------------------------------

    pub fn set_size(&mut self, width: u16, height: u16) {
        let new = Rect::new(0, 0, width, height);
        if new != self.size {
            self.size = new;
            for view in &mut self.nav {
                match view {
                    View::Feed(f) => f.invalidate_heights(),
                    View::Post(p) => {
                        p.comments_dirty = true;
                        p.invalidate_body();
                    }
                    View::Gallery(_) => {}
                }
            }
            if self.focus == Focus::Sidebar && (!self.settings.general.show_sidebar || width < 76) {
                self.focus = Focus::Feed;
            }
            self.dirty = true;
        }
    }

    pub fn is_hidden(&self, post: &Post) -> bool {
        let revealed = self.revealed.contains(&post.id);
        post.is_hidden(
            self.settings.content.show_nsfw || revealed,
            !self.settings.content.hide_spoilers || revealed,
        )
    }

    pub fn prepare(&mut self) {
        if self.size.width == 0 || self.size.height == 0 {
            return;
        }
        let theme = self.theme();
        let root = layout::root(self.size);

        match self.nav.last() {
            Some(View::Feed(_)) => {
                let feed_layout = layout::feed(root.body, &self.settings, true);
                let list = layout::feed_list(feed_layout.feed).list;
                let (cards, _) = layout::cards_and_scrollbar(list);
                let card_width = cards.width.max(8);
                let compact = post_card::compact_for_viewport(list.height);
                let preview_enabled = self.settings.images.enabled
                    && self.settings.images.protocol
                        != crate::config::ImageProtocolSetting::Disabled
                    && self.settings.images.preview_in_feed;

                {
                    let App {
                        nav,
                        settings,
                        revealed,
                        images,
                        provider,
                        ..
                    } = self;
                    if let Some(View::Feed(feed)) = nav.last_mut() {
                        feed.recompute_heights(
                            card_width,
                            compact,
                            settings,
                            preview_enabled,
                            revealed,
                        );
                        feed.ensure_selected_visible(list.height);
                        feed.last_viewport = list.height;
                        let range = feed.visible_range(list.height);
                        for post in &feed.posts[range] {
                            let hidden = post.is_hidden(
                                settings.content.show_nsfw || revealed.contains(&post.id),
                                !settings.content.hide_spoilers || revealed.contains(&post.id),
                            );
                            let Some(preview) = post.preview_image() else {
                                continue;
                            };
                            if hidden || !preview_enabled {
                                continue;
                            }
                            let card = post_card::card_layout(
                                post,
                                card_width,
                                compact,
                                preview_enabled,
                                hidden,
                            );
                            if card.image_height >= 2 && card.inner_width > 0 {
                                let fetch = provider.resolve_media_url(preview);
                                images.request(
                                    preview,
                                    &fetch,
                                    card.inner_width,
                                    card.image_height,
                                );
                            }
                        }
                    }
                }
                self.request_more_if_needed();
            }
            Some(View::Post(p)) => {
                let hidden = self.is_hidden(&p.post);
                let post_id = p.id;
                let preview = p.post.preview_image().map(str::to_string);
                let has_body = !p.post.body.trim().is_empty();
                let panels = layout::post(root.body, &self.settings);
                let rects = crate::ui::screens::post::layout_for(
                    &p.post,
                    panels.main,
                    &self.settings,
                    hidden,
                );
                if let Some(view) = self.post_mut(post_id) {
                    view.last_comments_viewport = rects.comments_list.height;
                    let body_len = view.body_len();
                    view.last_body_viewport = if body_len > rects.body.height as usize {
                        rects.body.height.saturating_sub(1)
                    } else {
                        rects.body.height
                    };
                    view.clamp_body();
                    view.comments_dirty = view.comments_dirty || view.last_comment_width == 0;
                    view.rebuild_comments(rects.comments_list.width.saturating_sub(2).max(10));
                    view.ensure_comment_visible(rects.comments_list.height);
                    if !hidden && has_body {
                        view.ensure_body(rects.body.width.max(10), &theme);
                    } else if let Some((w, _)) = &view.body_cache
                        && *w != rects.body.width
                    {
                        view.invalidate_body();
                    }
                    view.clamp_body();
                }
                if let (Some(image_rect), false, Some(preview)) = (rects.image, hidden, preview) {
                    let fetch = self.provider.resolve_media_url(&preview);
                    self.images.request(
                        &preview,
                        &fetch,
                        image_rect.width.max(1),
                        image_rect.height.max(1),
                    );
                }
            }
            Some(View::Gallery(g)) => {
                let show_thumbs = g.images.len() > 1;
                let rects = layout::gallery(root.body, show_thumbs);
                let width = rects.image.width.saturating_sub(2).max(1);
                let height = rects.image.height.saturating_sub(2).max(1);
                if let Some(image) = g.current() {
                    let fetch = self.provider.resolve_media_url(&image.url);
                    self.images
                        .request_view(&image.url, &fetch, width, height, g.view);
                }
                // Warm the next full-size image at the default view so image
                // changes are instant. Zoom/pan still requests on demand.
                if g.images.len() > 1 {
                    let next = (g.index + 1) % g.images.len();
                    let image = &g.images[next];
                    let fetch = self.provider.resolve_media_url(&image.url);
                    self.images.request(&image.url, &fetch, width, height);
                }
                if let Some(thumbs) = rects.thumbs {
                    for cell in layout::gallery_thumbnails(thumbs, g.images.len(), g.index) {
                        let image = &g.images[cell.index];
                        let fetch = self.provider.resolve_media_url(&image.url);
                        self.images.request(
                            &image.url,
                            &fetch,
                            cell.image.width.max(1),
                            cell.image.height.max(1),
                        );
                    }
                }
            }
            None => {}
        }
    }

    // ------------------------------------------------------------------
    // Keyboard
    // ------------------------------------------------------------------

    pub fn handle_key(&mut self, key: KeyEvent) {
        if key.kind == KeyEventKind::Release {
            return;
        }
        if self.accounts_panel.is_some() {
            self.accounts_key(key);
            return;
        }
        if key.code == KeyCode::Char('L') && self.modal.is_none() {
            self.open_accounts_panel();
            return;
        }
        if self.context_menu.is_some() {
            self.dirty = true;
            if self.context_key(key) {
                return;
            }
        }
        self.dirty = true;

        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            self.should_quit = true;
            return;
        }
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('p') {
            if matches!(self.modal, Some(Modal::CommandPalette(_))) {
                self.modal = None;
            } else if self.modal.is_none() {
                self.open_command_palette();
            }
            return;
        }
        if self.modal.is_some() {
            self.handle_modal_key(key);
            return;
        }
        if key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
        {
            return;
        }

        if key.code == KeyCode::Char('S') {
            self.open_settings();
            return;
        }

        match self.nav.last() {
            Some(View::Feed(_)) => self.handle_feed_key(key),
            Some(View::Post(_)) => self.handle_post_key(key),
            Some(View::Gallery(_)) => self.handle_gallery_key(key),
            None => {}
        }
    }

    fn handle_feed_key(&mut self, key: KeyEvent) {
        if key.code == KeyCode::Char('q') {
            self.should_quit = true;
            return;
        }
        match key.code {
            KeyCode::Char('?') => self.open_help(),
            KeyCode::Char(':') => self.open_command_palette(),
            KeyCode::Char('j') | KeyCode::Down if self.focus == Focus::Sidebar => {
                self.move_sidebar(1)
            }
            KeyCode::Char('k') | KeyCode::Up if self.focus == Focus::Sidebar => {
                self.move_sidebar(-1)
            }
            KeyCode::Enter | KeyCode::Right if self.focus == Focus::Sidebar => {
                self.open_sidebar_selected()
            }
            KeyCode::Esc | KeyCode::Backspace if self.focus == Focus::Sidebar => {
                self.focus = Focus::Feed
            }
            KeyCode::Char(' ') | KeyCode::F(10) => self.open_context_menu_for_selection(),
            KeyCode::Char('h') => self.toggle_sidebar(),
            KeyCode::Tab => self.cycle_focus(true),
            KeyCode::BackTab => self.cycle_focus(false),
            KeyCode::Left => self.focus_left(),
            KeyCode::Right => self.open_post(),
            KeyCode::Backspace => self.back(),
            KeyCode::Char('c') => self.open_compose(),
            KeyCode::Char('P') => self.open_new_post(),
            KeyCode::Char('+') if self.provider.plain_names() => self.open_join_groups(),
            KeyCode::Char('f') => self.toggle_favorite(),
            KeyCode::Char('b') => self.toggle_bookmark_current(),
            KeyCode::Char('B') => self.open_bookmarks(),
            KeyCode::Char('m') => self.toggle_read_current(),
            KeyCode::Char('y') => self.copy_permalink(),
            KeyCode::Char('i') => self.open_info(),
            KeyCode::Char('I') => self.copy_image_url(),
            KeyCode::Char('M') => self.mute_current(FilterKind::Subreddit),
            KeyCode::Char('A') => self.mute_current(FilterKind::Author),
            KeyCode::Char('D') => self.mute_current(FilterKind::Domain),
            KeyCode::Char('u') => self.undo_last_filter(),
            KeyCode::Char('Y') => self.open_comments(),
            KeyCode::Char('G') => self.open_subreddit(),
            KeyCode::Char('T') => self.toggle_theme(),
            KeyCode::Char('s') => self.open_sort_modal(),
            KeyCode::Char('t') => self.open_range_modal(),
            KeyCode::Char('g') => self.open_goto_modal(),
            KeyCode::Char('/') => self.open_search_modal(),
            KeyCode::Char('r') => self.refresh_current(),
            KeyCode::Char('R') => self.retry_more(),
            KeyCode::Char('o') => self.open_url(),
            KeyCode::Char('v') => self.open_gallery(),
            KeyCode::Char('x') => self.reveal_current(),
            KeyCode::Esc => self.back(),
            KeyCode::Enter => self.open_post(),
            KeyCode::Char('J') if self.focus != Focus::Sidebar => {
                let viewport = self.current_feed().map(|f| f.last_viewport).unwrap_or(1);
                if let Some(feed) = self.current_feed_mut() {
                    feed.scroll_lines(1, viewport);
                }
                self.request_more_if_needed();
            }
            KeyCode::Char('K') if self.focus != Focus::Sidebar => {
                let viewport = self.current_feed().map(|f| f.last_viewport).unwrap_or(1);
                if let Some(feed) = self.current_feed_mut() {
                    feed.scroll_lines(-1, viewport);
                }
            }
            KeyCode::Char('j') | KeyCode::Down => {
                let viewport = self.current_feed().map(|f| f.last_viewport).unwrap_or(1);
                if let Some(feed) = self.current_feed_mut() {
                    feed.move_selection(1, viewport);
                }
                self.request_more_if_needed();
            }
            KeyCode::Char('k') | KeyCode::Up => {
                let viewport = self.current_feed().map(|f| f.last_viewport).unwrap_or(1);
                if let Some(feed) = self.current_feed_mut() {
                    feed.move_selection(-1, viewport);
                }
            }
            KeyCode::PageDown if self.focus != Focus::Sidebar => {
                let viewport = self.current_feed().map(|f| f.last_viewport).unwrap_or(1);
                if let Some(feed) = self.current_feed_mut() {
                    feed.page_move(true, viewport);
                }
                self.request_more_if_needed();
            }
            KeyCode::PageUp if self.focus != Focus::Sidebar => {
                let viewport = self.current_feed().map(|f| f.last_viewport).unwrap_or(1);
                if let Some(feed) = self.current_feed_mut() {
                    feed.page_move(false, viewport);
                }
            }
            KeyCode::Home if self.focus != Focus::Sidebar => {
                let viewport = self.current_feed().map(|f| f.last_viewport).unwrap_or(1);
                if let Some(feed) = self.current_feed_mut() {
                    feed.go_home(viewport);
                }
            }
            KeyCode::End if self.focus != Focus::Sidebar => {
                let viewport = self.current_feed().map(|f| f.last_viewport).unwrap_or(1);
                if let Some(feed) = self.current_feed_mut() {
                    feed.go_end(viewport);
                }
                self.request_more_if_needed();
            }
            _ => {}
        }
    }

    fn handle_post_key(&mut self, key: KeyEvent) {
        if key.code == KeyCode::Char('q') {
            self.should_quit = true;
            return;
        }
        if self.focus != Focus::PostBody && self.focus != Focus::Comments {
            self.focus = Focus::Comments;
        }
        match key.code {
            KeyCode::Char('?') => self.open_help(),
            KeyCode::Char(':') => self.open_command_palette(),
            KeyCode::Esc | KeyCode::Backspace => self.back(),
            KeyCode::Tab | KeyCode::BackTab => self.cycle_focus(true),
            KeyCode::Left if self.focus == Focus::Comments => self.comment_left(),
            KeyCode::Right if self.focus == Focus::Comments => self.comment_right(),
            KeyCode::Left => self.back(),
            KeyCode::Right => self.focus_right(),
            KeyCode::Char(' ') | KeyCode::F(10) => self.open_context_menu_for_selection(),
            KeyCode::Char('s') => self.open_sort_modal(),
            KeyCode::Char('v') | KeyCode::Enter if self.focus == Focus::PostBody => {
                self.open_gallery()
            }
            KeyCode::Enter if self.focus == Focus::Comments => self.toggle_comment(),
            KeyCode::Char('c') => self.open_compose(),
            KeyCode::Char('P') => self.open_new_post(),
            KeyCode::Char('+') if self.provider.plain_names() => self.open_join_groups(),
            KeyCode::Char('v') => self.open_gallery(),
            KeyCode::Char('o') => self.open_url(),
            KeyCode::Char('x') => self.reveal_current(),
            KeyCode::Char('r') => self.refresh_current(),
            KeyCode::Char('g') => self.open_goto_modal(),
            KeyCode::Char('/') => self.open_search_modal(),
            KeyCode::Char('f') => self.toggle_favorite(),
            KeyCode::Char('b') => self.toggle_bookmark_current(),
            KeyCode::Char('B') => self.open_bookmarks(),
            KeyCode::Char('m') => self.toggle_read_current(),
            KeyCode::Char('y') => self.copy_permalink(),
            KeyCode::Char('i') => self.open_info(),
            KeyCode::Char('I') => self.copy_image_url(),
            KeyCode::Char('M') => self.mute_current(FilterKind::Subreddit),
            KeyCode::Char('A') => self.mute_current(FilterKind::Author),
            KeyCode::Char('D') => self.mute_current(FilterKind::Domain),
            KeyCode::Char('u') => self.undo_last_filter(),
            KeyCode::Char('Y') => self.open_permalink(),
            KeyCode::Char('G') => self.open_subreddit(),
            KeyCode::Char('[') => self.comment_prev_root(),
            KeyCode::Char(']') => self.comment_next_root(),
            KeyCode::Char('p') => self.comment_parent(),
            KeyCode::Char('z') => self.comment_collapse_all(),
            KeyCode::Char('O') => self.comment_toggle_op_only(),
            KeyCode::Char('n') => self.comment_next_unread(),
            KeyCode::Char('T') => self.toggle_theme(),
            KeyCode::Char('j') | KeyCode::Down => {
                self.post_move(1);
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.post_move(-1);
            }
            KeyCode::PageDown => self.post_page(true),
            KeyCode::PageUp => self.post_page(false),
            KeyCode::Home => {
                if self.focus == Focus::Comments {
                    let vp = self
                        .current_post()
                        .map(|p| p.last_comments_viewport)
                        .unwrap_or(1);
                    if let Some(p) = self.current_post_mut() {
                        p.comment_home(vp);
                    }
                } else if let Some(p) = self.current_post_mut() {
                    p.body_offset = 0;
                }
            }
            KeyCode::End => {
                if self.focus == Focus::Comments {
                    let vp = self
                        .current_post()
                        .map(|p| p.last_comments_viewport)
                        .unwrap_or(1);
                    if let Some(p) = self.current_post_mut() {
                        p.comment_end(vp);
                    }
                } else if let Some(p) = self.current_post_mut() {
                    p.body_offset = p.body_len() as u32;
                    p.clamp_body();
                }
            }
            _ => {}
        }
    }

    fn post_move(&mut self, delta: isize) {
        if self.focus == Focus::Comments {
            let vp = self
                .current_post()
                .map(|p| p.last_comments_viewport)
                .unwrap_or(1);
            if let Some(p) = self.current_post_mut() {
                p.move_comment_selection(delta, vp);
            }
        } else {
            let step = if delta > 0 { 1 } else { -1 };
            if let Some(p) = self.current_post_mut() {
                p.scroll_body(step);
            }
        }
    }

    fn post_page(&mut self, down: bool) {
        if self.focus == Focus::Comments {
            let vp = self
                .current_post()
                .map(|p| p.last_comments_viewport)
                .unwrap_or(1);
            if let Some(p) = self.current_post_mut() {
                p.comment_page(down, vp);
            }
        } else if let Some(p) = self.current_post_mut() {
            p.body_page(down);
        }
    }

    // ------------------------------------------------------------------
    // Compose (reply / new post)
    // ------------------------------------------------------------------

    /// `c`: reply to the selected comment, comment on the open post, or (in
    /// a feed) write a new post.
    pub fn open_compose(&mut self) {
        let target = match (self.nav.last(), self.focus) {
            (Some(View::Post(view)), focus) => {
                let row = view.rows.get(view.selected).filter(|row| {
                    focus == Focus::Comments
                        && !row.is_more
                        && !row.deleted
                        && !row.removed
                        && !row.id.is_empty()
                });
                Some(match row {
                    Some(row) => (
                        view.id,
                        format!("t1_{}", row.id),
                        crate::utils::text::user(&row.author),
                        row.body_lines.first().cloned().unwrap_or_default(),
                    ),
                    None => (
                        view.id,
                        format!("t3_{}", view.post.id),
                        "the post".to_string(),
                        view.post.title.clone(),
                    ),
                })
            }
            _ => None,
        };
        let Some((view, parent, replying_to, quote)) = target else {
            self.open_new_post();
            return;
        };
        let id = parent.split_once('_').map(|(_, id)| id).unwrap_or_default();
        if id.is_empty()
            || !id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '~' | '-'))
        {
            self.notify(
                NoticeKind::Warning,
                "This source did not give that comment a Reddit id, so it cannot be replied to here.",
            );
            return;
        }
        if !self.ensure_can_write() {
            return;
        }
        let modal = match self.compose_draft.take() {
            Some(draft)
                if matches!(&draft.target,
                    compose::ComposeTarget::Comment { parent: p, .. } if *p == parent) =>
            {
                draft
            }
            other => {
                self.compose_draft = other;
                compose::ComposeModal::reply(view, parent, replying_to, quote)
            }
        };
        self.modal = Some(Modal::Compose(modal));
        self.dirty = true;
    }

    /// Write a new post, in the current subreddit when there is one.
    pub fn open_new_post(&mut self) {
        if !self.ensure_can_write() {
            return;
        }
        let subreddit = match self.nav.last() {
            Some(View::Feed(feed)) => match &feed.spec {
                FeedSpec::Subreddit(name) => Some(name.clone()),
                _ => None,
            },
            Some(View::Post(view)) => Some(view.post.subreddit.clone()),
            _ => None,
        };
        let modal = match self.compose_draft.take() {
            Some(draft) if draft.is_post() => draft,
            other => {
                self.compose_draft = other;
                compose::ComposeModal::new_post(subreddit.as_deref())
            }
        };
        self.modal = Some(Modal::Compose(modal));
        self.dirty = true;
    }

    fn ensure_can_write(&mut self) -> bool {
        if self.provider.can_write() {
            return true;
        }
        self.notify(
            NoticeKind::Warning,
            "Posting and replying need a signed-in account (Reddit, or pit.world groups). Press L to add one.",
        );
        false
    }

    /// Close the compose box, keeping unsent text as a draft.
    fn close_compose(&mut self) {
        if let Some(Modal::Compose(mut modal)) = self.modal.take()
            && modal.has_content()
        {
            modal.sending = None;
            modal.error = None;
            self.compose_draft = Some(modal);
            self.notify(NoticeKind::Info, "Draft kept. Press c to pick it up again.");
        }
        self.dirty = true;
    }

    /// A click on compose field `index` (in `fields()` order).
    fn compose_click(&mut self, index: usize) {
        let Some(Modal::Compose(modal)) = &mut self.modal else {
            return;
        };
        let Some(field) = modal.fields().get(index).copied() else {
            return;
        };
        modal.field = field;
        match field {
            compose::ComposeField::Kind => modal.link = !modal.link,
            compose::ComposeField::Send | compose::ComposeField::Cancel => self.compose_activate(),
            _ => {}
        }
        self.dirty = true;
    }

    /// Enter / Space on Send or Cancel.
    fn compose_activate(&mut self) {
        let field = match &self.modal {
            Some(Modal::Compose(modal)) => modal.field,
            _ => return,
        };
        match field {
            compose::ComposeField::Send => self.send_compose(),
            compose::ComposeField::Cancel => self.close_compose(),
            _ => {}
        }
    }

    fn compose_key(&mut self, key: KeyEvent) {
        use compose::ComposeField as F;
        self.dirty = true;
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        if ctrl && matches!(key.code, KeyCode::Char('s') | KeyCode::Enter) {
            self.send_compose();
            return;
        }
        if key.code == KeyCode::Esc {
            self.close_compose();
            return;
        }
        let mut activate = false;
        {
            let Some(Modal::Compose(modal)) = &mut self.modal else {
                return;
            };
            if modal.sending.is_some() {
                return;
            }
            modal.error = None;
            match key.code {
                KeyCode::Tab => modal.focus_next(true),
                KeyCode::BackTab => modal.focus_next(false),
                _ if modal.in_text_area() => {
                    let post = modal.is_post();
                    let body = &mut modal.body;
                    match key.code {
                        KeyCode::Char(c) if !ctrl => body.insert(c),
                        KeyCode::Enter => body.insert('\n'),
                        KeyCode::Backspace => body.backspace(),
                        KeyCode::Delete => body.delete(),
                        KeyCode::Left => body.left(),
                        KeyCode::Right => body.right(),
                        KeyCode::Home => body.home(),
                        KeyCode::End => body.end(),
                        // A reply has nothing above the editor.
                        KeyCode::Up if body.on_first_line() && post => modal.focus_next(false),
                        KeyCode::Up => body.up(),
                        KeyCode::Down if body.on_last_line() => modal.focus_next(true),
                        KeyCode::Down => body.down(),
                        _ => {}
                    }
                }
                _ => match modal.field {
                    F::Subreddit | F::Title | F::Body => {
                        let first = modal.field == F::Subreddit;
                        if let Some(line) = modal.line_mut() {
                            match key.code {
                                KeyCode::Char(c) if !ctrl => line.insert(c),
                                KeyCode::Backspace => line.backspace(),
                                KeyCode::Delete => line.delete(),
                                KeyCode::Left => line.left(),
                                KeyCode::Right => line.right(),
                                KeyCode::Home => line.home(),
                                KeyCode::End => line.end(),
                                KeyCode::Up if !first => modal.focus_next(false),
                                KeyCode::Down | KeyCode::Enter => modal.focus_next(true),
                                _ => {}
                            }
                        }
                    }
                    F::Kind => match key.code {
                        KeyCode::Left | KeyCode::Right | KeyCode::Char(' ') => {
                            modal.link = !modal.link
                        }
                        KeyCode::Up => modal.focus_next(false),
                        KeyCode::Down | KeyCode::Enter => modal.focus_next(true),
                        _ => {}
                    },
                    F::Send | F::Cancel => match key.code {
                        KeyCode::Left | KeyCode::Right => {
                            modal.field = if modal.field == F::Send {
                                F::Cancel
                            } else {
                                F::Send
                            }
                        }
                        KeyCode::Up => modal.field = F::Body,
                        KeyCode::Enter | KeyCode::Char(' ') => activate = true,
                        _ => {}
                    },
                },
            }
        }
        if activate {
            self.compose_activate();
        }
    }

    fn send_compose(&mut self) {
        let Some(Modal::Compose(modal)) = &self.modal else {
            return;
        };
        if modal.sending.is_some() {
            return;
        }
        let provider = self.provider.clone();
        let tx = self.tx.clone();
        if modal.is_post() {
            let post = match modal.new_post_request() {
                Ok(post) => post,
                Err((field, message)) => return self.compose_error(field, message),
            };
            let request = self.begin_request();
            if let Some(Modal::Compose(modal)) = &mut self.modal {
                modal.sending = Some(request);
            }
            spawn_guarded(async move {
                let result = provider.submit_post(&post).await;
                let _ = tx.send(AppEvent::PostSubmitted {
                    request,
                    subreddit: post.subreddit.clone(),
                    result,
                });
            });
        } else {
            let compose::ComposeTarget::Comment { view, .. } = modal.target else {
                return;
            };
            let (parent, text) = match modal.comment_request() {
                Ok(request) => request,
                Err((field, message)) => return self.compose_error(field, message),
            };
            let request = self.begin_request();
            if let Some(Modal::Compose(modal)) = &mut self.modal {
                modal.sending = Some(request);
            }
            spawn_guarded(async move {
                let result = provider.submit_comment(&parent, &text).await;
                let _ = tx.send(AppEvent::CommentSubmitted {
                    view,
                    request,
                    parent,
                    result,
                });
            });
        }
        self.dirty = true;
    }

    fn compose_error(&mut self, field: compose::ComposeField, message: String) {
        if let Some(Modal::Compose(modal)) = &mut self.modal {
            modal.field = field;
            modal.error = Some(message);
            modal.sending = None;
        }
        self.dirty = true;
    }

    /// Whether the open compose box is waiting on `request`.
    fn compose_waiting_on(&self, request: u64) -> bool {
        matches!(&self.modal, Some(Modal::Compose(m)) if m.sending == Some(request))
    }

    fn handle_comment_submitted(
        &mut self,
        view: ViewId,
        request: u64,
        parent: String,
        result: Result<Comment, ProviderError>,
    ) {
        let waiting = self.compose_waiting_on(request);
        match result {
            Ok(mut reply) => {
                if waiting {
                    self.modal = None;
                }
                self.compose_draft = None;
                let demo = self.provider.is_demo();
                if reply.author.trim().is_empty() {
                    reply.author = self
                        .account_label
                        .as_deref()
                        .and_then(|l| l.split(" · ").next())
                        .map(|who| who.trim_start_matches("u/").to_string())
                        .unwrap_or_else(|| "you".into());
                }
                if reply.created_utc == 0 {
                    reply.created_utc = chrono::Utc::now().timestamp();
                }
                if let Some(post) = self.post_mut(view) {
                    let width = post.last_comment_width.max(40);
                    post.insert_reply(&parent, reply, width);
                }
                self.notify(
                    NoticeKind::Success,
                    if demo {
                        "Reply posted (demo: nothing was sent to Reddit)."
                    } else {
                        "Reply posted."
                    },
                );
            }
            Err(error) => {
                let message = error.to_string();
                if waiting {
                    self.compose_error(compose::ComposeField::Body, message);
                } else {
                    self.notify(NoticeKind::Error, format!("Reply failed: {message}"));
                }
            }
        }
        self.dirty = true;
    }

    fn handle_post_submitted(
        &mut self,
        request: u64,
        subreddit: String,
        result: Result<crate::providers::SubmittedPost, ProviderError>,
    ) {
        let waiting = self.compose_waiting_on(request);
        match result {
            Ok(post) => {
                if waiting {
                    self.modal = None;
                }
                self.compose_draft = None;
                if self.provider.is_demo() {
                    self.notify(
                        NoticeKind::Success,
                        format!("Posted to r/{subreddit} (demo: nothing was sent to Reddit)."),
                    );
                } else {
                    self.notify(
                        NoticeKind::Success,
                        format!("Posted to r/{subreddit}: {}", post.url),
                    );
                    self.open_feed(FeedSpec::Subreddit(subreddit), Some(FeedSort::New), true);
                }
            }
            Err(error) => {
                let message = error.to_string();
                if waiting {
                    self.compose_error(compose::ComposeField::Send, message);
                } else {
                    self.notify(NoticeKind::Error, format!("Post failed: {message}"));
                }
            }
        }
        self.dirty = true;
    }

    /// `←` in the comment tree: collapse an open thread, else climb to the
    /// parent, else (a top-level comment) move focus up to the post body.
    fn comment_left(&mut self) {
        let Some(row) = self
            .current_post()
            .and_then(|p| p.rows.get(p.selected))
            .cloned()
        else {
            self.focus_left();
            return;
        };
        if row.has_children && !row.collapsed && !row.is_more {
            self.toggle_comment();
            return;
        }
        let viewport = self.comment_viewport();
        let moved = self
            .current_post_mut()
            .is_some_and(|post| post.jump_to_parent(viewport));
        if !moved {
            self.focus_left();
        }
    }

    /// `→` in the comment tree: expand a collapsed thread or load a
    /// "more replies" row; on an open comment, step to its first reply.
    fn comment_right(&mut self) {
        let Some(row) = self
            .current_post()
            .and_then(|p| p.rows.get(p.selected))
            .cloned()
        else {
            return;
        };
        if row.collapsed || row.is_more {
            self.toggle_comment();
        } else if row.has_children {
            self.post_move(1);
        }
    }

    fn toggle_comment(&mut self) {
        let Some(post) = self.current_post() else {
            return;
        };
        let post_id = post.id;
        let width = post.last_comment_width.max(40);
        let outcome = match self.post_mut(post_id) {
            Some(post) => post.toggle_selected(width),
            None => return,
        };
        match outcome {
            ToggleOutcome::Nothing => {
                let is_more = self
                    .current_post()
                    .and_then(|p| p.rows.get(p.selected))
                    .is_some_and(|r| r.is_more);
                if is_more {
                    self.notify(NoticeKind::Info, "No further comment IDs were provided.");
                }
            }
            ToggleOutcome::Toggled => {}
            ToggleOutcome::LoadMore { id, children } => {
                self.request_more_comments(post_id, id, children);
            }
        }
    }

    fn comment_viewport(&self) -> u16 {
        self.current_post()
            .map(|post| post.last_comments_viewport.max(1))
            .unwrap_or(1)
    }

    fn focus_comments(&mut self) {
        if self.focus == Focus::PostBody {
            self.focus = Focus::Comments;
        }
    }

    fn comment_next_root(&mut self) {
        self.focus_comments();
        let viewport = self.comment_viewport();
        let moved = self
            .current_post_mut()
            .is_some_and(|post| post.next_root(viewport));
        if !moved {
            self.notify(NoticeKind::Info, "No next top-level comment.");
        }
    }

    fn comment_prev_root(&mut self) {
        self.focus_comments();
        let viewport = self.comment_viewport();
        let moved = self
            .current_post_mut()
            .is_some_and(|post| post.prev_root(viewport));
        if !moved {
            self.notify(NoticeKind::Info, "No previous top-level comment.");
        }
    }

    fn comment_parent(&mut self) {
        self.focus_comments();
        let viewport = self.comment_viewport();
        let moved = self
            .current_post_mut()
            .is_some_and(|post| post.jump_to_parent(viewport));
        if !moved {
            self.notify(NoticeKind::Info, "This comment has no parent.");
        }
    }

    fn comment_collapse_all(&mut self) {
        self.focus_comments();
        let Some(post) = self.current_post() else {
            return;
        };
        let post_id = post.id;
        let width = post.last_comment_width.max(40);
        if !post.has_threads() {
            self.notify(NoticeKind::Info, "Nothing to collapse.");
            return;
        }
        let collapsed = self
            .post_mut(post_id)
            .is_some_and(|post| post.toggle_collapse_all(width));
        if collapsed {
            self.notify(NoticeKind::Info, "Collapsed all comment threads.");
        } else {
            self.notify(NoticeKind::Info, "Expanded all comment threads.");
        }
    }

    fn comment_toggle_op_only(&mut self) {
        self.focus_comments();
        let Some(post) = self.current_post() else {
            return;
        };
        let post_id = post.id;
        let width = post.last_comment_width.max(40);
        let author = post.post.author.clone();
        let op_only = self
            .post_mut(post_id)
            .is_some_and(|post| post.toggle_op_only(width));
        if op_only {
            self.notify(
                NoticeKind::Info,
                format!("Showing only comments by u/{author}."),
            );
        } else {
            self.notify(NoticeKind::Info, "Showing all comments.");
        }
    }

    fn comment_next_unread(&mut self) {
        self.focus_comments();
        let Some(post) = self.current_post() else {
            return;
        };
        let viewport = post.last_comments_viewport.max(1);
        let current_id = post.selected_comment_id().map(str::to_string);
        let next = {
            let App { library, nav, .. } = self;
            if let Some(View::Post(post)) = nav.last_mut() {
                post.next_unread_comment(&library.read_comments, viewport)
            } else {
                None
            }
        };
        let mut changed = false;
        if let Some(id) = current_id {
            changed |= self.library.mark_comment_read(&id);
        }
        match next {
            Some(id) => {
                changed |= self.library.mark_comment_read(&id);
                if changed {
                    self.save_library();
                }
                self.notify(NoticeKind::Info, "Jumped to the next unread comment.");
            }
            None => {
                if changed {
                    self.save_library();
                }
                self.notify(NoticeKind::Info, "No unread comments below this one.");
            }
        }
    }

    /// Absolute permalink for the selected comment, or the post when the body
    /// or the feed is focused.
    fn current_permalink(&self) -> Option<(String, &'static str)> {
        if let Some(View::Post(post)) = self.nav.last() {
            if self.focus == Focus::Comments
                && let Some(comment_id) = post.selected_comment_id()
                && let Some(url) = post.post.comment_url(comment_id)
            {
                return Some((url, "Comment permalink"));
            }
            return post.post.reddit_url().map(|url| (url, "Post permalink"));
        }
        let post = match self.nav.last() {
            Some(View::Feed(feed)) => feed.selected_post(),
            Some(View::Gallery(gallery)) => Some(&gallery.post),
            _ => None,
        }?;
        post.reddit_url().map(|url| (url, "Post permalink"))
    }

    fn copy_permalink(&mut self) {
        let Some((url, label)) = self.current_permalink() else {
            self.notify(NoticeKind::Info, "This item has no permalink.");
            return;
        };
        match crate::utils::clipboard::copy(&url) {
            Ok(()) => self.notify(NoticeKind::Success, format!("{label} copied to clipboard.")),
            Err(error) => self.notify(NoticeKind::Error, error),
        }
    }

    fn open_permalink(&mut self) {
        let Some((url, label)) = self.current_permalink() else {
            self.notify(NoticeKind::Info, "This item has no permalink.");
            return;
        };
        match browser::open_url(&url) {
            Ok(()) => self.notify(
                NoticeKind::Success,
                format!("Opened {label} in your browser."),
            ),
            Err(error) => self.notify(NoticeKind::Error, error),
        }
    }

    /// Comments-thread URL for the current post. This is the post permalink on
    /// Reddit (the page that contains the comments).
    pub fn comments_url(&self) -> Option<String> {
        self.action_post().and_then(Post::reddit_url)
    }

    /// Browser URL for the active/selected subreddit, validated before use.
    pub fn subreddit_url(&self) -> Option<String> {
        let name = self.current_subreddit_name()?;
        let name = normalize_subreddit(&name)?;
        Some(format!("https://www.reddit.com/r/{name}"))
    }

    /// External URL of the current gallery image, or the selected/open post's
    /// preview image when not in the gallery viewer.
    pub fn current_image_url(&self) -> Option<String> {
        match self.nav.last() {
            Some(View::Gallery(gallery)) => gallery.current().map(|item| item.url.clone()),
            Some(View::Post(post)) => post.post.preview_image().map(str::to_string),
            Some(View::Feed(feed)) => feed
                .selected_post()
                .and_then(Post::preview_image)
                .map(str::to_string),
            None => None,
        }
    }

    fn copy_image_url(&mut self) {
        let Some(url) = self.current_image_url() else {
            self.notify(NoticeKind::Info, "This item has no image URL.");
            return;
        };
        if url.starts_with("demo://") {
            self.notify(
                NoticeKind::Info,
                "Demo images are local fixtures; there is no external image URL.",
            );
            return;
        }
        match crate::utils::clipboard::copy(&url) {
            Ok(()) => self.notify(NoticeKind::Success, "Image URL copied to clipboard."),
            Err(error) => self.notify(NoticeKind::Error, error),
        }
    }

    fn open_comments(&mut self) {
        let Some(url) = self.comments_url() else {
            self.notify(NoticeKind::Info, "This item has no comments page.");
            return;
        };
        match browser::open_url(&url) {
            Ok(()) => self.notify(NoticeKind::Success, "Opened comments in your browser."),
            Err(error) => self.notify(NoticeKind::Error, error),
        }
    }

    fn open_subreddit(&mut self) {
        let Some(url) = self.subreddit_url() else {
            self.notify(
                NoticeKind::Info,
                "Open a subreddit or select a sidebar entry first.",
            );
            return;
        };
        let label = self
            .current_subreddit_name()
            .map(|name| crate::utils::text::community(&name))
            .unwrap_or_else(|| "subreddit".into());
        match browser::open_url(&url) {
            Ok(()) => self.notify(
                NoticeKind::Success,
                format!("Opened {label} in your browser."),
            ),
            Err(error) => self.notify(NoticeKind::Error, error),
        }
    }

    fn gallery_step(&mut self, forward: bool) {
        if let Some(gallery) = self.current_gallery_mut() {
            if forward {
                gallery.next();
            } else {
                gallery.prev();
            }
            // A full viewport clear also removes sixel/iTerm2 residues in
            // terminals where overwriting cells is not enough.
            self.force_clear = true;
            self.dirty = true;
        }
    }

    fn gallery_select(&mut self, index: usize) {
        if let Some(gallery) = self.current_gallery_mut() {
            gallery.select(index);
            self.force_clear = true;
            self.dirty = true;
        }
    }

    fn gallery_zoom(&mut self, direction: i8) {
        if let Some(gallery) = self.current_gallery_mut() {
            if direction > 0 {
                gallery.zoom_in();
            } else {
                gallery.zoom_out();
            }
            self.force_clear = true;
            self.dirty = true;
        }
    }

    fn gallery_reset_zoom(&mut self) {
        if let Some(gallery) = self.current_gallery_mut() {
            gallery.reset_view();
            self.force_clear = true;
            self.dirty = true;
        }
    }

    fn gallery_pan(&mut self, dx: i16, dy: i16) {
        if let Some(gallery) = self.current_gallery_mut() {
            gallery.pan(dx, dy);
            self.force_clear = true;
            self.dirty = true;
        }
    }

    fn handle_gallery_key(&mut self, key: KeyEvent) {
        if key.code == KeyCode::Char('q') {
            self.should_quit = true;
            return;
        }
        if key.modifiers.contains(KeyModifiers::SHIFT) {
            match key.code {
                KeyCode::Left => {
                    self.gallery_pan(-10, 0);
                    return;
                }
                KeyCode::Right => {
                    self.gallery_pan(10, 0);
                    return;
                }
                KeyCode::Up => {
                    self.gallery_pan(0, -10);
                    return;
                }
                KeyCode::Down => {
                    self.gallery_pan(0, 10);
                    return;
                }
                _ => {}
            }
        }
        match key.code {
            KeyCode::Esc | KeyCode::Backspace | KeyCode::Up => self.back(),
            KeyCode::Char('?') => self.open_help(),
            KeyCode::Char(':') => self.open_command_palette(),
            KeyCode::Left | KeyCode::Char('h') => self.gallery_step(false),
            KeyCode::Right | KeyCode::Char('l') => self.gallery_step(true),
            KeyCode::PageUp => self.gallery_step(false),
            KeyCode::PageDown => self.gallery_step(true),
            KeyCode::Home => self.gallery_select(0),
            KeyCode::End => {
                if let Some(gallery) = self.current_gallery() {
                    self.gallery_select(gallery.images.len().saturating_sub(1));
                }
            }
            KeyCode::Char('+') | KeyCode::Char('=') => self.gallery_zoom(1),
            KeyCode::Char('-') | KeyCode::Char('_') => self.gallery_zoom(-1),
            KeyCode::Char('0') => self.gallery_reset_zoom(),
            KeyCode::Char('o') => self.open_url(),
            KeyCode::Char('y') | KeyCode::Char('I') => self.copy_image_url(),
            KeyCode::Char('i') => self.open_info(),
            KeyCode::Char('Y') => self.open_comments(),
            KeyCode::Char('G') => self.open_subreddit(),
            KeyCode::Char('b') => self.toggle_bookmark_current(),
            KeyCode::Char('B') => self.open_bookmarks(),
            KeyCode::Char('r') => self.refresh_current(),
            KeyCode::Char('T') => self.toggle_theme(),
            _ => {}
        }
    }

    /// Move focus to the pane on the left: feed → sidebar, comments → post.
    fn focus_left(&mut self) {
        match self.nav.last() {
            Some(View::Feed(_)) => {
                if self.focus == Focus::Feed {
                    if self.size.width < 76 {
                        self.notify(
                            NoticeKind::Info,
                            "The sidebar needs at least 76 columns; widen the terminal to use it.",
                        );
                        return;
                    }
                    if !self.settings.general.show_sidebar {
                        self.settings.general.show_sidebar = true;
                        self.persist();
                    }
                    self.focus = Focus::Sidebar;
                    self.clamp_sidebar();
                    self.dirty = true;
                }
            }
            Some(View::Post(_)) if self.focus == Focus::Comments => {
                self.focus = Focus::PostBody;
                self.dirty = true;
            }
            _ => {}
        }
    }

    /// Move focus to the pane on the right: sidebar → feed, post → comments.
    fn focus_right(&mut self) {
        match self.nav.last() {
            Some(View::Feed(_)) => {
                if self.focus == Focus::Sidebar {
                    self.focus = Focus::Feed;
                    self.dirty = true;
                }
            }
            Some(View::Post(_)) if self.focus == Focus::PostBody => {
                self.focus = Focus::Comments;
                self.dirty = true;
            }
            _ => {}
        }
    }

    fn cycle_focus(&mut self, _forward: bool) {
        match self.nav.last() {
            Some(View::Feed(_)) => {
                let sidebar_visible = self.settings.general.show_sidebar && self.size.width >= 76;
                self.focus = if self.focus == Focus::Feed && sidebar_visible {
                    Focus::Sidebar
                } else {
                    Focus::Feed
                };
            }
            Some(View::Post(_)) => {
                self.focus = if self.focus == Focus::Comments {
                    Focus::PostBody
                } else {
                    Focus::Comments
                };
            }
            _ => {}
        }
    }

    // ------------------------------------------------------------------
    // Sidebar
    // ------------------------------------------------------------------

    pub fn sidebar_entries(&self) -> Vec<SidebarEntry> {
        sidebar::entries(
            &self.settings,
            self.provider.capabilities(),
            &self.sidebar.subscriptions,
        )
    }

    pub fn sidebar_selected_entry(&self) -> Option<SidebarEntry> {
        self.sidebar_entries().get(self.sidebar.selected).cloned()
    }

    pub fn move_sidebar(&mut self, delta: isize) {
        let total = self.sidebar_entries().len();
        if total == 0 {
            self.sidebar.selected = 0;
            return;
        }
        let max = total - 1;
        self.sidebar.selected = if delta < 0 {
            self.sidebar.selected.saturating_sub(delta.unsigned_abs())
        } else {
            (self.sidebar.selected + delta as usize).min(max)
        };
    }

    pub fn open_sidebar_selected(&mut self) {
        if let Some(entry) = self.sidebar_selected_entry() {
            self.open_feed(entry.spec, None, true);
        }
    }

    pub fn clamp_sidebar(&mut self) {
        let total = self.sidebar_entries().len();
        self.sidebar.selected = sidebar::clamp_selection(self.sidebar.selected, total);
    }

    // ------------------------------------------------------------------
    // Mouse
    // ------------------------------------------------------------------

    // ------------------------------------------------------------------
    // Accounts
    // ------------------------------------------------------------------

    /// The shared account store, loaded on first use.
    pub fn account_store(&mut self) -> &mut crate::accounts::AccountStore {
        if self.accounts.is_none() {
            let store = crate::accounts::AccountStore::load_default().unwrap_or_else(|error| {
                tracing::warn!(error = %error, "could not load accounts; starting empty");
                crate::accounts::AccountStore::load(&crate::accounts::AccountStore::default_path())
                    .unwrap_or_else(|_| {
                        crate::accounts::AccountStore::load(
                            &std::env::temp_dir().join("reddttytui-accounts.toml"),
                        )
                        .expect("an empty account store")
                    })
            });
            self.accounts = Some(store);
        }
        self.accounts.as_mut().expect("store just loaded")
    }

    pub fn open_accounts_panel(&mut self) {
        self.context_menu = None;
        self.modal = None;
        let active = self.account_store().active_id().map(str::to_string);
        let index = active
            .and_then(|id| self.account_store().list().iter().position(|a| a.id == id))
            .unwrap_or(0);
        self.accounts_panel = Some(accounts_panel::AccountsPanel {
            selected: index,
            ..Default::default()
        });
        self.dirty = true;
    }

    fn accounts_len(&mut self) -> usize {
        self.account_store().list().len()
    }

    /// Keys while the Accounts panel is open. Always consumed.
    fn accounts_key(&mut self, key: KeyEvent) {
        let count = self.accounts_len();
        let Some(panel) = &mut self.accounts_panel else {
            return;
        };
        self.dirty = true;
        if panel.takes_text() {
            match key.code {
                KeyCode::Esc => {
                    let back = if matches!(panel.mode, accounts_panel::PanelMode::OAuthWaiting(_)) {
                        accounts_panel::PanelMode::OAuthClient
                    } else {
                        accounts_panel::PanelMode::Add
                    };
                    panel.go(back);
                }
                KeyCode::Enter => self.submit_accounts_panel(),
                KeyCode::Backspace => panel.backspace(),
                KeyCode::Tab | KeyCode::BackTab
                    if matches!(panel.mode, accounts_panel::PanelMode::OAuthClient) =>
                {
                    panel.on_secret = !panel.on_secret;
                }
                KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    panel.field_mut().clear();
                }
                KeyCode::Char(ch) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                    panel.type_char(ch);
                }
                _ => {}
            }
            return;
        }
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => {
                if matches!(panel.mode, accounts_panel::PanelMode::Add) && count > 0 {
                    panel.go(accounts_panel::PanelMode::List);
                } else {
                    self.accounts_panel = None;
                }
            }
            KeyCode::Up | KeyCode::Char('k') => panel.move_by(-1, count),
            KeyCode::Down | KeyCode::Char('j') => panel.move_by(1, count),
            KeyCode::Char('a') | KeyCode::Char('+') => panel.go(accounts_panel::PanelMode::Add),
            KeyCode::Char('d') | KeyCode::Delete
                if matches!(panel.mode, accounts_panel::PanelMode::List) =>
            {
                let index = panel.selected;
                self.remove_account_at(index);
            }
            KeyCode::Enter | KeyCode::Char(' ') => {
                let index = panel.selected;
                self.activate_accounts_row(index);
            }
            _ => {}
        }
    }

    /// Mouse while the panel is open. Returns true when consumed.
    fn accounts_mouse(&mut self, mouse: &MouseEvent) -> bool {
        if self.accounts_panel.is_none() {
            return false;
        }
        let target = self.hit_map.hit_at(mouse.column, mouse.row).cloned();
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                self.dirty = true;
                match target {
                    Some(HitTarget::PanelRow(index)) => {
                        if let Some(panel) = &mut self.accounts_panel {
                            panel.selected = index;
                        }
                        self.activate_accounts_row(index);
                    }
                    Some(HitTarget::PanelRemove(index)) => self.remove_account_at(index),
                    Some(HitTarget::Key(key)) => self.accounts_key(key),
                    Some(HitTarget::ModalBody) => {}
                    _ => self.accounts_panel = None,
                }
            }
            MouseEventKind::Moved => {
                if let (Some(HitTarget::PanelRow(index)), Some(panel)) =
                    (&target, &mut self.accounts_panel)
                    && panel.selected != *index
                {
                    panel.selected = *index;
                    self.dirty = true;
                }
            }
            MouseEventKind::ScrollDown | MouseEventKind::ScrollUp => {
                let count = self.accounts_len();
                if let Some(panel) = &mut self.accounts_panel {
                    panel.move_by(
                        if mouse.kind == MouseEventKind::ScrollDown {
                            1
                        } else {
                            -1
                        },
                        count,
                    );
                }
                self.dirty = true;
            }
            _ => {}
        }
        true
    }

    fn activate_accounts_row(&mut self, index: usize) {
        let count = self.accounts_len();
        let Some(panel) = &mut self.accounts_panel else {
            return;
        };
        match panel.mode {
            accounts_panel::PanelMode::List => {
                if index >= count {
                    panel.go(accounts_panel::PanelMode::Add);
                    return;
                }
                let id = self.account_store().list()[index].id.clone();
                self.switch_account(&id);
            }
            accounts_panel::PanelMode::Add => match index {
                0 => panel.go(accounts_panel::PanelMode::Cookie),
                1 => panel.go(accounts_panel::PanelMode::OAuthClient),
                2 => panel.go(accounts_panel::PanelMode::Redlib),
                3 => self.start_pit_login(),
                _ => self.add_account(crate::accounts::Account::demo()),
            },
            _ => {}
        }
    }

    /// "Join groups": suggestions now, matches as you type.
    pub fn open_join_groups(&mut self) {
        self.modal = Some(Modal::JoinGroups(join::JoinGroupsModal::default()));
        self.discover_groups();
        self.dirty = true;
    }

    fn discover_groups(&mut self) {
        let request = self.begin_request();
        let query = match &mut self.modal {
            Some(Modal::JoinGroups(modal)) => {
                modal.loading = Some(request);
                modal.query.value.clone()
            }
            _ => return,
        };
        let provider = self.provider.clone();
        let tx = self.tx.clone();
        spawn_guarded(async move {
            let result = provider.discover_groups(&query, 10).await;
            let _ = tx.send(AppEvent::GroupsDiscovered { request, result });
        });
    }

    fn join_key(&mut self, key: KeyEvent) {
        self.dirty = true;
        let Some(Modal::JoinGroups(modal)) = &mut self.modal else {
            return;
        };
        let mut changed = false;
        match key.code {
            KeyCode::Esc => {
                self.modal = None;
                return;
            }
            KeyCode::Up => modal.move_by(-1),
            KeyCode::Down | KeyCode::Tab => modal.move_by(1),
            KeyCode::BackTab => modal.move_by(-1),
            KeyCode::Enter => {
                self.join_selected();
                return;
            }
            KeyCode::Right if modal.query.cursor >= modal.query.value.chars().count() => {
                if let Some(group) = modal.current().cloned() {
                    self.modal = None;
                    self.open_feed(FeedSpec::Subreddit(group.name), None, true);
                }
                return;
            }
            KeyCode::Right => modal.query.right(),
            KeyCode::Left => modal.query.left(),
            KeyCode::Home => modal.query.home(),
            KeyCode::End => modal.query.end(),
            KeyCode::Backspace => {
                modal.query.backspace();
                changed = true;
            }
            KeyCode::Delete => {
                modal.query.delete();
                changed = true;
            }
            KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                modal.query = Default::default();
                changed = true;
            }
            KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                modal.query.insert(c);
                changed = true;
            }
            _ => {}
        }
        if changed {
            modal.selected = 0;
            self.discover_groups();
        }
    }

    /// Enter on a group: join or leave it on the server when signed in; a
    /// whole hierarchy (or no account) is a local favorite instead.
    fn join_selected(&mut self) {
        let Some(Modal::JoinGroups(modal)) = &self.modal else {
            return;
        };
        let Some(group) = modal.current().cloned() else {
            return;
        };
        if group.kind == "group" && self.provider.can_write() {
            let on = !group.joined;
            let provider = self.provider.clone();
            let tx = self.tx.clone();
            let name = group.name.clone();
            spawn_guarded(async move {
                let result = provider.join_group(&name, on).await;
                let _ = tx.send(AppEvent::GroupJoined { name, on, result });
            });
            return;
        }
        let before = self.settings.clone();
        let added = self.settings.toggle_favorite(&group.name);
        if !self.persist() {
            self.settings = before;
            return;
        }
        self.clamp_sidebar();
        self.notify(
            NoticeKind::Success,
            if added {
                format!("{} joined (favorites).", group.name)
            } else {
                format!("{} removed from favorites.", group.name)
            },
        );
        self.dirty = true;
    }

    fn on_group_joined(&mut self, name: String, on: bool, result: Result<(), ProviderError>) {
        match result {
            Ok(()) => {
                if let Some(Modal::JoinGroups(modal)) = &mut self.modal {
                    for group in modal.results.iter_mut().filter(|g| g.name == name) {
                        group.joined = on;
                    }
                }
                self.notify(
                    NoticeKind::Success,
                    if on {
                        format!("Joined {name}.")
                    } else {
                        format!("Left {name}.")
                    },
                );
                self.request_subscriptions();
            }
            Err(error) => self.notify(NoticeKind::Error, format!("Could not join {name}: {error}")),
        }
        self.dirty = true;
    }

    /// The sidebar's "pit.world groups": use the saved groups account, or
    /// make a read-only one (sign in later from L to post).
    pub fn switch_to_groups(&mut self) {
        let existing = self
            .account_store()
            .list()
            .iter()
            .find(|a| matches!(a.kind, crate::accounts::AccountKind::PitNews { .. }))
            .map(|a| a.id.clone());
        match existing {
            Some(id) => self.switch_account(&id),
            None => self.add_account(crate::accounts::pit_login::anonymous()),
        }
    }

    /// The sidebar's "Reddit": back to the first Reddit account.
    pub fn switch_to_reddit(&mut self) {
        let id = self
            .account_store()
            .list()
            .iter()
            .find(|a| !matches!(a.kind, crate::accounts::AccountKind::PitNews { .. }))
            .map(|a| a.id.clone());
        match id {
            Some(id) => self.switch_account(&id),
            None => self.notify(
                NoticeKind::Info,
                "No Reddit account saved yet. Press L to add one.",
            ),
        }
    }

    /// Make `id` the active account and reload everything on it.
    pub fn switch_account(&mut self, id: &str) {
        let store = self.account_store();
        if let Err(error) = store.set_active(id).and_then(|_| store.save()) {
            self.notify(
                NoticeKind::Error,
                format!("Could not switch account: {error}"),
            );
            return;
        }
        self.accounts_panel = None;
        self.install_active_account();
    }

    fn install_active_account(&mut self) {
        let account = self.account_store().active().cloned();
        self.account_label = account.as_ref().map(crate::accounts::Account::display);
        let setup = crate::accounts::build_provider_for(account.as_ref(), &self.settings, false);
        self.reload_provider_with(setup);
        if let Some(label) = &self.account_label {
            let label = label.clone();
            self.notify(NoticeKind::Success, format!("Signed in as {label}."));
        }
    }

    fn remove_account_at(&mut self, index: usize) {
        let Some(account) = self.account_store().list().get(index).cloned() else {
            return;
        };
        let was_active = self.account_store().active_id() == Some(account.id.as_str());
        let store = self.account_store();
        if let Err(error) = store.remove(&account.id).and_then(|_| store.save()) {
            self.notify(
                NoticeKind::Error,
                format!("Could not remove account: {error}"),
            );
            return;
        }
        let left = self.accounts_len();
        if let Some(panel) = &mut self.accounts_panel {
            panel.selected = panel.selected.min(left);
        }
        self.notify(NoticeKind::Info, format!("Removed {}.", account.display()));
        if was_active {
            self.install_active_account();
            self.accounts_panel = Some(accounts_panel::AccountsPanel::default());
        }
    }

    fn add_account(&mut self, account: crate::accounts::Account) {
        let id = account.id.clone();
        self.account_store().upsert(account);
        self.switch_account(&id);
    }

    /// Enter in a text step: start the login for what was typed.
    fn submit_accounts_panel(&mut self) {
        let Some(panel) = &mut self.accounts_panel else {
            return;
        };
        if panel.busy {
            return;
        }
        let input = panel.input.trim().to_string();
        match panel.mode.clone() {
            accounts_panel::PanelMode::Cookie => {
                if input.is_empty() {
                    panel.error = Some("Paste your reddit_session cookie first.".into());
                    return;
                }
                panel.busy = true;
                let settings = self.settings.clone();
                let tx = self.tx.clone();
                tokio::spawn(async move {
                    let result = crate::accounts::login::session_login(&input, &settings)
                        .await
                        .map_err(|e| format!("{e:#}"));
                    let _ = tx.send(AppEvent::AccountLoggedIn { result });
                });
            }
            accounts_panel::PanelMode::OAuthClient => {
                if input.is_empty() {
                    panel.error = Some("Enter your approved app's client id.".into());
                    return;
                }
                let secret = panel.secret.trim().to_string();
                let login = crate::accounts::login::oauth_begin(
                    &input,
                    (!secret.is_empty()).then_some(secret.as_str()),
                    None,
                );
                let url = login.authorize_url.clone();
                panel.go(accounts_panel::PanelMode::OAuthWaiting(Box::new(
                    login.clone(),
                )));
                panel.busy = true;
                if let Err(error) = crate::utils::browser::open_url(&url) {
                    tracing::info!(error = %error, "could not open a browser; showing the URL");
                }
                let settings = self.settings.clone();
                let tx = self.tx.clone();
                tokio::spawn(async move {
                    let result = async {
                        let code = crate::accounts::login::oauth_wait_localhost(
                            &login,
                            Duration::from_secs(300),
                        )
                        .await?;
                        crate::accounts::login::oauth_finish(&login, &code, &settings).await
                    }
                    .await
                    .map_err(|e| format!("{e:#}"));
                    let _ = tx.send(AppEvent::AccountLoggedIn { result });
                });
            }
            accounts_panel::PanelMode::OAuthWaiting(login) => {
                // Over SSH the browser cannot reach our localhost: the user
                // pastes the URL it landed on (or just the code).
                if input.is_empty() {
                    return;
                }
                let settings = self.settings.clone();
                let tx = self.tx.clone();
                tokio::spawn(async move {
                    let result = crate::accounts::login::oauth_finish(&login, &input, &settings)
                        .await
                        .map_err(|e| format!("{e:#}"));
                    let _ = tx.send(AppEvent::AccountLoggedIn { result });
                });
            }
            accounts_panel::PanelMode::Pit { .. } => {
                use crate::accounts::pit_login;
                if input.is_empty() {
                    self.add_account(pit_login::anonymous());
                    return;
                }
                panel.busy = true;
                let tx = self.tx.clone();
                tokio::spawn(async move {
                    let result = pit_login::token_login(&input)
                        .await
                        .map_err(|e| format!("{e:#}"));
                    let _ = tx.send(AppEvent::AccountLoggedIn { result });
                });
            }
            accounts_panel::PanelMode::Redlib => match crate::accounts::Account::redlib(&input) {
                Ok(account) => self.add_account(account),
                Err(error) => panel.error = Some(format!("{error:#}")),
            },
            _ => {}
        }
    }

    /// pit.world groups from the Accounts panel: reuse a `pitnews login`
    /// token, else start CoinPay's device flow and show its code.
    fn start_pit_login(&mut self) {
        use crate::accounts::pit_login;
        let Some(panel) = &mut self.accounts_panel else {
            return;
        };
        panel.go(accounts_panel::PanelMode::Pit {
            user_code: None,
            uri: None,
        });
        let tx = self.tx.clone();
        if let Some(token) = pit_login::pitnews_cli_token() {
            panel.busy = true;
            tokio::spawn(async move {
                let result = pit_login::token_login(&token)
                    .await
                    .map_err(|e| format!("{e:#}"));
                let _ = tx.send(AppEvent::AccountLoggedIn { result });
            });
            return;
        }
        tokio::spawn(async move {
            let device = match pit_login::device_start().await {
                Ok(device) => device,
                Err(error) => {
                    let _ = tx.send(AppEvent::PitDeviceCode {
                        result: Err(format!("{error:#}")),
                    });
                    return;
                }
            };
            let _ = tx.send(AppEvent::PitDeviceCode {
                result: Ok((device.user_code.clone(), device.verification_uri.clone())),
            });
            let result = pit_login::device_finish(device)
                .await
                .map_err(|e| format!("{e:#}"));
            let _ = tx.send(AppEvent::AccountLoggedIn { result });
        });
    }

    fn on_pit_device_code(&mut self, result: Result<(String, String), String>) {
        let Some(panel) = &mut self.accounts_panel else {
            return;
        };
        if !matches!(panel.mode, accounts_panel::PanelMode::Pit { .. }) {
            return;
        }
        match result {
            Ok((code, uri)) => {
                panel.mode = accounts_panel::PanelMode::Pit {
                    user_code: Some(code),
                    uri: Some(uri.clone()),
                };
                if let Err(error) = crate::utils::browser::open_url(&uri) {
                    tracing::info!(error = %error, "could not open a browser; showing the URL");
                }
            }
            Err(error) => panel.error = Some(crate::utils::text::sanitize(&error)),
        }
        self.dirty = true;
    }

    fn on_account_logged_in(&mut self, result: Result<crate::accounts::Account, String>) {
        match result {
            Ok(account) => {
                self.add_account(account);
            }
            Err(error) => {
                let message = crate::utils::text::sanitize(&error);
                match &mut self.accounts_panel {
                    Some(panel) => {
                        panel.busy = false;
                        panel.error = Some(message);
                    }
                    None => self.notify(NoticeKind::Error, format!("Login failed: {message}")),
                }
            }
        }
        self.dirty = true;
    }

    // ------------------------------------------------------------------
    // Right-click menu
    // ------------------------------------------------------------------

    /// Keys while the context menu is open. Returns true when the key was
    /// used by the menu; any other key closes it and is handled normally.
    fn context_key(&mut self, key: KeyEvent) -> bool {
        let Some(menu) = &mut self.context_menu else {
            return false;
        };
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => menu.move_by(-1),
            KeyCode::Down | KeyCode::Char('j') => menu.move_by(1),
            KeyCode::Home => menu.selected = 0,
            KeyCode::End => menu.selected = menu.items.len().saturating_sub(1),
            KeyCode::Esc | KeyCode::Char('q') | KeyCode::Left | KeyCode::Backspace => {
                self.context_menu = None
            }
            KeyCode::Enter | KeyCode::Char(' ') | KeyCode::Right => {
                let chosen = menu.chosen();
                self.context_menu = None;
                if let Some(key) = chosen {
                    self.handle_key(key);
                }
            }
            _ => {
                self.context_menu = None;
                return false;
            }
        }
        true
    }

    /// Mouse while the context menu is open. Returns true when consumed.
    fn context_mouse(&mut self, mouse: &MouseEvent) -> bool {
        if self.context_menu.is_none() {
            return false;
        }
        let target = self.hit_map.hit_at(mouse.column, mouse.row).cloned();
        match mouse.kind {
            MouseEventKind::Moved => {
                if let (Some(HitTarget::ContextItem(index)), Some(menu)) =
                    (&target, &mut self.context_menu)
                    && menu.selected != *index
                {
                    menu.selected = *index;
                    self.dirty = true;
                }
                true
            }
            MouseEventKind::Down(MouseButton::Left) => {
                self.dirty = true;
                let chosen = match target {
                    Some(HitTarget::ContextItem(index)) => self
                        .context_menu
                        .as_ref()
                        .and_then(|menu| menu.items.get(index))
                        .map(|item| item.key),
                    _ => None,
                };
                self.context_menu = None;
                if let Some(key) = chosen {
                    self.handle_key(key);
                }
                true
            }
            MouseEventKind::Down(MouseButton::Right) => {
                // A second right-click reopens the menu where it happened.
                self.context_menu = None;
                self.dirty = true;
                false
            }
            MouseEventKind::ScrollDown | MouseEventKind::ScrollUp => {
                if let Some(menu) = &mut self.context_menu {
                    menu.move_by(if mouse.kind == MouseEventKind::ScrollDown {
                        1
                    } else {
                        -1
                    });
                }
                self.dirty = true;
                true
            }
            _ => true,
        }
    }

    /// Right-click: select what is under the pointer, then offer its actions.
    /// Open the action menu for the selected row from the keyboard (Space /
    /// F10), so every action is reachable with arrows + Enter.
    fn open_context_menu_for_selection(&mut self) {
        let target = match (self.nav.last(), self.focus) {
            (Some(View::Feed(feed)), Focus::Feed) => Some(HitTarget::FeedPost(feed.selected)),
            (Some(View::Post(post)), Focus::Comments) => Some(HitTarget::CommentRow(post.selected)),
            _ => None,
        };
        let anchor = target.as_ref().and_then(|target| {
            self.hit_map
                .iter()
                .find(|area| &area.target == target)
                .map(|area| (area.rect.x.saturating_add(2), area.rect.y))
        });
        let (x, y) = anchor.unwrap_or((self.size.width / 3, self.size.height / 4));
        self.open_context_menu_for(target, x, y);
    }

    fn open_context_menu(&mut self, x: u16, y: u16) {
        let target = self.hit_map.hit_at(x, y).cloned();
        self.open_context_menu_for(target, x, y);
    }

    fn open_context_menu_for(&mut self, target: Option<HitTarget>, x: u16, y: u16) {
        self.dirty = true;
        let menu = match target {
            Some(HitTarget::FeedPost(index)) => {
                let vp = self.current_feed().map(|f| f.last_viewport).unwrap_or(1);
                if let Some(feed) = self.current_feed_mut() {
                    feed.selected = index.min(feed.posts.len().saturating_sub(1));
                    feed.ensure_selected_visible(vp);
                }
                self.focus = Focus::Feed;
                let post = self
                    .current_feed()
                    .and_then(|feed| feed.posts.get(feed.selected))
                    .cloned();
                match post {
                    Some(post) => context::ContextMenu::for_post(
                        x,
                        y,
                        &crate::utils::text::community(&post.subreddit),
                        post.preview_image().is_some(),
                        self.library.is_bookmarked(&post.id),
                        self.library.is_post_read(&post.id),
                    ),
                    None => context::ContextMenu::general(x, y),
                }
            }
            Some(HitTarget::CommentRow(index)) => {
                let vp = self
                    .current_post()
                    .map(|p| p.last_comments_viewport)
                    .unwrap_or(1);
                if let Some(post) = self.current_post_mut() {
                    post.click_comment(index, vp);
                }
                self.focus = Focus::Comments;
                context::ContextMenu::for_comment(x, y, "comment")
            }
            _ => {
                let mut menu = context::ContextMenu::general(x, y);
                if self.provider.plain_names() {
                    menu.items.insert(
                        0,
                        context::ContextItem::new("users", "Join groups", "+", KeyCode::Char('+')),
                    );
                }
                if matches!(self.nav.last(), Some(View::Post(_))) {
                    menu.items.insert(
                        0,
                        context::ContextItem::new(
                            "chat",
                            "Comment on post",
                            "c",
                            KeyCode::Char('c'),
                        ),
                    );
                }
                menu
            }
        };
        self.context_menu = Some(menu);
    }

    /// Middle-click on a post opens it in the browser, like a link.
    fn middle_click(&mut self, x: u16, y: u16) {
        if let Some(HitTarget::FeedPost(index)) = self.hit_map.hit_at(x, y).cloned() {
            if let Some(feed) = self.current_feed_mut() {
                feed.selected = index.min(feed.posts.len().saturating_sub(1));
            }
            self.focus = Focus::Feed;
            self.handle_key(KeyEvent::new(KeyCode::Char('o'), KeyModifiers::NONE));
        }
    }

    pub fn handle_mouse(&mut self, mouse: MouseEvent) {
        if self.accounts_mouse(&mouse) {
            return;
        }
        if self.context_mouse(&mouse) {
            return;
        }
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Right) if self.modal.is_none() => {
                self.open_context_menu(mouse.column, mouse.row);
            }
            MouseEventKind::Down(MouseButton::Middle) if self.modal.is_none() => {
                self.middle_click(mouse.column, mouse.row);
            }
            MouseEventKind::Moved => {
                let target = self.hit_map.hit_at(mouse.column, mouse.row).cloned();
                let target =
                    target.filter(|t| !matches!(t, HitTarget::Pane(_) | HitTarget::ModalBody));
                if target != self.hover {
                    self.hover = target;
                    self.dirty = true;
                }
            }
            MouseEventKind::ScrollDown | MouseEventKind::ScrollUp => {
                let direction: i32 = if matches!(mouse.kind, MouseEventKind::ScrollDown) {
                    1
                } else {
                    -1
                };
                if matches!(self.modal, Some(Modal::Help(_))) {
                    let width = self.size.width;
                    let height = self.size.height;
                    if let Some(Modal::Help(help)) = &mut self.modal {
                        help.scroll_by(direction as isize * 3, width, height);
                    }
                    self.dirty = true;
                    return;
                }
                if self.modal.is_some() {
                    let scrollable = matches!(
                        self.modal,
                        Some(Modal::Settings(_))
                            | Some(Modal::Bookmarks(_))
                            | Some(Modal::Source(_))
                            | Some(Modal::Filters(_))
                            | Some(Modal::Info(_))
                            | Some(Modal::Sort(_))
                            | Some(Modal::Range(_))
                            | Some(Modal::ThemePicker(_))
                            | Some(Modal::ConfigPicker(_))
                            | Some(Modal::ImagePicker(_))
                            | Some(Modal::Appearance(_))
                            | Some(Modal::Recovery(_))
                    );
                    let searching_bookmarks = matches!(
                        self.modal,
                        Some(Modal::Bookmarks(crate::app::modal::BookmarksModal {
                            searching: true,
                            ..
                        }))
                    );
                    if scrollable && !searching_bookmarks {
                        self.handle_modal_key(crate::tui::input::KeyEvent::new(
                            if direction > 0 {
                                crate::tui::input::KeyCode::Char('j')
                            } else {
                                crate::tui::input::KeyCode::Char('k')
                            },
                            crate::tui::input::KeyModifiers::NONE,
                        ));
                        self.dirty = true;
                    }
                    return;
                }
                self.scroll_pane(mouse.column, mouse.row, direction);
                self.dirty = true;
            }
            MouseEventKind::Down(MouseButton::Left) => {
                self.dirty = true;
                let target = self.hit_map.hit_at(mouse.column, mouse.row).cloned();
                if let Some(HitTarget::Key(key)) = target {
                    self.handle_key(key);
                    return;
                }
                if let Some(HitTarget::Command(command)) = target {
                    self.modal = None;
                    self.execute_command(command);
                    return;
                }
                if self.modal.is_some() {
                    self.handle_modal_click(target);
                    return;
                }
                let Some(target) = target else {
                    return;
                };
                self.handle_hit(target);
            }
            _ => {}
        }
    }

    fn scroll_pane(&mut self, x: u16, y: u16, direction: i32) {
        if matches!(self.nav.last(), Some(View::Gallery(_)))
            && !matches!(self.hit_map.pane_at(x, y), Some(Pane::Gallery))
        {
            self.gallery_step(direction > 0);
            return;
        }
        let pane = self.hit_map.pane_at(x, y).or(match self.focus {
            Focus::Sidebar => Some(Pane::Sidebar),
            Focus::Feed => Some(Pane::FeedList),
            Focus::PostBody => Some(Pane::PostBody),
            Focus::Comments => Some(Pane::Comments),
        });
        match pane {
            Some(Pane::Sidebar) => self.move_sidebar(-direction as isize),
            Some(Pane::FeedList) => {
                let vp = self.current_feed().map(|f| f.last_viewport).unwrap_or(1);
                if let Some(feed) = self.current_feed_mut() {
                    feed.scroll_lines(direction * 3, vp);
                }
                self.request_more_if_needed();
            }
            Some(Pane::Comments) => {
                self.focus = Focus::Comments;
                let vp = self
                    .current_post()
                    .map(|p| p.last_comments_viewport)
                    .unwrap_or(1);
                if let Some(post) = self.current_post_mut() {
                    post.scroll_comments(direction * 3, vp);
                }
            }
            Some(Pane::PostBody) => {
                self.focus = Focus::PostBody;
                if let Some(post) = self.current_post_mut() {
                    let step = (post.last_body_viewport.max(2) as i32 / 2) * direction;
                    post.scroll_body(step);
                }
            }
            Some(Pane::Gallery) => self.gallery_step(direction > 0),
            None => {}
        }
    }

    fn handle_modal_click(&mut self, target: Option<HitTarget>) {
        match target {
            None | Some(HitTarget::ModalClose) if matches!(self.modal, Some(Modal::Compose(_))) => {
                self.close_compose();
            }
            Some(HitTarget::ModalItem(index))
                if matches!(self.modal, Some(Modal::JoinGroups(_))) =>
            {
                if let Some(Modal::JoinGroups(modal)) = &mut self.modal {
                    if modal.selected == index {
                        self.join_selected();
                    } else {
                        modal.selected = index;
                    }
                }
            }
            Some(HitTarget::ModalItem(index)) if matches!(self.modal, Some(Modal::Compose(_))) => {
                self.compose_click(index);
            }
            None | Some(HitTarget::ModalClose) => {
                if let Some(Modal::ThemePicker(picker)) = &self.modal {
                    self.apply_theme_preview(picker.original);
                }
                if matches!(self.modal, Some(Modal::ConfigPicker(_)))
                    && let Some(pending) = self.pending_switch.take()
                {
                    self.request_starts.remove(&pending.request);
                    self.notify(
                        NoticeKind::Info,
                        "Source test cancelled; the current source was kept.",
                    );
                }
                if matches!(self.modal, Some(Modal::Source(_)))
                    && let Some(request) = self.probe_request.take()
                {
                    self.request_starts.remove(&request);
                }
                if matches!(self.modal, Some(Modal::Confirm(_))) {
                    self.handle_modal_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
                    return;
                }
                self.bookmark_delete_return = None;
                self.custom_redlib_return = None;
                self.modal = None;
            }
            Some(HitTarget::ModalBody) => {}
            Some(HitTarget::ModalItem(index)) => {
                if matches!(self.modal, Some(Modal::Range(_))) {
                    self.activate_range_modal_item(index);
                } else if matches!(self.modal, Some(Modal::Sort(_))) {
                    self.activate_sort_modal_item(index);
                } else if matches!(self.modal, Some(Modal::Settings(_))) {
                    self.activate_settings_item(index);
                } else if matches!(self.modal, Some(Modal::ConfigPicker(_))) {
                    self.activate_config_picker_item(index);
                } else if matches!(self.modal, Some(Modal::ThemePicker(_)))
                    && let Some(theme) = crate::config::ThemeMode::ALL.get(index).copied()
                {
                    self.commit_theme(theme);
                    self.modal = Some(Modal::Settings(SettingsModal { selected: 1, theme }));
                } else if matches!(self.modal, Some(Modal::Bookmarks(_))) {
                    self.open_bookmark_item(index);
                } else if matches!(self.modal, Some(Modal::Recovery(_))) {
                    self.execute_recovery_action(index);
                } else if matches!(self.modal, Some(Modal::Source(_))) {
                    self.execute_source_action(index);
                } else if matches!(self.modal, Some(Modal::ImagePicker(_))) {
                    if let Some(setting) =
                        crate::config::ImageProtocolSetting::ALL.get(index).copied()
                    {
                        self.commit_image_protocol(setting);
                        self.modal = Some(Modal::Settings(SettingsModal {
                            selected: 2,
                            theme: self.settings.general.theme,
                        }));
                    }
                } else if matches!(self.modal, Some(Modal::Appearance(_))) {
                    if let Some(Modal::Appearance(modal)) = &mut self.modal {
                        modal.selected = index.min(AppearanceModal::ROWS - 1);
                    }
                    match index {
                        0 => self.toggle_relative_time(),
                        1 => self.toggle_reduce_motion(),
                        _ => {}
                    }
                    self.modal = Some(Modal::Appearance(AppearanceModal {
                        selected: index.min(AppearanceModal::ROWS - 1),
                    }));
                } else if matches!(self.modal, Some(Modal::Filters(_))) {
                    if index == 0 {
                        self.toggle_hide_read();
                    } else if let Some(Modal::Filters(modal)) = &mut self.modal {
                        modal.selected = index;
                    }
                } else if let Some(Modal::CommandPalette(palette)) = &self.modal
                    && let Some(command) = palette.filtered().get(index).copied()
                {
                    self.execute_command(command);
                }
            }
            Some(HitTarget::ModalRangeItem(_)) => {
                let top = match &self.modal {
                    Some(Modal::Sort(m)) => m.top_range,
                    _ => TopRange::Week,
                };
                self.modal = Some(Modal::Range(RangeModal::current(top)));
            }
            Some(HitTarget::ModalScope) => {
                if let Some(Modal::Text(m)) = &mut self.modal
                    && m.kind == TextKind::Search
                {
                    m.toggle_scope();
                }
            }
            Some(HitTarget::ModalSubmit) if matches!(self.modal, Some(Modal::Compose(_))) => {
                self.send_compose()
            }
            Some(HitTarget::ModalSubmit) => self.submit_text_modal(),
            _ => {}
        }
    }

    fn handle_hit(&mut self, target: HitTarget) {
        let now = Instant::now();
        let double = self.last_click.as_ref().is_some_and(|(at, previous)| {
            *previous == target && now.duration_since(*at) < Duration::from_millis(450)
        });
        if double {
            self.last_click = None;
        } else {
            self.last_click = Some((now, target.clone()));
        }

        match target {
            HitTarget::Pane(pane) => {
                self.focus = match pane {
                    Pane::Sidebar => Focus::Sidebar,
                    Pane::FeedList => Focus::Feed,
                    Pane::PostBody => Focus::PostBody,
                    Pane::Comments => Focus::Comments,
                    Pane::Gallery => self.focus,
                };
            }
            HitTarget::Sidebar(spec) => {
                self.open_feed(spec, None, true);
            }
            HitTarget::FeedPost(index) => {
                let vp = self.current_feed().map(|f| f.last_viewport).unwrap_or(1);
                if let Some(feed) = self.current_feed_mut() {
                    feed.selected = index.min(feed.posts.len().saturating_sub(1));
                    feed.ensure_selected_visible(vp);
                }
                self.focus = Focus::Feed;
                if double {
                    self.open_post();
                }
            }
            HitTarget::FeedSort(sort) => {
                self.focus = Focus::Feed;
                self.apply_feed_sort(sort);
            }
            HitTarget::CommentRow(index) => {
                let vp = self
                    .current_post()
                    .map(|p| p.last_comments_viewport)
                    .unwrap_or(1);
                if let Some(post) = self.current_post_mut() {
                    post.click_comment(index, vp);
                }
                self.focus = Focus::Comments;
                if double {
                    self.toggle_comment();
                }
            }
            HitTarget::GalleryPrev => self.gallery_step(false),
            HitTarget::GalleryNext => self.gallery_step(true),
            HitTarget::GalleryThumb(index) => self.gallery_select(index),
            HitTarget::GalleryOpen => self.open_url(),
            HitTarget::CommentSort => self.open_sort_modal(),
            HitTarget::OpenImage => self.open_gallery(),
            HitTarget::Retry => self.refresh_current(),
            HitTarget::RetryMore => self.retry_more(),
            HitTarget::ConfirmYes => {
                self.handle_modal_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))
            }
            HitTarget::ConfirmNo => {
                self.handle_modal_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE))
            }
            _ => {}
        }
    }

    fn handle_probe_finished(&mut self, request: u64, result: Result<FeedPage, ProviderError>) {
        if self.probe_request != Some(request) {
            self.request_starts.remove(&request);
            return;
        }
        self.probe_request = None;
        let latency = self.request_starts.remove(&request).map(|at| at.elapsed());
        match result {
            Ok(page) => {
                self.health
                    .record(crate::providers::ProviderStatus::Available, None, latency);
                self.provider_status = Some(crate::providers::ProviderStatus::Available);
                self.notify(
                    NoticeKind::Success,
                    format!(
                        "Source probe OK: {} in {}.",
                        if page.posts.is_empty() {
                            "valid but empty listing".to_string()
                        } else {
                            format!("{} posts", page.posts.len())
                        },
                        latency
                            .map(|value| format!("{} ms", value.as_millis()))
                            .unwrap_or_else(|| "unknown time".into())
                    ),
                );
            }
            Err(error) => {
                let status = crate::providers::ProviderStatus::from_error(&error);
                self.health.record(status, Some(error.to_string()), latency);
                self.provider_status = Some(status);
                self.notify(NoticeKind::Error, format!("Source probe failed: {error}"));
            }
        }
        self.dirty = true;
    }

    // ------------------------------------------------------------------
    // Async events
    // ------------------------------------------------------------------

    pub fn handle_event(&mut self, event: AppEvent) {
        self.dirty = true;
        match event {
            AppEvent::Key(key) => self.handle_key(key),
            AppEvent::Mouse(mouse) => self.handle_mouse(mouse),
            AppEvent::Resize(width, height) => self.set_size(width, height),
            AppEvent::AccountLoggedIn { result } => self.on_account_logged_in(result),
            AppEvent::PitDeviceCode { result } => self.on_pit_device_code(result),
            AppEvent::GroupsDiscovered { request, result } => {
                if let Some(Modal::JoinGroups(modal)) = &mut self.modal
                    && modal.loading == Some(request)
                {
                    match result {
                        Ok(groups) => modal.set_results(groups),
                        Err(error) => {
                            modal.loading = None;
                            modal.error = Some(error.to_string());
                        }
                    }
                    self.dirty = true;
                }
            }
            AppEvent::GroupJoined { name, on, result } => self.on_group_joined(name, on, result),
            AppEvent::SubscriptionsLoaded { generation, result } => {
                if generation == self.subscriptions_generation {
                    match result {
                        Ok(names) => {
                            let count = names.len();
                            self.sidebar.subscriptions = names;
                            if count > 0 {
                                tracing::info!(count, "subscriptions loaded");
                            }
                        }
                        Err(crate::error::ProviderError::Unsupported(_)) => {
                            self.sidebar.subscriptions.clear();
                        }
                        Err(error) => {
                            self.sidebar.subscriptions.clear();
                            self.notify(
                                NoticeKind::Warning,
                                format!("Could not load your subscriptions: {error}"),
                            );
                        }
                    }
                    self.dirty = true;
                }
            }
            AppEvent::Paste(text) => {
                if let Some(panel) = &mut self.accounts_panel
                    && panel.takes_text()
                {
                    panel.paste(&text);
                    self.dirty = true;
                } else if let Some(Modal::Text(modal)) = &mut self.modal {
                    modal.paste(&text);
                } else if let Some(Modal::Compose(modal)) = &mut self.modal {
                    modal.paste(&text);
                    self.dirty = true;
                }
            }
            AppEvent::Tick => {
                self.spinner = if self.settings.ui.reduce_motion {
                    0
                } else {
                    (self.spinner + 1) % crate::ui::SPINNER.len()
                };
                let scrolling = if let Some(View::Feed(feed)) = self.nav.last_mut() {
                    if self.settings.ui.reduce_motion {
                        feed.snap_scroll();
                        false
                    } else {
                        feed.advance_scroll_animation()
                    }
                } else {
                    false
                };
                let now = Instant::now();
                let before = self.notifications.len();
                self.notifications.retain(|n| !n.expired(now));
                let expired = before != self.notifications.len();
                self.dirty = expired || scrolling || self.animating();
            }
            AppEvent::FeedLoaded {
                view,
                request,
                append,
                result,
            } => self.handle_feed_loaded(view, request, append, result),
            AppEvent::PostLoaded {
                view,
                request,
                result,
            } => self.handle_post_loaded(view, request, result),
            AppEvent::CommentsLoaded {
                view,
                request,
                result,
            } => self.handle_comments_loaded(view, request, result),
            AppEvent::MoreCommentsLoaded {
                view,
                request,
                more_id,
                result,
            } => self.handle_more_loaded(view, request, more_id, result),
            AppEvent::SubredditLoaded {
                view,
                request,
                name,
                result,
            } => self.handle_subreddit_loaded(view, request, name, result),
            AppEvent::ProbeFinished { request, result } => {
                self.handle_probe_finished(request, result);
            }
            AppEvent::CommentSubmitted {
                view,
                request,
                parent,
                result,
            } => self.handle_comment_submitted(view, request, parent, result),
            AppEvent::PostSubmitted {
                request,
                subreddit,
                result,
            } => self.handle_post_submitted(request, subreddit, result),
            AppEvent::SwitchProbeFinished { request, result } => {
                self.handle_switch_probe_finished(request, result);
            }
            AppEvent::ImageReady { key, result } => {
                if let Err(error) = &result {
                    tracing::debug!(
                        url = %crate::utils::text::sanitize(&key.url),
                        error = %crate::utils::text::sanitize(error),
                        "image unavailable"
                    );
                }
                self.images.on_result(key, result);
            }
        }
    }

    fn handle_feed_loaded(
        &mut self,
        view_id: ViewId,
        request: u64,
        append: bool,
        result: Result<FeedPage, ProviderError>,
    ) {
        tracing::debug!(?view_id, request, append, "handling FeedLoaded");
        let provider_label = self.provider.display_name();
        let status = result
            .as_ref()
            .map_or_else(crate::providers::ProviderStatus::from_error, |_| {
                crate::providers::ProviderStatus::Available
            });
        let error_message = result.as_ref().err().map(ToString::to_string);
        let mut filtered_count = 0usize;
        let result = result.map(|mut page| {
            let before = page.posts.len();
            page.posts.retain(|post| {
                !self
                    .library
                    .filters
                    .hides(post, self.library.is_post_read(&post.id))
            });
            filtered_count = before.saturating_sub(page.posts.len());
            page
        });
        let mut error_toast = None;
        let mut need_subreddit = None;
        {
            let Some(view) = self.feed_mut(view_id) else {
                tracing::debug!("FeedLoaded for unknown view");
                return;
            };
            if append {
                if view.more_request != Some(request) {
                    tracing::debug!("stale append request");
                    self.request_starts.remove(&request);
                    return;
                }
                view.more_request = None;
                match result {
                    Ok(page) => view.apply_page(page, true, false),
                    Err(error) => {
                        // Keep has_more and the cursor: a failed append must be
                        // retryable, but automatic requests stay paused until
                        // the user explicitly asks for another page.
                        let retry_after = match &error {
                            ProviderError::RateLimited { retry_after } => *retry_after,
                            _ => None,
                        };
                        view.set_more_error(error.to_string());
                        view.set_retry_after(retry_after);
                        error_toast = Some(error);
                    }
                }
            } else {
                if view.request != Some(request) {
                    tracing::debug!(current = ?view.request, "stale initial request");
                    self.request_starts.remove(&request);
                    return;
                }
                view.request = None;
                let reset = !view.refreshing;
                match result {
                    Ok(page) => {
                        view.apply_page(page, false, reset);
                        need_subreddit = view.spec.subreddit_name().map(str::to_string);
                    }
                    Err(error) => {
                        view.loading_initial = false;
                        view.refreshing = false;
                        if view.posts.is_empty() {
                            let message =
                                describe_feed_error(&provider_label, &view.spec, view.sort, &error);
                            view.set_error(message);
                        } else {
                            error_toast = Some(error);
                        }
                    }
                }
            }
        }
        if let Some(error) = error_toast {
            self.notify_error(&error);
        }
        if !append && filtered_count > 0 {
            self.notify(
                NoticeKind::Info,
                format!("{filtered_count} post(s) hidden by local filters."),
            );
        }
        self.finish_request(request, status, error_message);
        if let Some(name) = need_subreddit {
            if let Some(view) = self.feed_mut(view_id)
                && view
                    .subreddit
                    .as_ref()
                    .is_none_or(|s| !s.name.eq_ignore_ascii_case(&name))
            {
                view.subreddit = None;
            }
            self.request_subreddit_if_needed(view_id);
        }
        self.request_more_if_needed();
    }

    fn handle_post_loaded(
        &mut self,
        view_id: ViewId,
        request: u64,
        result: Result<Post, ProviderError>,
    ) {
        let Some(view) = self.post_mut(view_id) else {
            return;
        };
        if view.post_request != Some(request) {
            self.request_starts.remove(&request);
            return;
        }
        view.post_request = None;
        view.post_loading = false;
        let status = result
            .as_ref()
            .map_or_else(crate::providers::ProviderStatus::from_error, |_| {
                crate::providers::ProviderStatus::Available
            });
        let error_message = result.as_ref().err().map(ToString::to_string);
        match result {
            Ok(post) => {
                view.post = post;
                view.invalidate_body();
            }
            Err(error) => {
                view.post_error = Some(error.to_string());
                tracing::warn!(
                    error = %crate::utils::text::sanitize(&error.to_string()),
                    "failed to refresh post"
                );
            }
        }
        self.finish_request(request, status, error_message);
    }

    fn handle_comments_loaded(
        &mut self,
        view_id: ViewId,
        request: u64,
        result: Result<Vec<Comment>, ProviderError>,
    ) {
        let Some(view) = self.post_mut(view_id) else {
            return;
        };
        if view.comments_request != Some(request) {
            self.request_starts.remove(&request);
            return;
        }
        view.comments_request = None;
        let width = view.last_comment_width.max(40);
        let status = result
            .as_ref()
            .map_or_else(crate::providers::ProviderStatus::from_error, |_| {
                crate::providers::ProviderStatus::Available
            });
        let error_message = result.as_ref().err().map(ToString::to_string);
        let error = match result {
            Ok(comments) => {
                view.replace_comments(comments, width);
                None
            }
            Err(error) => {
                view.set_comments_error(error.to_string());
                Some(error)
            }
        };
        if let Some(error) = error {
            self.notify_error(&error);
        }
        self.finish_request(request, status, error_message);
    }

    fn handle_more_loaded(
        &mut self,
        view_id: ViewId,
        request: u64,
        more_id: String,
        result: Result<Vec<Comment>, ProviderError>,
    ) {
        let Some(view) = self.post_mut(view_id) else {
            return;
        };
        if view.pending_more.get(&more_id) != Some(&request) {
            self.request_starts.remove(&request);
            return;
        }
        let width = view.last_comment_width.max(40);
        let status = result
            .as_ref()
            .map_or_else(crate::providers::ProviderStatus::from_error, |_| {
                crate::providers::ProviderStatus::Available
            });
        let error_message = result.as_ref().err().map(ToString::to_string);
        let notice = match result {
            Ok(loaded) => {
                let empty = loaded.is_empty();
                view.apply_more(&more_id, loaded, width);
                empty.then(|| {
                    (
                        NoticeKind::Info,
                        "No more replies were returned.".to_string(),
                    )
                })
            }
            Err(error) => {
                view.pending_more.remove(&more_id);
                view.mark_more_loading(&more_id, false, width);
                Some((NoticeKind::Error, error.to_string()))
            }
        };
        if let Some((kind, text)) = notice {
            self.notify(kind, text);
        }
        self.finish_request(request, status, error_message);
    }

    fn handle_subreddit_loaded(
        &mut self,
        view_id: ViewId,
        request: u64,
        name: String,
        result: Result<Subreddit, ProviderError>,
    ) {
        let post_exists = self
            .nav
            .iter()
            .any(|view| matches!(view, View::Post(post) if post.id == view_id));
        if post_exists {
            let target = self.nav.iter().any(|view| {
                matches!(view, View::Post(post) if post.id == view_id && post.subreddit_request == Some(request))
            });
            if target {
                self.handle_post_subreddit_loaded(view_id, request, name, result);
            } else {
                self.request_starts.remove(&request);
            }
            return;
        }
        let Some(view) = self.feed_mut(view_id) else {
            return;
        };
        if view.subreddit_request != Some(request) {
            self.request_starts.remove(&request);
            return;
        }
        view.subreddit_request = None;
        let status = result
            .as_ref()
            .map_or_else(crate::providers::ProviderStatus::from_error, |_| {
                crate::providers::ProviderStatus::Available
            });
        let error_message = result.as_ref().err().map(ToString::to_string);
        match result {
            Ok(subreddit) => {
                if subreddit.name.eq_ignore_ascii_case(&name) {
                    view.subreddit = Some(subreddit);
                    view.subreddit_error = None;
                }
            }
            Err(error) => {
                view.subreddit_error = Some(error.to_string());
            }
        }
        self.finish_request(request, status, error_message);
    }

    fn handle_post_subreddit_loaded(
        &mut self,
        view_id: ViewId,
        request: u64,
        name: String,
        result: Result<Subreddit, ProviderError>,
    ) {
        let Some(view) = self.post_mut(view_id) else {
            return;
        };
        if view.subreddit_request != Some(request) {
            self.request_starts.remove(&request);
            return;
        }
        view.subreddit_request = None;
        let status = result
            .as_ref()
            .map_or_else(crate::providers::ProviderStatus::from_error, |_| {
                crate::providers::ProviderStatus::Available
            });
        let error_message = result.as_ref().err().map(ToString::to_string);
        match result {
            Ok(subreddit) => {
                if subreddit.name.eq_ignore_ascii_case(&name) {
                    view.subreddit = Some(subreddit);
                    view.subreddit_error = None;
                }
            }
            Err(error) => {
                view.subreddit_error = Some(error.to_string());
            }
        }
        self.finish_request(request, status, error_message);
    }
}

/// HTML sources can fail per-sort (for example a Redlib instance whose Reddit
/// backend blocks `new` but still serves `hot`). Keep the provider error type
/// visible but explain what the user can do, and never imply a silent fallback.
fn describe_feed_error(
    provider_label: &str,
    spec: &FeedSpec,
    sort: FeedSort,
    error: &ProviderError,
) -> String {
    if !(provider_label.starts_with("REDLIB") || provider_label.starts_with("OLD REDDIT")) {
        return error.to_string();
    }
    let reddit_source = if provider_label.starts_with("REDLIB") {
        "The Redlib instance's Reddit backend"
    } else {
        "Reddit"
    };
    let reason = match error {
        ProviderError::Forbidden(_) => {
            format!("{reddit_source} refused this listing (access denied or CAPTCHA).")
        }
        ProviderError::NotFound(_) => {
            "The source reported that this listing does not exist or is blocked.".to_string()
        }
        ProviderError::RateLimited { .. } => {
            "The source is currently rate limiting requests.".to_string()
        }
        ProviderError::HtmlStructureChanged(_) => {
            "The source returned HTML that does not match the expected layout.".to_string()
        }
        ProviderError::Parse(_) => "The source returned an unexpected page.".to_string(),
        ProviderError::LoginRequired(_) | ProviderError::AuthRequired(_) => {
            "The source requires a login, which HTML mode cannot provide.".to_string()
        }
        _ => return error.to_string(),
    };
    format!(
        "{} is not available for {} from {provider_label} right now. {reason} Other sorts such as Hot may still work. Try another sort or a different permitted source; ReddTTYtui does not bypass access controls or switch instances automatically.",
        sort.label(),
        spec.title()
    )
}

fn probe_feed_request(settings: &Settings, provider: &dyn ContentProvider) -> FeedRequest {
    let spec = default_spec(settings);
    let mut sort =
        FeedSort::from_str_loose(&settings.general.default_sort).unwrap_or(FeedSort::Hot);
    let options = provider.supported_sorts(&spec);
    if !options.contains(&sort) {
        sort = options.first().copied().unwrap_or(spec.default_sort());
    }
    FeedRequest {
        spec,
        sort,
        top_range: TopRange::Week,
        after: None,
        limit: 10,
    }
}

fn default_spec(settings: &Settings) -> FeedSpec {
    let raw = settings.general.default_feed.trim();
    if raw.eq_ignore_ascii_case("popular") {
        FeedSpec::Popular
    } else if raw.eq_ignore_ascii_case("home")
        || raw.eq_ignore_ascii_case("frontpage")
        || raw.eq_ignore_ascii_case("best")
        || raw.is_empty()
    {
        FeedSpec::Home
    } else if let Some(name) = normalize_subreddit(raw) {
        FeedSpec::Subreddit(name)
    } else {
        FeedSpec::Home
    }
}

fn modal_is_text(modal: &Modal) -> bool {
    matches!(modal, Modal::Text(_))
}

/// Spawn a provider request when a Tokio runtime is available. Unit tests can
/// exercise state transitions without constructing a runtime; in the real app
/// the runtime always exists.
fn spawn_guarded<F>(future: F)
where
    F: Future<Output = ()> + Send + 'static,
{
    if let Ok(handle) = tokio::runtime::Handle::try_current() {
        handle.spawn(future);
    }
}

#[cfg(test)]
mod tests;
