//! Builtin commands: root-list rows that open a view instead of launching an
//! application.
//!
//! Each is a [`RootItem`] under the `commands`
//! provider, appended to the application index's roots so that one search
//! ranks both, with the same fuzzy scoring, typo tolerance and frecency, and
//! so the user's aliases and disabled flags apply to them unchanged.
//! `AppIndex::search_root` stays applications-only; `AppIndex::search_root_all`
//! returns both.

use crate::power_commands;
use crate::root_items::{RootItem, RootItemMeta, entrypoint_id};

/// Provider id of builtin commands.
pub const COMMANDS_PROVIDER_ID: &str = "commands";

/// A builtin command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BuiltinCommand {
    /// Which command this is.
    pub kind: CommandKind,
    /// Entrypoint within the `commands` provider, e.g. `clipboard-history`.
    pub entrypoint: &'static str,
    /// Row title.
    pub title: &'static str,
    /// Row subtitle.
    pub subtitle: &'static str,
    /// Extra search terms.
    pub keywords: &'static [&'static str],
    /// Builtin icon name (see `builtin_icon`).
    pub icon: &'static str,
}

/// What a command opens. Exhaustive, so adding one is a compile error at every
/// place that has to decide what to do with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CommandKind {
    /// Browse and search clipboard history.
    ClipboardHistory,
    /// Focus an open window.
    SwitchWindows,
    /// Switch to another workspace. Offered only where the compositor has
    /// workspaces (see [`crate::window_switcher::command_offered`]).
    SwitchWorkspaces,
    /// Toggle fullscreen on the window the person was in.
    ToggleFullscreen,
    /// Float the window the person was in, or tile it again.
    ToggleFloating,
    /// Open or close the compositor's overview.
    ToggleOverview,
    /// Find an emoji or symbol and copy it.
    SearchEmojis,
    /// Search the file index and open a file.
    SearchFiles,
    /// The form a new quicklink is made in.
    CreateShortcut,
    /// List, open, edit and remove quicklinks.
    ManageShortcuts,
    /// The form a new snippet is made in.
    CreateSnippet,
    /// List, copy, paste, edit and remove snippets.
    ManageSnippets,
    /// Run a program on `PATH`, or a typed command line, in a terminal or
    /// directly.
    RunProgram,
    /// Browse the themes with a live preview, and keep one.
    SetTheme,
    /// Generate a new extension's boilerplate from a form.
    CreateExtension,
    /// Browse the installed fonts by script, and preview one.
    BrowseFonts,
    /// Browse, install and uninstall extensions from the Vicinae store.
    ExtensionStore,
    /// Browse, install and uninstall extensions from the Raycast store.
    RaycastStore,
    /// A Power Management command, by its id in [`crate::power_commands`].
    Power(&'static str),
    /// Browse and control the running media players.
    NowPlaying,
    /// Review and revoke what the user's Rhai scripts and extensions were allowed.
    ScriptPermissions,
    /// The local AI endpoint's status and models, and the default model (#531).
    AiModels,
    /// Questions about the person's own documents, answered by their local
    /// model with links to the documents (#483).
    AiSearch,
    /// Browse, pin and remove past calculations.
    CalculatorHistory,
    /// Fetch the calculator's exchange rates now (`refresh-rates`).
    RefreshExchangeRates,
    /// A media command, by its id in [`crate::media_commands`].
    Media(&'static str),
    /// Browse every installed application, hidden ones included on request.
    BrowseApps,
    /// Choose the web browser links open in.
    SetDefaultBrowser,
    /// Choose the terminal commands run in.
    SetDefaultTerminal,
    /// Other applications' tray icons and their menus.
    SearchTray,
    /// The settings view: every setting of `compass.json`, by page.
    OpenSettings,
    /// The agent-backed AI conversation page.
    AiChat,
    /// Open the default coding agent with a prompt ([`crate::agents`]): its
    /// desktop app, or its CLI in a terminal. Offered only once an agent is
    /// chosen and installed.
    AskAgent,
    /// Open the default coding agent with no prompt.
    OpenAgent,
    /// One of Compass's own commands (the C++ `VicinaeExtension`), by its
    /// C++ id: the fallback manager, the installed extensions, the icon
    /// gallery, the storage browsers, and the links and files it opens.
    Compass(&'static str),
}

/// Every builtin command, in the order an empty query lists them. The power
/// commands index [`power_commands::COMMANDS`] in its registration order,
/// which a test pins.
pub const BUILTIN_COMMANDS: &[BuiltinCommand] = &[
    BuiltinCommand {
        kind: CommandKind::ClipboardHistory,
        entrypoint: "clipboard-history",
        title: "Clipboard History",
        subtitle: "Search what you have copied",
        keywords: &["clipboard", "copy", "paste", "history", "pasteboard"],
        icon: "copy-clipboard",
    },
    BuiltinCommand {
        kind: CommandKind::SwitchWindows,
        entrypoint: "switch-windows",
        title: "Switch Windows",
        subtitle: "Focus an open window",
        keywords: &[
            "windows", "window", "switch", "focus", "alt tab", "switcher",
        ],
        icon: "switch-windows",
    },
    BuiltinCommand {
        kind: CommandKind::SwitchWorkspaces,
        entrypoint: "switch-workspaces",
        title: "Switch Workspaces",
        subtitle: "Go to another workspace",
        keywords: crate::window_switcher::SWITCH_WORKSPACES_KEYWORDS,
        icon: "carousel",
    },
    BuiltinCommand {
        kind: CommandKind::ToggleFullscreen,
        entrypoint: "toggle-fullscreen",
        title: "Toggle Fullscreen",
        subtitle: "Make the active window fullscreen, or not",
        keywords: &["fullscreen", "window", "maximize"],
        icon: "fullscreen",
    },
    BuiltinCommand {
        kind: CommandKind::ToggleFloating,
        entrypoint: "toggle-floating",
        title: "Toggle Floating",
        subtitle: "Float the active window, or tile it",
        keywords: &["floating", "float", "tile", "window"],
        icon: "floating-window",
    },
    BuiltinCommand {
        kind: CommandKind::ToggleOverview,
        entrypoint: "toggle-overview",
        title: "Toggle Overview",
        subtitle: "Open or close the overview",
        keywords: &["overview", "expose", "workspaces"],
        icon: "overview",
    },
    BuiltinCommand {
        kind: CommandKind::SearchEmojis,
        entrypoint: "search-emojis",
        title: "Search Emojis & Symbols",
        subtitle: "Find a character and copy it",
        keywords: &[
            "emoji",
            "emojis",
            "symbol",
            "symbols",
            "glyph",
            "character",
            "unicode",
        ],
        icon: "emoji",
    },
    BuiltinCommand {
        kind: CommandKind::SearchFiles,
        entrypoint: "search-files",
        title: "Search Files",
        subtitle: "Search files on your system",
        keywords: &["files", "file", "find", "documents", "folders", "open"],
        icon: "magnifying-glass",
    },
    BuiltinCommand {
        kind: CommandKind::CreateShortcut,
        entrypoint: "create-shortcut",
        title: "Create Shortcut",
        subtitle: "Save a link with placeholders",
        keywords: &["shortcut", "quicklink", "link", "bookmark", "url", "new"],
        icon: "bolt",
    },
    BuiltinCommand {
        kind: CommandKind::ManageShortcuts,
        entrypoint: "manage-shortcuts",
        title: "Manage Shortcuts",
        subtitle: "Open, edit and remove your shortcuts",
        keywords: &["shortcuts", "quicklinks", "links", "bookmarks"],
        icon: "bolt",
    },
    BuiltinCommand {
        kind: CommandKind::CreateSnippet,
        entrypoint: "create-snippet",
        title: "Create Snippet",
        subtitle: "Save text to paste or expand as you type",
        keywords: &["snippet", "text", "template", "expansion", "new"],
        icon: "snippets",
    },
    BuiltinCommand {
        kind: CommandKind::ManageSnippets,
        entrypoint: "manage-snippets",
        title: "Manage Snippets",
        subtitle: "Copy, paste, edit and remove your snippets",
        keywords: &["snippets", "text", "templates", "paste", "search"],
        icon: "snippets",
    },
    BuiltinCommand {
        kind: CommandKind::RunProgram,
        entrypoint: "run-program",
        title: "Run Terminal Program",
        subtitle: "Run a program in a terminal window",
        keywords: &["shell command", "run program", "terminal", "execute"],
        icon: "terminal",
    },
    BuiltinCommand {
        kind: CommandKind::SetTheme,
        entrypoint: "set-theme",
        title: "Set Theme",
        subtitle: "Browse the themes and pick one",
        keywords: &["theme", "themes", "colors", "appearance", "dark", "light"],
        icon: "brush",
    },
    BuiltinCommand {
        kind: CommandKind::CreateExtension,
        entrypoint: "create-extension",
        title: "Create Extension",
        subtitle: "Start a new extension from a template",
        keywords: &["developer", "extension", "boilerplate", "template", "new"],
        icon: "hammer",
    },
    BuiltinCommand {
        kind: CommandKind::BrowseFonts,
        entrypoint: "browse-fonts",
        title: "Browse Fonts",
        subtitle: "Browse and preview the installed fonts",
        keywords: &["fonts", "font", "typeface", "typography", "specimen"],
        icon: "text",
    },
    BuiltinCommand {
        kind: CommandKind::ExtensionStore,
        entrypoint: "store",
        title: "Extension Store",
        subtitle: "Install extensions from the Vicinae Store, a third-party store",
        keywords: &["store", "extensions", "install", "vicinae", "plugins"],
        icon: "cart",
    },
    BuiltinCommand {
        kind: CommandKind::RaycastStore,
        entrypoint: "raycast-store",
        title: "Raycast Store",
        subtitle: "Install compatible extensions from the Raycast Store",
        keywords: &["store", "extensions", "install", "raycast", "plugins"],
        icon: "raycast",
    },
    BuiltinCommand {
        kind: CommandKind::Power(power_commands::COMMANDS[0].id),
        entrypoint: power_commands::COMMANDS[0].id,
        title: power_commands::COMMANDS[0].name,
        subtitle: power_commands::COMMANDS[0].description,
        keywords: power_commands::COMMANDS[0].keywords,
        icon: "power",
    },
    BuiltinCommand {
        kind: CommandKind::Power(power_commands::COMMANDS[1].id),
        entrypoint: power_commands::COMMANDS[1].id,
        title: power_commands::COMMANDS[1].name,
        subtitle: power_commands::COMMANDS[1].description,
        keywords: power_commands::COMMANDS[1].keywords,
        icon: "rotate-clockwise",
    },
    BuiltinCommand {
        kind: CommandKind::Power(power_commands::COMMANDS[2].id),
        entrypoint: power_commands::COMMANDS[2].id,
        title: power_commands::COMMANDS[2].name,
        subtitle: power_commands::COMMANDS[2].description,
        keywords: power_commands::COMMANDS[2].keywords,
        icon: "moon",
    },
    BuiltinCommand {
        kind: CommandKind::Power(power_commands::COMMANDS[3].id),
        entrypoint: power_commands::COMMANDS[3].id,
        title: power_commands::COMMANDS[3].name,
        subtitle: power_commands::COMMANDS[3].description,
        keywords: power_commands::COMMANDS[3].keywords,
        icon: "lock",
    },
    BuiltinCommand {
        kind: CommandKind::Power(power_commands::COMMANDS[4].id),
        entrypoint: power_commands::COMMANDS[4].id,
        title: power_commands::COMMANDS[4].name,
        subtitle: power_commands::COMMANDS[4].description,
        keywords: power_commands::COMMANDS[4].keywords,
        icon: "logout",
    },
    BuiltinCommand {
        kind: CommandKind::Power(power_commands::COMMANDS[5].id),
        entrypoint: power_commands::COMMANDS[5].id,
        title: power_commands::COMMANDS[5].name,
        subtitle: power_commands::COMMANDS[5].description,
        keywords: power_commands::COMMANDS[5].keywords,
        icon: "moon",
    },
    BuiltinCommand {
        kind: CommandKind::Power(power_commands::COMMANDS[6].id),
        entrypoint: power_commands::COMMANDS[6].id,
        title: power_commands::COMMANDS[6].name,
        subtitle: power_commands::COMMANDS[6].description,
        keywords: power_commands::COMMANDS[6].keywords,
        icon: "moon",
    },
    BuiltinCommand {
        kind: CommandKind::Power(power_commands::COMMANDS[7].id),
        entrypoint: power_commands::COMMANDS[7].id,
        title: power_commands::COMMANDS[7].name,
        subtitle: power_commands::COMMANDS[7].description,
        keywords: power_commands::COMMANDS[7].keywords,
        icon: "rotate-clockwise",
    },
    BuiltinCommand {
        kind: CommandKind::ScriptPermissions,
        entrypoint: "script-permissions",
        title: "Script Permissions",
        subtitle: "Review and revoke what your Rhai scripts and extensions may do",
        keywords: &[
            "rhai",
            "scripts",
            "permissions",
            "consent",
            "grants",
            "revoke",
            "extensions",
            "host",
        ],
        icon: "key",
    },
    BuiltinCommand {
        kind: CommandKind::AiModels,
        entrypoint: "ai-models",
        title: "AI Models",
        subtitle: "See your local model server and choose the default model",
        keywords: &[
            "ai",
            "llm",
            "models",
            "local",
            "ollama",
            "llama",
            "lemonade",
            "lm studio",
        ],
        icon: "stars",
    },
    BuiltinCommand {
        kind: CommandKind::AiSearch,
        entrypoint: "ai-search",
        title: "AI Search",
        subtitle: "Ask your local model about your documents",
        keywords: &[
            "ai",
            "ask",
            "documents",
            "notes",
            "question",
            "local",
            "llm",
        ],
        icon: "stars",
    },
    BuiltinCommand {
        kind: CommandKind::CalculatorHistory,
        entrypoint: "calculator-history",
        title: "Calculator History",
        subtitle: "Browse past calculations",
        keywords: &["calculator", "history", "calc", "math", "calculations"],
        icon: "calculator",
    },
    BuiltinCommand {
        kind: CommandKind::RefreshExchangeRates,
        entrypoint: "refresh-rates",
        title: "Refresh Exchange Rates",
        subtitle: "Refresh the rates the calculator converts currencies with",
        keywords: &["calculator", "currency", "exchange", "rates", "ecb"],
        icon: "globe-01",
    },
    BuiltinCommand {
        kind: CommandKind::NowPlaying,
        entrypoint: "now-playing",
        title: "Now Playing",
        subtitle: "Browse and control running media players",
        keywords: &["media", "music", "player", "mpris"],
        icon: "music",
    },
    BuiltinCommand {
        kind: CommandKind::Media("play-pause"),
        entrypoint: "play-pause",
        title: "Play / Pause",
        subtitle: "Toggle playback of the active media player",
        keywords: &["media", "music", "play", "pause", "resume"],
        icon: "play",
    },
    BuiltinCommand {
        kind: CommandKind::Media("next-track"),
        entrypoint: "next-track",
        title: "Next Track",
        subtitle: "Skip to the next track",
        keywords: &["media", "music", "skip", "forward"],
        icon: "forward",
    },
    BuiltinCommand {
        kind: CommandKind::Media("previous-track"),
        entrypoint: "previous-track",
        title: "Previous Track",
        subtitle: "Skip to the previous track",
        keywords: &["media", "music", "back", "rewind"],
        icon: "rewind",
    },
    BuiltinCommand {
        kind: CommandKind::Media("volume-up"),
        entrypoint: "volume-up",
        title: "Turn Volume Up",
        subtitle: "Increase system volume",
        keywords: &["audio", "sound", "louder"],
        icon: "speaker-up",
    },
    BuiltinCommand {
        kind: CommandKind::Media("volume-down"),
        entrypoint: "volume-down",
        title: "Turn Volume Down",
        subtitle: "Decrease system volume",
        keywords: &["audio", "sound", "quieter"],
        icon: "speaker-down",
    },
    BuiltinCommand {
        kind: CommandKind::Media("volume-100"),
        entrypoint: "volume-100",
        title: "Set Volume to 100%",
        subtitle: "Set system volume to 100%",
        keywords: &["audio", "sound", "volume"],
        icon: "speaker-high",
    },
    BuiltinCommand {
        kind: CommandKind::Media("volume-75"),
        entrypoint: "volume-75",
        title: "Set Volume to 75%",
        subtitle: "Set system volume to 75%",
        keywords: &["audio", "sound", "volume"],
        icon: "speaker-high",
    },
    BuiltinCommand {
        kind: CommandKind::Media("volume-50"),
        entrypoint: "volume-50",
        title: "Set Volume to 50%",
        subtitle: "Set system volume to 50%",
        keywords: &["audio", "sound", "volume"],
        icon: "speaker-low",
    },
    BuiltinCommand {
        kind: CommandKind::Media("volume-25"),
        entrypoint: "volume-25",
        title: "Set Volume to 25%",
        subtitle: "Set system volume to 25%",
        keywords: &["audio", "sound", "volume"],
        icon: "speaker-low",
    },
    BuiltinCommand {
        kind: CommandKind::Media("volume-0"),
        entrypoint: "volume-0",
        title: "Set Volume to 0%",
        subtitle: "Set system volume to 0%",
        keywords: &["audio", "sound", "volume"],
        icon: "speaker-off",
    },
    BuiltinCommand {
        kind: CommandKind::Media("toggle-mute"),
        entrypoint: "toggle-mute",
        title: "Toggle Mute",
        subtitle: "Mute or unmute system audio",
        keywords: &["audio", "sound", "volume", "mute", "unmute"],
        icon: "speaker-off",
    },
    // The system extension's other three (`system-extension.hpp`). Browse
    // Apps is `isDefaultDisabled`: see `BuiltinCommand::default_disabled`.
    BuiltinCommand {
        kind: CommandKind::BrowseApps,
        entrypoint: "browse-apps",
        title: "Browse Apps",
        subtitle: "Browse all applications that are installed on the system",
        keywords: &[],
        icon: "box",
    },
    BuiltinCommand {
        kind: CommandKind::SetDefaultTerminal,
        entrypoint: "set-default-terminal",
        title: "Set Default Terminal",
        subtitle: "Change the default system terminal",
        keywords: &[],
        icon: "terminal",
    },
    BuiltinCommand {
        kind: CommandKind::SetDefaultBrowser,
        entrypoint: "set-default-browser",
        title: "Set Default Browser",
        subtitle: "Change the default system web browser",
        keywords: &[],
        icon: "globe-01",
    },
    // `SearchTrayCommand`: the C++ core extension's, over the tray host.
    BuiltinCommand {
        kind: CommandKind::SearchTray,
        entrypoint: "search-tray",
        title: "Search Tray",
        subtitle: "Browse system tray items and trigger their menu actions",
        keywords: &["status", "notifier", "indicator"],
        icon: "app-window-list",
    },
    // `OpenSettingsCommand`: the C++ core extension's `settings`.
    BuiltinCommand {
        kind: CommandKind::OpenSettings,
        entrypoint: "settings",
        title: "Open Settings",
        subtitle: "Every setting of the launcher, its extensions and commands",
        keywords: &["preferences", "settings", "configure", "options"],
        icon: "cog",
    },
    // The default coding agent (compass#532); hidden until one is chosen.
    BuiltinCommand {
        kind: CommandKind::AskAgent,
        entrypoint: "ask-agent",
        title: "Ask Agent",
        subtitle: "Ask your coding agent",
        keywords: &["agent", "ai", "ask", "prompt", "assistant", "coding"],
        icon: "terminal",
    },
    BuiltinCommand {
        kind: CommandKind::OpenAgent,
        entrypoint: "open-agent",
        title: "Open Agent",
        subtitle: "Open your coding agent",
        keywords: &["agent", "ai", "assistant", "coding"],
        icon: "terminal",
    },
    // The C++ `VicinaeExtension`'s own commands, in its registration order.
    BuiltinCommand {
        kind: CommandKind::Compass("manage-fallback"),
        entrypoint: "manage-fallback",
        title: "Configure Fallback Commands",
        subtitle: "Configure what commands are to be presented as fallback options when nothing matches the search in the root search.",
        keywords: &[],
        icon: "undo",
    },
    BuiltinCommand {
        kind: CommandKind::Compass("list-extensions"),
        entrypoint: "list-extensions",
        title: "Show Installed Extensions",
        subtitle: "Show all third-party extensions that have been installed. This includes local extensions and those installed from the Vicinae Store and the Raycast Store.",
        keywords: &[],
        icon: "plug",
    },
    BuiltinCommand {
        kind: CommandKind::Compass("refresh-apps"),
        entrypoint: "refresh-apps",
        title: "Refresh Apps",
        subtitle: "Force a refresh of the application database. The database should normally automatically update itself on changes, but this can help working around some edge cases.",
        keywords: &[],
        icon: "redo",
    },
    BuiltinCommand {
        kind: CommandKind::Compass("report-bug"),
        entrypoint: "report-bug",
        title: "Report a Compass Bug",
        subtitle: "Open the Compass issue page with the relevant information pre-filled.",
        keywords: &["create issue"],
        icon: "bug",
    },
    BuiltinCommand {
        kind: CommandKind::Compass("sponsor"),
        entrypoint: "sponsor",
        title: "Sponsor Upstream Vicinae",
        subtitle: "Open the GitHub Sponsors page of Vicinae, the project Compass is built on",
        keywords: &["sponsor", "donate", "vicinae"],
        icon: "heart",
    },
    BuiltinCommand {
        kind: CommandKind::Compass("project-page"),
        entrypoint: "project-page",
        title: "Compass on GitHub",
        subtitle: "Open the Compass project page for help, releases and discussion.",
        keywords: &["help", "support", "github"],
        icon: "globe-01",
    },
    BuiltinCommand {
        kind: CommandKind::Compass("open-config-file"),
        entrypoint: "open-config-file",
        title: "Open Config File",
        subtitle: "Open the main Compass configuration file",
        keywords: &[],
        icon: "pencil",
    },
    BuiltinCommand {
        kind: CommandKind::Compass("open-default-config"),
        entrypoint: "open-default-config",
        title: "Open Default Config File",
        subtitle: "Open the default Compass configuration file",
        keywords: &[],
        icon: "pencil",
    },
    BuiltinCommand {
        kind: CommandKind::Compass("reload-scripts"),
        entrypoint: "reload-scripts",
        title: "Reload Script Directories",
        subtitle: "Reload script directories",
        keywords: &[],
        icon: "code",
    },
    BuiltinCommand {
        kind: CommandKind::Compass("show-logs"),
        entrypoint: "show-logs",
        title: "Show Log File",
        subtitle: "Open the Compass log file in your file browser",
        keywords: &[],
        icon: "paragraph",
    },
    BuiltinCommand {
        kind: CommandKind::Compass("search-builtin-icons"),
        entrypoint: "search-builtin-icons",
        title: "Search Builtin Icons",
        subtitle: "Search Compass's builtin set of icons",
        keywords: &[],
        icon: "box",
    },
    BuiltinCommand {
        kind: CommandKind::Compass("oauth-token-store"),
        entrypoint: "oauth-token-store",
        title: "Manage OAuth Token Sets",
        subtitle: "Manage OAuth token sets that have been saved by extensions providing OAuth integrations.",
        keywords: &[],
        icon: "key",
    },
    BuiltinCommand {
        kind: CommandKind::Compass("inspect-local-storage"),
        entrypoint: "inspect-local-storage",
        title: "Inspect Local Storage",
        subtitle: "Browse data stored in Compass's local storage. This includes data stored for builtin extensions as well as third-party extensions making use of the LocalStorage API.",
        keywords: &[],
        icon: "coin",
    },
];

/// The colour a builtin command's icon tile is filled with: the C++ command's
/// `setBackgroundTint`, a theme accent or the literal grey `(128, 132, 138)`
/// the media and default-app commands use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tile {
    /// `SemanticColor::Red`.
    Red,
    /// `SemanticColor::Orange`.
    Orange,
    /// `SemanticColor::Yellow`.
    Yellow,
    /// `SemanticColor::Green`.
    Green,
    /// `SemanticColor::Cyan`.
    Cyan,
    /// `SemanticColor::Blue`.
    Blue,
    /// `SemanticColor::Purple`.
    Purple,
    /// `SemanticColor::Accent` (`Omnicast::ACCENT_COLOR`).
    Accent,
    /// `QColor(128, 132, 138)`.
    Gray,
}

impl CommandKind {
    /// The tile behind the command's icon, as its C++ `iconUrl()` sets it.
    #[must_use]
    pub fn tile(self) -> Tile {
        match self {
            Self::ClipboardHistory | Self::RaycastStore => Tile::Red,
            Self::SearchFiles => Tile::Yellow,
            Self::SwitchWindows
            | Self::SwitchWorkspaces
            | Self::ToggleFullscreen
            | Self::ToggleFloating
            | Self::ToggleOverview
            | Self::CalculatorHistory
            | Self::RefreshExchangeRates => Tile::Blue,
            Self::CreateShortcut | Self::ManageShortcuts | Self::SetTheme => Tile::Purple,
            Self::CreateSnippet | Self::ManageSnippets | Self::BrowseFonts => Tile::Orange,
            Self::CreateExtension => Tile::Green,
            Self::RunProgram | Self::BrowseApps | Self::AskAgent | Self::OpenAgent => Tile::Cyan,
            Self::SearchEmojis
            | Self::ExtensionStore
            | Self::ScriptPermissions
            | Self::AiModels
            | Self::AiSearch
            | Self::SearchTray
            | Self::OpenSettings
            | Self::AiChat
            | Self::Compass(_) => Tile::Accent,
            Self::NowPlaying
            | Self::Media(_)
            | Self::SetDefaultBrowser
            | Self::SetDefaultTerminal => Tile::Gray,
            Self::Power(id) => match id {
                "power-off" | "logout" => Tile::Red,
                "soft-reboot" => Tile::Cyan,
                _ => Tile::Accent,
            },
        }
    }

    /// The small builtin icon drawn in the tile's corner, as the C++'s
    /// `setBadge`: a plus on the create commands, an arrow on the stores.
    #[must_use]
    pub fn badge(self) -> Option<&'static str> {
        match self {
            Self::CreateShortcut | Self::CreateSnippet | Self::CreateExtension => Some("plus"),
            Self::ExtensionStore | Self::RaycastStore => Some("arrow-down"),
            _ => None,
        }
    }
}

impl BuiltinCommand {
    /// The `commands:<entrypoint>` id that addresses it in root search, on the
    /// wire, and as its frecency key.
    #[must_use]
    pub fn id(&self) -> String {
        entrypoint_id(COMMANDS_PROVIDER_ID, self.entrypoint)
    }

    /// Whether the command is left out of the root list until the user
    /// enables it: `isDefaultDisabled`, which Browse Apps and the Vicinae
    /// extension's inspection commands set.
    #[must_use]
    pub fn default_disabled(&self) -> bool {
        matches!(
            self.kind,
            CommandKind::BrowseApps
                | CommandKind::Compass(
                    "search-builtin-icons" | "oauth-token-store" | "inspect-local-storage"
                )
        )
    }

    /// Its root-list row.
    #[must_use]
    pub fn root_item(&self) -> RootItem {
        RootItem {
            id: self.id(),
            title: self.title.to_owned(),
            unlocalized_title: None,
            subtitle: self.subtitle.to_owned(),
            keywords: self.keywords.iter().map(|&k| k.to_owned()).collect(),
            meta: RootItemMeta {
                provider_id: COMMANDS_PROVIDER_ID.to_owned(),
                enabled: !self.default_disabled(),
                ..RootItemMeta::default()
            },
        }
    }
}

/// The command a `commands:<entrypoint>` id names.
#[must_use]
pub fn by_id(id: &str) -> Option<&'static BuiltinCommand> {
    BUILTIN_COMMANDS.iter().find(|command| command.id() == id)
}

/// The C++ id of Search Files, which the default `fallbacks` list names.
pub const SEARCH_FILES_FALLBACK_ID: &str = "files:search";

/// The builtin command a `fallbacks` entry names, when it is one that can be
/// a fallback (`isFallback`): Search Files, by its C++ id or its Compass one.
#[must_use]
pub fn fallback(id: &str) -> Option<&'static BuiltinCommand> {
    let command = if id == SEARCH_FILES_FALLBACK_ID {
        BUILTIN_COMMANDS
            .iter()
            .find(|command| command.kind == CommandKind::SearchFiles)
    } else {
        by_id(id)
    }?;
    (command.kind == CommandKind::SearchFiles).then_some(command)
}

/// The C++ ids of the builtin commands a configuration is likely to name,
/// with the command each is here. The C++ addresses a builtin as
/// `<extension>:<command>` (`clipboard:history`), Compass as
/// `commands:<entrypoint>`; the default `favorites` list and a file written
/// by the C++ use the former.
pub const CPP_BUILTIN_IDS: &[(&str, CommandKind)] = &[
    ("clipboard:history", CommandKind::ClipboardHistory),
    ("files:search", CommandKind::SearchFiles),
    ("core:search-emojis", CommandKind::SearchEmojis),
    (
        "core:manage-fallback",
        CommandKind::Compass("manage-fallback"),
    ),
    (
        "core:list-extensions",
        CommandKind::Compass("list-extensions"),
    ),
    ("core:refresh-apps", CommandKind::Compass("refresh-apps")),
    ("core:report-bug", CommandKind::Compass("report-bug")),
    ("core:sponsor", CommandKind::Compass("sponsor")),
    // Compass has no Discord server; the C++ id opens its project page.
    (
        "core:join-discord-server",
        CommandKind::Compass("project-page"),
    ),
    (
        "core:open-config-file",
        CommandKind::Compass("open-config-file"),
    ),
    (
        "core:open-default-config",
        CommandKind::Compass("open-default-config"),
    ),
    (
        "core:reload-scripts",
        CommandKind::Compass("reload-scripts"),
    ),
    ("core:show-logs", CommandKind::Compass("show-logs")),
    (
        "core:search-builtin-icons",
        CommandKind::Compass("search-builtin-icons"),
    ),
    (
        "core:oauth-token-store",
        CommandKind::Compass("oauth-token-store"),
    ),
    (
        "core:inspect-local-storage",
        CommandKind::Compass("inspect-local-storage"),
    ),
];

/// The id Compass knows an entrypoint by: a C++ builtin's id becomes its
/// command's `commands:` id, and anything else is returned as it is.
#[must_use]
pub fn canonical_id(id: &str) -> String {
    CPP_BUILTIN_IDS
        .iter()
        .find(|(cpp, _)| *cpp == id)
        .and_then(|(_, kind)| {
            BUILTIN_COMMANDS
                .iter()
                .find(|command| command.kind == *kind)
        })
        .map_or_else(|| id.to_owned(), BuiltinCommand::id)
}

/// Whether running the command opens a view in the launcher, which is what
/// lets its alias and a space open it (`supportsAliasSpaceShortcut`, which
/// the C++ answers with `isView()`): a command that runs and hides has
/// nothing to show for it.
#[must_use]
pub fn opens_a_view(kind: CommandKind) -> bool {
    match kind {
        CommandKind::Power(_)
        | CommandKind::Media(_)
        | CommandKind::OpenAgent
        | CommandKind::ToggleFullscreen
        | CommandKind::ToggleFloating
        | CommandKind::ToggleOverview => false,
        CommandKind::Compass(id) => COMPASS_VIEWS.contains(&id),
        _ => true,
    }
}

/// Compass's own commands that open a view (`BuiltinViewCommand`);
/// the rest run and hide, or open something outside the launcher.
pub const COMPASS_VIEWS: &[&str] = &[
    "manage-fallback",
    "list-extensions",
    "search-builtin-icons",
    "oauth-token-store",
    "inspect-local-storage",
];

/// Where Sponsor Upstream Vicinae goes (`Omnicast::GH_SPONSOR_LINK`).
pub const SPONSOR_URL: &str = crate::tray::SPONSOR_URL;

/// Where Compass on GitHub goes. The C++ command it replaces opened
/// `Omnicast::DISCORD_INVITE_LINK`, upstream Vicinae's Discord.
pub const PROJECT_URL: &str = crate::tray::PROJECT_URL;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cpp_builtin_id_names_its_compass_command_and_others_are_kept() {
        assert_eq!(
            canonical_id("clipboard:history"),
            "commands:clipboard-history"
        );
        assert_eq!(canonical_id("core:search-emojis"), "commands:search-emojis");
        assert_eq!(canonical_id("applications:firefox"), "applications:firefox");
        for (_, kind) in CPP_BUILTIN_IDS {
            assert!(BUILTIN_COMMANDS.iter().any(|command| command.kind == *kind));
        }
    }

    #[test]
    fn the_power_commands_are_the_power_catalogue_in_order() {
        let power: Vec<&str> = BUILTIN_COMMANDS
            .iter()
            .filter_map(|c| match c.kind {
                CommandKind::Power(id) => Some(id),
                _ => None,
            })
            .collect();
        let catalogue: Vec<&str> = power_commands::COMMANDS.iter().map(|c| c.id).collect();
        assert_eq!(power, catalogue);
    }

    #[test]
    fn the_media_commands_are_ones_the_media_extension_registers() {
        let registered = crate::media_commands::registered_commands(true);
        for command in BUILTIN_COMMANDS {
            if let CommandKind::Media(id) = command.kind {
                assert_eq!(id, command.entrypoint);
                assert!(registered.iter().any(|r| r == id), "{id}");
            }
        }
    }

    #[test]
    fn search_files_is_the_one_fallback_by_either_id() {
        assert_eq!(
            fallback("files:search").map(|c| c.kind),
            Some(CommandKind::SearchFiles)
        );
        assert_eq!(
            fallback("commands:search-files").map(|c| c.kind),
            Some(CommandKind::SearchFiles)
        );
        assert_eq!(fallback("commands:clipboard-history"), None);
        assert_eq!(fallback("nothing:here"), None);
    }

    #[test]
    fn ids_are_unique_and_round_trip() {
        let mut ids: Vec<String> = BUILTIN_COMMANDS.iter().map(BuiltinCommand::id).collect();
        for id in &ids {
            assert_eq!(
                by_id(id).map(BuiltinCommand::id).as_deref(),
                Some(id.as_str())
            );
        }
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), BUILTIN_COMMANDS.len());
        assert_eq!(
            by_id("commands:clipboard-history").map(|c| c.kind),
            Some(CommandKind::ClipboardHistory)
        );
        assert!(by_id("applications:clipboard-history").is_none());
    }

    #[test]
    fn each_command_keeps_the_cpps_tile_and_badge() {
        let tile = |id: &str| by_id(id).map(|c| c.kind.tile());
        assert_eq!(tile("commands:clipboard-history"), Some(Tile::Red));
        assert_eq!(tile("commands:search-files"), Some(Tile::Yellow));
        assert_eq!(tile("commands:manage-snippets"), Some(Tile::Orange));
        assert_eq!(tile("commands:set-theme"), Some(Tile::Purple));
        assert_eq!(tile("commands:browse-apps"), Some(Tile::Cyan));
        assert_eq!(tile("commands:set-default-browser"), Some(Tile::Gray));
        assert_eq!(CommandKind::Power("power-off").tile(), Tile::Red);
        assert_eq!(CommandKind::Power("lock").tile(), Tile::Accent);
        assert_eq!(CommandKind::Power("soft-reboot").tile(), Tile::Cyan);
        assert_eq!(CommandKind::CreateSnippet.badge(), Some("plus"));
        assert_eq!(CommandKind::ExtensionStore.badge(), Some("arrow-down"));
        assert_eq!(CommandKind::ManageSnippets.badge(), None);
        for command in BUILTIN_COMMANDS {
            if let Some(badge) = command.kind.badge() {
                assert!(crate::builtin_icon::is_builtin(badge), "{badge}");
            }
        }
    }

    #[test]
    fn compass_own_commands_keep_their_cpp_ids() {
        for id in [
            "manage-fallback",
            "list-extensions",
            "refresh-apps",
            "report-bug",
            "sponsor",
            "project-page",
            "open-config-file",
            "open-default-config",
            "reload-scripts",
            "show-logs",
            "search-builtin-icons",
            "oauth-token-store",
            "inspect-local-storage",
        ] {
            let command = by_id(&format!("commands:{id}")).expect(id);
            assert_eq!(command.kind, CommandKind::Compass(id));
            // The one command Compass replaced keeps the C++ id it stands in for.
            let cpp = if id == "project-page" {
                "join-discord-server"
            } else {
                id
            };
            assert_eq!(canonical_id(&format!("core:{cpp}")), command.id());
            assert_eq!(command.kind.tile(), Tile::Accent);
            assert_eq!(opens_a_view(command.kind), COMPASS_VIEWS.contains(&id));
        }
        for id in [
            "commands:search-builtin-icons",
            "commands:oauth-token-store",
            "commands:inspect-local-storage",
        ] {
            assert!(by_id(id).unwrap().default_disabled(), "{id}");
        }
        assert!(
            !by_id("commands:manage-fallback")
                .unwrap()
                .default_disabled()
        );
    }

    #[test]
    fn every_icon_is_a_real_builtin_icon() {
        for command in BUILTIN_COMMANDS {
            assert!(
                crate::builtin_icon::is_builtin(command.icon),
                "{} names an icon that does not exist: {}",
                command.title,
                command.icon
            );
        }
    }
}
