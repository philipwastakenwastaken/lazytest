# LazyTest

A terminal user interface (TUI) for discovering and running C# (.NET) tests — inspired by [lazygit](https://github.com/jesseduffield/lazygit) and [lazydocker](https://github.com/jesseduffield/lazydocker).

## Features

- **Auto-detect** `.sln` or `.csproj` test projects from the current directory
- **Namespace tree** — browse tests as an expandable/collapsible hierarchy
- **Live output** — test results stream in real-time in the right panel
- **Clipboard copy** — yank the full output panel to the system clipboard
- **Status icons** — `✓` passed, `✗` failed, `○` not run, `⟳` running
- **Namespace aggregation** — namespaces show the worst child status
- **vim-style navigation** — `j`/`k`, `h`/`l`, `g`/`G`

## UI Layout

```
┌─── Tests (30%) ─────────────┬─── Output (70%) ──────────────────┐
│ ▼ MyProject.Tests           │ Running: MyProject.Tests.Auth...  │
│   ▼ Auth                    │                                    │
│     ✓ LoginTest             │ ✓ LoginTest (42ms)                │
│     ✗ LogoutTest            │ ✗ LogoutTest                      │
│     ○ RefreshTokenTest      │   Expected: true                  │
│   ▶ Payments                │   Actual: false                   │
│   ⟳ Orders                  │                                    │
│                             │ 1 passed, 1 failed, 1 not run     │
└─────────────────────────────┴────────────────────────────────────┘
```

## Installation

```bash
cargo install --path .
```

Or build from source:

```bash
cargo build --release
./target/release/lazytest
```

## Usage

Navigate to a directory containing a `.sln` or `.csproj` file and run:

```bash
lazytest
```

The app will:
1. Walk up the directory tree to find a `.sln` or `.csproj`
2. Run `dotnet restore` and `dotnet build`
3. Discover all tests via `dotnet vstest`
4. Display the test tree in the TUI

## Key Bindings

| Key | Action |
|-----|--------|
| `j` / `↓` | Move cursor down |
| `k` / `↑` | Move cursor up |
| `Enter` | Run tests for selected node |
| `y` | Open copy menu |
| `y` then `o` | Copy the Output panel to clipboard |
| `y` then `t` | Copy the selected node's FQN to clipboard |
| `Space` / `→` / `l` | Expand/collapse namespace |
| `←` / `h` | Collapse or go to parent |
| `q` / `Ctrl+C` | Quit |
| `g` | Go to top |
| `G` | Go to bottom |
| `r` | Re-discover tests |
| `PageUp` | Scroll output up |
| `PageDown` | Scroll output down |

## Architecture

The crate uses a layered module architecture with strict dependency direction: `tui → runner → domain`.

```
src/
├── main.rs                     # Thin entry point
├── lib.rs                      # Crate root
├── error.rs                    # Unified error types (thiserror)
│
├── domain/                     # Pure business logic — no I/O
│   ├── test_node.rs            # Test namespace tree
│   ├── test_status.rs          # Status enum with icons
│   └── test_event.rs           # Events for async streaming
│
├── runner/                     # Test execution — I/O, no TUI
│   ├── client.rs               # TestClient trait
│   ├── dotnet.rs               # DotnetClient implementation
│   ├── discovery.rs            # Auto-detect .sln/.csproj
│   ├── async_runner.rs         # Background streaming runner
│   └── output_parser.rs        # Parse dotnet test output
│
└── tui/                        # Terminal UI — ratatui + crossterm
    ├── app.rs                  # Application state machine
    ├── event.rs                # Event polling
    ├── keys.rs                 # Key bindings
    ├── terminal.rs             # Terminal lifecycle
    └── widgets/                # Stateless ratatui widgets
        ├── test_tree.rs        # Tree widget (left panel)
        └── output_panel.rs     # Output widget (right panel)
```

### Design Principles

- **`domain/`** is pure logic — no filesystem, no process spawning, no terminal. Fully unit-testable.
- **`runner/`** encapsulates dotnet interaction behind the `TestClient` trait. Swappable for other test frameworks.
- **`tui/`** widgets are stateless — they borrow data and render. All mutable state lives in `App`.
- Error handling uses `thiserror` in the library and `anyhow` at the top level.

## Development

```bash
# Run tests
cargo test

# Check for compiler errors
cargo check

# Build in release mode
cargo build --release
```

## License

GPLv3
