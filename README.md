<p align="center">
  <img src="assets/reddttytui-logo.png" alt="ReddTTYtui logo" width="220">
</p>

# ReddTTYtui

[![Build](https://github.com/profullstack/reddttytui/actions/workflows/build.yml/badge.svg)](https://github.com/profullstack/reddttytui/actions/workflows/build.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

> Profullstack fork of [TalhaAksoy/reddtty](https://github.com/TalhaAksoy/reddtty) (MIT). Thanks to Talha Aksoy for the original.

## TL;DR

A keyboard-first, mouse-friendly Reddit reader for the terminal, written in Rust
on [hqtui](https://hqtui.com).

- Feeds, post detail, nested comments and an image viewer: truecolor half-blocks
  everywhere (including over SSH, tmux and mosh), Kitty placeholders on Kitty/Ghostty
- Sources: Redlib, Old Reddit HTML, Reddit OAuth or offline demo data
- Local bookmarks, read state and filters; nothing is written to Reddit
- Mouse first-class: hover, click, double-click, right-click menus, middle-click,
  clickable status-bar hints and top-bar chips
- [OpenIcon](https://logicsrc.com/openicon) glyphs (Nerd Font with `NERD_FONT=1`,
  else Unicode, else ASCII) and the hqtui themes: HQ (default), Dracula, Nord,
  Tokyo Night, Gruvbox, Matrix, plus dark, light, Catppuccin, high contrast, mono
- Command palette

For the best icons, use a Nerd Font in your terminal and set `NERD_FONT=1`. For
OpenEmoji artwork in emoji glyphs, run `npx @profullstack/hqtui fonts install`.

Press `?` inside the app for all keys, or see [`docs/KEYBINDINGS.md`](docs/KEYBINDINGS.md).

> Not affiliated with Reddit. This project was built with AI assistance.

## Screenshots

![Feed](assets/screenshots/feed.png)

![Post detail and comments](assets/screenshots/post.png)

![Right-click menu](assets/screenshots/context.png)

![Catppuccin Mocha theme](assets/screenshots/theme-mocha.png)

## Install

**Prebuilt binary** (Linux x86_64, macOS ARM64) from
[Releases](https://github.com/TalhaAksoy/reddtty/releases/latest):

```bash
tar -xzf reddttytui-linux-x86_64.tar.gz
sudo install -m 0755 reddttytui /usr/local/bin/reddttytui
```

On macOS, if Gatekeeper blocks it: `xattr -d com.apple.quarantine ./reddttytui`

**From source** (Rust 1.89+):

```bash
git clone https://github.com/TalhaAksoy/reddtty.git
cd reddttytui
cargo install --path .
```

Try it without any setup:

```bash
reddttytui --demo
```

## Configuration

On first launch, `reddttytui` opens a picker with ready-made configs from
[`configs/`](configs/). You can change it later in the app with `S` (Settings),
no restart needed. Or install one from the repo:

```bash
make configs                              # choose interactively
make configs CONFIG=redlib-zanity.toml    # or pick one directly
```

The config lives at `~/.config/reddttytui/config.toml`
(Windows: `%APPDATA%\reddttytui\config.toml`). A minimal Redlib setup:

```toml
[general]
theme = "hq"            # hq | dark | light | latte | frappe | macchiato | mocha | high-contrast | mono | dracula | nord | tokyo-night | gruvbox | matrix

[images]
protocol = "auto"       # auto | kitty | halfblocks | disabled (iterm2/sixel fall back to halfblocks)

[provider]
type = "redlib"         # demo | redlib | old-reddit | reddit

[provider.html]
redlib_instance = "https://redlib.zanity.net"
allow_network = true    # HTML sources are off by default
```

Bookmarks, read state and filters are kept in `library.toml` next to the config.
For OAuth and source details see [`docs/API_ACCESS.md`](docs/API_ACCESS.md).

## Accounts & login

Save several sources and switch between them. Accounts live in
`~/.config/reddttytui/accounts.toml` (mode 0600; it holds refresh tokens and
cookies). Listings always mask secrets.

```bash
# Old Reddit with your own browser session: copy the `reddit_session` cookie from a
# logged-in old.reddit.com tab. Piping it keeps it out of your shell history.
pbpaste | reddttytui login session          # or: reddttytui login session --cookie '…'

# Reddit OAuth, only for an app Reddit already approved (new registrations closed 31 Oct 2026).
# Installed apps omit --secret. Default redirect: http://127.0.0.1:65010/reddit_callback
reddttytui login oauth --client-id XXXX [--secret YYYY] [--redirect-uri URI]
#   Waits for the redirect on localhost; over SSH, paste the redirected URL (or code) instead.

reddttytui login redlib https://redlib.example    # a Redlib instance you chose
reddttytui login demo                             # offline demo data

reddttytui accounts                 # list (* = active)
reddttytui accounts use session-alice
reddttytui accounts remove demo
reddttytui accounts whoami
reddttytui --account oauth-alice    # one session on another account
```

A session account sends its cookie on every Old Reddit request, so the home feed
is your subscribed front page. Logging in counts as consent to network access for
that source. With no saved account, `config.toml` and the `REDDTTY_REDDIT_*`
environment variables work as before (shown as the implicit `config` account).
See [`docs/API_ACCESS.md`](docs/API_ACCESS.md) for what each route means under
Reddit's terms.

## CLI

One binary; with no subcommand the TUI starts. Every read command takes `--json`.

```bash
reddttytui feed                      # active account's home feed
reddttytui feed r/rust --sort top --time week --limit 10
reddttytui feed popular --after '<cursor from the previous page>'
reddttytui post 1abcde               # id, t3_id or a permalink
reddttytui comments 1abcde --sort new
reddttytui search "async traits" --in rust
reddttytui --demo feed --json | jq '.posts[].title'
```

## MCP

`reddttytui mcp` is a stdio Model Context Protocol server (protocol 2025-06-18)
with read-only tools: `list_accounts`, `switch_account`, `get_feed`, `get_post`,
`get_comments`, `get_subreddit`, `search`.

```json
{ "mcpServers": { "reddttytui": { "command": "reddttytui", "args": ["mcp"] } } }
```

## API and web app (PWA)

```bash
reddttytui serve                     # http://127.0.0.1:8787/
reddttytui serve --host 0.0.0.0 --port 9000
```

`serve` hosts a JSON API under `/api` and an installable web app at `/` (feeds
with infinite scroll, posts with collapsible comments, account switcher with
add-account forms, dark/light themes). The app is embedded in the binary and
works at any port. On loopback there is no auth. Any other bind needs a bearer
token: `REDDTTYTUI_API_TOKEN`, or one generated on first use, saved as
`~/.config/reddttytui/api-token` and printed once together with an
`/#token=…` link that signs the browser in.

| Method | Route | Notes |
|---|---|---|
| GET | `/api/health` | `{ok, name, version, auth}`; open, for wrappers to poll |
| GET | `/api/source` | active provider, account and notices |
| GET | `/api/accounts` | masked list |
| POST | `/api/accounts/active` | `{id}` (`config` = config.toml) |
| DELETE | `/api/accounts/{id}` | |
| POST | `/api/login/oauth/begin` | `{client_id, client_secret?, redirect_uri?}` gives `{authorize_url, state, mode}` |
| GET | `/api/login/oauth/callback` | Reddit redirects here; completes the login, then sends you to `/` |
| POST | `/api/login/oauth/finish` | `{state, code}` with a pasted redirect URL or code |
| GET | `/api/login/oauth/status?state=` | `pending`, `done` or `error` |
| POST | `/api/login/session` | `{cookie}` |
| POST | `/api/login/redlib`, `/api/login/demo` | `{instance}` / no body |
| GET | `/api/feed?sub=&sort=&t=&after=&limit=` | `sub`: `home`, `popular` or a subreddit |
| GET | `/api/post/{id}`, `/api/comments/{id}?sort=` | |
| GET | `/api/subreddit/{name}` | |
| GET | `/api/search?q=&sub=&sort=&t=&after=&limit=` | |
| GET | `/api/media?url=` | image proxy for reddit/redd.it/imgur and your Redlib hosts |

For the server's own callback, register `http://127.0.0.1:8787/api/login/oauth/callback`
on your app, or give the app's existing loopback redirect URI and the server
listens on that port in the background.

## License

MIT
