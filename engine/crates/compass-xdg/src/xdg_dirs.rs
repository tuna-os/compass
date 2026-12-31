//! XDG base directory lookups.

use std::path::{Path, PathBuf};

/// `/.flatpak-info`, present inside a Flatpak sandbox and nowhere else.
const FLATPAK_INFO: &str = "/.flatpak-info";

/// Host data roots that a Flatpak sandbox exposes at a path `$XDG_DATA_DIRS` does not name.
///
/// THIS LIST IS THE REASON THE LAUNCHER CAN SEE ANY APPLICATIONS AT ALL, and it exists because
/// two of Flatpak's conventions disagree with the base-directory spec:
///
///   * `$XDG_DATA_DIRS` inside a sandbox is the RUNTIME's, plus `/run/host/share` and
///     `/run/host/user-share`. Those last two are populated only by `--filesystem=host`. With
///     the narrower `--filesystem=host-os:ro` the manifest asks for, the host's `/usr` lands at
///     `/run/host/usr` instead, and nothing in `$XDG_DATA_DIRS` points there.
///   * `$XDG_DATA_HOME` is redirected to `~/.var/app/<id>/data`, so it no longer names the
///     user's own `~/.local/share` — which `--filesystem=xdg-data/applications:ro` does grant,
///     at its real path.
///
/// The result was an index of zero applications on a machine with 88 desktop entries (#95): the
/// permissions were right and every path we looked in was the wrong one.
///
/// Each entry mirrors a `--filesystem=` grant in `packaging/flatpak/org.tunaos.compass.yaml`,
/// and `flatpak_manifest_grants_are_searched` asserts that correspondence, so a grant added to
/// the manifest without a path added here fails the build rather than silently indexing nothing.
const SANDBOX_HOST_ROOTS: &[&str] = &[
    // `--filesystem=host-os:ro`. The host's /usr, at the path Flatpak actually mounts it.
    "/run/host/usr/share",
    "/run/host/usr/local/share",
    // `--filesystem=/var/lib/flatpak/exports/share/{applications,icons}:ro`
    "/var/lib/flatpak/exports/share",
    // `--filesystem=/home/linuxbrew/.linuxbrew/share/applications:ro`
    "/home/linuxbrew/.linuxbrew/share",
];

/// Host data roots below the user's home, for the same reason as [`SANDBOX_HOST_ROOTS`].
///
/// Separate because they need `$HOME`, which the caller supplies so this stays testable — the
/// crate forbids `unsafe_code`, so a test cannot set an environment variable.
const SANDBOX_HOME_ROOTS: &[&str] = &[
    // `--filesystem=xdg-data/{applications,icons}:ro`, at the real path rather than the
    // redirected `$XDG_DATA_HOME`.
    ".local/share",
    // `--filesystem=xdg-data/flatpak/exports/share/{applications,icons}:ro`
    ".local/share/flatpak/exports/share",
];

/// Whether this process is inside a Flatpak sandbox.
#[must_use]
pub fn in_flatpak() -> bool {
    Path::new(FLATPAK_INFO).exists()
}

/// Extra data roots to search inside a Flatpak sandbox; empty everywhere else.
///
/// Deliberately NOT filtered by existence. A missing directory is already harmless to the
/// scanner, and `compass doctor` reports each searched directory with its file count or
/// `absent` — which is how #95 was finally diagnosed. Filtering here would delete exactly the
/// evidence that makes the next instance diagnosable.
#[must_use]
pub fn sandbox_data_roots() -> Vec<PathBuf> {
    sandbox_data_roots_for(in_flatpak(), home_dir().as_deref())
}

/// [`sandbox_data_roots`] with the sandbox signal and home supplied explicitly.
///
/// Public so `compass doctor` can report the directories the index really searches rather than
/// rebuilding the list and drifting from it -- which is how #95 stayed invisible: the doctor's
/// own report listed six directories, none of them the ones that would have had the answer.
#[must_use]
pub fn sandbox_data_roots_for(in_flatpak: bool, home: Option<&Path>) -> Vec<PathBuf> {
    if !in_flatpak {
        return Vec::new();
    }

    let mut roots: Vec<PathBuf> = Vec::new();
    if let Some(home) = home {
        roots.extend(SANDBOX_HOME_ROOTS.iter().map(|rel| home.join(rel)));
    }
    roots.extend(SANDBOX_HOST_ROOTS.iter().map(PathBuf::from));
    roots
}

/// `$HOME`, as the user's real home rather than anything Flatpak redirects.
#[must_use]
pub fn home_dir() -> Option<PathBuf> {
    dirs::home_dir()
}

/// Data root directories, in precedence order, dropping duplicates and keeping the first occurrence.
fn unique_roots(
    data_home: Option<PathBuf>,
    data_dirs: Vec<PathBuf>,
    sandbox_roots: Vec<PathBuf>,
) -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Some(home) = data_home {
        roots.push(home);
    }
    roots.extend(data_dirs);
    roots.extend(sandbox_roots);

    let mut seen = std::collections::HashSet::new();
    roots.retain(|dir| seen.insert(dir.clone()));
    roots
}

/// Joins `leaf` onto every root, in order, dropping duplicates and keeping the first occurrence.
fn dirs_for(
    data_home: Option<PathBuf>,
    data_dirs: Vec<PathBuf>,
    sandbox_roots: Vec<PathBuf>,
    leaf: &str,
) -> Vec<PathBuf> {
    unique_roots(data_home, data_dirs, sandbox_roots)
        .into_iter()
        .map(|root| root.join(leaf))
        .collect()
}

/// The XDG data root directories, in precedence order: `$XDG_DATA_HOME`, then each entry of
/// `$XDG_DATA_DIRS`, then — inside a Flatpak only — [`sandbox_data_roots`].
///
/// Duplicates are removed, keeping the first occurrence.
#[must_use]
pub fn data_roots() -> Vec<PathBuf> {
    unique_roots(data_home(), data_dirs(), sandbox_data_roots())
}

/// `/usr/local/share:/usr/share`, the specified fallback for an unset `$XDG_DATA_DIRS`.
pub const DEFAULT_DATA_DIRS: &str = "/usr/local/share:/usr/share";

/// The application directories, in precedence order: `$XDG_DATA_HOME/applications` first, then
/// each entry of `$XDG_DATA_DIRS` with `/applications` appended, then — inside a Flatpak only —
/// [`sandbox_data_roots`].
///
/// Duplicates are removed, keeping the first occurrence, so a `$XDG_DATA_DIRS` that repeats
/// `$XDG_DATA_HOME` does not index everything twice.
#[must_use]
pub fn application_dirs() -> Vec<PathBuf> {
    dirs_for(
        data_home(),
        data_dirs(),
        sandbox_data_roots(),
        "applications",
    )
}

/// The icon directories, in precedence order: `$XDG_DATA_HOME/icons` first, then each entry of
/// `$XDG_DATA_DIRS` with `/icons` appended, then — inside a Flatpak only —
/// [`sandbox_data_roots`].
///
/// The sandbox roots matter here for the same reason as in [`application_dirs`]: an entry whose
/// icon cannot be found still indexes, so this fails as a launcher full of blank rows rather
/// than as an empty one.
///
/// Duplicates are removed, keeping the first occurrence.
#[must_use]
pub fn icon_dirs() -> Vec<PathBuf> {
    dirs_for(data_home(), data_dirs(), sandbox_data_roots(), "icons")
}

/// `$XDG_DATA_HOME`, falling back to `~/.local/share`.
#[must_use]
pub fn data_home() -> Option<PathBuf> {
    match std::env::var_os("XDG_DATA_HOME") {
        Some(value) if !value.is_empty() => Some(PathBuf::from(value)),
        _ => dirs::data_dir(),
    }
}

/// `$XDG_CONFIG_HOME`, falling back to `~/.config`.
#[must_use]
pub fn config_home() -> Option<PathBuf> {
    match std::env::var_os("XDG_CONFIG_HOME") {
        Some(value) if !value.is_empty() => Some(PathBuf::from(value)),
        _ => dirs::config_dir(),
    }
}

/// `$XDG_CACHE_HOME`, falling back to `~/.cache`.
#[must_use]
pub fn cache_home() -> Option<PathBuf> {
    match std::env::var_os("XDG_CACHE_HOME") {
        Some(value) if !value.is_empty() => Some(PathBuf::from(value)),
        _ => dirs::cache_dir(),
    }
}

/// `$XDG_DATA_DIRS`, falling back to [`DEFAULT_DATA_DIRS`].
#[must_use]
pub fn data_dirs() -> Vec<PathBuf> {
    let raw = match std::env::var("XDG_DATA_DIRS") {
        Ok(value) if !value.is_empty() => value,
        _ => DEFAULT_DATA_DIRS.to_owned(),
    };

    raw.split(':')
        .filter(|part| !part.is_empty())
        .map(PathBuf::from)
        .collect()
}

/// The names of the desktop this session runs, e.g. `["GNOME"]`; empty when nothing says.
///
/// Reads `$XDG_CURRENT_DESKTOP`, and falls back to `$XDG_SESSION_DESKTOP` and then
/// `$DESKTOP_SESSION` when it is unset. See [`desktops_from`] for why.
///
/// This is the only answer to "which desktop is this?" in the workspace. There were four, and a
/// session was GNOME for some features and not for others (#457); `tests/desktop_rule.rs` fails
/// when a source file elsewhere reads the variables itself.
#[must_use]
pub fn current_desktops() -> Vec<String> {
    current_desktops_with(|name| std::env::var(name).ok())
}

/// [`current_desktops`] over an environment the caller supplies.
#[must_use]
pub fn current_desktops_with(mut var: impl FnMut(&str) -> Option<String>) -> Vec<String> {
    desktops_from(
        var("XDG_CURRENT_DESKTOP").as_deref(),
        var("XDG_SESSION_DESKTOP").as_deref(),
        var("DESKTOP_SESSION").as_deref(),
    )
}

/// The desktop names, from the three variables that carry them.
///
/// # Why there is a fallback at all
///
/// `$XDG_CURRENT_DESKTOP` is the specified source and the only one the C++ engine reads
/// (`xdgpp::currentDesktop`). Inside our Flatpak it can be unset -- `doctor` reports it that way
/// on the VM tier -- and an unset value is not neutral: an entry marked `OnlyShowIn=GNOME` is
/// then hidden **on GNOME**, which is the opposite of what the key asks for (#97). `NotShowIn`
/// fails the same way in the other direction, admitting entries meant to be excluded.
///
/// So when the specified variable says nothing, two conventional ones are consulted. Both are set
/// by systemd/logind and the display manager, and neither is a guess about what the desktop *is*
/// -- they are the session's own record of what it launched.
///
/// # Why an inferred name is emitted in two casings
///
/// The specification compares these names **case-sensitively**, and `matches_desktop` does
/// exactly that, byte for byte as the C++ does. But `$XDG_SESSION_DESKTOP` is conventionally
/// lowercase (`gnome`) while entries are written against the registered name (`GNOME`), so a
/// fallback that passed the raw value through would find nothing and quietly change no behaviour
/// at all.
///
/// Rather than loosen the comparison -- which would diverge from the C++ everywhere, for the sake
/// of a case that only arises here -- an INFERRED name is contributed in both its own casing and
/// ASCII uppercase. `$XDG_CURRENT_DESKTOP` is authoritative and is passed through untouched: when
/// the session states its identity there is nothing to guess at, and uppercasing e.g.
/// `X-Cinnamon` would break a name that was already correct.
#[must_use]
pub fn desktops_from(
    current: Option<&str>,
    session: Option<&str>,
    desktop_session: Option<&str>,
) -> Vec<String> {
    let split = |raw: &str| -> Vec<String> {
        raw.split(':')
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .map(str::to_owned)
            .collect()
    };

    // The authoritative source, verbatim.
    let authoritative = current.map(split).unwrap_or_default();
    if !authoritative.is_empty() {
        return authoritative;
    }

    // Inferred, in both casings. `first()` rather than a merge of the two: they name the same
    // session, and a session that set only the second is not also running the first.
    let inferred = [session, desktop_session]
        .into_iter()
        .flatten()
        .map(split)
        .find(|names| !names.is_empty())
        .unwrap_or_default();

    let mut out = Vec::with_capacity(inferred.len() * 2);
    for name in inferred {
        let upper = name.to_ascii_uppercase();
        if upper != name {
            out.push(upper);
        }
        out.push(name);
    }
    out
}

/// The lower-case prefixes of a desktop's own files (`gnome-mimeapps.list`), each once.
///
/// An inferred name arrives in two casings ([`desktops_from`]), which are one file.
pub(crate) fn file_prefixes(desktops: &[String]) -> Vec<String> {
    let mut prefixes: Vec<String> = Vec::with_capacity(desktops.len());
    for desktop in desktops {
        let prefix = desktop.to_lowercase();
        if !prefixes.contains(&prefix) {
            prefixes.push(prefix);
        }
    }
    prefixes
}

/// The directories in `$PATH`.
#[must_use]
pub fn exec_search_path() -> Vec<PathBuf> {
    std::env::var_os("PATH")
        .map(|path| std::env::split_paths(&path).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    // The public lookups read the process environment, and this crate forbids `unsafe_code`, so
    // a test cannot set an environment variable to drive them. Everything below therefore
    // exercises the pure inner functions, which is why they take their inputs explicitly.

    #[test]
    fn the_specified_variable_wins_and_is_passed_through_verbatim() {
        assert_eq!(
            desktops_from(Some("ubuntu:GNOME"), Some("gnome"), Some("gnome")),
            ["ubuntu", "GNOME"]
        );
        // Not uppercased: a session that states its identity is not guessing, and
        // `X-Cinnamon` is already the registered spelling.
        assert_eq!(
            desktops_from(Some("X-Cinnamon"), None, None),
            ["X-Cinnamon"]
        );
    }

    #[test]
    fn an_unset_specified_variable_falls_back_to_the_session() {
        // This is #97: inside the Flatpak the first is unset, and without a fallback an
        // `OnlyShowIn=GNOME` entry is hidden on GNOME.
        let names = desktops_from(None, Some("gnome"), None);
        assert!(names.contains(&"GNOME".to_owned()), "{names:?}");
        assert!(names.contains(&"gnome".to_owned()), "{names:?}");
    }

    #[test]
    fn an_inferred_name_is_offered_in_both_casings() {
        // `matches_desktop` compares case-sensitively, byte for byte as the C++ does.
        // `XDG_SESSION_DESKTOP` is conventionally lowercase and entries are written against the
        // registered name, so passing the raw value alone would match nothing and the fallback
        // would change no behaviour whatsoever.
        assert_eq!(desktops_from(None, Some("gnome"), None), ["GNOME", "gnome"]);
        // Already uppercase: contributed once, not twice.
        assert_eq!(desktops_from(None, Some("GNOME"), None), ["GNOME"]);
    }

    #[test]
    fn desktop_session_is_the_last_resort() {
        assert_eq!(
            desktops_from(None, None, Some("plasma")),
            ["PLASMA", "plasma"]
        );
    }

    #[test]
    fn the_first_source_that_says_anything_wins_outright() {
        // Not a merge. The two variables name the same session, so a session that set only the
        // second is not also running the first, and concatenating them would claim both.
        assert_eq!(
            desktops_from(None, Some("gnome"), Some("plasma")),
            ["GNOME", "gnome"]
        );
    }

    #[test]
    fn empty_and_whitespace_values_are_not_a_desktop() {
        assert!(desktops_from(Some(""), None, None).is_empty());
        assert!(desktops_from(Some("  "), None, None).is_empty());
        // An empty authoritative value falls through rather than winning with nothing.
        assert_eq!(
            desktops_from(Some(""), Some("gnome"), None),
            ["GNOME", "gnome"]
        );
        assert!(desktops_from(None, None, None).is_empty());
    }

    #[test]
    fn separators_and_padding_are_handled_like_the_specified_form() {
        assert_eq!(desktops_from(Some("a::b"), None, None), ["a", "b"]);
        assert_eq!(
            desktops_from(Some(" GNOME : Unity "), None, None),
            ["GNOME", "Unity"]
        );
    }

    #[test]
    fn outside_a_flatpak_nothing_extra_is_searched() {
        let roots = sandbox_data_roots_for(false, Some(Path::new("/home/someone")));
        assert!(
            roots.is_empty(),
            "a host install must not grow /run/host entries: {roots:?}"
        );
    }

    #[test]
    fn inside_a_flatpak_the_host_roots_are_searched() {
        let roots = sandbox_data_roots_for(true, Some(Path::new("/home/someone")));

        // The two that #95 was actually about, named individually rather than by count so a
        // silent removal fails rather than being absorbed by another entry being added.
        assert!(
            roots.contains(&PathBuf::from("/run/host/usr/share")),
            "the host's /usr, where --filesystem=host-os:ro puts it: {roots:?}"
        );
        assert!(
            roots.contains(&PathBuf::from("/home/someone/.local/share")),
            "the user's real data dir, which $XDG_DATA_HOME no longer names: {roots:?}"
        );
    }

    #[test]
    fn a_sandbox_with_no_home_still_searches_the_host_roots() {
        // `dirs::home_dir` returning None must not cost us the system entries as well.
        let roots = sandbox_data_roots_for(true, None);

        // Exactly the host roots and nothing else. Spelled as equality rather than as "nothing
        // under /home", which is what this first said and which was wrong: one of the host
        // roots IS under /home, because that is where Homebrew installs.
        let expected: Vec<PathBuf> = SANDBOX_HOST_ROOTS.iter().map(PathBuf::from).collect();
        assert_eq!(roots, expected);
    }

    #[test]
    fn the_spec_directories_still_come_first() {
        // Precedence is not cosmetic: a user's own override of a system .desktop file has to
        // win, and the sandbox roots include that same system directory by another path.
        let dirs = dirs_for(
            Some(PathBuf::from("/data/home")),
            vec![PathBuf::from("/usr/share")],
            vec![PathBuf::from("/run/host/usr/share")],
            "applications",
        );
        assert_eq!(
            dirs,
            vec![
                PathBuf::from("/data/home/applications"),
                PathBuf::from("/usr/share/applications"),
                PathBuf::from("/run/host/usr/share/applications"),
            ]
        );
    }

    #[test]
    fn a_root_repeated_across_sources_is_searched_once() {
        let dirs = dirs_for(
            Some(PathBuf::from("/usr/share")),
            vec![PathBuf::from("/usr/share")],
            vec![PathBuf::from("/usr/share")],
            "applications",
        );
        assert_eq!(dirs, vec![PathBuf::from("/usr/share/applications")]);
    }

    /// Every `--filesystem=` grant the Flatpak manifest asks for is a directory we search.
    ///
    /// THIS IS THE TEST THAT WOULD HAVE CAUGHT #95. The manifest asked for read access to the
    /// application catalogue and got it; the index then looked somewhere else entirely, and
    /// nothing connected the two. Asking for a permission and never reading the path it grants
    /// is the shape of that bug, and it is checkable.
    ///
    /// `host-os` is excluded because it is a Flatpak keyword rather than a path — what it
    /// exposes, `/run/host/usr`, is asserted by name above.
    fn assert_manifest_grants_searched(leaf: &str, min_expected: usize) {
        let manifest = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../packaging/flatpak/org.tunaos.compass.yaml"
        );
        let text =
            std::fs::read_to_string(manifest).unwrap_or_else(|e| panic!("read {manifest}: {e}"));

        let home = Path::new("/home/someone");
        let searched: Vec<PathBuf> = dirs_for(
            None,
            Vec::new(),
            sandbox_data_roots_for(true, Some(home)),
            leaf,
        );

        let suffix = format!("/{leaf}");
        let mut checked = 0;
        for line in text.lines() {
            let Some(grant) = line.trim().strip_prefix("- --filesystem=") else {
                continue;
            };
            let grant = grant.split(':').next().unwrap_or_default();
            if !grant.ends_with(&suffix) {
                continue;
            }

            // `xdg-data/x` is Flatpak's spelling of the user's real `~/.local/share/x`.
            let path = match grant.strip_prefix("xdg-data/") {
                Some(rest) => home.join(".local/share").join(rest),
                None => PathBuf::from(grant),
            };

            assert!(
                searched.contains(&path),
                "the manifest grants {grant}, which resolves to {} -- but nothing searches it. \
                 Add its root to SANDBOX_HOST_ROOTS or SANDBOX_HOME_ROOTS.\nsearched: {searched:#?}",
                path.display()
            );
            checked += 1;
        }

        assert!(
            checked >= min_expected,
            "parsed only {checked} {leaf} grants from the manifest; the parser has probably \
             drifted from its format and this test is no longer checking anything"
        );
    }

    #[test]
    fn flatpak_manifest_grants_are_searched() {
        assert_manifest_grants_searched("applications", 4);
    }

    #[test]
    fn flatpak_search_provider_grants_are_searched() {
        assert_manifest_grants_searched("gnome-shell/search-providers", 3);
    }

    /// Every granted Flatpak `exports` tree needs its `app` tree granted too.
    ///
    /// This is #105, and the test above could not have caught it: that one
    /// checks a grant is searched, and the exports directories *were* granted
    /// and *were* searched. The trouble is what is in them. `flatpak-dir.c`'s
    /// `export_dir` writes symlinks with the prefix
    /// `../app/<id>/current/active/export`, so every entry in
    /// `exports/share/applications` points into the deploy tree and the file a
    /// launcher reads is there, not here.
    ///
    /// Grant one without the other and the sandbox sees a directory of links
    /// resolving to nothing. No error is raised anywhere -- the scan still
    /// lists the names, and the read fails one step later -- so every Flatpak
    /// application vanishes from search with nothing to show for it. That is
    /// why this is an assertion about the manifest rather than a comment in it.
    #[test]
    fn a_granted_flatpak_exports_tree_has_its_deploy_tree_granted() {
        let manifest = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../packaging/flatpak/org.tunaos.compass.yaml"
        );
        let text =
            std::fs::read_to_string(manifest).unwrap_or_else(|e| panic!("read {manifest}: {e}"));

        let grants: Vec<&str> = text
            .lines()
            .filter_map(|line| line.trim().strip_prefix("- --filesystem="))
            .map(|grant| grant.split(':').next().unwrap_or_default())
            .collect();

        let mut checked = 0;
        for grant in &grants {
            // The installation root is everything before `/exports/`, which is
            // `/var/lib/flatpak` for the system one and `xdg-data/flatpak` for
            // the user's.
            let Some((root, _)) = grant.split_once("/exports/") else {
                continue;
            };
            let deploy = format!("{root}/app");
            assert!(
                grants.contains(&deploy.as_str()),
                "the manifest grants {grant}, whose entries are symlinks into {deploy} -- but \
                 {deploy} is not granted, so they resolve to nothing inside the sandbox and \
                 every Flatpak application disappears from search (#105).\ngrants: {grants:#?}"
            );
            checked += 1;
        }

        assert!(
            checked >= 4,
            "found only {checked} flatpak exports grants; the parser has probably drifted from \
             the manifest's format and this test is no longer checking anything"
        );
    }
}
