//! Arbitrary byte inputs must not panic in the XBEL bookmark parsing APIs.

#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    compass_fuzz::xbel::exercise(data);
});
