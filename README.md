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
- Reply, comment and post from the TUI (`c`, or Space for the actions menu) or the CLI
  (`reddttytui reply`, `reddttytui submit`) with a signed-in Old Reddit session or OAuth
  account; bookmarks, read state and filters stay local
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

## Public web instance

A read-only public instance runs at **https://reddttytui.pwa.pit.world**. It
reads the open [Arctic Shift](https://arctic-shift.photon-reddit.com) archive of
public Reddit posts (newest first; scores as archived) and has no sign-in on
purpose. Run `reddttytui` on your own machine to read your own front page, or
pair an account from it (below).

Run your own: `reddttytui serve --public [--footer footer.html]`.
`deploy/install-public.sh <tag> <ssh-host>` installs a release as a systemd
user service (no root, no builds on the box).

## Use your account on the web app

The public instance can also read Reddit as you, with an account you already
signed in to on your own machine (CLI, TUI or desktop app). Pair it:

```bash
reddttytui pair                        # pair the active account
reddttytui pair --account session-me   # or a specific one (reddttytui accounts list)
reddttytui pair --web https://my.host  # another web app (or REDDTTYTUI_WEB_URL, or web.url in config.toml)
```

It works like signing in to a TV or a CLI with a device code:

```
  Pair u/you · Old Reddit with a browser

  1. Open   reddttytui.pwa.pit.world/pair
  2. Enter  WDJB-MJHT
```

Open the page in the browser you want to use (or scan the QR code with your
phone), type the code, check that the fingerprint the page shows matches the
one in your terminal, and confirm there. The account appears in the browser's
account switcher. Pair as many accounts as you like; remove one from the menu.

How it works, plainly:

- The flow is shaped like the OAuth 2.1 device authorization grant
  (RFC 8628): the terminal gets a secret device code and a short user code
  (consonants only, eight letters, ten minutes), the browser enters the user
  code, and both sides poll.
- The browser makes a one-time ECDH P-256 key pair and sends only its public
  key. The terminal encrypts the account to that key (ECDH, HKDF-SHA256,
  AES-256-GCM). The server relays ciphertext it cannot read, keeps it in memory
  only, hands it over once and forgets the session; nothing touches disk or
  logs. Both screens show a fingerprint of the browser key, and the terminal
  asks before sending, so a code read off your screen by someone else is useless.
- `reddttytui pair --link` still prints the old self-contained link for
  offline use; that link is itself the credential.
- The web app keeps paired accounts in that browser's localStorage only.
- With a paired account active, each API call sends it in the
  `X-Reddtty-Account` header (base64url JSON), over HTTPS only. The server
  builds a client for that one request and drops it. It never stores, caches
  or logs the account, and personal responses are sent `Cache-Control:
  private, no-store`. Without the header the instance is the anonymous archive,
  exactly as before.
- Only Old Reddit session and Reddit OAuth accounts can be paired. Redlib and
  demo accounts are refused (the server would have to fetch an arbitrary host
  for Redlib).
- Requests then go from the public server to Reddit, so Reddit sees the
  server's address, not yours. If Reddit refuses requests from that address,
  use the app on your own machine instead.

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

## pit.world groups (newsgroups)

The newsgroups at `social.<name>.pit.world` read like a Usenet client
(Thunderbird's news reader, in a terminal): add **pit.world groups** in the
Accounts panel (`L`) or run `reddttytui login pit`. The sidebar lists your
subscribed groups (or every active one), a group is its threads (newest
activity first), a thread opens as the first post with its replies as a tree,
and `c` replies or starts a thread. Search covers every name at once. Reading
needs no account; posting signs in once with CoinPay and also reuses a token
`pitnews login` saved.

It is one press away: **pit.world groups** in the sidebar (and **Reddit** to go
back). **Join groups** (`+`, or the sidebar entry) suggests 10 to start
(alt.2600, alt.binaries.movies, sci.astro, comp.lang, comp.unix, ...) and
filters as you type across every name; Enter joins, → opens. A whole hierarchy
(`sci.astro`) reads every group under it, and a name that does not exist yet
is created the first time it is opened.

```sh
reddttytui groups              # 10 suggestions
reddttytui groups astro        # matches
reddttytui join sci.astro.help # or: leave
reddttytui feed sci.astro      # read a hierarchy or a group
```

The same is in the API (`GET /api/groups?q=`, `POST /api/groups/join`), the MCP
server (`discover_groups`, `join_group`) and the web app (Join groups page).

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
reddttytui login pit                              # pit.world groups (newsgroups), CoinPay device code
reddttytui login pit --token pn_…                 # or a token from social.<name>.pit.world/settings
reddttytui login pit --anonymous                  # read the newsgroups without an account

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
reddttytui pair                      # use this account in a browser (short code)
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

`serve` hosts a JSON API under `/api` and an installable web app at `/`. The
app is embedded in the binary and works at any port.

The web app follows the terminal app:

- **Same keys.** `j`/`k` move, `Enter` opens, `Esc` goes back, `s` sort,
  `t` top range, `g` go to a subreddit, `/` search (in a community, `Tab`
  switches to all of Reddit), `r` refresh, `o` open link, `v` image viewer,
  `b`/`B` bookmark and bookmarks, `m` read/unread, `f` favorite, `i` community
  info, `y` copy permalink, `M`/`A`/`D` mute and `u` undo, `T` theme, `:`
  commands. In a post: `c` collapse, `[`/`]` root comments, `p` parent, `z`
  collapse all, `O` OP only, `n` next unread. `?` shows them all, current
  screen first. The overlay and the key handler share one table.
- **Touch first.** Everything also has a button: post actions (Save, Read,
  View, Open, Copy link, More), comment tools, a communities drawer, swipe in
  the image viewer. No keyboard needed on a phone.
- **Your library, in the browser.** Bookmarks (Saved tab, works offline), read
  state, favorites and local filters (`keyword:`, `sub:`, `author:`,
  `domain:`, hide read) live in localStorage, as in the terminal app's
  library. They work on the public instance with no account.
- **Comments.** Load more replies, depth-coloured rails, OP and mod tags,
  per-comment permalinks, sort.
- **All 14 themes**, with the terminal app's colours, plus System.
- **Back is instant.** Feeds are kept in memory, so Back returns to the same
  post, position and selection without a refetch. Infinite scroll, with a
  retry (`R`) when a page fails. On loopback there is no auth. Any other bind needs a bearer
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
| GET | `/api/more/{id}?children=&sort=` | comments behind a "load more" stub; `children` is its comma-separated id list (max 100) |
| GET | `/api/subreddit/{name}` | |
| GET | `/api/search?q=&sub=&sort=&t=&after=&limit=` | |
| GET | `/api/media?url=` | image proxy for reddit/redd.it/imgur and your Redlib hosts |

On a `serve --public` instance the read routes (`feed`, `post`, `comments`,
`more`, `subreddit`, `search`) also take an optional `X-Reddtty-Account` header for a
paired account; see [Use your account on the web app](#use-your-account-on-the-web-app).

For the server's own callback, register `http://127.0.0.1:8787/api/login/oauth/callback`
on your app, or give the app's existing loopback redirect URI and the server
listens on that port in the background.

## Desktop app

ReddTTYtui also ships as a desktop app (Electron) for Linux, Windows and macOS.
It bundles the `reddttytui` binary, runs `reddttytui serve` on loopback and
shows the web app in its own window, with a tray icon (Show / Reload / Quit).
Links and the Reddit sign-in page open in your system browser; the OAuth
redirect comes back to the local server, which finishes the login.

Download the installer for your platform from the
[releases page](https://github.com/profullstack/reddttytui/releases):

| Platform | File | Install |
|---|---|---|
| Linux | `ReddTTYtui-<version>-linux-x86_64.AppImage` | `chmod +x` it and run it |
| Linux (Debian/Ubuntu) | `ReddTTYtui-<version>-linux-amd64.deb` | `sudo apt install ./ReddTTYtui-*.deb`, then run `reddttytui-desktop` |
| Windows | `ReddTTYtui-<version>-win-x64.exe` | run the installer |
| macOS (Apple silicon) | `ReddTTYtui-<version>-mac-arm64.dmg` | drag to Applications; unsigned, so right-click > Open the first time |

The app uses the same accounts and config as the CLI. On first run it listens
on port 8787 (or any free port if that is taken) and keeps that port, so the
OAuth redirect URI `http://127.0.0.1:<port>/api/login/oauth/callback` stays the
same between launches. Ctrl/Cmd+R reloads; Ctrl/Cmd+Shift+R restarts the server.

Run it from source (needs Rust and Node 20+):

```bash
cargo build --release
cd desktop && npm install && npm start
npm test            # spawns serve, parses the port, checks /api/health
npm run build       # Linux AppImage in desktop/dist/
npm run dist:linux  # AppImage + deb  (dist:win, dist:mac on those platforms)
```

## License

MIT
