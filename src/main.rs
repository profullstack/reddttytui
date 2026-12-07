use std::fs::OpenOptions;
use std::io::{IsTerminal, Write, stdout};

use std::sync::Mutex;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use clap::Parser;
use reddttytui::app::App;
use reddttytui::cli::{Cli, ThemeArg};
use reddttytui::config::{ImageProtocolSetting, ProviderKind, Settings, ThemeMode};
use reddttytui::event::AppEvent;
use reddttytui::media::ImageManager;
use reddttytui::media::ImageMode;
use reddttytui::models::{FeedSort, FeedSpec};
use reddttytui::tui::Terminal;
use reddttytui::tui::input::Event;
use reddttytui::utils::text::normalize_subreddit;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tracing_subscriber::EnvFilter;
use tracing_subscriber::fmt::writer::BoxMakeWriter;

mod setup;

#[tokio::main]
async fn main() {
    if let Err(error) = run().await {
        eprintln!("reddttytui: {error:#}");
        std::process::exit(1);
    }
}

async fn run() -> Result<()> {
    let cli = Cli::parse();
    init_logging();
    if let Some(result) = reddttytui::commands::dispatch(&cli).await {
        return result;
    }

    let (config_path, mut warnings) = if let Some(path) = cli.config.clone() {
        (path, Vec::new())
    } else {
        Settings::migrate_default_config()
    };
    let loaded = Settings::load_checked(&config_path);
    let mut settings = loaded.settings;
    let mut config_corrupt = loaded.corrupt;
    let mut config_recovery = loaded.recovery;
    warnings.extend(loaded.warnings);

    let first_run = cli.config.is_none()
        && !cli.demo
        && cli.provider.is_none()
        && !cli.diagnostics
        && !config_path.exists()
        && stdout().is_terminal();
    if first_run {
        install_panic_hook();
        let no_color = cli.no_color || std::env::var_os("NO_COLOR").is_some();
        let mut terminal =
            Terminal::new(false, no_color).context("could not open the setup screen")?;
        let selected = setup::run(&mut terminal, no_color);
        terminal.restore();
        drop(terminal);
        std::thread::sleep(Duration::from_millis(40));
        match selected.context("could not read the setup screen input")? {
            Some(setup::SetupChoice::Preset(id)) => {
                let installed = reddttytui::config::presets::install(id, &config_path)
                    .map_err(anyhow::Error::msg)?;
                warnings.push(format!(
                    "Installed config: {}{}.",
                    installed.destination.display(),
                    installed
                        .backup
                        .as_ref()
                        .map(|backup| format!(
                            " (previous config backed up to {})",
                            backup.display()
                        ))
                        .unwrap_or_default()
                ));
                let reloaded = Settings::load_checked(&config_path);
                settings = reloaded.settings;
                config_corrupt = reloaded.corrupt;
                config_recovery = reloaded.recovery;
                warnings.extend(reloaded.warnings);
            }
            Some(setup::SetupChoice::CustomRedlib(url)) => {
                let mut custom = Settings::default();
                custom.provider.kind = ProviderKind::Redlib;
                custom.provider.html.redlib_instance = url.clone();
                custom.provider.html.allow_network = true;
                custom
                    .save(&config_path)
                    .map_err(|error| anyhow::anyhow!("could not save custom config: {error}"))?;
                warnings.push(format!(
                    "Custom Redlib instance saved: {url}. HTML network access was explicitly enabled for this source."
                ));
                let reloaded = Settings::load_checked(&config_path);
                settings = reloaded.settings;
                config_corrupt = reloaded.corrupt;
                config_recovery = reloaded.recovery;
                warnings.extend(reloaded.warnings);
            }
            None => {
                settings.provider.kind = ProviderKind::Demo;
                warnings.push("No config installed; using demo data for this session.".into());
            }
        }
    }

    let config_theme = settings.general.theme;
    let config_images_enabled = settings.images.enabled;
    let config_images_protocol = settings.images.protocol;
    let config_provider = settings.provider.clone();

    if cli.demo
        && cli
            .provider
            .is_some_and(|p| p != reddttytui::cli::ProviderArg::Demo)
    {
        bail!("--demo and --provider select different sources; choose one");
    }
    if cli.demo {
        settings.provider.kind = ProviderKind::Demo;
    } else if let Some(provider) = cli.provider {
        settings.provider.kind = provider.into();
    }
    if let Some(instance) = &cli.redlib_instance {
        settings.provider.html.redlib_instance =
            reddttytui::config::validate_html_base(instance).map_err(anyhow::Error::msg)?;
    }
    if cli.allow_network {
        settings.provider.html.allow_network = true;
        warnings
            .push("Network access explicitly enabled for HTML providers for this session.".into());
    }
    if let Some(theme) = cli.theme {
        settings.general.theme = match theme {
            ThemeArg::Hq => ThemeMode::Hq,
            ThemeArg::Dark => ThemeMode::Dark,
            ThemeArg::Light => ThemeMode::Light,
            ThemeArg::Latte => ThemeMode::Latte,
            ThemeArg::Frappe => ThemeMode::Frappe,
            ThemeArg::Macchiato => ThemeMode::Macchiato,
            ThemeArg::Mocha => ThemeMode::Mocha,
            ThemeArg::HighContrast => ThemeMode::HighContrast,
            ThemeArg::Mono => ThemeMode::Mono,
            ThemeArg::Dracula => ThemeMode::Dracula,
            ThemeArg::Nord => ThemeMode::Nord,
            ThemeArg::TokyoNight => ThemeMode::TokyoNight,
            ThemeArg::Gruvbox => ThemeMode::Gruvbox,
            ThemeArg::Matrix => ThemeMode::Matrix,
        };
    }
    let no_color = cli.no_color || std::env::var_os("NO_COLOR").is_some();
    if no_color {
        // Session-only: do not change the saved theme. Disable image colours
        // as well so strict no-colour output stays consistent.
        settings.images.enabled = false;
        warnings.push(
            "NO_COLOR/no-color: using terminal default colours and disabling images for this session."
                .into(),
        );
    }
    if cli.no_images {
        settings.images.enabled = false;
    }
    if let Some(protocol) = cli.images_protocol {
        settings.images.protocol = protocol.into();
        if protocol == reddttytui::cli::ProtocolArg::Disabled {
            settings.images.enabled = false;
        }
    }

    let initial_spec = match &cli.subreddit {
        Some(raw) => match normalize_subreddit(raw) {
            Some(name) => Some(FeedSpec::Subreddit(name)),
            None => bail!("invalid --subreddit value `{raw}`"),
        },
        None => None,
    };
    let initial_sort = match &cli.sort {
        Some(raw) => match FeedSort::from_str_loose(raw) {
            Some(sort) => Some(sort),
            None => bail!(
                "invalid --sort value `{raw}` (expected best, hot, new, top, rising or controversial)"
            ),
        },
        None => None,
    };

    if cli.diagnostics {
        print_diagnostics(&settings, &cli, &config_path, &initial_spec, &warnings);
        return Ok(());
    }

    tracing::info!(
        config = %reddttytui::utils::text::sanitize(&config_path.display().to_string()),
        demo = cli.demo,
        provider = settings.provider.kind.label(),
        "starting reddttytui"
    );
    let setup = reddttytui::accounts::startup_provider(&cli, &settings)?;
    let mut notices = warnings;
    notices.extend(setup.notices);

    let (tx, rx) = unbounded_channel();
    install_panic_hook();
    // hqtui enters raw mode and the alternate screen, turns on any-motion
    // mouse tracking with SGR coordinates, bracketed paste and focus events,
    // and restores all of it on drop, panic, SIGTERM and SIGHUP.
    let mut terminal = Terminal::new(settings.ui.mouse_enabled, no_color)
        .context("could not initialise the terminal")?;

    terminal
        .draw(|frame| {
            let block = reddttytui::tui::Paragraph::new(format!(
                "{}  REDDTTYTUI\n\nStarting…",
                hqtui::icon("rocket")
            ))
            .alignment(reddttytui::tui::Alignment::Center)
            .style(
                reddttytui::tui::Style::default()
                    .fg(reddttytui::tui::Color::Rgb(255, 92, 20))
                    .add_modifier(reddttytui::tui::Modifier::BOLD),
            );
            let area = frame.area();
            let y = area.height / 2;
            frame.render_widget(
                block,
                reddttytui::tui::Rect::new(0, y.saturating_sub(1), area.width, 3),
            );
        })
        .context("could not draw the startup screen")?;

    let capabilities = terminal.capabilities.clone();
    let detected = ImageMode::detect(&capabilities.program, capabilities.tmux);
    let mut image_notices = Vec::new();
    match settings.images.protocol {
        ImageProtocolSetting::Iterm2 | ImageProtocolSetting::Sixel => image_notices.push(format!(
            "Image protocol {} draws over the cell grid and cannot survive redraws; using truecolor half-blocks.",
            settings.images.protocol.label()
        )),
        ImageProtocolSetting::Kitty if detected == ImageMode::HalfBlocks => image_notices.push(
            "Image protocol forced to kitty. If images do not appear, use protocol = \"auto\".".into(),
        ),
        _ => {}
    }
    tracing::info!(program = %capabilities.program, mode = detected.label(), "terminal detected");
    notices.extend(image_notices);
    let images = ImageManager::new(detected, &settings, tx.clone());

    let mut app = App::new(
        setup.provider,
        settings,
        config_path.clone(),
        images,
        tx.clone(),
        initial_spec,
        initial_sort,
        notices,
    );
    // CLI flags are session overrides. Only in-app theme changes should update
    // the persisted theme; image settings have no in-app editor yet.
    app.persist_theme = config_theme;
    app.persist_images_enabled = config_images_enabled;
    app.persist_images_protocol = config_images_protocol;
    app.persist_provider = config_provider;
    app.no_color = no_color;
    app.config_corrupt = config_corrupt;
    app.config_recovery = config_recovery;
    // Show who is signed in. An explicit --demo/--provider session is not an
    // account session, so it shows "Log in" instead.
    if cli.provider.is_none() && !cli.demo {
        let store = app.account_store();
        let active = match &cli.account {
            Some(id) => store.get(id).cloned(),
            None => store.active().cloned(),
        };
        app.account_label = active.map(|account| account.display());
    }

    app.request_subscriptions();
    let initial_size = terminal.size();
    app.set_size(initial_size.width, initial_size.height);
    app.prepare();
    terminal
        .draw(|frame| reddttytui::ui::render(frame, &mut app))
        .context("could not draw the first frame")?;
    app.dirty = false;

    let kitty = matches!(app.images.mode(), ImageMode::Kitty { .. });
    let tmux = capabilities.tmux;
    run_loop(&mut terminal, &mut app, rx).await?;

    // Persist the final reading context, but never override an explicit config
    // recovery action.
    app.finalize_on_exit();
    if kitty {
        terminal.write_raw(&reddttytui::media::termimage::kitty_delete_all(tmux));
    }
    terminal.set_title("Terminal");
    terminal.restore();
    drop(terminal);
    // Let the terminal process the alternate-screen switch before the shell
    // writes its next prompt/output; multiplexers batch escape sequences.
    std::thread::sleep(Duration::from_millis(40));
    let _ = writeln!(stdout());
    Ok(())
}

async fn run_loop(
    terminal: &mut Terminal,
    app: &mut App,
    mut rx: UnboundedReceiver<AppEvent>,
) -> Result<()> {
    // 60 Hz: drain terminal input, advance animations, draw if anything
    // changed. Async results (feeds, comments, images) arrive on `rx` and are
    // folded in as they land.
    let mut tick = tokio::time::interval(Duration::from_millis(16));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            event = rx.recv() => {
                let Some(event) = event else { break };
                app.handle_event(event);
                while let Ok(event) = rx.try_recv() {
                    app.handle_event(event);
                }
            }
            _ = tick.tick() => {
                if terminal.terminated() {
                    break;
                }
                for event in terminal.poll_events() {
                    tracing::debug!(?event, "input");
                    match event {
                        Event::Key(key) => app.handle_event(AppEvent::Key(key)),
                        Event::Mouse(mouse) => app.handle_event(AppEvent::Mouse(mouse)),
                        Event::Paste(text) => app.handle_event(AppEvent::Paste(text)),
                        Event::Resize(w, h) => app.handle_event(AppEvent::Resize(w, h)),
                        Event::FocusGained => {
                            // Another program may have scribbled on the screen.
                            terminal.clear();
                            app.dirty = true;
                        }
                        Event::FocusLost => {}
                    }
                    if app.should_quit {
                        break;
                    }
                }
                // Tick decides dirtiness from animations alone; keep whatever
                // input in this same pass already asked for.
                let input_dirty = app.dirty;
                app.handle_event(AppEvent::Tick);
                app.dirty |= input_dirty;
            }
        }
        let title = reddttytui::utils::text::ellipsize(
            &reddttytui::utils::text::sanitize(&format!("ReddTTYtui — {}", app.breadcrumb())),
            120,
        );
        terminal.set_title(&title);
        if app.should_quit {
            break;
        }
        for upload in app.images.take_uploads() {
            terminal.write_raw(&upload);
        }
        if !app.dirty {
            continue;
        }
        if app.force_clear {
            terminal.clear();
            app.force_clear = false;
        }
        let size = terminal.size();
        app.set_size(size.width, size.height);
        app.prepare();
        terminal
            .draw(|frame| reddttytui::ui::render(frame, app))
            .context("could not draw the interface")?;
        app.dirty = false;
    }

    // A last explicit save is safe: persist() only writes settings that the
    // application already owns. It also reports failures as a toast, which is
    // harmless on the way out.
    app.persist();
    Ok(())
}

fn install_panic_hook() {
    // hqtui restores the terminal on panic; this only records the panic.
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        tracing::error!(panic = %info, "reddttytui panicked");
        previous(info);
    }));
}

fn init_logging() {
    let dir = Settings::cache_dir();
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("reddttytui.log");
    let file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .ok();
    if let Some(file) = &file {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
        }
        let _ = file;
    }
    let writer: BoxMakeWriter = match file {
        Some(file) => BoxMakeWriter::new(Mutex::new(file)),
        None => BoxMakeWriter::new(std::io::stderr),
    };
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("reddttytui=info,warn"));
    let _ = tracing_subscriber::fmt()
        .with_writer(writer)
        .with_ansi(false)
        .with_env_filter(filter)
        .try_init();
}

fn print_diagnostics(
    settings: &Settings,
    cli: &Cli,
    effective_config: &std::path::Path,
    initial_spec: &Option<FeedSpec>,
    warnings: &[String],
) {
    let credentials = settings.reddit_credentials();
    let mode = match settings.provider.kind {
        ProviderKind::Demo => "demo (explicit)",
        ProviderKind::Auto if credentials.is_some() => "live OAuth (auto-detected credentials)",
        ProviderKind::Auto => "demo fallback (auto; no Reddit credentials)",
        ProviderKind::Reddit => "Reddit OAuth (explicit)",
        ProviderKind::OldReddit => "Old Reddit HTML",
        ProviderKind::Redlib => "Redlib HTML",
    };

    println!("reddttytui {}", env!("CARGO_PKG_VERSION"));
    println!(
        "platform: {} / {}",
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    println!(
        "terminal: TERM={} TERM_PROGRAM={} COLORTERM={}",
        std::env::var("TERM").unwrap_or_else(|_| "unset".into()),
        std::env::var("TERM_PROGRAM").unwrap_or_else(|_| "unset".into()),
        std::env::var("COLORTERM").unwrap_or_else(|_| "unset".into())
    );
    println!("stdout is a terminal: {}", stdout().is_terminal());
    println!(
        "config: {}",
        reddttytui::utils::text::sanitize(&effective_config.display().to_string())
    );
    println!(
        "settings: {}",
        reddttytui::utils::text::sanitize(&settings.redacted_summary())
    );
    println!(
        "reddit: credentials={} refresh_token={} user_agent_set={}",
        credentials.is_some(),
        credentials
            .as_ref()
            .is_some_and(|c| c.refresh_token.is_some()),
        !settings.reddit.user_agent.trim().is_empty()
    );
    println!("provider mode: {mode}");
    println!(
        "html provider: allow_network={} redlib_instance={}",
        settings.provider.html.allow_network,
        if settings.provider.html.redlib_instance.is_empty() {
            "unset".to_string()
        } else {
            reddttytui::utils::text::sanitize(&settings.provider.html.redlib_instance)
        }
    );
    println!(
        "initial view: {}",
        initial_spec
            .as_ref()
            .map(FeedSpec::title)
            .unwrap_or_else(|| settings.general.default_feed.clone())
    );
    println!("secret values are never printed");

    let caps = hqtui::capabilities::detect_capabilities(&Default::default());
    let mode = ImageMode::detect(&caps.program, caps.tmux);
    println!(
        "terminal (hqtui): program={} colors={} unicode={} mouse={} sync={} tmux={} ssh={}",
        caps.program,
        caps.colors.as_str(),
        caps.unicode,
        caps.mouse,
        caps.synchronized_output,
        caps.tmux,
        caps.ssh
    );
    println!(
        "images: enabled={} configured={} effective={}",
        settings.images.enabled,
        settings.images.protocol.label(),
        reddttytui::media::renderer::mode_for(settings.images.protocol, mode).label()
    );
    println!(
        "icons: {} (set NERD_FONT=1 if your terminal font has Nerd Font glyphs)",
        format!(
            "{:?}",
            hqtui::icons::icon_mode_in(&hqtui::capabilities::process_env())
        )
        .to_lowercase()
    );

    if !warnings.is_empty() {
        println!("config warnings:");
        for warning in warnings {
            println!("  - {}", reddttytui::utils::text::sanitize(warning));
        }
    }
    println!(
        "notes: Reddit OAuth access is sunsetting; HTML providers are not the official API and require provider.html.allow_network plus your own terms/permission check. No live access is claimed without a successful run. See docs/API_ACCESS.md."
    );
    let _ = cli;
}
