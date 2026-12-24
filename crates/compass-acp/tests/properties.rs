//! Named properties for the ACP answer parser and its `.ics` writer.
//!
//! The parser reads text from a model and turns it into desktop actions, so
//! its invariants matter more than any single example in `engine.rs`.

use compass_acp::{Role, SuggestionKind, Thread, Turn, parse_answer};
use proptest::prelude::*;

fn thread() -> Thread {
    let mut thread = Thread::new("Properties");
    thread.turns.push(Turn::with_path(
        Role::User,
        "I need a reader",
        Some("/home/me/book.epub".into()),
    ));
    thread
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]

    /// No clipboard-derived text can inject an iCalendar property, whatever
    /// control characters or separators the agent echoes back.
    #[test]
    fn calendar_text_cannot_inject_an_ics_property(summary in "[ -~\\r\\n]{0,80}") {
        let answer = serde_json::json!({
            "kind": "calendar",
            "title": "Trip",
            "detail": "x",
            "summary": summary,
            "when": "20261205T090000Z",
            "events": []
        })
        .to_string();
        let suggestion = parse_answer(&answer, &thread()).expect("valid calendar reply");
        let SuggestionKind::CreateCalendarEntry { ics, .. } = suggestion.kind else {
            prop_assert!(false, "expected a calendar entry");
            unreachable!()
        };
        let lines: Vec<&str> = ics.split("\r\n").collect();
        prop_assert!(lines.iter().all(|line| !line.contains('\r')));
        let summaries = lines
            .iter()
            .filter(|line| line.starts_with("SUMMARY:"))
            .count();
        prop_assert_eq!(summaries, 1);
        for line in lines {
            prop_assert!(line.contains(':'), "every ICS line is a property: {line:?}");
        }
    }

    /// A reader suggestion always names one of the curated catalogue ids and
    /// uses the file path carried as data on the turn, never prose.
    #[test]
    fn reader_suggestions_use_only_curated_ids(
        app_id in proptest::sample::select(vec![
            "com.github.johnfactotum.Foliate",
            "net.kovidgoyal.calibre",
            "org.kde.okular",
            "evil.app",
        ])
    ) {
        let answer = format!(
            "{{\"kind\":\"reader\",\"title\":\"Readers\",\"detail\":\"fit\",\"app_id\":\"{app_id}\"}}"
        );
        let result = parse_answer(&answer, &thread());
        if app_id == "evil.app" {
            prop_assert!(result.is_err());
        } else {
            let SuggestionKind::InstallAndOpen { path, .. } = result.expect("curated id").kind else {
                prop_assert!(false, "expected an install-and-open action");
                unreachable!()
            };
            prop_assert_eq!(path, std::path::PathBuf::from("/home/me/book.epub"));
        }
    }

    /// Leading or trailing prose around the JSON object never changes the
    /// action parsed from it.
    #[test]
    fn prose_around_json_does_not_change_the_suggestion(
        query in "[a-zA-Z0-9 ]{0,30}",
        prefix in proptest::sample::select(vec!["", "Here you go:\n", "Sure! "]),
        suffix in proptest::sample::select(vec!["", "\nHope that helps.", " Done."])
    ) {
        let answer = format!(
            "{prefix}{{\"kind\":\"find_file\",\"title\":\"Find\",\"detail\":\"ready\",\"query\":\"{query}\"}}{suffix}"
        );
        let suggestion = parse_answer(&answer, &thread()).expect("valid find_file reply");
        prop_assert_eq!(
            suggestion.kind,
            SuggestionKind::FindFile { query }
        );
    }
}
