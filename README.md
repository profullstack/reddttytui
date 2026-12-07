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

## License

MIT
