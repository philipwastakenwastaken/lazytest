use std::time::Duration;

use anyhow::{Context, Result};

use lazytest::domain::TestNode;
use lazytest::runner::discovery::{self, ProjectInfo};
use lazytest::runner::DotnetClient;
use lazytest::runner::TestClient;
use lazytest::tui::app::App;
use lazytest::tui::event::{AppEvent, EventHandler};
use lazytest::tui::keys;

fn main() -> Result<()> {
    // Discover the test project
    let cwd = std::env::current_dir().context("failed to get current directory")?;
    let project_info = discovery::discover_project(&cwd)
        .context("failed to discover test project")?;

    let (project_dir, csproj_path) = match project_info {
        ProjectInfo::Project { csproj_path } => {
            let dir = csproj_path
                .parent()
                .expect("csproj should have parent")
                .to_path_buf();
            (dir, csproj_path)
        }
        ProjectInfo::Solution { test_projects, .. } => {
            let first = test_projects
                .into_iter()
                .next()
                .context("no test projects found in solution")?;
            let dir = first
                .parent()
                .expect("csproj should have parent")
                .to_path_buf();
            (dir, first)
        }
    };

    eprintln!("Discovered project: {}", csproj_path.display());
    eprintln!("Discovering tests...");

    let client = DotnetClient::new(&csproj_path.to_string_lossy());
    let test_names = client
        .discover_tests()
        .context("failed to discover tests")?;

    eprintln!("Found {} tests", test_names.len());

    let tree = TestNode::new(&test_names).compress();

    // Initialize TUI
    lazytest::tui::terminal::install_panic_hook();
    let mut terminal =
        lazytest::tui::terminal::init().context("failed to initialize terminal")?;

    let mut app = App::new(tree, project_dir);

    // Expand root level by default
    for node in &app.visible {
        if !node.is_leaf {
            app.expanded.insert(node.fqn.clone());
        }
    }
    app.refresh_visible();

    let event_handler = EventHandler::new(Duration::from_millis(250));

    // Main event loop
    loop {
        terminal.draw(|frame| lazytest::tui::draw(frame, &app))?;

        match event_handler.next() {
            Ok(AppEvent::Key(key)) => {
                if let Some(action) = keys::action_from_key(key) {
                    if matches!(action, keys::Action::Rediscover) {
                        // Re-discover tests
                        app.output_lines.push("Re-discovering tests...".to_string());
                        if let Ok(names) = client.discover_tests() {
                            let new_tree = TestNode::new(&names).compress();
                            app.tree = new_tree;
                            app.expanded.clear();
                            for node in &app.visible {
                                if !node.is_leaf {
                                    app.expanded.insert(node.fqn.clone());
                                }
                            }
                            app.refresh_visible();
                            app.output_lines
                                .push(format!("Found {} tests", names.len()));
                        }
                    } else {
                        app.handle_action(action);
                    }
                }
            }
            Ok(AppEvent::Tick) => {
                app.poll_test_events();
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
