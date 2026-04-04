//! Event polling: merges keyboard, mouse, tick, and test events into a single stream.
//!
//! The [`EventHandler`] runs a background thread that polls crossterm for
//! terminal events and generates periodic tick events. Test events from the
//! async runner can be merged in via the application's main loop.

use std::sync::mpsc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crossterm::event::{self, Event as CtEvent, KeyEvent, KeyEventKind, MouseEvent};

/// An event in the application event loop.
#[derive(Debug)]
pub enum AppEvent {
    /// A key was pressed.
    Key(KeyEvent),
    /// A mouse event was received.
    Mouse(MouseEvent),
    /// A periodic tick (used for polling test events, animations, etc.).
    Tick,
    /// The terminal was resized.
    Resize(u16, u16),
}

/// Polls crossterm for events and sends [`AppEvent`]s on a channel.
pub struct EventHandler {
    rx: mpsc::Receiver<AppEvent>,
    _handle: JoinHandle<()>,
}

impl EventHandler {
    /// Create a new event handler with the given tick rate.
    pub fn new(tick_rate: Duration) -> Self {
        let (tx, rx) = mpsc::channel();

        let handle = thread::spawn(move || {
            loop {
                // Poll with the tick rate as timeout
                if event::poll(tick_rate).unwrap_or(false) {
                    match event::read() {
                        Ok(event) => {
                            if let Some(app_event) = map_terminal_event(event) {
                                if tx.send(app_event).is_err() {
                                    return;
                                }
                            }
                        }
                        Err(_) => {}
                    }
                } else {
                    // Timeout → send a tick
                    if tx.send(AppEvent::Tick).is_err() {
                        return;
                    }
                }
            }
        });

        Self {
            rx,
            _handle: handle,
        }
    }

    /// Block until the next event is available.
    pub fn next(&self) -> Result<AppEvent, mpsc::RecvError> {
        self.rx.recv()
    }
}

fn map_terminal_event(event: CtEvent) -> Option<AppEvent> {
    match event {
        CtEvent::Key(key) if key.kind == KeyEventKind::Press => Some(AppEvent::Key(key)),
        CtEvent::Mouse(mouse) => Some(AppEvent::Mouse(mouse)),
        CtEvent::Resize(width, height) => Some(AppEvent::Resize(width, height)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::{KeyCode, KeyEventState, KeyModifiers, MouseButton, MouseEventKind};

    fn key_event(kind: KeyEventKind) -> KeyEvent {
        KeyEvent {
            code: KeyCode::Enter,
            modifiers: KeyModifiers::NONE,
            kind,
            state: KeyEventState::NONE,
        }
    }

    #[test]
    fn maps_key_press_events() {
        let mapped = map_terminal_event(CtEvent::Key(key_event(KeyEventKind::Press)));
        assert!(matches!(mapped, Some(AppEvent::Key(key)) if key.code == KeyCode::Enter));
    }

    #[test]
    fn ignores_non_press_key_events() {
        let mapped = map_terminal_event(CtEvent::Key(key_event(KeyEventKind::Release)));
        assert!(mapped.is_none());
    }

    #[test]
    fn maps_mouse_events() {
        let mapped = map_terminal_event(CtEvent::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 5,
            row: 7,
            modifiers: KeyModifiers::NONE,
        }));

        assert!(
            matches!(mapped, Some(AppEvent::Mouse(mouse)) if mouse.column == 5 && mouse.row == 7)
        );
    }

    #[test]
    fn maps_resize_events() {
        let mapped = map_terminal_event(CtEvent::Resize(120, 40));
        assert!(matches!(mapped, Some(AppEvent::Resize(120, 40))));
    }
}
