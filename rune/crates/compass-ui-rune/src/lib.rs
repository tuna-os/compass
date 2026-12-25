//! The launcher drawn by [Rune](https://github.com/anomalyco/rune) instead of
//! Iced (ADR-0025).
//!
//! The state is `compass-ui`'s [`compass_ui::LauncherApp`], the one the Iced
//! front end drives: this crate passes it keys, typing and the engine's
//! commands, carries out the tasks it returns, and draws it. The root list is
//! ported; the other views come over one at a time, and until then the card
//! says so.
//!
//! As `compass-ui` does, this crate knows neither sockets nor compositors. The
//! binary hands it the [`compass_ui::AppFlags`] it would hand Iced, and has
//! checked that there is a layer shell to draw on.

#![deny(missing_docs)]

pub mod keys;
mod pictures;
pub mod tasks;
pub mod window;

pub use window::run;
