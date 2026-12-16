//! Search Files' backend types.

/// One file in Search Files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileRow {
    /// Absolute path.
    pub path: String,
    /// The last path component.
    pub name: String,
    /// Its category's filter key, e.g. `Documents`.
    pub category: String,
}

/// What a Search Files query answered.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FileResults {
    /// What the list is, e.g. "Recently Accessed".
    pub heading: String,
    /// The files, in presentation order.
    pub files: Vec<FileRow>,
}
