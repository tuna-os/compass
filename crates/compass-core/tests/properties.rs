//! Properties that must hold for arbitrary input.
//!
//! The scanner reads files nobody in this project wrote: distribution packages, hand-edited
//! overrides, half-written files from a crashed installer. None of it may panic the launcher.

use std::collections::HashSet;
use std::path::Path;

use compass_core::config::{self, ConfigError, default_document};
use compass_core::favicon::Service;
use compass_core::manifest::{MINIMUM_INTERVAL_SECS, parse_interval};
use compass_core::query_ranking::{SubstringMatch, substring_match};
use compass_core::script_command::ScriptCommand;
use compass_core::{AppIndex, Config, FrecencyRecord, JsonFrecencyStore};
use proptest::prelude::*;
use serde_json::{Map, Value};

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

/// JSON that cannot be a config: every non-object top-level type, plus truncated syntax.
/// Arrays are short so a counterexample is a small document.
fn invalid_json_text() -> impl Strategy<Value = String> {
    prop_oneof![
        Just("null".to_owned()),
        any::<bool>().prop_map(|value| value.to_string()),
        any::<i64>().prop_map(|value| value.to_string()),
        any::<String>().prop_map(|value| serde_json::to_string(&value).unwrap()),
        proptest::collection::vec(any::<i32>(), 0..=4)
            .prop_map(|values| serde_json::to_string(&values).unwrap()),
        // An object cut short. The text goes in as a JSON string, so that it
        // cannot turn the whole document into a comment, which loads as empty.
        any::<String>().prop_map(|value| format!("{{{}", serde_json::to_string(&value).unwrap())),
    ]
}

/// Every subset of the schema-derived defaults: all of them are valid configs.
/// One keep/drop decision per top-level key keeps counterexamples to a dozen lines.
fn documented_subset() -> impl Strategy<Value = Value> {
    let defaults = default_document();
    let key_count = defaults.as_object().map_or(0, Map::len);
    proptest::collection::vec(any::<bool>(), 0..=key_count).prop_map(move |keep| {
        let mut document = Map::new();
        for (index, (key, value)) in defaults.as_object().unwrap().iter().enumerate() {
            if keep.get(index).copied().unwrap_or(false) {
                document.insert(key.clone(), value.clone());
            }
        }
        Value::Object(document)
    })
}

/// The generated schema puts nested sections behind `$ref`s; follow them to the properties.
fn schema_properties<'a>(node: &'a Value, root: &'a Value) -> Option<&'a Map<String, Value>> {
    let mut node = node;
    for _ in 0..8 {
        let Some(reference) = node.get("$ref").and_then(Value::as_str) else {
            break;
        };
        node = root.get("$defs")?.get(reference.rsplit('/').next()?)?;
    }
    node.get("properties")?.as_object()
}

fn assert_only_documented_keys(schema: &Value, root: &Value, document: &Value, path: &[String]) {
    let (Some(object), Some(properties)) = (document.as_object(), schema_properties(schema, root))
    else {
        return;
    };
    for (key, value) in object {
        assert!(
            properties.contains_key(key),
            "{key} at {path:?} is not in json_schema"
        );
        let mut child_path = path.to_vec();
        child_path.push(key.clone());
        if let Some(child_schema) = properties.get(key) {
            assert_only_documented_keys(child_schema, root, value, &child_path);
        }
    }
}

fn index_of(files: &[(String, Vec<u8>)]) -> (tempfile::TempDir, AppIndex) {
    let dir = tempfile::tempdir().expect("tempdir");
    for (name, bytes) in files {
        let _ = std::fs::write(dir.path().join(name), bytes);
    }
    let index = AppIndex::builder()
        .dir(dir.path())
        .desktops(["GNOME"])
        .locale(compass_xdg::Locale::parse("C"))
        .build();
    (dir, index)
}

/// Filenames that are safe to create on any filesystem, so the property under test is the
/// *contents*, not the path.
fn file_name() -> impl Strategy<Value = String> {
    "[a-z0-9._-]{1,20}".prop_map(|stem| format!("{stem}.desktop"))
}

fn file_bytes() -> impl Strategy<Value = Vec<u8>> {
    prop_oneof![
        // Arbitrary bytes, including invalid UTF-8.
        proptest::collection::vec(any::<u8>(), 0..512),
        // Text that looks vaguely like a desktop entry, to reach deeper into the parser.
        proptest::collection::vec(r"(\[[A-Za-z ]{0,20}\]|[A-Za-z\[\]%\\;=@ ]{0,40})", 0..20,)
            .prop_map(|lines: Vec<String>| lines.join("\n").into_bytes()),
    ]
}

/// The endings of names that are never in the public DNS, as
/// `compass_core::favicon` lists them.
const PRIVATE_SUFFIXES: &[&str] = &[
    "localhost",
    "local",
    "internal",
    "lan",
    "home",
    "corp",
    "home.arpa",
    "onion",
    "test",
    "invalid",
];

/// One label of a host name, in either case.
fn host_label() -> impl Strategy<Value = String> {
    "[a-zA-Z0-9]([a-zA-Z0-9-]{0,10}[a-zA-Z0-9])?"
}

/// Whether either favicon service would be asked about `host`.
fn asked_about(host: &str) -> bool {
    Service::Twenty.url(host).is_some() || Service::Google.url(host).is_some()
}

proptest! {
    #![proptest_config(regressions(256, "tests/regressions/properties.txt"))]

    /// No IP address reaches a favicon service, as a link or a browser writes it.
    #[test]
    fn a_favicon_service_is_never_asked_about_an_address(v4 in any::<u32>(), v6 in any::<u128>()) {
        let v4 = std::net::Ipv4Addr::from(v4);
        let v6 = std::net::Ipv6Addr::from(v6);
        for host in [
            v4.to_string(),
            // The short and the hexadecimal forms a browser also takes.
            format!("{}.{}", v4.octets()[0], u32::from(v4) & 0x00ff_ffff),
            format!("0x{:x}.{}.{}.{}", v4.octets()[0], v4.octets()[1], v4.octets()[2], v4.octets()[3]),
            u32::from(v4).to_string(),
            v6.to_string(),
            format!("[{v6}]"),
        ] {
            prop_assert!(!asked_about(&host), "{host}");
        }
    }

    /// No name that ends in a private suffix reaches a favicon service,
    /// whatever is in front of it and however it is cased.
    #[test]
    fn a_favicon_service_is_never_asked_about_a_private_name(
        labels in proptest::collection::vec(host_label(), 0..4),
        suffix in proptest::sample::select(PRIVATE_SUFFIXES),
        upper in any::<bool>(),
        rooted in any::<bool>(),
    ) {
        let mut host = labels.join(".");
        if !host.is_empty() {
            host.push('.');
        }
        host.push_str(suffix);
        if upper {
            host = host.to_uppercase();
        }
        if rooted {
            host.push('.');
        }
        prop_assert!(!asked_about(&host), "{host}");
    }

    /// A single label is a name on the user's own network, never a public one.
    #[test]
    fn a_favicon_service_is_never_asked_about_a_single_label(label in host_label()) {
        prop_assert!(!asked_about(&label), "{label}");
    }

    /// A public name is asked for exactly as it was written.
    #[test]
    fn a_favicon_service_is_asked_about_a_public_name_as_written(
        labels in proptest::collection::vec(host_label(), 1..4),
        top in proptest::sample::select(&["com", "org", "net", "dev", "io", "de", "uk", "ORG"][..]),
    ) {
        let host = format!("{}.{top}", labels.join("."));
        prop_assert_eq!(
            Service::Twenty.url(&host),
            Some(format!("https://twenty-icons.com/{host}/128"))
        );
        prop_assert_eq!(
            Service::Google.url(&host),
            Some(format!("https://www.google.com/s2/favicons?domain={host}&sz=128"))
        );
    }

    /// Whatever text arrives as a host, what a service is asked about is a
    /// dotted name that ends in letters and cannot change the request's path
    /// or query. The alphabet is a host's own plus what a URL is cut with, so
    /// that many cases are names a service would be asked about.
    #[test]
    fn a_favicon_request_only_ever_names_a_dotted_host(
        host in "[a-zA-Z0-9._/?#&%@:\\[\\] -]{0,24}"
    ) {
        if asked_about(&host) {
            prop_assert!(host.contains('.'), "{host:?}");
            prop_assert!(
                !host.contains(['/', '?', '#', '&', '%', '@', ':', '[', ']', ' ']),
                "{host:?}"
            );
            let last = host.trim_end_matches('.').rsplit('.').next().unwrap_or_default();
            prop_assert!(
                last.starts_with("xn--") || last.chars().all(char::is_alphabetic),
                "{host:?}"
            );
        }
    }

    /// Indexing arbitrary file contents never panics, and every file is accounted for.
    #[test]
    fn indexing_arbitrary_files_never_panics(
        files in proptest::collection::vec((file_name(), file_bytes()), 0..8)
    ) {
        let unique: HashSet<&String> = files.iter().map(|(name, _)| name).collect();
        let (_dir, index) = index_of(&files);

        // Applications plus skips accounts for every distinct file written; actions are extra.
        let applications = index.applications().count();
        prop_assert!(applications + index.skipped().len() >= unique.len());

        // Nothing indexed may have an empty key or a key that does not resolve.
        for item in index.items() {
            prop_assert!(!item.key().is_empty());
            prop_assert!(index.get(item.key()).is_some());
        }
    }

    /// Searching an arbitrary index with an arbitrary query never panics and stays ordered.
    #[test]
    fn searching_an_arbitrary_index_never_panics(
        files in proptest::collection::vec((file_name(), file_bytes()), 0..6),
        query in "[ -~]{0,24}",
    ) {
        let (_dir, index) = index_of(&files);
        let hits = index.search(&query);

        prop_assert!(hits.len() <= index.len());
        for pair in hits.windows(2) {
            prop_assert!((pair[0].score, pair[1].index) >= (pair[1].score, pair[0].index));
        }

        let history = JsonFrecencyStore::in_memory(std::sync::Arc::new(
            compass_core::ManualClock::new(1_704_067_200),
        ));
        let ranked = index.search_with_frecency(&query, &history);
        prop_assert_eq!(ranked.len(), hits.len());
        for pair in ranked.windows(2) {
            prop_assert!(pair[0].score >= pair[1].score);
        }
    }

    /// Parsing arbitrary bytes as a config never panics: it is either a config or an error.
    #[test]
    fn parsing_arbitrary_config_text_never_panics(text in "\\PC{0,200}") {
        let _ = Config::parse(&text, std::path::Path::new("/test/compass.json"));
    }

    /// Any config that parses round-trips byte-for-byte through JSON.
    #[test]
    fn a_parsed_config_round_trips(
        hotkey in proptest::option::of("[a-z+]{1,12}"),
        max_results in proptest::option::of(0usize..1000),
        extra_key in "[a-z_]{1,10}",
        extra_value in 0i64..1000,
    ) {
        let mut object = serde_json::Map::new();
        let mut launcher = serde_json::Map::new();
        if let Some(hotkey) = &hotkey {
            launcher.insert("hotkey".into(), hotkey.clone().into());
        }
        if let Some(max) = max_results {
            launcher.insert("max_results".into(), max.into());
        }
        launcher.insert(extra_key.clone(), extra_value.into());
        object.insert("launcher".into(), launcher.into());

        let original = serde_json::Value::Object(object);
        let config = Config::parse(&original.to_string(), std::path::Path::new("/x")).unwrap();
        let rewritten: serde_json::Value =
            serde_json::from_str(&config.to_json_pretty().unwrap()).unwrap();

        prop_assert_eq!(&rewritten, &original);
        prop_assert_eq!(&config.launcher().unknown_fields()[&extra_key], &serde_json::json!(extra_value));
    }

    /// A non-object JSON document cannot be a config: reject it rather than unwind.
    /// Field-level type errors are deliberately tolerated (see `Config::parse_checked`),
    /// so the input here is the shape the parser does reject.
    #[test]
    fn invalid_json_is_rejected_without_panicking(text in invalid_json_text()) {
        let error = Config::parse(&text, Path::new("/test/compass.json"))
            .expect_err("a JSON value that is not an object is not a config");
        prop_assert!(matches!(error, ConfigError::Parse { .. }), "{error}");
    }

    /// Anything built from the schema's own defaults is a valid config whose keys
    /// the published schema still documents.
    #[test]
    fn valid_configs_use_only_documented_keys(document in documented_subset()) {
        let text = serde_json::to_string(&document).unwrap();
        let (config, issues) = Config::parse_layered(&text, Path::new("/x"), None)
            .expect("a subset of the documented defaults is valid");
        prop_assert!(issues.is_empty(), "defaults must not produce issues: {issues:?}");

        let schema = config::json_schema();
        let rewritten: Value = serde_json::from_str(&config.to_json_pretty().unwrap()).unwrap();
        assert_only_documented_keys(&schema, &schema, &rewritten, &[]);
    }

    /// Writing a valid config and reading it back twice reaches a fixed point.
    #[test]
    fn a_valid_config_serialize_deserialize_cycle_is_stable(document in documented_subset()) {
        let text = serde_json::to_string(&document).unwrap();
        let (first, issues) = Config::parse_layered(&text, Path::new("/x"), None).unwrap();
        prop_assert!(issues.is_empty(), "defaults must not produce issues: {issues:?}");

        let once = first.to_json_pretty().unwrap();
        let (second, issues) = Config::parse_layered(&once, Path::new("/x"), None).unwrap();
        prop_assert!(issues.is_empty(), "serialized config must not produce issues: {issues:?}");
        prop_assert_eq!(once, second.to_json_pretty().unwrap());
    }

    /// Frecency is bounded and monotone in time for any record.
    #[test]
    fn frecency_is_bounded_and_decays(
        launch_count in 0u32..10_000,
        age_days in 0i64..3650,
    ) {
        let now = 1_704_067_200i64;
        let record = FrecencyRecord {
            launch_count,
            last_launched_at: Some(now - age_days * 86_400),
        };

        let score = record.score_at(now);
        prop_assert!((0.0..=1.0).contains(&score), "{score}");

        let older = FrecencyRecord {
            launch_count,
            last_launched_at: Some(now - (age_days + 1) * 86_400),
        };
        prop_assert!(older.score_at(now) <= score + f64::EPSILON);
    }
}

/// The default document is a fixed point of the JSON round trip.
#[test]
fn default_config_survives_serialize_deserialize() {
    let original = Config::default();
    let text = original.to_json_pretty().unwrap();
    let (read_back, issues) = Config::parse_layered(&text, Path::new("/x"), None).unwrap();
    assert!(issues.is_empty(), "{issues:?}");
    assert_eq!(original, read_back);
    assert_eq!(text, read_back.to_json_pretty().unwrap());
}

/// Text a person might type as an agent prompt: anything, with the shapes a
/// CLI parser reads as something other than text made likely.
fn typed_prompt() -> impl Strategy<Value = String> {
    prop_oneof![
        any::<String>(),
        "[-@]{1,2}[a-z]{0,8}( [a-z ]{0,8})?",
        "(update|mcp|run|resume|install|exec|--help|-p|@file|42)",
        "[ \t\n\r]{0,3}[a-z -]{0,12}[ \t\n\r]{0,3}",
    ]
}

proptest! {
    #![proptest_config(regressions(512, "tests/regressions/properties.txt"))]

    /// For every registered agent that takes a prompt and any typed text, the prompt reaches the
    /// CLI as a prompt: the command is the agent's program, the prompt
    /// argument never starts with `-` or `@` (so it is never an option or a
    /// file), a separator style puts `--` right before it, a flag style
    /// binds it with `=`, and a padded style pads every single word (a
    /// possible subcommand name). Nothing of the prompt is lost but the one
    /// leading space padding adds.
    #[test]
    fn an_agent_prompt_is_never_an_option_a_file_or_a_subcommand(text in typed_prompt()) {
        use compass_core::agents::{AGENTS, Launch, PromptStyle, cli_argv, normalise_prompt};
        let Some(prompt) = normalise_prompt(&text) else {
            prop_assert!(text.chars().all(|c| c.is_whitespace() || c.is_control()));
            return Ok(());
        };
        for agent in AGENTS {
            let style = match agent.launch {
                Launch::Cli { prompt, .. } => prompt,
                Launch::App { prompt_flag: Some(flag), .. } => PromptStyle::FlagValue(flag),
                Launch::App { prompt_flag: None, .. } => continue,
            };
            let argv = cli_argv(agent.program(), style, Some(&prompt));
            prop_assert_eq!(&argv[0], agent.program());
            let last = argv.last().unwrap();
            match style {
                PromptStyle::FlagValue(flag) => {
                    prop_assert_eq!(argv.len(), 2);
                    prop_assert_eq!(last, &format!("{flag}={prompt}"));
                }
                PromptStyle::AfterSeparator { before } => {
                    prop_assert_eq!(argv.len(), before.len() + 3);
                    prop_assert_eq!(&argv[argv.len() - 2], "--");
                    prop_assert!(!last.starts_with('@'));
                    prop_assert_eq!(last.strip_prefix(' ').unwrap_or(last), prompt.as_str());
                }
                PromptStyle::Padded => {
                    prop_assert_eq!(argv.len(), 2);
                    prop_assert!(!last.starts_with('-') && !last.starts_with('@'));
                    if !prompt.contains(char::is_whitespace) {
                        prop_assert!(last.starts_with(' '));
                    }
                    prop_assert_eq!(last.strip_prefix(' ').unwrap_or(last), prompt.as_str());
                }
            }
        }
    }

    /// Normalising a prompt is idempotent and leaves no control character
    /// (a newline would end a terminal's command line) and no outer space.
    #[test]
    fn a_normalised_prompt_is_stable_and_has_no_control_characters(text in any::<String>()) {
        use compass_core::agents::normalise_prompt;
        if let Some(prompt) = normalise_prompt(&text) {
            prop_assert!(!prompt.chars().any(char::is_control));
            prop_assert_eq!(prompt.trim(), prompt.as_str());
            prop_assert_eq!(normalise_prompt(&prompt), Some(prompt.clone()));
        }
    }
}

proptest! {
    #![proptest_config(regressions(256, "tests/regressions/properties.txt"))]

    /// GNOME's provider order does not depend on the order providers were
    /// found in, and every provider named in `sort-order` comes before every
    /// provider that is not, in `sort-order`'s own order.
    #[test]
    fn search_provider_order_is_sort_order_first_and_input_independent(
        ids in proptest::collection::btree_set("[a-e]{1,3}", 0..8),
        listed in proptest::collection::vec("[a-e]{1,3}", 0..5),
        seed in any::<u64>(),
    ) {
        use compass_core::search_providers::sort_providers;
        #[derive(Debug, Clone, PartialEq)]
        struct Provider(String);
        fn key(provider: &Provider) -> (Option<&str>, &str) {
            (Some(provider.0.as_str()), provider.0.as_str())
        }
        let providers: Vec<Provider> =
            ids.into_iter().map(|id| Provider(format!("{id}.desktop"))).collect();
        let sort_order: Vec<String> = listed.iter().map(|id| format!("{id}.desktop")).collect();

        let mut forward = providers.clone();
        sort_providers(&mut forward, &sort_order, key);
        let mut shuffled = providers.clone();
        let len = shuffled.len().max(1);
        shuffled.rotate_left(usize::try_from(seed).unwrap_or(0) % len);
        shuffled.reverse();
        sort_providers(&mut shuffled, &sort_order, key);
        prop_assert_eq!(&forward, &shuffled);

        let rank = |provider: &Provider| sort_order.iter().position(|entry| *entry == provider.0);
        let first_unlisted = forward.iter().position(|p| rank(p).is_none()).unwrap_or(forward.len());
        prop_assert!(forward[first_unlisted..].iter().all(|p| rank(p).is_none()));
        let listed_ranks: Vec<_> = forward[..first_unlisted].iter().filter_map(rank).collect();
        prop_assert!(listed_ranks.windows(2).all(|pair| pair[0] < pair[1]));
    }

    /// GNOME's switches, as the overview reads them: `disable-external`
    /// turns every provider off; otherwise a provider on by default is on
    /// unless `disabled` names it, and one with `DefaultDisabled` is off
    /// unless `enabled` names it.
    #[test]
    fn gnome_search_switches_match_the_shells_rule(
        id in "[a-c]",
        disabled in proptest::collection::vec("[a-c]", 0..3),
        enabled in proptest::collection::vec("[a-c]", 0..3),
        disable_external in any::<bool>(),
        default_disabled in any::<bool>(),
    ) {
        use compass_core::search_providers::{GnomeSearchSettings, gnome_enables};
        let settings = GnomeSearchSettings {
            disable_external,
            disabled: disabled.clone(),
            enabled: enabled.clone(),
            sort_order: Vec::new(),
        };
        let on = gnome_enables(Some(&settings), Some(&id), default_disabled);
        let expected = !disable_external
            && if default_disabled { enabled.contains(&id) } else { !disabled.contains(&id) };
        prop_assert_eq!(on, expected);
    }
}

proptest! {
    #![proptest_config(regressions(256, "tests/regressions/properties.txt"))]

    /// Any list of strings, printed the way `gsettings` prints a string
    /// array, reads back as the same list.
    #[test]
    fn gsettings_string_arrays_round_trip(
        items in proptest::collection::vec("[^\\p{Cc}]{0,12}", 0..5),
    ) {
        use compass_core::search_providers::parse_gvariant_strv;
        let printed = if items.is_empty() {
            "@as []".to_owned()
        } else {
            let quoted: Vec<String> = items
                .iter()
                .map(|item| format!("'{}'", item.replace('\\', "\\\\").replace('\'', "\\'")))
                .collect();
            format!("[{}]", quoted.join(", "))
        };
        prop_assert_eq!(parse_gvariant_strv(&printed), Some(items));
    }
}

proptest! {
    #![proptest_config(regressions(256, "tests/regressions/calculator_copy.txt"))]

    /// Copying a number and its unit copies the number, whatever power the unit is raised to.
    #[test]
    fn copying_a_quantity_drops_its_unit_whatever_the_power(
        number in "-?[0-9]{1,12}(\\.[0-9]{1,10})?",
        unit in "[a-zA-Z°µ]{1,8}(\\^-?[1-9](\\.[1-9])?)?( / [a-z]{1,4}\\^[2-9])?",
        approx in any::<bool>(),
    ) {
        let prefix = if approx { "approx. " } else { "" };
        let answer = format!("{prefix}{number} {unit}");
        prop_assert_eq!(compass_core::calculator::copied_value(&answer), number);
    }

    /// Copying an answer with a further number copies all of it, whatever that number's sign.
    #[test]
    fn copying_a_compound_answer_keeps_every_part(
        first in "-?[0-9]{1,12}(\\.[0-9]{1,10})? [a-z]{1,8}(\\^[2-9])?",
        further in "[-+\u{2212}]?([0-9]{1,12})?(\\.[0-9]{1,10}|[0-9]) [a-z]{1,8}(\\^[2-9])?",
        approx in any::<bool>(),
    ) {
        let compound = format!("{first}, {further}");
        let prefix = if approx { "approx. " } else { "" };
        let answer = format!("{prefix}{compound}");
        prop_assert_eq!(compass_core::calculator::copied_value(&answer), compound);
    }
}

proptest! {
    #![proptest_config(regressions(256, "tests/regressions/properties.txt"))]

    /// Comments between the tokens of a document and a comma after the last
    /// member never change what it is read as, whatever its strings hold.
    #[test]
    fn comments_and_trailing_commas_do_not_change_the_configuration(
        entries in proptest::collection::btree_map("[a-z]{1,6}", "[/*,\\]}\"\\\\ \na-c\u{e9}]{0,10}", 1..5),
        line in "[^\r\n]{0,10}",
        block in "[^*]{0,10}",
    ) {
        let plain = serde_json::to_string(&entries).unwrap();
        let mut commented = format!("//{line}\n{{");
        for (key, value) in &entries {
            let (key, value) = (serde_json::to_string(key).unwrap(), serde_json::to_string(value).unwrap());
            commented.push_str(&format!("{key}/*{block}*/:{value}//{line}\n,/*{block}*/"));
        }
        commented.push('}');
        let path = Path::new("compass.json");
        let read = |text: &str| {
            let (config, _) = Config::parse_layered(text, path, None).unwrap();
            serde_json::to_value(config).unwrap()
        };
        prop_assert_eq!(read(&commented), read(&plain));
    }
}

proptest! {
    #![proptest_config(regressions(512, "tests/regressions/properties.txt"))]

    /// Any digits-plus-unit refresh time parses without a panic: to the exact number of
    /// seconds when that fits in a `u64`, and to an error when it does not.
    #[test]
    fn a_refresh_time_is_its_exact_product_or_an_error(
        digits in "[0-9]{1,30}",
        (unit, multiplier) in prop_oneof![
            Just(("", 1_u128)),
            Just(("s", 1)),
            Just(("m", 60)),
            Just(("h", 3600)),
            Just(("d", 86400)),
        ],
    ) {
        let source = format!(
            "# @raycast.schemaVersion 1\n# @raycast.title T\n# @raycast.mode inline\n# @raycast.refreshTime {digits}{unit}\n"
        );
        // Thirty digits of days fit in a `u128`, so the expected product cannot overflow.
        let exact = digits.parse::<u128>().unwrap() * multiplier;
        let parsed = ScriptCommand::parse(&source).ok().map(|command| command.refresh_time);
        prop_assert_eq!(parsed, u64::try_from(exact).ok().map(Some));
    }
}

/// Text and a query: unrelated arbitrary strings, or strings over a few mixed-width
/// characters, where matches (repeated and overlapping ones too) are common.
fn text_and_query() -> impl Strategy<Value = (String, String)> {
    prop_oneof![
        (any::<String>(), any::<String>()),
        ("[aAéÉдДİ漢🦀\\-]{0,12}", "[aAéÉдДİ漢🦀\\-]{0,3}"),
    ]
}

proptest! {
    #![proptest_config(regressions(512, "tests/regressions/properties.txt"))]

    /// Whatever the text and query, `substring_match` does not panic, and it reports the
    /// best of all the places the lowercased query occurs.
    #[test]
    fn substring_match_never_panics_and_finds_the_best_occurrence(
        (text, query) in text_and_query(),
    ) {
        let (lower_text, lower_query) = (text.to_lowercase(), query.to_lowercase());
        let expected = lower_text
            .char_indices()
            .filter(|(at, _)| !query.is_empty() && lower_text[*at..].starts_with(&lower_query))
            .map(|(at, _)| match lower_text[..at].chars().next_back() {
                Some(before) if before.is_ascii_alphanumeric() => SubstringMatch::Inner,
                _ => SubstringMatch::TokenStart,
            })
            .max()
            .unwrap_or(SubstringMatch::None);
        prop_assert_eq!(substring_match(&text, &query), expected);
    }
}

proptest! {
    #![proptest_config(regressions(512, "tests/regressions/properties.txt"))]

    /// Whatever an extension writes as `interval`, `parse_interval` does not panic, and
    /// anything it accepts is at least the minimum.
    #[test]
    fn parse_interval_never_panics_and_never_goes_below_the_minimum(
        text in prop_oneof![any::<String>(), "[0-9]{0,24}[smhdxé漢]?"],
    ) {
        if let Ok(interval) = parse_interval(&text) {
            prop_assert!(interval.as_secs() >= MINIMUM_INTERVAL_SECS);
        }
    }
}
