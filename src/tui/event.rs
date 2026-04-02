//! Event polling: merges keyboard, tick, and test events into a single stream.
//!
//! The [`EventHandler`] runs a background thread that polls crossterm for
//! keyboard/terminal events and generates periodic tick events. Test events
//! from the async runner can be merged in via the application's main loop.

use std::sync::mpsc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crossterm::event::{self, Event as CtEvent, KeyEvent, KeyEventKind};

/// An event in the application event loop.
#[derive(Debug)]
pub enum AppEvent {
    /// A key was pressed.
    Key(KeyEvent),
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
                        Ok(CtEvent::Key(key)) => {
                            // Only send key press events (not release/repeat)
                            if key.kind == KeyEventKind::Press {
                                if tx.send(AppEvent::Key(key)).is_err() {
                                    return;
                                }
                            }
                        }
                        Ok(CtEvent::Resize(w, h)) => {
                            if tx.send(AppEvent::Resize(w, h)).is_err() {
                                return;
                            }
                        }
                        _ => {}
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
