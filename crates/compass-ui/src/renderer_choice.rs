//! Which renderer the launcher window should be told to use, when the default
//! one would crash.
//!
//! Iced's quad shader unpacks colours with `unpack2x16float`, which wgpu only
//! allows on an adapter with [`wgpu::DownlevelFlags::SHADER_F16_IN_F32`]. Iced
//! 0.14 does not check for it: on an adapter without it the shader fails
//! validation and the process panics inside wgpu, so Iced's own fallback to
//! tiny-skia never runs (iced-rs/iced#3265). Mesa's software Vulkan driver
//! (llvmpipe) only has the flag when it also has native `SHADER_F16`, so a VM
//! without 3D acceleration, or an old GPU, gets no window at all, and
//! `compass start` restarts the crashing launcher until it gives up.
//!
//! [`fallback_env`] asks wgpu, before the launcher starts, what the adapter it
//! would pick can do, and names the environment variable that steers Iced
//! round the crash: `WGPU_BACKEND=gl` when OpenGL can draw the shader, else
//! `ICED_BACKEND=tiny-skia`. A choice the person made (either variable set)
//! is always kept. [`choose`] is the decision, apart from the probe, so a
//! test can check it without a GPU.

/// What the adapter wgpu would pick on one backend can do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Probe {
    /// The backend has no adapter.
    Absent,
    /// The adapter can run Iced's shaders.
    Capable,
    /// The adapter would fail Iced's shader validation.
    Incapable,
}

/// The environment variable and value to start the launcher with, or `None`
/// to leave the default renderer alone.
///
/// `user_chose` is whether `WGPU_BACKEND` or `ICED_BACKEND` is already set.
/// `vulkan` and `gl` are what [`Probe`] found on each, in the order wgpu
/// tries them.
#[must_use]
pub fn choose(user_chose: bool, vulkan: Probe, gl: Probe) -> Option<(&'static str, &'static str)> {
    if user_chose {
        return None;
    }
    match (vulkan, gl) {
        (Probe::Incapable, Probe::Capable | Probe::Absent) => Some(("WGPU_BACKEND", "gl")),
        (Probe::Incapable, Probe::Incapable) | (Probe::Absent, Probe::Incapable) => {
            Some(("ICED_BACKEND", "tiny-skia"))
        }
        (Probe::Capable, _) | (Probe::Absent, Probe::Capable | Probe::Absent) => None,
    }
}

/// [`choose`] for this machine: probes Vulkan and OpenGL the way Iced picks
/// an adapter, unless the person already chose a backend.
#[must_use]
pub fn fallback_env() -> Option<(&'static str, &'static str)> {
    let user_chose =
        std::env::var_os("WGPU_BACKEND").is_some() || std::env::var_os("ICED_BACKEND").is_some();
    if user_chose {
        return None;
    }
    // Vulkan first, as wgpu tries it. On a capable adapter, the case on any
    // hardware driver, OpenGL is not probed at all, so the cost before the
    // first frame is one Vulkan adapter request.
    let started = std::time::Instant::now();
    let vulkan = probe(wgpu::Backends::VULKAN);
    tracing::debug!(elapsed = ?started.elapsed(), ?vulkan, "probed the Vulkan adapter");
    if vulkan == Probe::Capable {
        return None;
    }
    let choice = choose(false, vulkan, probe(wgpu::Backends::GL));
    if let Some((name, value)) = choice {
        tracing::info!(
            "the GPU cannot run the launcher's shaders on the default renderer; starting it \
             with {name}={value}"
        );
    }
    choice
}

/// What the adapter Iced would pick on `backends` can do.
fn probe(backends: wgpu::Backends) -> Probe {
    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
        backends,
        ..Default::default()
    });
    let options = wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::from_env()
            .unwrap_or(wgpu::PowerPreference::HighPerformance),
        compatible_surface: None,
        force_fallback_adapter: false,
    };
    match iced::futures::executor::block_on(instance.request_adapter(&options)) {
        Err(_) => Probe::Absent,
        Ok(adapter) => {
            let flags = adapter.get_downlevel_capabilities().flags;
            if flags.contains(wgpu::DownlevelFlags::SHADER_F16_IN_F32) {
                Probe::Capable
            } else {
                tracing::debug!(adapter = ?adapter.get_info(), "no SHADER_F16_IN_F32");
                Probe::Incapable
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Probe; 3] = [Probe::Absent, Probe::Capable, Probe::Incapable];

    #[test]
    fn a_backend_the_person_chose_is_never_overridden() {
        for vulkan in ALL {
            for gl in ALL {
                assert_eq!(choose(true, vulkan, gl), None, "{vulkan:?} {gl:?}");
            }
        }
    }

    #[test]
    fn a_capable_first_adapter_keeps_the_default() {
        for gl in ALL {
            assert_eq!(choose(false, Probe::Capable, gl), None);
        }
        assert_eq!(choose(false, Probe::Absent, Probe::Capable), None);
        assert_eq!(choose(false, Probe::Absent, Probe::Absent), None);
    }

    #[test]
    fn software_vulkan_without_half_floats_moves_to_gl() {
        assert_eq!(
            choose(false, Probe::Incapable, Probe::Capable),
            Some(("WGPU_BACKEND", "gl"))
        );
        // No GL adapter without a surface is not proof there is none with one;
        // if GL cannot start, Iced falls back to tiny-skia by itself.
        assert_eq!(
            choose(false, Probe::Incapable, Probe::Absent),
            Some(("WGPU_BACKEND", "gl"))
        );
    }

    #[test]
    fn no_capable_gpu_backend_draws_on_the_cpu() {
        assert_eq!(
            choose(false, Probe::Incapable, Probe::Incapable),
            Some(("ICED_BACKEND", "tiny-skia"))
        );
        assert_eq!(
            choose(false, Probe::Absent, Probe::Incapable),
            Some(("ICED_BACKEND", "tiny-skia"))
        );
    }

    /// Whatever the probes say, the choice never leaves the launcher on an
    /// adapter known to fail validation.
    #[test]
    fn the_choice_never_lands_on_an_incapable_adapter() {
        for vulkan in ALL {
            for gl in ALL {
                let lands_on = match choose(false, vulkan, gl) {
                    None if vulkan != Probe::Absent => vulkan,
                    None => gl,
                    Some(("WGPU_BACKEND", "gl")) => gl,
                    Some(_) => Probe::Capable,
                };
                assert_ne!(lands_on, Probe::Incapable, "{vulkan:?} {gl:?}");
            }
        }
    }
}
