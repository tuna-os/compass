use std::path::PathBuf;

use compass_xdg::{DesktopEntry, ExecParser, Locale, MAIN_GROUP, ParseOptions, Reader};

const FUZZ_ENTRY_PATH: &str = "/tmp/fuzz.desktop";
const MAX_LOCALE_CANDIDATES: usize = 8;

pub fn exercise(data: &[u8]) -> Vec<Vec<String>> {
    let input = String::from_utf8_lossy(data);
    let locale_prefix: String = input.chars().take(64).collect();
    let fuzzed_locale = Locale::parse(&locale_prefix);
    let locales = locale_candidates(&input);

    for candidate in &locales {
        let _ = fuzzed_locale.score(candidate);
        let _ = fuzzed_locale.matches_only(candidate, candidate.flags());
    }

    let locales = if locales.is_empty() {
        vec![fuzzed_locale]
    } else {
        locales
    };
    let mut exec_args = Vec::new();

    for locale in locales {
        let reader = Reader::parse(&input, locale.clone());

        for group in reader.groups() {
            for key in group.keys() {
                if let Some(raw) = group.raw(key) {
                    let _ = compass_xdg::value::as_string(raw);
                    let _ = compass_xdg::value::as_bool(raw);
                    let _ = compass_xdg::value::as_number(raw);
                    let _ = compass_xdg::value::as_string_list(raw);
                }

                let _ = group.string(key);
                let _ = group.bool(key);
                let _ = group.number(key);
                let _ = group.string_list(key);
            }
        }

        let mut uri_values = reader
            .group(MAIN_GROUP)
            .map(|group| group.string_list("URIs"))
            .unwrap_or_default();
        if let Some(url) = reader
            .group(MAIN_GROUP)
            .and_then(|group| group.string("URL"))
        {
            uri_values.push(url);
        }
        let uris: Vec<&str> = uri_values.iter().map(String::as_str).collect();

        for group in reader.groups() {
            if let Some(exec) = group.string("Exec") {
                let name = group.string("Name").unwrap_or_default();
                let icon = group.string("Icon");
                exec_args.push(parse_exec(
                    &exec,
                    &name,
                    icon.as_deref(),
                    Some(FUZZ_ENTRY_PATH),
                    &uris,
                ));
            }
        }

        let options = ParseOptions {
            locale: Some(locale),
            path: Some(PathBuf::from(FUZZ_ENTRY_PATH)),
        };
        let Ok(entry) = DesktopEntry::parse_with(&input, &options) else {
            continue;
        };

        if let Some(exec) = entry.exec() {
            exec_args.push(parse_exec(
                exec,
                entry.name(),
                entry.icon(),
                entry.path().and_then(|path| path.to_str()),
                &uris,
            ));
        }

        for action in entry.actions() {
            if let Some(exec) = action.exec() {
                exec_args.push(parse_exec(
                    exec,
                    action.name().unwrap_or_default(),
                    action.icon(),
                    entry.path().and_then(|path| path.to_str()),
                    &uris,
                ));
            }
        }
    }

    exec_args
}

fn locale_candidates(input: &str) -> Vec<Locale> {
    input
        .lines()
        .filter_map(|line| {
            let (key, _) = line.split_once('=')?;
            let (_, suffix) = key.split_once('[')?;
            let suffix = suffix.strip_suffix(']')?;
            Some(Locale::parse(suffix))
        })
        .take(MAX_LOCALE_CANDIDATES)
        .collect()
}

fn parse_exec(
    exec: &str,
    name: &str,
    icon: Option<&str>,
    entry_path: Option<&str>,
    uris: &[&str],
) -> Vec<String> {
    ExecParser::new(name)
        .with_icon(icon)
        .with_entry_path(entry_path)
        .with_force_append(true)
        .parse(exec, uris)
}

#[cfg(test)]
mod tests {
    use super::exercise;

    #[test]
    fn localized_exec_fields_are_expanded_from_their_desktop_entry_values() {
        let input = include_bytes!("../corpus/xdg_desktop_entry/seed-entry.desktop");
        let exec_args = exercise(input);

        assert!(exec_args.contains(&vec![
            "compass".into(),
            "--icon".into(),
            "utilities-terminal".into(),
            "/tmp/fuzz.desktop".into(),
            "https://one.example/".into(),
            "https://two.example/".into(),
        ]));
        assert!(exec_args.contains(&vec![
            "compass-open".into(),
            "Open Localized".into(),
            "https://one.example/".into(),
        ]));
    }

    #[test]
    fn reader_exec_values_are_expanded_even_without_a_valid_typed_entry() {
        let input =
            b"[Desktop Entry]\nExec=standalone %i %F\nIcon=app-icon\nURIs=https://one.example/;\n";
        let exec_args = exercise(input);

        assert!(exec_args.contains(&vec![
            "standalone".into(),
            "--icon".into(),
            "app-icon".into(),
            "https://one.example/".into(),
        ]));
    }
}
