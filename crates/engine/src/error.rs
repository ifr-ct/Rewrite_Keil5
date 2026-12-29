use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ErrorCode {
    FwMismatch,
    SymbolAmbiguous,
    StaleSample,
    WriteUnknown,
    HaltDetected,
    Unauthorized,
    GrantExpired,
    GrantAlreadyUsed,
    OutOfRange,
    StepLimitExceeded,
    InvalidFloat,
    UnalignedWrite,
    ForbiddenMemoryRegion,
    SessionStale,
    ProbeDisconnected,
    UnsupportedLiveAttach,
    BuildFailed,
    AmbiguousArtifact,
    RegisterSideEffect,
    Cancelled,
    CoopBusy,
    CoopRejected,
    CoopTimeout,
    InvalidInput,
    NotFound,
    IoError,
    Internal,
}

impl ErrorCode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::FwMismatch => "FW_MISMATCH",
            Self::SymbolAmbiguous => "SYMBOL_AMBIGUOUS",
            Self::StaleSample => "STALE_SAMPLE",
            Self::WriteUnknown => "WRITE_UNKNOWN",
            Self::HaltDetected => "HALT_DETECTED",
            Self::Unauthorized => "UNAUTHORIZED",
            Self::GrantExpired => "GRANT_EXPIRED",
            Self::GrantAlreadyUsed => "GRANT_ALREADY_USED",
            Self::OutOfRange => "OUT_OF_RANGE",
            Self::StepLimitExceeded => "STEP_LIMIT_EXCEEDED",
            Self::InvalidFloat => "INVALID_FLOAT",
            Self::UnalignedWrite => "UNALIGNED_WRITE",
            Self::ForbiddenMemoryRegion => "FORBIDDEN_MEMORY_REGION",
            Self::SessionStale => "SESSION_STALE",
            Self::ProbeDisconnected => "PROBE_DISCONNECTED",
            Self::UnsupportedLiveAttach => "UNSUPPORTED_LIVE_ATTACH",
            Self::BuildFailed => "BUILD_FAILED",
            Self::AmbiguousArtifact => "AMBIGUOUS_ARTIFACT",
            Self::RegisterSideEffect => "REGISTER_SIDE_EFFECT",
            Self::Cancelled => "CANCELLED",
            Self::CoopBusy => "COOP_BUSY",
            Self::CoopRejected => "COOP_REJECTED",
            Self::CoopTimeout => "COOP_TIMEOUT",
            Self::InvalidInput => "INVALID_INPUT",
            Self::NotFound => "NOT_FOUND",
            Self::IoError => "IO_ERROR",
            Self::Internal => "INTERNAL",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureStage {
    ProjectInspect,
    Build,
    SymbolResolve,
    ProbeConnect,
    IdentityVerify,
    Authorization,
    PreWriteCheck,
    BusRead,
    BusWrite,
    ReadbackVerify,
    FirmwareCommit,
    FlashPlan,
    FlashApply,
    RegisterGuard,
    Ipc,
    Mcp,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McuError {
    pub code: ErrorCode,
    pub stage: FailureStage,
    pub message: String,
    pub retryable: bool,
    pub next_step: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details: Option<serde_json::Value>,
}

impl McuError {
    pub fn new(
        code: ErrorCode,
        stage: FailureStage,
        message: impl Into<String>,
        retryable: bool,
        next_step: impl Into<String>,
    ) -> Self {
        Self {
            code,
            stage,
            message: message.into(),
            retryable,
            next_step: next_step.into(),
            details: None,
        }
    }

    pub fn with_details(mut self, details: serde_json::Value) -> Self {
        self.details = Some(details);
        self
    }

    pub fn io(stage: FailureStage, err: impl fmt::Display) -> Self {
        Self::new(
            ErrorCode::IoError,
            stage,
            err.to_string(),
            false,
            "Check file path, permissions, and device state.",
        )
    }
}

impl fmt::Display for McuError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "[{} @ {:?}] {} (next: {})",
            self.code.as_str(),
            self.stage,
            self.message,
            self.next_step
        )
    }
}

impl std::error::Error for McuError {}

pub type McuResult<T> = Result<T, McuError>;
