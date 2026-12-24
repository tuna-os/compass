//! The launcher drawn by [Rune](https://github.com/anomalyco/rune) instead of
//! Iced (ADR-0025).
//!
//! Step 2 of the port: a resident window that takes the keyboard and shows
//! what is typed. The views of `compass-ui` come over one at a time after it,
//! and until then a command that needs one is refused out loud.
//!
//! As `compass-ui` does, this crate knows neither sockets nor compositors. The
//! binary hands it the [`compass_ui::AppFlags`] it would hand Iced, and has
//! checked that there is a layer shell to draw on.

#![deny(missing_docs)]

pub mod presence;
pub mod window;

pub use window::run;
