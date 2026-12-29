//! `compass`, with the launcher drawn by Rune (ADR-0025).
//!
//! Everything but the window is the `compass` crate's: the command line, the
//! engine, the link between them and the configuration. This binary passes it
//! a front end, and is the one place that knows both that and the surface the
//! compositor offers.

use std::process::ExitCode;

use compass_ui_rune::Backing;
use compass_wayland::SurfaceKind;

fn main() -> ExitCode {
    compass::main_with(Box::new(present))
}

fn present(flags: compass_ui::AppFlags, surface: SurfaceKind) -> anyhow::Result<()> {
    let backing = backing_for(surface);
    match surface {
        SurfaceKind::LayerShell => {
            tracing::info!("presenting the Rune launcher as a wlr-layer-shell surface");
        }
        SurfaceKind::XdgToplevel => {
            tracing::info!(
                "no wlr-layer-shell here: presenting the Rune launcher as an xdg toplevel"
            );
        }
    }
    compass_ui_rune::run_on(flags, backing)?;
    Ok(())
}

/// What the launcher is drawn on for the surface the compositor offers.
const fn backing_for(surface: SurfaceKind) -> Backing {
    match surface {
        SurfaceKind::LayerShell => Backing::Layer,
        SurfaceKind::XdgToplevel => Backing::Toplevel,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_compositor_without_layer_shell_gets_the_toplevel_fallback() {
        assert_eq!(backing_for(SurfaceKind::XdgToplevel), Backing::Toplevel);
        assert_eq!(backing_for(SurfaceKind::LayerShell), Backing::Layer);
    }
}
