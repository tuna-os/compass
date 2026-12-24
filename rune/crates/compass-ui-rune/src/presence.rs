//! Whether the launcher is on screen, and what the engine is told about it.
//!
//! The decisions of a resident window, without the window: events in, the
//! surface changes and answers they call for out. [`crate::window`] carries
//! them out on a Rune overlay.
//!
//! The engine sends one command and waits for its answer before the next
//! (`compass::window`), so a command left without an answer hangs it, and an
//! extra answer is taken for the next command's. Hence the property the tests
//! hold: every command is answered exactly once, with the state the window
//! ended in.
//!
//! Show and hide are not answered when asked for but when the compositor has
//! done them, because hiding on Wayland destroys the surface and showing makes
//! a new one (ADR-0015).
//!
//! That news can be late: a launcher hidden and summoned again before the
//! compositor has caught up still hears about its earlier surface. So every
//! show is numbered, and news carries the number of the show it is about.

use compass_ui::{UiCommand, UiOutcome};

/// Something that happened to the launcher.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// The engine sent a command.
    Command(UiCommand),
    /// The person dismissed the launcher.
    Escape,
    /// A frame of this show's surface reached the screen.
    Presented(u64),
    /// This show's surface is gone.
    Hidden(u64),
    /// The surface could not be shown, or went without being asked to.
    Lost(String),
    /// The engine hung up.
    EngineDisconnected,
}

/// Something the window has to do about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Put the surface on screen, with the keyboard, as the show of this number.
    Show(u64),
    /// Take this show's surface off the screen.
    Hide(u64),
    /// Answer the engine.
    Report(UiOutcome),
    /// End the process.
    Quit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Surface {
    Hidden,
    /// Asked for, nothing on screen yet.
    Opening,
    Shown,
    /// Asked to go, not gone yet.
    Closing,
}

/// The launcher's place on screen, and the answer it owes the engine.
#[derive(Debug, Clone)]
pub struct Presence {
    surface: Surface,
    /// The number of the latest show.
    show: u64,
    /// A show or hide the engine is waiting on.
    owes_answer: bool,
    /// Without an engine nothing can show a hidden launcher again.
    driven: bool,
    exit_on_disconnect: bool,
}

impl Presence {
    /// A hidden launcher. `driven` is whether an engine is attached, and
    /// `exit_on_disconnect` whether the launcher ends with it.
    #[must_use]
    pub const fn new(driven: bool, exit_on_disconnect: bool) -> Self {
        Self {
            surface: Surface::Hidden,
            show: 0,
            owes_answer: false,
            driven,
            exit_on_disconnect,
        }
    }

    /// Whether the launcher is on screen or on its way there.
    #[must_use]
    pub const fn is_visible(&self) -> bool {
        matches!(self.surface, Surface::Opening | Surface::Shown)
    }

    /// Whether the launcher is visible, or about to be, through this show.
    #[must_use]
    pub const fn is_visible_since(&self, show: u64) -> bool {
        self.is_visible() && self.show == show
    }

    /// Puts the launcher on screen without the engine asking, as at start.
    #[must_use]
    pub fn open(&mut self) -> Vec<Action> {
        if self.is_visible() {
            return Vec::new();
        }
        self.surface = Surface::Opening;
        self.show += 1;
        vec![Action::Show(self.show)]
    }

    /// What `event` calls for, in order.
    #[must_use]
    pub fn on(&mut self, event: Event) -> Vec<Action> {
        match event {
            Event::Command(command) => self.obey(&command),
            Event::Escape if !self.driven => vec![Action::Quit],
            Event::Escape => self.close(),
            Event::Presented(show) if self.surface == Surface::Opening && show == self.show => {
                self.settle(Surface::Shown, UiOutcome::Shown)
            }
            Event::Hidden(show) if self.surface == Surface::Closing && show == self.show => {
                self.settle(Surface::Hidden, UiOutcome::Hidden)
            }
            // About a surface that has since been replaced or let go.
            Event::Presented(_) | Event::Hidden(_) => Vec::new(),
            // Nothing could show it again.
            Event::Lost(_) if !self.driven => vec![Action::Quit],
            Event::Lost(_) if self.surface == Surface::Closing => {
                self.settle(Surface::Hidden, UiOutcome::Hidden)
            }
            Event::Lost(reason) => self.settle(Surface::Hidden, UiOutcome::Failed(reason)),
            Event::EngineDisconnected if self.exit_on_disconnect => vec![Action::Quit],
            Event::EngineDisconnected => {
                self.owes_answer = false;
                Vec::new()
            }
        }
    }

    fn obey(&mut self, command: &UiCommand) -> Vec<Action> {
        match command {
            UiCommand::Show => self.summon(),
            UiCommand::Hide => self.hide(),
            UiCommand::Toggle if self.is_visible() => self.hide(),
            UiCommand::Toggle => self.summon(),
            UiCommand::Describe => vec![Action::Report(if self.is_visible() {
                UiOutcome::Shown
            } else {
                UiOutcome::Hidden
            })],
            UiCommand::Dmenu(_) => not_ported("show a dmenu list"),
            UiCommand::Launch(_) => not_ported("open what an extension launched"),
            UiCommand::Deeplink(_) => not_ported("open links"),
            UiCommand::Hud { .. } => not_ported("show the HUD"),
            UiCommand::Failure { .. } => not_ported("show a failed command"),
        }
    }

    fn summon(&mut self) -> Vec<Action> {
        if self.surface == Surface::Shown {
            return vec![Action::Report(UiOutcome::Shown)];
        }
        self.owes_answer = true;
        self.open()
    }

    fn hide(&mut self) -> Vec<Action> {
        if self.surface == Surface::Hidden {
            return vec![Action::Report(UiOutcome::Hidden)];
        }
        self.owes_answer = true;
        self.close()
    }

    fn close(&mut self) -> Vec<Action> {
        if !self.is_visible() {
            return Vec::new();
        }
        self.surface = Surface::Closing;
        vec![Action::Hide(self.show)]
    }

    /// The surface reached `surface`; the engine hears `outcome` if it waits.
    fn settle(&mut self, surface: Surface, outcome: UiOutcome) -> Vec<Action> {
        self.surface = surface;
        if std::mem::take(&mut self.owes_answer) {
            vec![Action::Report(outcome)]
        } else {
            Vec::new()
        }
    }
}

fn not_ported(what: &str) -> Vec<Action> {
    vec![Action::Report(UiOutcome::Failed(format!(
        "the Rune launcher cannot {what} yet"
    )))]
}
