use mcu_engine::{BreakpointSpec, FlashOptions, McuError, TraceConfig, TuneMode};
use serde::{Deserialize, Serialize};
use serde_json::Value;

fn default_trace_limit() -> usize {
    200
}

fn default_recent_recordings() -> usize {
    20
}

fn default_true_bool() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum IpcRequest {
    Ping,
    LiveOpen {
        elf_path: String,
        probe_serial: String,
        chip: String,
        whitelist_path: Option<String>,
        session_id: Option<String>,
        #[serde(default)]
        halt_on_connect: bool,
        #[serde(default = "default_true_bool")]
        reset_on_connect: bool,
    },
    LiveStatus {
        session_id: Option<String>,
    },
    LiveList,
    LiveClose {
        session_id: Option<String>,
    },
    PollOnce {
        session_id: Option<String>,
        vars: Vec<String>,
    },
    WatchSummary {
        session_id: Option<String>,
    },
    TunePropose {
        request_id: String,
        session_id: Option<String>,
        variable: String,
        expect_raw_bits: Option<u32>,
        expect_value: Option<f64>,
        new_value: f64,
        mode: TuneMode,
        operator: String,
        ttl_ms: Option<u64>,
        #[serde(default)]
        operating_mode: Option<String>,
    },
    TuneApply {
        request_id: String,
        session_id: Option<String>,
        variable: String,
        expect_raw_bits: Option<u32>,
        expect_value: Option<f64>,
        new_value: f64,
        mode: TuneMode,
        operator: String,
        grant_id: Option<String>,
        require_grant: bool,
        #[serde(default)]
        operating_mode: Option<String>,
    },
    AuthList,
    AuthApprove {
        grant_id: String,
        approver: String,
    },
    AuthDeny {
        grant_id: String,
        approver: String,
    },
    ProjectInspect {
        path: String,
        target: Option<String>,
        #[serde(default)]
        enforce_workspace: bool,
        #[serde(default)]
        client_workspace: Option<String>,
    },
    BuildPropose {
        project_path: String,
        target_or_preset: String,
        operator: String,
        ttl_ms: Option<u64>,
        #[serde(default)]
        client_workspace: Option<String>,
    },
    BuildRun {
        project_path: String,
        target_or_preset: String,
        grant_id: String,
        #[serde(default)]
        client_workspace: Option<String>,
    },
    RegisterDescribe {
        svd_path: String,
        peripheral: String,
        register: String,
    },
    RegisterRead {
        session_id: Option<String>,
        svd_path: String,
        peripheral: String,
        register: String,
        is_polling: bool,
    },
    RegisterProposeWrite {
        session_id: Option<String>,
        svd_path: String,
        peripheral: String,
        register: String,
        mask: u32,
        value: u32,
        operator: String,
        ttl_ms: Option<u64>,
    },
    RegisterWrite {
        session_id: Option<String>,
        svd_path: String,
        peripheral: String,
        register: String,
        mask: u32,
        value: u32,
        #[serde(default)]
        grant_id: Option<String>,
        #[serde(default)]
        require_grant: bool,
    },
    WhitelistInfo {
        session_id: Option<String>,
    },
    HistoryDump {
        session_id: Option<String>,
        limit: usize,
    },
    DebugState {
        session_id: Option<String>,
    },
    DebugHalt {
        session_id: Option<String>,
    },
    DebugReset {
        session_id: Option<String>,
        #[serde(default = "default_true_ipc")]
        halt: bool,
    },
    DebugContinue {
        session_id: Option<String>,
    },
    DebugStep {
        session_id: Option<String>,
    },
    DebugStepIn {
        session_id: Option<String>,
        #[serde(default)]
        source_level: bool,
    },
    DebugStepOver {
        session_id: Option<String>,
    },
    DebugStepOut {
        session_id: Option<String>,
    },
    DebugRunToLine {
        session_id: Option<String>,
        file: String,
        line: u32,
    },
    DebugBreakpointSet {
        session_id: Option<String>,
        address: u64,
    },
    DebugBreakpointClear {
        session_id: Option<String>,
        address: u64,
    },
    DebugSourceBreakpointSet {
        session_id: Option<String>,
        file: String,
        line: u32,
    },
    DebugSourceBreakpointClear {
        session_id: Option<String>,
        file: String,
        line: u32,
    },
    DebugBreakpointUpsert {
        session_id: Option<String>,
        spec: BreakpointSpec,
    },
    DebugBreakpointToggle {
        session_id: Option<String>,
        id: u64,
        enabled: bool,
    },
    DebugBreakpointRemove {
        session_id: Option<String>,
        id: Option<u64>,
        address: Option<u64>,
        #[serde(default)]
        clear_all: bool,
    },
    DebugDisassemble {
        session_id: Option<String>,
        address: Option<u64>,
        count: usize,
    },
    DebugReadMemory {
        session_id: Option<String>,
        address: u64,
        length: usize,
    },
    MemoryReadSafe {
        session_id: Option<String>,
        address: u64,
        length: usize,
    },
    DebugWriteVariable {
        session_id: Option<String>,
        variable: String,
        new_value: f64,
    },
    FlashPlan {
        elf_path: String,
        probe_serial: String,
        chip: String,
        #[serde(default)]
        options: FlashOptions,
    },
    FlashPropose {
        elf_path: String,
        probe_serial: String,
        chip: String,
        #[serde(default)]
        options: FlashOptions,
        operator: String,
        ttl_ms: Option<u64>,
    },
    FlashApply {
        elf_path: String,
        probe_serial: String,
        chip: String,
        #[serde(default)]
        options: FlashOptions,
        operator: String,
        #[serde(default)]
        grant_id: Option<String>,
        #[serde(default)]
        require_grant: bool,
        #[serde(default)]
        confirm: bool,
    },
    TraceStart {
        session_id: Option<String>,
        config: TraceConfig,
    },
    TraceStop {
        session_id: Option<String>,
    },
    TracePoll {
        session_id: Option<String>,
        #[serde(default)]
        after_seq: u64,
        #[serde(default)]
        port_filter: Option<u8>,
        #[serde(default = "default_trace_limit")]
        limit: usize,
    },
    TraceClear {
        session_id: Option<String>,
    },
    DbgConfRun {
        session_id: Option<String>,
        path: String,
        chip: String,
        #[serde(default)]
        stop_on_error: bool,
        #[serde(default)]
        dry_run: bool,
    },
    FlashErase {
        probe_serial: String,
        chip: String,
        #[serde(default)]
        confirm: bool,
    },
    FlashUv4 {
        project_path: String,
        #[serde(default)]
        target: Option<String>,
        #[serde(default)]
        probe_serial: Option<String>,
        #[serde(default)]
        confirm: bool,
    },
    FlashProgress,
    ScopeStatus {
        #[serde(default = "default_recent_recordings")]
        recent_limit: usize,
    },
    ScopeCapture {
        #[serde(default)]
        channels: Option<Vec<String>>,
        duration_ms: u64,
        #[serde(default)]
        sample_preview_limit: usize,
    },
    ScopeMeasure {
        #[serde(default)]
        record_id: Option<String>,
        #[serde(default)]
        csv_path: Option<String>,
        #[serde(default)]
        channels: Option<Vec<String>>,
        #[serde(default)]
        t_start_ms: Option<f64>,
        #[serde(default)]
        t_end_ms: Option<f64>,
        #[serde(default)]
        reference_channel: Option<String>,
        #[serde(default)]
        baseline_value: Option<f64>,
        #[serde(default)]
        target_value: Option<f64>,
        #[serde(default)]
        sample_limit: usize,
        #[serde(default)]
        client_workspace: Option<String>,
    },
    // Local-only daemon/CLI/test control ops (never exposed via MCP).
    ScopeSetChannels {
        channels: Vec<mcu_telemetry::TelemetryChannel>,
    },
    ScopeSetFingerprint {
        fingerprint: Option<u32>,
    },
    ScopeConnect {
        source: String,
        #[serde(default)]
        port: Option<String>,
        #[serde(default = "default_scope_baud")]
        baud: u32,
        #[serde(default = "default_scope_mode")]
        mode: String,
        #[serde(default = "default_scope_channels")]
        channel_count: usize,
        #[serde(default = "default_scope_demo_hz")]
        demo_hz: u32,
        #[serde(default)]
        udp_bind: Option<String>,
        #[serde(default)]
        udp_remote: Option<String>,
    },
    ScopeDisconnect,
    Shutdown,
}

fn default_scope_baud() -> u32 {
    921_600
}
fn default_scope_mode() -> String {
    "passive".into()
}
fn default_scope_channels() -> usize {
    1
}
fn default_scope_demo_hz() -> u32 {
    100
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IpcResponse {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<McuError>,
}

impl IpcResponse {
    pub fn ok(data: impl Serialize) -> Self {
        Self {
            ok: true,
            data: serde_json::to_value(data).ok(),
            error: None,
        }
    }

    pub fn err(error: McuError) -> Self {
        Self {
            ok: false,
            data: None,
            error: Some(error),
        }
    }
}

fn default_true_ipc() -> bool {
    true
}

pub fn default_pipe_name() -> String {
    let user = std::env::var("USERNAME")
        .or_else(|_| std::env::var("USER"))
        .unwrap_or_else(|_| "local".into());
    let clean: String = user
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .collect();
    format!(r"\\.\pipe\rust-mcu-studio-{clean}")
}
