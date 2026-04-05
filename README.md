# LazyTest

A terminal user interface (TUI) for discovering and running C# (.NET) tests — inspired by [lazygit](https://github.com/jesseduffield/lazygit) and [lazydocker](https://github.com/jesseduffield/lazydocker).

## Features

- **Auto-detect** `.sln` or `.csproj` test projects from the current directory
- **Namespace tree** — browse tests as an expandable/collapsible hierarchy
- **Live output** — test results stream in real-time in the right panel
- **Selected output view** — toggle the Output pane between all output and the currently selected test/node's correlated lines
- **Streaming discovery** — the UI opens immediately while tests stream into the tree
- **Live filtering** — press `/` to narrow tests as you type
- **Multi-select runs** — mark unrelated tests or namespaces and run them together
- **Failure workflow** — toggle a failures-only tree view and rerun the last failed tests
- **Full help popup** — press `?` for a grouped in-app keybindings reference
- **Run overview band** — persistent passed/failed/running/not-run counts stay visible near the output
- **Clipboard copy** — yank the current output view to the system clipboard
- **Scrollable panes** — tree, output, and command log all support keyboard and mouse-wheel scrolling
- **Mouse interaction** — click a pane to focus it, click a tree node to select it, or hover and scroll a pane with the wheel
- **Status icons** — `✓` passed, `✗` failed, `○` not run, `⟳` running
- **Namespace aggregation** — namespaces show the worst child status
- **vim-style navigation** — `j`/`k`, `h`/`l`, `g`/`G`

## UI Layout

```
┌─── Tests (30%) ─────────────┬─── Run Overview (42) ─────────────┐
│ ▼ MyProject.Tests           │ ✓ Passed 12  ✗ Failed 1          │
│   ▼ Auth                    │ ⟳ Running 2  ○ Not run 27        │
│     ✓ LoginTest             ├─── Output ────────────────────────┤
│     ✗ LogoutTest            │ Running: MyProject.Tests.Auth...  │
│     ○ RefreshTokenTest      │ ✓ LoginTest (42ms)                │
│   ▶ Payments                │ ✗ LogoutTest                      │
│   ⟳ Orders                  │   Expected: true                  │
│                             │   Actual: false                   │
│                             ├─── Command Log ────────────────────┤
│                             │ dotnet test --filter ...          │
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

### Nix flake

This repository exports `packages.default`, so another flake can point at it directly:

```nix
inputs.lazytest.url = "github:<owner>/lazytest";

# later:
lazytest.packages.${system}.default
```

You can also build the package locally from this repository:

```bash
nix build .#default
./result/bin/lazytest
```

`lazytest` still expects `dotnet` to be available in `PATH` at runtime. The Nix package builds the binary, but it does not bundle a .NET SDK.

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
| `h` / `←` | Focus previous pane |
| `l` / `→` | Focus next pane |
| `j` / `k` / `↑` / `↓` | Move within the focused pane |
| `Ctrl+Y` / `Ctrl+E` | Scroll the focused pane up/down |
| Mouse wheel | Scroll the hovered pane |
| `?` | Open the full keybindings popup |
| `Enter` | Run tests for selected node |
| `m` | Mark or unmark the current row |
| `M` | Run all marked rows together |
| `f` | Toggle failures-only view |
| `o` | Toggle the Output pane between all output and the selected node's correlated output |
| `R` | Rerun failed tests from the last completed run |
| `/` | Start typing a live test filter |
| `Esc` | Clear the active filter |
| Left click | Focus the clicked pane and select the clicked tree node |
| `y` | Open copy menu |
| `y` then `o` | Copy the Output panel to clipboard |
| `y` then `t` | Copy the selected node's FQN to clipboard |
| `Space` | Expand/collapse namespace |
| `Backspace` | Collapse or go to parent |
| `q` / `Ctrl+C` | Quit |
| `g` | Go to top |
| `G` | Go to bottom |
| `r` | Re-discover tests |
| `PageUp` / `PageDown` | Scroll the focused pane by a page |

The footer now stays concise and points to `Help: ?`, while the popup shows the full grouped reference.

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
