//! Arbitrary byte inputs must not panic in the desktop-entry parsing APIs.

#![no_main]

use std::path::PathBuf;

use compass_xdg::{DesktopEntry, ExecParser, Locale, ParseOptions, Reader};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let input = String::from_utf8_lossy(data);
    let locale = Locale::parse(&input);

    let reader = Reader::parse(&input, locale.clone());
    for group in reader.groups() {
        for key in group.keys() {
            let _ = group.string(key);
            let _ = group.bool(key);
            let _ = group.number(key);
            let _ = group.string_list(key);
        }
    }

    let _ = DesktopEntry::parse_with(
        &input,
        &ParseOptions {
            locale: Some(locale),
            path: Some(PathBuf::from("/tmp/fuzz.desktop")),
        },
    );
    let _ = ExecParser::new(&input)
        .with_icon(Some(&input))
        .with_entry_path(Some(&input))
        .with_force_append(true)
        .parse(&input, &[&input]);

    let _ = compass_xdg::value::as_string(&input);
    let _ = compass_xdg::value::as_bool(&input);
    let _ = compass_xdg::value::as_number(&input);
    let _ = compass_xdg::value::as_string_list(&input);
});
