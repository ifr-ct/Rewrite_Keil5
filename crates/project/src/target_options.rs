use mcu_engine::{ErrorCode, FailureStage, LoadableSegment, McuError, McuResult};
use quick_xml::events::Event;
use quick_xml::Reader;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct MemoryAreaSlot {
    pub label: String,
    pub enabled: bool,
    pub start: String,
    pub size: String,
    pub is_on_chip: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct RamAreaSlot {
    pub label: String,
    pub enabled: bool,
    pub start: String,
    pub size: String,
    pub no_init: bool,
    pub is_on_chip: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct DeviceTabOptions {
    pub device: String,
    pub vendor: String,
    pub pack_id: String,
    pub pack_url: String,
    pub cpu: String,
    pub toolset_name: String,
    pub compiler_used: String,
    pub use_ac6: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct TargetTabOptions {
    pub xtal_mhz: String,
    pub operating_system: u8,
    pub svd_file: String,
    pub use_custom_svd: bool,
    pub cross_module_optim: bool,
    pub use_microlib: bool,
    pub big_endian: bool,
    pub fpu_mode: u8,
    pub rom_areas: [MemoryAreaSlot; 5],
    pub rom_startup_slot: Option<u8>,
    pub ram_areas: [RamAreaSlot; 5],
    pub ram_default_slot: Option<u8>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct OutputTabOptions {
    pub output_dir: String,
    pub output_name: String,
    pub create_executable: bool,
    pub create_lib: bool,
    pub debug_info: bool,
    pub browse_info: bool,
    pub create_hex: bool,
    pub hex_format: u8,
    pub merge_32k: bool,
    pub create_batch_file: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ListingTabOptions {
    pub listing_path: String,
    pub generate_listings: bool,
    pub asm_listing: bool,
    pub asm_xref: bool,
    pub c_listing: bool,
    pub preproc_listing: bool,
    pub linker_listing: bool,
    pub linker_map: bool,
    pub linker_callgraph: bool,
    pub linker_symbols: bool,
    pub linker_xref: bool,
    pub linker_size: bool,
    pub linker_totals: bool,
    pub linker_unused: bool,
    pub linker_veneers: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct UserPhaseProgs {
    pub run1: bool,
    pub prog1: String,
    pub dos16_1: bool,
    pub stop1: bool,
    pub run2: bool,
    pub prog2: String,
    pub dos16_2: bool,
    pub stop2: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct UserTabOptions {
    pub before_compile: UserPhaseProgs,
    pub before_make: UserPhaseProgs,
    pub after_make: UserPhaseProgs,
    pub beep_at_end: bool,
    pub start_debug_after_build: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct CCppTabOptions {
    pub optim: u8,
    pub optimize_for_time: bool,
    pub split_ldm_stm: bool,
    pub one_elf_section_per_func: bool,
    pub strict_ansi: bool,
    pub enum_is_int: bool,
    pub plain_char_is_signed: bool,
    pub ropi: bool,
    pub rwpi: bool,
    pub warnings: u8,
    pub thumb_mode: bool,
    pub c99_mode: bool,
    pub gnu_extensions: bool,
    pub execute_only: bool,
    pub ac6_c_lang: u8,
    pub ac6_cpp_lang: u8,
    pub ac6_lto: bool,
    pub ac6_warnings_as_errors: bool,
    pub ac6_rtti: bool,
    pub defines: String,
    pub undefines: String,
    pub include_paths: String,
    pub misc_controls: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct AsmTabOptions {
    pub interwork: bool,
    pub ropi: bool,
    pub rwpi: bool,
    pub thumb: bool,
    pub split_ldm_stm: bool,
    pub sw_stack_check: bool,
    pub no_warnings: bool,
    pub execute_only: bool,
    pub use_clang_asm: bool,
    pub defines: String,
    pub undefines: String,
    pub include_paths: String,
    pub misc_controls: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct LinkerTabOptions {
    pub use_memory_layout_from_target: bool,
    pub ropi: bool,
    pub rwpi: bool,
    pub dont_use_std_startup: bool,
    pub report_might_fail_as_error: bool,
    pub ro_base: String,
    pub rw_base: String,
    pub xo_base: String,
    pub scatter_file: String,
    pub misc_controls: String,
    pub disabled_warnings: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct SwDeviceEntry {
    pub idcode: String,
    pub device_name: String,
    pub ir_len: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct FlashAlgoEntry {
    pub name: String,
    pub start: String,
    pub size: String,
    pub path: String,
    #[serde(default)]
    pub device_type: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DriverDebugSetup {
    pub adapter_name: String,
    pub serial_no: String,
    #[serde(default)]
    pub firmware_version: String,
    pub swj: bool,
    pub port: String,
    pub max_clock_khz: u32,
    pub auto_detect_devices: bool,
    pub ap_index: u32,
    pub devices: Vec<SwDeviceEntry>,
    pub connect_mode: String,
    pub reset_mode: String,
    pub reset_after_connect: bool,
    pub stop_after_reset: bool,
    pub log_debug_accesses: bool,
    pub cache_code: bool,
    pub cache_memory: bool,
    pub verify_code_download: bool,
    pub download_to_flash: bool,
}

impl Default for DriverDebugSetup {
    fn default() -> Self {
        Self {
            adapter_name: "Any".into(),
            serial_no: "Any".into(),
            firmware_version: String::new(),
            swj: true,
            port: "SW".into(),
            max_clock_khz: 5000,
            auto_detect_devices: true,
            ap_index: 0,
            devices: Vec::new(),
            connect_mode: "normal".into(),
            reset_mode: "sysresetreq".into(),
            reset_after_connect: true,
            stop_after_reset: false,
            log_debug_accesses: false,
            cache_code: true,
            cache_memory: true,
            verify_code_download: false,
            download_to_flash: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DriverTraceSetup {
    pub core_clock_mhz: String,
    pub trace_enable: bool,
    pub trace_port: String,
    pub swo_autodetect: bool,
    pub swo_prescaler: u32,
    pub swo_clock_mhz: String,
    pub timestamps_enable: bool,
    pub timestamps_prescaler: u8,
    pub pc_sampling_enable: bool,
    pub pc_sampling_prescaler: u8,
    pub trace_events_mask: u32,
    pub itm_enable_mask: u32,
    pub itm_privilege_mask: u32,
}

impl Default for DriverTraceSetup {
    fn default() -> Self {
        Self {
            core_clock_mhz: "10.0".into(),
            trace_enable: false,
            trace_port: "swo_manchester".into(),
            swo_autodetect: true,
            swo_prescaler: 7,
            swo_clock_mhz: "10.0".into(),
            timestamps_enable: false,
            timestamps_prescaler: 0,
            pc_sampling_enable: false,
            pc_sampling_prescaler: 0,
            trace_events_mask: 0x1F,
            itm_enable_mask: 0xFFFF_FFFF,
            itm_privilege_mask: 0x08,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DriverFlashSetup {
    pub erase_mode: String,
    pub program: bool,
    pub verify: bool,
    pub reset_and_run: bool,
    pub ram_start: String,
    pub ram_size: String,
    pub algorithms: Vec<FlashAlgoEntry>,
}

impl Default for DriverFlashSetup {
    fn default() -> Self {
        Self {
            erase_mode: "erase_sectors".into(),
            program: true,
            verify: true,
            reset_and_run: true,
            ram_start: "0x20000000".into(),
            ram_size: "0x00008000".into(),
            algorithms: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct DriverPackSetup {
    pub enable_dbgconf: bool,
    pub stop_on_error: bool,
    pub dbgconf_path: String,
    pub pack_id: String,
    pub pack_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TargetDriverSetup {
    pub driver_key: String,
    #[serde(default)]
    pub raw_reg_string: String,
    pub debug: DriverDebugSetup,
    pub trace: DriverTraceSetup,
    pub flash: DriverFlashSetup,
    pub pack: DriverPackSetup,
}

impl Default for TargetDriverSetup {
    fn default() -> Self {
        Self {
            driver_key: "CMSIS_AGDI".into(),
            raw_reg_string: String::new(),
            debug: DriverDebugSetup::default(),
            trace: DriverTraceSetup::default(),
            flash: DriverFlashSetup::default(),
            pack: DriverPackSetup::default(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct DebugTabOptions {
    pub use_simulator: bool,
    pub driver_dll: String,
    pub load_app_at_startup: bool,
    pub run_to_main: bool,
    pub sim_init_file: String,
    pub target_init_file: String,
    pub sim_dll: String,
    pub sim_dll_args: String,
    pub sim_dlg_dll: String,
    pub sim_dlg_args: String,
    pub target_dll: String,
    pub target_dll_args: String,
    pub target_dlg_dll: String,
    pub target_dlg_args: String,
    #[serde(default)]
    pub driver_setup: TargetDriverSetup,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct UtilitiesTabOptions {
    pub use_target_driver_for_flash: bool,
    pub use_external_tool: bool,
    pub update_flash_before_debug: bool,
    pub use_debug_driver: bool,
    pub driver_selection: String,
    pub flash_driver_dll: String,
    pub external_tool_cmd: String,
    pub external_tool_args: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TargetOptions {
    pub project_path: String,
    pub target_name: String,
    pub available_targets: Vec<String>,
    pub device: DeviceTabOptions,
    pub target: TargetTabOptions,
    pub output: OutputTabOptions,
    pub listing: ListingTabOptions,
    pub user: UserTabOptions,
    pub c_cpp: CCppTabOptions,
    pub asm: AsmTabOptions,
    pub linker: LinkerTabOptions,
    pub debug: DebugTabOptions,
    pub utilities: UtilitiesTabOptions,
}

impl TargetOptions {
    fn blank(project_path: &Path, target_name: String, available_targets: Vec<String>) -> Self {
        Self {
            project_path: project_path.to_string_lossy().into_owned(),
            target_name,
            available_targets,
            device: DeviceTabOptions::default(),
            target: TargetTabOptions {
                rom_areas: [
                    MemoryAreaSlot { label: "ROM1".into(), is_on_chip: false, ..Default::default() },
                    MemoryAreaSlot { label: "ROM2".into(), is_on_chip: false, ..Default::default() },
                    MemoryAreaSlot { label: "ROM3".into(), is_on_chip: false, ..Default::default() },
                    MemoryAreaSlot { label: "IROM1".into(), is_on_chip: true, ..Default::default() },
                    MemoryAreaSlot { label: "IROM2".into(), is_on_chip: true, ..Default::default() },
                ],
                ram_areas: [
                    RamAreaSlot { label: "RAM1".into(), is_on_chip: false, ..Default::default() },
                    RamAreaSlot { label: "RAM2".into(), is_on_chip: false, ..Default::default() },
                    RamAreaSlot { label: "RAM3".into(), is_on_chip: false, ..Default::default() },
                    RamAreaSlot { label: "IRAM1".into(), is_on_chip: true, ..Default::default() },
                    RamAreaSlot { label: "IRAM2".into(), is_on_chip: true, ..Default::default() },
                ],
                ..Default::default()
            },
            output: OutputTabOptions {
                create_executable: true,
                debug_info: true,
                hex_format: 1,
                ..Default::default()
            },
            listing: ListingTabOptions::default(),
            user: UserTabOptions::default(),
            c_cpp: CCppTabOptions::default(),
            asm: AsmTabOptions::default(),
            linker: LinkerTabOptions {
                use_memory_layout_from_target: true,
                report_might_fail_as_error: true,
                ..Default::default()
            },
            debug: DebugTabOptions {
                driver_dll: r"BIN\CMSIS_AGDI.dll".into(),
                load_app_at_startup: true,
                run_to_main: true,
                ..Default::default()
            },
            utilities: UtilitiesTabOptions {
                use_target_driver_for_flash: true,
                update_flash_before_debug: true,
                use_debug_driver: true,
                ..Default::default()
            },
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct MemoryRegionUsage {
    pub label: String,
    pub start: u64,
    pub capacity_bytes: u64,
    pub used_bytes: u64,
    pub percent: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct MemoryUsageSummary {
    pub source: String,
    pub flash_used_bytes: u64,
    pub flash_total_bytes: u64,
    pub flash_percent: f64,
    pub ram_used_bytes: u64,
    pub ram_total_bytes: u64,
    pub ram_percent: f64,
    pub code_bytes: Option<u64>,
    pub ro_data_bytes: Option<u64>,
    pub rw_data_bytes: Option<u64>,
    pub zi_data_bytes: Option<u64>,
    pub regions: Vec<MemoryRegionUsage>,
}

fn companion_uvoptx(uvprojx_path: &Path) -> Option<PathBuf> {
    let parent = uvprojx_path.parent()?;
    let stem = uvprojx_path.file_stem()?.to_string_lossy();
    let candidate = parent.join(format!("{stem}.uvoptx"));
    if candidate.exists() {
        Some(candidate)
    } else {
        None
    }
}

fn bool_tag(s: &str) -> bool {
    s.trim() == "1"
}

fn u8_tag(s: &str, default: u8) -> u8 {
    s.trim().parse::<u8>().unwrap_or(default)
}

fn parse_hex_or_dec(s: &str) -> Option<u64> {
    let t = s.trim();
    if t.is_empty() {
        return None;
    }
    if let Some(hex) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        u64::from_str_radix(hex, 16).ok()
    } else {
        t.parse::<u64>().ok()
    }
}

fn extract_cpu_attr(cpu: &str, key: &str) -> Option<String> {
    let needle = format!("{key}(");
    let idx = cpu.find(&needle)?;
    let rest = &cpu[idx + needle.len()..];
    let end = rest.find(')')?;
    Some(rest[..end].trim().to_string())
}

fn parse_cpu_range(val: &str) -> Option<(String, String)> {
    // Handles both "0x08000000-0x0807FFFF" and "0x08000000,0x100000"
    if let Some((start_s, end_s)) = val.split_once('-') {
        let start = parse_hex_or_dec(start_s)?;
        let end = parse_hex_or_dec(end_s)?;
        if end >= start {
            let size = end - start + 1;
            return Some((format!("0x{start:x}"), format!("0x{size:x}")));
        }
    } else if let Some((start_s, size_s)) = val.split_once(',') {
        let start = parse_hex_or_dec(start_s)?;
        let size = parse_hex_or_dec(size_s)?;
        return Some((format!("0x{start:x}"), format!("0x{size:x}")));
    }
    None
}

pub(crate) fn validate_xml(xml: &str, path: &Path) -> McuResult<()> {
    let mut reader = Reader::from_str(xml);
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Eof) => return Ok(()),
            Err(e) => {
                return Err(McuError::new(
                    ErrorCode::InvalidInput,
                    FailureStage::ProjectInspect,
                    format!("XML validation failed for {}: {e}", path.display()),
                    false,
                    "Aborting save to keep project XML valid.",
                ));
            }
            _ => {}
        }
        buf.clear();
    }
}

pub fn load_target_options(uvprojx_path: &Path, target_name: Option<&str>) -> McuResult<TargetOptions> {
    let xml = std::fs::read_to_string(uvprojx_path)
        .map_err(|e| McuError::io(FailureStage::ProjectInspect, e))?;
    let mut opts = parse_target_options_xml(uvprojx_path, &xml, target_name)?;

    if let Some(optx_path) = companion_uvoptx(uvprojx_path) {
        if let Ok(optx_xml) = std::fs::read_to_string(&optx_path) {
            let _ = overlay_uvoptx(&mut opts, &optx_xml);
        }
    }
    Ok(opts)
}

fn parse_target_options_xml(
    uvprojx_path: &Path,
    xml: &str,
    target_name: Option<&str>,
) -> McuResult<TargetOptions> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);

    let mut stack: Vec<String> = Vec::new();
    let mut buf = Vec::new();

    let mut available_targets: Vec<String> = Vec::new();
    let mut all_opts: Vec<TargetOptions> = Vec::new();
    let mut cur: Option<TargetOptions> = None;

    let mut fallback_irom = (String::new(), String::new());
    let mut fallback_iram = (String::new(), String::new());
    let mut cur_ocr_idx: Option<usize> = None;
    let mut cur_mem_kind: Option<&'static str> = None; // "IROM", "IRAM"

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(ref e)) => {
                let tag = String::from_utf8_lossy(e.name().as_ref()).into_owned();
                if tag == "Target" && stack.last().map(|s| s.as_str()) == Some("Targets") {
                    cur = Some(TargetOptions::blank(uvprojx_path, String::new(), Vec::new()));
                    fallback_irom = (String::new(), String::new());
                    fallback_iram = (String::new(), String::new());
                } else if let Some(idx_str) = tag.strip_prefix("OCR_RVCT") {
                    cur_ocr_idx = idx_str.parse::<usize>().ok().filter(|i| (1..=10).contains(i));
                } else if tag == "IROM" && stack.last().map(|s| s.as_str()) == Some("OnChipMemories") {
                    cur_mem_kind = Some("IROM");
                } else if tag == "IRAM" && stack.last().map(|s| s.as_str()) == Some("OnChipMemories") {
                    cur_mem_kind = Some("IRAM");
                }
                stack.push(tag);
            }
            Ok(Event::Text(e)) => {
                let text = e.unescape().unwrap_or_default().into_owned();
                if text.is_empty() {
                    buf.clear();
                    continue;
                }
                let Some(ref mut o) = cur else {
                    buf.clear();
                    continue;
                };
                if stack.iter().any(|s| s == "Groups") {
                    buf.clear();
                    continue;
                }
                let tag = stack.last().map(|s| s.as_str()).unwrap_or("");
                let parent = if stack.len() >= 2 { stack[stack.len() - 2].as_str() } else { "" };

                if let Some(ocr) = cur_ocr_idx {
                    if (1..=5).contains(&ocr) {
                        let slot = &mut o.target.rom_areas[ocr - 1];
                        match tag {
                            "StartAddress" => slot.start = text.clone(),
                            "Size" => slot.size = text.clone(),
                            _ => {}
                        }
                    } else if (6..=10).contains(&ocr) {
                        let slot = &mut o.target.ram_areas[ocr - 6];
                        match tag {
                            "StartAddress" => slot.start = text.clone(),
                            "Size" => slot.size = text.clone(),
                            _ => {}
                        }
                    }
                    buf.clear();
                    continue;
                }
                if let Some(kind) = cur_mem_kind {
                    let pair = if kind == "IROM" { &mut fallback_irom } else { &mut fallback_iram };
                    match tag {
                        "StartAddress" => pair.0 = text,
                        "Size" => pair.1 = text,
                        _ => {}
                    }
                    buf.clear();
                    continue;
                }

                let in_cads = stack.iter().any(|s| s == "Cads");
                let in_aads = stack.iter().any(|s| s == "Aads");
                let in_ldads = stack.iter().any(|s| s == "LDads");

                match (parent, tag) {
                    ("Target", "TargetName") => o.target_name = text,
                    ("Target", "ToolsetName") => o.device.toolset_name = text,
                    ("Target", "pCCUsed") => o.device.compiler_used = text,
                    ("Target", "uAC6") => o.device.use_ac6 = bool_tag(&text),

                    // Device & Common & Output
                    ("TargetCommonOption", "Device") | ("TargetOption", "Device") => o.device.device = text,
                    ("TargetCommonOption", "Vendor") | ("TargetOption", "Vendor") => o.device.vendor = text,
                    ("TargetCommonOption", "PackID") => o.device.pack_id = text,
                    ("TargetCommonOption", "PackURL") => o.device.pack_url = text,
                    ("TargetCommonOption", "Cpu") | ("TargetOption", "Cpu") => o.device.cpu = text,
                    ("TargetCommonOption", "SFDFile") => o.target.svd_file = text,
                    ("TargetCommonOption", "bCustSvd") => o.target.use_custom_svd = bool_tag(&text),
                    ("TargetCommonOption", "OutputDirectory") => o.output.output_dir = text,
                    ("TargetCommonOption", "OutputName") => o.output.output_name = text,
                    ("TargetCommonOption", "CreateExecutable") => o.output.create_executable = bool_tag(&text),
                    ("TargetCommonOption", "CreateLib") => o.output.create_lib = bool_tag(&text),
                    ("TargetCommonOption", "DebugInformation") => o.output.debug_info = bool_tag(&text),
                    ("TargetCommonOption", "BrowseInformation") => o.output.browse_info = bool_tag(&text),
                    ("TargetCommonOption", "CreateHexFile") => o.output.create_hex = bool_tag(&text),
                    ("TargetCommonOption", "HexFormatSelection") => o.output.hex_format = u8_tag(&text, 1),
                    ("TargetCommonOption", "Merge32K") => o.output.merge_32k = bool_tag(&text),
                    ("TargetCommonOption", "CreateBatchFile") => o.output.create_batch_file = bool_tag(&text),
                    ("TargetCommonOption", "ListingPath") => o.listing.listing_path = text,

                    // User tab
                    ("BeforeCompile", t) => assign_user_prog(&mut o.user.before_compile, t, &text),
                    ("BeforeMake", t) => assign_user_prog(&mut o.user.before_make, t, &text),
                    ("AfterMake", t) => assign_user_prog(&mut o.user.after_make, t, &text),

                    // DllOption (Debug)
                    ("DllOption", "SimDllName") => o.debug.sim_dll = text,
                    ("DllOption", "SimDllArguments") => o.debug.sim_dll_args = text,
                    ("DllOption", "SimDlgDll") => o.debug.sim_dlg_dll = text,
                    ("DllOption", "SimDlgDllArguments") => o.debug.sim_dlg_args = text,
                    ("DllOption", "TargetDllName") => o.debug.target_dll = text,
                    ("DllOption", "TargetDllArguments") => o.debug.target_dll_args = text,
                    ("DllOption", "TargetDlgDll") => o.debug.target_dlg_dll = text,
                    ("DllOption", "TargetDlgDllArguments") => o.debug.target_dlg_args = text,

                    // Utilities tab
                    ("Flash1", "UseTargetDll") => o.utilities.use_target_driver_for_flash = bool_tag(&text),
                    ("Flash1", "UseExternalTool") => o.utilities.use_external_tool = bool_tag(&text),
                    ("Flash1", "UpdateFlashBeforeDebugging") => o.utilities.update_flash_before_debug = bool_tag(&text),
                    ("Flash1", "DriverSelection") => o.utilities.driver_selection = text,
                    ("Utilities", "bUseTDR") => o.utilities.use_debug_driver = bool_tag(&text),
                    ("Utilities", "Flash2") => o.utilities.flash_driver_dll = text,
                    ("Utilities", "Flash3") => o.utilities.external_tool_cmd = text,
                    ("Utilities", "Flash4") => o.utilities.external_tool_args = text,

                    // ArmAdsMisc (Target + Listing)
                    ("ArmAdsMisc", "mOS") => o.target.operating_system = u8_tag(&text, 0),
                    ("ArmAdsMisc", "uLtcg") => o.target.cross_module_optim = bool_tag(&text),
                    ("ArmAdsMisc", "useUlib") => o.target.use_microlib = bool_tag(&text),
                    ("ArmAdsMisc", "BigEnd") => o.target.big_endian = bool_tag(&text),
                    ("ArmAdsMisc", "RvdsVP") => o.target.fpu_mode = u8_tag(&text, 0),
                    ("ArmAdsMisc", "RoSelD") => o.target.rom_startup_slot = text.trim().parse::<u8>().ok(),
                    ("ArmAdsMisc", "RwSelD") => o.target.ram_default_slot = text.trim().parse::<u8>().ok(),
                    ("ArmAdsMisc", "Ro1Chk") => o.target.rom_areas[0].enabled = bool_tag(&text),
                    ("ArmAdsMisc", "Ro2Chk") => o.target.rom_areas[1].enabled = bool_tag(&text),
                    ("ArmAdsMisc", "Ro3Chk") => o.target.rom_areas[2].enabled = bool_tag(&text),
                    ("ArmAdsMisc", "Ir1Chk") => o.target.rom_areas[3].enabled = bool_tag(&text),
                    ("ArmAdsMisc", "Ir2Chk") => o.target.rom_areas[4].enabled = bool_tag(&text),
                    ("ArmAdsMisc", "Ra1Chk") => o.target.ram_areas[0].enabled = bool_tag(&text),
                    ("ArmAdsMisc", "Ra2Chk") => o.target.ram_areas[1].enabled = bool_tag(&text),
                    ("ArmAdsMisc", "Ra3Chk") => o.target.ram_areas[2].enabled = bool_tag(&text),
                    ("ArmAdsMisc", "Im1Chk") => o.target.ram_areas[3].enabled = bool_tag(&text),
                    ("ArmAdsMisc", "Im2Chk") => o.target.ram_areas[4].enabled = bool_tag(&text),
                    ("ArmAdsMisc", "NoZi1") => o.target.ram_areas[0].no_init = bool_tag(&text),
                    ("ArmAdsMisc", "NoZi2") => o.target.ram_areas[1].no_init = bool_tag(&text),
                    ("ArmAdsMisc", "NoZi3") => o.target.ram_areas[2].no_init = bool_tag(&text),
                    ("ArmAdsMisc", "NoZi4") => o.target.ram_areas[3].no_init = bool_tag(&text),
                    ("ArmAdsMisc", "NoZi5") => o.target.ram_areas[4].no_init = bool_tag(&text),
                    ("ArmAdsMisc", "GenerateListings") => o.listing.generate_listings = bool_tag(&text),
                    ("ArmAdsMisc", "AdsALst") => o.listing.asm_listing = bool_tag(&text),
                    ("ArmAdsMisc", "AdsACrf") => o.listing.asm_xref = bool_tag(&text),
                    ("ArmAdsMisc", "RvctClst") => o.listing.c_listing = bool_tag(&text),
                    ("ArmAdsMisc", "GenPPlst") => o.listing.preproc_listing = bool_tag(&text),
                    ("ArmAdsMisc", "AdsLLst") => o.listing.linker_listing = bool_tag(&text),
                    ("ArmAdsMisc", "AdsLmap") => o.listing.linker_map = bool_tag(&text),
                    ("ArmAdsMisc", "AdsLcgr") => o.listing.linker_callgraph = bool_tag(&text),
                    ("ArmAdsMisc", "AdsLsym") => o.listing.linker_symbols = bool_tag(&text),
                    ("ArmAdsMisc", "AdsLsxf") => o.listing.linker_xref = bool_tag(&text),
                    ("ArmAdsMisc", "AdsLszi") => o.listing.linker_size = bool_tag(&text),
                    ("ArmAdsMisc", "AdsLtoi") => o.listing.linker_totals = bool_tag(&text),
                    ("ArmAdsMisc", "AdsLsun") => o.listing.linker_unused = bool_tag(&text),
                    ("ArmAdsMisc", "AdsLven") => o.listing.linker_veneers = bool_tag(&text),

                    // C/C++ tab
                    ("Cads", "Optim") => o.c_cpp.optim = u8_tag(&text, 0),
                    ("Cads", "oTime") => o.c_cpp.optimize_for_time = bool_tag(&text),
                    ("Cads", "SplitLS") => o.c_cpp.split_ldm_stm = bool_tag(&text),
                    ("Cads", "OneElfS") => o.c_cpp.one_elf_section_per_func = bool_tag(&text),
                    ("Cads", "Strict") => o.c_cpp.strict_ansi = bool_tag(&text),
                    ("Cads", "EnumInt") => o.c_cpp.enum_is_int = bool_tag(&text),
                    ("Cads", "PlainCh") => o.c_cpp.plain_char_is_signed = bool_tag(&text),
                    ("Cads", "Ropi") => o.c_cpp.ropi = bool_tag(&text),
                    ("Cads", "Rwpi") => o.c_cpp.rwpi = bool_tag(&text),
                    ("Cads", "wLevel") => o.c_cpp.warnings = u8_tag(&text, 2),
                    ("Cads", "uThumb") => o.c_cpp.thumb_mode = bool_tag(&text),
                    ("Cads", "uC99") => o.c_cpp.c99_mode = bool_tag(&text),
                    ("Cads", "uGnu") => o.c_cpp.gnu_extensions = bool_tag(&text),
                    ("Cads", "useXO") => o.c_cpp.execute_only = bool_tag(&text),
                    ("Cads", "v6Lang") => o.c_cpp.ac6_c_lang = u8_tag(&text, 0),
                    ("Cads", "v6LangP") => o.c_cpp.ac6_cpp_lang = u8_tag(&text, 0),
                    ("Cads", "v6Lto") => o.c_cpp.ac6_lto = bool_tag(&text),
                    ("Cads", "v6WtE") => o.c_cpp.ac6_warnings_as_errors = bool_tag(&text),
                    ("Cads", "v6Rtti") => o.c_cpp.ac6_rtti = bool_tag(&text),
                    ("VariousControls", "Define") if in_cads => o.c_cpp.defines = text,
                    ("VariousControls", "Undefine") if in_cads => o.c_cpp.undefines = text,
                    ("VariousControls", "IncludePath") if in_cads => o.c_cpp.include_paths = text,
                    ("VariousControls", "MiscControls") if in_cads => o.c_cpp.misc_controls = text,

                    // Asm tab
                    ("Aads", "interw") => o.asm.interwork = bool_tag(&text),
                    ("Aads", "Ropi") => o.asm.ropi = bool_tag(&text),
                    ("Aads", "Rwpi") => o.asm.rwpi = bool_tag(&text),
                    ("Aads", "thumb") => o.asm.thumb = bool_tag(&text),
                    ("Aads", "SplitLS") => o.asm.split_ldm_stm = bool_tag(&text),
                    ("Aads", "SwStkChk") => o.asm.sw_stack_check = bool_tag(&text),
                    ("Aads", "NoWarn") => o.asm.no_warnings = bool_tag(&text),
                    ("Aads", "useXO") => o.asm.execute_only = bool_tag(&text),
                    ("Aads", "uClangAs") => o.asm.use_clang_asm = bool_tag(&text),
                    ("VariousControls", "Define") if in_aads => o.asm.defines = text,
                    ("VariousControls", "Undefine") if in_aads => o.asm.undefines = text,
                    ("VariousControls", "IncludePath") if in_aads => o.asm.include_paths = text,
                    ("VariousControls", "MiscControls") if in_aads => o.asm.misc_controls = text,

                    // Linker tab
                    ("LDads", "umfTarg") if in_ldads => o.linker.use_memory_layout_from_target = bool_tag(&text),
                    ("LDads", "Ropi") if in_ldads => o.linker.ropi = bool_tag(&text),
                    ("LDads", "Rwpi") if in_ldads => o.linker.rwpi = bool_tag(&text),
                    ("LDads", "noStLib") if in_ldads => o.linker.dont_use_std_startup = bool_tag(&text),
                    ("LDads", "RepFail") if in_ldads => o.linker.report_might_fail_as_error = bool_tag(&text),
                    ("LDads", "TextAddressRange") if in_ldads => o.linker.ro_base = text,
                    ("LDads", "DataAddressRange") if in_ldads => o.linker.rw_base = text,
                    ("LDads", "pXoBase") if in_ldads => o.linker.xo_base = text,
                    ("LDads", "ScatterFile") if in_ldads => o.linker.scatter_file = text,
                    ("LDads", "Misc") if in_ldads => o.linker.misc_controls = text,
                    ("LDads", "DisabledWarnings") if in_ldads => o.linker.disabled_warnings = text,
                    _ => {}
                }
            }
            Ok(Event::End(ref e)) => {
                let tag = String::from_utf8_lossy(e.name().as_ref()).into_owned();
                if tag.starts_with("OCR_RVCT") {
                    cur_ocr_idx = None;
                } else if tag == "IROM" || tag == "IRAM" {
                    cur_mem_kind = None;
                }
                stack.pop();
                if tag == "Target" && stack.last().map(|s| s.as_str()) == Some("Targets") {
                    if let Some(mut o) = cur.take() {
                        // Derive xtal from CPU CLOCK(...) if available
                        if let Some(clk) = extract_cpu_attr(&o.device.cpu, "CLOCK") {
                            if let Ok(hz) = clk.parse::<f64>() {
                                o.target.xtal_mhz = format_mhz(hz);
                            }
                        }
                        // Fallback memory areas from <OnChipMemories> or <Cpu>
                        if o.target.rom_areas[3].size.is_empty() || parse_hex_or_dec(&o.target.rom_areas[3].size).unwrap_or(0) == 0 {
                            if !fallback_irom.1.is_empty() {
                                o.target.rom_areas[3].start = fallback_irom.0.clone();
                                o.target.rom_areas[3].size = fallback_irom.1.clone();
                            } else if let Some(raw) = extract_cpu_attr(&o.device.cpu, "IROM") {
                                if let Some((st, sz)) = parse_cpu_range(&raw) {
                                    o.target.rom_areas[3].start = st;
                                    o.target.rom_areas[3].size = sz;
                                }
                            }
                        }
                        if o.target.ram_areas[3].size.is_empty() || parse_hex_or_dec(&o.target.ram_areas[3].size).unwrap_or(0) == 0 {
                            if !fallback_iram.1.is_empty() {
                                o.target.ram_areas[3].start = fallback_iram.0.clone();
                                o.target.ram_areas[3].size = fallback_iram.1.clone();
                            } else if let Some(raw) = extract_cpu_attr(&o.device.cpu, "IRAM") {
                                if let Some((st, sz)) = parse_cpu_range(&raw) {
                                    o.target.ram_areas[3].start = st;
                                    o.target.ram_areas[3].size = sz;
                                }
                            }
                        }
                        if o.target.ram_areas[4].size.is_empty() || parse_hex_or_dec(&o.target.ram_areas[4].size).unwrap_or(0) == 0 {
                            if let Some(raw) = extract_cpu_attr(&o.device.cpu, "IRAM2") {
                                if let Some((st, sz)) = parse_cpu_range(&raw) {
                                    o.target.ram_areas[4].start = st;
                                    o.target.ram_areas[4].size = sz;
                                }
                            }
                        }
                        // Clean zero placeholders for unused slots so UI looks crisp like Keil
                        for slot in &mut o.target.rom_areas {
                            if slot.start == "0x0" && slot.size == "0x0" {
                                slot.start.clear();
                                slot.size.clear();
                            }
                        }
                        for slot in &mut o.target.ram_areas {
                            if slot.start == "0x0" && slot.size == "0x0" {
                                slot.start.clear();
                                slot.size.clear();
                            }
                        }
                        available_targets.push(o.target_name.clone());
                        all_opts.push(o);
                    }
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => {
                return Err(McuError::new(
                    ErrorCode::InvalidInput,
                    FailureStage::ProjectInspect,
                    format!("XML parse error in {}: {e}", uvprojx_path.display()),
                    false,
                    "Verify the .uvprojx file is valid XML.",
                ));
            }
            _ => {}
        }
        buf.clear();
    }

    let mut chosen = if let Some(name) = target_name {
        all_opts.into_iter().find(|o| o.target_name == name).ok_or_else(|| {
            McuError::new(
                ErrorCode::NotFound,
                FailureStage::ProjectInspect,
                format!("Target '{name}' not found in {}", uvprojx_path.display()),
                false,
                "Pick an existing target name.",
            )
        })?
    } else {
        all_opts.into_iter().next().ok_or_else(|| {
            McuError::new(
                ErrorCode::NotFound,
                FailureStage::ProjectInspect,
                format!("No <Target> found in {}", uvprojx_path.display()),
                false,
                "Verify the .uvprojx contains at least one target.",
            )
        })?
    };
    chosen.available_targets = available_targets;
    Ok(chosen)
}

fn format_mhz(hz: f64) -> String {
    let mhz = hz / 1_000_000.0;
    if (mhz - mhz.round()).abs() < 1e-6 {
        format!("{mhz:.1}")
    } else {
        format!("{mhz:.3}").trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

fn assign_user_prog(p: &mut UserPhaseProgs, tag: &str, val: &str) {
    match tag {
        "RunUserProg1" => p.run1 = bool_tag(val),
        "RunUserProg2" => p.run2 = bool_tag(val),
        "UserProg1Name" => p.prog1 = val.to_string(),
        "UserProg2Name" => p.prog2 = val.to_string(),
        "UserProg1Dos16Mode" => p.dos16_1 = bool_tag(val),
        "UserProg2Dos16Mode" => p.dos16_2 = bool_tag(val),
        "nStopU1X" | "nStopB1X" | "nStopA1X" => p.stop1 = bool_tag(val),
        "nStopU2X" | "nStopB2X" | "nStopA2X" => p.stop2 = bool_tag(val),
        _ => {}
    }
}

fn overlay_uvoptx(opts: &mut TargetOptions, xml: &str) -> McuResult<()> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);
    let mut stack: Vec<String> = Vec::new();
    let mut buf = Vec::new();
    let mut in_matching_target = false;
    let mut cur_target_name = String::new();
    let mut reg_entries: Vec<(String, String)> = Vec::new();
    let mut cur_reg_key = String::new();
    let mut cur_reg_name = String::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(ref e)) => {
                let tag = String::from_utf8_lossy(e.name().as_ref()).into_owned();
                if tag == "Target" {
                    in_matching_target = false;
                    cur_target_name.clear();
                    reg_entries.clear();
                } else if tag == "SetRegEntry" {
                    cur_reg_key.clear();
                    cur_reg_name.clear();
                }
                stack.push(tag);
            }
            Ok(Event::Text(e)) => {
                let text = e.unescape().unwrap_or_default().into_owned();
                let tag = stack.last().map(|s| s.as_str()).unwrap_or("");
                let parent = if stack.len() >= 2 { stack[stack.len() - 2].as_str() } else { "" };
                if parent == "Target" && tag == "TargetName" {
                    cur_target_name = text;
                    in_matching_target = cur_target_name == opts.target_name;
                    buf.clear();
                    continue;
                }
                if !in_matching_target {
                    buf.clear();
                    continue;
                }
                match (parent, tag) {
                    ("TargetOption", "CLKADS") => {
                        if let Ok(hz) = text.trim().parse::<f64>() {
                            opts.target.xtal_mhz = format_mhz(hz);
                        }
                    }
                    ("OPTTT", "BeepAtEnd") => opts.user.beep_at_end = bool_tag(&text),
                    ("DebugOpt", "sRunDeb") => opts.user.start_debug_after_build = bool_tag(&text),
                    ("DebugOpt", "uSim") => {
                        if bool_tag(&text) {
                            opts.debug.use_simulator = true;
                        }
                    }
                    ("DebugOpt", "uTrg") => {
                        if bool_tag(&text) {
                            opts.debug.use_simulator = false;
                        }
                    }
                    ("DebugOpt", "tLdApp") => opts.debug.load_app_at_startup = bool_tag(&text),
                    ("DebugOpt", "tGomain") => opts.debug.run_to_main = bool_tag(&text),
                    ("DebugOpt", "sIfile") => opts.debug.sim_init_file = text,
                    ("DebugOpt", "tIfile") => opts.debug.target_init_file = text,
                    ("DebugOpt", "pMon") => opts.debug.driver_dll = text,
                    ("DebugOpt", "bEvRecOn") => opts.debug.driver_setup.pack.enable_dbgconf = bool_tag(&text),
                    ("SetRegEntry", "Key") => cur_reg_key = text,
                    ("SetRegEntry", "Name") => cur_reg_name = text,
                    _ => {}
                }
            }
            Ok(Event::End(ref e)) => {
                let tag = String::from_utf8_lossy(e.name().as_ref()).into_owned();
                if tag == "SetRegEntry" && in_matching_target && !cur_reg_key.is_empty() {
                    reg_entries.push((cur_reg_key.clone(), cur_reg_name.clone()));
                } else if tag == "Target" {
                    if in_matching_target {
                        let active_key = driver_key_for_dll(&opts.debug.driver_dll);
                        let matched = reg_entries
                            .iter()
                            .find(|(k, _)| k.eq_ignore_ascii_case(active_key))
                            .or_else(|| {
                                reg_entries.iter().find(|(k, _)| {
                                    matches!(
                                        k.as_str(),
                                        "CMSIS_AGDI" | "ST-LINKIII-KEIL_SWO" | "JL2CM3" | "UL2CM3"
                                    )
                                })
                            });
                        let saved_pack_en = opts.debug.driver_setup.pack.enable_dbgconf;
                        opts.debug.driver_setup.driver_key = active_key.to_string();
                        if let Some((_k, raw)) = matched {
                            opts.debug.driver_setup = parse_driver_reg_string(active_key, raw);
                        }
                        opts.debug.driver_setup.pack.enable_dbgconf = saved_pack_en;
                        opts.debug.driver_setup.pack.pack_id = opts.device.pack_id.clone();
                        opts.debug.driver_setup.pack.pack_url = opts.device.pack_url.clone();
                    }
                    in_matching_target = false;
                }
                stack.pop();
            }
            Ok(Event::Eof) => break,
            Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    Ok(())
}

pub fn driver_key_for_dll(dll: &str) -> &'static str {
    let lower = dll.to_ascii_lowercase();
    if lower.contains("st-link") || lower.contains("stlink") {
        "ST-LINKIII-KEIL_SWO"
    } else if lower.contains("jl2cm3") || lower.contains("jlink") {
        "JL2CM3"
    } else if lower.contains("ul2cm3") || lower.contains("ulink") {
        "UL2CM3"
    } else {
        "CMSIS_AGDI"
    }
}

pub fn ntsel_for_driver_key(key: &str) -> u8 {
    match key {
        "UL2CM3" => 0,
        "JL2CM3" => 4,
        "ST-LINKIII-KEIL_SWO" => 6,
        _ => 3, // CMSIS_AGDI
    }
}

fn clock_khz_from_speed_idx(idx: u32) -> u32 {
    match idx {
        0 => 10_000,
        1 => 5_000,
        2 => 2_000,
        3 => 1_000,
        4 => 500,
        5 => 200,
        6 => 100,
        7 => 50,
        8 => 20,
        9 => 5_000, // Keil CMSIS_AGDI default 5MHz
        10 => 10,
        11 => 5,
        _ => 5_000,
    }
}

fn speed_idx_from_clock_khz(khz: u32) -> u32 {
    match khz {
        10_000.. => 0,
        5_000..=9_999 => 9,
        2_000..=4_999 => 2,
        1_000..=1_999 => 3,
        500..=999 => 4,
        200..=499 => 5,
        100..=199 => 6,
        50..=99 => 7,
        20..=49 => 8,
        10..=19 => 10,
        _ => 11,
    }
}

fn tokenize_driver_flags(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    let mut paren_depth = 0usize;
    let bytes = raw.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let ch = bytes[i] as char;
        match ch {
            '"' => {
                in_quotes = !in_quotes;
                cur.push(ch);
            }
            '(' if !in_quotes => {
                paren_depth += 1;
                cur.push(ch);
            }
            ')' if !in_quotes => {
                paren_depth = paren_depth.saturating_sub(1);
                cur.push(ch);
            }
            c if c.is_whitespace() && !in_quotes && paren_depth == 0 => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            _ => cur.push(ch),
        }
        i += 1;
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn strip_parens(s: &str) -> &str {
    s.strip_prefix('(')
        .and_then(|x| x.strip_suffix(')'))
        .unwrap_or(s)
}

fn strip_quotes(s: &str) -> &str {
    s.strip_prefix('"')
        .and_then(|x| x.strip_suffix('"'))
        .unwrap_or(s)
}

pub fn parse_driver_reg_string(driver_key: &str, raw: &str) -> TargetDriverSetup {
    let mut setup = TargetDriverSetup {
        driver_key: driver_key.to_string(),
        raw_reg_string: raw.to_string(),
        ..Default::default()
    };

    // Strip UL2CM3(...) outer wrapper if present
    let inner = raw
        .trim()
        .strip_prefix("UL2CM3(")
        .and_then(|x| x.strip_suffix(')'))
        .unwrap_or(raw);

    let tokens = tokenize_driver_flags(inner);
    let mut dev_names: std::collections::BTreeMap<usize, String> = std::collections::BTreeMap::new();
    let mut dev_ids: std::collections::BTreeMap<usize, String> = std::collections::BTreeMap::new();
    let mut dev_irs: std::collections::BTreeMap<usize, u32> = std::collections::BTreeMap::new();
    let mut algo_ff: std::collections::BTreeMap<usize, String> = std::collections::BTreeMap::new();
    let mut algo_fs: std::collections::BTreeMap<usize, String> = std::collections::BTreeMap::new();
    let mut algo_fl: std::collections::BTreeMap<usize, String> = std::collections::BTreeMap::new();
    let mut algo_fp: std::collections::BTreeMap<usize, String> = std::collections::BTreeMap::new();

    for tok in &tokens {
        if let Some(v) = tok.strip_prefix("-X") {
            setup.debug.adapter_name = strip_quotes(v).to_string();
        } else if let Some(v) = tok.strip_prefix("-U") {
            if !v.is_empty() {
                setup.debug.serial_no = strip_quotes(v).to_string();
            }
        } else if let Some(v) = tok.strip_prefix("-S") {
            if let Ok(idx) = v.trim().parse::<u32>() {
                setup.debug.max_clock_khz = clock_khz_from_speed_idx(idx);
            }
        } else if let Some(v) = tok.strip_prefix("-O") {
            if let Ok(flags) = v.trim().parse::<u32>() {
                setup.debug.port = if (flags & 0x02) != 0 { "SW".into() } else { "JTAG".into() };
                setup.debug.swj = (flags & 0x04) != 0 || (flags & 0x02) != 0;
                setup.debug.verify_code_download = (flags & 0x10) != 0;
                setup.debug.download_to_flash = (flags & 0x20) != 0;
                setup.debug.reset_after_connect = (flags & 0x80) != 0;
                setup.debug.cache_code = (flags & 0x08) != 0 || flags == 206;
                setup.debug.cache_memory = (flags & 0x40) != 0 || flags == 206;
                setup.debug.log_debug_accesses = (flags & 0x100) != 0;
                setup.debug.stop_after_reset = (flags & 0x200) != 0;
                setup.debug.connect_mode = match (flags >> 10) & 0x03 {
                    1 => "under_reset".into(),
                    2 => "pre_reset".into(),
                    _ => "normal".into(),
                };
                setup.debug.reset_mode = match (flags >> 12) & 0x03 {
                    1 => "hw_reset".into(),
                    2 => "vectreset".into(),
                    3 => "autodetect".into(),
                    _ => "sysresetreq".into(),
                };
            }
        } else if let Some(v) = tok.strip_prefix("-P") {
            if let Ok(ap) = u32::from_str_radix(v.trim(), 16) {
                setup.debug.ap_index = ap;
            }
        } else if let Some(v) = tok.strip_prefix("-N") {
            if v.len() >= 2 {
                if let Ok(idx) = v[..2].parse::<usize>() {
                    dev_names.insert(idx, strip_quotes(strip_parens(&v[2..])).to_string());
                }
            }
        } else if let Some(v) = tok.strip_prefix("-D") {
            if v.len() >= 2 {
                if let Ok(idx) = v[..2].parse::<usize>() {
                    let id = strip_parens(&v[2..]).trim();
                    let formatted = if id.to_ascii_lowercase().starts_with("0x") {
                        id.to_string()
                    } else {
                        format!("0x{}", id.to_ascii_uppercase())
                    };
                    dev_ids.insert(idx, formatted);
                }
            }
        } else if let Some(v) = tok.strip_prefix("-L") {
            if v.len() >= 2 {
                if let Ok(idx) = v[..2].parse::<usize>() {
                    if let Ok(ir) = strip_parens(&v[2..]).trim().parse::<u32>() {
                        dev_irs.insert(idx, ir);
                    }
                }
            }
        } else if let Some(v) = tok.strip_prefix("-TO") {
            if let Ok(to) = v.trim().parse::<u32>() {
                setup.trace.trace_enable = (to & 0x01) != 0;
            }
        } else if let Some(v) = tok.strip_prefix("-TC") {
            if let Ok(hz) = v.trim().parse::<f64>() {
                setup.trace.core_clock_mhz = format_mhz(hz);
            }
        } else if let Some(v) = tok.strip_prefix("-TT") {
            if let Ok(hz) = v.trim().parse::<f64>() {
                setup.trace.swo_clock_mhz = format_mhz(hz);
            }
        } else if let Some(v) = tok.strip_prefix("-TP") {
            setup.trace.trace_port = match v.trim() {
                "21" => "swo_uart".into(),
                "0" => "sync_4bit".into(),
                "1" => "sync_2bit".into(),
                "2" => "sync_1bit".into(),
                _ => "swo_manchester".into(),
            };
        } else if let Some(v) = tok.strip_prefix("-TDS") {
            if let Ok(tds) = u32::from_str_radix(v.trim(), 16) {
                setup.trace.swo_autodetect = (tds & 0x8000) != 0;
                setup.trace.swo_prescaler = tds & 0x7FFF;
            }
        } else if let Some(v) = tok.strip_prefix("-TDT") {
            if let Ok(tdt) = u32::from_str_radix(v.trim(), 16) {
                setup.trace.timestamps_enable = (tdt & 0x01) != 0;
                setup.trace.timestamps_prescaler = ((tdt >> 1) & 0x03) as u8;
                setup.trace.pc_sampling_enable = (tdt & 0x08) != 0;
                setup.trace.pc_sampling_prescaler = ((tdt >> 4) & 0x0F) as u8;
            }
        } else if let Some(v) = tok.strip_prefix("-TDC") {
            if let Ok(tdc) = u32::from_str_radix(v.trim(), 16) {
                setup.trace.trace_events_mask = tdc;
            }
        } else if let Some(v) = tok.strip_prefix("-TIE") {
            if let Ok(tie) = u32::from_str_radix(v.trim(), 16) {
                setup.trace.itm_enable_mask = tie;
            }
        } else if let Some(v) = tok.strip_prefix("-TIP") {
            if let Ok(tip) = u32::from_str_radix(v.trim(), 16) {
                setup.trace.itm_privilege_mask = tip;
            }
        } else if let Some(v) = tok.strip_prefix("-FO") {
            if let Ok(fo) = v.trim().parse::<u32>() {
                setup.flash.erase_mode = if (fo & 0x10) != 0 {
                    "erase_full_chip".into()
                } else if (fo & 0x01) != 0 {
                    "erase_sectors".into()
                } else {
                    "do_not_erase".into()
                };
                setup.flash.program = (fo & 0x02) != 0;
                setup.flash.verify = (fo & 0x04) != 0;
                setup.flash.reset_and_run = (fo & 0x08) != 0;
            }
        } else if let Some(v) = tok.strip_prefix("-FD") {
            setup.flash.ram_start = format!("0x{}", v.trim().to_ascii_uppercase());
        } else if let Some(v) = tok.strip_prefix("-FC") {
            if let Ok(sz) = u32::from_str_radix(v.trim(), 16) {
                setup.flash.ram_size = format!("0x{sz:08X}");
            }
        } else if let Some(v) = tok.strip_prefix("-FF") {
            if let Some(ch) = v.chars().next() {
                if let Some(idx) = ch.to_digit(10) {
                    algo_ff.insert(idx as usize, v[1..].to_string());
                }
            }
        } else if let Some(v) = tok.strip_prefix("-FS") {
            if let Some(ch) = v.chars().next() {
                if let Some(idx) = ch.to_digit(10) {
                    if let Ok(st) = u64::from_str_radix(v[1..].trim(), 16) {
                        algo_fs.insert(idx as usize, format!("0x{st:08X}"));
                    }
                }
            }
        } else if let Some(v) = tok.strip_prefix("-FL") {
            if let Some(ch) = v.chars().next() {
                if let Some(idx) = ch.to_digit(10) {
                    if let Ok(sz) = u64::from_str_radix(v[1..].trim(), 16) {
                        algo_fl.insert(idx as usize, format!("0x{sz:08X}"));
                    }
                }
            }
        } else if let Some(v) = tok.strip_prefix("-FP") {
            if let Some(ch) = v.chars().next() {
                if let Some(idx) = ch.to_digit(10) {
                    algo_fp.insert(idx as usize, strip_parens(&v[1..]).to_string());
                }
            }
        }
    }

    for idx in dev_ids.keys().chain(dev_names.keys()) {
        if setup.debug.devices.len() <= *idx {
            setup.debug.devices.push(SwDeviceEntry {
                idcode: dev_ids.get(idx).cloned().unwrap_or_default(),
                device_name: dev_names.get(idx).cloned().unwrap_or_default(),
                ir_len: dev_irs.get(idx).copied().unwrap_or(0),
            });
        }
    }
    let mut algo_indices: std::collections::BTreeSet<usize> = std::collections::BTreeSet::new();
    algo_indices.extend(algo_ff.keys().copied());
    algo_indices.extend(algo_fp.keys().copied());
    for idx in algo_indices {
        setup.flash.algorithms.push(FlashAlgoEntry {
            name: algo_ff.get(&idx).cloned().unwrap_or_default(),
            start: algo_fs.get(&idx).cloned().unwrap_or_else(|| "0x08000000".into()),
            size: algo_fl.get(&idx).cloned().unwrap_or_else(|| "0x00100000".into()),
            path: algo_fp.get(&idx).cloned().unwrap_or_default(),
            device_type: "On-chip Flash".into(),
        });
    }
    setup
}

pub fn serialize_driver_reg_string(setup: &TargetDriverSetup) -> String {
    let mut parts: Vec<String> = Vec::new();
    let d = &setup.debug;
    parts.push(format!(r#"-X"{}""#, d.adapter_name));
    parts.push(format!("-U{}", if d.serial_no.trim().is_empty() { "Any" } else { d.serial_no.trim() }));

    let mut o_flags: u32 = 0;
    if d.port.eq_ignore_ascii_case("SW") { o_flags |= 0x02; }
    if d.swj { o_flags |= 0x04; }
    if d.cache_code { o_flags |= 0x08; }
    if d.verify_code_download { o_flags |= 0x10; }
    if d.download_to_flash { o_flags |= 0x20; }
    if d.cache_memory { o_flags |= 0x40; }
    if d.reset_after_connect { o_flags |= 0x80; }
    if d.log_debug_accesses { o_flags |= 0x100; }
    if d.stop_after_reset { o_flags |= 0x200; }
    let conn_bits: u32 = match d.connect_mode.as_str() {
        "under_reset" => 1,
        "pre_reset" => 2,
        _ => 0,
    };
    let reset_bits: u32 = match d.reset_mode.as_str() {
        "hw_reset" => 1,
        "vectreset" => 2,
        "autodetect" => 3,
        _ => 0,
    };
    o_flags |= (conn_bits << 10) | (reset_bits << 12);
    parts.push(format!("-O{o_flags}"));
    parts.push(format!("-S{}", speed_idx_from_clock_khz(d.max_clock_khz)));
    parts.push("-C0".into());
    parts.push(format!("-P{:08X}", d.ap_index));

    for (i, dev) in d.devices.iter().enumerate() {
        parts.push(format!(r#"-N{i:02}("{}")"#, dev.device_name));
        let clean_id = dev.idcode.trim().trim_start_matches("0x").trim_start_matches("0X");
        parts.push(format!("-D{i:02}({clean_id})"));
        parts.push(format!("-L{i:02}({})", dev.ir_len));
    }

    let t = &setup.trace;
    let to_val: u32 = if t.trace_enable { 65555 } else { 65554 };
    parts.push(format!("-TO{to_val}"));
    let tc_hz = (t.core_clock_mhz.trim().parse::<f64>().unwrap_or(10.0) * 1_000_000.0).round() as u64;
    let tt_hz = (t.swo_clock_mhz.trim().parse::<f64>().unwrap_or(10.0) * 1_000_000.0).round() as u64;
    parts.push(format!("-TC{tc_hz}"));
    parts.push(format!("-TT{tt_hz}"));
    let tp_code = match t.trace_port.as_str() {
        "swo_uart" => "21",
        "sync_4bit" => "0",
        "sync_2bit" => "1",
        "sync_1bit" => "2",
        _ => "20",
    };
    parts.push(format!("-TP{tp_code}"));
    let tds = (if t.swo_autodetect { 0x8000 } else { 0 }) | (t.swo_prescaler & 0x7FFF);
    parts.push(format!("-TDS{tds:X}"));
    let tdt = (if t.timestamps_enable { 1 } else { 0 })
        | ((t.timestamps_prescaler as u32 & 0x03) << 1)
        | (if t.pc_sampling_enable { 8 } else { 0 })
        | ((t.pc_sampling_prescaler as u32 & 0x0F) << 4);
    parts.push(format!("-TDT{tdt:X}"));
    parts.push(format!("-TDC{:X}", t.trace_events_mask));
    parts.push(format!("-TIE{:X}", t.itm_enable_mask));
    parts.push(format!("-TIP{:X}", t.itm_privilege_mask));

    let f = &setup.flash;
    let mut fo: u32 = match f.erase_mode.as_str() {
        "erase_full_chip" => 0x10,
        "erase_sectors" => 0x01,
        _ => 0x00,
    };
    if f.program { fo |= 0x02; }
    if f.verify { fo |= 0x04; }
    if f.reset_and_run { fo |= 0x08; }
    parts.push(format!("-FO{fo}"));
    let fd = f.ram_start.trim().trim_start_matches("0x").trim_start_matches("0X");
    let fc = f.ram_size.trim().trim_start_matches("0x").trim_start_matches("0X").trim_start_matches('0');
    parts.push(format!("-FD{}", if fd.is_empty() { "20000000" } else { fd }));
    parts.push(format!("-FC{}", if fc.is_empty() { "8000" } else { fc }));
    parts.push(format!("-FN{}", f.algorithms.len()));
    for (i, algo) in f.algorithms.iter().enumerate() {
        let fs = algo.start.trim().trim_start_matches("0x").trim_start_matches("0X").trim_start_matches('0');
        let fl = algo.size.trim().trim_start_matches("0x").trim_start_matches("0X").trim_start_matches('0');
        parts.push(format!("-FF{i}{}", algo.name));
        parts.push(format!("-FS{i}{}", if fs.is_empty() { "8000000" } else { fs }));
        parts.push(format!("-FL{i}{}", if fl.is_empty() { "100000" } else { fl }));
        parts.push(format!("-FP{i}({})", algo.path));
    }

    let body = parts.join(" ");
    if setup.driver_key == "UL2CM3" {
        format!("UL2CM3({body})")
    } else {
        body
    }
}

fn patch_uvoptx_driver_registry(seg: &mut String, driver_key: &str, reg_value: &str) {
    let esc_val = escape_xml(reg_value);
    if let Some((_, rs, re, _)) = find_tag_span(seg, "TargetDriverDllRegistry", 0) {
        let mut reg_block = seg[rs..re].to_string();
        let mut scan = 0;
        let mut replaced = false;
        while let Some((es, eis, eie, ee)) = find_tag_span(&reg_block, "SetRegEntry", scan) {
            let entry_inner = &reg_block[eis..eie];
            if let Some((_, ks, ke, _)) = find_tag_span(entry_inner, "Key", 0) {
                if entry_inner[ks..ke].trim().eq_ignore_ascii_case(driver_key) {
                    let mut entry_mut = entry_inner.to_string();
                    if let Some((ns, _, _, ne)) = find_tag_span(&entry_mut, "Name", 0) {
                        entry_mut.replace_range(ns..ne, &format!("<Name>{esc_val}</Name>"));
                    } else {
                        entry_mut.push_str(&format!("          <Name>{esc_val}</Name>\n"));
                    }
                    let new_entry = format!("<SetRegEntry>{entry_mut}</SetRegEntry>");
                    reg_block.replace_range(es..ee, &new_entry);
                    replaced = true;
                    break;
                }
            }
            scan = ee;
        }
        if !replaced {
            reg_block.push_str(&format!(
                "        <SetRegEntry>\n          <Number>0</Number>\n          <Key>{driver_key}</Key>\n          <Name>{esc_val}</Name>\n        </SetRegEntry>\n"
            ));
        }
        seg.replace_range(rs..re, &reg_block);
    } else if let Some((_, _, _, dbg_end)) = find_tag_span(seg, "DebugOpt", 0) {
        let snippet = format!(
            "\n      <TargetDriverDllRegistry>\n        <SetRegEntry>\n          <Number>0</Number>\n          <Key>{driver_key}</Key>\n          <Name>{esc_val}</Name>\n        </SetRegEntry>\n      </TargetDriverDllRegistry>"
        );
        seg.insert_str(dbg_end, &snippet);
    }
}

pub fn list_available_flm_algorithms(device_hint: Option<&str>) -> Vec<FlashAlgoEntry> {
    let mut roots = vec![
        PathBuf::from(r"D:\Program File\Keil v5\ARM\Flash"),
        PathBuf::from(r"C:\Keil_v5\ARM\Flash"),
        PathBuf::from(r"D:\Documents\Keil_Pack"),
        PathBuf::from(r"C:\Keil_v5\ARM\PACK"),
        PathBuf::from(r"D:\Program File\Keil v5\ARM\PACK"),
    ];
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        roots.push(PathBuf::from(local).join("Arm").join("Packs"));
    }
    let hint_lower = device_hint
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty());
    let mut found = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for root in roots {
        if !root.is_dir() {
            continue;
        }
        collect_flm_files(&root, 5, &mut seen, &mut found);
        if found.len() >= 200 {
            break;
        }
    }
    if let Some(ref hint) = hint_lower {
        let prefix: String = hint.chars().take(7).collect();
        found.sort_by_key(|a| {
            let nl = a.name.to_ascii_lowercase();
            let hit = nl.contains(hint) || (!prefix.is_empty() && nl.contains(&prefix));
            (!hit, nl)
        });
    } else {
        found.sort_by(|a, b| a.name.cmp(&b.name));
    }
    found.truncate(200);
    found
}

fn collect_flm_files(
    dir: &Path,
    depth: u8,
    seen: &mut std::collections::HashSet<String>,
    out: &mut Vec<FlashAlgoEntry>,
) {
    if depth == 0 || out.len() >= 200 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if out.len() >= 200 {
            break;
        }
        let path = entry.path();
        if path.is_file() {
            let is_flm = path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("flm"));
            if is_flm {
                let name = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("")
                    .to_string();
                let key = name.to_ascii_lowercase();
                if seen.insert(key) {
                    let size = if name.contains("2048") {
                        "0x00200000"
                    } else if name.contains("1024") {
                        "0x00100000"
                    } else if name.contains("512") {
                        "0x00080000"
                    } else {
                        "0x00100000"
                    };
                    out.push(FlashAlgoEntry {
                        name,
                        start: "0x08000000".into(),
                        size: size.into(),
                        path: path.to_string_lossy().into_owned(),
                        device_type: "On-chip Flash".into(),
                    });
                }
            }
        } else if path.is_dir() {
            collect_flm_files(&path, depth - 1, seen, out);
        }
    }
}

// ---- Surgical Non-Destructive XML Patcher ----

pub(crate) fn escape_xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

pub(crate) fn find_tag_span(src: &str, tag: &str, from: usize) -> Option<(usize, usize, usize, usize)> {
    // Returns (open_start, inner_start, inner_end, close_end) for `<tag>...</tag>` or `<tag/>`.
    let open_needle = format!("<{tag}");
    let mut pos = from;
    while let Some(rel) = src[pos..].find(&open_needle) {
        let start = pos + rel;
        let after_name = start + open_needle.len();
        let next_ch = src[after_name..].chars().next()?;
        if next_ch != '>' && next_ch != '/' && !next_ch.is_whitespace() {
            pos = after_name;
            continue;
        }
        let gt_rel = src[after_name..].find('>')?;
        let gt_pos = after_name + gt_rel;
        if src[..gt_pos].ends_with('/') {
            // Self-closing tag
            return Some((start, gt_pos + 1, gt_pos + 1, gt_pos + 1));
        }
        let inner_start = gt_pos + 1;
        let open_tok = format!("<{tag}");
        let close_tok = format!("</{tag}>");
        let mut depth = 1usize;
        let mut scan = inner_start;
        while depth > 0 {
            let next_open = src[scan..].find(&open_tok).map(|r| scan + r);
            let next_close = src[scan..].find(&close_tok).map(|r| scan + r);
            match (next_open, next_close) {
                (_, None) => return None,
                (Some(o), Some(c)) if o < c => {
                    let after_o = o + open_tok.len();
                    let ch = src[after_o..].chars().next().unwrap_or(' ');
                    if ch == '>' || ch == '/' || ch.is_whitespace() {
                        if let Some(ogt) = src[after_o..].find('>') {
                            if !src[..after_o + ogt].ends_with('/') {
                                depth += 1;
                            }
                            scan = after_o + ogt + 1;
                            continue;
                        }
                    }
                    scan = after_o;
                }
                (_, Some(c)) => {
                    depth -= 1;
                    if depth == 0 {
                        return Some((start, inner_start, c, c + close_tok.len()));
                    }
                    scan = c + close_tok.len();
                }
            }
        }
    }
    None
}

pub(crate) fn set_direct_child_text(xml: &mut String, parent_tag: &str, child_tag: &str, value: &str, indent: &str) {
    let escaped = escape_xml(value);
    let Some((_p_open, p_in_start, p_in_end, _p_close)) = find_tag_span(xml, parent_tag, 0) else {
        return;
    };
    let parent_slice = &xml[p_in_start..p_in_end];
    if let Some((c_open, _c_in_start, _c_in_end, c_close)) = find_tag_span(parent_slice, child_tag, 0) {
        let abs_start = p_in_start + c_open;
        let abs_end = p_in_start + c_close;
        let replacement = format!("<{child_tag}>{escaped}</{child_tag}>");
        xml.replace_range(abs_start..abs_end, &replacement);
    } else {
        let insertion = format!("{indent}<{child_tag}>{escaped}</{child_tag}>\n");
        xml.insert_str(p_in_end, &insertion);
    }
}

pub(crate) fn ensure_child_container(xml: &mut String, parent_tag: &str, child_tag: &str, indent: &str) {
    let Some((_p_open, p_in_start, p_in_end, _p_close)) = find_tag_span(xml, parent_tag, 0) else {
        return;
    };
    if find_tag_span(&xml[p_in_start..p_in_end], child_tag, 0).is_none() {
        let snippet = format!("{indent}<{child_tag}>\n{indent}</{child_tag}>\n");
        xml.insert_str(p_in_end, &snippet);
    }
}

pub(crate) fn find_target_block(xml: &str, target_name: &str) -> Option<(usize, usize)> {
    let mut pos = 0;
    while let Some((open_s, in_s, in_e, close_e)) = find_tag_span(xml, "Target", pos) {
        let inner = &xml[in_s..in_e];
        if let Some((_, ns, ne, _)) = find_tag_span(inner, "TargetName", 0) {
            let name = inner[ns..ne].trim();
            if name == target_name {
                return Some((open_s, close_e));
            }
        }
        pos = close_e;
    }
    None
}

fn b10(v: bool) -> &'static str {
    if v { "1" } else { "0" }
}

fn patch_user_phase(seg: &mut String, phase_tag: &str, stop_prefix: &str, p: &UserPhaseProgs) {
    ensure_child_container(seg, "TargetCommonOption", phase_tag, "          ");
    let Some((_, ps, pe, _)) = find_tag_span(seg, phase_tag, 0) else {
        return;
    };
    let mut block = seg[ps..pe].to_string();
    let pairs = [
        ("RunUserProg1".to_string(), b10(p.run1).to_string()),
        ("RunUserProg2".to_string(), b10(p.run2).to_string()),
        ("UserProg1Name".to_string(), p.prog1.clone()),
        ("UserProg2Name".to_string(), p.prog2.clone()),
        ("UserProg1Dos16Mode".to_string(), b10(p.dos16_1).to_string()),
        ("UserProg2Dos16Mode".to_string(), b10(p.dos16_2).to_string()),
        (format!("nStop{stop_prefix}1X"), b10(p.stop1).to_string()),
        (format!("nStop{stop_prefix}2X"), b10(p.stop2).to_string()),
    ];
    for (k, v) in pairs {
        let esc = escape_xml(&v);
        if let Some((cs, _, _, ce)) = find_tag_span(&block, &k, 0) {
            block.replace_range(cs..ce, &format!("<{k}>{esc}</{k}>"));
        } else {
            block.push_str(&format!("            <{k}>{esc}</{k}>\n"));
        }
    }
    seg.replace_range(ps..pe, &block);
}

fn patch_various_controls(seg: &mut String, parent_tag: &str, defines: &str, undefines: &str, includes: &str, misc: &str) {
    ensure_child_container(seg, parent_tag, "VariousControls", "            ");
    let Some((_, ps, pe, _)) = find_tag_span(seg, parent_tag, 0) else {
        return;
    };
    let mut pblock = seg[ps..pe].to_string();
    set_direct_child_text(&mut pblock, "VariousControls", "Define", defines, "              ");
    set_direct_child_text(&mut pblock, "VariousControls", "Undefine", undefines, "              ");
    set_direct_child_text(&mut pblock, "VariousControls", "IncludePath", includes, "              ");
    set_direct_child_text(&mut pblock, "VariousControls", "MiscControls", misc, "              ");
    seg.replace_range(ps..pe, &pblock);
}

fn patch_ocr_slot(seg: &mut String, ocr_name: &str, start: &str, size: &str) {
    ensure_child_container(seg, "ArmAdsMisc", "OnChipMemories", "            ");
    ensure_child_container(seg, "OnChipMemories", ocr_name, "              ");
    let Some((_, os, oe, _)) = find_tag_span(seg, ocr_name, 0) else {
        return;
    };
    let mut oblock = seg[os..oe].to_string();
    let st_val = if start.trim().is_empty() { "0x0" } else { start.trim() };
    let sz_val = if size.trim().is_empty() { "0x0" } else { size.trim() };
    if let Some((cs, _, _, ce)) = find_tag_span(&oblock, "StartAddress", 0) {
        oblock.replace_range(cs..ce, &format!("<StartAddress>{}</StartAddress>", escape_xml(st_val)));
    } else {
        oblock.push_str(&format!("                <StartAddress>{}</StartAddress>\n", escape_xml(st_val)));
    }
    if let Some((cs, _, _, ce)) = find_tag_span(&oblock, "Size", 0) {
        oblock.replace_range(cs..ce, &format!("<Size>{}</Size>", escape_xml(sz_val)));
    } else {
        oblock.push_str(&format!("                <Size>{}</Size>\n", escape_xml(sz_val)));
    }
    seg.replace_range(os..oe, &oblock);
}

pub fn save_target_options(uvprojx_path: &Path, opts: &TargetOptions) -> McuResult<()> {
    let original = std::fs::read_to_string(uvprojx_path)
        .map_err(|e| McuError::io(FailureStage::ProjectInspect, e))?;
    let updated = apply_target_options_patch(&original, opts)?;
    validate_xml(&updated, uvprojx_path)?;
    std::fs::write(uvprojx_path, updated.as_bytes())
        .map_err(|e| McuError::io(FailureStage::ProjectInspect, e))?;

    if let Some(optx_path) = companion_uvoptx(uvprojx_path) {
        if let Ok(optx_orig) = std::fs::read_to_string(&optx_path) {
            if let Some(optx_upd) = apply_uvoptx_patch(&optx_orig, opts) {
                if validate_xml(&optx_upd, &optx_path).is_ok() {
                    let _ = std::fs::write(&optx_path, optx_upd.as_bytes());
                }
            }
        }
    }
    Ok(())
}

fn apply_target_options_patch(original: &str, opts: &TargetOptions) -> McuResult<String> {
    let (t_start, t_end) = find_target_block(original, &opts.target_name).ok_or_else(|| {
        McuError::new(
            ErrorCode::NotFound,
            FailureStage::ProjectInspect,
            format!("Target '{}' not found when saving", opts.target_name),
            false,
            "Reload the project and retry saving.",
        )
    })?;

    let mut seg = original[t_start..t_end].to_string();

    // Header tags inside <Target>
    set_direct_child_text(&mut seg, "Target", "ToolsetName", &opts.device.toolset_name, "      ");
    set_direct_child_text(&mut seg, "Target", "pCCUsed", &opts.device.compiler_used, "      ");
    set_direct_child_text(&mut seg, "Target", "uAC6", b10(opts.device.use_ac6), "      ");

    ensure_child_container(&mut seg, "Target", "TargetOption", "      ");
    ensure_child_container(&mut seg, "TargetOption", "TargetCommonOption", "        ");
    ensure_child_container(&mut seg, "TargetOption", "DllOption", "        ");
    ensure_child_container(&mut seg, "TargetOption", "Utilities", "        ");
    ensure_child_container(&mut seg, "Utilities", "Flash1", "          ");
    ensure_child_container(&mut seg, "TargetOption", "TargetArmAds", "        ");
    ensure_child_container(&mut seg, "TargetArmAds", "ArmAdsMisc", "          ");
    ensure_child_container(&mut seg, "TargetArmAds", "Cads", "          ");
    ensure_child_container(&mut seg, "TargetArmAds", "Aads", "          ");
    ensure_child_container(&mut seg, "TargetArmAds", "LDads", "          ");

    // Device + Target + Output + Listing path
    set_direct_child_text(&mut seg, "TargetCommonOption", "Device", &opts.device.device, "          ");
    set_direct_child_text(&mut seg, "TargetCommonOption", "Vendor", &opts.device.vendor, "          ");
    set_direct_child_text(&mut seg, "TargetCommonOption", "PackID", &opts.device.pack_id, "          ");
    set_direct_child_text(&mut seg, "TargetCommonOption", "PackURL", &opts.device.pack_url, "          ");
    set_direct_child_text(&mut seg, "TargetCommonOption", "Cpu", &opts.device.cpu, "          ");
    set_direct_child_text(&mut seg, "TargetCommonOption", "SFDFile", &opts.target.svd_file, "          ");
    set_direct_child_text(&mut seg, "TargetCommonOption", "bCustSvd", b10(opts.target.use_custom_svd), "          ");
    set_direct_child_text(&mut seg, "TargetCommonOption", "OutputDirectory", &opts.output.output_dir, "          ");
    set_direct_child_text(&mut seg, "TargetCommonOption", "OutputName", &opts.output.output_name, "          ");
    set_direct_child_text(&mut seg, "TargetCommonOption", "CreateExecutable", b10(opts.output.create_executable), "          ");
    set_direct_child_text(&mut seg, "TargetCommonOption", "CreateLib", b10(opts.output.create_lib), "          ");
    set_direct_child_text(&mut seg, "TargetCommonOption", "DebugInformation", b10(opts.output.debug_info), "          ");
    set_direct_child_text(&mut seg, "TargetCommonOption", "BrowseInformation", b10(opts.output.browse_info), "          ");
    set_direct_child_text(&mut seg, "TargetCommonOption", "CreateHexFile", b10(opts.output.create_hex), "          ");
    set_direct_child_text(&mut seg, "TargetCommonOption", "HexFormatSelection", &opts.output.hex_format.to_string(), "          ");
    set_direct_child_text(&mut seg, "TargetCommonOption", "Merge32K", b10(opts.output.merge_32k), "          ");
    set_direct_child_text(&mut seg, "TargetCommonOption", "CreateBatchFile", b10(opts.output.create_batch_file), "          ");
    set_direct_child_text(&mut seg, "TargetCommonOption", "ListingPath", &opts.listing.listing_path, "          ");

    // User tab
    patch_user_phase(&mut seg, "BeforeCompile", "U", &opts.user.before_compile);
    patch_user_phase(&mut seg, "BeforeMake", "B", &opts.user.before_make);
    patch_user_phase(&mut seg, "AfterMake", "A", &opts.user.after_make);

    // DllOption (Debug)
    set_direct_child_text(&mut seg, "DllOption", "SimDllName", &opts.debug.sim_dll, "          ");
    set_direct_child_text(&mut seg, "DllOption", "SimDllArguments", &opts.debug.sim_dll_args, "          ");
    set_direct_child_text(&mut seg, "DllOption", "SimDlgDll", &opts.debug.sim_dlg_dll, "          ");
    set_direct_child_text(&mut seg, "DllOption", "SimDlgDllArguments", &opts.debug.sim_dlg_args, "          ");
    set_direct_child_text(&mut seg, "DllOption", "TargetDllName", &opts.debug.target_dll, "          ");
    set_direct_child_text(&mut seg, "DllOption", "TargetDllArguments", &opts.debug.target_dll_args, "          ");
    set_direct_child_text(&mut seg, "DllOption", "TargetDlgDll", &opts.debug.target_dlg_dll, "          ");
    set_direct_child_text(&mut seg, "DllOption", "TargetDlgDllArguments", &opts.debug.target_dlg_args, "          ");

    // Utilities tab
    set_direct_child_text(&mut seg, "Flash1", "UseTargetDll", b10(opts.utilities.use_target_driver_for_flash), "            ");
    set_direct_child_text(&mut seg, "Flash1", "UseExternalTool", b10(opts.utilities.use_external_tool), "            ");
    set_direct_child_text(&mut seg, "Flash1", "UpdateFlashBeforeDebugging", b10(opts.utilities.update_flash_before_debug), "            ");
    set_direct_child_text(&mut seg, "Flash1", "DriverSelection", &opts.utilities.driver_selection, "            ");
    set_direct_child_text(&mut seg, "Utilities", "bUseTDR", b10(opts.utilities.use_debug_driver), "          ");
    set_direct_child_text(&mut seg, "Utilities", "Flash2", &opts.utilities.flash_driver_dll, "          ");
    set_direct_child_text(&mut seg, "Utilities", "Flash3", &opts.utilities.external_tool_cmd, "          ");
    set_direct_child_text(&mut seg, "Utilities", "Flash4", &opts.utilities.external_tool_args, "          ");

    // ArmAdsMisc (Target + Listing)
    set_direct_child_text(&mut seg, "ArmAdsMisc", "mOS", &opts.target.operating_system.to_string(), "            ");
    set_direct_child_text(&mut seg, "ArmAdsMisc", "uLtcg", b10(opts.target.cross_module_optim), "            ");
    set_direct_child_text(&mut seg, "ArmAdsMisc", "useUlib", b10(opts.target.use_microlib), "            ");
    set_direct_child_text(&mut seg, "ArmAdsMisc", "BigEnd", b10(opts.target.big_endian), "            ");
    set_direct_child_text(&mut seg, "ArmAdsMisc", "RvdsVP", &opts.target.fpu_mode.to_string(), "            ");
    if let Some(ro_sel) = opts.target.rom_startup_slot {
        set_direct_child_text(&mut seg, "ArmAdsMisc", "RoSelD", &ro_sel.to_string(), "            ");
    }
    if let Some(rw_sel) = opts.target.ram_default_slot {
        set_direct_child_text(&mut seg, "ArmAdsMisc", "RwSelD", &rw_sel.to_string(), "            ");
    }
    let rom_chk = ["Ro1Chk", "Ro2Chk", "Ro3Chk", "Ir1Chk", "Ir2Chk"];
    for (i, slot) in opts.target.rom_areas.iter().enumerate() {
        set_direct_child_text(&mut seg, "ArmAdsMisc", rom_chk[i], b10(slot.enabled), "            ");
        patch_ocr_slot(&mut seg, &format!("OCR_RVCT{}", i + 1), &slot.start, &slot.size);
    }
    let ram_chk = ["Ra1Chk", "Ra2Chk", "Ra3Chk", "Im1Chk", "Im2Chk"];
    for (i, slot) in opts.target.ram_areas.iter().enumerate() {
        set_direct_child_text(&mut seg, "ArmAdsMisc", ram_chk[i], b10(slot.enabled), "            ");
        set_direct_child_text(&mut seg, "ArmAdsMisc", &format!("NoZi{}", i + 1), b10(slot.no_init), "            ");
        patch_ocr_slot(&mut seg, &format!("OCR_RVCT{}", i + 6), &slot.start, &slot.size);
    }
    set_direct_child_text(&mut seg, "ArmAdsMisc", "GenerateListings", b10(opts.listing.generate_listings), "            ");
    set_direct_child_text(&mut seg, "ArmAdsMisc", "AdsALst", b10(opts.listing.asm_listing), "            ");
    set_direct_child_text(&mut seg, "ArmAdsMisc", "AdsACrf", b10(opts.listing.asm_xref), "            ");
    set_direct_child_text(&mut seg, "ArmAdsMisc", "RvctClst", b10(opts.listing.c_listing), "            ");
    set_direct_child_text(&mut seg, "ArmAdsMisc", "GenPPlst", b10(opts.listing.preproc_listing), "            ");
    set_direct_child_text(&mut seg, "ArmAdsMisc", "AdsLLst", b10(opts.listing.linker_listing), "            ");
    set_direct_child_text(&mut seg, "ArmAdsMisc", "AdsLmap", b10(opts.listing.linker_map), "            ");
    set_direct_child_text(&mut seg, "ArmAdsMisc", "AdsLcgr", b10(opts.listing.linker_callgraph), "            ");
    set_direct_child_text(&mut seg, "ArmAdsMisc", "AdsLsym", b10(opts.listing.linker_symbols), "            ");
    set_direct_child_text(&mut seg, "ArmAdsMisc", "AdsLsxf", b10(opts.listing.linker_xref), "            ");
    set_direct_child_text(&mut seg, "ArmAdsMisc", "AdsLszi", b10(opts.listing.linker_size), "            ");
    set_direct_child_text(&mut seg, "ArmAdsMisc", "AdsLtoi", b10(opts.listing.linker_totals), "            ");
    set_direct_child_text(&mut seg, "ArmAdsMisc", "AdsLsun", b10(opts.listing.linker_unused), "            ");
    set_direct_child_text(&mut seg, "ArmAdsMisc", "AdsLven", b10(opts.listing.linker_veneers), "            ");

    // C/C++ tab
    set_direct_child_text(&mut seg, "Cads", "Optim", &opts.c_cpp.optim.to_string(), "            ");
    set_direct_child_text(&mut seg, "Cads", "oTime", b10(opts.c_cpp.optimize_for_time), "            ");
    set_direct_child_text(&mut seg, "Cads", "SplitLS", b10(opts.c_cpp.split_ldm_stm), "            ");
    set_direct_child_text(&mut seg, "Cads", "OneElfS", b10(opts.c_cpp.one_elf_section_per_func), "            ");
    set_direct_child_text(&mut seg, "Cads", "Strict", b10(opts.c_cpp.strict_ansi), "            ");
    set_direct_child_text(&mut seg, "Cads", "EnumInt", b10(opts.c_cpp.enum_is_int), "            ");
    set_direct_child_text(&mut seg, "Cads", "PlainCh", b10(opts.c_cpp.plain_char_is_signed), "            ");
    set_direct_child_text(&mut seg, "Cads", "Ropi", b10(opts.c_cpp.ropi), "            ");
    set_direct_child_text(&mut seg, "Cads", "Rwpi", b10(opts.c_cpp.rwpi), "            ");
    set_direct_child_text(&mut seg, "Cads", "wLevel", &opts.c_cpp.warnings.to_string(), "            ");
    set_direct_child_text(&mut seg, "Cads", "uThumb", b10(opts.c_cpp.thumb_mode), "            ");
    set_direct_child_text(&mut seg, "Cads", "uC99", b10(opts.c_cpp.c99_mode), "            ");
    set_direct_child_text(&mut seg, "Cads", "uGnu", b10(opts.c_cpp.gnu_extensions), "            ");
    set_direct_child_text(&mut seg, "Cads", "useXO", b10(opts.c_cpp.execute_only), "            ");
    set_direct_child_text(&mut seg, "Cads", "v6Lang", &opts.c_cpp.ac6_c_lang.to_string(), "            ");
    set_direct_child_text(&mut seg, "Cads", "v6LangP", &opts.c_cpp.ac6_cpp_lang.to_string(), "            ");
    set_direct_child_text(&mut seg, "Cads", "v6Lto", b10(opts.c_cpp.ac6_lto), "            ");
    set_direct_child_text(&mut seg, "Cads", "v6WtE", b10(opts.c_cpp.ac6_warnings_as_errors), "            ");
    set_direct_child_text(&mut seg, "Cads", "v6Rtti", b10(opts.c_cpp.ac6_rtti), "            ");
    patch_various_controls(
        &mut seg,
        "Cads",
        &opts.c_cpp.defines,
        &opts.c_cpp.undefines,
        &opts.c_cpp.include_paths,
        &opts.c_cpp.misc_controls,
    );

    // Asm tab
    set_direct_child_text(&mut seg, "Aads", "interw", b10(opts.asm.interwork), "            ");
    set_direct_child_text(&mut seg, "Aads", "Ropi", b10(opts.asm.ropi), "            ");
    set_direct_child_text(&mut seg, "Aads", "Rwpi", b10(opts.asm.rwpi), "            ");
    set_direct_child_text(&mut seg, "Aads", "thumb", b10(opts.asm.thumb), "            ");
    set_direct_child_text(&mut seg, "Aads", "SplitLS", b10(opts.asm.split_ldm_stm), "            ");
    set_direct_child_text(&mut seg, "Aads", "SwStkChk", b10(opts.asm.sw_stack_check), "            ");
    set_direct_child_text(&mut seg, "Aads", "NoWarn", b10(opts.asm.no_warnings), "            ");
    set_direct_child_text(&mut seg, "Aads", "useXO", b10(opts.asm.execute_only), "            ");
    set_direct_child_text(&mut seg, "Aads", "uClangAs", b10(opts.asm.use_clang_asm), "            ");
    patch_various_controls(
        &mut seg,
        "Aads",
        &opts.asm.defines,
        &opts.asm.undefines,
        &opts.asm.include_paths,
        &opts.asm.misc_controls,
    );

    // Linker tab
    set_direct_child_text(&mut seg, "LDads", "umfTarg", b10(opts.linker.use_memory_layout_from_target), "            ");
    set_direct_child_text(&mut seg, "LDads", "Ropi", b10(opts.linker.ropi), "            ");
    set_direct_child_text(&mut seg, "LDads", "Rwpi", b10(opts.linker.rwpi), "            ");
    set_direct_child_text(&mut seg, "LDads", "noStLib", b10(opts.linker.dont_use_std_startup), "            ");
    set_direct_child_text(&mut seg, "LDads", "RepFail", b10(opts.linker.report_might_fail_as_error), "            ");
    set_direct_child_text(&mut seg, "LDads", "TextAddressRange", &opts.linker.ro_base, "            ");
    set_direct_child_text(&mut seg, "LDads", "DataAddressRange", &opts.linker.rw_base, "            ");
    set_direct_child_text(&mut seg, "LDads", "pXoBase", &opts.linker.xo_base, "            ");
    set_direct_child_text(&mut seg, "LDads", "ScatterFile", &opts.linker.scatter_file, "            ");
    set_direct_child_text(&mut seg, "LDads", "Misc", &opts.linker.misc_controls, "            ");
    set_direct_child_text(&mut seg, "LDads", "DisabledWarnings", &opts.linker.disabled_warnings, "            ");

    let mut out = String::with_capacity(original.len() + seg.len());
    out.push_str(&original[..t_start]);
    out.push_str(&seg);
    out.push_str(&original[t_end..]);
    Ok(out)
}

fn apply_uvoptx_patch(original: &str, opts: &TargetOptions) -> Option<String> {
    let (t_start, t_end) = find_target_block(original, &opts.target_name)?;
    let mut seg = original[t_start..t_end].to_string();
    if let Ok(mhz) = opts.target.xtal_mhz.trim().parse::<f64>() {
        if mhz > 0.0 {
            let hz = (mhz * 1_000_000.0).round() as u64;
            set_direct_child_text(&mut seg, "TargetOption", "CLKADS", &hz.to_string(), "      ");
        }
    }
    set_direct_child_text(&mut seg, "OPTTT", "BeepAtEnd", b10(opts.user.beep_at_end), "        ");
    set_direct_child_text(&mut seg, "DebugOpt", "sRunDeb", b10(opts.user.start_debug_after_build), "        ");
    set_direct_child_text(&mut seg, "DebugOpt", "uSim", b10(opts.debug.use_simulator), "        ");
    set_direct_child_text(&mut seg, "DebugOpt", "uTrg", b10(!opts.debug.use_simulator), "        ");
    set_direct_child_text(&mut seg, "DebugOpt", "tLdApp", b10(opts.debug.load_app_at_startup), "        ");
    set_direct_child_text(&mut seg, "DebugOpt", "tGomain", b10(opts.debug.run_to_main), "        ");
    set_direct_child_text(&mut seg, "DebugOpt", "sIfile", &opts.debug.sim_init_file, "        ");
    set_direct_child_text(&mut seg, "DebugOpt", "tIfile", &opts.debug.target_init_file, "        ");
    set_direct_child_text(&mut seg, "DebugOpt", "pMon", &opts.debug.driver_dll, "        ");
    let driver_key = driver_key_for_dll(&opts.debug.driver_dll);
    set_direct_child_text(&mut seg, "DebugOpt", "nTsel", &ntsel_for_driver_key(driver_key).to_string(), "        ");
    set_direct_child_text(&mut seg, "DebugOpt", "bEvRecOn", b10(opts.debug.driver_setup.pack.enable_dbgconf), "        ");
    let mut setup_for_save = opts.debug.driver_setup.clone();
    setup_for_save.driver_key = driver_key.to_string();
    let reg_str = serialize_driver_reg_string(&setup_for_save);
    patch_uvoptx_driver_registry(&mut seg, driver_key, &reg_str);
    let mut out = String::with_capacity(original.len() + seg.len());
    out.push_str(&original[..t_start]);
    out.push_str(&seg);
    out.push_str(&original[t_end..]);
    Some(out)
}

// ---- SVD Path Resolver ----

pub fn resolve_svd_path(
    workspace_root: &Path,
    uvprojx_path: Option<&Path>,
    svd_setting: &str,
    device: Option<&str>,
) -> Option<PathBuf> {
    let trimmed = svd_setting.trim();
    if !trimmed.is_empty() && !trimmed.starts_with("$$") {
        let p = PathBuf::from(trimmed.replace('\\', "/"));
        if p.is_absolute() && p.exists() {
            return Some(p);
        }
        if let Some(proj) = uvprojx_path {
            if let Some(parent) = proj.parent() {
                let rel = parent.join(&p);
                if rel.exists() {
                    return Some(rel);
                }
            }
        }
        let ws_rel = workspace_root.join(&p);
        if ws_rel.exists() {
            return Some(ws_rel);
        }
    }

    // Handle Keil Pack macro e.g. $$Device:STM32H723VETx$CMSIS\SVD\STM32H723.svd
    if let Some(rest) = trimmed.strip_prefix("$$Device:") {
        if let Some((_, sub)) = rest.split_once('$') {
            let file_name = Path::new(&sub.replace('\\', "/"))
                .file_name()
                .map(|n| n.to_string_lossy().to_ascii_lowercase());
            if let Some(fname) = file_name {
                let mut pack_roots = vec![
                    PathBuf::from(r"D:\Documents\Keil_Pack"),
                    PathBuf::from(r"C:\Keil_v5\ARM\PACK"),
                    PathBuf::from(r"D:\Program File\Keil v5\ARM\PACK"),
                ];
                if let Ok(local) = std::env::var("LOCALAPPDATA") {
                    pack_roots.push(PathBuf::from(local).join("Arm").join("Packs"));
                }
                for root in pack_roots {
                    if let Some(found) = find_file_named(&root, &fname, 5) {
                        return Some(found);
                    }
                }
            }
        }
    }

    // Workspace fallback for STM32H723
    let hint = format!("{} {}", trimmed, device.unwrap_or("")).to_ascii_lowercase();
    if hint.contains("stm32h723") {
        let fallback = workspace_root.join("examples").join("svd").join("stm32h723_subset.svd");
        if fallback.exists() {
            return Some(fallback);
        }
    }
    None
}

fn find_file_named(dir: &Path, target_lower: &str, depth: u8) -> Option<PathBuf> {
    if depth == 0 || !dir.is_dir() {
        return None;
    }
    let entries = std::fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file() {
            if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                if name.eq_ignore_ascii_case(target_lower) {
                    return Some(path);
                }
            }
        } else if path.is_dir() {
            if let Some(found) = find_file_named(&path, target_lower, depth - 1) {
                return Some(found);
            }
        }
    }
    None
}

// ---- Flash & RAM Memory Usage Calculator ----

fn parse_keil_program_size(log: &str) -> Option<(u64, u64, u64, u64)> {
    // Example: "Program Size: Code=101016 RO-data=6584 RW-data=788 ZI-data=157652"
    for line in log.lines() {
        if let Some(rest) = line.split("Program Size:").nth(1) {
            let mut code = None;
            let mut ro = None;
            let mut rw = None;
            let mut zi = None;
            for tok in rest.split_whitespace() {
                if let Some(v) = tok.strip_prefix("Code=") { code = v.parse::<u64>().ok(); }
                else if let Some(v) = tok.strip_prefix("RO-data=") { ro = v.parse::<u64>().ok(); }
                else if let Some(v) = tok.strip_prefix("RW-data=") { rw = v.parse::<u64>().ok(); }
                else if let Some(v) = tok.strip_prefix("ZI-data=") { zi = v.parse::<u64>().ok(); }
            }
            if let (Some(c), Some(r), Some(w), Some(z)) = (code, ro, rw, zi) {
                return Some((c, r, w, z));
            }
        }
    }
    None
}

pub fn compute_memory_usage(
    opts: Option<&TargetOptions>,
    segments: &[LoadableSegment],
    raw_build_log: Option<&str>,
) -> MemoryUsageSummary {
    let mut summary = MemoryUsageSummary::default();

    // Compute totals from enabled TargetOptions memory areas
    let mut regions: Vec<MemoryRegionUsage> = Vec::new();
    let mut flash_total: u64 = 0;
    let mut ram_total: u64 = 0;
    if let Some(o) = opts {
        for slot in &o.target.rom_areas {
            if let (Some(start), Some(size)) = (parse_hex_or_dec(&slot.start), parse_hex_or_dec(&slot.size)) {
                if size > 0 && slot.enabled {
                    flash_total = flash_total.saturating_add(size);
                    regions.push(MemoryRegionUsage {
                        label: slot.label.clone(),
                        start,
                        capacity_bytes: size,
                        used_bytes: 0,
                        percent: 0.0,
                    });
                }
            }
        }
        for slot in &o.target.ram_areas {
            if let (Some(start), Some(size)) = (parse_hex_or_dec(&slot.start), parse_hex_or_dec(&slot.size)) {
                if size > 0 && slot.enabled {
                    ram_total = ram_total.saturating_add(size);
                    regions.push(MemoryRegionUsage {
                        label: slot.label.clone(),
                        start,
                        capacity_bytes: size,
                        used_bytes: 0,
                        percent: 0.0,
                    });
                }
            }
        }
    }

    // Per-region ELF segment fill
    let mut seg_flash = 0u64;
    let mut seg_ram = 0u64;
    for seg in segments {
        let lower = seg.name.to_ascii_lowercase();
        let is_flash = (0x0800_0000..0x0900_0000).contains(&seg.vaddr)
            || lower.starts_with(".text")
            || lower.starts_with(".rodata")
            || lower.starts_with(".isr_vector")
            || lower == ".live_id";
        let is_ram = (0x2000_0000..0x3900_0000).contains(&seg.vaddr)
            || lower.starts_with(".data")
            || lower.starts_with(".bss")
            || lower.starts_with(".live");
        if is_flash {
            seg_flash = seg_flash.saturating_add(seg.size);
        } else if is_ram {
            seg_ram = seg_ram.saturating_add(seg.size);
        }
        for r in &mut regions {
            let end = r.start.saturating_add(r.capacity_bytes);
            if seg.vaddr >= r.start && seg.vaddr < end {
                r.used_bytes = r.used_bytes.saturating_add(seg.size);
            }
        }
    }
    for r in &mut regions {
        if r.capacity_bytes > 0 {
            r.percent = (r.used_bytes as f64 / r.capacity_bytes as f64) * 100.0;
        }
    }

    if let Some((code, ro, rw, zi)) = raw_build_log.and_then(parse_keil_program_size) {
        summary.source = "keil_program_size".into();
        summary.code_bytes = Some(code);
        summary.ro_data_bytes = Some(ro);
        summary.rw_data_bytes = Some(rw);
        summary.zi_data_bytes = Some(zi);
        summary.flash_used_bytes = code.saturating_add(ro).saturating_add(rw);
        summary.ram_used_bytes = rw.saturating_add(zi);
    } else if !segments.is_empty() {
        summary.source = "elf_sections".into();
        summary.flash_used_bytes = seg_flash;
        summary.ram_used_bytes = seg_ram;
    } else {
        summary.source = "none".into();
    }

    summary.flash_total_bytes = flash_total;
    summary.ram_total_bytes = ram_total;
    if flash_total > 0 {
        summary.flash_percent = (summary.flash_used_bytes as f64 / flash_total as f64) * 100.0;
    }
    if ram_total > 0 {
        summary.ram_percent = (summary.ram_used_bytes as f64 / ram_total as f64) * 100.0;
    }
    summary.regions = regions;
    summary
}

#[cfg(test)]
mod tests {
    use super::*;

    const RICH_UVPROJX: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="no" ?>
<Project>
  <Targets>
    <Target>
      <TargetName>WheelLeg_V2.0</TargetName>
      <ToolsetName>ARM-ADS</ToolsetName>
      <pCCUsed>5060750::V5.06 update 6 (build 750)::ARMCC</pCCUsed>
      <uAC6>0</uAC6>
      <TargetOption>
        <TargetCommonOption>
          <Device>STM32H723VETx</Device>
          <Vendor>STMicroelectronics</Vendor>
          <PackID>Keil.STM32H7xx_DFP.4.1.3</PackID>
          <PackURL>https://www.keil.com/pack/</PackURL>
          <Cpu>IRAM(0x20000000-0x2001FFFF) IRAM2(0x24000000-0x2404FFFF) IROM(0x8000000-0x807FFFF) CLOCK(12000000) FPU3(DFPU)</Cpu>
          <SFDFile>$$Device:STM32H723VETx$CMSIS\SVD\STM32H723.svd</SFDFile>
          <bCustSvd>0</bCustSvd>
          <OutputDirectory>WheelLeg_V2.0\</OutputDirectory>
          <OutputName>WheelLeg_V2_0</OutputName>
          <CreateExecutable>1</CreateExecutable>
          <CreateLib>0</CreateLib>
          <CreateHexFile>1</CreateHexFile>
          <DebugInformation>1</DebugInformation>
          <BrowseInformation>1</BrowseInformation>
          <ListingPath></ListingPath>
          <HexFormatSelection>1</HexFormatSelection>
          <Merge32K>0</Merge32K>
          <CreateBatchFile>0</CreateBatchFile>
          <BeforeCompile><RunUserProg1>0</RunUserProg1><UserProg1Name></UserProg1Name></BeforeCompile>
          <BeforeMake><RunUserProg1>0</RunUserProg1><UserProg1Name></UserProg1Name></BeforeMake>
          <AfterMake><RunUserProg1>0</RunUserProg1><RunUserProg2>1</RunUserProg2><UserProg2Name>post.bat</UserProg2Name></AfterMake>
          <UnknownVendorExt>KEEP_ME</UnknownVendorExt>
        </TargetCommonOption>
        <DllOption>
          <SimDllName>SARMCM3.DLL</SimDllName>
          <SimDllArguments>-REMAP -MPU</SimDllArguments>
          <TargetDllName>SARMCM3.DLL</TargetDllName>
          <TargetDllArguments>-MPU</TargetDllArguments>
        </DllOption>
        <Utilities>
          <Flash1>
            <UseTargetDll>1</UseTargetDll>
            <UseExternalTool>0</UseExternalTool>
            <UpdateFlashBeforeDebugging>1</UpdateFlashBeforeDebugging>
            <DriverSelection>4101</DriverSelection>
          </Flash1>
          <bUseTDR>1</bUseTDR>
          <Flash2>BIN\UL2V8M.DLL</Flash2>
          <Flash3></Flash3>
          <Flash4></Flash4>
        </Utilities>
        <TargetArmAds>
          <ArmAdsMisc>
            <GenerateListings>0</GenerateListings>
            <AdsALst>1</AdsALst>
            <AdsLmap>1</AdsLmap>
            <mOS>0</mOS>
            <RvdsVP>3</RvdsVP>
            <useUlib>0</useUlib>
            <BigEnd>0</BigEnd>
            <uLtcg>0</uLtcg>
            <RoSelD>3</RoSelD>
            <RwSelD>4</RwSelD>
            <Ir1Chk>1</Ir1Chk>
            <Im1Chk>0</Im1Chk>
            <Im2Chk>1</Im2Chk>
            <OnChipMemories>
              <OCR_RVCT4><Type>1</Type><StartAddress>0x8000000</StartAddress><Size>0xe0000</Size></OCR_RVCT4>
              <OCR_RVCT9><Type>0</Type><StartAddress>0x20000000</StartAddress><Size>0x20000</Size></OCR_RVCT9>
              <OCR_RVCT10><Type>0</Type><StartAddress>0x24000000</StartAddress><Size>0x50000</Size></OCR_RVCT10>
            </OnChipMemories>
          </ArmAdsMisc>
          <Cads>
            <Optim>2</Optim>
            <OneElfS>1</OneElfS>
            <wLevel>2</wLevel>
            <uC99>1</uC99>
            <uGnu>1</uGnu>
            <VariousControls>
              <MiscControls></MiscControls>
              <Define>USE_HAL_DRIVER,STM32H723xx</Define>
              <Undefine></Undefine>
              <IncludePath>../Core/Inc;../App/Inc</IncludePath>
            </VariousControls>
          </Cads>
          <Aads>
            <interw>1</interw>
            <VariousControls>
              <MiscControls></MiscControls>
              <Define></Define>
              <Undefine></Undefine>
              <IncludePath>../Core/Inc</IncludePath>
            </VariousControls>
          </Aads>
          <LDads>
            <umfTarg>1</umfTarg>
            <RepFail>1</RepFail>
            <ScatterFile></ScatterFile>
            <Misc></Misc>
          </LDads>
        </TargetArmAds>
      </TargetOption>
      <Groups>
        <Group><GroupName>App</GroupName><Files><File><FileName>main.c</FileName><FileType>1</FileType><FilePath>../Core/Src/main.c</FilePath></File></Files></Group>
      </Groups>
    </Target>
  </Targets>
  <RTE><packages><package vendor="Keil" name="STM32H7xx_DFP" version="4.1.3"/></packages></RTE>
</Project>"#;

    const RICH_UVOPTX: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="no" ?>
<ProjectOpt>
  <Target>
    <TargetName>WheelLeg_V2.0</TargetName>
    <TargetOption>
      <CLKADS>24000000</CLKADS>
      <OPTTT><BeepAtEnd>1</BeepAtEnd></OPTTT>
      <DebugOpt>
        <uSim>0</uSim>
        <uTrg>1</uTrg>
        <tLdApp>1</tLdApp>
        <tGomain>1</tGomain>
        <sRunDeb>0</sRunDeb>
        <sIfile></sIfile>
        <tIfile></tIfile>
        <pMon>BIN\CMSIS_AGDI.dll</pMon>
      </DebugOpt>
    </TargetOption>
  </Target>
</ProjectOpt>"#;

    #[test]
    fn round_trips_all_10_tabs_and_preserves_unknown_xml() {
        let dir = tempfile::tempdir().unwrap();
        let proj = dir.path().join("WheelLeg.uvprojx");
        let optx = dir.path().join("WheelLeg.uvoptx");
        std::fs::write(&proj, RICH_UVPROJX).unwrap();
        std::fs::write(&optx, RICH_UVOPTX).unwrap();

        let mut opts = load_target_options(&proj, None).unwrap();
        assert_eq!(opts.device.device, "STM32H723VETx");
        assert_eq!(opts.target.xtal_mhz, "24.0");
        assert_eq!(opts.target.fpu_mode, 3);
        assert_eq!(opts.target.rom_areas[3].start, "0x8000000");
        assert_eq!(opts.target.rom_areas[3].size, "0xe0000");
        assert!(opts.target.rom_areas[3].enabled);
        assert_eq!(opts.target.rom_startup_slot, Some(3));
        assert!(!opts.target.ram_areas[3].enabled);
        assert!(opts.target.ram_areas[4].enabled);
        assert_eq!(opts.target.ram_default_slot, Some(4));
        assert!(opts.output.create_hex);
        assert!(opts.c_cpp.c99_mode);
        assert_eq!(opts.c_cpp.optim, 2);
        assert!(opts.user.after_make.run2);
        assert_eq!(opts.user.after_make.prog2, "post.bat");
        assert!(opts.user.beep_at_end);
        assert_eq!(opts.debug.driver_dll, r"BIN\CMSIS_AGDI.dll");
        assert_eq!(opts.utilities.flash_driver_dll, r"BIN\UL2V8M.DLL");

        // Modify fields across tabs
        opts.target.xtal_mhz = "25.0".into();
        opts.target.use_microlib = true;
        opts.target.ram_areas[3].enabled = true;
        opts.output.output_name = "WheelLeg_Custom".into();
        opts.listing.linker_map = false;
        opts.c_cpp.optim = 3;
        opts.c_cpp.defines = "USE_HAL_DRIVER,STM32H723xx,FOO=1".into();
        opts.asm.thumb = true;
        opts.linker.scatter_file = r".\custom.sct".into();
        opts.debug.driver_dll = r"STLink\ST-LINKIII-KEIL_SWO.dll".into();
        opts.utilities.update_flash_before_debug = false;

        save_target_options(&proj, &opts).unwrap();

        let raw_after = std::fs::read_to_string(&proj).unwrap();
        assert!(raw_after.contains("<UnknownVendorExt>KEEP_ME</UnknownVendorExt>"));
        assert!(raw_after.contains("<GroupName>App</GroupName>"));
        assert!(raw_after.contains("STM32H7xx_DFP"));

        let reloaded = load_target_options(&proj, None).unwrap();
        assert_eq!(reloaded.target.xtal_mhz, "25.0");
        assert!(reloaded.target.use_microlib);
        assert!(reloaded.target.ram_areas[3].enabled);
        assert_eq!(reloaded.output.output_name, "WheelLeg_Custom");
        assert!(!reloaded.listing.linker_map);
        assert_eq!(reloaded.c_cpp.optim, 3);
        assert_eq!(reloaded.c_cpp.defines, "USE_HAL_DRIVER,STM32H723xx,FOO=1");
        assert!(reloaded.asm.thumb);
        assert_eq!(reloaded.linker.scatter_file, r".\custom.sct");
        assert_eq!(reloaded.debug.driver_dll, r"STLink\ST-LINKIII-KEIL_SWO.dll");
        assert!(!reloaded.utilities.update_flash_before_debug);
    }

    #[test]
    fn computes_memory_usage_from_keil_log_and_elf_segments() {
        let dir = tempfile::tempdir().unwrap();
        let proj = dir.path().join("WheelLeg.uvprojx");
        std::fs::write(&proj, RICH_UVPROJX).unwrap();
        let opts = load_target_options(&proj, None).unwrap();

        let log = "Program Size: Code=101016 RO-data=6584 RW-data=788 ZI-data=157652\n";
        let mem = compute_memory_usage(Some(&opts), &[], Some(log));
        assert_eq!(mem.source, "keil_program_size");
        assert_eq!(mem.flash_used_bytes, 108_388);
        assert_eq!(mem.flash_total_bytes, 0xe0000);
        assert_eq!(mem.ram_used_bytes, 158_440);
        assert_eq!(mem.ram_total_bytes, 0x50000);

        let segs = vec![
            LoadableSegment { name: ".text".into(), vaddr: 0x0800_0000, paddr: 0x0800_0000, size: 4096, flags: 0 },
            LoadableSegment { name: ".bss".into(), vaddr: 0x2400_0000, paddr: 0x2400_0000, size: 2048, flags: 0 },
        ];
        let elf_mem = compute_memory_usage(Some(&opts), &segs, None);
        assert_eq!(elf_mem.source, "elf_sections");
        assert_eq!(elf_mem.flash_used_bytes, 4096);
        assert_eq!(elf_mem.ram_used_bytes, 2048);
    }

    #[test]
    fn parses_and_round_trips_driver_setup_uvoptx() {
        let dir = tempfile::tempdir().unwrap();
        let proj = dir.path().join("WheelLeg.uvprojx");
        let optx = dir.path().join("WheelLeg.uvoptx");
        std::fs::write(&proj, RICH_UVPROJX).unwrap();
        let uvoptx_with_reg = r#"<?xml version="1.0" encoding="UTF-8" standalone="no" ?>
<ProjectOpt>
  <Target>
    <TargetName>WheelLeg_V2.0</TargetName>
    <TargetOption>
      <CLKADS>24000000</CLKADS>
      <DebugOpt>
        <uSim>0</uSim>
        <uTrg>1</uTrg>
        <nTsel>3</nTsel>
        <pMon>BIN\CMSIS_AGDI.dll</pMon>
      </DebugOpt>
      <TargetDriverDllRegistry>
        <SetRegEntry>
          <Number>0</Number>
          <Key>ARMRTXEVENTFLAGS</Key>
          <Name>-L70 -Z18 -C0 -M0 -T1</Name>
        </SetRegEntry>
        <SetRegEntry>
          <Number>0</Number>
          <Key>CMSIS_AGDI</Key>
          <Name>-X"Any" -UAny -O206 -S9 -C0 -P00000000 -N00("ARM CoreSight SW-DP") -D00(6BA02477) -L00(0) -TO65554 -TC10000000 -TT10000000 -TP20 -TDS8007 -TDT0 -TDC1F -TIEFFFFFFFF -TIP8 -FO15 -FD20000000 -FC8000 -FN1 -FF0STM32H72x-73x_1024.FLM -FS08000000 -FL0100000 -FP0($$Device:STM32H723VETx$CMSIS\Flash\STM32H72x-73x_1024.FLM)</Name>
        </SetRegEntry>
      </TargetDriverDllRegistry>
    </TargetOption>
  </Target>
</ProjectOpt>"#;
        std::fs::write(&optx, uvoptx_with_reg).unwrap();

        let mut opts = load_target_options(&proj, None).unwrap();
        let ds = &opts.debug.driver_setup;
        assert_eq!(ds.driver_key, "CMSIS_AGDI");
        assert_eq!(ds.debug.port, "SW");
        assert_eq!(ds.debug.max_clock_khz, 5000);
        assert_eq!(ds.debug.devices.len(), 1);
        assert_eq!(ds.debug.devices[0].idcode, "0x6BA02477");
        assert_eq!(ds.flash.erase_mode, "erase_sectors");
        assert!(ds.flash.program && ds.flash.verify && ds.flash.reset_and_run);
        assert_eq!(ds.flash.ram_start, "0x20000000");
        assert_eq!(ds.flash.ram_size, "0x00008000");
        assert_eq!(ds.flash.algorithms.len(), 1);
        assert_eq!(ds.flash.algorithms[0].name, "STM32H72x-73x_1024.FLM");

        // Modify settings across all 4 tabs and save
        opts.debug.driver_setup.debug.max_clock_khz = 1000;
        opts.debug.driver_setup.debug.connect_mode = "under_reset".into();
        opts.debug.driver_setup.trace.trace_enable = true;
        opts.debug.driver_setup.trace.core_clock_mhz = "480.0".into();
        opts.debug.driver_setup.flash.erase_mode = "erase_full_chip".into();
        opts.debug.driver_setup.flash.reset_and_run = false;
        opts.debug.driver_setup.pack.enable_dbgconf = true;
        save_target_options(&proj, &opts).unwrap();

        let raw = std::fs::read_to_string(&optx).unwrap();
        assert!(raw.contains("<Key>ARMRTXEVENTFLAGS</Key>"), "other registry entries must remain");

        let reloaded = load_target_options(&proj, None).unwrap();
        let rds = &reloaded.debug.driver_setup;
        assert_eq!(rds.debug.max_clock_khz, 1000);
        assert_eq!(rds.debug.connect_mode, "under_reset");
        assert!(rds.trace.trace_enable);
        assert_eq!(rds.trace.core_clock_mhz, "480.0");
        assert_eq!(rds.flash.erase_mode, "erase_full_chip");
        assert!(!rds.flash.reset_and_run);
        assert!(rds.pack.enable_dbgconf);
    }
}
