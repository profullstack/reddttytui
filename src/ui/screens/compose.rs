//! The compose box (reply / new post).

use crate::app::compose::{ComposeField, ComposeModal, ComposeTarget};
use crate::app::hit::{HitMap, HitTarget};
use crate::tui::Frame;
use crate::tui::{Alignment, Rect};
use crate::tui::{Block, BorderType, Borders, Paragraph};
use crate::tui::{Line, Span};
use crate::tui::{Modifier, Style};
use crate::ui::layout;
use crate::ui::theme::Theme;
use crate::utils::text::{ellipsize, width};

use super::overlays::{inner_of, modal_frame};

const LABEL: usize = 11;

pub fn render_compose(
    frame: &mut Frame,
    area: Rect,
    modal: &ComposeModal,
    theme: &Theme,
    hit_map: &mut HitMap,
) {
    let rect = layout::centered(
        area,
        area.width.saturating_sub(4).clamp(30, 96),
        area.height.saturating_sub(2).clamp(12, 26),
    );
    modal_frame(frame, rect, &modal.title_text(), theme);
    let inner = inner_of(rect);
    hit_map.push(inner, HitTarget::ModalBody);
    let fields = modal.fields();
    let index_of = |field: ComposeField| fields.iter().position(|f| *f == field).unwrap_or(0);
    let mut y = inner.y;

    match &modal.target {
        ComposeTarget::Comment { quote, .. } => {
            let context = if quote.trim().is_empty() {
                String::new()
            } else {
                format!("“{}”", quote.trim())
            };
            frame.render_widget(
                Paragraph::new(ellipsize(&context, inner.width as usize))
                    .style(Style::default().fg(theme.muted).bg(theme.elevated)),
                Rect::new(inner.x, y, inner.width, 1),
            );
            y += 2;
        }
        ComposeTarget::Post => {
            let sub = crate::utils::text::community(&modal.subreddit.value);
            line_field(
                frame,
                inner,
                y,
                "Subreddit",
                &sub,
                Some(modal.subreddit.cursor + 2),
                modal.field == ComposeField::Subreddit,
                theme,
            );
            hit_map.push(
                Rect::new(inner.x, y, inner.width, 1),
                HitTarget::ModalItem(index_of(ComposeField::Subreddit)),
            );
            y += 1;
            line_field(
                frame,
                inner,
                y,
                "Title",
                &modal.title.value,
                Some(modal.title.cursor),
                modal.field == ComposeField::Title,
                theme,
            );
            hit_map.push(
                Rect::new(inner.x, y, inner.width, 1),
                HitTarget::ModalItem(index_of(ComposeField::Title)),
            );
            y += 1;
            let kind = if modal.link {
                "( ) Text   (•) Link      ←/→ to switch"
            } else {
                "(•) Text   ( ) Link      ←/→ to switch"
            };
            line_field(
                frame,
                inner,
                y,
                "Type",
                kind,
                None,
                modal.field == ComposeField::Kind,
                theme,
            );
            hit_map.push(
                Rect::new(inner.x, y, inner.width, 1),
                HitTarget::ModalItem(index_of(ComposeField::Kind)),
            );
            y += 2;
            if modal.link {
                line_field(
                    frame,
                    inner,
                    y,
                    "URL",
                    &modal.url.value,
                    Some(modal.url.cursor),
                    modal.field == ComposeField::Body,
                    theme,
                );
                hit_map.push(
                    Rect::new(inner.x, y, inner.width, 1),
                    HitTarget::ModalItem(index_of(ComposeField::Body)),
                );
                y += 2;
            }
        }
    }

    // Bottom two rows: message, then buttons.
    let buttons_y = inner.bottom().saturating_sub(1);
    let message_y = buttons_y.saturating_sub(1);

    if !modal.link {
        let editor = Rect::new(inner.x, y, inner.width, message_y.saturating_sub(y).max(3));
        text_area(frame, editor, modal, theme);
        hit_map.push(editor, HitTarget::ModalItem(index_of(ComposeField::Body)));
    }

    let (message, style) = match (&modal.error, modal.sending) {
        (Some(error), _) => (error.clone(), Style::default().fg(theme.danger)),
        (None, Some(_)) => ("Sending…".to_string(), Style::default().fg(theme.info)),
        (None, None) if modal.in_text_area() => (
            "Enter = new line · ↓ past the last line reaches Send · Ctrl+S sends".to_string(),
            Style::default().fg(theme.muted),
        ),
        (None, None) => (
            "↑/↓ move between fields · Enter on Send posts · Esc keeps a draft".to_string(),
            Style::default().fg(theme.muted),
        ),
    };
    frame.render_widget(
        Paragraph::new(ellipsize(&message, inner.width as usize)).style(style.bg(theme.elevated)),
        Rect::new(inner.x, message_y, inner.width, 1),
    );

    let send_label = if modal.sending.is_some() {
        " Sending… "
    } else if modal.is_post() {
        " Post "
    } else {
        " Send "
    };
    let cancel_label = " Cancel ";
    let send_w = width(send_label) as u16;
    let cancel_w = width(cancel_label) as u16;
    let cancel_rect = Rect::new(
        inner.right().saturating_sub(cancel_w),
        buttons_y,
        cancel_w,
        1,
    );
    let send_rect = Rect::new(
        cancel_rect.x.saturating_sub(send_w + 2),
        buttons_y,
        send_w,
        1,
    );
    button(
        frame,
        send_rect,
        send_label,
        modal.field == ComposeField::Send,
        true,
        theme,
    );
    button(
        frame,
        cancel_rect,
        cancel_label,
        modal.field == ComposeField::Cancel,
        false,
        theme,
    );
    hit_map.push(send_rect, HitTarget::ModalSubmit);
    hit_map.push(
        cancel_rect,
        HitTarget::ModalItem(index_of(ComposeField::Cancel)),
    );
}

#[allow(clippy::too_many_arguments)]
fn line_field(
    frame: &mut Frame,
    inner: Rect,
    y: u16,
    label: &str,
    value: &str,
    cursor: Option<usize>,
    focused: bool,
    theme: &Theme,
) {
    if y >= inner.bottom() {
        return;
    }
    let label_style = if focused {
        Style::default()
            .fg(theme.accent)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(theme.muted)
    };
    let marker = if focused { "› " } else { "  " };
    let value_style = if focused {
        Style::default().fg(theme.text).bg(theme.code_bg)
    } else {
        Style::default().fg(theme.text_dim)
    };
    let room = (inner.width as usize).saturating_sub(LABEL + 2).max(1);
    // Show the tail of long values so the cursor stays on screen.
    let chars: Vec<char> = value.chars().collect();
    let skip = cursor
        .map(|c| (c + 1).saturating_sub(room))
        .unwrap_or(0)
        .min(chars.len());
    let shown: String = chars[skip..].iter().take(room).collect();
    let padded = format!("{shown:<room$}");
    let line = Line::from(vec![
        Span::styled(marker.to_string(), label_style),
        Span::styled(format!("{label:<LABEL$}"), label_style),
        Span::styled(padded, value_style),
    ]);
    frame.render_widget(
        Paragraph::new(line).style(Style::default().bg(theme.elevated)),
        Rect::new(inner.x, y, inner.width, 1),
    );
    if focused && let Some(cursor) = cursor {
        let x = inner.x as usize + 2 + LABEL + cursor.saturating_sub(skip);
        frame.set_cursor_position(crate::tui::Position::new(
            (x as u16).min(inner.right().saturating_sub(1)),
            y,
        ));
    }
}

fn text_area(frame: &mut Frame, rect: Rect, modal: &ComposeModal, theme: &Theme) {
    let focused = modal.in_text_area();
    let border = if focused {
        theme.border_active
    } else {
        theme.border
    };
    let title = if modal.is_post() {
        " Text (optional, Markdown) "
    } else {
        " Your reply (Markdown) "
    };
    let block = Block::default()
        .title(Span::styled(
            title,
            Style::default().fg(if focused { theme.accent } else { theme.muted }),
        ))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(border))
        .style(Style::default().bg(theme.elevated));
    let body = block.inner(rect);
    frame.render_widget(block, rect);
    if body.width == 0 || body.height == 0 {
        return;
    }
    let (rows, (cursor_row, cursor_col)) = modal.body.layout(body.width as usize);
    let height = body.height as usize;
    let start = (cursor_row + 1).saturating_sub(height);
    let lines: Vec<Line> = if modal.body.text.is_empty() && !focused {
        vec![Line::from(Span::styled(
            "Press ↓ or Tab to start typing",
            Style::default().fg(theme.muted),
        ))]
    } else {
        rows.iter()
            .skip(start)
            .take(height)
            .map(|row| Line::from(Span::styled(row.clone(), Style::default().fg(theme.text))))
            .collect()
    };
    frame.render_widget(
        Paragraph::new(lines)
            .style(Style::default().bg(theme.elevated))
            .alignment(Alignment::Left),
        body,
    );
    if focused {
        frame.set_cursor_position(crate::tui::Position::new(
            body.x + (cursor_col as u16).min(body.width.saturating_sub(1)),
            body.y + (cursor_row - start) as u16,
        ));
    }
}

fn button(frame: &mut Frame, rect: Rect, label: &str, focused: bool, primary: bool, theme: &Theme) {
    let style = match (focused, primary) {
        (true, _) => Style::default()
            .fg(theme.on_accent)
            .bg(theme.accent)
            .add_modifier(Modifier::BOLD),
        (false, true) => Style::default()
            .fg(theme.accent)
            .bg(theme.code_bg)
            .add_modifier(Modifier::BOLD),
        (false, false) => Style::default().fg(theme.text_dim).bg(theme.code_bg),
    };
    frame.render_widget(
        Paragraph::new(label.to_string())
            .style(style)
            .alignment(Alignment::Center),
        rect,
    );
}
