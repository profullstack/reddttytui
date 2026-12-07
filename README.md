<p align="center">
  <img src="assets/reddttytui-logo.png" alt="ReddTTYtui logo" width="220">
</p>

# ReddTTYtui

[![Build](https://github.com/profullstack/reddttytui/actions/workflows/build.yml/badge.svg)](https://github.com/profullstack/reddttytui/actions/workflows/build.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

> Profullstack fork of [TalhaAksoy/reddtty](https://github.com/TalhaAksoy/reddtty) (MIT). Thanks to Talha Aksoy for the original.

## TL;DR

A keyboard-first Reddit reader for the terminal, written in Rust with
[Ratatui](https://ratatui.rs).

- Feeds, post detail, nested comments and an image viewer (Kitty, iTerm2, Sixel, half-blocks)
- Sources: Redlib, Old Reddit HTML, Reddit OAuth or offline demo data
- Local bookmarks, read state and filters; nothing is written to Reddit
- Command palette, mouse support, 8 themes

Press `?` inside the app for all keys, or see [`docs/KEYBINDINGS.md`](docs/KEYBINDINGS.md).

> Not affiliated with Reddit. This project was built with AI assistance.

## Screenshots

![Feed](assets/screenshots/feed.png)

![Post detail and comments](assets/screenshots/post.png)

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
theme = "dark"          # dark | light | latte | frappe | macchiato | mocha | high-contrast | mono

[images]
protocol = "auto"       # auto | kitty | iterm2 | sixel | halfblocks | disabled

[provider]
type = "redlib"         # demo | redlib | old-reddit | reddit

[provider.html]
redlib_instance = "https://redlib.zanity.net"
allow_network = true    # HTML sources are off by default
```

Bookmarks, read state and filters are kept in `library.toml` next to the config.
For OAuth and source details see [`docs/API_ACCESS.md`](docs/API_ACCESS.md).

## License

MIT
