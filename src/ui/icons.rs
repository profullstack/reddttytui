//! OpenIcon glyphs for the app's concepts, through hqtui.
//!
//! `hqtui::icon` picks the best glyph family the terminal can draw: Nerd Font
//! symbols with `NERD_FONT=1`, Unicode (some are emoji, two columns) where the
//! locale is UTF-8, and plain ASCII otherwise. Keeping the name mapping here
//! means a concept looks the same everywhere it appears.

use crate::models::FeedSpec;

pub use hqtui::icon;

/// Icon for a sidebar section header.
pub fn section(title: &str) -> &'static str {
    match title {
        "NAVIGATION" => icon("compass"),
        "COMMUNITIES" => icon("users"),
        "SUBSCRIPTIONS" => icon("rss"),
        "FAVORITES" => icon("star"),
        "ACCOUNTS" => icon("user-circle"),
        _ => "",
    }
}

/// Icon for a feed, where one adds meaning (subreddits already say `r/`).
pub fn feed(spec: &FeedSpec) -> Option<&'static str> {
    match spec {
        FeedSpec::Home => Some(icon("home")),
        FeedSpec::Popular => Some(icon("zap")),
        FeedSpec::Search { .. } => Some(icon("search")),
        FeedSpec::Subreddit(_) => None,
    }
}

pub fn comments() -> &'static str {
    icon("chat")
}

pub fn brand() -> &'static str {
    icon("reddit")
}

/// Prefix `text` with an icon and one space, or leave it alone.
pub fn with(icon: Option<&str>, text: &str) -> String {
    match icon {
        Some(icon) if !icon.is_empty() => format!("{icon} {text}"),
        _ => text.to_string(),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_name_we_use_exists_in_the_pack() {
        for name in [
            "compass",
            "users",
            "star",
            "user-circle",
            "home",
            "zap",
            "search",
            "chat",
            "reddit",
            "theme",
            "help",
            "log-in",
            "log-out",
            "book-open",
            "external-link",
            "bookmark",
            "eye",
            "eye-off",
            "image",
            "info",
            "list",
            "arrow-up",
            "chevrons-left",
            "user",
            "refresh",
            "sort",
            "command",
            "settings",
            "rocket",
            "user-plus",
            "check",
        ] {
            assert!(
                hqtui::icon_glyphs(name).is_some(),
                "OpenIcon has no `{name}`"
            );
        }
    }
}
