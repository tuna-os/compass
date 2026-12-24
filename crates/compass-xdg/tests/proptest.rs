//! Robustness properties: the parser must never panic, hang or lose data on
//! arbitrary input.

use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};

use compass_xdg::user_data::{Base, survey};
use compass_xdg::{DesktopEntry, ExecParser, Locale, ParseOptions, Reader, desktop_file_id, value};
use proptest::prelude::*;

/// Where a counterexample gets written so it can be replayed.
///
/// proptest's default `SourceParallel` persistence looks for `lib.rs` or `main.rs` beside
/// the test file. An integration test under `tests/` has neither, so proptest prints
/// "failed to find lib.rs or main.rs" and *discards the seed*. A property that fails on
/// one seed in a few hundred is then unreplayable -- and that is precisely the failure
/// worth keeping, since it will not reproduce on the next run. Writing the seed to a
/// checked-in file turns each such find into a permanent regression case.
fn regressions(cases: u32, file: &'static str) -> ProptestConfig {
    ProptestConfig {
        cases,
        failure_persistence: Some(Box::new(
            proptest::test_runner::FileFailurePersistence::Direct(file),
        )),
        ..ProptestConfig::default()
    }
}

/// Path pieces XDG helpers receive: ordinary names, parent traversal, and one
/// embedded separator. Short names keep a counterexample to a few components.
fn name_piece() -> impl Strategy<Value = String> {
    prop_oneof!["[a-z]{1,5}", Just("..".to_owned()), "[a-z]{1,4}/[a-z]{1,4}"]
}

/// Bases an XDG helper may be given: absolute or relative, plain or traversing.
/// No NUL or invalid UTF-8: desktop file ids are Unicode strings.
fn base_path() -> impl Strategy<Value = PathBuf> {
    prop_oneof![
        "/[a-z]{1,5}(/([a-z]{1,5}|\\.\\.)){0,4}".prop_map(PathBuf::from),
        "[a-z]{1,5}(/([a-z]{1,5}|\\.\\.)){0,4}".prop_map(PathBuf::from),
    ]
}

/// Four XDG bases plus repeats: six entries are enough to exercise deduplication.
fn surveyed_bases() -> impl Strategy<Value = Vec<(Base, PathBuf)>> {
    prop::collection::vec(
        (0u8..4, base_path()).prop_map(|(index, path)| (Base::ALL[index as usize], path)),
        0..=6,
    )
}

proptest! {
    #![proptest_config(regressions(256, "tests/regressions/proptest.txt"))]
    #[test]
    fn parsing_never_panics(s in "\\PC*") {
        let _ = DesktopEntry::parse(&s);
    }
}

proptest! {
    #![proptest_config(regressions(256, "tests/regressions/proptest.txt"))]
    #[test]
    fn parsing_arbitrary_lines_never_panics(s in "(\\PC|\n){0,400}") {
        let _ = DesktopEntry::parse(&s);
        let _ = Reader::parse(&s, Locale::parse("fr_FR@euro"));
    }
}

proptest! {
    #![proptest_config(regressions(256, "tests/regressions/proptest.txt"))]
    #[test]
    fn parsing_desktop_shaped_input_never_panics(
        s in "(\\[[^\n]{0,20}\\]\n|[A-Za-z-]{0,10}(\\[[^\n\\]]{0,10}\\])?[ \t]*=?[^\n]{0,20}\n|#[^\n]{0,20}\n|\n){0,60}"
    ) {
        if let Ok(entry) = DesktopEntry::parse_with(
            &s,
            &ParseOptions { locale: Some(Locale::parse("de_DE@euro")), ..Default::default() },
        ) {
            let _ = entry.expand_exec_with(&["file:///tmp/a", "file:///tmp/b"], true, Some("env"));
            let _ = entry.should_show(["GNOME"]);
            for action in entry.actions() {
                let _ = action.expand_exec();
            }
        }
    }
}

proptest! {
    #![proptest_config(regressions(256, "tests/regressions/proptest.txt"))]
    #[test]
    fn locale_parsing_never_panics(s in "\\PC*") {
        let locale = Locale::parse(&s);
        // Re-parsing a rendered locale is stable.
        prop_assert_eq!(Locale::parse(&locale.to_string()), locale);
    }
}

proptest! {
    #![proptest_config(regressions(256, "tests/regressions/proptest.txt"))]
    #[test]
    fn exec_expansion_never_panics(s in "\\PC*") {
        let _ = ExecParser::new("name")
            .with_icon(Some("icon"))
            .with_force_append(true)
            .parse(&s, &["uri"]);
    }
}

proptest! {
    #![proptest_config(regressions(256, "tests/regressions/proptest.txt"))]
    #[test]
    fn value_conversions_never_panic(s in "\\PC*") {
        let _ = value::as_string(&s);
        let _ = value::as_bool(&s);
        let _ = value::as_number(&s);
        let _ = value::as_string_list(&s);
    }
}

proptest! {
    #![proptest_config(regressions(256, "tests/regressions/proptest.txt"))]
    /// A value with no escape or separator round-trips through the file format.
    #[test]
    fn plain_values_round_trip(value in "[a-zA-Z0-9 _.+/-]{1,40}") {
        let trimmed = value.trim();
        prop_assume!(!trimmed.is_empty());

        let data = format!("[Desktop Entry]\nName={value}\n");
        let entry = DesktopEntry::parse_with(
            &data,
            &ParseOptions { locale: Some(Locale::parse("C")), ..Default::default() },
        )
        .unwrap();

        prop_assert_eq!(entry.name(), trimmed);
    }
}

proptest! {
    #![proptest_config(regressions(256, "tests/regressions/proptest.txt"))]
    /// Blanks on either side of the `=` never change what a localized key reads as.
    #[test]
    fn blanks_around_a_localized_separator_are_ignored(
        before in "[ \t]{0,4}",
        after in "[ \t]{0,4}",
        value in "[a-zA-Z0-9=_.+/-]{1,40}",
    ) {
        let data = format!("[Desktop Entry]\nName=Files\nName[de]{before}={after}{value}\n");
        let reader = Reader::parse(&data, Locale::parse("de_DE"));

        prop_assert_eq!(reader.group("Desktop Entry").unwrap().raw("Name"), Some(value.as_str()));
    }
}

proptest! {
    #![proptest_config(regressions(256, "tests/regressions/proptest.txt"))]
    /// Escaping then unescaping a list is the identity.
    #[test]
    fn string_lists_round_trip(
        items in proptest::collection::vec(r"[^\\;\n]{0,10}", 1..6)
    ) {
        let encoded: String = items.iter().map(|item| format!("{item};")).collect();
        let decoded = value::as_string_list(&encoded);

        // Every element is terminated, so nothing is dropped -- including
        // empty elements, which only disappear after the last separator.
        prop_assert_eq!(decoded, items);
    }
}

proptest! {
    #![proptest_config(regressions(256, "tests/regressions/proptest.txt"))]
    /// A desktop file id is one path component: adding it to the applications
    /// directory can never walk out, whatever the scanned path looked like.
    #[test]
    fn desktop_file_ids_never_escape_the_base(parts in prop::collection::vec(name_piece(), 1..=5)) {
        let root = Path::new("/applications");
        let mut path = root.to_path_buf();
        for part in &parts {
            path.push(part);
        }

        let Some(id) = desktop_file_id(root, &path) else {
            return Ok(()); // a path outside root is rejected
        };
        prop_assert!(root.join(id.as_str()).starts_with(root), "id {id} escapes {root:?}");
        prop_assert!(
            Path::new(&id).components().all(|part| matches!(part, Component::Normal(_))),
            "id {id} is not a single safe path component",
        );
    }
}

proptest! {
    #![proptest_config(regressions(256, "tests/regressions/proptest.txt"))]
    /// An absolute path in another directory is not an id of this one.
    #[test]
    fn an_absolute_path_outside_the_base_is_not_an_id(name in "[a-z]{1,6}\\.desktop") {
        let path = PathBuf::from(format!("/elsewhere/{name}"));
        prop_assert!(desktop_file_id(Path::new("/applications"), &path).is_none());
    }
}

proptest! {
    #![proptest_config(regressions(256, "tests/regressions/proptest.txt"))]
    /// A data-dir survey accepts only absolute, deduplicated bases and returns
    /// exactly the child paths under each; the legacy flag cannot change their shape.
    #[test]
    fn surveyed_data_paths_stay_under_their_base(
        bases in surveyed_bases(),
        include_vicinae in any::<bool>(),
    ) {
        let absolute_bases: HashSet<&Path> = bases
            .iter()
            .filter(|(_, path)| path.is_absolute())
            .map(|(_, path)| path.as_path())
            .collect();

        let Ok(paths) = survey(&bases, include_vicinae) else {
            return Ok(()); // a path the filesystem refuses to inspect is rejected
        };

        let mut expected = HashSet::new();
        for base in &absolute_bases {
            expected.insert(base.join("compass"));
            expected.insert(base.join("vicinae"));
        }
        prop_assert_eq!(paths.len(), expected.len());
        for entry in &paths {
            prop_assert!(
                expected.remove(&entry.path),
                "{} is not a child of an accepted base",
                entry.path.display(),
            );
        }
        prop_assert!(expected.is_empty());
    }
}
