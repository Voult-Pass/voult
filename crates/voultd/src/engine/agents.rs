//! The list of sign-ins that agents asked for. It names sites, so it is sealed
//! under the local root like a notice, and stays on this computer.

use voult_proto::app::AgentLogEntry;

use super::Engine;

const NAME: &str = "agent-log";
const KEPT: usize = 100;

impl Engine {
    /// Newest first.
    pub(super) fn agent_log(&mut self) -> Vec<AgentLogEntry> {
        self.sealed(NAME).unwrap_or_default()
    }

    /// Dropped while locked: there is no key to write it with.
    pub(super) fn sign_in_ended(&mut self, entry: AgentLogEntry) {
        if self.open().is_err() {
            return;
        }
        let mut log = self.agent_log();
        log.insert(0, entry);
        log.truncate(KEPT);
        // A failure was logged there, and nothing depends on the list.
        let _ = self.put_sealed(NAME, &log);
    }
}
