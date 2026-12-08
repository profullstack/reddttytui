use crate::tui::Frame;
use crate::tui::Paragraph;
use crate::tui::Rect;
use crate::tui::{Line, Span};
use crate::tui::{Modifier, Style};

use crate::app::hit::{HitMap, HitTarget};
use crate::app::modal::TextKind;
use crate::app::{Focus, Modal, View};
use crate::tui::input::{KeyCode, KeyEvent, KeyModifiers};
use crate::ui::theme::Theme;
use crate::utils::text::width;

#[allow(clippy::too_many_arguments)]
pub fn render(
    frame: &mut Frame,
    area: Rect,
    view: Option<&View>,
    focus: Focus,
    modal: Option<&Modal>,
    theme: &Theme,
    hit_map: &mut HitMap,
    hover: Option<&HitTarget>,
) {
    if area.height == 0 || area.width == 0 {
        return;
    }
    let mut pairs: Vec<(&str, &str)> = if modal.is_some() {
        match modal {
            Some(Modal::Help(_)) => {
                vec![("j/k", "Scroll"), ("PgUp/PgDn", "Page"), ("Esc/?", "Close")]
            }
            Some(Modal::Sort(_)) => vec![
                ("j/k", "Move"),
                ("Enter", "Apply"),
                ("h/l", "Range"),
                ("Esc", "Close"),
            ],
            Some(Modal::Range(_)) => vec![("j/k", "Move"), ("Enter", "Apply"), ("Esc", "Close")],
            Some(Modal::Text(modal)) if modal.kind == TextKind::GoToSubreddit => {
                vec![("Enter", "Open"), ("Esc", "Cancel"), ("Ctrl+U", "Clear")]
            }
            Some(Modal::Text(modal)) if modal.kind == TextKind::AddFilter => {
                vec![("Enter", "Add"), ("Esc", "Back"), ("Ctrl+U", "Clear")]
            }
            Some(Modal::Text(_)) => vec![
                ("Enter", "Submit"),
                ("Tab", "Scope"),
                ("Esc", "Cancel"),
                ("Ctrl+U", "Clear"),
            ],
            Some(Modal::Confirm(_)) => vec![("Enter/y", "Remove"), ("Esc/n", "Cancel")],
            Some(Modal::JoinGroups(_)) => vec![
                ("↑/↓", "Choose"),
                ("Enter", "Join"),
                ("→", "Open"),
                ("Esc", "Close"),
            ],
            Some(Modal::Compose(_)) => vec![
                ("↑/↓", "Field"),
                ("Ctrl+S", "Send"),
                ("Tab", "Next"),
                ("Esc", "Close (keeps draft)"),
            ],
            Some(Modal::Recovery(_)) => {
                vec![("j/k", "Move"), ("Enter", "Select"), ("Esc", "Close")]
            }
            Some(Modal::Settings(_)) => {
                vec![("j/k", "Move"), ("Enter", "Select"), ("Esc", "Close")]
            }
            Some(Modal::ConfigPicker(_)) => {
                vec![("j/k", "Move"), ("Enter", "Install"), ("Esc", "Back")]
            }
            Some(Modal::ThemePicker(_)) => {
                vec![("j/k", "Preview"), ("Enter", "Apply"), ("Esc", "Cancel")]
            }
            Some(Modal::Bookmarks(_)) => vec![
                ("j/k", "Move"),
                ("Enter", "Open"),
                ("d", "Remove"),
                ("Esc", "Close"),
            ],
            Some(Modal::Source(_)) => vec![
                ("j/k", "Move"),
                ("Enter", "Run"),
                ("r", "Test"),
                ("Esc", "Back"),
            ],
            Some(Modal::Filters(_)) => vec![
                ("j/k", "Move"),
                ("a", "Add"),
                ("d", "Remove"),
                ("Esc", "Back"),
            ],
            Some(Modal::Info(_)) => vec![("Esc/i", "Close")],
            Some(Modal::ImagePicker(_)) => {
                vec![("j/k", "Move"), ("Enter", "Apply"), ("Esc", "Back")]
            }
            Some(Modal::Appearance(_)) => {
                vec![("j/k", "Move"), ("Enter", "Toggle"), ("Esc", "Back")]
            }
            Some(Modal::CommandPalette(_)) => vec![
                ("type", "Filter"),
                ("↑/↓", "Move"),
                ("Enter", "Run"),
                ("Esc", "Close"),
            ],
            None => Vec::new(),
        }
    } else {
        match view {
            Some(View::Feed(_)) if focus == Focus::Sidebar => vec![
                ("↑/↓", "Navigate"),
                ("→", "Open"),
                ("Esc", "Feed"),
                ("f", "Favorite"),
                ("h", "Hide"),
                ("?", "Help"),
                ("q", "Quit"),
            ],
            Some(View::Feed(feed)) => {
                let mut pairs = vec![
                    ("↑/↓", "Select"),
                    ("→", "Open"),
                    ("←", "Sidebar"),
                    ("Space", "Actions"),
                    ("b", "Save"),
                    ("B", "Saved"),
                    ("s", "Sort"),
                    ("g", "Go"),
                    ("/", "Search"),
                    ("v", "Image"),
                    ("i", "Info"),
                    ("m", "Read"),
                    ("c", "New post"),
                    ("r", "Refresh"),
                    ("o", "Open"),
                    ("J/K", "Line"),
                    ("t", "Top"),
                    ("y", "Copy"),
                    ("Y", "Comments"),
                    ("G", "Sub"),
                    ("R", "Retry"),
                    ("M/A/D", "Mute"),
                    ("u", "Undo"),
                ];
                if feed.has_more || feed.loading_more {
                    pairs.push(("↓", "More"));
                }
                pairs.push(("L", "Accounts"));
                pairs.push(("?", "Help"));
                pairs.push(("q", "Quit"));
                pairs
            }
            Some(View::Post(_)) if focus == Focus::Comments => vec![
                ("↑/↓", "Comments"),
                ("←/→", "Fold"),
                ("c", "Reply"),
                ("Space", "Actions"),
                ("Esc", "Back"),
                ("z", "All"),
                ("n", "Unread"),
                ("[ ]", "Root"),
                ("p", "Parent"),
                ("O", "OP"),
                ("s", "Sort"),
                ("Tab", "Post"),
                ("b", "Save"),
                ("y", "Copy"),
                ("Y", "Open"),
                ("G", "Sub"),
                ("?", "Help"),
                ("q", "Quit"),
            ],
            Some(View::Post(_)) => vec![
                ("↑/↓", "Scroll"),
                ("→", "Comments"),
                ("←", "Back"),
                ("c", "Comment"),
                ("v", "Image"),
                ("o", "Browser"),
                ("x", "Reveal"),
                ("i", "Info"),
                ("b", "Save"),
                ("m", "Read"),
                ("Esc", "Back"),
                ("?", "Help"),
                ("q", "Quit"),
            ],
            Some(View::Gallery(_)) => vec![
                ("←/→", "Image"),
                ("+/-", "Zoom"),
                ("Shift+←", "Pan"),
                ("0", "Fit"),
                ("o", "Open"),
                ("i", "Info"),
                ("I", "URL"),
                ("Y", "Comments"),
                ("G", "Sub"),
                ("Esc", "Close"),
                ("?", "Help"),
                ("q", "Quit"),
            ],
            None => vec![("q", "Quit")],
        }
    };

    // Pick the richest hint set that actually fits. Previously a fixed
    // 70-column cutoff left an 80-column terminal with a truncated line that
    // hid `q`, `?`, `o` and `v`.
    if line_width(&pairs) > area.width as usize {
        // Fill the available row greedily instead of switching to a much
        // shorter fixed tier. This keeps high-value keys such as b/B visible
        // on wide terminals while still reserving ? and q at the end.
        let fitted = fit_pairs(&pairs, area.width as usize);
        if fitted.len() >= 4 {
            pairs = fitted;
        } else {
            let medium = medium_pairs(view, focus, modal);
            pairs = if line_width(&medium) <= area.width as usize {
                medium
            } else {
                let compact = compact_pairs(view, focus, modal);
                if line_width(&compact) <= area.width as usize {
                    compact
                } else {
                    micro_pairs(view, focus, modal)
                }
            };
        }
    }

    let mut spans: Vec<Span<'static>> = Vec::new();
    let mut x = area.x;
    for (index, (key, description)) in pairs.into_iter().enumerate() {
        if index > 0 {
            spans.push(Span::styled(" · ", Style::default().fg(theme.border)));
            x = x.saturating_add(3);
        }
        let pair_width = (width(key) + 1 + width(description)) as u16;
        let target = key_for_hint(key).map(HitTarget::Key);
        let hovered = target.is_some() && target.as_ref() == hover;
        let (key_style, desc_style) = if hovered {
            (
                Style::default()
                    .fg(theme.on_accent)
                    .bg(theme.accent)
                    .add_modifier(Modifier::BOLD),
                Style::default().fg(theme.text).bg(theme.selected_bg),
            )
        } else {
            (
                Style::default()
                    .fg(theme.accent)
                    .add_modifier(Modifier::BOLD),
                Style::default().fg(theme.text_dim),
            )
        };
        spans.push(Span::styled(key.to_string(), key_style));
        spans.push(Span::styled(" ", desc_style));
        spans.push(Span::styled(description.to_string(), desc_style));
        if let Some(target) = target {
            let w = pair_width.min(area.right().saturating_sub(x));
            hit_map.push(Rect::new(x, area.y, w, 1), target);
        }
        x = x.saturating_add(pair_width);
    }
    frame.render_widget(
        Paragraph::new(Line::from(spans))
            .style(Style::default().fg(theme.text_dim).bg(theme.surface_alt)),
        area,
    );
}

/// The key a status-bar hint stands for, so clicking the hint presses it.
/// `j/k` means `j`, `Esc/?` means `Esc`, `↵` means Enter.
pub fn key_for_hint(hint: &str) -> Option<KeyEvent> {
    let first = hint.split('/').next().unwrap_or(hint).trim();
    let code = match first {
        "Enter" | "↵" => KeyCode::Enter,
        "Esc" => KeyCode::Esc,
        "Tab" => KeyCode::Tab,
        "→" => KeyCode::Right,
        "←" => KeyCode::Left,
        "↑" => KeyCode::Up,
        "↓" => KeyCode::Down,
        "Space" => KeyCode::Char(' '),
        "PgUp" => KeyCode::PageUp,
        "PgDn" => KeyCode::PageDown,
        "Ctrl+U" => return Some(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL)),
        "Ctrl+S" => return Some(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL)),
        "[ ]" | "[" => KeyCode::Char('['),
        other => {
            let mut chars = other.chars();
            let c = chars.next()?;
            if chars.next().is_some() {
                return None;
            }
            KeyCode::Char(c)
        }
    };
    let modifiers = match code {
        KeyCode::Char(c) if c.is_uppercase() => KeyModifiers::SHIFT,
        _ => KeyModifiers::NONE,
    };
    Some(KeyEvent::new(code, modifiers))
}
fn line_width(pairs: &[(&str, &str)]) -> usize {
    pairs
        .iter()
        .enumerate()
        .map(|(index, (key, description))| {
            let separator = if index > 0 { 3 } else { 0 };
            separator + width(key) + 1 + width(description)
        })
        .sum()
}

fn fit_pairs(
    pairs: &[(&'static str, &'static str)],
    available: usize,
) -> Vec<(&'static str, &'static str)> {
    let tail: Vec<(&'static str, &'static str)> = pairs
        .iter()
        .copied()
        .filter(|(key, _)| *key == "?" || *key == "q")
        .collect();
    let body: Vec<(&'static str, &'static str)> = pairs
        .iter()
        .copied()
        .filter(|(key, _)| *key != "?" && *key != "q")
        .collect();
    let tail_width = line_width(&tail);
    if tail_width > available {
        return tail;
    }
    let budget = available.saturating_sub(tail_width).saturating_sub(
        if body.is_empty() || tail.is_empty() {
            0
        } else {
            3
        },
    );
    let mut selected: Vec<(&'static str, &'static str)> = Vec::new();
    for pair in body {
        let extra = if selected.is_empty() { 0 } else { 3 };
        if line_width(&selected) + extra + width(pair.0) + 1 + width(pair.1) <= budget {
            selected.push(pair);
        }
    }
    if !selected.is_empty() && !tail.is_empty() {
        // Account for the separator between the filled body and the tail.
        selected.extend(tail);
    } else {
        selected = tail;
    }
    selected
}

fn medium_pairs(
    view: Option<&View>,
    focus: Focus,
    modal: Option<&Modal>,
) -> Vec<(&'static str, &'static str)> {
    if modal.is_some() {
        return compact_pairs(view, focus, modal);
    }
    match view {
        Some(View::Feed(_)) if focus == Focus::Sidebar => vec![
            ("j/k", "Move"),
            ("Enter", "Open"),
            ("→/Tab", "Feed"),
            ("f", "Fav"),
            ("?", "Help"),
            ("q", "Quit"),
        ],
        Some(View::Feed(_)) => vec![
            ("j/k", "Navigate"),
            ("Enter", "Open"),
            ("s", "Sort"),
            ("g", "Go"),
            ("/", "Search"),
            ("v", "Image"),
            ("?", "Help"),
            ("q", "Quit"),
        ],
        Some(View::Post(_)) if focus == Focus::Comments => vec![
            ("j/k", "Comments"),
            ("Enter", "Toggle"),
            ("c", "Toggle"),
            ("s", "Sort"),
            ("Tab", "Post"),
            ("Esc", "Back"),
            ("?", "Help"),
            ("q", "Quit"),
        ],
        Some(View::Post(_)) => vec![
            ("j/k", "Scroll"),
            ("Tab", "Comments"),
            ("v", "Image"),
            ("Esc", "Back"),
            ("?", "Help"),
            ("q", "Quit"),
        ],
        Some(View::Gallery(_)) => vec![
            ("←/→", "Image"),
            ("+/-", "Zoom"),
            ("o", "Open"),
            ("Esc", "Close"),
            ("?", "Help"),
            ("q", "Quit"),
        ],
        None => vec![("q", "Quit")],
    }
}

fn micro_pairs(
    view: Option<&View>,
    focus: Focus,
    modal: Option<&Modal>,
) -> Vec<(&'static str, &'static str)> {
    if let Some(Modal::Confirm(_)) = modal {
        return vec![("y", "Remove"), ("Esc", "Cancel")];
    }
    if let Some(Modal::ThemePicker(_)) = modal {
        return vec![("j/k", "Preview"), ("Esc", "Cancel")];
    }
    if let Some(Modal::Bookmarks(_)) = modal {
        return vec![("↵", "Open"), ("Esc", "Close")];
    }
    if let Some(Modal::Source(_)) = modal {
        return vec![("r", "Test"), ("Esc", "Back")];
    }
    if let Some(Modal::Filters(_)) = modal {
        return vec![("a", "Add"), ("Esc", "Back")];
    }
    if let Some(Modal::CommandPalette(_)) = modal {
        return vec![("↵", "Run"), ("Esc", "Close")];
    }
    if let Some(Modal::Text(modal)) = modal
        && modal.kind == TextKind::GoToSubreddit
    {
        return vec![("Enter", "Open"), ("Esc", "Cancel")];
    }
    if modal.is_some() {
        return vec![("Esc", ""), ("↵", "")];
    }
    match view {
        Some(View::Feed(_)) => vec![("j/k", ""), ("↵", ""), ("s", ""), ("?", ""), ("q", "Quit")],
        Some(View::Post(_)) if focus == Focus::Comments => vec![
            ("j/k", ""),
            ("↵", ""),
            ("c", ""),
            ("Esc", ""),
            ("q", "Quit"),
        ],
        Some(View::Post(_)) => vec![("j/k", ""), ("Tab", ""), ("Esc", ""), ("q", "Quit")],
        Some(View::Gallery(_)) => {
            vec![("←/→", ""), ("o", ""), ("Esc", ""), ("q", "Quit")]
        }
        None => vec![("q", "")],
    }
}

fn compact_pairs(
    view: Option<&View>,
    focus: Focus,
    modal: Option<&Modal>,
) -> Vec<(&'static str, &'static str)> {
    match modal {
        Some(Modal::Help(_)) => vec![("j/k", "Scroll"), ("Esc/?", "Close")],
        Some(Modal::Confirm(_)) => vec![("y", "Remove"), ("Esc", "Cancel")],
        Some(Modal::Compose(_)) => vec![("Ctrl+S", "Send"), ("Esc", "Close")],
        Some(Modal::JoinGroups(_)) => vec![("Enter", "Join"), ("Esc", "Close")],
        Some(Modal::Recovery(_)) => vec![("j/k", "Move"), ("Enter", "Select"), ("Esc", "Close")],
        Some(Modal::Text(modal)) if modal.kind == TextKind::GoToSubreddit => {
            vec![("Enter", "Open"), ("Esc", "Close")]
        }
        Some(_) => vec![("Enter", "Apply"), ("Esc", "Close")],
        None => match view {
            Some(View::Feed(_)) => vec![
                ("j/k", "Move"),
                ("Enter", "Open"),
                ("s", "Sort"),
                ("?", "Help"),
                ("q", "Quit"),
            ],
            Some(View::Post(_)) if focus == Focus::Comments => vec![
                ("j/k", "Move"),
                ("Enter", "Toggle"),
                ("Esc", "Back"),
                ("?", "Help"),
                ("q", "Quit"),
            ],
            Some(View::Post(_)) => vec![
                ("j/k", "Scroll"),
                ("→/Tab", "Comments"),
                ("Esc", "Back"),
                ("q", "Quit"),
            ],
            Some(View::Gallery(_)) => vec![
                ("←/→", "Image"),
                ("o", "Open"),
                ("Esc", "Close"),
                ("q", "Quit"),
            ],
            None => vec![("q", "Quit")],
        },
    }
}
