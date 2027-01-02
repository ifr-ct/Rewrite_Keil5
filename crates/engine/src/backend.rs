use crate::error::{ErrorCode, FailureStage, McuError, McuResult};
use crate::model::CoreRegisters;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

fn default_true_bool() -> bool {
    true
}

fn default_core_clock_hz() -> u32 {
    480_000_000
}

fn default_swo_baud_hz() -> u32 {
    2_000_000
}

fn default_swo_mode() -> String {
    "uart".into()
}

fn default_itm_mask() -> u32 {
    0xFFFF_FFFF
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FlashEraseMode {
    #[default]
    EraseSectors,
    EraseFullChip,
    DoNotErase,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FlashOptions {
    #[serde(default = "default_true_bool")]
    pub verify: bool,
    #[serde(default)]
    pub preverify: bool,
    #[serde(default = "default_true_bool")]
    pub reset_and_run: bool,
    #[serde(default)]
    pub erase_mode: FlashEraseMode,
    #[serde(default)]
    pub flm_path: Option<String>,
    #[serde(default)]
    pub ram_start: Option<u64>,
    #[serde(default)]
    pub ram_size: Option<u64>,
    #[serde(default)]
    pub dbgconf_path: Option<String>,
    #[serde(default)]
    pub dbgconf_stop_on_error: bool,
    #[serde(default)]
    pub protocol: Option<String>,
    #[serde(default)]
    pub speed_khz: Option<u32>,
}

impl Default for FlashOptions {
    fn default() -> Self {
        Self {
            verify: true,
            preverify: false,
            reset_and_run: true,
            erase_mode: FlashEraseMode::EraseSectors,
            flm_path: None,
            ram_start: None,
            ram_size: None,
            dbgconf_path: None,
            dbgconf_stop_on_error: false,
            protocol: None,
            speed_khz: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DbgConfAction {
    pub line: usize,
    pub kind: String,
    pub target: String,
    pub address: Option<u64>,
    pub value: Option<u32>,
    pub applied: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DbgConfReport {
    pub path: String,
    pub chip: String,
    pub variables: BTreeMap<String, u32>,
    pub actions: Vec<DbgConfAction>,
    pub applied_writes: usize,
    pub errors: Vec<String>,
    pub dry_run: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TraceConfig {
    #[serde(default = "default_core_clock_hz")]
    pub core_clock_hz: u32,
    #[serde(default = "default_swo_baud_hz")]
    pub swo_baud_hz: u32,
    #[serde(default = "default_swo_mode")]
    pub mode: String,
    #[serde(default = "default_itm_mask")]
    pub itm_enable_mask: u32,
    #[serde(default)]
    pub itm_privilege_mask: u32,
    #[serde(default)]
    pub timestamps_enable: bool,
    #[serde(default)]
    pub pc_sampling_enable: bool,
    #[serde(default)]
    pub trace_events_mask: u32,
}

impl Default for TraceConfig {
    fn default() -> Self {
        Self {
            core_clock_hz: default_core_clock_hz(),
            swo_baud_hz: default_swo_baud_hz(),
            mode: default_swo_mode(),
            itm_enable_mask: default_itm_mask(),
            itm_privilege_mask: 0,
            timestamps_enable: false,
            pc_sampling_enable: false,
            trace_events_mask: 0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TraceEvent {
    pub seq: u64,
    pub timestamp_ms: u64,
    pub kind: String,
    pub port: Option<u8>,
    pub text: Option<String>,
    pub raw_hex: String,
    pub value: Option<u32>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TraceStatus {
    pub active: bool,
    pub session_id: String,
    pub core_clock_hz: u32,
    pub swo_baud_hz: u32,
    pub mode: String,
    pub itm_enable_mask: u32,
    pub total_bytes: u64,
    pub total_packets: u64,
    pub dropped_events: u64,
    pub overflow_count: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TracePollResult {
    pub status: TraceStatus,
    pub events: Vec<TraceEvent>,
    pub itm_text: String,
    pub next_seq: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProbeInfo {
    pub serial: String,
    pub identifier: String,
    pub vendor_id: u16,
    pub product_id: u16,
    pub probe_type: String,
    pub is_simulated: bool,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct ProbeCapabilities {
    pub live_attach_running: bool,
    pub post_flash_continuous_watch: bool,
    pub supports_32bit_ram_write: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FlashRange {
    pub name: String,
    pub start: u64,
    pub end: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FlashPlan {
    pub probe_serial: String,
    pub chip: String,
    pub elf_path: String,
    pub elf_sha256: String,
    pub ranges: Vec<FlashRange>,
    pub total_bytes: u64,
    pub verify: bool,
    #[serde(default)]
    pub erase_mode: FlashEraseMode,
    #[serde(default = "default_true_bool")]
    pub reset_and_run: bool,
    #[serde(default)]
    pub flm_algorithm: Option<String>,
    #[serde(default)]
    pub dbgconf_path: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FlashTimings {
    pub connect_ms: u64,
    pub dbgconf_ms: u64,
    pub erase_ms: u64,
    pub program_ms: u64,
    pub verify_ms: u64,
    pub reset_ms: u64,
    pub actual_speed_khz: Option<u32>,
    pub kb_per_sec: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct FlashProgressSnapshot {
    pub active: bool,
    pub phase: String,
    pub done_bytes: u64,
    pub total_bytes: u64,
    pub percent: u8,
    pub detail: String,
    pub elapsed_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FlashResult {
    pub verified: bool,
    pub reset_issued: bool,
    pub bytes_written: u64,
    pub duration_ms: u64,
    #[serde(default)]
    pub flm_algorithm: Option<String>,
    #[serde(default)]
    pub dbgconf_report: Option<DbgConfReport>,
    #[serde(default)]
    pub timings: Option<FlashTimings>,
    #[serde(default)]
    pub backend: Option<String>,
    #[serde(default)]
    pub log: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FlashEraseResult {
    pub probe_serial: String,
    pub chip: String,
    pub erased_all: bool,
    pub duration_ms: u64,
}

pub trait ProbeBackend: Send {
    fn probe_info(&self) -> ProbeInfo;
    fn capabilities(&self) -> ProbeCapabilities;
    fn connect_live_no_halt(&mut self, chip: &str) -> McuResult<()>;
    fn connect_halted(&mut self, chip: &str, reset_on_connect: bool) -> McuResult<()> {
        self.connect_live_no_halt(chip)?;
        if reset_on_connect {
            let _ = self.reset_and_halt()?;
        } else if !self.is_core_halted()? {
            let _ = self.halt_core()?;
        }
        Ok(())
    }
    fn connect_for_flash(&mut self, chip: &str) -> McuResult<()>;
    fn connect_for_flash_with_options(&mut self, chip: &str, _options: &FlashOptions) -> McuResult<()> {
        self.connect_for_flash(chip)
    }
    fn disconnect(&mut self) -> McuResult<()>;
    fn is_core_halted(&mut self) -> McuResult<bool>;
    fn read_memory_u32(&mut self, addr: u64) -> McuResult<u32>;
    fn read_memory_bytes(&mut self, addr: u64, len: usize) -> McuResult<Vec<u8>>;
    fn write_memory_u32(&mut self, addr: u64, value: u32) -> McuResult<()>;
    fn flush(&mut self) -> McuResult<()>;
    fn plan_flash(&mut self, elf_path: &Path, chip: &str, verify: bool) -> McuResult<FlashPlan>;
    fn plan_flash_with_options(&mut self, elf_path: &Path, chip: &str, options: &FlashOptions) -> McuResult<FlashPlan> {
        let mut plan = self.plan_flash(elf_path, chip, options.verify)?;
        plan.erase_mode = options.erase_mode;
        plan.reset_and_run = options.reset_and_run;
        plan.flm_algorithm = options.flm_path.clone();
        plan.dbgconf_path = options.dbgconf_path.clone();
        Ok(plan)
    }
    fn apply_flash(&mut self, elf_path: &Path, chip: &str, verify: bool) -> McuResult<FlashResult>;
    fn apply_flash_with_options(&mut self, elf_path: &Path, chip: &str, options: &FlashOptions) -> McuResult<FlashResult> {
        self.apply_flash(elf_path, chip, options.verify)
    }
    fn start_trace(&mut self, _config: &TraceConfig) -> McuResult<()> {
        Err(McuError::new(
            ErrorCode::Internal,
            FailureStage::ProbeConnect,
            "Backend does not support SWO/ITM trace capture.",
            false,
            "Use a probe backend that supports SWO/ITM tracing.",
        ))
    }
    fn stop_trace(&mut self) -> McuResult<()> {
        Ok(())
    }
    fn read_trace_bytes(&mut self) -> McuResult<Vec<u8>> {
        Ok(Vec::new())
    }
    fn erase_flash(&mut self, _chip: &str) -> McuResult<FlashEraseResult> {
        Err(McuError::new(
            ErrorCode::Internal,
            FailureStage::FlashApply,
            "Backend does not support flash erase.",
            false,
            "Use a probe backend that supports flash erase.",
        ))
    }
    fn reset_and_run(&mut self) -> McuResult<()>;
    fn reset_and_halt(&mut self) -> McuResult<CoreRegisters> {
        Err(McuError::new(
            ErrorCode::Internal,
            FailureStage::ProbeConnect,
            "Backend does not support reset_and_halt.",
            false,
            "Use a backend with reset-and-halt support.",
        ))
    }
    fn raw_write_count(&self) -> u64;
    fn halt_call_count(&self) -> u64;

    // Explicit traditional halted debug operations.
    // Never called on the non-intrusive Live Watch path.
    fn halt_core(&mut self) -> McuResult<CoreRegisters> {
        Err(McuError::new(
            ErrorCode::Internal,
            FailureStage::ProbeConnect,
            "Backend does not support halt_core.",
            false,
            "Use a backend with debug halt support.",
        ))
    }
    fn continue_core(&mut self) -> McuResult<()> {
        Err(McuError::new(
            ErrorCode::Internal,
            FailureStage::ProbeConnect,
            "Backend does not support continue_core.",
            false,
            "Use a backend with debug continue support.",
        ))
    }
    fn step_core(&mut self) -> McuResult<CoreRegisters> {
        Err(McuError::new(
            ErrorCode::Internal,
            FailureStage::ProbeConnect,
            "Backend does not support step_core.",
            false,
            "Use a backend with debug step support.",
        ))
    }
    fn set_hw_breakpoint(&mut self, _addr: u64) -> McuResult<()> {
        Err(McuError::new(
            ErrorCode::Internal,
            FailureStage::ProbeConnect,
            "Backend does not support hardware breakpoints.",
            false,
            "Use a backend with hardware breakpoint support.",
        ))
    }
    fn clear_hw_breakpoint(&mut self, _addr: u64) -> McuResult<()> {
        Err(McuError::new(
            ErrorCode::Internal,
            FailureStage::ProbeConnect,
            "Backend does not support clearing hardware breakpoints.",
            false,
            "Use a backend with hardware breakpoint support.",
        ))
    }
    fn set_hw_watchpoint(
        &mut self,
        _addr: u64,
        _size: u32,
        _access: crate::WatchpointAccess,
        _match_value: Option<u32>,
    ) -> McuResult<bool> {
        Err(McuError::new(
            ErrorCode::Internal,
            FailureStage::ProbeConnect,
            "Backend does not support hardware watchpoints.",
            false,
            "Use a backend with Cortex-M DWT watchpoint support.",
        ))
    }
    fn clear_hw_watchpoint(
        &mut self,
        _addr: u64,
        _size: u32,
        _access: crate::WatchpointAccess,
        _match_value: Option<u32>,
    ) -> McuResult<()> {
        Err(McuError::new(
            ErrorCode::Internal,
            FailureStage::ProbeConnect,
            "Backend does not support clearing hardware watchpoints.",
            false,
            "Use a backend with Cortex-M DWT watchpoint support.",
        ))
    }
    fn read_dfsr(&mut self) -> McuResult<u32> {
        self.read_memory_u32(0xE000_ED30)
    }
    fn clear_dfsr(&mut self, bits: u32) -> McuResult<()> {
        self.write_memory_u32(0xE000_ED30, bits)
    }
    fn read_core_registers(&mut self) -> McuResult<CoreRegisters> {
        Err(McuError::new(
            ErrorCode::Internal,
            FailureStage::ProbeConnect,
            "Backend does not support reading core registers.",
            false,
            "Use a backend with core register read support.",
        ))
    }
}
