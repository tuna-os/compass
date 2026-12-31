//! The default coding agent's backend types (compass#532).

/// What the person allowed the default agent to do, for
/// [`super::ApplicationBackend::run_agent`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentConsent {
    /// Nothing asked yet: run only with a kept "Always Allow".
    Remembered,
    /// Allow Once.
    Once,
    /// Always Allow, kept and revocable in Script Permissions.
    Always,
}

/// What asking to open the default agent came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentRun {
    /// It opened.
    Started,
    /// The person has not allowed it yet: ask, then ask again with the answer.
    ConsentNeeded {
        /// The agent's name.
        name: String,
        /// What would run on the host.
        program: String,
    },
}
