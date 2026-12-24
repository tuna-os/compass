//! `compass`, with the launcher drawn by Rune (ADR-0025).
//!
//! Everything but the window is the `compass` crate's: the command line, the
//! engine, the link between them and the configuration. This binary passes it
//! a front end, and is the one place that knows both that and the surface the
//! compositor offers.

use std::process::ExitCode;

use anyhow::bail;
use compass_wayland::SurfaceKind;

fn main() -> ExitCode {
    compass::main_with(Box::new(present))
}

fn present(flags: compass_ui::AppFlags, surface: SurfaceKind) -> anyhow::Result<()> {
    match surface {
        SurfaceKind::LayerShell => {
            tracing::info!("presenting the Rune launcher as a wlr-layer-shell surface");
            compass_ui_rune::run(flags)?;
            Ok(())
        }
        SurfaceKind::XdgToplevel => bail!(
            "the Rune launcher needs a compositor with wlr-layer-shell, and this session has none \
             for it; GNOME is not supported yet. Use the default `compass` instead"
        ),
    }
}
