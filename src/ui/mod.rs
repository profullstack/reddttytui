pub mod icons;
pub mod layout;
pub mod screens;
pub mod theme;
pub mod widgets;

use crate::tui::Block;
use crate::tui::Frame;

use crate::app::{App, View};
use crate::ui::theme::Theme;

pub const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

pub fn spinner_char(index: usize) -> &'static str {
    SPINNER[index % SPINNER.len()]
}

pub fn render(frame: &mut Frame, app: &mut App) {
    let theme: Theme = app.theme();
    if frame.area().width < 16 || frame.area().height < 5 {
        frame.render_widget(Block::default().style(theme.base()), frame.area());
        frame.render_widget(
            crate::tui::Paragraph::new("Terminal too small — resize to at least 16×5.")
                .style(theme.base())
                .alignment(crate::tui::Alignment::Center),
            frame.area(),
        );
        return;
    }
    let root = layout::root(frame.area());
    frame.render_widget(Block::default().style(theme.base()), frame.area());
    app.hit_map.clear();

    let spinner = spinner_char(app.spinner);
    let spinner_index = app.spinner;

    let title = app.breadcrumb();
    let loading = match app.nav.last() {
        Some(View::Feed(feed)) => feed.loading_initial || feed.loading_more || feed.refreshing,
        Some(View::Post(post)) => post.post_loading || post.comments_loading,
        _ => false,
    };

    if root.top.height > 0 {
        let (right_width, show_help) = widgets::top_bar::render(
            frame,
            root.top,
            &title,
            &app.provider_label,
            app.demo,
            app.provider_status
                .filter(|status| *status != crate::providers::ProviderStatus::Available)
                .map(|status| status.label()),
            loading,
            spinner,
            app.account_label.as_deref(),
            &theme,
        );
        widgets::top_bar::register_hits(
            root.top,
            right_width,
            show_help,
            app.account_label.as_deref(),
            &mut app.hit_map,
        );
    }

    {
        let App {
            nav,
            settings,
            focus,
            images,
            sidebar,
            provider,
            demo,
            revealed,
            library,
            hit_map,
            ..
        } = app;
        match nav.last_mut() {
            Some(View::Feed(feed)) => {
                screens::feed::render(
                    frame,
                    root.body,
                    feed,
                    settings,
                    *focus,
                    images,
                    sidebar,
                    provider.as_ref(),
                    *demo,
                    spinner,
                    spinner_index,
                    revealed,
                    library,
                    &theme,
                    hit_map,
                );
            }
            Some(View::Post(post)) => {
                screens::post::render(
                    frame,
                    root.body,
                    post,
                    settings,
                    *focus,
                    images,
                    spinner,
                    spinner_index,
                    revealed,
                    &library.read_comments,
                    &theme,
                    hit_map,
                );
            }
            Some(View::Gallery(gallery)) => {
                screens::gallery::render(
                    frame,
                    root.body,
                    gallery,
                    settings,
                    images,
                    spinner_index,
                    &theme,
                    hit_map,
                );
            }
            None => {}
        }
    }

    if root.status.height > 0 {
        widgets::status_bar::render(
            frame,
            root.status,
            app.nav.last(),
            app.focus,
            app.modal.as_ref(),
            &theme,
            &mut app.hit_map,
            app.hover.as_ref(),
        );
    }

    if let Some(modal) = &app.modal {
        // Keep the top bar and status hints, but remove the noisy feed behind
        // the modal. Search/help/sort then read as a single focused surface.
        frame.render_widget(crate::tui::Clear, root.body);
        frame.render_widget(crate::tui::Block::default().style(theme.base()), root.body);
        screens::overlays::render_modal(
            frame,
            frame.area(),
            modal,
            &app.library,
            &app.settings,
            &app.health,
            &app.provider_label,
            app.demo,
            &app.images,
            app.config_corrupt,
            &theme,
            &mut app.hit_map,
        );
    }

    paint_hover(frame, app, &theme);

    // Notifications must be the last visual layer: modal actions such as
    // "Test now", filter changes and image-protocol switches need visible
    // success/error feedback.
    let notification_area = if app.modal.is_some() {
        // Keep modal footer controls visible: modal feedback shares the
        // status-bar row instead of painting over the modal body.
        root.status
    } else {
        match app.nav.last() {
            Some(View::Feed(_)) => layout::feed(root.body, &app.settings, true).feed,
            _ => root.body,
        }
    };
    screens::overlays::render_notifications(frame, notification_area, &app.notifications, &theme);

    if let Some(menu) = &app.context_menu {
        widgets::context_menu::render(frame, menu, &theme, &mut app.hit_map);
    }

    if let (Some(panel), Some(store)) = (&app.accounts_panel, &app.accounts) {
        widgets::accounts_panel::render(
            frame,
            panel,
            store.list(),
            store.active_id(),
            spinner_char(app.spinner),
            &theme,
            &mut app.hit_map,
        );
    }
}

/// Light up whatever the mouse is over. Runs after everything else is drawn
/// (but before notifications), so it can work from the hit map alone instead
/// of threading a hover flag through every widget.
fn paint_hover(frame: &mut Frame, app: &App, theme: &Theme) {
    use crate::app::hit::HitTarget;
    let Some(hover) = &app.hover else {
        return;
    };
    // The last matching area is the one on top, the same rule clicks use.
    let Some(rect) = app
        .hit_map
        .iter()
        .filter(|area| &area.target == hover)
        .map(|area| area.rect)
        .last()
    else {
        return;
    };
    let buf = frame.buffer_mut();
    match hover {
        HitTarget::FeedPost(_) => {
            // Cards keep their body; only the frame lights up.
            if rect.width < 2 || rect.height == 0 {
                return;
            }
            let accent = crate::tui::Style::default().fg(theme.accent_soft);
            let mut edge = Vec::new();
            for x in rect.left()..rect.right() {
                edge.push((x, rect.top()));
                edge.push((x, rect.bottom().saturating_sub(1)));
            }
            for y in rect.top()..rect.bottom() {
                edge.push((rect.left(), y));
                edge.push((rect.right().saturating_sub(1), y));
            }
            for (x, y) in edge {
                if is_border(buf, x, y) {
                    buf.set_style(crate::tui::Rect::new(x, y, 1, 1), accent);
                }
            }
        }
        // The status-bar hints draw their own hover state.
        HitTarget::Key(_) => {}
        _ if rect.height <= 3 => {
            buf.set_style(rect, crate::tui::Style::default().bg(theme.elevated));
        }
        _ => {}
    }
}

fn is_border(buf: &crate::tui::Buffer, x: u16, y: u16) -> bool {
    buf.cell((x, y)).is_some_and(|cell| {
        matches!(
            cell.symbol(),
            "─" | "│" | "╭" | "╮" | "╰" | "╯" | "┌" | "┐" | "└" | "┘" | "━" | "┃"
        )
    })
}
