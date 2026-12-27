//! A script's text must never panic the header parser or the shebang reader.

#![no_main]

use compass_core::script_command::{ScriptCommand, shebang_interpreter};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let text = String::from_utf8_lossy(data);

    if let Ok(command) = ScriptCommand::parse(&text) {
        let _ = shebang_interpreter(&command.shebang);
    }

    let words: Vec<String> = text.split_whitespace().map(ToOwned::to_owned).collect();
    let _ = shebang_interpreter(&words);
});
