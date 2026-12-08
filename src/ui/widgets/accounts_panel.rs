//! The Accounts panel: a centered dialog drawn above everything.

use crate::accounts::Account;
use crate::app::accounts_panel::{ADD_CHOICES, AccountsPanel, PanelMode, masked};
use crate::app::hit::{HitMap, HitTarget};
use crate::tui::input::{KeyCode, KeyEvent, KeyModifiers};
use crate::tui::{
    Block, BorderType, Borders, Clear, Frame, Line, Modifier, Paragraph, Rect, Span, Style, Wrap,
};
use crate::ui::icons::icon;
use crate::ui::theme::Theme;
use crate::utils::text::{ellipsize, width};

pub fn render(
    frame: &mut Frame,
    panel: &AccountsPanel,
    accounts: &[Account],
    active: Option<&str>,
    spinner: &str,
    theme: &Theme,
    hit_map: &mut HitMap,
) {
    let screen = frame.area();
    if screen.width < 24 || screen.height < 8 {
        return;
    }
    let w = screen.width.saturating_sub(4).min(72);
    let rows_needed: u16 = match panel.mode {
        PanelMode::List => accounts.len() as u16 + 1,
        PanelMode::Add => ADD_CHOICES.len() as u16 * 2,
        _ => 9,
    };
    let h = (rows_needed + 6).clamp(8, screen.height.saturating_sub(2));
    let area = Rect::new(
        screen.x + (screen.width - w) / 2,
        screen.y + (screen.height.saturating_sub(h)) / 2,
        w,
        h,
    );
    // Everything outside the dialog closes it; the dialog itself swallows.
    frame.render_widget(Clear, area);
    let title = match panel.mode {
        PanelMode::List => "Accounts",
        PanelMode::Add => "Add account",
        PanelMode::Cookie => "Old Reddit session",
        PanelMode::OAuthClient | PanelMode::OAuthWaiting(_) => "Reddit OAuth",
        PanelMode::Redlib => "Redlib instance",
        PanelMode::Pit { .. } => "pit.world groups",
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(theme.accent))
        .style(Style::default().bg(theme.elevated).fg(theme.text))
        .title(Line::from(Span::styled(
            format!(" {} {title} ", icon("user-circle")),
            Style::default()
                .fg(theme.accent)
                .add_modifier(Modifier::BOLD),
        )));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    hit_map.push(area, HitTarget::ModalBody);
    let body = Rect::new(
        inner.x + 1,
        inner.y,
        inner.width.saturating_sub(2),
        inner.height,
    );

    let footer: Vec<(&str, &str)> = match &panel.mode {
        PanelMode::List => vec![
            ("↵", "Switch"),
            ("a", "Add"),
            ("d", "Remove"),
            ("Esc", "Close"),
        ],
        PanelMode::Add => vec![("↵", "Choose"), ("Esc", "Back")],
        PanelMode::OAuthClient => vec![("↵", "Open browser"), ("Tab", "Secret"), ("Esc", "Back")],
        PanelMode::OAuthWaiting(_) => vec![("↵", "Use pasted URL"), ("Esc", "Back")],
        PanelMode::Pit { .. } => vec![("↵", "Token, or read-only"), ("Esc", "Back")],
        _ => vec![("↵", "Sign in"), ("Esc", "Back")],
    };

    match &panel.mode {
        PanelMode::List => list(frame, body, panel, accounts, active, theme, hit_map),
        PanelMode::Add => choices(frame, body, panel, theme, hit_map),
        mode => form(frame, body, panel, mode, spinner, theme),
    }

    // Footer hints double as buttons.
    let y = inner.bottom().saturating_sub(1);
    let mut x = body.x;
    for (key, label) in footer {
        let text = format!(" {key} {label} ");
        let wdt = width(&text) as u16;
        if x + wdt > body.right() {
            break;
        }
        frame.buffer_mut().set_string(
            x,
            y,
            &text,
            Style::default().fg(theme.text_dim).bg(theme.badge_bg),
        );
        frame.buffer_mut().set_string(
            x + 1,
            y,
            key,
            Style::default()
                .fg(theme.accent)
                .bg(theme.badge_bg)
                .add_modifier(Modifier::BOLD),
        );
        if let Some(code) = key_code(key) {
            hit_map.push(
                Rect::new(x, y, wdt, 1),
                HitTarget::Key(KeyEvent::new(code, KeyModifiers::NONE)),
            );
        }
        x += wdt + 1;
    }
}

fn key_code(key: &str) -> Option<KeyCode> {
    Some(match key {
        "↵" => KeyCode::Enter,
        "Esc" => KeyCode::Esc,
        "Tab" => KeyCode::Tab,
        k if k.chars().count() == 1 => KeyCode::Char(k.chars().next()?),
        _ => return None,
    })
}

fn row_style(selected: bool, theme: &Theme) -> Style {
    if selected {
        Style::default().bg(theme.selected_bg).fg(theme.selected_fg)
    } else {
        Style::default().bg(theme.elevated).fg(theme.text)
    }
}

fn list(
    frame: &mut Frame,
    body: Rect,
    panel: &AccountsPanel,
    accounts: &[Account],
    active: Option<&str>,
    theme: &Theme,
    hit_map: &mut HitMap,
) {
    let mut y = body.y + 1;
    if accounts.is_empty() {
        frame.render_widget(
            Paragraph::new("No accounts yet. Add one to read your own front page.")
                .style(Style::default().fg(theme.muted).bg(theme.elevated))
                .wrap(Wrap { trim: true }),
            Rect::new(body.x, y, body.width, 2),
        );
        y += 3;
    }
    for (index, account) in accounts.iter().enumerate() {
        if y + 2 >= body.bottom() {
            break;
        }
        let selected = panel.selected == index;
        let is_active = active == Some(account.id.as_str());
        let row = Rect::new(body.x, y, body.width, 1);
        let base = row_style(selected, theme);
        frame.buffer_mut().set_style(row, base);
        let mark = if is_active { icon("check") } else { " " };
        let text = format!(
            "{mark} {} {}",
            icon(match account.kind_label() {
                "Demo" => "rocket",
                "Redlib" => "server",
                _ => "user",
            }),
            account.display()
        );
        let remove = format!(" {} ", icon("x"));
        let remove_w = width(&remove) as u16;
        frame.buffer_mut().set_stringn(
            row.x + 1,
            y,
            ellipsize(&text, row.width.saturating_sub(remove_w + 3) as usize),
            row.width.saturating_sub(remove_w + 2) as usize,
            if is_active {
                base.fg(theme.accent).add_modifier(Modifier::BOLD)
            } else {
                base
            },
        );
        let rx = row.right().saturating_sub(remove_w);
        frame
            .buffer_mut()
            .set_string(rx, y, &remove, base.fg(theme.danger));
        hit_map.push(
            Rect::new(row.x, y, row.width.saturating_sub(remove_w), 1),
            HitTarget::PanelRow(index),
        );
        hit_map.push(Rect::new(rx, y, remove_w, 1), HitTarget::PanelRemove(index));
        y += 1;
    }
    y += u16::from(!accounts.is_empty());
    if y < body.bottom().saturating_sub(1) {
        let index = accounts.len();
        let row = Rect::new(body.x, y, body.width, 1);
        let base = row_style(panel.selected == index, theme);
        frame.buffer_mut().set_style(row, base);
        frame.buffer_mut().set_string(
            row.x + 1,
            y,
            format!("{} Add account", icon("user-plus")),
            base.fg(theme.accent),
        );
        hit_map.push(row, HitTarget::PanelRow(index));
    }
}

fn choices(
    frame: &mut Frame,
    body: Rect,
    panel: &AccountsPanel,
    theme: &Theme,
    hit_map: &mut HitMap,
) {
    let mut y = body.y + 1;
    for (index, (glyph, label, detail)) in ADD_CHOICES.iter().enumerate() {
        if y + 2 >= body.bottom() {
            break;
        }
        let row = Rect::new(body.x, y, body.width, 2);
        let base = row_style(panel.selected == index, theme);
        frame.buffer_mut().set_style(row, base);
        frame.buffer_mut().set_string(
            row.x + 1,
            y,
            format!("{} {label}", icon(glyph)),
            base.add_modifier(Modifier::BOLD),
        );
        frame.buffer_mut().set_stringn(
            row.x + 4,
            y + 1,
            detail,
            row.width.saturating_sub(5) as usize,
            base.fg(theme.muted),
        );
        hit_map.push(row, HitTarget::PanelRow(index));
        y += 2;
    }
}

fn form(
    frame: &mut Frame,
    body: Rect,
    panel: &AccountsPanel,
    mode: &PanelMode,
    spinner: &str,
    theme: &Theme,
) {
    let help: String = match mode {
        PanelMode::Cookie => "In a browser signed in to Reddit, copy the value of the reddit_session cookie (DevTools → Application → Cookies → old.reddit.com) and paste it here. It stays on this machine, readable only by you. Your own account in your own client, at your own risk under Reddit's terms.".into(),
        PanelMode::OAuthClient => "For apps Reddit already approved (new Data API registrations closed 31 Oct 2026). Redirect URI must be http://127.0.0.1:65010/reddit_callback.".into(),
        PanelMode::OAuthWaiting(login) => format!(
            "Approve in the browser that just opened. Over SSH, open this URL yourself, then paste the address you land on:\n{}",
            login.authorize_url
        ),
        PanelMode::Redlib => "Base URL of a Redlib instance you trust, e.g. https://safereddit.com".into(),
        PanelMode::Pit { user_code: Some(code), uri } => format!(
            "Sign in with CoinPay: open {} and enter {code}. This finishes by itself once you approve. Or paste a pn_ token from Settings, or press Enter with nothing typed to read without an account.",
            uri.as_deref().unwrap_or("coinpayportal.com")
        ),
        PanelMode::Pit { .. } => "Asking CoinPay for a sign-in code… You can also paste a pn_ token from social.<name>.pit.world/settings, or press Enter with nothing typed to read without an account.".into(),
        _ => String::new(),
    };
    let help_h = 5u16.min(body.height.saturating_sub(5));
    frame.render_widget(
        Paragraph::new(help)
            .style(Style::default().fg(theme.text_dim).bg(theme.elevated))
            .wrap(Wrap { trim: true }),
        Rect::new(body.x, body.y + 1, body.width, help_h),
    );
    let mut y = body.y + 1 + help_h + 1;
    let field = |frame: &mut Frame, y: u16, label: &str, value: &str, focused: bool| {
        let label_w = 10u16;
        frame.buffer_mut().set_string(
            body.x,
            y,
            label,
            Style::default().fg(theme.muted).bg(theme.elevated),
        );
        let box_rect = Rect::new(body.x + label_w, y, body.width.saturating_sub(label_w), 1);
        frame
            .buffer_mut()
            .set_style(box_rect, Style::default().bg(theme.surface).fg(theme.text));
        let shown = ellipsize(value, box_rect.width.saturating_sub(2) as usize);
        let (end, _) = frame.buffer_mut().set_stringn(
            box_rect.x + 1,
            y,
            &shown,
            box_rect.width.saturating_sub(2) as usize,
            Style::default().bg(theme.surface).fg(theme.text),
        );
        if focused {
            frame.set_cursor_position((end.min(box_rect.right().saturating_sub(1)), y));
        }
    };
    match mode {
        PanelMode::Cookie => field(frame, y, "Cookie", &masked(&panel.input), !panel.busy),
        PanelMode::OAuthClient => {
            field(frame, y, "Client id", &panel.input, !panel.on_secret);
            y += 2;
            field(frame, y, "Secret", &masked(&panel.secret), panel.on_secret);
        }
        PanelMode::OAuthWaiting(_) => field(frame, y, "Paste URL", &panel.input, true),
        PanelMode::Redlib => field(frame, y, "URL", &panel.input, true),
        PanelMode::Pit { .. } => field(frame, y, "Token", &masked(&panel.input), true),
        _ => {}
    }
    y += 2;
    if y < body.bottom().saturating_sub(1) {
        let (text, style) = if let Some(error) = &panel.error {
            (
                format!("{} {error}", icon("warning")),
                Style::default().fg(theme.danger).bg(theme.elevated),
            )
        } else if panel.busy {
            (
                format!(
                    "{spinner} {}",
                    if matches!(mode, PanelMode::OAuthWaiting(_)) {
                        "waiting for Reddit…"
                    } else {
                        "signing in…"
                    }
                ),
                Style::default().fg(theme.accent).bg(theme.elevated),
            )
        } else {
            (String::new(), Style::default().bg(theme.elevated))
        };
        frame.render_widget(
            Paragraph::new(text).style(style).wrap(Wrap { trim: true }),
            Rect::new(
                body.x,
                y,
                body.width,
                body.bottom().saturating_sub(y + 1).max(1),
            ),
        );
    }
}
