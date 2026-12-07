//! The right-click menu: a rounded hqtui panel at the pointer with OpenIcon
//! glyphs, the action and its key.

use crate::app::context::ContextMenu;
use crate::app::hit::{HitMap, HitTarget};
use crate::tui::{Block, BorderType, Borders, Clear, Frame, Line, Modifier, Rect, Span, Style};
use crate::ui::theme::Theme;
use crate::utils::text::width;

pub fn render(frame: &mut Frame, menu: &ContextMenu, theme: &Theme, hit_map: &mut HitMap) {
    let screen = frame.area();
    if menu.items.is_empty() || screen.width < 12 || screen.height < 4 {
        return;
    }
    let label_w = menu
        .items
        .iter()
        .map(|i| width(&i.label))
        .max()
        .unwrap_or(0);
    let hint_w = menu.items.iter().map(|i| width(i.hint)).max().unwrap_or(0);
    // border + pad + icon(2) + space + label + gap + hint + pad + border
    let inner_w = (2 + 1 + label_w + 3 + hint_w).max(width(&menu.title) + 2) as u16;
    let w = (inner_w + 4).min(screen.width);
    let h = (menu.items.len() as u16 + 2).min(screen.height);
    // Open down-right of the pointer; flip when it would fall off screen.
    let x = if menu.x + w > screen.right() {
        menu.x.saturating_sub(w)
    } else {
        menu.x + 1
    };
    let y = if menu.y + h > screen.bottom() {
        menu.y.saturating_sub(h)
    } else {
        menu.y + 1
    };
    let area = Rect::new(x, y, w, h).intersection(screen);

    frame.render_widget(Clear, area);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(theme.accent))
        .style(Style::default().bg(theme.elevated).fg(theme.text))
        .title(Line::from(Span::styled(
            format!(" {} ", menu.title),
            Style::default()
                .fg(theme.accent)
                .add_modifier(Modifier::BOLD),
        )));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    // Anything under the menu but outside it closes it: register the panel
    // itself so clicks on its border do not fall through.
    hit_map.push(area, HitTarget::ModalBody);

    for (index, item) in menu.items.iter().enumerate() {
        let row_y = inner.y + index as u16;
        if row_y >= inner.bottom() {
            break;
        }
        let row = Rect::new(inner.x, row_y, inner.width, 1);
        let selected = index == menu.selected;
        let base = if selected {
            Style::default().bg(theme.selected_bg).fg(theme.selected_fg)
        } else {
            Style::default().bg(theme.elevated).fg(theme.text)
        };
        frame.buffer_mut().set_style(row, base);
        let icon = hqtui::icon(item.icon);
        let mut x = row.x + 1;
        let (nx, _) = frame.buffer_mut().set_stringn(
            x,
            row_y,
            icon,
            2,
            base.fg(if selected {
                theme.selected_fg
            } else {
                theme.accent
            }),
        );
        x = nx.max(x + 2) + 1;
        frame.buffer_mut().set_stringn(
            x,
            row_y,
            &item.label,
            row.right().saturating_sub(x + hint_w as u16 + 2) as usize,
            if selected {
                base.add_modifier(Modifier::BOLD)
            } else {
                base
            },
        );
        let hint_x = row.right().saturating_sub(width(item.hint) as u16 + 1);
        frame
            .buffer_mut()
            .set_string(hint_x, row_y, item.hint, base.fg(theme.muted));
        hit_map.push(row, HitTarget::ContextItem(index));
    }
}
