//! Which renderer the launcher can start on.
//!
//! Iced's shaders call `unpack2x16float`, which wgpu accepts only on an adapter
//! with [`DownlevelFlags::SHADER_F16_IN_F32`]. Mesa's software Vulkan driver
//! lacks it on a CPU without F16C, and Iced does not check before it builds its
//! pipelines: it panics there, past the point where it would fall back to
//! tiny-skia (iced-rs/iced#3265). So the adapter is asked first, and [`choose`]
//! says what to start on instead.
//!
//! Iced reads its renderer from the environment alone, so a [`Fallback`] is the
//! variable to start the launcher with.

use std::ffi::OsString;

use iced::wgpu::{
    self, Backends, DownlevelFlags, Instance, InstanceDescriptor, InstanceFlags, PowerPreference,
    RequestAdapterOptions,
};

/// The variable wgpu reads its graphics API from.
const WGPU_BACKEND: &str = "WGPU_BACKEND";
/// The variable Iced reads its renderer from.
const ICED_BACKEND: &str = "ICED_BACKEND";

/// What the adapter wgpu would pick for one graphics API can do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Adapter {
    /// There is no adapter.
    Missing,
    /// It cannot run Iced's shaders.
    Incapable,
    /// It can run Iced's shaders.
    Capable,
}

/// A renderer to start on in place of the one Iced would pick.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fallback {
    /// wgpu on OpenGL.
    Gl,
    /// Iced's software renderer.
    TinySkia,
}

impl Fallback {
    /// The environment variable, and its value, that selects this renderer.
    #[must_use]
    pub const fn env(self) -> (&'static str, &'static str) {
        match self {
            Self::Gl => (WGPU_BACKEND, "gl"),
            Self::TinySkia => (ICED_BACKEND, "tiny-skia"),
        }
    }
}

/// The renderer to switch to, or `None` to leave the choice to Iced: the person
/// made it already (`env` has either variable), or what Iced would pick works.
///
/// The adapters are asked for only when the answer depends on them, because
/// asking loads the driver.
pub fn choose(
    env: impl Fn(&str) -> Option<OsString>,
    vulkan: impl FnOnce() -> Adapter,
    gl: impl FnOnce() -> Adapter,
) -> Option<Fallback> {
    if env(WGPU_BACKEND).is_some() || env(ICED_BACKEND).is_some() {
        return None;
    }
    let vulkan = vulkan();
    if vulkan == Adapter::Capable {
        return None;
    }
    match (vulkan, gl()) {
        (Adapter::Incapable, Adapter::Capable) => Some(Fallback::Gl),
        // Iced finds these by itself: GL, or tiny-skia when there is no adapter.
        (Adapter::Missing, Adapter::Capable | Adapter::Missing) => None,
        _ => Some(Fallback::TinySkia),
    }
}

/// [`choose`] for this process's environment and this machine's adapters.
#[must_use]
pub fn fallback() -> Option<Fallback> {
    choose(
        |name| std::env::var_os(name),
        || probe(Backends::VULKAN),
        || probe(Backends::GL),
    )
}

/// Asks for an adapter as `iced_wgpu` does, on `backends` alone.
fn probe(backends: Backends) -> Adapter {
    let instance = Instance::new(&InstanceDescriptor {
        backends,
        flags: InstanceFlags::empty(),
        ..InstanceDescriptor::default()
    });
    let request = instance.request_adapter(&RequestAdapterOptions {
        power_preference: PowerPreference::from_env().unwrap_or(PowerPreference::HighPerformance),
        ..RequestAdapterOptions::default()
    });
    let Ok(adapter) = iced::futures::executor::block_on(request) else {
        return Adapter::Missing;
    };
    let capable = runs_iced(adapter.get_downlevel_capabilities().flags);
    tracing::debug!(adapter = ?adapter.get_info(), capable, "probed a graphics adapter");
    if capable {
        Adapter::Capable
    } else {
        Adapter::Incapable
    }
}

/// Whether an adapter with `flags` accepts Iced's shaders.
const fn runs_iced(flags: wgpu::DownlevelFlags) -> bool {
    flags.contains(DownlevelFlags::SHADER_F16_IN_F32)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unset(_: &str) -> Option<OsString> {
        None
    }

    #[test]
    fn a_renderer_is_replaced_only_when_iced_would_panic_on_it() {
        use Adapter::{Capable, Incapable, Missing};
        for (vulkan, gl, expected) in [
            (Capable, Capable, None),
            (Capable, Incapable, None),
            (Capable, Missing, None),
            (Incapable, Capable, Some(Fallback::Gl)),
            (Incapable, Incapable, Some(Fallback::TinySkia)),
            (Incapable, Missing, Some(Fallback::TinySkia)),
            // Iced goes to GL by itself, and to tiny-skia when there is none.
            (Missing, Capable, None),
            (Missing, Incapable, Some(Fallback::TinySkia)),
            (Missing, Missing, None),
        ] {
            assert_eq!(
                choose(unset, || vulkan, || gl),
                expected,
                "Vulkan {vulkan:?}, GL {gl:?}"
            );
        }
    }

    #[test]
    fn a_renderer_the_person_chose_is_kept_and_nothing_is_probed() {
        for name in ["WGPU_BACKEND", "ICED_BACKEND"] {
            let env = |asked: &str| (asked == name).then(|| OsString::from("vulkan"));
            let chosen = choose(
                env,
                || panic!("probed Vulkan with {name} set"),
                || panic!("probed GL with {name} set"),
            );
            assert_eq!(chosen, None, "{name}");
        }
    }

    #[test]
    fn capable_vulkan_starts_without_loading_the_gl_driver() {
        let chosen = choose(unset, || Adapter::Capable, || panic!("probed GL"));
        assert_eq!(chosen, None);
    }

    #[test]
    fn only_the_half_float_flag_decides_whether_an_adapter_runs_iced() {
        assert!(runs_iced(DownlevelFlags::all()));
        assert!(!runs_iced(
            DownlevelFlags::all() - DownlevelFlags::SHADER_F16_IN_F32
        ));
    }

    /// The restarted launcher has the variable, so it must not switch again.
    #[test]
    fn a_launcher_started_on_a_fallback_keeps_it() {
        for fallback in [Fallback::Gl, Fallback::TinySkia] {
            let (name, value) = fallback.env();
            let env = |asked: &str| (asked == name).then(|| OsString::from(value));
            assert_eq!(
                choose(env, || Adapter::Incapable, || Adapter::Incapable),
                None
            );
        }
    }
}
