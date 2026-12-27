//! A script's stdout must never panic the tokenizer, and reading it must end.

#![no_main]

use compass_core::script_output::{Tokenizer, parse_color};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = parse_color(data);

    let text = String::from_utf8_lossy(data);
    let chars = text.chars().count();
    let mut tokenizer = Tokenizer::new(&text);

    // A call may end a run without consuming (a link starts, an escape follows a
    // format), so a call is not always progress. Three calls per character is
    // more than any state machine path needs.
    let max_calls = chars * 3 + 3;
    let mut previous = tokenizer.cursor();

    for _ in 0..max_calls {
        if tokenizer.next_token().is_none() {
            assert_eq!(tokenizer.cursor(), chars, "ended before the end");
            return;
        }
        let cursor = tokenizer.cursor();
        assert!(
            cursor >= previous,
            "cursor moved back: {previous} -> {cursor}"
        );
        assert!(cursor <= chars, "cursor past the end: {cursor} > {chars}");
        previous = cursor;
    }

    panic!("tokenizer did not finish {chars} chars in {max_calls} calls");
});
