//! The OS trash, through the app (`sicompass_sdk::plugin::desktop`), so a
//! deleted file comes back with Ctrl+Z, as in the text editor.
//!
//! A trait so the tests can swap it: their fake keeps the item in a folder of
//! its own, because a test must never put a fixture in the developer's real
//! trash. Outside sicompass, [`HostDesktop`] has no app to ask, and refuses.

use std::path::Path;

pub trait Desktop {
    /// Move `path` to the OS trash, so the user can get it back.
    fn trash(&self, path: &Path) -> Result<(), String>;
    /// Restore the most recently trashed item that was at `path`.
    fn restore(&self, path: &Path) -> Result<(), String>;
}

/// The app's `desktop` services.
pub struct HostDesktop;

impl Desktop for HostDesktop {
    fn trash(&self, path: &Path) -> Result<(), String> {
        sicompass_sdk::plugin::desktop::trash(&path.to_string_lossy())
    }

    fn restore(&self, path: &Path) -> Result<(), String> {
        sicompass_sdk::plugin::desktop::restore(&path.to_string_lossy())
    }
}
