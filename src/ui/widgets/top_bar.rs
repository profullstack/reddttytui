use crate::tui::Frame;
use crate::tui::Paragraph;
use crate::tui::{Constraint, Layout, Rect};
use crate::tui::{Line, Span};
use crate::tui::{Modifier, Style};

use crate::ui::theme::Theme;
use crate::utils::text::{ellipsize, width};

#[allow(clippy::too_many_arguments)]
pub fn render(
    frame: &mut Frame,
    area: Rect,
    title: &str,
    provider_label: &str,
    demo: bool,
    provider_status: Option<&str>,
    loading: bool,
    spinner: &str,
    account: Option<&str>,
    theme: &Theme,
) -> (u16, bool) {
    if area.height == 0 || area.width == 0 {
        return (0, false);
    }
    frame.render_widget(Paragraph::new("").style(theme.surface_alt_style()), area);

    let label = crate::utils::text::sanitize(provider_label);
    let short_label = label.split(" · ").next().unwrap_or(&label);
    let mode = format!("● {label}");
    let short_mode = format!("● {short_label}");
    let status = provider_status.map(crate::utils::text::sanitize);
    let mode_style = if demo {
        theme.warning()
    } else {
        theme.success()
    };
    let spinner_prefix = if loading {
        format!("{spinner}  ")
    } else {
        " ".to_string()
    };
    // Choose the richest badge that leaves room for the view title. Status is
    // more important than the help affordance, and the provider badge survives
    // at narrow widths so demo content never looks live.
    let candidates = if let Some(status) = &status {
        vec![
            format!("{spinner_prefix}{mode} — {status}   ? Help "),
            format!("{spinner_prefix}{mode} — {status} "),
            format!("{spinner_prefix}{short_mode} — {status}   ? Help "),
            format!("{spinner_prefix}{short_mode} — {status} "),
            format!("{spinner_prefix}{mode}   ? Help "),
            format!("{spinner_prefix}{short_mode}   ? Help "),
            format!("{spinner_prefix}{mode} "),
            format!("{spinner_prefix}{short_mode} "),
        ]
    } else {
        vec![
            format!("{spinner_prefix}{mode}   ? Help "),
            format!("{spinner_prefix}{short_mode}   ? Help "),
            format!("{spinner_prefix}{mode} "),
            format!("{spinner_prefix}{short_mode} "),
        ]
    };
    let right = candidates
        .into_iter()
        .find(|candidate| width(candidate) + 16 <= area.width as usize)
        .unwrap_or_else(|| format!("{mode} "));
    let right_width = width(&right) as u16;
    let show_right = !right.is_empty() && area.width > right_width;
    let show_help = right.contains("? Help");
    let show_status = status.is_some() && right.contains('—');
    let selected_mode = if right.contains(&mode) {
        mode.clone()
    } else {
        short_mode
    };

    let brand = Span::styled(
        brand_text(area.width),
        Style::default()
            .fg(theme.on_accent)
            .bg(theme.accent)
            .add_modifier(Modifier::BOLD),
    );
    let title = crate::utils::text::sanitize(title);
    let chip = account_chip(area.width, account);
    let lead =
        (width(&brand_text(area.width)) + width(&theme_chip(area.width)) + width(&chip) + 3) as u16;
    let title_width =
        area.width
            .saturating_sub(lead)
            .saturating_sub(if show_right { right_width + 1 } else { 0 }) as usize;
    let title = ellipsize(&title, title_width);

    let left = Line::from(vec![
        brand,
        Span::styled(
            theme_chip(area.width),
            Style::default().fg(theme.accent).bg(theme.surface_alt),
        ),
        Span::styled(
            chip.clone(),
            Style::default()
                .fg(if account.is_some() {
                    theme.success
                } else {
                    theme.info
                })
                .bg(theme.surface_alt),
        ),
        Span::styled(" › ", Style::default().fg(theme.muted)),
        Span::styled(title, Style::default().fg(theme.text_dim)),
    ]);
    frame.render_widget(
        Paragraph::new(left).style(theme.surface_alt_style()),
        Rect::new(
            area.x,
            area.y,
            area.width
                .saturating_sub(if show_right { right_width } else { 0 }),
            1,
        ),
    );

    if show_right && area.width > right_width {
        let [left_area, right_area] =
            Layout::horizontal([Constraint::Min(0), Constraint::Length(right_width)]).areas(area);
        let _ = left_area;
        let mut spans = Vec::new();
        if loading {
            spans.push(Span::styled(
                format!("{spinner} "),
                Style::default().fg(theme.accent),
            ));
        }
        spans.push(Span::styled(
            selected_mode,
            mode_style.add_modifier(Modifier::BOLD),
        ));
        if show_status {
            spans.push(Span::styled(
                format!(" — {}", status.unwrap_or_default()),
                Style::default().fg(theme.danger),
            ));
        }
        if show_help {
            spans.push(Span::styled("   ? Help ", Style::default().fg(theme.muted)));
        } else {
            spans.push(Span::raw(" "));
        }
        frame.render_widget(
            Paragraph::new(Line::from(spans))
                .style(theme.surface_alt_style())
                .alignment(crate::tui::Alignment::Right),
            right_area,
        );
    }
    (if show_right { right_width } else { 0 }, show_help)
}

/// Make the top bar's chips clickable. Positions mirror what `render` drew:
/// brand and theme chip on the left, provider badge and help on the right.
pub fn register_hits(
    area: Rect,
    right_width: u16,
    show_help: bool,
    account: Option<&str>,
    hit_map: &mut crate::app::hit::HitMap,
) {
    use crate::app::hit::HitTarget;
    use crate::app::modal::CommandId;
    use crate::tui::input::{KeyCode, KeyEvent, KeyModifiers};
    if area.height == 0 || area.width < 16 {
        return;
    }
    let brand_w = width(&brand_text(area.width)) as u16;
    hit_map.push(
        Rect::new(area.x, area.y, brand_w, 1),
        HitTarget::Sidebar(crate::models::FeedSpec::Home),
    );
    let theme_w = width(&theme_chip(area.width)) as u16;
    if theme_w > 0 {
        hit_map.push(
            Rect::new(area.x + brand_w, area.y, theme_w, 1),
            HitTarget::Command(CommandId::ThemeNext),
        );
    }
    let chip_w = width(&account_chip(area.width, account)) as u16;
    if chip_w > 0 {
        hit_map.push(
            Rect::new(area.x + brand_w + theme_w, area.y, chip_w, 1),
            HitTarget::Key(KeyEvent::new(KeyCode::Char('L'), KeyModifiers::SHIFT)),
        );
    }
    if right_width == 0 || right_width >= area.width {
        return;
    }
    let right_x = area.right() - right_width;
    let help_w: u16 = if show_help { 10 } else { 0 };
    let badge_w = right_width.saturating_sub(help_w);
    hit_map.push(
        Rect::new(right_x, area.y, badge_w, 1),
        HitTarget::Command(CommandId::ChangeSource),
    );
    if show_help {
        hit_map.push(
            Rect::new(area.right() - help_w, area.y, help_w, 1),
            HitTarget::Key(KeyEvent::new(KeyCode::Char('?'), KeyModifiers::NONE)),
        );
    }
}

fn brand_text(columns: u16) -> String {
    if columns < 40 {
        " REDDTTYTUI ".to_string()
    } else {
        format!(" {} REDDTTYTUI ", crate::ui::icons::brand())
    }
}

/// The signed-in account, or a "Log in" button, between the theme chip and
/// the breadcrumb. Shortened on narrow screens, hidden on tiny ones.
fn account_chip(columns: u16, account: Option<&str>) -> String {
    if columns < 60 {
        return String::new();
    }
    let icon = crate::ui::icons::icon(if account.is_some() {
        "user-circle"
    } else {
        "log-in"
    });
    let text = match account {
        Some(label) => label.split(" · ").next().unwrap_or(label).to_string(),
        None => "Log in".to_string(),
    };
    format!(
        " {icon} {} ",
        ellipsize(&crate::utils::text::sanitize(&text), 24)
    )
}

fn theme_chip(columns: u16) -> String {
    if columns < 40 {
        String::new()
    } else {
        format!(" {} ", crate::ui::icons::icon("theme"))
    }
}
