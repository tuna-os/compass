//! An index built from a snapshot holds what the scanned one holds.

use std::path::Path;

use compass_core::{AppIndex, ApplicationSnapshot};
use proptest::prelude::*;

/// What an entry can say that changes whether, and how, it is indexed.
const VARIANTS: [&str; 8] = [
    "Type=Application\nExec=/bin/true %U\n",
    "Type=Application\nExec=/bin/true\nHidden=true\n",
    "Type=Application\nExec=/bin/true\nNoDisplay=true\n",
    "Type=Application\nExec=/bin/true\nOnlyShowIn=KDE;\n",
    "Type=Application\nExec=/bin/true\nTryExec=/nope\n",
    "Type=Application\nExec=/bin/true\nGenericName=G\nKeywords=k;\nCategories=c;\nActions=a;b;\n\
     [Desktop Action a]\nName=A\nExec=/bin/true -a\n[Desktop Action b]\nName=B\n",
    "Type=Link\nURL=https://example.org\nActions=a;\n[Desktop Action a]\nName=A\nExec=/bin/true\n",
    "Type=Directory\n",
];

fn write(dir: &Path, entries: &[(usize, usize)]) {
    for (number, (id, variant)) in entries.iter().enumerate() {
        let name = format!("{} {number}", dir.display());
        let body = VARIANTS[*variant];
        std::fs::write(
            dir.join(format!("{id}.desktop")),
            format!("[Desktop Entry]\nName={name}\n{body}"),
        )
        .unwrap();
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    /// Property: over any two directories that shadow each other, an index
    /// built from the encoded snapshot has the scan's items, hidden
    /// applications, lookups and roots, without reading a directory.
    #[test]
    fn a_decoded_snapshot_builds_the_same_index_as_the_scan(
        user in prop::collection::vec((0..6usize, 0..VARIANTS.len()), 0..6),
        system in prop::collection::vec((0..6usize, 0..VARIANTS.len()), 0..6),
    ) {
        let dirs = [tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap()];
        write(dirs[0].path(), &user);
        write(dirs[1].path(), &system);
        let builder = AppIndex::builder()
            .dir(dirs[0].path())
            .dir(dirs[1].path())
            .desktops(["GNOME"]);
        let scanned = builder.clone().build();
        let bytes = postcard::to_stdvec(&scanned.application_snapshot()).unwrap();
        drop(dirs);

        let decoded: ApplicationSnapshot = postcard::from_bytes(&bytes).unwrap();
        let rebuilt = builder.build_from(decoded);

        prop_assert_eq!(
            format!("{:?}", rebuilt.items()),
            format!("{:?}", scanned.items())
        );
        prop_assert_eq!(
            format!("{:?}", rebuilt.hidden_applications()),
            format!("{:?}", scanned.hidden_applications())
        );
        prop_assert_eq!(rebuilt.roots(), scanned.roots());
        for item in scanned.items() {
            prop_assert_eq!(rebuilt.get(item.key()).map(|found| found.key()), Some(item.key()));
        }
    }
}
