//! Saved accounts: every content source a user can switch between.
//!
//! Accounts live in `<config dir>/accounts.toml`, written with mode `0600`
//! because they hold refresh tokens and session cookies. Secrets are never
//! logged and are masked in every listing ([`AccountSummary`]).
//!
//! When no account exists, the app keeps its historical behaviour and builds
//! the provider from `config.toml` / environment credentials (the implicit
//! "config" account).

pub mod login;
pub mod pit_login;

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};

use crate::config::settings::RedditCredentials;
use crate::config::{ProviderKind, Settings};
use crate::providers::{self, ProviderSetup};

/// The id shown for the implicit account built from `config.toml`.
pub const IMPLICIT_ID: &str = "config";

/// Where an account's content comes from and the credential it needs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AccountKind {
    /// Reddit Data API via an approved app; `refresh_token` from the
    /// authorization-code flow. Installed apps have no secret.
    RedditOAuth {
        client_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        client_secret: Option<String>,
        refresh_token: String,
        redirect_uri: String,
    },
    /// Old Reddit HTML with the user's own browser session cookie.
    OldRedditSession { cookie: String },
    /// A user-chosen Redlib instance (no login).
    Redlib { instance: String },
    /// pit.world groups (newsgroups at social.<name>.pit.world). Without a
    /// `pn_` token it reads only.
    PitNews {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        token: Option<String>,
    },
    /// Embedded synthetic data.
    Demo,
}

impl AccountKind {
    pub fn label(&self) -> &'static str {
        match self {
            Self::RedditOAuth { .. } => "Reddit OAuth",
            Self::OldRedditSession { .. } => "Old Reddit",
            Self::Redlib { .. } => "Redlib",
            Self::PitNews { .. } => "pit.world groups",
            Self::Demo => "Demo",
        }
    }

    /// Short machine-friendly kind (`oauth`, `session`, `redlib`, `demo`).
    pub fn slug(&self) -> &'static str {
        match self {
            Self::RedditOAuth { .. } => "oauth",
            Self::OldRedditSession { .. } => "session",
            Self::Redlib { .. } => "redlib",
            Self::PitNews { .. } => "pit",
            Self::Demo => "demo",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Account {
    /// Unique slug, e.g. `session-spez`, `oauth-spez`, `redlib-redlib-example`.
    pub id: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    pub kind: AccountKind,
    #[serde(default)]
    pub created_at: i64,
}

impl Account {
    pub fn new(kind: AccountKind, username: Option<String>) -> Self {
        let id = default_id(&kind, username.as_deref());
        let mut account = Self {
            id,
            label: String::new(),
            username,
            kind,
            created_at: chrono::Utc::now().timestamp(),
        };
        account.label = account.display();
        account
    }

    pub fn demo() -> Self {
        Self::new(AccountKind::Demo, None)
    }

    pub fn redlib(instance: &str) -> Result<Self> {
        let instance = crate::config::validate_html_base(instance).map_err(|e| anyhow!(e))?;
        Ok(Self::new(AccountKind::Redlib { instance }, None))
    }

    pub fn kind_label(&self) -> &'static str {
        self.kind.label()
    }

    /// `u/name · Old Reddit`, `redlib.example · Redlib`, `Demo`.
    pub fn display(&self) -> String {
        let who = match (&self.username, &self.kind) {
            (Some(name), AccountKind::PitNews { .. }) if !name.is_empty() => Some(name.clone()),
            (Some(name), _) if !name.is_empty() => Some(format!("u/{name}")),
            (_, AccountKind::Redlib { instance }) => Some(
                url::Url::parse(instance)
                    .ok()
                    .and_then(|u| u.host_str().map(str::to_string))
                    .unwrap_or_else(|| instance.clone()),
            ),
            _ => None,
        };
        match who {
            Some(who) => format!("{who} · {}", self.kind_label()),
            None => self.kind_label().to_string(),
        }
    }

    /// Masked, serialisable view for listings (CLI, MCP, API).
    pub fn summary(&self, active: bool) -> AccountSummary {
        let secret_hint = match &self.kind {
            AccountKind::RedditOAuth {
                client_id,
                refresh_token,
                ..
            } => Some(format!(
                "client {} · refresh token {}",
                mask(client_id),
                mask(refresh_token)
            )),
            AccountKind::OldRedditSession { cookie } => Some(format!("cookie {}", mask(cookie))),
            AccountKind::Redlib { instance } => Some(instance.clone()),
            AccountKind::PitNews { token } => Some(
                token
                    .as_deref()
                    .map_or("read-only".to_string(), |t| format!("token {}", mask(t))),
            ),
            AccountKind::Demo => None,
        };
        AccountSummary {
            id: self.id.clone(),
            label: self.label.clone(),
            display: self.display(),
            username: self.username.clone(),
            kind: self.kind.slug().into(),
            kind_label: self.kind_label().into(),
            active,
            implicit: false,
            detail: secret_hint,
            created_at: self.created_at,
        }
    }
}

/// Listing row with secrets masked.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountSummary {
    pub id: String,
    pub label: String,
    pub display: String,
    pub username: Option<String>,
    pub kind: String,
    pub kind_label: String,
    pub active: bool,
    /// True for the implicit `config` entry (config.toml / environment).
    pub implicit: bool,
    pub detail: Option<String>,
    pub created_at: i64,
}

/// Mask a secret: keep at most the last four characters.
pub fn mask(secret: &str) -> String {
    let chars: Vec<char> = secret.chars().collect();
    if chars.len() <= 8 {
        return "••••".into();
    }
    let tail: String = chars[chars.len() - 4..].iter().collect();
    format!("••••{tail}")
}

/// Lowercase slug of ASCII letters, digits and dashes.
pub fn slugify(raw: &str) -> String {
    let mut out = String::new();
    for c in raw.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out
}

fn default_id(kind: &AccountKind, username: Option<&str>) -> String {
    let who = match (username, kind) {
        (Some(name), _) if !name.is_empty() => slugify(name),
        (_, AccountKind::Redlib { instance }) => slugify(
            &url::Url::parse(instance)
                .ok()
                .and_then(|u| u.host_str().map(str::to_string))
                .unwrap_or_else(|| instance.clone()),
        ),
        _ => String::new(),
    };
    if who.is_empty() {
        kind.slug().to_string()
    } else {
        format!("{}-{who}", kind.slug())
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct StoreFile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    active: Option<String>,
    #[serde(default)]
    accounts: Vec<Account>,
}

/// The saved account list and which one is active.
#[derive(Debug, Clone)]
pub struct AccountStore {
    path: PathBuf,
    active: Option<String>,
    accounts: Vec<Account>,
}

impl AccountStore {
    /// `<config dir>/accounts.toml`.
    pub fn default_path() -> PathBuf {
        Settings::config_dir().join("accounts.toml")
    }

    /// An empty store that is never written (public instance views).
    pub fn unsaved() -> Self {
        Self {
            path: PathBuf::new(),
            active: None,
            accounts: Vec::new(),
        }
    }

    pub fn load_default() -> Result<Self> {
        Self::load(&Self::default_path())
    }

    /// Load from `path`. A missing file is an empty store.
    pub fn load(path: &Path) -> Result<Self> {
        let file: StoreFile = match std::fs::read_to_string(path) {
            Ok(text) => toml::from_str(&text)
                .with_context(|| format!("could not parse {}", path.display()))?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => StoreFile::default(),
            Err(error) => {
                return Err(error).with_context(|| format!("could not read {}", path.display()));
            }
        };
        let mut store = Self {
            path: path.to_path_buf(),
            active: file.active,
            accounts: file.accounts,
        };
        if store
            .active
            .as_ref()
            .is_some_and(|id| store.get(id).is_none())
        {
            store.active = None;
        }
        Ok(store)
    }

    /// Atomically write the store with mode 0600.
    pub fn save(&self) -> Result<()> {
        let parent = self
            .path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        std::fs::create_dir_all(&parent)
            .with_context(|| format!("could not create {}", parent.display()))?;
        let text = toml::to_string_pretty(&StoreFile {
            active: self.active.clone(),
            accounts: self.accounts.clone(),
        })
        .context("could not serialise accounts")?;
        let tmp = parent.join(format!(".accounts.toml.{}.tmp", std::process::id()));
        let _ = std::fs::remove_file(&tmp);
        {
            use std::io::Write;
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut file = options
                .open(&tmp)
                .with_context(|| format!("could not create {}", tmp.display()))?;
            let header = "# ReddTTYtui accounts. Contains refresh tokens and session cookies: keep private.\n";
            file.write_all(header.as_bytes())
                .and_then(|()| file.write_all(text.as_bytes()))
                .and_then(|()| file.sync_all())
                .with_context(|| format!("could not write {}", tmp.display()))?;
        }
        if let Err(error) = std::fs::rename(&tmp, &self.path) {
            let _ = std::fs::remove_file(&tmp);
            return Err(error).with_context(|| format!("could not write {}", self.path.display()));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&self.path, std::fs::Permissions::from_mode(0o600));
        }
        Ok(())
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn list(&self) -> &[Account] {
        &self.accounts
    }

    pub fn is_empty(&self) -> bool {
        self.accounts.is_empty()
    }

    pub fn get(&self, id: &str) -> Option<&Account> {
        self.accounts.iter().find(|a| a.id == id)
    }

    pub fn active_id(&self) -> Option<&str> {
        self.active.as_deref()
    }

    pub fn active(&self) -> Option<&Account> {
        self.active.as_deref().and_then(|id| self.get(id))
    }

    pub fn set_active(&mut self, id: &str) -> Result<()> {
        if self.get(id).is_none() {
            bail!("no account with id `{id}` (see `reddttytui accounts list`)");
        }
        self.active = Some(id.to_string());
        Ok(())
    }

    /// Insert or replace (same id). The first account added becomes active.
    pub fn upsert(&mut self, account: Account) {
        if let Some(existing) = self.accounts.iter_mut().find(|a| a.id == account.id) {
            *existing = account;
        } else {
            self.accounts.push(account);
        }
        if self.active.is_none()
            && let Some(first) = self.accounts.first()
        {
            self.active = Some(first.id.clone());
        }
    }

    /// Remove an account. Removing the active one activates the first
    /// remaining account, or none (back to config.toml) when the list is empty.
    pub fn remove(&mut self, id: &str) -> Result<()> {
        let before = self.accounts.len();
        self.accounts.retain(|a| a.id != id);
        if self.accounts.len() == before {
            bail!("no account with id `{id}`");
        }
        if self.active.as_deref() == Some(id) {
            self.active = self.accounts.first().map(|a| a.id.clone());
        }
        Ok(())
    }

    /// Masked rows for every account, plus the implicit `config` entry when
    /// there is no saved account.
    pub fn summaries(&self, settings: &Settings) -> Vec<AccountSummary> {
        let active = self.active_id();
        let mut rows: Vec<AccountSummary> = self
            .accounts
            .iter()
            .map(|a| a.summary(active == Some(a.id.as_str())))
            .collect();
        if rows.is_empty() {
            rows.push(implicit_summary(settings, true));
        }
        rows
    }
}

/// The implicit account: whatever `config.toml` and the environment select.
pub fn implicit_summary(settings: &Settings, active: bool) -> AccountSummary {
    let kind = settings.provider.kind;
    let creds = settings.reddit_credentials();
    let effective = match kind {
        ProviderKind::Auto if creds.is_some() => ProviderKind::Reddit,
        ProviderKind::Auto => ProviderKind::Demo,
        other => other,
    };
    let kind_label = match effective {
        ProviderKind::Reddit => "Reddit OAuth",
        ProviderKind::OldReddit => "Old Reddit",
        ProviderKind::Redlib => "Redlib",
        _ => "Demo",
    };
    let username = creds.as_ref().and_then(|c| c.username.clone());
    let detail = match effective {
        ProviderKind::Reddit => creds.map(|c| format!("client {}", mask(&c.client_id))),
        ProviderKind::Redlib => Some(settings.provider.html.redlib_instance.clone()),
        _ => None,
    };
    AccountSummary {
        id: IMPLICIT_ID.into(),
        label: "config.toml".into(),
        display: format!("config.toml · {kind_label}"),
        username,
        kind: effective.label().into(),
        kind_label: kind_label.into(),
        active,
        implicit: true,
        detail,
        created_at: 0,
    }
}

/// Build the provider for an account. `None` keeps the historical
/// [`providers::build_provider`] behaviour (config.toml / environment).
pub fn build_provider_for(
    account: Option<&Account>,
    settings: &Settings,
    force_demo: bool,
) -> ProviderSetup {
    if force_demo {
        return providers::build_provider(settings, true);
    }
    let Some(account) = account else {
        return providers::build_provider(settings, false);
    };
    let notices = vec![format!("Account: {}", account.display())];
    match &account.kind {
        AccountKind::Demo => providers::demo_provider(notices),
        AccountKind::RedditOAuth {
            client_id,
            client_secret,
            refresh_token,
            ..
        } => providers::reddit_provider_from(
            RedditCredentials {
                client_id: client_id.clone(),
                client_secret: client_secret.clone().unwrap_or_default(),
                refresh_token: Some(refresh_token.clone()),
                username: account.username.clone(),
                user_agent: settings.reddit.user_agent.clone(),
            },
            notices,
        ),
        AccountKind::OldRedditSession { cookie } => {
            providers::old_reddit_provider_with(settings, Some(cookie.clone()), notices)
        }
        AccountKind::PitNews { token } => {
            let config = crate::providers::pitnews::PitNewsConfig::new(
                token.clone(),
                account.username.clone(),
            );
            match crate::providers::pitnews::PitNewsProvider::new(config) {
                Ok(provider) => ProviderSetup {
                    provider: std::sync::Arc::new(provider),
                    notices,
                    demo: false,
                },
                Err(error) => {
                    tracing::warn!(error = %error, "pit.world groups unavailable");
                    providers::demo_provider(notices)
                }
            }
        }
        AccountKind::Redlib { instance } => {
            // Adding a Redlib account is the same explicit opt-in as the
            // setup screen's custom instance, which enables network access.
            let mut scoped = settings.clone();
            scoped.provider.kind = ProviderKind::Redlib;
            scoped.provider.html.redlib_instance = instance.clone();
            scoped.provider.html.allow_network = true;
            providers::redlib_provider(&scoped, notices)
        }
    }
}

/// Pick the session's account: an explicit `--account`, else the store's
/// active account, else none (config.toml). `--demo` / `--provider` win and
/// bypass accounts entirely; callers check that before calling this.
pub fn resolve_account(store: &AccountStore, requested: Option<&str>) -> Result<Option<Account>> {
    match requested {
        Some(IMPLICIT_ID) => Ok(None),
        Some(id) => {
            store.get(id).cloned().map(Some).ok_or_else(|| {
                anyhow!("no account with id `{id}` (see `reddttytui accounts list`)")
            })
        }
        None => Ok(store.active().cloned()),
    }
}

/// Provider for the TUI at startup, honouring `--demo`, `--provider`,
/// `--account` and the saved active account, in that order.
pub fn startup_provider(cli: &crate::cli::Cli, settings: &Settings) -> Result<ProviderSetup> {
    if cli.demo || cli.provider.is_some() {
        return Ok(providers::build_provider(settings, cli.demo));
    }
    let store = match AccountStore::load_default() {
        Ok(store) => store,
        Err(error) if cli.account.is_none() => {
            let mut setup = providers::build_provider(settings, false);
            setup
                .notices
                .push(format!("Saved accounts were ignored: {error:#}"));
            return Ok(setup);
        }
        Err(error) => return Err(error),
    };
    let account = resolve_account(&store, cli.account.as_deref())?;
    Ok(build_provider_for(account.as_ref(), settings, false))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(name: &str) -> Account {
        Account::new(
            AccountKind::OldRedditSession {
                cookie: "reddit_session=supersecretcookievalue".into(),
            },
            Some(name.into()),
        )
    }

    fn oauth(name: &str) -> Account {
        Account::new(
            AccountKind::RedditOAuth {
                client_id: "client-id-1234567".into(),
                client_secret: None,
                refresh_token: "refresh-token-abcdefgh".into(),
                redirect_uri: login::DEFAULT_REDIRECT_URI.into(),
            },
            Some(name.into()),
        )
    }

    #[test]
    fn ids_labels_and_display() {
        let a = session("Spez_Fan");
        assert_eq!(a.id, "session-spez-fan");
        assert_eq!(a.display(), "u/Spez_Fan · Old Reddit");
        assert_eq!(a.kind_label(), "Old Reddit");
        assert_eq!(Account::demo().id, "demo");
        assert_eq!(Account::demo().display(), "Demo");
        let r = Account::redlib("https://redlib.example").unwrap();
        assert_eq!(r.id, "redlib-redlib-example");
        assert_eq!(r.display(), "redlib.example · Redlib");
        assert!(Account::redlib("http://evil.example").is_err());
    }

    #[test]
    fn round_trip_and_private_permissions() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested").join("accounts.toml");
        let mut store = AccountStore::load(&path).unwrap();
        assert!(store.is_empty());
        store.upsert(session("alice"));
        store.upsert(oauth("bob"));
        store.upsert(Account::demo());
        store.set_active("oauth-bob").unwrap();
        store.save().unwrap();

        let loaded = AccountStore::load(&path).unwrap();
        assert_eq!(loaded.list(), store.list());
        assert_eq!(loaded.active().unwrap().id, "oauth-bob");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        // No stray temp files.
        let names: Vec<_> = std::fs::read_dir(path.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names.len(), 1);
    }

    #[test]
    fn active_switching_and_upsert_replace() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = AccountStore::load(&dir.path().join("a.toml")).unwrap();
        store.upsert(session("alice"));
        assert_eq!(
            store.active().unwrap().id,
            "session-alice",
            "first becomes active"
        );
        store.upsert(Account::demo());
        assert_eq!(store.active().unwrap().id, "session-alice");
        store.set_active("demo").unwrap();
        assert_eq!(store.active().unwrap().id, "demo");
        assert!(store.set_active("nope").is_err());
        assert_eq!(store.active().unwrap().id, "demo");

        let mut renamed = session("alice");
        renamed.label = "work".into();
        store.upsert(renamed);
        assert_eq!(store.list().len(), 2);
        assert_eq!(store.get("session-alice").unwrap().label, "work");
    }

    #[test]
    fn removing_the_active_account_falls_back() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = AccountStore::load(&dir.path().join("a.toml")).unwrap();
        store.upsert(session("alice"));
        store.upsert(Account::demo());
        store.set_active("demo").unwrap();
        store.remove("demo").unwrap();
        assert_eq!(store.active().unwrap().id, "session-alice");
        store.remove("session-alice").unwrap();
        assert!(store.active().is_none());
        assert!(store.remove("session-alice").is_err());
    }

    #[test]
    fn stale_active_id_is_ignored_on_load() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.toml");
        std::fs::write(&path, "active = \"gone\"\n[[accounts]]\nid = \"demo\"\nlabel = \"Demo\"\n[accounts.kind]\ntype = \"demo\"\n").unwrap();
        let store = AccountStore::load(&path).unwrap();
        assert!(store.active().is_none());
        assert_eq!(store.list().len(), 1);
    }

    #[test]
    fn summaries_mask_secrets_and_show_implicit_config() {
        let settings = Settings::default();
        let dir = tempfile::tempdir().unwrap();
        let mut store = AccountStore::load(&dir.path().join("a.toml")).unwrap();
        let rows = store.summaries(&settings);
        assert_eq!(rows.len(), 1);
        assert!(rows[0].implicit && rows[0].active);
        assert_eq!(rows[0].id, IMPLICIT_ID);

        store.upsert(session("alice"));
        store.upsert(oauth("bob"));
        let rows = store.summaries(&settings);
        let text = serde_json::to_string(&rows).unwrap();
        assert!(!text.contains("supersecretcookievalue"));
        assert!(!text.contains("refresh-token-abcdefgh"));
        assert!(text.contains("••••alue"));
        assert_eq!(mask("short"), "••••");
    }

    #[tokio::test]
    async fn build_provider_for_each_kind() {
        let settings = Settings::default();
        let demo = build_provider_for(Some(&Account::demo()), &settings, false);
        assert!(demo.demo);
        let old = build_provider_for(Some(&session("alice")), &settings, false);
        assert_eq!(old.provider.short_name(), "OLD REDDIT");
        let redlib = build_provider_for(
            Some(&Account::redlib("https://redlib.example").unwrap()),
            &settings,
            false,
        );
        assert_eq!(redlib.provider.short_name(), "REDLIB");
        let api = build_provider_for(Some(&oauth("bob")), &settings, false);
        assert_eq!(
            api.provider.short_name(),
            "LIVE",
            "a working OAuth provider, not the failing stub"
        );
        assert!(!api.demo);
        let forced = build_provider_for(Some(&session("alice")), &settings, true);
        assert!(forced.demo);
    }

    #[test]
    fn resolve_account_prefers_explicit_id() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = AccountStore::load(&dir.path().join("a.toml")).unwrap();
        store.upsert(session("alice"));
        store.upsert(Account::demo());
        assert_eq!(
            resolve_account(&store, None).unwrap().unwrap().id,
            "session-alice"
        );
        assert_eq!(
            resolve_account(&store, Some("demo")).unwrap().unwrap().id,
            "demo"
        );
        assert!(
            resolve_account(&store, Some(IMPLICIT_ID))
                .unwrap()
                .is_none()
        );
        assert!(resolve_account(&store, Some("missing")).is_err());
    }
}
