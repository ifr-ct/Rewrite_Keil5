use mcu_engine::{
    CoreRegisters, ErrorCode, FailureStage, FlashEraseMode, FlashEraseResult, FlashOptions,
    FlashPlan, FlashRange, FlashResult, FlashTimings, McuError, McuResult, ProbeBackend,
    ProbeCapabilities, ProbeInfo, TraceConfig,
};
use mcu_symbols::elf::{extract_segments, sha256_hex};
use probe_rs::architecture::arm::component::TraceSink;
use probe_rs::architecture::arm::{SwoConfig, SwoMode};
use probe_rs::config::{MemoryRegion, NvmRegion, RamRegion, Registry, TargetSelector};
use probe_rs::flashing::{
    download_file_with_options, erase_all, DownloadOptions, FlashProgress, Format, ProgressEvent,
    ProgressOperation,
};
use probe_rs::probe::list::Lister;
use probe_rs::probe::WireProtocol;
use probe_rs::{MemoryInterface, Permissions, RegisterId, Session};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Safe read-only USB probe enumeration. Never attaches, halts, resets, or writes target memory.
pub fn list_hardware_probes() -> Vec<ProbeInfo> {
    let lister = Lister::new();
    lister
        .list_all()
        .into_iter()
        .map(|p| {
            let probe_type = format!("{:?}", p.probe_type());
            ProbeInfo {
                serial: p.serial_number.unwrap_or_else(|| "unknown".into()),
                identifier: p.identifier,
                vendor_id: p.vendor_id,
                product_id: p.product_id,
                probe_type,
                is_simulated: false,
            }
        })
        .collect()
}

/// Read-only hardware probe inspection: configures protocol & speed, checks probe metadata,
/// and never calls halt, reset, attach_under_reset, erase, or flash.
pub fn inspect_hardware_probe_readonly(
    serial: &str,
    protocol: &str,
    speed_khz: u32,
) -> crate::ProbeInspectReport {
    let lister = Lister::new();
    let probes = lister.list_all();
    let found = probes.into_iter().find(|p| {
        serial.eq_ignore_ascii_case("any")
            || p.serial_number.as_deref() == Some(serial)
            || p.identifier.contains(serial)
    });
    let Some(info) = found else {
        return crate::ProbeInspectReport {
            probe_found: false,
            serial: serial.to_string(),
            identifier: String::new(),
            probe_type: String::new(),
            firmware_version: String::new(),
            protocol: protocol.to_string(),
            speed_khz,
            devices: Vec::new(),
            error: Some("No Debug Unit Device found".into()),
        };
    };
    let actual_serial = info.serial_number.clone().unwrap_or_else(|| "unknown".into());
    let probe_type = format!("{:?}", info.probe_type());
    let identifier = info.identifier.clone();
    match info.open() {
        Ok(mut probe) => {
            let wire = if protocol.eq_ignore_ascii_case("JTAG") {
                WireProtocol::Jtag
            } else {
                WireProtocol::Swd
            };
            let _ = probe.select_protocol(wire);
            let actual_speed = if speed_khz > 0 {
                probe.set_speed(speed_khz).unwrap_or(speed_khz)
            } else {
                probe.speed_khz()
            };
            let fw_ver = format!("probe-rs {} ({} kHz)", probe_type, actual_speed);
            // Strictly read-only: report probe ready without forcing halt/reset/attach.
            crate::ProbeInspectReport {
                probe_found: true,
                serial: actual_serial,
                identifier,
                probe_type,
                firmware_version: fw_ver,
                protocol: protocol.to_string(),
                speed_khz: actual_speed,
                devices: Vec::new(),
                error: Some("Probe opened read-only. Start Live Debug to attach without halting target.".into()),
            }
        }
        Err(e) => crate::ProbeInspectReport {
            probe_found: true,
            serial: actual_serial,
            identifier,
            probe_type,
            firmware_version: String::new(),
            protocol: protocol.to_string(),
            speed_khz,
            devices: Vec::new(),
            error: Some(format!("Failed to open probe: {e}")),
        },
    }
}

/// Upgrades built-in STM32H7 internal flash algorithms from 1 KB (`0x400`) to 16 KB (`0x4000`)
/// page buffers to cut CMSIS-DAP ProgramPage round-trips by ~16x.
pub fn apply_stm32h7_page_boost(target: &mut probe_rs::config::Target) -> bool {
    let mut boosted = false;
    for algo in &mut target.flash_algorithms {
        if matches!(algo.name.as_str(), "stm32h72x-73x_1024" | "stm32h7x_2048")
            && algo.flash_properties.page_size == 0x400
        {
            algo.flash_properties.page_size = 0x4000;
            algo.flash_properties.program_page_timeout =
                algo.flash_properties.program_page_timeout.max(1600);
            boosted = true;
        }
    }
    boosted
}

/// Real hardware backend backed by probe-rs 0.29.0.
/// Live path strictly forbids halt(), reset(), step(), attach_under_reset(), and allow_erase_all().
pub struct ProbeRsBackend {
    serial: String,
    session: Option<Session>,
    fast_dap: Option<crate::fast_cmsisdap::FastCmsisDapSession>,
    info: ProbeInfo,
    raw_writes: AtomicU64,
    halt_calls: AtomicU64,
    protocol: Option<String>,
    speed_khz: Option<u32>,
    actual_speed_khz: Option<u32>,
    last_connect_ms: u64,
}

impl Drop for ProbeRsBackend {
    fn drop(&mut self) {
        if let Some(session) = self.session.take() {
            if std::thread::panicking() {
                // Avoid double-panic abort from Session::drop -> clear_all_hw_breakpoints()
                // when probe-rs CMSIS-DAP is already unwinding.
                std::mem::forget(session);
            } else {
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| drop(session)));
            }
        }
    }
}

impl ProbeRsBackend {
    pub fn new(serial: impl Into<String>) -> Self {
        Self::with_options(serial, None, None)
    }

    pub fn with_options(
        serial: impl Into<String>,
        protocol: Option<String>,
        speed_khz: Option<u32>,
    ) -> Self {
        let serial = serial.into();
        let info = ProbeInfo {
            serial: serial.clone(),
            identifier: "Hardware probe (probe-rs)".into(),
            vendor_id: 0,
            product_id: 0,
            probe_type: "Hardware".into(),
            is_simulated: false,
        };
        Self {
            serial,
            session: None,
            fast_dap: None,
            info,
            raw_writes: AtomicU64::new(0),
            halt_calls: AtomicU64::new(0),
            protocol,
            speed_khz,
            actual_speed_khz: None,
            last_connect_ms: 0,
        }
    }

    fn open_probe(&mut self) -> McuResult<probe_rs::probe::Probe> {
        let lister = Lister::new();
        let probes = lister.list_all();
        let found = probes
            .into_iter()
            .find(|p| p.serial_number.as_deref() == Some(self.serial.as_str()) || p.identifier.contains(&self.serial))
            .ok_or_else(|| {
                McuError::new(
                    ErrorCode::NotFound,
                    FailureStage::ProbeConnect,
                    format!("Hardware probe '{}' not found", self.serial),
                    false,
                    "Run `mcu doctor` to list connected probes.",
                )
            })?;
        self.info.identifier = found.identifier.clone();
        self.info.vendor_id = found.vendor_id;
        self.info.product_id = found.product_id;
        self.info.probe_type = format!("{:?}", found.probe_type());
        let mut probe = found.open().map_err(|e| {
            McuError::new(
                ErrorCode::ProbeDisconnected,
                FailureStage::ProbeConnect,
                format!("Failed to open probe '{}': {e}", self.serial),
                true,
                "Check USB cable, driver, and that no other tool holds the probe.",
            )
        })?;
        if let Some(ref proto) = self.protocol {
            let wire = if proto.eq_ignore_ascii_case("JTAG") {
                WireProtocol::Jtag
            } else {
                WireProtocol::Swd
            };
            let _ = probe.select_protocol(wire);
        }
        if let Some(khz) = self.speed_khz {
            if khz > 0 {
                let _ = probe.set_speed(khz);
            }
        }
        self.actual_speed_khz = Some(probe.speed_khz());
        Ok(probe)
    }
}

impl ProbeBackend for ProbeRsBackend {
    fn probe_info(&self) -> ProbeInfo {
        self.info.clone()
    }

    fn capabilities(&self) -> ProbeCapabilities {
        ProbeCapabilities {
            live_attach_running: true,
            post_flash_continuous_watch: true,
            supports_32bit_ram_write: true,
        }
    }

    fn connect_live_no_halt(&mut self, chip: &str) -> McuResult<()> {
        self.session = None;
        self.fast_dap = None;
        // Prefer native zero-unwrap CMSIS-DAP engine on SWD to avoid probe-rs 0.29.1
        // `cmsisdap/mod.rs:993` `Option::unwrap()` panics on short v1-hid responses.
        let is_swd = self
            .protocol
            .as_deref()
            .map(|p| !p.eq_ignore_ascii_case("JTAG"))
            .unwrap_or(true);
        if is_swd {
            let speed = self.speed_khz.filter(|&k| k > 0).unwrap_or(2000);
            match crate::fast_cmsisdap::FastCmsisDapSession::connect(&self.serial, speed) {
                Ok(mut fast) => {
                    if fast.is_core_halted()? {
                        fast.disconnect();
                        return Err(McuError::new(
                            ErrorCode::HaltDetected,
                            FailureStage::ProbeConnect,
                            "Target core is halted upon live attach; refusing to auto-resume.",
                            false,
                            "Inspect halt reason on target before entering live watch.",
                        ));
                    }
                    self.actual_speed_khz = Some(fast.actual_speed_khz());
                    self.info.identifier = format!("CMSIS-DAP ({})", self.serial);
                    self.info.probe_type = "CmsisDap".into();
                    self.fast_dap = Some(fast);
                    return Ok(());
                }
                Err(e) if e.code == ErrorCode::NotFound => {}
                Err(_) => {}
            }
        }

        let probe = self.open_probe()?;
        // Strictly NO attach_under_reset, NO allow_erase_all, NO halt, NO reset.
        let mut session = probe.attach(chip, Permissions::default()).map_err(|e| {
            McuError::new(
                ErrorCode::UnsupportedLiveAttach,
                FailureStage::ProbeConnect,
                format!("Live attach to '{chip}' failed: {e}"),
                false,
                "Check chip name, SWD wiring, and probe compatibility.",
            )
        })?;
        let mut core = session.core(0).map_err(|e| {
            McuError::new(
                ErrorCode::ProbeDisconnected,
                FailureStage::ProbeConnect,
                format!("Failed to access core 0: {e}"),
                false,
                "Check target power and SWD connection.",
            )
        })?;
        let halted = core.core_halted().map_err(|e| {
            McuError::new(
                ErrorCode::ProbeDisconnected,
                FailureStage::ProbeConnect,
                format!("Failed to query core halt state: {e}"),
                true,
                "Verify probe connection.",
            )
        })?;
        // Flush any queued DFSR clear write left by Armv7m::new()/status().
        let _ = core.flush();
        if halted {
            // Never auto-resume an unexpectedly halted core.
            return Err(McuError::new(
                ErrorCode::HaltDetected,
                FailureStage::ProbeConnect,
                "Target core is halted upon live attach; refusing to auto-resume.",
                false,
                "Inspect halt reason on target before entering live watch.",
            ));
        }
        drop(core);
        self.session = Some(session);
        Ok(())
    }

    fn connect_halted(&mut self, chip: &str, reset_on_connect: bool) -> McuResult<()> {
        self.session = None;
        self.fast_dap = None;
        // Prefer native zero-unwrap CMSIS-DAP engine on SWD to avoid probe-rs 0.29.1
        // `cmsisdap/mod.rs:993` `Option::unwrap()` panics on short v1-hid responses.
        let is_swd = self
            .protocol
            .as_deref()
            .map(|p| !p.eq_ignore_ascii_case("JTAG"))
            .unwrap_or(true);
        if is_swd {
            let speed = self.speed_khz.filter(|&k| k > 0).unwrap_or(2000);
            match crate::fast_cmsisdap::FastCmsisDapSession::connect(&self.serial, speed) {
                Ok(mut fast) => {
                    if reset_on_connect {
                        self.halt_calls.fetch_add(1, Ordering::SeqCst);
                        fast.reset_and_halt()?;
                    } else if !fast.is_core_halted()? {
                        self.halt_calls.fetch_add(1, Ordering::SeqCst);
                        let _ = fast.halt_core()?;
                    }
                    self.actual_speed_khz = Some(fast.actual_speed_khz());
                    self.info.identifier = format!("CMSIS-DAP ({})", self.serial);
                    self.info.probe_type = "CmsisDap".into();
                    self.fast_dap = Some(fast);
                    return Ok(());
                }
                Err(e) if e.code == ErrorCode::NotFound => {}
                Err(_) => {}
            }
        }

        let probe = self.open_probe()?;
        let mut session = probe.attach(chip, Permissions::default()).map_err(|e| {
            McuError::new(
                ErrorCode::ProbeDisconnected,
                FailureStage::ProbeConnect,
                format!("Halted attach to '{chip}' failed: {e}"),
                false,
                "Check chip name, SWD wiring, and probe compatibility.",
            )
        })?;
        let mut core = session.core(0).map_err(|e| {
            McuError::new(
                ErrorCode::ProbeDisconnected,
                FailureStage::ProbeConnect,
                format!("Failed to access core 0: {e}"),
                false,
                "Check target power and SWD connection.",
            )
        })?;
        if reset_on_connect {
            self.halt_calls.fetch_add(1, Ordering::SeqCst);
            core.reset_and_halt(Duration::from_millis(500)).map_err(|e| {
                McuError::new(
                    ErrorCode::ProbeDisconnected,
                    FailureStage::ProbeConnect,
                    format!("Reset and halt on connect failed: {e}"),
                    true,
                    "Check target power, NRST line, and SWD connection.",
                )
            })?;
        } else {
            let halted = core.core_halted().map_err(|e| {
                McuError::new(
                    ErrorCode::ProbeDisconnected,
                    FailureStage::ProbeConnect,
                    format!("Failed to query core halt state: {e}"),
                    true,
                    "Verify probe connection.",
                )
            })?;
            if !halted {
                self.halt_calls.fetch_add(1, Ordering::SeqCst);
                core.halt(Duration::from_millis(500)).map_err(|e| {
                    McuError::new(
                        ErrorCode::ProbeDisconnected,
                        FailureStage::ProbeConnect,
                        format!("Halt on connect failed: {e}"),
                        true,
                        "Check target power and SWD connection.",
                    )
                })?;
            }
        }
        let _ = core.flush();
        drop(core);
        self.session = Some(session);
        Ok(())
    }

    fn connect_for_flash(&mut self, chip: &str) -> McuResult<()> {
        self.connect_for_flash_with_options(chip, &FlashOptions::default())
    }

    fn connect_for_flash_with_options(&mut self, chip: &str, options: &FlashOptions) -> McuResult<()> {
        let t_conn = Instant::now();
        if options.protocol.is_some() {
            self.protocol = options.protocol.clone();
        }
        // Default to 5 MHz for flash instead of probe-rs's 1 MHz CMSIS-DAP default.
        let speed_khz = options.speed_khz.filter(|&k| k > 0).unwrap_or(5000);
        self.speed_khz = Some(speed_khz);
        self.fast_dap = None;
        crate::update_flash_progress(true, "connect", 0, 0, 5, format!("Connecting {chip}..."), 0);

        // Try pipelined CMSIS-DAP engine first when using SWD + .FLM without preverify.
        let is_swd = self
            .protocol
            .as_deref()
            .map(|p| !p.eq_ignore_ascii_case("JTAG"))
            .unwrap_or(true);
        if is_swd && !options.preverify && options.flm_path.is_some() {
            if let Ok(fast) = crate::fast_cmsisdap::FastCmsisDapSession::connect(&self.serial, speed_khz) {
                self.actual_speed_khz = Some(fast.actual_speed_khz());
                self.last_connect_ms = t_conn.elapsed().as_millis() as u64;
                self.fast_dap = Some(fast);
                return Ok(());
            }
        }

        let probe = self.open_probe()?;
        let session = if let Some(ref flm_path) = options.flm_path {
            let parsed_flm = crate::flm::parse_flm_file(Path::new(flm_path))?;
            let registry = Registry::from_builtin_families();
            let mut target = registry.get_target_by_name(chip).map_err(|e| {
                McuError::new(
                    ErrorCode::NotFound,
                    FailureStage::FlashApply,
                    format!("Base target '{chip}' not found for FLM attachment: {e}"),
                    false,
                    "Verify the target chip name matches a supported device.",
                )
            })?;
            let core_names: Vec<String> = target.cores.iter().map(|c| c.name.clone()).collect();
            let raw_algo = parsed_flm.to_raw_flash_algorithm(core_names.clone());
            let flm_start = parsed_flm.meta.flash_start;
            let flm_end = flm_start.saturating_add(parsed_flm.meta.flash_size);

            for existing in &mut target.flash_algorithms {
                let er = &existing.flash_properties.address_range;
                if er.start < flm_end && flm_start < er.end {
                    existing.default = false;
                }
            }
            target.flash_algorithms.insert(0, raw_algo);

            let has_nvm = target.memory_map.iter().any(|r| {
                matches!(r, MemoryRegion::Nvm(n) if n.range.start <= flm_start && n.range.end >= flm_end)
            });
            if !has_nvm {
                target.memory_map.insert(
                    0,
                    MemoryRegion::Nvm(NvmRegion {
                        name: Some(parsed_flm.meta.name.clone()),
                        range: flm_start..flm_end,
                        cores: core_names.clone(),
                        is_alias: false,
                        access: None,
                    }),
                );
            }
            if let (Some(rs), Some(rz)) = (options.ram_start, options.ram_size) {
                if rz > 0 {
                    target.memory_map.insert(
                        0,
                        MemoryRegion::Ram(RamRegion {
                            name: Some("FLM_WORK_RAM".into()),
                            range: rs..rs.saturating_add(rz),
                            cores: core_names,
                            access: None,
                        }),
                    );
                }
            }
            probe
                .attach(TargetSelector::Specified(target), Permissions::default())
                .map_err(|e| {
                    McuError::new(
                        ErrorCode::ProbeDisconnected,
                        FailureStage::FlashApply,
                        format!("Flash attach with FLM to '{chip}' failed: {e}"),
                        false,
                        "Check chip name, FLM algorithm compatibility, and SWD connection.",
                    )
                })?
        } else {
            let mut boosted_target = Registry::from_builtin_families()
                .get_target_by_name(chip)
                .ok()
                .and_then(|mut t| {
                    if apply_stm32h7_page_boost(&mut t) {
                        Some(t)
                    } else {
                        None
                    }
                });
            if let Some(target) = boosted_target.take() {
                probe
                    .attach(TargetSelector::Specified(target), Permissions::default())
                    .map_err(|e| {
                        McuError::new(
                            ErrorCode::ProbeDisconnected,
                            FailureStage::FlashApply,
                            format!("Flash attach to '{chip}' failed: {e}"),
                            false,
                            "Check chip name, power, and probe connection.",
                        )
                    })?
            } else {
                probe.attach(chip, Permissions::default()).map_err(|e| {
                    McuError::new(
                        ErrorCode::ProbeDisconnected,
                        FailureStage::FlashApply,
                        format!("Flash attach to '{chip}' failed: {e}"),
                        false,
                        "Check chip name, power, and probe connection.",
                    )
                })?
            }
        };
        self.last_connect_ms = t_conn.elapsed().as_millis() as u64;
        self.session = Some(session);
        Ok(())
    }

    fn disconnect(&mut self) -> McuResult<()> {
        if let Some(mut fast) = self.fast_dap.take() {
            fast.disconnect();
        }
        if let Some(session) = self.session.take() {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| drop(session)));
        }
        Ok(())
    }

    fn is_core_halted(&mut self) -> McuResult<bool> {
        if let Some(fast) = self.fast_dap.as_mut() {
            return fast.is_core_halted();
        }
        let session = self.session.as_mut().ok_or_else(|| {
            McuError::new(
                ErrorCode::ProbeDisconnected,
                FailureStage::BusRead,
                "Probe not connected.",
                true,
                "Connect probe first.",
            )
        })?;
        let mut core = session.core(0).map_err(|e| {
            McuError::new(ErrorCode::ProbeDisconnected, FailureStage::BusRead, e.to_string(), true, "Reconnect probe.")
        })?;
        let res = core.core_halted().map_err(|e| {
            McuError::new(ErrorCode::ProbeDisconnected, FailureStage::BusRead, e.to_string(), true, "Reconnect probe.")
        });
        let _ = core.flush();
        res
    }

    fn read_memory_u32(&mut self, addr: u64) -> McuResult<u32> {
        if let Some(fast) = self.fast_dap.as_mut() {
            return fast.read_mem_u32(addr as u32);
        }
        let session = self.session.as_mut().ok_or_else(|| {
            McuError::new(ErrorCode::ProbeDisconnected, FailureStage::BusRead, "Probe not connected.", true, "Connect probe.")
        })?;
        let mut core = session.core(0).map_err(|e| {
            McuError::new(ErrorCode::ProbeDisconnected, FailureStage::BusRead, e.to_string(), true, "Reconnect probe.")
        })?;
        let res = core.read_word_32(addr).map_err(|e| {
            McuError::new(ErrorCode::ProbeDisconnected, FailureStage::BusRead, format!("Read u32 @ 0x{addr:08x} failed: {e}"), true, "Check address and probe connection.")
        });
        let _ = core.flush();
        res
    }

    fn read_memory_bytes(&mut self, addr: u64, len: usize) -> McuResult<Vec<u8>> {
        if let Some(fast) = self.fast_dap.as_mut() {
            return fast.read_mem_bytes(addr, len);
        }
        let session = self.session.as_mut().ok_or_else(|| {
            McuError::new(ErrorCode::ProbeDisconnected, FailureStage::BusRead, "Probe not connected.", true, "Connect probe.")
        })?;
        let mut core = session.core(0).map_err(|e| {
            McuError::new(ErrorCode::ProbeDisconnected, FailureStage::BusRead, e.to_string(), true, "Reconnect probe.")
        })?;
        let mut buf = vec![0u8; len];
        let res = core.read(addr, &mut buf).map_err(|e| {
            McuError::new(ErrorCode::ProbeDisconnected, FailureStage::BusRead, format!("Read {len}B @ 0x{addr:08x} failed: {e}"), true, "Check address range and probe connection.")
        });
        let _ = core.flush();
        res.map(|()| buf)
    }

    fn write_memory_u32(&mut self, addr: u64, value: u32) -> McuResult<()> {
        if addr % 4 != 0 {
            return Err(McuError::new(
                ErrorCode::UnalignedWrite,
                FailureStage::BusWrite,
                format!("Unaligned 32-bit write address 0x{addr:08x}"),
                false,
                "Align address to 4 bytes.",
            ));
        }
        if let Some(fast) = self.fast_dap.as_mut() {
            let res = fast.write_mem_u32(addr as u32, value);
            self.raw_writes.fetch_add(1, Ordering::SeqCst);
            return res;
        }
        let session = self.session.as_mut().ok_or_else(|| {
            McuError::new(ErrorCode::ProbeDisconnected, FailureStage::BusWrite, "Probe not connected.", true, "Connect probe.")
        })?;
        let mut core = session.core(0).map_err(|e| {
            McuError::new(ErrorCode::ProbeDisconnected, FailureStage::BusWrite, e.to_string(), true, "Reconnect probe.")
        })?;
        let res = core.write_word_32(addr, value);
        self.raw_writes.fetch_add(1, Ordering::SeqCst);
        let _ = core.flush();
        res.map_err(|e| {
            McuError::new(
                ErrorCode::WriteUnknown,
                FailureStage::BusWrite,
                format!("Write u32 @ 0x{addr:08x} failed: {e}"),
                false,
                "Reconnect and inspect memory before retrying.",
            )
        })
    }

    fn flush(&mut self) -> McuResult<()> {
        if self.fast_dap.is_some() {
            return Ok(());
        }
        let session = self.session.as_mut().ok_or_else(|| {
            McuError::new(ErrorCode::ProbeDisconnected, FailureStage::BusWrite, "Probe not connected.", true, "Connect probe.")
        })?;
        let mut core = session.core(0).map_err(|e| {
            McuError::new(ErrorCode::ProbeDisconnected, FailureStage::BusWrite, e.to_string(), true, "Reconnect probe.")
        })?;
        core.flush().map_err(|e| {
            McuError::new(ErrorCode::WriteUnknown, FailureStage::BusWrite, format!("Flush failed: {e}"), false, "Verify target state.")
        })
    }

    fn plan_flash(&mut self, elf_path: &Path, chip: &str, verify: bool) -> McuResult<FlashPlan> {
        self.plan_flash_with_options(
            elf_path,
            chip,
            &FlashOptions {
                verify,
                ..Default::default()
            },
        )
    }

    fn plan_flash_with_options(
        &mut self,
        elf_path: &Path,
        chip: &str,
        options: &FlashOptions,
    ) -> McuResult<FlashPlan> {
        let bytes = std::fs::read(elf_path).map_err(|e| McuError::io(FailureStage::FlashPlan, e))?;
        let sha = sha256_hex(&bytes);
        let obj = object::File::parse(&*bytes).map_err(|e| {
            McuError::new(ErrorCode::InvalidInput, FailureStage::FlashPlan, format!("ELF parse error: {e}"), false, "Provide a valid ELF.")
        })?;
        let (flash_start, flash_end, flm_algo_name) = if let Some(ref fp) = options.flm_path {
            let parsed = crate::flm::parse_flm_file(Path::new(fp))?;
            (
                parsed.meta.flash_start,
                parsed.meta.flash_start.saturating_add(parsed.meta.flash_size),
                Some(parsed.meta.name),
            )
        } else {
            (0x0800_0000u64, 0x0900_0000u64, None)
        };
        let mut ranges = Vec::new();
        let mut total = 0u64;
        for seg in extract_segments(&obj) {
            if seg.vaddr >= flash_start && seg.vaddr < flash_end {
                ranges.push(FlashRange { name: seg.name, start: seg.vaddr, end: seg.vaddr + seg.size });
                total += seg.size;
            }
        }
        Ok(FlashPlan {
            probe_serial: self.serial.clone(),
            chip: chip.into(),
            elf_path: elf_path.to_string_lossy().into_owned(),
            elf_sha256: sha,
            ranges,
            total_bytes: total,
            verify: options.verify,
            erase_mode: options.erase_mode,
            reset_and_run: options.reset_and_run,
            flm_algorithm: flm_algo_name,
            dbgconf_path: options.dbgconf_path.clone(),
        })
    }

    fn apply_flash(&mut self, elf_path: &Path, chip: &str, verify: bool) -> McuResult<FlashResult> {
        self.apply_flash_with_options(
            elf_path,
            chip,
            &FlashOptions {
                verify,
                ..Default::default()
            },
        )
    }

    fn apply_flash_with_options(
        &mut self,
        elf_path: &Path,
        chip: &str,
        options: &FlashOptions,
    ) -> McuResult<FlashResult> {
        if let Some(fast_dap) = self.fast_dap.as_mut() {
            return fast_dap.flash_elf(elf_path, chip, options, self.last_connect_ms);
        }
        let t0 = std::time::Instant::now();
        let plan = self.plan_flash_with_options(elf_path, chip, options)?;

        // Execute .dbgconf debug configuration script before flashing if configured
        let t_dbg = Instant::now();
        let dbgconf_report = if let Some(ref dc_path) = options.dbgconf_path {
            let p = Path::new(dc_path);
            let session = self.session.as_mut().ok_or_else(|| {
                McuError::new(ErrorCode::ProbeDisconnected, FailureStage::FlashApply, "Probe not connected for flash.", false, "Connect probe first.")
            })?;
            let mut core = session.core(0).map_err(|e| {
                McuError::new(ErrorCode::ProbeDisconnected, FailureStage::FlashApply, e.to_string(), false, "Check target.")
            })?;
            struct CoreBus<'a, 'b>(&'a mut probe_rs::Core<'b>);
            impl crate::dbgconf::DbgConfBus for CoreBus<'_, '_> {
                fn read_u32(&mut self, addr: u64) -> McuResult<u32> {
                    self.0.read_word_32(addr).map_err(|e| {
                        McuError::new(ErrorCode::ProbeDisconnected, FailureStage::FlashApply, format!("dbgconf read @ 0x{addr:08x}: {e}"), true, "Check probe.")
                    })
                }
                fn write_u32(&mut self, addr: u64, val: u32) -> McuResult<()> {
                    self.0.write_word_32(addr, val).map_err(|e| {
                        McuError::new(ErrorCode::IoError, FailureStage::FlashApply, format!("dbgconf write @ 0x{addr:08x}: {e}"), false, "Check address/permissions.")
                    })
                }
            }
            Some(crate::dbgconf::execute_dbgconf(
                p,
                chip,
                options.dbgconf_stop_on_error,
                false,
                &mut CoreBus(&mut core),
            )?)
        } else {
            None
        };
        let dbgconf_ms = if dbgconf_report.is_some() {
            t_dbg.elapsed().as_millis() as u64
        } else {
            0
        };

        #[derive(Default)]
        struct PhaseAcc {
            erase_start: Option<Instant>,
            prog_start: Option<Instant>,
            verify_start: Option<Instant>,
            erase_ms: u64,
            program_ms: u64,
            verify_ms: u64,
            erase_prog_sum: Duration,
            prog_sum: Duration,
            verify_sum: Duration,
            prog_done: u64,
        }
        let acc = Arc::new(Mutex::new(PhaseAcc::default()));
        let acc_cb = Arc::clone(&acc);
        let total_bytes_prog = plan.total_bytes;
        let conn_ms_prog = self.last_connect_ms;
        let progress = FlashProgress::new(move |ev| {
            let mut g = acc_cb.lock().unwrap();
            let elapsed = t0.elapsed().as_millis() as u64 + conn_ms_prog;
            match ev {
                ProgressEvent::Started(ProgressOperation::Erase) => {
                    g.erase_start = Some(Instant::now());
                    crate::update_flash_progress(true, "erase", 0, total_bytes_prog, 15, "Erasing sectors...", elapsed);
                }
                ProgressEvent::Started(ProgressOperation::Program) => {
                    g.prog_start = Some(Instant::now());
                    crate::update_flash_progress(true, "program", 0, total_bytes_prog, 30, "Programming...", elapsed);
                }
                ProgressEvent::Started(ProgressOperation::Verify) => {
                    g.verify_start = Some(Instant::now());
                    crate::update_flash_progress(true, "verify", total_bytes_prog, total_bytes_prog, 92, "Verifying...", elapsed);
                }
                ProgressEvent::Progress { operation, size, time } => match operation {
                    ProgressOperation::Erase => g.erase_prog_sum += time,
                    ProgressOperation::Program => {
                        g.prog_sum += time;
                        g.prog_done = g.prog_done.saturating_add(size);
                        let done = g.prog_done.min(total_bytes_prog);
                        let pct = (30 + ((done.saturating_mul(60)) / total_bytes_prog.max(1))) as u8;
                        crate::update_flash_progress(
                            true,
                            "program",
                            done,
                            total_bytes_prog,
                            pct.min(90),
                            format!("{:.1}/{:.1} KB", done as f64 / 1024.0, total_bytes_prog as f64 / 1024.0),
                            elapsed,
                        );
                    }
                    ProgressOperation::Verify => g.verify_sum += time,
                    ProgressOperation::Fill => {}
                },
                ProgressEvent::Finished(ProgressOperation::Erase) => {
                    g.erase_ms = g.erase_start.take().map(|t| t.elapsed().as_millis() as u64).unwrap_or(g.erase_prog_sum.as_millis() as u64);
                }
                ProgressEvent::Finished(ProgressOperation::Program) => {
                    g.program_ms = g.prog_start.take().map(|t| t.elapsed().as_millis() as u64).unwrap_or(g.prog_sum.as_millis() as u64);
                }
                ProgressEvent::Finished(ProgressOperation::Verify) => {
                    g.verify_ms = g.verify_start.take().map(|t| t.elapsed().as_millis() as u64).unwrap_or(g.verify_sum.as_millis() as u64);
                }
                _ => {}
            }
        });

        let session = self.session.as_mut().ok_or_else(|| {
            McuError::new(ErrorCode::ProbeDisconnected, FailureStage::FlashApply, "Probe not connected for flash.", false, "Connect probe first.")
        })?;
        let mut opts = DownloadOptions::default();
        // Use fast on-target Thumb-1 CRC32 verify after download (fallback to probe-rs verify if unsupported).
        opts.verify = false;
        opts.preverify = options.preverify;
        opts.do_chip_erase = matches!(options.erase_mode, FlashEraseMode::EraseFullChip);
        opts.skip_erase = matches!(options.erase_mode, FlashEraseMode::DoNotErase);
        opts.progress = Some(progress.clone());
        download_file_with_options(session, elf_path, Format::Elf(Default::default()), opts).map_err(|e| {
            let err = McuError::new(ErrorCode::IoError, FailureStage::FlashApply, format!("Flash download failed: {e}"), false, "Check flash algorithm, target voltage, and protection bits.");
            crate::update_flash_progress(false, "error", 0, plan.total_bytes, 0, err.message.clone(), t0.elapsed().as_millis() as u64 + self.last_connect_ms);
            err
        })?;
        let mut crc_verify_ms: Option<u64> = None;
        let mut verify_note = "off";
        if options.verify {
            crate::update_flash_progress(
                true,
                "verify",
                plan.total_bytes,
                plan.total_bytes,
                92,
                "CRC32 verifying",
                t0.elapsed().as_millis() as u64 + self.last_connect_ms,
            );
            let t_ver = Instant::now();
            let elf_bytes = std::fs::read(elf_path).map_err(|e| McuError::io(FailureStage::FlashApply, e))?;
            let (f_start, f_end) = if let Some(first) = plan.ranges.first() {
                let last = plan.ranges.last().unwrap_or(first);
                (first.start.min(0x0800_0000), last.end.max(0x0900_0000))
            } else {
                (0x0800_0000, 0x0900_0000)
            };
            let owned_segs = crate::fast_verify::extract_elf_flash_segments(&elf_bytes, f_start, f_end)?;
            let seg_refs: Vec<(u64, &[u8])> = owned_segs.iter().map(|(a, d)| (*a, d.as_slice())).collect();
            let did_crc = crate::fast_verify::verify_flash_segments_crc32_probe_rs(
                session,
                &seg_refs,
                options.ram_start,
            )?;
            if !did_crc {
                let loader = probe_rs::flashing::build_loader(session, elf_path, Format::Elf(Default::default()), None).map_err(|e| {
                    McuError::new(ErrorCode::IoError, FailureStage::FlashApply, format!("Verify loader failed: {e}"), false, "Check ELF file.")
                })?;
                loader.verify(session, progress).map_err(|e| {
                    McuError::new(ErrorCode::IoError, FailureStage::FlashApply, format!("Flash verify failed: {e}"), false, "Re-flash target.")
                })?;
                verify_note = "probe_rs";
            } else {
                verify_note = "crc32";
            }
            crc_verify_ms = Some(t_ver.elapsed().as_millis() as u64);
        }
        let mut reset_issued = false;
        let mut reset_ms = 0u64;
        if options.reset_and_run {
            crate::update_flash_progress(
                true,
                "reset",
                plan.total_bytes,
                plan.total_bytes,
                99,
                "Reset & run",
                t0.elapsed().as_millis() as u64 + self.last_connect_ms,
            );
            let t_rst = Instant::now();
            let mut core = session.core(0).map_err(|e| {
                McuError::new(ErrorCode::ProbeDisconnected, FailureStage::FlashApply, e.to_string(), false, "Check target.")
            })?;
            core.reset().map_err(|e| {
                McuError::new(ErrorCode::ProbeDisconnected, FailureStage::FlashApply, e.to_string(), false, "Reset target manually.")
            })?;
            reset_ms = t_rst.elapsed().as_millis() as u64;
            reset_issued = true;
        }
        let duration_ms = t0.elapsed().as_millis() as u64;
        let g = acc.lock().unwrap();
        let erase_ms = if g.erase_ms > 0 { g.erase_ms } else { g.erase_prog_sum.as_millis() as u64 };
        let program_ms = if g.program_ms > 0 { g.program_ms } else { g.prog_sum.as_millis() as u64 };
        let verify_ms = crc_verify_ms.unwrap_or_else(|| {
            if g.verify_ms > 0 { g.verify_ms } else { g.verify_sum.as_millis() as u64 }
        });
        let total_with_conn = duration_ms.saturating_add(self.last_connect_ms).max(1);
        let kb_per_sec = (plan.total_bytes as f64 / 1024.0) / (total_with_conn as f64 / 1000.0);
        crate::update_flash_progress(false, "done", plan.total_bytes, plan.total_bytes, 100, "Complete", total_with_conn);
        Ok(FlashResult {
            verified: options.verify,
            reset_issued,
            bytes_written: plan.total_bytes,
            duration_ms,
            flm_algorithm: plan.flm_algorithm,
            dbgconf_report,
            timings: Some(FlashTimings {
                connect_ms: self.last_connect_ms,
                dbgconf_ms,
                erase_ms,
                program_ms,
                verify_ms,
                reset_ms,
                actual_speed_khz: self.actual_speed_khz,
                kb_per_sec,
            }),
            backend: Some("probe_rs".into()),
            log: Some(format!("backend=probe_rs verify={verify_note}")),
        })
    }

    fn start_trace(&mut self, config: &TraceConfig) -> McuResult<()> {
        if config.swo_baud_hz == 0 || config.core_clock_hz < config.swo_baud_hz {
            return Err(McuError::new(
                ErrorCode::InvalidInput,
                FailureStage::ProbeConnect,
                format!(
                    "Invalid SWO clock configuration: core_clock_hz={} must be >= swo_baud_hz={} (> 0).",
                    config.core_clock_hz, config.swo_baud_hz
                ),
                false,
                "Set Core Clock >= SWO Baud and SWO Baud > 0.",
            ));
        }
        let session = self.session.as_mut().ok_or_else(|| {
            McuError::new(ErrorCode::ProbeDisconnected, FailureStage::ProbeConnect, "Probe not connected for trace.", true, "Open a Live Debug session first.")
        })?;
        let mode = if config.mode.eq_ignore_ascii_case("manchester") {
            SwoMode::Manchester
        } else {
            SwoMode::Uart
        };
        let swo_cfg = SwoConfig::new(config.core_clock_hz)
            .set_baud(config.swo_baud_hz)
            .set_mode(mode);
        session.setup_tracing(0, TraceSink::Swo(swo_cfg)).map_err(|e| {
            McuError::new(
                ErrorCode::IoError,
                FailureStage::ProbeConnect,
                format!("Failed to start SWO/ITM trace: {e}"),
                false,
                "Verify probe supports SWO and target clock/baud match.",
            )
        })?;
        if let Ok(mut core) = session.core(0) {
            let _ = core.write_word_32(0xE000_0E00, config.itm_enable_mask);
            let _ = core.write_word_32(0xE000_0E40, config.itm_privilege_mask);
            if let Ok(mut tcr) = core.read_word_32(0xE000_0E80) {
                if config.timestamps_enable {
                    tcr |= 1 << 1;
                } else {
                    tcr &= !(1 << 1);
                }
                let _ = core.write_word_32(0xE000_0E80, tcr);
            }
            if let Ok(mut dwt_ctrl) = core.read_word_32(0xE000_1000) {
                if config.pc_sampling_enable {
                    dwt_ctrl |= 1 << 12; // PCSAMPLENA
                } else {
                    dwt_ctrl &= !(1 << 12);
                }
                if config.trace_events_mask != 0 {
                    dwt_ctrl |= (config.trace_events_mask & 0x3F) << 16;
                }
                let _ = core.write_word_32(0xE000_1000, dwt_ctrl);
            }
        }
        Ok(())
    }

    fn stop_trace(&mut self) -> McuResult<()> {
        if let Some(session) = self.session.as_mut() {
            let _ = session.disable_swv(0);
        }
        Ok(())
    }

    fn read_trace_bytes(&mut self) -> McuResult<Vec<u8>> {
        let session = self.session.as_mut().ok_or_else(|| {
            McuError::new(ErrorCode::ProbeDisconnected, FailureStage::BusRead, "Probe not connected.", true, "Connect probe first.")
        })?;
        session.read_trace_data().map_err(|e| {
            McuError::new(ErrorCode::ProbeDisconnected, FailureStage::BusRead, format!("SWO read failed: {e}"), true, "Verify trace connection.")
        })
    }

    fn erase_flash(&mut self, chip: &str) -> McuResult<FlashEraseResult> {
        let t0 = std::time::Instant::now();
        let session = self.session.as_mut().ok_or_else(|| {
            McuError::new(
                ErrorCode::ProbeDisconnected,
                FailureStage::FlashApply,
                "Probe not connected for flash erase.",
                false,
                "Connect probe first.",
            )
        })?;
        erase_all(session, FlashProgress::empty()).map_err(|e| {
            McuError::new(
                ErrorCode::IoError,
                FailureStage::FlashApply,
                format!("Flash erase failed: {e}"),
                false,
                "Check target voltage, SWD connection, and read/write protection bits.",
            )
        })?;
        Ok(FlashEraseResult {
            probe_serial: self.serial.clone(),
            chip: chip.into(),
            erased_all: true,
            duration_ms: t0.elapsed().as_millis() as u64,
        })
    }

    fn reset_and_run(&mut self) -> McuResult<()> {
        if let Some(fast) = self.fast_dap.as_mut() {
            return fast.reset_and_run();
        }
        let session = self.session.as_mut().ok_or_else(|| {
            McuError::new(ErrorCode::ProbeDisconnected, FailureStage::FlashApply, "Probe not connected.", false, "Connect probe.")
        })?;
        let mut core = session.core(0).map_err(|e| {
            McuError::new(ErrorCode::ProbeDisconnected, FailureStage::FlashApply, e.to_string(), false, "Reconnect probe.")
        })?;
        let res = core.reset().map_err(|e| {
            McuError::new(ErrorCode::ProbeDisconnected, FailureStage::FlashApply, e.to_string(), false, "Reset manually.")
        });
        let _ = core.flush();
        res
    }

    fn reset_and_halt(&mut self) -> McuResult<CoreRegisters> {
        if let Some(fast) = self.fast_dap.as_mut() {
            self.halt_calls.fetch_add(1, Ordering::SeqCst);
            fast.reset_and_halt()?;
            return fast.read_core_registers();
        }
        let session = self.session.as_mut().ok_or_else(|| {
            McuError::new(ErrorCode::ProbeDisconnected, FailureStage::ProbeConnect, "Probe not connected.", true, "Connect probe.")
        })?;
        let mut core = session.core(0).map_err(|e| {
            McuError::new(ErrorCode::ProbeDisconnected, FailureStage::ProbeConnect, e.to_string(), true, "Reconnect probe.")
        })?;
        self.halt_calls.fetch_add(1, Ordering::SeqCst);
        let res = core
            .reset_and_halt(Duration::from_millis(500))
            .map_err(|e| {
                McuError::new(ErrorCode::ProbeDisconnected, FailureStage::ProbeConnect, format!("Reset and halt failed: {e}"), true, "Check target power, NRST line, and SWD.")
            })
            .and_then(|_| read_arm_core_regs(&mut core));
        let _ = core.flush();
        res
    }

    fn raw_write_count(&self) -> u64 {
        self.raw_writes.load(Ordering::SeqCst)
    }

    fn halt_call_count(&self) -> u64 {
        self.halt_calls.load(Ordering::SeqCst)
    }

    fn halt_core(&mut self) -> McuResult<CoreRegisters> {
        if let Some(fast) = self.fast_dap.as_mut() {
            self.halt_calls.fetch_add(1, Ordering::SeqCst);
            return fast.halt_core();
        }
        let session = self.session.as_mut().ok_or_else(|| {
            McuError::new(ErrorCode::ProbeDisconnected, FailureStage::ProbeConnect, "Probe not connected.", true, "Connect probe.")
        })?;
        let mut core = session.core(0).map_err(|e| {
            McuError::new(ErrorCode::ProbeDisconnected, FailureStage::ProbeConnect, e.to_string(), true, "Reconnect probe.")
        })?;
        self.halt_calls.fetch_add(1, Ordering::SeqCst);
        let res = core
            .halt(Duration::from_millis(500))
            .map_err(|e| {
                McuError::new(ErrorCode::ProbeDisconnected, FailureStage::ProbeConnect, format!("Halt failed: {e}"), true, "Check target power and SWD.")
            })
            .and_then(|_| read_arm_core_regs(&mut core));
        let _ = core.flush();
        res
    }

    fn continue_core(&mut self) -> McuResult<()> {
        if let Some(fast) = self.fast_dap.as_mut() {
            return fast.continue_core();
        }
        let session = self.session.as_mut().ok_or_else(|| {
            McuError::new(ErrorCode::ProbeDisconnected, FailureStage::ProbeConnect, "Probe not connected.", true, "Connect probe.")
        })?;
        let mut core = session.core(0).map_err(|e| {
            McuError::new(ErrorCode::ProbeDisconnected, FailureStage::ProbeConnect, e.to_string(), true, "Reconnect probe.")
        })?;
        let res = core.run().map_err(|e| {
            McuError::new(ErrorCode::ProbeDisconnected, FailureStage::ProbeConnect, format!("Run/continue failed: {e}"), true, "Reconnect probe.")
        });
        let _ = core.flush();
        res
    }

    fn step_core(&mut self) -> McuResult<CoreRegisters> {
        if let Some(fast) = self.fast_dap.as_mut() {
            return fast.step_core();
        }
        let session = self.session.as_mut().ok_or_else(|| {
            McuError::new(ErrorCode::ProbeDisconnected, FailureStage::ProbeConnect, "Probe not connected.", true, "Connect probe.")
        })?;
        let mut core = session.core(0).map_err(|e| {
            McuError::new(ErrorCode::ProbeDisconnected, FailureStage::ProbeConnect, e.to_string(), true, "Reconnect probe.")
        })?;
        let res = core
            .step()
            .map_err(|e| {
                McuError::new(ErrorCode::ProbeDisconnected, FailureStage::ProbeConnect, format!("Step failed: {e}"), true, "Ensure core is halted before stepping.")
            })
            .and_then(|_| read_arm_core_regs(&mut core));
        let _ = core.flush();
        res
    }

    fn set_hw_breakpoint(&mut self, addr: u64) -> McuResult<()> {
        if let Some(fast) = self.fast_dap.as_mut() {
            return fast.set_hw_breakpoint(addr);
        }
        const DHCSR_ADDR: u64 = 0xE000_EDF0;
        const DHCSR_DBGKEY: u32 = 0xA05F_0000;
        const DHCSR_C_DEBUGEN: u32 = 1 << 0;

        let session = self.session.as_mut().ok_or_else(|| {
            McuError::new(ErrorCode::ProbeDisconnected, FailureStage::ProbeConnect, "Probe not connected.", true, "Connect probe.")
        })?;
        let mut core = session.core(0).map_err(|e| {
            McuError::new(ErrorCode::ProbeDisconnected, FailureStage::ProbeConnect, e.to_string(), true, "Reconnect probe.")
        })?;
        // Ensure halting debug is enabled (C_DEBUGEN=1) without setting C_HALT,
        // so FPB hardware breakpoints can halt a running core after non-intrusive attach.
        if let Ok(dhcsr) = core.read_word_32(DHCSR_ADDR) {
            if (dhcsr & DHCSR_C_DEBUGEN) == 0 {
                let _ = core.write_word_32(DHCSR_ADDR, DHCSR_DBGKEY | DHCSR_C_DEBUGEN);
            }
        }
        {
            struct CoreBus<'a, 'b>(&'a mut probe_rs::Core<'b>);
            impl crate::dwt::DwtBus for CoreBus<'_, '_> {
                fn read_u32(&mut self, a: u64) -> McuResult<u32> {
                    self.0.read_word_32(a).map_err(|e| {
                        McuError::new(ErrorCode::ProbeDisconnected, FailureStage::ProbeConnect, e.to_string(), true, "Reconnect probe.")
                    })
                }
                fn write_u32(&mut self, a: u64, v: u32) -> McuResult<()> {
                    self.0.write_word_32(a, v).map_err(|e| {
                        McuError::new(ErrorCode::ProbeDisconnected, FailureStage::ProbeConnect, e.to_string(), true, "Reconnect probe.")
                    })
                }
            }
            crate::dwt::freeze_stm32_timers_on_halt(&mut CoreBus(&mut core));
        }
        core.set_hw_breakpoint(addr & !1).map_err(|e| {
            McuError::new(ErrorCode::InvalidInput, FailureStage::ProbeConnect, format!("Set breakpoint @ 0x{addr:08x} failed: {e}"), false, "Check hardware breakpoint slot availability.")
        })?;
        core.flush().map_err(|e| {
            McuError::new(ErrorCode::ProbeDisconnected, FailureStage::ProbeConnect, format!("Flush breakpoint @ 0x{addr:08x} failed: {e}"), true, "Reconnect probe.")
        })
    }

    fn clear_hw_breakpoint(&mut self, addr: u64) -> McuResult<()> {
        if let Some(fast) = self.fast_dap.as_mut() {
            return fast.clear_hw_breakpoint(addr);
        }
        let session = self.session.as_mut().ok_or_else(|| {
            McuError::new(ErrorCode::ProbeDisconnected, FailureStage::ProbeConnect, "Probe not connected.", true, "Connect probe.")
        })?;
        let mut core = session.core(0).map_err(|e| {
            McuError::new(ErrorCode::ProbeDisconnected, FailureStage::ProbeConnect, e.to_string(), true, "Reconnect probe.")
        })?;
        core.clear_hw_breakpoint(addr & !1).map_err(|e| {
            McuError::new(ErrorCode::InvalidInput, FailureStage::ProbeConnect, format!("Clear breakpoint @ 0x{addr:08x} failed: {e}"), false, "Verify breakpoint address.")
        })?;
        core.flush().map_err(|e| {
            McuError::new(ErrorCode::ProbeDisconnected, FailureStage::ProbeConnect, format!("Flush clear breakpoint @ 0x{addr:08x} failed: {e}"), true, "Reconnect probe.")
        })
    }

    fn set_hw_watchpoint(
        &mut self,
        addr: u64,
        size: u32,
        access: mcu_engine::WatchpointAccess,
        match_value: Option<u32>,
    ) -> McuResult<bool> {
        if let Some(fast) = self.fast_dap.as_mut() {
            return fast.set_hw_watchpoint(addr, size, access, match_value);
        }
        let session = self.session.as_mut().ok_or_else(|| {
            McuError::new(ErrorCode::ProbeDisconnected, FailureStage::ProbeConnect, "Probe not connected.", true, "Connect probe.")
        })?;
        let mut core = session.core(0).map_err(|e| {
            McuError::new(ErrorCode::ProbeDisconnected, FailureStage::ProbeConnect, e.to_string(), true, "Reconnect probe.")
        })?;
        struct CoreBus<'a, 'b>(&'a mut probe_rs::Core<'b>);
        impl crate::dwt::DwtBus for CoreBus<'_, '_> {
            fn read_u32(&mut self, a: u64) -> McuResult<u32> {
                self.0.read_word_32(a).map_err(|e| {
                    McuError::new(ErrorCode::ProbeDisconnected, FailureStage::ProbeConnect, e.to_string(), true, "Reconnect probe.")
                })
            }
            fn write_u32(&mut self, a: u64, v: u32) -> McuResult<()> {
                self.0.write_word_32(a, v).map_err(|e| {
                    McuError::new(ErrorCode::ProbeDisconnected, FailureStage::ProbeConnect, e.to_string(), true, "Reconnect probe.")
                })
            }
        }
        let hw_active = crate::dwt::set_dwt_watchpoint(&mut CoreBus(&mut core), addr, size, access, match_value)?;
        core.flush().map_err(|e| {
            McuError::new(ErrorCode::ProbeDisconnected, FailureStage::ProbeConnect, format!("Flush watchpoint @ 0x{addr:08x} failed: {e}"), true, "Reconnect probe.")
        })?;
        Ok(hw_active)
    }

    fn clear_hw_watchpoint(
        &mut self,
        addr: u64,
        size: u32,
        access: mcu_engine::WatchpointAccess,
        match_value: Option<u32>,
    ) -> McuResult<()> {
        if let Some(fast) = self.fast_dap.as_mut() {
            return fast.clear_hw_watchpoint(addr, size, access, match_value);
        }
        let session = self.session.as_mut().ok_or_else(|| {
            McuError::new(ErrorCode::ProbeDisconnected, FailureStage::ProbeConnect, "Probe not connected.", true, "Connect probe.")
        })?;
        let mut core = session.core(0).map_err(|e| {
            McuError::new(ErrorCode::ProbeDisconnected, FailureStage::ProbeConnect, e.to_string(), true, "Reconnect probe.")
        })?;
        struct CoreBus<'a, 'b>(&'a mut probe_rs::Core<'b>);
        impl crate::dwt::DwtBus for CoreBus<'_, '_> {
            fn read_u32(&mut self, a: u64) -> McuResult<u32> {
                self.0.read_word_32(a).map_err(|e| {
                    McuError::new(ErrorCode::ProbeDisconnected, FailureStage::ProbeConnect, e.to_string(), true, "Reconnect probe.")
                })
            }
            fn write_u32(&mut self, a: u64, v: u32) -> McuResult<()> {
                self.0.write_word_32(a, v).map_err(|e| {
                    McuError::new(ErrorCode::ProbeDisconnected, FailureStage::ProbeConnect, e.to_string(), true, "Reconnect probe.")
                })
            }
        }
        crate::dwt::clear_dwt_watchpoint(&mut CoreBus(&mut core), addr, size, access, match_value)?;
        core.flush().map_err(|e| {
            McuError::new(ErrorCode::ProbeDisconnected, FailureStage::ProbeConnect, format!("Flush clear watchpoint @ 0x{addr:08x} failed: {e}"), true, "Reconnect probe.")
        })
    }

    fn read_core_registers(&mut self) -> McuResult<CoreRegisters> {
        if let Some(fast) = self.fast_dap.as_mut() {
            return fast.read_core_registers();
        }
        let session = self.session.as_mut().ok_or_else(|| {
            McuError::new(ErrorCode::ProbeDisconnected, FailureStage::ProbeConnect, "Probe not connected.", true, "Connect probe.")
        })?;
        let mut core = session.core(0).map_err(|e| {
            McuError::new(ErrorCode::ProbeDisconnected, FailureStage::ProbeConnect, e.to_string(), true, "Reconnect probe.")
        })?;
        let res = read_arm_core_regs(&mut core);
        let _ = core.flush();
        res
    }
}

fn read_arm_core_regs(core: &mut probe_rs::Core<'_>) -> McuResult<CoreRegisters> {
    let read_reg = |c: &mut probe_rs::Core<'_>, id: u16, name: &str| -> McuResult<u32> {
        c.read_core_reg::<u64>(RegisterId(id))
            .map(|v| v as u32)
            .map_err(|e| {
                McuError::new(
                    ErrorCode::ProbeDisconnected,
                    FailureStage::BusRead,
                    format!("Failed to read core register {name}: {e}"),
                    true,
                    "Verify probe connection and target state.",
                )
            })
    };
    let mut regs = CoreRegisters::default();
    for (i, slot) in regs.r.iter_mut().enumerate() {
        *slot = read_reg(core, i as u16, &format!("R{i}"))?;
    }
    regs.sp = read_reg(core, 13, "SP")?;
    regs.lr = read_reg(core, 14, "LR")?;
    regs.pc = read_reg(core, 15, "PC")?;
    regs.xpsr = read_reg(core, 16, "xPSR")?;
    Ok(regs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stm32h7_page_boost_upgrades_1kb_to_16kb() {
        let mut target = Registry::from_builtin_families()
            .get_target_by_name("STM32H723VETx")
            .unwrap();
        let before = target
            .flash_algorithms
            .iter()
            .find(|a| a.name == "stm32h72x-73x_1024")
            .unwrap()
            .flash_properties
            .page_size;
        assert_eq!(before, 0x400);

        assert!(apply_stm32h7_page_boost(&mut target));
        let algo = target
            .flash_algorithms
            .iter()
            .find(|a| a.name == "stm32h72x-73x_1024")
            .unwrap();
        assert_eq!(algo.flash_properties.page_size, 0x4000);
        assert!(algo.flash_properties.program_page_timeout >= 1600);
    }
}
