//! The small reader catalogue the agent chooses from.
//!
//! The agent sees a file's name and metadata, not the App Stream database. A
//! fixed list keeps a suggestion from naming a package that does not exist.

/// A reader the launcher knows how to install as a Flatpak.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReaderApp {
    /// Flatpak application id.
    pub id: &'static str,
    /// Name shown on the card.
    pub name: &'static str,
    /// One-line description.
    pub summary: &'static str,
    /// Where the listing came from.
    pub provenance: &'static str,
}

/// Readers offered for a document.
pub const READER_APPS: &[ReaderApp] = &[
    ReaderApp {
        id: "com.github.johnfactotum.Foliate",
        name: "Foliate",
        summary: "A simple, modern reader for EPUB and other ebook formats.",
        provenance: "Suggested by AI · also found in the app catalog",
    },
    ReaderApp {
        id: "net.kovidgoyal.calibre",
        name: "calibre",
        summary: "An ebook manager that can read and convert EPUB.",
        provenance: "Suggested by AI",
    },
    ReaderApp {
        id: "org.kde.okular",
        name: "Okular",
        summary: "A document viewer with support for many formats.",
        provenance: "Suggested by AI · also found in the app catalog",
    },
];

/// Look up a reader by its Flatpak id.
#[must_use]
pub fn find(id: &str) -> Option<&'static ReaderApp> {
    READER_APPS.iter().find(|app| app.id == id)
}

/// The list as a block for the agent's instructions.
#[must_use]
pub fn prompt_block() -> String {
    let lines: Vec<String> = READER_APPS
        .iter()
        .map(|app| format!("- {} ({}) — {}", app.name, app.id, app.summary))
        .collect();
    format!("Available reader apps:\n{}", lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::{find, prompt_block};

    #[test]
    fn finds_a_listed_reader() {
        assert_eq!(
            find("com.github.johnfactotum.Foliate").map(|app| app.name),
            Some("Foliate")
        );
        assert!(find("not.a.real.app").is_none());
    }

    #[test]
    fn prompt_lists_ids() {
        assert!(prompt_block().contains("com.github.johnfactotum.Foliate"));
    }
}
