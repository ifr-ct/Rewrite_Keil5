use crate::error::{ErrorCode, FailureStage, McuError, McuResult};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectKind {
    KeilUvprojx,
    CmsisSolution,
    NativeCmake,
    StandaloneElf,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UnknownField {
    pub location: String,
    pub name: String,
    pub raw_value: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BuildScriptRef {
    pub phase: String,
    pub command: String,
    pub run_flag: bool,
    pub source_location: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PackRef {
    pub vendor: String,
    pub name: String,
    pub version: String,
    pub installed: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceFileEntry {
    pub group: String,
    pub path: String,
    pub resolved_path: String,
    pub file_type: String,
    pub excluded: bool,
    #[serde(default)]
    pub defines: Vec<String>,
    #[serde(default)]
    pub include_paths: Vec<String>,
    #[serde(default)]
    pub misc_controls: Vec<String>,
    pub provenance: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TargetConfig {
    pub name: String,
    pub device: Option<String>,
    pub vendor: Option<String>,
    pub cpu: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compiler: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub board: Option<String>,
    pub output_dir: Option<String>,
    pub output_name: Option<String>,
    pub scatter_file: Option<String>,
    pub startup_file: Option<String>,
    pub linker_script: Option<String>,
    #[serde(default)]
    pub defines: Vec<String>,
    #[serde(default)]
    pub include_paths: Vec<String>,
    #[serde(default)]
    pub misc_controls: Vec<String>,
    #[serde(default)]
    pub groups: Vec<String>,
    #[serde(default)]
    pub excluded_groups: Vec<String>,
    #[serde(default)]
    pub files: Vec<SourceFileEntry>,
    #[serde(default)]
    pub scripts: Vec<BuildScriptRef>,
    #[serde(default)]
    pub packs: Vec<PackRef>,
    #[serde(default)]
    pub artifact_candidates: Vec<String>,
    #[serde(default)]
    pub generators: Vec<String>,
    #[serde(default)]
    pub cgen_files: Vec<String>,
    #[serde(default)]
    pub unknown_fields: Vec<UnknownField>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectModel {
    pub kind: ProjectKind,
    pub project_path: String,
    pub base_dir: String,
    pub targets: Vec<TargetConfig>,
    #[serde(default)]
    pub ioc_candidates: Vec<String>,
    #[serde(default)]
    pub missing_tools: Vec<String>,
    #[serde(default)]
    pub missing_packs: Vec<PackRef>,
    #[serde(default)]
    pub compatibility_notes: Vec<String>,
    #[serde(default)]
    pub unknown_fields: Vec<UnknownField>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiagnosticSeverity {
    Error,
    Warning,
    Note,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Diagnostic {
    pub file: Option<String>,
    pub line: Option<u32>,
    pub column: Option<u32>,
    pub severity: DiagnosticSeverity,
    pub code: Option<String>,
    pub message: String,
    pub raw: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoadableSegment {
    pub name: String,
    pub vaddr: u64,
    pub paddr: u64,
    pub size: u64,
    pub flags: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DebugInfoStatus {
    FullDwarf,
    SymbolsOnly,
    Stripped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IdentitySource {
    EmbeddedSymbol,
    FlashVerified,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BoardIdentity {
    pub symbol: String,
    pub address: u64,
    pub expected_bytes: Vec<u8>,
    pub source: IdentitySource,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Artifact {
    pub build_id: String,
    pub tool_version: String,
    pub profile: String,
    pub elf_path: String,
    pub elf_sha256: String,
    pub compiler: Option<String>,
    pub segments: Vec<LoadableSegment>,
    pub debug_info: DebugInfoStatus,
    pub identity: Option<BoardIdentity>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub axon_fingerprint: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub axon_fingerprint_source: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BuildRecord {
    pub build_id: String,
    pub project_path: String,
    pub profile: String,
    pub target: Option<String>,
    pub tool_path: String,
    pub working_dir: String,
    pub started_at_ms: u64,
    pub duration_ms: u64,
    pub exit_code: Option<i32>,
    pub succeeded: bool,
    pub exit_summary: String,
    pub raw_log: String,
    pub diagnostics: Vec<Diagnostic>,
    pub candidate_artifacts: Vec<String>,
    pub artifact: Option<Artifact>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScalarType {
    I32,
    U32,
    F32,
    I16,
    U16,
    I8,
    U8,
}

impl ScalarType {
    pub fn byte_size(self) -> usize {
        match self {
            Self::I32 | Self::U32 | Self::F32 => 4,
            Self::I16 | Self::U16 => 2,
            Self::I8 | Self::U8 => 1,
        }
    }

    pub fn is_natural_32bit(self) -> bool {
        matches!(self, Self::I32 | Self::U32 | Self::F32)
    }

    pub fn parse_name(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "i32" | "int32_t" | "int" => Some(Self::I32),
            "u32" | "uint32_t" | "unsigned int" => Some(Self::U32),
            "f32" | "float" => Some(Self::F32),
            "i16" | "int16_t" | "short" => Some(Self::I16),
            "u16" | "uint16_t" | "unsigned short" => Some(Self::U16),
            "i8" | "int8_t" | "signed char" => Some(Self::I8),
            "u8" | "uint8_t" | "unsigned char" | "char" => Some(Self::U8),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TypeQualifiers {
    pub is_const: bool,
    pub is_volatile: bool,
    #[serde(default)]
    pub typedef_chain: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemoryRegionKind {
    LiveSharedRam,
    GeneralRam,
    FlashRo,
    Peripheral,
    Stack,
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryRegion {
    pub name: String,
    pub start: u64,
    pub end: u64,
    pub kind: MemoryRegionKind,
    pub cacheable: Option<bool>,
}

impl MemoryRegion {
    pub fn contains(&self, addr: u64, size: u64) -> bool {
        match addr.checked_add(size) {
            Some(end) => addr >= self.start && end <= self.end,
            None => false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WritabilityReason {
    ConstQualified,
    UnknownRegion,
    NonRamRegion,
    CacheVisibilityRisk,
    RegisterResident,
    StackFrameRelative,
    PcDependentLocation,
    OptimizedOut,
    BitfieldUnsupported,
    DynamicPointerChain,
    UnknownType,
    NotNatural32Bit,
    NotWhitelisted,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", content = "reason", rename_all = "snake_case")]
pub enum Writability {
    Writable,
    ReadOnly(WritabilityReason),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VariableRef {
    pub build_id: String,
    pub compilation_unit: String,
    pub name: String,
    pub qualified_name: String,
    pub address: Option<u64>,
    pub width: Option<usize>,
    pub scalar_type: Option<ScalarType>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub type_name: Option<String>,
    #[serde(default)]
    pub has_children: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub type_id: Option<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub enum_values: Vec<(i64, String)>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_function_pointer: bool,
    pub qualifiers: TypeQualifiers,
    pub region_kind: MemoryRegionKind,
    pub region_name: Option<String>,
    pub writability: Writability,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum DecodedValue {
    I32(i32),
    U32(u32),
    F32(f32),
    I16(i16),
    U16(u16),
    I8(i8),
    U8(u8),
}

impl DecodedValue {
    pub fn as_f64(&self) -> f64 {
        match *self {
            Self::I32(v) => v as f64,
            Self::U32(v) => v as f64,
            Self::F32(v) => v as f64,
            Self::I16(v) => v as f64,
            Self::U16(v) => v as f64,
            Self::I8(v) => v as f64,
            Self::U8(v) => v as f64,
        }
    }

    pub fn raw_u32_bits(&self) -> u32 {
        match *self {
            Self::I32(v) => v as u32,
            Self::U32(v) => v,
            Self::F32(v) => v.to_bits(),
            Self::I16(v) => v as u16 as u32,
            Self::U16(v) => v as u32,
            Self::I8(v) => v as u8 as u32,
            Self::U8(v) => v as u32,
        }
    }
}

pub fn decode_scalar_bytes(scalar_type: ScalarType, bytes: &[u8]) -> Option<DecodedValue> {
    match scalar_type {
        ScalarType::I32 if bytes.len() >= 4 => {
            Some(DecodedValue::I32(i32::from_le_bytes(bytes[..4].try_into().ok()?)))
        }
        ScalarType::U32 if bytes.len() >= 4 => {
            Some(DecodedValue::U32(u32::from_le_bytes(bytes[..4].try_into().ok()?)))
        }
        ScalarType::F32 if bytes.len() >= 4 => {
            Some(DecodedValue::F32(f32::from_le_bytes(bytes[..4].try_into().ok()?)))
        }
        ScalarType::I16 if bytes.len() >= 2 => {
            Some(DecodedValue::I16(i16::from_le_bytes(bytes[..2].try_into().ok()?)))
        }
        ScalarType::U16 if bytes.len() >= 2 => {
            Some(DecodedValue::U16(u16::from_le_bytes(bytes[..2].try_into().ok()?)))
        }
        ScalarType::I8 if !bytes.is_empty() => Some(DecodedValue::I8(bytes[0] as i8)),
        ScalarType::U8 if !bytes.is_empty() => Some(DecodedValue::U8(bytes[0])),
        _ => None,
    }
}

pub fn encode_scalar_bits(scalar_type: ScalarType, value: f64) -> McuResult<u32> {
    if !value.is_finite() {
        return Err(McuError::new(
            ErrorCode::InvalidFloat,
            FailureStage::PreWriteCheck,
            format!("Non-finite value rejected: {value}"),
            false,
            "Provide a finite number.",
        ));
    }
    match scalar_type {
        ScalarType::F32 => {
            let v = value as f32;
            if !v.is_finite() {
                return Err(McuError::new(
                    ErrorCode::InvalidFloat,
                    FailureStage::PreWriteCheck,
                    format!("Value overflows f32: {value}"),
                    false,
                    "Provide a value within f32 finite range.",
                ));
            }
            Ok(v.to_bits())
        }
        ScalarType::U32 => {
            if value < 0.0 || value > u32::MAX as f64 || value.fract() != 0.0 {
                return Err(McuError::new(
                    ErrorCode::OutOfRange,
                    FailureStage::PreWriteCheck,
                    format!("Value is not a valid u32 integer: {value}"),
                    false,
                    "Provide an integer in [0, 4294967295].",
                ));
            }
            Ok(value as u32)
        }
        ScalarType::I32 => {
            if value < i32::MIN as f64 || value > i32::MAX as f64 || value.fract() != 0.0 {
                return Err(McuError::new(
                    ErrorCode::OutOfRange,
                    FailureStage::PreWriteCheck,
                    format!("Value is not a valid i32 integer: {value}"),
                    false,
                    "Provide an integer in [-2147483648, 2147483647].",
                ));
            }
            Ok((value as i32) as u32)
        }
        other => Err(McuError::new(
            ErrorCode::UnalignedWrite,
            FailureStage::PreWriteCheck,
            format!("Direct 32-bit write unsupported for {other:?}"),
            false,
            "Use naturally aligned 32-bit scalar (i32/u32/f32).",
        )),
    }
}

pub fn encode_scalar_bytes(scalar_type: ScalarType, value: f64) -> McuResult<Vec<u8>> {
    if !value.is_finite() {
        return Err(McuError::new(
            ErrorCode::InvalidFloat,
            FailureStage::PreWriteCheck,
            format!("Non-finite value rejected: {value}"),
            false,
            "Provide a finite number.",
        ));
    }
    match scalar_type {
        ScalarType::F32 | ScalarType::U32 | ScalarType::I32 => {
            Ok(encode_scalar_bits(scalar_type, value)?.to_le_bytes().to_vec())
        }
        ScalarType::U16 => {
            if value < 0.0 || value > u16::MAX as f64 || value.fract() != 0.0 {
                return Err(McuError::new(
                    ErrorCode::OutOfRange,
                    FailureStage::PreWriteCheck,
                    format!("Value is not a valid u16 integer: {value}"),
                    false,
                    "Provide an integer in [0, 65535].",
                ));
            }
            Ok((value as u16).to_le_bytes().to_vec())
        }
        ScalarType::I16 => {
            if value < i16::MIN as f64 || value > i16::MAX as f64 || value.fract() != 0.0 {
                return Err(McuError::new(
                    ErrorCode::OutOfRange,
                    FailureStage::PreWriteCheck,
                    format!("Value is not a valid i16 integer: {value}"),
                    false,
                    "Provide an integer in [-32768, 32767].",
                ));
            }
            Ok((value as i16).to_le_bytes().to_vec())
        }
        ScalarType::U8 => {
            if value < 0.0 || value > u8::MAX as f64 || value.fract() != 0.0 {
                return Err(McuError::new(
                    ErrorCode::OutOfRange,
                    FailureStage::PreWriteCheck,
                    format!("Value is not a valid u8 integer: {value}"),
                    false,
                    "Provide an integer in [0, 255].",
                ));
            }
            Ok(vec![value as u8])
        }
        ScalarType::I8 => {
            if value < i8::MIN as f64 || value > i8::MAX as f64 || value.fract() != 0.0 {
                return Err(McuError::new(
                    ErrorCode::OutOfRange,
                    FailureStage::PreWriteCheck,
                    format!("Value is not a valid i8 integer: {value}"),
                    false,
                    "Provide an integer in [-128, 127].",
                ));
            }
            Ok(vec![(value as i8) as u8])
        }
    }
}

pub fn f32_bits_equal(a: f32, b: f32) -> bool {
    a.to_bits() == b.to_bits()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SampleQuality {
    Valid,
    Stale,
    Timeout,
    CrossCycle,
    Disconnected,
    CoreHalted,
    Overflow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SampleSource {
    DirectRam,
    RingBuffer,
    Simulated,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SampleEntry {
    pub variable: String,
    pub address: u64,
    pub raw_bytes: Vec<u8>,
    pub value: Option<DecodedValue>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SampleBatch {
    pub session_id: String,
    pub session_generation: u64,
    pub seq: u64,
    pub host_start_ns: u64,
    pub host_end_ns: u64,
    pub board_tick: Option<u32>,
    pub quality: SampleQuality,
    pub source: SampleSource,
    pub entries: Vec<SampleEntry>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TuneMode {
    DirectRam,
    FirmwareCooperative,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceLevel {
    None,
    ReadbackMatched,
    FirmwareAdopted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TuneStatus {
    Applied,
    Rejected,
    ResultUnknown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TuneRequest {
    pub request_id: String,
    pub session_id: Option<String>,
    pub variable: String,
    #[serde(default)]
    pub expect_raw_bits: Option<u32>,
    #[serde(default)]
    pub expect_value: Option<f64>,
    pub new_value: f64,
    pub mode: TuneMode,
    pub operator: String,
    #[serde(default)]
    pub grant_id: Option<String>,
    #[serde(default)]
    pub operating_mode: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TuneReceipt {
    pub request_id: String,
    pub session_id: String,
    pub session_generation: u64,
    pub variable: String,
    pub address: Option<u64>,
    pub operator: String,
    pub auth_scope: String,
    pub mode: TuneMode,
    pub status: TuneStatus,
    pub evidence: EvidenceLevel,
    pub old_raw_bits: Option<u32>,
    pub old_value: Option<f64>,
    pub new_raw_bits: Option<u32>,
    pub new_value: Option<f64>,
    pub readback_raw_bits: Option<u32>,
    pub readback_value: Option<f64>,
    pub coop_ack_seq: Option<u32>,
    pub effective_tick: Option<u32>,
    pub failure_stage: Option<FailureStage>,
    pub error: Option<McuError>,
    pub submitted_at_ms: u64,
    pub completed_at_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WhitelistRule {
    pub symbol: String,
    pub scalar_type: ScalarType,
    #[serde(default)]
    pub unit: String,
    pub min: f64,
    pub max: f64,
    pub max_step: f64,
    #[serde(default)]
    pub allowed_modes: Vec<String>,
    #[serde(default = "default_true")]
    pub allow_direct_ram: bool,
    #[serde(default)]
    pub require_coop: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct WhitelistConfig {
    #[serde(default)]
    pub allow_cacheable_ram_write: bool,
    #[serde(default)]
    pub rules: Vec<WhitelistRule>,
}

impl WhitelistConfig {
    pub fn load_toml(path: &Path) -> McuResult<Self> {
        let content = std::fs::read_to_string(path).map_err(|e| McuError::io(FailureStage::PreWriteCheck, e))?;
        toml::from_str(&content).map_err(|e| {
            McuError::new(
                ErrorCode::InvalidInput,
                FailureStage::PreWriteCheck,
                format!("Failed to parse whitelist TOML: {e}"),
                false,
                "Fix whitelist TOML syntax.",
            )
        })
    }

    pub fn find(&self, qualified_name: &str, short_name: &str) -> Option<&WhitelistRule> {
        self.rules
            .iter()
            .find(|r| r.symbol == qualified_name || r.symbol == short_name)
    }

    pub fn validate_write(
        &self,
        rule: &WhitelistRule,
        old_val: f64,
        new_val: f64,
        mode: TuneMode,
        operating_mode: Option<&str>,
    ) -> McuResult<()> {
        if !new_val.is_finite() {
            return Err(McuError::new(
                ErrorCode::InvalidFloat,
                FailureStage::PreWriteCheck,
                format!("Target value is not finite: {new_val}"),
                false,
                "Provide a finite number.",
            ));
        }
        if new_val < rule.min || new_val > rule.max {
            return Err(McuError::new(
                ErrorCode::OutOfRange,
                FailureStage::PreWriteCheck,
                format!(
                    "Value {new_val} out of allowed range [{}, {}] for {}",
                    rule.min, rule.max, rule.symbol
                ),
                false,
                "Choose a value within whitelist bounds.",
            ));
        }
        if (new_val - old_val).abs() > rule.max_step + 1e-6 {
            return Err(McuError::new(
                ErrorCode::StepLimitExceeded,
                FailureStage::PreWriteCheck,
                format!(
                    "Step {} exceeds max_step {} for {}",
                    (new_val - old_val).abs(),
                    rule.max_step,
                    rule.symbol
                ),
                false,
                "Adjust in smaller increments within max_step.",
            ));
        }
        if mode == TuneMode::DirectRam && (!rule.allow_direct_ram || rule.require_coop) {
            return Err(McuError::new(
                ErrorCode::Unauthorized,
                FailureStage::PreWriteCheck,
                format!("{} requires firmware cooperative tuning mode", rule.symbol),
                false,
                "Retry using TuneMode::FirmwareCooperative.",
            ));
        }
        if !rule.allowed_modes.is_empty() {
            let Some(op_mode) = operating_mode.map(str::trim).filter(|m| !m.is_empty()) else {
                return Err(McuError::new(
                    ErrorCode::Unauthorized,
                    FailureStage::PreWriteCheck,
                    format!(
                        "Operating mode is required for {} (allowed: {:?})",
                        rule.symbol, rule.allowed_modes
                    ),
                    false,
                    "Specify an explicit operating_mode matching whitelist allowed_modes.",
                ));
            };
            if !rule.allowed_modes.iter().any(|m| m == op_mode) {
                return Err(McuError::new(
                    ErrorCode::Unauthorized,
                    FailureStage::PreWriteCheck,
                    format!(
                        "Operating mode '{op_mode}' not allowed for {} (allowed: {:?})",
                        rule.symbol, rule.allowed_modes
                    ),
                    false,
                    "Switch target to an allowed operating mode.",
                ));
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum GrantOperation {
    Flash {
        artifact_build_id: String,
        elf_sha256: String,
        erase_ranges: Vec<(u64, u64)>,
        #[serde(default)]
        elf_path: String,
        #[serde(default)]
        chip: String,
        #[serde(default = "default_true")]
        verify: bool,
        #[serde(default = "default_true")]
        reset_and_run: bool,
        #[serde(default)]
        erase_mode: crate::backend::FlashEraseMode,
        #[serde(default)]
        flm_sha256: Option<String>,
        #[serde(default)]
        dbgconf_sha256: Option<String>,
    },
    Tune {
        variable: String,
        address: u64,
        expect_raw_bits: u32,
        new_raw_bits: u32,
        new_value: f64,
        mode: TuneMode,
        #[serde(default)]
        operating_mode: Option<String>,
    },
    RegisterWrite {
        svd_path: String,
        svd_sha256: String,
        peripheral: String,
        register: String,
        address: u64,
        mask: u32,
        value: u32,
    },
    Build {
        project_path: String,
        target_or_preset: String,
        mode: String,
        tool_path: String,
        working_dir: String,
        scripts_sha256: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GrantStatus {
    Pending,
    Approved,
    Denied,
    Consumed,
    Expired,
    Revoked,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuthorizationGrant {
    pub grant_id: String,
    pub session_id: String,
    pub session_generation: u64,
    pub probe_serial: String,
    pub artifact_build_id: String,
    pub requested_by: String,
    pub operation: GrantOperation,
    pub status: GrantStatus,
    pub created_at_ms: u64,
    pub expires_at_ms: u64,
    #[serde(default)]
    pub approved_by: Option<String>,
    #[serde(default)]
    pub decided_at_ms: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoreRegisters {
    pub r: [u32; 13],
    pub sp: u32,
    pub lr: u32,
    pub pc: u32,
    pub xpsr: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalVariable {
    pub name: String,
    pub type_name: String,
    pub is_param: bool,
    pub location: String,
    pub address: Option<u64>,
    pub value: String,
    pub raw_hex: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum BreakpointKind {
    #[default]
    Execution,
    Watchpoint,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WatchpointAccess {
    Read,
    Write,
    ReadWrite,
}

fn default_hit_count_target() -> u32 {
    1
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BreakpointSpec {
    #[serde(default)]
    pub id: Option<u64>,
    #[serde(default)]
    pub kind: BreakpointKind,
    #[serde(default)]
    pub address: Option<u64>,
    #[serde(default)]
    pub file: Option<String>,
    #[serde(default)]
    pub line: Option<u32>,
    #[serde(default)]
    pub expression: Option<String>,
    #[serde(default)]
    pub condition: Option<String>,
    #[serde(default)]
    pub hit_count_target: Option<u32>,
    #[serde(default)]
    pub command: Option<String>,
    #[serde(default)]
    pub access: Option<WatchpointAccess>,
    #[serde(default)]
    pub size: Option<u32>,
    #[serde(default)]
    pub size_unit: Option<String>,
    #[serde(default)]
    pub enabled: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BreakpointInfo {
    #[serde(default)]
    pub id: u64,
    #[serde(default)]
    pub kind: BreakpointKind,
    pub address: u64,
    pub file: Option<String>,
    pub line: Option<u32>,
    pub requested_line: Option<u32>,
    pub symbol: Option<String>,
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub condition: Option<String>,
    #[serde(default = "default_hit_count_target")]
    pub hit_count_target: u32,
    #[serde(default)]
    pub hit_count: u32,
    #[serde(default)]
    pub total_hits: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub access: Option<WatchpointAccess>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expression: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hw_match_value: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub watchpoint_mode: Option<String>,
}

impl BreakpointInfo {
    pub fn execution_basic(
        id: u64,
        address: u64,
        file: Option<String>,
        line: Option<u32>,
        requested_line: Option<u32>,
        symbol: Option<String>,
        enabled: bool,
    ) -> Self {
        Self {
            id,
            kind: BreakpointKind::Execution,
            address,
            file,
            line,
            requested_line,
            symbol,
            enabled,
            condition: None,
            hit_count_target: 1,
            hit_count: 0,
            total_hits: 0,
            command: None,
            access: None,
            size: None,
            expression: None,
            last_error: None,
            hw_match_value: None,
            watchpoint_mode: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DisasmInstruction {
    pub address: u64,
    pub bytes_hex: String,
    pub size: u8,
    pub mnemonic: String,
    pub operands: String,
    pub symbol: Option<String>,
    pub file: Option<String>,
    pub line: Option<u32>,
    pub is_call: bool,
    pub is_return: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DisasmResponse {
    pub base_address: u64,
    pub pc: Option<u64>,
    pub instructions: Vec<DisasmInstruction>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryDumpResponse {
    pub address: u64,
    pub length: usize,
    pub bytes: Vec<u8>,
    pub region_name: Option<String>,
    pub region_kind: MemoryRegionKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StackFrame {
    pub index: usize,
    pub pc: u64,
    pub symbol: Option<String>,
    pub offset: u64,
    pub file: Option<String>,
    pub line: Option<u32>,
    #[serde(default)]
    pub sp: Option<u64>,
    #[serde(default)]
    pub cfa: Option<u64>,
    #[serde(default)]
    pub signature: Option<String>,
    #[serde(default)]
    pub locals: Vec<LocalVariable>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DebugSnapshot {
    pub session_id: String,
    pub mode: String,
    pub halted: bool,
    pub pc: Option<u64>,
    pub sp: Option<u64>,
    pub lr: Option<u64>,
    pub registers: Option<CoreRegisters>,
    pub call_stack: Vec<StackFrame>,
    pub breakpoints: Vec<u64>,
    #[serde(default)]
    pub breakpoint_details: Vec<BreakpointInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hit_breakpoint_id: Option<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub breakpoint_logs: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    pub halt_call_count: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuditEntry {
    pub timestamp_ms: u64,
    pub actor: String,
    pub action: String,
    pub session_id: Option<String>,
    pub session_generation: Option<u64>,
    pub probe_serial: Option<String>,
    pub artifact_build_id: Option<String>,
    pub details: serde_json::Value,
    pub outcome: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn f32_exact_bit_encoding_and_reject_nan() {
        let bits = encode_scalar_bits(ScalarType::F32, 0.20).unwrap();
        assert!(f32_bits_equal(f32::from_bits(bits), 0.20_f32));
        assert!(encode_scalar_bits(ScalarType::F32, f64::NAN).is_err());
        assert!(encode_scalar_bits(ScalarType::F32, f64::INFINITY).is_err());
        assert!(encode_scalar_bits(ScalarType::U32, -1.0).is_err());
        assert!(encode_scalar_bits(ScalarType::U32, 1.5).is_err());
        assert_eq!(encode_scalar_bits(ScalarType::I32, -5.0).unwrap(), (-5_i32) as u32);
    }

    #[test]
    fn whitelist_enforces_bounds_step_and_coop() {
        let rule = WhitelistRule {
            symbol: "kp_shadow".into(),
            scalar_type: ScalarType::F32,
            unit: "gain".into(),
            min: 0.0,
            max: 1.0,
            max_step: 0.1,
            allowed_modes: vec!["bench".into()],
            allow_direct_ram: true,
            require_coop: false,
        };
        let cfg = WhitelistConfig {
            allow_cacheable_ram_write: false,
            rules: vec![rule.clone()],
        };
        assert!(cfg
            .validate_write(&rule, 0.20, 0.25, TuneMode::DirectRam, Some("bench"))
            .is_ok());
        assert_eq!(
            cfg.validate_write(&rule, 0.20, 1.50, TuneMode::DirectRam, Some("bench"))
                .unwrap_err()
                .code,
            ErrorCode::OutOfRange
        );
        assert_eq!(
            cfg.validate_write(&rule, 0.20, 0.50, TuneMode::DirectRam, Some("bench"))
                .unwrap_err()
                .code,
            ErrorCode::StepLimitExceeded
        );
        assert_eq!(
            cfg.validate_write(&rule, 0.20, 0.25, TuneMode::DirectRam, Some("flight"))
                .unwrap_err()
                .code,
            ErrorCode::Unauthorized
        );
        assert_eq!(
            cfg.validate_write(&rule, 0.20, 0.25, TuneMode::DirectRam, None)
                .unwrap_err()
                .code,
            ErrorCode::Unauthorized
        );
        assert_eq!(
            cfg.validate_write(&rule, 0.20, 0.25, TuneMode::DirectRam, Some(""))
                .unwrap_err()
                .code,
            ErrorCode::Unauthorized
        );
    }
}
