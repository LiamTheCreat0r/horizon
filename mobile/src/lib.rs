//! The launcher for phones and tablets: one codebase for Android and iOS (mobile/README.md).
//!
//! [`launcher`] is what it does (sign-in, the game's files, the start of the game), [`ui`] draws
//! it, and each system adds only what it alone can do, behind [`Platform`]: open a link, start the
//! game and keep a secret.

pub mod account;
pub mod files;
mod http;
pub mod i18n;
pub mod launcher;
pub mod store;
pub mod ui;

#[cfg(test)]
mod testing;

#[cfg(target_os = "android")]
mod android;
#[cfg(target_os = "ios")]
mod ios;

/// What only the system can do for the launcher.
pub trait Platform: Send + Sync {
    /// Opens `url` in the player's browser.
    fn open_url(&self, url: &str) -> Result<(), String>;
    /// Starts the game with `args`, the same command line as the desktop game's.
    fn start_game(&self, args: &[String]) -> Result<(), String>;
}
