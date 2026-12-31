//! Now Playing's backend types.

/// One running media player, as Now Playing lists it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MediaPlayerRow {
    /// Its bus name.
    pub id: String,
    /// What it calls itself.
    pub identity: String,
    /// Its desktop entry id, when it names one.
    pub app_id: String,
    /// The current track's title.
    pub title: String,
    /// The current track's artists.
    pub artist: String,
    /// Whether it is playing.
    pub playing: bool,
    /// Whether it is paused.
    pub paused: bool,
    /// Whether it has a next track.
    pub can_go_next: bool,
    /// Whether it has a previous track.
    pub can_go_previous: bool,
}

/// What Now Playing asks a player to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaAction {
    /// Toggle playback.
    PlayPause,
    /// Skip to the next track.
    Next,
    /// Go back to the previous track.
    Previous,
}
