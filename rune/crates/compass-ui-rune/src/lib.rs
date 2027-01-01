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
//! binary hands it the [`compass_ui::AppFlags`] it would hand Iced, and says
//! whether to draw on a layer surface or on the overlay's toplevel fallback
//! ([`Backing`]).

#![deny(missing_docs)]

mod fonts;
mod highlights;
pub mod keys;
mod pictures;
pub mod tasks;
pub mod window;

pub use window::{Backing, launcher_options, run, run_on, wayland_surface};
