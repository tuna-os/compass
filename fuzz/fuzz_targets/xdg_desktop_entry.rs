//! Arbitrary byte inputs must not panic in the desktop-entry parsing APIs.

#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = compass_fuzz::xdg_desktop_entry::exercise(data);
});
