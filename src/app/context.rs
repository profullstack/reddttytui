//! The right-click menu. Every item is just a key press, so the menu can never
//! drift from what the keyboard does: it is a discoverable way to reach the
//! same actions.

use crate::tui::input::{KeyCode, KeyEvent, KeyModifiers};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContextItem {
    /// OpenIcon name, drawn with `hqtui::icon`.
    pub icon: &'static str,
    pub label: String,
    /// The key hint shown on the right.
    pub hint: &'static str,
    pub key: KeyEvent,
}

impl ContextItem {
    pub fn new(
        icon: &'static str,
        label: impl Into<String>,
        hint: &'static str,
        code: KeyCode,
    ) -> Self {
        let modifiers = match code {
            KeyCode::Char(c) if c.is_uppercase() => KeyModifiers::SHIFT,
            _ => KeyModifiers::NONE,
        };
        ContextItem {
            icon,
            label: label.into(),
            hint,
            key: KeyEvent::new(code, modifiers),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContextMenu {
    /// Where the click happened; the menu opens there, nudged on screen.
    pub x: u16,
    pub y: u16,
    pub title: String,
    pub items: Vec<ContextItem>,
    pub selected: usize,
}

impl ContextMenu {
    pub fn new(x: u16, y: u16, title: impl Into<String>, items: Vec<ContextItem>) -> Self {
        ContextMenu {
            x,
            y,
            title: title.into(),
            items,
            selected: 0,
        }
    }

    pub fn move_by(&mut self, delta: isize) {
        if self.items.is_empty() {
            return;
        }
        let len = self.items.len() as isize;
        self.selected = (((self.selected as isize + delta) % len + len) % len) as usize;
    }

    pub fn chosen(&self) -> Option<KeyEvent> {
        self.items.get(self.selected).map(|item| item.key)
    }

    /// Actions on one feed post.
    pub fn for_post(
        x: u16,
        y: u16,
        title: &str,
        has_image: bool,
        bookmarked: bool,
        read: bool,
    ) -> Self {
        let mut items = vec![
            ContextItem::new("book-open", "Open post", "Enter", KeyCode::Enter),
            ContextItem::new("rocket", "New post", "c", KeyCode::Char('c')),
            ContextItem::new("external-link", "Open in browser", "o", KeyCode::Char('o')),
            ContextItem::new(
                "bookmark",
                if bookmarked {
                    "Remove bookmark"
                } else {
                    "Bookmark"
                },
                "b",
                KeyCode::Char('b'),
            ),
            ContextItem::new(
                if read { "eye-off" } else { "eye" },
                if read { "Mark unread" } else { "Mark read" },
                "m",
                KeyCode::Char('m'),
            ),
        ];
        if has_image {
            items.push(ContextItem::new(
                "image",
                "View image",
                "v",
                KeyCode::Char('v'),
            ));
        }
        items.push(ContextItem::new(
            "info",
            "Community info",
            "i",
            KeyCode::Char('i'),
        ));
        ContextMenu::new(x, y, title, items)
    }

    /// Actions on one comment.
    pub fn for_comment(x: u16, y: u16, author: &str) -> Self {
        ContextMenu::new(
            x,
            y,
            crate::utils::text::user(author),
            vec![
                ContextItem::new("chat", "Reply", "c", KeyCode::Char('c')),
                ContextItem::new("list", "Collapse / expand", "Enter", KeyCode::Enter),
                ContextItem::new("arrow-up", "Parent comment", "p", KeyCode::Char('p')),
                ContextItem::new("chevrons-left", "Thread root", "[", KeyCode::Char('[')),
                ContextItem::new("user", "Only OP", "O", KeyCode::Char('O')),
                ContextItem::new("external-link", "Open in browser", "o", KeyCode::Char('o')),
            ],
        )
    }

    /// Anything else: the app-wide actions.
    pub fn general(x: u16, y: u16) -> Self {
        ContextMenu::new(
            x,
            y,
            "ReddTTYtui",
            vec![
                ContextItem::new("rocket", "New post", "P", KeyCode::Char('P')),
                ContextItem::new("refresh", "Refresh", "r", KeyCode::Char('r')),
                ContextItem::new("sort", "Sort", "s", KeyCode::Char('s')),
                ContextItem::new("search", "Search", "/", KeyCode::Char('/')),
                ContextItem::new("compass", "Go to subreddit", "g", KeyCode::Char('g')),
                ContextItem::new("bookmark", "Bookmarks", "B", KeyCode::Char('B')),
                ContextItem::new("command", "Command palette", ":", KeyCode::Char(':')),
                ContextItem::new("user-circle", "Accounts", "L", KeyCode::Char('L')),
                ContextItem::new("settings", "Settings", "S", KeyCode::Char('S')),
                ContextItem::new("help", "Help", "?", KeyCode::Char('?')),
            ],
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_wraps_both_ways() {
        let mut menu = ContextMenu::general(0, 0);
        menu.move_by(-1);
        assert_eq!(menu.selected, menu.items.len() - 1);
        menu.move_by(1);
        assert_eq!(menu.selected, 0);
    }

    #[test]
    fn post_menu_offers_image_only_when_there_is_one() {
        let with = ContextMenu::for_post(0, 0, "t", true, false, false);
        let without = ContextMenu::for_post(0, 0, "t", false, false, false);
        assert!(with.items.iter().any(|i| i.hint == "v"));
        assert!(!without.items.iter().any(|i| i.hint == "v"));
    }

    #[test]
    fn uppercase_hints_carry_shift() {
        let menu = ContextMenu::general(0, 0);
        let settings = menu.items.iter().find(|i| i.hint == "S").unwrap();
        assert!(settings.key.modifiers.contains(KeyModifiers::SHIFT));
    }
}
