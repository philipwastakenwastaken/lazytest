use std::time::Duration;

use anyhow::{Context, Result};

use lazytest::runner::discovery::ProjectInfo;
use lazytest::tui::app::App;
use lazytest::tui::bootstrap::{self, DefaultBootstrapDeps, StderrStartupReporter};
use lazytest::tui::event::{AppEvent, EventHandler};
use lazytest::tui::keys;

fn main() -> Result<()> {
    let cwd = std::env::current_dir().context("failed to get current directory")?;
    let startup_reporter = StderrStartupReporter;
    let bootstrapped = bootstrap::bootstrap_streaming_app_with_reporter(
        &cwd,
        &DefaultBootstrapDeps,
        &startup_reporter,
    )
    .context("failed to bootstrap app")?;

    match &bootstrapped.project_info {
        ProjectInfo::Project { csproj_path } => {
            eprintln!("Discovered project: {}", csproj_path.display());
        }
        ProjectInfo::Solution {
            path,
            test_projects,
        } => {
            eprintln!("Discovered solution: {}", path.display());
            eprintln!("Found {} test project(s):", test_projects.len());
            for p in test_projects {
                eprintln!("  • {}", p.display());
            }
        }
    }
    let mut app: App = bootstrapped.app;
    let client = bootstrapped.client;

    // Initialize TUI
    lazytest::tui::terminal::install_panic_hook();
    let mut terminal = lazytest::tui::terminal::init().context("failed to initialize terminal")?;

    let event_handler = EventHandler::new(Duration::from_millis(250));

    // Main event loop
    loop {
        terminal.draw(|frame| lazytest::tui::draw(frame, &app))?;

        match event_handler.next() {
            Ok(AppEvent::Key(key)) => {
                if app.show_copy_popup {
                    let popup_action = keys::popup_action_from_key(key);
                    app.handle_popup_action(popup_action);
                } else if app.handle_filter_key(key) {
                } else if let Some(action) = keys::action_from_key(key) {
                    let terminal_area = terminal.size()?.into();
                    if matches!(action, keys::Action::Rediscover) {
                        app.clear_status_message();
                        if app.discovery_in_progress {
                            app.status_message = Some("Wait for discovery to finish".to_string());
                        } else {
                            // Re-discover tests
                            app.output_lines.push("Re-discovering tests...".to_string());
                            if let Ok(count) = bootstrap::rediscover_app(&mut app, &client) {
                                app.output_lines.push(format!("Found {} tests", count));
                            }
                        }
                    } else {
                        app.handle_action_in_area(action, terminal_area);
                    }
                }
            }
            Ok(AppEvent::Mouse(mouse)) => {
                let terminal_area = terminal.size()?.into();
                app.handle_mouse(mouse, terminal_area);
            }
            Ok(AppEvent::Tick) => {
                app.tick();
                app.poll_test_events();
                app.poll_discovery_events();
            }
            Ok(AppEvent::Resize(_, _)) => {
                // Terminal will re-draw on next iteration
            }
            Err(_) => break,
        }

        if app.should_quit {
            break;
        }
    }

    lazytest::tui::terminal::restore().context("failed to restore terminal")?;
    Ok(())
}
