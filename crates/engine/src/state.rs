use crate::error::{ErrorCode, FailureStage, McuError, McuResult};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionState {
    Disconnected,
    Identified,
    LiveReadOnly,
    LiveTuneAuthorized,
    HaltedDebug,
    Flashing,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionMachine {
    state: SessionState,
    generation: u64,
    halt_reason: Option<String>,
    sampling_active: bool,
    pending_writes: usize,
}

impl Default for SessionMachine {
    fn default() -> Self {
        Self::new()
    }
}

impl SessionMachine {
    pub fn new() -> Self {
        Self::with_initial_generation(0)
    }

    pub fn with_initial_generation(generation: u64) -> Self {
        Self {
            state: SessionState::Disconnected,
            generation,
            halt_reason: None,
            sampling_active: false,
            pending_writes: 0,
        }
    }

    pub fn state(&self) -> SessionState {
        self.state
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn halt_reason(&self) -> Option<&str> {
        self.halt_reason.as_deref()
    }

    pub fn mark_identified(&mut self) {
        self.generation = self.generation.saturating_add(1);
        self.halt_reason = None;
        self.state = SessionState::Identified;
    }

    pub fn enter_live_read_only(&mut self) -> McuResult<()> {
        match self.state {
            SessionState::Identified | SessionState::LiveTuneAuthorized | SessionState::LiveReadOnly => {
                self.state = SessionState::LiveReadOnly;
                Ok(())
            }
            other => Err(McuError::new(
                ErrorCode::SessionStale,
                FailureStage::ProbeConnect,
                format!("Cannot enter LiveReadOnly from {other:?}"),
                false,
                "Reconnect and verify board identity first.",
            )),
        }
    }

    pub fn authorize_tune(&mut self) -> McuResult<()> {
        match self.state {
            SessionState::LiveReadOnly | SessionState::LiveTuneAuthorized => {
                if self.halt_reason.is_some() {
                    return Err(McuError::new(
                        ErrorCode::HaltDetected,
                        FailureStage::Authorization,
                        "Core is halted; tuning authorization denied.",
                        false,
                        "Inspect target halt cause before reconnecting.",
                    ));
                }
                self.state = SessionState::LiveTuneAuthorized;
                Ok(())
            }
            other => Err(McuError::new(
                ErrorCode::Unauthorized,
                FailureStage::Authorization,
                format!("Cannot authorize tuning from {other:?}"),
                false,
                "Open a verified Live session first.",
            )),
        }
    }

    pub fn revoke_tune(&mut self) {
        if self.state == SessionState::LiveTuneAuthorized {
            self.state = SessionState::LiveReadOnly;
        }
        self.pending_writes = 0;
    }

    pub fn can_tune(&self) -> bool {
        self.state == SessionState::LiveTuneAuthorized && self.halt_reason.is_none()
    }

    pub fn set_sampling_active(&mut self, active: bool) {
        self.sampling_active = active;
    }

    pub fn set_pending_writes(&mut self, count: usize) {
        self.pending_writes = count;
    }

    pub fn enter_flashing(&mut self) -> McuResult<()> {
        if self.sampling_active {
            return Err(McuError::new(
                ErrorCode::InvalidInput,
                FailureStage::FlashApply,
                "Cannot enter Flashing while sampling is active.",
                false,
                "Stop sampling, clear pending writes, and revoke grants first.",
            ));
        }
        if self.pending_writes > 0 {
            return Err(McuError::new(
                ErrorCode::InvalidInput,
                FailureStage::FlashApply,
                "Cannot enter Flashing with pending write queue.",
                false,
                "Clear pending writes before flashing.",
            ));
        }
        self.revoke_tune();
        self.generation = self.generation.saturating_add(1);
        self.state = SessionState::Flashing;
        Ok(())
    }

    pub fn finish_flashing(&mut self) {
        self.generation = self.generation.saturating_add(1);
        self.halt_reason = None;
        self.state = SessionState::Identified;
    }

    pub fn enter_halted_debug(&mut self) {
        self.sampling_active = false;
        self.pending_writes = 0;
        self.state = SessionState::HaltedDebug;
    }

    pub fn exit_halted_debug(&mut self) {
        if self.state == SessionState::HaltedDebug {
            self.halt_reason = None;
            self.state = SessionState::LiveReadOnly;
        }
    }

    pub fn report_unexpected_halt(&mut self, reason: impl Into<String>) {
        self.halt_reason = Some(reason.into());
        self.sampling_active = false;
        self.pending_writes = 0;
        if self.state == SessionState::LiveTuneAuthorized {
            self.state = SessionState::LiveReadOnly;
        }
    }

    pub fn disconnect(&mut self) {
        self.generation = self.generation.saturating_add(1);
        self.sampling_active = false;
        self.pending_writes = 0;
        self.state = SessionState::Disconnected;
    }

    pub fn invalidate_for_firmware_or_reset(&mut self) {
        self.generation = self.generation.saturating_add(1);
        self.sampling_active = false;
        self.pending_writes = 0;
        self.halt_reason = None;
        self.state = SessionState::Disconnected;
    }

    pub fn begin_cpu_reset(&mut self) {
        self.generation = self.generation.saturating_add(1);
        self.sampling_active = false;
        self.pending_writes = 0;
        self.halt_reason = None;
        if self.state == SessionState::LiveTuneAuthorized {
            self.state = SessionState::LiveReadOnly;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_transitions_and_generation_bump() {
        let mut sm = SessionMachine::new();
        assert_eq!(sm.state(), SessionState::Disconnected);
        assert_eq!(sm.generation(), 0);
        assert!(sm.authorize_tune().is_err());

        sm.mark_identified();
        assert_eq!(sm.generation(), 1);
        sm.enter_live_read_only().unwrap();
        sm.authorize_tune().unwrap();
        assert!(sm.can_tune());

        sm.set_sampling_active(true);
        assert!(sm.enter_flashing().is_err());

        sm.set_sampling_active(false);
        sm.enter_flashing().unwrap();
        assert_eq!(sm.state(), SessionState::Flashing);
        assert!(!sm.can_tune());
        assert_eq!(sm.generation(), 2);

        sm.finish_flashing();
        assert_eq!(sm.generation(), 3);
        sm.enter_live_read_only().unwrap();
        sm.authorize_tune().unwrap();
        sm.report_unexpected_halt("breakpoint");
        assert!(!sm.can_tune());
        assert_eq!(sm.state(), SessionState::LiveReadOnly);
        assert_eq!(sm.halt_reason(), Some("breakpoint"));

        sm.mark_identified();
        sm.enter_live_read_only().unwrap();
        sm.authorize_tune().unwrap();
        assert!(sm.can_tune());
        let gen_before_reset = sm.generation();
        sm.set_sampling_active(true);
        sm.set_pending_writes(2);
        sm.begin_cpu_reset();
        assert_eq!(sm.generation(), gen_before_reset + 1);
        assert!(!sm.can_tune());
        assert_eq!(sm.state(), SessionState::LiveReadOnly);
        assert!(sm.halt_reason().is_none());
    }
}
