//! Subcommand dispatch: CLI, MCP server and HTTP API / PWA.
//!
//! `main` calls [`dispatch`] first; `None` means "no subcommand, run the TUI".

pub mod mcp;

use std::io::{IsTerminal, Write};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};

use crate::accounts::{self, Account, AccountStore, login};
use crate::cli::{AccountsAction, Cli, Command, LoginMethod};
use crate::config::Settings;
use crate::models::{Comment, Post, PostContent};
use crate::service::{FeedOut, FeedQuery, SearchQuery, Service};
use crate::utils::text::{format_count, sanitize};
use crate::utils::time::relative_now;

/// Run the subcommand, if any. `None` means the caller should start the TUI.
pub async fn dispatch(cli: &Cli) -> Option<Result<()>> {
    let command = cli.command.as_ref()?;
    Some(run(cli, command).await)
}

/// Settings for non-TUI surfaces with the same session flags as the TUI.
pub fn load_settings(cli: &Cli) -> Result<(Settings, PathBuf)> {
    let path = match &cli.config {
        Some(path) => path.clone(),
        None => Settings::migrate_default_config().0,
    };
    let mut settings = Settings::load_checked(&path).settings;
    if let Some(provider) = cli.provider {
        settings.provider.kind = provider.into();
    }
    if let Some(instance) = &cli.redlib_instance {
        settings.provider.html.redlib_instance =
            crate::config::validate_html_base(instance).map_err(|e| anyhow!(e))?;
    }
    if cli.allow_network {
        settings.provider.html.allow_network = true;
    }
    Ok((settings, path))
}

/// Build the shared service for this process from the CLI flags.
pub fn build_service(cli: &Cli, settings: Settings) -> Result<Service> {
    if cli.demo
        && cli
            .provider
            .is_some_and(|p| p != crate::cli::ProviderArg::Demo)
    {
        bail!("--demo and --provider select different sources; choose one");
    }
    let store = AccountStore::load_default()?;
    // --provider means "use config.toml + this provider", not a saved account.
    let pinned = if cli.provider.is_some() {
        Some(accounts::IMPLICIT_ID)
    } else {
        cli.account.as_deref()
    };
    let service = Service::new(settings, store, pinned, cli.demo)?;
    crate::utils::text::set_plain_names(service.provider().plain_names());
    Ok(service)
}

async fn run(cli: &Cli, command: &Command) -> Result<()> {
    let (settings, config_path) = load_settings(cli)?;
    match command {
        Command::Login { method } => login_command(cli, method, settings, &config_path).await,
        Command::Accounts { action } => {
            let service = build_service(cli, settings)?;
            accounts_command(&service, action.as_ref())
        }
        Command::Reply { id, text, json } => {
            let service = build_service(cli, settings)?;
            let parent = reply_parent(id);
            let text = text_or_stdin(text.as_deref())?;
            let comment = service.provider().submit_comment(&parent, &text).await?;
            if *json {
                println!("{}", serde_json::to_string_pretty(&comment)?);
            } else {
                println!("Replied to {parent} as t1_{}", comment.id);
            }
            Ok(())
        }
        Command::Submit {
            sub,
            title,
            url,
            text,
            json,
        } => {
            let service = build_service(cli, settings)?;
            let body = match (url, text) {
                (Some(_), _) => String::new(),
                (None, Some(text)) => text_or_stdin(Some(text))?,
                (None, None) => String::new(),
            };
            let post = crate::providers::NewPost {
                subreddit: sub.clone(),
                title: title.clone(),
                url: url.clone(),
                body,
            };
            let created = service.provider().submit_post(&post).await?;
            if *json {
                println!(
                    "{}",
                    serde_json::json!({ "id": created.id, "url": created.url })
                );
            } else {
                println!("{}", created.url);
            }
            Ok(())
        }
        Command::Groups { query, limit, json } => {
            let service = build_service(cli, settings)?;
            let groups = service
                .discover_groups(&query.join(" "), Some(*limit))
                .await?;
            if *json {
                println!("{}", serde_json::to_string_pretty(&groups)?);
            } else if groups.is_empty() {
                println!("No groups match.");
            } else {
                for g in &groups {
                    let mark = if g.joined { "✓" } else { " " };
                    let detail = if g.kind == "hierarchy" {
                        "all groups".to_string()
                    } else {
                        g.description.clone()
                    };
                    println!("{mark} {:<32} {}", g.name, sanitize(&detail));
                }
                eprintln!("join one: reddttytui join <group>   read one: reddttytui feed <group>");
            }
            Ok(())
        }
        Command::Join { group } | Command::Leave { group } => {
            let on = matches!(&cli.command, Some(Command::Join { .. }));
            let service = build_service(cli, settings)?;
            service.join_group(group, on).await?;
            println!("{} {group}", if on { "Joined" } else { "Left" });
            Ok(())
        }
        Command::Subs { json } => {
            let service = build_service(cli, settings)?;
            let subs = service.subscriptions().await?;
            if *json {
                println!("{}", serde_json::to_string_pretty(&subs)?);
            } else if subs.is_empty() {
                println!("No subscriptions (is a signed-in account active? `reddttytui accounts`)");
            } else {
                for name in &subs {
                    println!("{}", crate::utils::text::community(name));
                }
                eprintln!(
                    "{} subscriptions · {}",
                    subs.len(),
                    service.info().account.display
                );
            }
            Ok(())
        }
        Command::Feed {
            sub,
            sort,
            time,
            limit,
            after,
            json,
        } => {
            let service = build_service(cli, settings)?;
            let page = service
                .feed(FeedQuery {
                    sub: sub.clone(),
                    sort: sort.clone(),
                    time: time.clone(),
                    after: after.clone(),
                    limit: Some(*limit),
                })
                .await?;
            print_feed(&page, *json)
        }
        Command::Search {
            query,
            sub,
            sort,
            limit,
            json,
        } => {
            let service = build_service(cli, settings)?;
            let page = service
                .search(SearchQuery {
                    query: query.join(" "),
                    sub: sub.clone(),
                    sort: sort.clone(),
                    limit: Some(*limit),
                    ..Default::default()
                })
                .await?;
            print_feed(&page, *json)
        }
        Command::Post { id, json } => {
            let service = build_service(cli, settings)?;
            let post = service.post(id).await?;
            if *json {
                println!("{}", serde_json::to_string_pretty(&post)?);
            } else {
                print_post(&post);
            }
            Ok(())
        }
        Command::Comments { id, sort, json } => {
            let service = build_service(cli, settings)?;
            let comments = service.comments(id, sort.as_deref()).await?;
            if *json {
                println!("{}", serde_json::to_string_pretty(&comments)?);
            } else if comments.is_empty() {
                println!("(no comments)");
            } else {
                let mut out = String::new();
                for comment in &comments {
                    render_comment(comment, 0, &mut out);
                }
                print!("{out}");
            }
            Ok(())
        }
        Command::Mcp => {
            let service = Arc::new(build_service(cli, settings)?);
            mcp::serve(service).await
        }
        Command::Serve {
            host,
            port,
            public,
            footer,
        } => {
            if let Some(path) = footer {
                let html = std::fs::read_to_string(path)
                    .with_context(|| format!("could not read footer {}", path.display()))?;
                crate::server::set_footer(html);
            }
            let service = if *public {
                Arc::new(Service::public(settings)?)
            } else {
                Arc::new(build_service(cli, settings)?)
            };
            crate::server::serve(service, host, *port).await
        }
        Command::Pair {
            web,
            no_qr,
            yes,
            link,
        } => {
            if *link {
                pair_command(cli, &settings, web.as_deref(), *no_qr)
            } else {
                device_pair_command(cli, &settings, web.as_deref(), *no_qr, *yes).await
            }
        }
    }
}

/// Web app base URL: --web, then REDDTTYTUI_WEB_URL, then config `web.url`,
/// then the public instance.
fn web_url(flag: Option<&str>, settings: &Settings) -> String {
    let env = std::env::var("REDDTTYTUI_WEB_URL").ok();
    [
        flag.map(str::to_string),
        env,
        Some(settings.web.url.clone()),
    ]
    .into_iter()
    .flatten()
    .map(|u| u.trim().to_string())
    .find(|u| !u.is_empty())
    .unwrap_or_else(|| crate::pairing::DEFAULT_WEB_URL.to_string())
}

fn pair_command(cli: &Cli, settings: &Settings, web: Option<&str>, no_qr: bool) -> Result<()> {
    let store = AccountStore::load_default()?;
    let account = accounts::resolve_account(&store, cli.account.as_deref())?.ok_or_else(|| {
        anyhow!(
            "no saved account to pair. Sign in first (`reddttytui login session` or `reddttytui login oauth`), or pick one with --account <id> (see `reddttytui accounts list`)."
        )
    })?;
    let paired = crate::pairing::PairedAccount::from_account(&account)?;
    let link = crate::pairing::pair_url(&web_url(web, settings), &crate::pairing::seal(&paired)?)?;
    eprintln!("Pairing {} ({})", account.display(), account.id);
    eprintln!();
    eprintln!("WARNING: this link is a credential. Anyone who has it can read Reddit as");
    eprintln!("this account until the session is revoked on Reddit (log out everywhere,");
    eprintln!("or revoke the app at reddit.com/prefs/apps). Do not paste it into chats,");
    eprintln!("issues or screenshots. Open it only on a device you trust.");
    eprintln!();
    if !no_qr && std::io::stdout().is_terminal() {
        match crate::pairing::qr_lines(&link) {
            Some(lines) => {
                for line in lines {
                    println!("{line}");
                }
                println!();
            }
            None => eprintln!("(The link is too long for a scannable QR code; copy it instead.)"),
        }
    }
    println!("{link}");
    eprintln!();
    eprintln!("The web app keeps the account in that browser only (localStorage). Remove it");
    eprintln!("there with the trash button in the account switcher.");
    Ok(())
}

/// `reddttytui pair`: the device flow. See `crate::device_pair`.
async fn device_pair_command(
    cli: &Cli,
    settings: &Settings,
    web: Option<&str>,
    no_qr: bool,
    yes: bool,
) -> Result<()> {
    let store = AccountStore::load_default()?;
    let account = accounts::resolve_account(&store, cli.account.as_deref())?.ok_or_else(|| {
        anyhow!(
            "no saved account to pair. Sign in first (`reddttytui login session` or `reddttytui login oauth`), or pick one with --account <id> (see `reddttytui accounts list`)."
        )
    })?;
    let paired = crate::pairing::PairedAccount::from_account(&account)?;
    let base = web_url(web, settings).trim_end_matches('/').to_string();
    let http = reqwest::Client::builder()
        .user_agent(settings.reddit.user_agent.clone())
        .timeout(std::time::Duration::from_secs(20))
        .build()?;
    let post = |path: &'static str, body: serde_json::Value| {
        let http = http.clone();
        let url = format!("{base}/api/pair/{path}");
        async move {
            let response = http
                .post(&url)
                .json(&body)
                .send()
                .await
                .with_context(|| format!("could not reach {url}"))?;
            let status = response.status();
            let value: serde_json::Value = response.json().await.unwrap_or_default();
            if !status.is_success() {
                bail!(
                    "{}",
                    value["error"].as_str().unwrap_or("pairing request failed")
                );
            }
            Ok::<_, anyhow::Error>(value)
        }
    };

    let started = post("start", serde_json::json!({})).await?;
    let device_code = started["device_code"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let user_code = started["user_code"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let interval = started["interval"].as_u64().unwrap_or(2).max(1);
    let expires = started["expires_in"].as_u64().unwrap_or(600);
    if device_code.is_empty() || user_code.is_empty() {
        bail!("the web app did not start a pairing; is {base} a reddttytui server?");
    }
    let short = base
        .trim_start_matches("https://")
        .trim_start_matches("http://");
    let tty = std::io::stdout().is_terminal();
    let (b, d, r) = if tty {
        ("\x1b[1m", "\x1b[2m", "\x1b[0m")
    } else {
        ("", "", "")
    };
    println!();
    println!("  Pair {b}{}{r} with a browser", account.display());
    println!();
    println!("  1. Open   {b}{short}/pair{r}");
    println!("  2. Enter  {b}{user_code}{r}");
    println!();
    if !no_qr
        && tty
        && let Some(lines) = crate::pairing::qr_lines(&format!("{base}/pair?code={user_code}"))
    {
        println!("  {d}or scan:{r}");
        for line in lines {
            println!("  {line}");
        }
        println!();
    }
    eprintln!(
        "  {d}Waiting for the browser… (code expires in {} min, Ctrl+C to cancel){r}",
        expires / 60
    );

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(expires);
    let (browser_key, fingerprint) = loop {
        if std::time::Instant::now() > deadline {
            bail!("the code expired; run `reddttytui pair` again");
        }
        tokio::time::sleep(std::time::Duration::from_secs(interval)).await;
        let poll = post(
            "cli-poll",
            serde_json::json!({ "device_code": device_code }),
        )
        .await?;
        match poll["status"].as_str() {
            Some("claimed") => {
                break (
                    poll["browser_key"].as_str().unwrap_or_default().to_string(),
                    poll["fingerprint"].as_str().unwrap_or_default().to_string(),
                );
            }
            Some("expired") => bail!("the code expired; run `reddttytui pair` again"),
            _ => {}
        }
    };

    eprintln!();
    eprintln!("  A browser entered the code. It shows:  {b}{fingerprint}{r}");
    if !yes {
        let answer = read_line_from_stdin("  Send your account to it? [Y/n] ").await?;
        if answer.to_ascii_lowercase().starts_with('n') {
            let _ = post("deny", serde_json::json!({ "device_code": device_code })).await;
            bail!("pairing cancelled; nothing was sent");
        }
    }
    let sealed = crate::device_pair::seal_for(&browser_key, &user_code, &paired)?;
    let mut body = serde_json::to_value(&sealed)?;
    body["device_code"] = serde_json::json!(device_code);
    post("complete", body).await?;
    eprintln!();
    eprintln!("  {b}Paired.{r} The account is now in that browser only, encrypted end to end;");
    eprintln!("  the server relayed ciphertext and has already forgotten it. Remove it there");
    eprintln!("  from the account menu; log out of Reddit to revoke it everywhere.");
    Ok(())
}

/// A login before the TUI ever ran must not trigger the first-run setup
/// screen, so make sure a default config file exists.
fn ensure_config(path: &std::path::Path) {
    if !path.exists() {
        let _ = Settings::default().write_new(path);
    }
}

async fn read_line_from_stdin(prompt: &str) -> Result<String> {
    if std::io::stdin().is_terminal() {
        eprint!("{prompt}");
        let _ = std::io::stderr().flush();
    }
    // A detached std thread, not tokio's stdin: an abandoned tokio stdin read
    // would keep the runtime (and the process) alive after the login is done.
    let (tx, rx) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        let result = std::io::stdin().read_line(&mut line).map(|_| line);
        let _ = tx.send(result);
    });
    let line = rx
        .await
        .map_err(|_| anyhow!("stdin reader stopped"))?
        .context("could not read stdin")?;
    Ok(line.trim().to_string())
}

async fn login_command(
    cli: &Cli,
    method: &LoginMethod,
    settings: Settings,
    config_path: &std::path::Path,
) -> Result<()> {
    let account = match method {
        LoginMethod::Oauth {
            client_id,
            secret,
            redirect_uri,
            paste,
            timeout,
        } => {
            oauth_cli(
                client_id,
                secret.as_deref(),
                redirect_uri.as_deref(),
                *paste,
                *timeout,
                &settings,
            )
            .await?
        }
        LoginMethod::Session { cookie } => {
            let cookie = match cookie {
                Some(cookie) => cookie.clone(),
                None => {
                    read_line_from_stdin(
                        "Paste your old.reddit.com `reddit_session` cookie (or the whole Cookie header): ",
                    )
                    .await?
                }
            };
            eprintln!("Checking the session with old.reddit.com…");
            login::session_login(&cookie, &settings).await?
        }
        LoginMethod::Redlib { instance } => Account::redlib(instance)?,
        LoginMethod::Pit { token, anonymous } => {
            use crate::accounts::pit_login;
            if *anonymous {
                pit_login::anonymous()
            } else if let Some(token) = token {
                pit_login::token_login(token).await?
            } else if let Some(token) = pit_login::pitnews_cli_token() {
                eprintln!("Using the token `pitnews login` saved.");
                pit_login::token_login(&token).await?
            } else {
                let device = pit_login::device_start().await?;
                eprintln!(
                    "\nSign in with CoinPay:\n\n  1. Open  {}\n  2. Enter {}\n\nWaiting…",
                    device.verification_uri, device.user_code
                );
                pit_login::device_finish(device).await?
            }
        }
        LoginMethod::Demo => Account::demo(),
    };
    let store = AccountStore::load_default()?;
    let service = Service::new(settings, store, None, cli.demo)?;
    let summary = service.add(account)?;
    ensure_config(config_path);
    println!(
        "Added {} (id `{}`), now active.",
        summary.display, summary.id
    );
    Ok(())
}

async fn oauth_cli(
    client_id: &str,
    secret: Option<&str>,
    redirect_uri: Option<&str>,
    paste: bool,
    timeout: u64,
    settings: &Settings,
) -> Result<Account> {
    let flow = login::oauth_begin(client_id, secret, redirect_uri);
    eprintln!(
        "Open this URL, approve access, and come back:\n\n  {}\n",
        flow.authorize_url
    );
    if !paste && std::io::stdout().is_terminal() {
        let _ = crate::utils::browser::open_url(&flow.authorize_url);
    }
    let code = if paste {
        read_line_from_stdin("Paste the redirected URL (or just the code): ").await?
    } else {
        eprintln!(
            "Waiting for the redirect to {} … (over SSH, paste the redirected URL here instead)",
            flow.redirect_uri
        );
        let wait = login::oauth_wait_localhost(&flow, Duration::from_secs(timeout));
        let pasted = read_line_from_stdin("");
        tokio::pin!(wait);
        tokio::pin!(pasted);
        tokio::select! {
            caught = &mut wait => match caught {
                Ok(code) => code,
                Err(error) => {
                    eprintln!("Localhost listener: {error:#}");
                    pasted.await?
                }
            },
            line = &mut pasted => line?,
        }
    };
    eprintln!("Exchanging the code with Reddit…");
    login::oauth_finish(&flow, &code, settings).await
}

fn accounts_command(service: &Service, action: Option<&AccountsAction>) -> Result<()> {
    match action {
        None | Some(AccountsAction::List { json: false }) => {
            for row in service.accounts() {
                println!(
                    "{} {:<28} {:<14} {}{}",
                    if row.active { "*" } else { " " },
                    row.id,
                    row.kind_label,
                    row.display,
                    row.detail
                        .as_deref()
                        .map(|d| format!("  ({d})"))
                        .unwrap_or_default()
                );
            }
            Ok(())
        }
        Some(AccountsAction::List { json: true }) => {
            println!("{}", serde_json::to_string_pretty(&service.accounts())?);
            Ok(())
        }
        Some(AccountsAction::Use { id }) => {
            let summary = service.switch(id)?;
            println!("Active account: {} (`{}`)", summary.display, summary.id);
            Ok(())
        }
        Some(AccountsAction::Remove { id }) => {
            service.remove(id)?;
            println!(
                "Removed `{id}`. Active: {}",
                service.active_summary().display
            );
            Ok(())
        }
        Some(AccountsAction::Whoami { json }) => {
            let info = service.info();
            if *json {
                println!("{}", serde_json::to_string_pretty(&info)?);
            } else {
                println!(
                    "{} (`{}`) via {}",
                    info.account.display, info.account.id, info.provider
                );
            }
            Ok(())
        }
    }
}

fn print_feed(page: &FeedOut, json: bool) -> Result<()> {
    if json {
        println!("{}", serde_json::to_string_pretty(page)?);
        return Ok(());
    }
    println!("{} · {}", page.feed, page.sort.label());
    if page.posts.is_empty() {
        println!("(no posts)");
    }
    for post in &page.posts {
        println!(
            "{:>6} ↑ {:>5} 💬  {}  {}",
            format_count(post.score),
            format_count(post.num_comments as i64),
            crate::utils::text::community(&sanitize(&post.subreddit)),
            sanitize(&post.title)
        );
        println!(
            "                 {} · {} · {} · {}",
            post.id,
            crate::utils::text::user(&sanitize(&post.author)),
            relative_now(post.created_utc),
            post.content.kind_label()
        );
    }
    if let Some(after) = &page.after {
        println!("\nmore: --after '{after}'");
    }
    Ok(())
}

fn post_url(post: &Post) -> Option<String> {
    match &post.content {
        PostContent::Image { url }
        | PostContent::Link { url, .. }
        | PostContent::Video { url, .. } => Some(url.clone()),
        PostContent::Gallery { items } => items.first().map(|i| i.url.clone()),
        _ => None,
    }
}

fn print_post(post: &Post) {
    println!("{}", sanitize(&post.title));
    println!(
        "{} · {} · {} · {} points · {} comments · {}",
        crate::utils::text::community(&sanitize(&post.subreddit)),
        crate::utils::text::user(&sanitize(&post.author)),
        relative_now(post.created_utc),
        format_count(post.score),
        post.num_comments,
        post.content.kind_label()
    );
    if let Some(url) = post_url(post) {
        println!("{}", sanitize(&url));
    }
    if let Some(link) = post.reddit_url() {
        println!("{}", sanitize(&link));
    }
    if !post.body.trim().is_empty() {
        println!("\n{}", sanitize(&post.body));
    }
}

fn render_comment(comment: &Comment, depth: usize, out: &mut String) {
    let pad = "  ".repeat(depth);
    if comment.is_more {
        out.push_str(&format!("{pad}[+{} more replies]\n", comment.more_count));
        return;
    }
    out.push_str(&format!(
        "{pad}{} · {} points · {}\n",
        crate::utils::text::user(&sanitize(&comment.author)),
        format_count(comment.score),
        relative_now(comment.created_utc)
    ));
    for line in sanitize(&comment.body).lines() {
        out.push_str(&format!("{pad}  {line}\n"));
    }
    out.push('\n');
    for reply in &comment.replies {
        render_comment(reply, depth + 1, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comment_tree_renders_with_indentation() {
        let mut parent = Comment::new("a", "alice", "hello");
        parent.replies.push(Comment::new("b", "bob", "hi\nthere"));
        parent.replies.push(Comment::more("m", 3, vec![]));
        let mut out = String::new();
        render_comment(&parent, 0, &mut out);
        assert!(out.contains("u/alice"));
        assert!(out.contains("  u/bob"));
        assert!(out.contains("    there"));
        assert!(out.contains("  [+3 more replies]"));
    }
}

/// `abc` and `t3_abc` are posts, `t1_xyz` a comment.
fn reply_parent(id: &str) -> String {
    let id = id.trim();
    if id.starts_with("t1_") || id.starts_with("t3_") {
        id.to_string()
    } else {
        format!("t3_{id}")
    }
}

/// The given text, or stdin when it is absent or `-`.
fn text_or_stdin(text: Option<&str>) -> anyhow::Result<String> {
    match text {
        Some(text) if text != "-" => Ok(text.to_string()),
        _ => {
            use std::io::Read;
            let mut buffer = String::new();
            std::io::stdin().read_to_string(&mut buffer)?;
            Ok(buffer)
        }
    }
}

#[cfg(test)]
mod write_tests {
    use super::reply_parent;

    #[test]
    fn bare_ids_are_posts_and_prefixed_ids_pass_through() {
        assert_eq!(reply_parent("abc"), "t3_abc");
        assert_eq!(reply_parent("t3_abc"), "t3_abc");
        assert_eq!(reply_parent("t1_xyz"), "t1_xyz");
    }
}
