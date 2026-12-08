//! The "Join groups" box.

use crate::app::hit::{HitMap, HitTarget};
use crate::app::join::JoinGroupsModal;
use crate::tui::Frame;
use crate::tui::Rect;
use crate::tui::{Line, Paragraph, Span};
use crate::tui::{Modifier, Style};
use crate::ui::layout;
use crate::ui::theme::Theme;
use crate::utils::text::{ellipsize, width};

use super::overlays::{inner_of, modal_frame};

pub fn render_join(
    frame: &mut Frame,
    area: Rect,
    modal: &JoinGroupsModal,
    favorites: &[String],
    theme: &Theme,
    hit_map: &mut HitMap,
) {
    let rect = layout::centered(
        area,
        area.width.saturating_sub(4).clamp(30, 90),
        area.height.saturating_sub(2).clamp(10, 24),
    );
    modal_frame(frame, rect, "Join groups", theme);
    let inner = inner_of(rect);
    hit_map.push(inner, HitTarget::ModalBody);

    // Filter line.
    let label = "Filter: ";
    let line = Line::from(vec![
        Span::styled(label, Style::default().fg(theme.muted)),
        Span::styled(
            modal.query.value.clone(),
            Style::default().fg(theme.text).bg(theme.code_bg),
        ),
    ]);
    frame.render_widget(
        Paragraph::new(line).style(Style::default().bg(theme.elevated)),
        Rect::new(inner.x, inner.y, inner.width, 1),
    );
    frame.set_cursor_position(crate::tui::Position::new(
        (inner.x + width(label) as u16 + modal.query.cursor as u16)
            .min(inner.right().saturating_sub(1)),
        inner.y,
    ));
    let hint = if modal.query.value.is_empty() {
        "Suggestions. Type to search every name; a.b that does not exist yet is created when opened."
    } else if modal.loading.is_some() {
        "Searching…"
    } else {
        "Matches"
    };
    frame.render_widget(
        Paragraph::new(ellipsize(hint, inner.width as usize))
            .style(Style::default().fg(theme.muted).bg(theme.elevated)),
        Rect::new(inner.x, inner.y + 1, inner.width, 1),
    );

    // Results.
    let top = inner.y + 3;
    let bottom = inner.bottom().saturating_sub(1);
    let rows = bottom.saturating_sub(top) as usize;
    let start = (modal.selected + 1).saturating_sub(rows.max(1));
    if let Some(error) = &modal.error {
        frame.render_widget(
            Paragraph::new(ellipsize(error, inner.width as usize))
                .style(Style::default().fg(theme.danger).bg(theme.elevated)),
            Rect::new(inner.x, top, inner.width, 1),
        );
    } else if modal.results.is_empty() && modal.loading.is_none() {
        frame.render_widget(
            Paragraph::new("No groups match.")
                .style(Style::default().fg(theme.muted).bg(theme.elevated)),
            Rect::new(inner.x, top, inner.width, 1),
        );
    }
    for (offset, group) in modal.results.iter().enumerate().skip(start).take(rows) {
        let y = top + (offset - start) as u16;
        let selected = offset == modal.selected;
        let favorite = favorites
            .iter()
            .any(|f| f.eq_ignore_ascii_case(&group.name));
        let mark = if group.joined {
            "✓ "
        } else if favorite {
            "★ "
        } else {
            "  "
        };
        let kind = if group.kind == "hierarchy" {
            "all groups"
        } else {
            ""
        };
        let threads = if group.threads > 0 {
            format!("{} threads", group.threads)
        } else {
            String::new()
        };
        let detail = [group.description.as_str(), kind, threads.as_str()]
            .iter()
            .filter(|s| !s.is_empty())
            .cloned()
            .collect::<Vec<_>>()
            .join(" · ");
        let name_w = 28usize.min(inner.width as usize / 2);
        let base = if selected {
            Style::default()
                .fg(theme.selected_fg)
                .bg(theme.selected_bg)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(theme.text).bg(theme.elevated)
        };
        let row = Line::from(vec![
            Span::styled(mark, base.fg(theme.accent)),
            Span::styled(
                format!("{:<name_w$} ", ellipsize(&group.name, name_w)),
                base,
            ),
            Span::styled(
                ellipsize(&detail, (inner.width as usize).saturating_sub(name_w + 3)),
                if selected { base } else { base.fg(theme.muted) },
            ),
        ]);
        let row_rect = Rect::new(inner.x, y, inner.width, 1);
        frame.render_widget(Paragraph::new(row).style(base), row_rect);
        hit_map.push(row_rect, HitTarget::ModalItem(offset));
    }

    frame.render_widget(
        Paragraph::new(ellipsize(
            "↑/↓ choose · Enter join/leave · → open · Esc close",
            inner.width as usize,
        ))
        .style(Style::default().fg(theme.muted).bg(theme.elevated)),
        Rect::new(inner.x, inner.bottom().saturating_sub(1), inner.width, 1),
    );
}
