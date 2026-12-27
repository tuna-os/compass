//! An installed extension's `package.json`, from raw bytes to manifest.

#![no_main]

use std::path::Path;

use compass_core::manifest::ExtensionManifest;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok(json) = serde_json::from_slice::<serde_json::Value>(data) {
        let _ = ExtensionManifest::from_json(&json, Path::new("/ext/store.raycast.fuzz"));
    }
});
