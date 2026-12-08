use std::path::PathBuf;

use clap::{Parser, Subcommand, ValueEnum};

use crate::config::{ImageProtocolSetting, ProviderKind};

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum ThemeArg {
    Hq,
    Dark,
    Light,
    #[value(alias = "catppuccin-latte")]
    Latte,
    #[value(alias = "catppuccin-frappe")]
    Frappe,
    #[value(alias = "catppuccin-macchiato")]
    Macchiato,
    #[value(alias = "catppuccin-mocha")]
    Mocha,
    #[value(alias = "high-contrast")]
    HighContrast,
    #[value(alias = "mono", alias = "monochrome")]
    Mono,
    Dracula,
    Nord,
    #[value(alias = "tokyo-night")]
    TokyoNight,
    Gruvbox,
    Matrix,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum ProtocolArg {
    Auto,
    Kitty,
    Iterm2,
    Sixel,
    Halfblocks,
    Disabled,
}

impl From<ProtocolArg> for ImageProtocolSetting {
    fn from(value: ProtocolArg) -> Self {
        match value {
            ProtocolArg::Auto => Self::Auto,
            ProtocolArg::Kitty => Self::Kitty,
            ProtocolArg::Iterm2 => Self::Iterm2,
            ProtocolArg::Sixel => Self::Sixel,
            ProtocolArg::Halfblocks => Self::Halfblocks,
            ProtocolArg::Disabled => Self::Disabled,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum ProviderArg {
    Auto,
    Demo,
    Reddit,
    OldReddit,
    Redlib,
}

impl From<ProviderArg> for ProviderKind {
    fn from(value: ProviderArg) -> Self {
        match value {
            ProviderArg::Auto => Self::Auto,
            ProviderArg::Demo => Self::Demo,
            ProviderArg::Reddit => Self::Reddit,
            ProviderArg::OldReddit => Self::OldReddit,
            ProviderArg::Redlib => Self::Redlib,
        }
    }
}

#[derive(Debug, Parser)]
#[command(
    name = "reddttytui",
    version,
    about = "A modern, image-capable Reddit reader for the terminal",
    long_about = "ReddTTYtui is a keyboard-first terminal Reddit reader. It runs on synthetic demo data unless Reddit OAuth credentials are configured. It is not affiliated with Reddit.",
    disable_help_subcommand = true
)]
pub struct Cli {
    /// Use the embedded demo data (works offline, no Reddit credentials).
    #[arg(long, global = true)]
    pub demo: bool,

    /// Select the content source for this session.
    #[arg(long, value_enum, value_name = "PROVIDER", global = true)]
    pub provider: Option<ProviderArg>,

    /// Base URL of the Redlib instance to use (with --provider redlib).
    #[arg(long, value_name = "URL", global = true)]
    pub redlib_instance: Option<String>,

    /// Explicitly allow network requests for HTML providers for this session.
    #[arg(long, global = true)]
    pub allow_network: bool,

    /// Open a subreddit directly (accepts rust, r/rust or a reddit.com URL).
    #[arg(short = 'r', long, value_name = "NAME")]
    pub subreddit: Option<String>,

    /// Initial feed sort: best, hot, new, top, rising or controversial.
    #[arg(short = 's', long, value_name = "SORT")]
    pub sort: Option<String>,

    /// Start with dark, light, or a Catppuccin theme (latte, frappe, macchiato, mocha).
    #[arg(long, value_enum, value_name = "THEME")]
    pub theme: Option<ThemeArg>,

    /// Disable all terminal image rendering for this session.
    #[arg(long)]
    pub no_images: bool,

    /// Force the monochrome theme for this session (also honours NO_COLOR).
    #[arg(long)]
    pub no_color: bool,

    /// Override the terminal image protocol for this session.
    #[arg(long, value_enum, value_name = "PROTOCOL")]
    pub images_protocol: Option<ProtocolArg>,

    /// Print terminal, image and configuration diagnostics (no secrets).
    #[arg(long)]
    pub diagnostics: bool,

    /// Use a specific configuration file instead of the default location.
    #[arg(long, value_name = "PATH", global = true)]
    pub config: Option<PathBuf>,

    /// Use a saved account for this session (see: reddttytui accounts list).
    #[arg(long, value_name = "ID", global = true)]
    pub account: Option<String>,

    /// Run a command instead of the terminal UI.
    #[command(subcommand)]
    pub command: Option<Command>,
}

/// Non-TUI surfaces: CLI, MCP server and HTTP API / PWA.
#[derive(Debug, Subcommand)]
pub enum Command {
    /// Add an account (Reddit OAuth, Old Reddit session, Redlib or demo).
    Login {
        #[command(subcommand)]
        method: LoginMethod,
    },
    /// List, switch or remove saved accounts.
    Accounts {
        #[command(subcommand)]
        action: Option<AccountsAction>,
    },
    /// List the signed-in account's subscribed subreddits.
    Subs {
        #[arg(long)]
        json: bool,
    },
    /// Print a feed: home (default), popular, or a subreddit.
    Feed {
        /// r/rust, rust, popular or home.
        #[arg(value_name = "SUBREDDIT")]
        sub: Option<String>,
        /// best, hot, new, top, rising or controversial.
        #[arg(short = 's', long)]
        sort: Option<String>,
        /// Time range for top: hour, day, week, month, year, all.
        #[arg(short = 't', long)]
        time: Option<String>,
        #[arg(short = 'n', long, default_value_t = 25)]
        limit: u32,
        /// Pagination cursor from a previous page.
        #[arg(long)]
        after: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Print one post.
    Post {
        id: String,
        #[arg(long)]
        json: bool,
    },
    /// Print a post's comment tree.
    Comments {
        id: String,
        /// best, top, new, controversial or old.
        #[arg(short = 's', long)]
        sort: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Reply to a post or comment as the signed-in account.
    Reply {
        /// A post id (`abc`, `t3_abc`) or a comment (`t1_xyz`).
        id: String,
        /// The reply (Markdown). Omit or pass `-` to read it from stdin.
        text: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Create a post as the signed-in account.
    Submit {
        /// r/rust or rust.
        #[arg(value_name = "SUBREDDIT")]
        sub: String,
        title: String,
        /// Make a link post to this URL.
        #[arg(long, conflicts_with = "text")]
        url: Option<String>,
        /// Self text (Markdown). Pass `-` to read it from stdin.
        #[arg(long)]
        text: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// pit.world groups to join: 10 suggestions, or matches for a query.
    Groups {
        #[arg(num_args = 0..)]
        query: Vec<String>,
        #[arg(short = 'n', long, default_value_t = 10)]
        limit: u32,
        #[arg(long)]
        json: bool,
    },
    /// Join a pit.world group (subscribe on the server).
    Join { group: String },
    /// Leave a pit.world group.
    Leave { group: String },
    /// Search posts (all of Reddit or one subreddit).
    Search {
        #[arg(required = true, num_args = 1..)]
        query: Vec<String>,
        #[arg(short = 'r', long = "in", value_name = "SUBREDDIT")]
        sub: Option<String>,
        #[arg(short = 's', long)]
        sort: Option<String>,
        #[arg(short = 'n', long, default_value_t = 25)]
        limit: u32,
        #[arg(long)]
        json: bool,
    },
    /// Run a Model Context Protocol server on stdio.
    Mcp,
    /// Serve the JSON API and the installable web app (PWA).
    Serve {
        #[arg(long, default_value = "127.0.0.1")]
        host: String,
        #[arg(long, default_value_t = 8787)]
        port: u16,
        /// Run as a shared public instance: read-only, Arctic Shift archive,
        /// account and login routes disabled.
        #[arg(long)]
        public: bool,
        /// HTML fragment appended to the web app's page (public instance
        /// footers: Profullstack webring row, then the pit.world footer).
        #[arg(long, value_name = "FILE")]
        footer: Option<std::path::PathBuf>,
    },
    /// Use this account in a browser: shows a short code to enter at
    /// <web app>/pair, then sends the account end to end encrypted.
    ///
    /// Pairs the active account, or the one given with --account. Works like
    /// a device login: open the page, type the code, confirm here.
    Pair {
        /// Web app base URL [default: REDDTTYTUI_WEB_URL, then config
        /// `web.url`, then https://reddttytui.pwa.pit.world].
        #[arg(long, value_name = "URL")]
        web: Option<String>,
        /// Do not print the QR code.
        #[arg(long)]
        no_qr: bool,
        /// Send to the first browser that enters the code, without asking.
        #[arg(long, short = 'y')]
        yes: bool,
        /// Old offline mode: print a long self-contained link instead.
        #[arg(long)]
        link: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum LoginMethod {
    /// Reddit OAuth with your approved app's client id (authorization code).
    Oauth {
        #[arg(long)]
        client_id: String,
        /// Client secret (omit for installed apps).
        #[arg(long)]
        secret: Option<String>,
        /// Redirect URI registered on the app.
        #[arg(long)]
        redirect_uri: Option<String>,
        /// Do not listen on localhost; paste the redirected URL or code instead.
        #[arg(long)]
        paste: bool,
        /// Seconds to wait for the localhost redirect.
        #[arg(long, default_value_t = 300)]
        timeout: u64,
    },
    /// Old Reddit with your own browser session cookie (reddit_session).
    Session {
        /// Cookie value or full Cookie header; read from stdin when omitted.
        #[arg(long)]
        cookie: Option<String>,
    },
    /// A Redlib instance you chose (no login; enables network for it).
    Redlib { instance: String },
    /// pit.world groups (newsgroups at social.<name>.pit.world). Signs in
    /// with CoinPay (device code; works over ssh), reuses a `pitnews login`
    /// token, or takes one made at /settings.
    Pit {
        /// A `pn_` token from /settings.
        #[arg(long, conflicts_with = "anonymous")]
        token: Option<String>,
        /// Read without an account (posting stays off).
        #[arg(long)]
        anonymous: bool,
    },
    /// The embedded demo data.
    Demo,
}

#[derive(Debug, Subcommand)]
pub enum AccountsAction {
    /// List accounts (secrets masked).
    List {
        #[arg(long)]
        json: bool,
    },
    /// Make an account active.
    Use { id: String },
    /// Remove an account.
    Remove { id: String },
    /// Show the active account.
    Whoami {
        #[arg(long)]
        json: bool,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_common_flags() {
        let cli = Cli::try_parse_from([
            "reddttytui",
            "--demo",
            "--subreddit",
            "rust",
            "--sort",
            "new",
            "--theme",
            "light",
            "--no-images",
        ])
        .unwrap();
        assert!(cli.demo);
        assert_eq!(cli.subreddit.as_deref(), Some("rust"));
        assert_eq!(cli.sort.as_deref(), Some("new"));
        assert_eq!(cli.theme, Some(ThemeArg::Light));
        assert!(cli.no_images);
        assert!(cli.provider.is_none());
    }

    #[test]
    fn parses_allow_network() {
        let cli = Cli::try_parse_from(["reddttytui", "--allow-network"]).unwrap();
        assert!(cli.allow_network);
    }

    #[test]
    fn parses_no_color() {
        let cli = Cli::try_parse_from(["reddttytui", "--no-color"]).unwrap();
        assert!(cli.no_color);
    }

    #[test]
    fn parses_catppuccin_theme() {
        let cli = Cli::try_parse_from(["reddttytui", "--theme", "mocha"]).unwrap();
        assert_eq!(cli.theme, Some(ThemeArg::Mocha));
    }

    #[test]
    fn parses_provider_flags() {
        let cli = Cli::try_parse_from([
            "reddttytui",
            "--provider",
            "old-reddit",
            "--redlib-instance",
            "https://redlib.example",
        ])
        .unwrap();
        assert_eq!(cli.provider, Some(ProviderArg::OldReddit));
        assert_eq!(
            cli.redlib_instance.as_deref(),
            Some("https://redlib.example")
        );
        assert_eq!(
            ProviderKind::from(ProviderArg::Redlib),
            ProviderKind::Redlib
        );
    }

    #[test]
    fn parses_subcommands_and_global_flags() {
        let cli = Cli::try_parse_from([
            "reddttytui",
            "feed",
            "r/rust",
            "--sort",
            "new",
            "--json",
            "--demo",
        ])
        .unwrap();
        assert!(cli.demo);
        match cli.command {
            Some(Command::Feed {
                sub,
                sort,
                json,
                limit,
                ..
            }) => {
                assert_eq!(sub.as_deref(), Some("r/rust"));
                assert_eq!(sort.as_deref(), Some("new"));
                assert!(json);
                assert_eq!(limit, 25);
            }
            other => panic!("unexpected {other:?}"),
        }
        let cli = Cli::try_parse_from(["reddttytui", "--account", "demo", "accounts", "use", "x"])
            .unwrap();
        assert_eq!(cli.account.as_deref(), Some("demo"));
        assert!(matches!(
            cli.command,
            Some(Command::Accounts {
                action: Some(AccountsAction::Use { .. })
            })
        ));
        let cli = Cli::try_parse_from(["reddttytui", "serve", "--port", "9000"]).unwrap();
        assert!(matches!(
            cli.command,
            Some(Command::Serve { port: 9000, .. })
        ));
        let cli = Cli::try_parse_from([
            "reddttytui",
            "login",
            "oauth",
            "--client-id",
            "abc",
            "--paste",
        ])
        .unwrap();
        assert!(matches!(
            cli.command,
            Some(Command::Login {
                method: LoginMethod::Oauth { paste: true, .. }
            })
        ));
        assert!(
            Cli::try_parse_from(["reddttytui"])
                .unwrap()
                .command
                .is_none()
        );
    }

    #[test]
    fn parses_pair() {
        let cli = Cli::try_parse_from(["reddttytui", "pair", "--account", "session-x", "--no-qr"])
            .unwrap();
        assert_eq!(cli.account.as_deref(), Some("session-x"));
        assert!(matches!(
            cli.command,
            Some(Command::Pair {
                web: None,
                no_qr: true,
                ..
            })
        ));
        let cli =
            Cli::try_parse_from(["reddttytui", "pair", "--web", "https://example.com"]).unwrap();
        assert!(matches!(
            cli.command,
            Some(Command::Pair { web: Some(_), .. })
        ));
    }

    #[test]
    fn protocol_mapping() {
        assert_eq!(
            ImageProtocolSetting::from(ProtocolArg::Iterm2),
            ImageProtocolSetting::Iterm2
        );
        assert_eq!(
            ImageProtocolSetting::from(ProtocolArg::Disabled),
            ImageProtocolSetting::Disabled
        );
    }
}
