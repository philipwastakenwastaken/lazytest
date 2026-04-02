//! Clipboard integration for the TUI.

use arboard::Clipboard as BackendClipboard;

/// Copies text to the system clipboard.
pub trait Clipboard {
    /// Copy text to the clipboard.
    fn copy_text(&self, text: &str) -> Result<(), String>;
}

/// Production clipboard backed by the operating system.
pub struct SystemClipboard;

impl Clipboard for SystemClipboard {
    fn copy_text(&self, text: &str) -> Result<(), String> {
        let mut clipboard = BackendClipboard::new().map_err(|err| err.to_string())?;
        clipboard
            .set_text(text.to_string())
            .map_err(|err| err.to_string())
    }
}
