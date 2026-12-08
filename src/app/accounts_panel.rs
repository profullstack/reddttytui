//! The Accounts panel: every saved account, one click to switch, and the
//! login flows (Old Reddit session cookie, Reddit OAuth, Redlib, demo).
//!
//! The panel only holds UI state. Accounts live in `crate::accounts`, shared
//! with the CLI, MCP server and HTTP API, so an account added here shows up in
//! all of them.

use crate::accounts::login::OAuthLogin;

/// What the add-account chooser offers, in order.
pub const ADD_CHOICES: [(&str, &str, &str); 5] = [
    (
        "log-in",
        "Old Reddit session",
        "your subscriptions; paste the reddit_session cookie",
    ),
    (
        "key",
        "Reddit OAuth",
        "needs an already-approved app client id",
    ),
    (
        "server",
        "Redlib instance",
        "a privacy front end, read-only",
    ),
    (
        "users",
        "pit.world groups",
        "newsgroups like Usenet; sign in with CoinPay or read-only",
    ),
    ("rocket", "Demo", "offline sample data"),
];

#[derive(Clone, Debug)]
pub enum PanelMode {
    /// Saved accounts plus an "Add account" row.
    List,
    /// Pick how to add one.
    Add,
    /// Paste a `reddit_session` cookie (or a whole Cookie header).
    Cookie,
    /// Client id, then (Tab) an optional secret.
    OAuthClient,
    /// Browser opened; waiting for the localhost redirect, or a pasted URL.
    OAuthWaiting(Box<OAuthLogin>),
    /// A Redlib base URL.
    Redlib,
    /// pit.world groups: a CoinPay device code to approve (once it
    /// arrives), or a pasted `pn_` token; empty Enter = read-only.
    Pit {
        user_code: Option<String>,
        uri: Option<String>,
    },
}

#[derive(Clone, Debug)]
pub struct AccountsPanel {
    pub mode: PanelMode,
    pub selected: usize,
    /// The text field of the current step.
    pub input: String,
    /// OAuth client secret (optional), edited after Tab.
    pub secret: String,
    /// Which OAuth field has the caret: false = client id, true = secret.
    pub on_secret: bool,
    pub error: Option<String>,
    /// A login request is in flight.
    pub busy: bool,
}

impl Default for AccountsPanel {
    fn default() -> Self {
        AccountsPanel {
            mode: PanelMode::List,
            selected: 0,
            input: String::new(),
            secret: String::new(),
            on_secret: false,
            error: None,
            busy: false,
        }
    }
}

impl AccountsPanel {
    pub fn adding() -> Self {
        AccountsPanel {
            mode: PanelMode::Add,
            ..Default::default()
        }
    }

    /// Does the current step take typed text?
    pub fn takes_text(&self) -> bool {
        matches!(
            self.mode,
            PanelMode::Cookie
                | PanelMode::OAuthClient
                | PanelMode::OAuthWaiting(_)
                | PanelMode::Redlib
                | PanelMode::Pit { .. }
        )
    }

    /// The field typing goes into.
    pub fn field_mut(&mut self) -> &mut String {
        if matches!(self.mode, PanelMode::OAuthClient) && self.on_secret {
            &mut self.secret
        } else {
            &mut self.input
        }
    }

    pub fn type_char(&mut self, ch: char) {
        if ch.is_control() {
            return;
        }
        let field = self.field_mut();
        if field.chars().count() < 4096 {
            field.push(ch);
        }
        self.error = None;
    }

    pub fn paste(&mut self, text: &str) {
        for ch in text.trim().chars() {
            self.type_char(ch);
        }
    }

    pub fn backspace(&mut self) {
        self.field_mut().pop();
        self.error = None;
    }

    pub fn go(&mut self, mode: PanelMode) {
        self.mode = mode;
        self.selected = 0;
        self.input.clear();
        self.secret.clear();
        self.on_secret = false;
        self.error = None;
        self.busy = false;
    }

    /// Rows the current step shows, for keyboard movement.
    pub fn row_count(&self, accounts: usize) -> usize {
        match self.mode {
            PanelMode::List => accounts + 1,
            PanelMode::Add => ADD_CHOICES.len(),
            _ => 0,
        }
    }

    pub fn move_by(&mut self, delta: isize, accounts: usize) {
        let rows = self.row_count(accounts);
        if rows == 0 {
            return;
        }
        let rows = rows as isize;
        self.selected = (((self.selected as isize + delta) % rows + rows) % rows) as usize;
    }
}

/// Show a secret as its first and last few characters.
pub fn masked(secret: &str) -> String {
    let count = secret.chars().count();
    if count <= 8 {
        return "•".repeat(count);
    }
    let head: String = secret.chars().take(4).collect();
    let tail: String = secret.chars().skip(count - 4).collect();
    format!("{head}{}{tail}", "•".repeat((count - 8).min(24)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_goes_to_the_focused_oauth_field() {
        let mut panel = AccountsPanel::default();
        panel.go(PanelMode::OAuthClient);
        panel.paste("abc");
        panel.on_secret = true;
        panel.type_char('z');
        assert_eq!(panel.input, "abc");
        assert_eq!(panel.secret, "z");
        panel.backspace();
        assert_eq!(panel.secret, "");
    }

    #[test]
    fn list_rows_include_the_add_row_and_wrap() {
        let mut panel = AccountsPanel::default();
        assert_eq!(panel.row_count(2), 3);
        panel.move_by(-1, 2);
        assert_eq!(panel.selected, 2);
    }

    #[test]
    fn secrets_are_masked() {
        assert_eq!(masked("abc"), "•••");
        let m = masked("0123456789abcdef");
        assert!(m.starts_with("0123") && m.ends_with("cdef") && m.contains('•'));
        assert!(!m.contains("4567"));
    }
}
