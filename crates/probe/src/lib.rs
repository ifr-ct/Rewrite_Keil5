pub mod dbgconf;
pub mod dwt;
pub mod fast_verify;
pub mod flm;
pub mod sim;
pub mod trace;
pub mod worker;

#[cfg(feature = "probe-rs-backend")]
pub mod fast_cmsisdap;
#[cfg(feature = "probe-rs-backend")]
pub mod probe_rs_backend;

pub use dbgconf::*;
pub use flm::*;
pub use sim::*;
pub use trace::*;
pub use worker::*;

use mcu_engine::{FlashProgressSnapshot, ProbeInfo};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

fn flash_progress_store() -> &'static Mutex<FlashProgressSnapshot> {
    static STORE: OnceLock<Mutex<FlashProgressSnapshot>> = OnceLock::new();
    STORE.get_or_init(|| Mutex::new(FlashProgressSnapshot::default()))
}

pub fn set_flash_progress(snapshot: FlashProgressSnapshot) {
    if let Ok(mut guard) = flash_progress_store().lock() {
        *guard = snapshot;
    }
}

pub fn get_flash_progress() -> FlashProgressSnapshot {
    flash_progress_store()
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default()
}

pub fn update_flash_progress(
    active: bool,
    phase: &str,
    done_bytes: u64,
    total_bytes: u64,
    percent: u8,
    detail: impl Into<String>,
    elapsed_ms: u64,
) {
    set_flash_progress(FlashProgressSnapshot {
        active,
        phase: phase.to_string(),
        done_bytes,
        total_bytes,
        percent: percent.min(100),
        detail: detail.into(),
        elapsed_ms,
    });
}

/// Resolves Keil Pack macro paths like `$$Device:STM32H723VETx$CMSIS\Flash\STM32H72x-73x_1024.FLM`
/// to real local files under standard Keil / Arm Pack installation directories.
/// Non-macro paths are returned unchanged.
pub fn resolve_pack_macro_path(raw: &str) -> mcu_engine::McuResult<PathBuf> {
    let mut roots = vec![
        PathBuf::from(r"D:\Documents\Keil_Pack"),
        PathBuf::from(r"D:\Program File\Keil v5\ARM\PACK"),
        PathBuf::from(r"C:\Keil_v5\ARM\PACK"),
        PathBuf::from(r"D:\Program File\Keil v5\ARM\Flash"),
        PathBuf::from(r"C:\Keil_v5\ARM\Flash"),
    ];
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        roots.push(PathBuf::from(local).join("Arm").join("Packs"));
    }
    resolve_pack_macro_in_roots(raw, &roots)
}

pub fn resolve_pack_macro_in_roots(
    raw: &str,
    roots: &[PathBuf],
) -> mcu_engine::McuResult<PathBuf> {
    let trimmed = raw.trim();
    if !trimmed.starts_with("$$") {
        return Ok(PathBuf::from(trimmed));
    }
    let after_prefix = trimmed.strip_prefix("$$").unwrap_or(trimmed);
    let sub_raw = after_prefix
        .split_once('$')
        .map(|(_, sub)| sub)
        .unwrap_or(after_prefix);
    let sub_norm = sub_raw.replace('\\', "/");
    let sub_clean = sub_norm.trim_start_matches('/').to_ascii_lowercase();
    let fname = Path::new(&sub_clean)
        .file_name()
        .map(|n| n.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();

    // Pass 1: exact case-insensitive normalized subpath suffix match
    if !sub_clean.is_empty() {
        for root in roots {
            if let Some(found) = find_pack_file(root, &sub_clean, true, 6) {
                return Ok(found);
            }
        }
    }
    // Pass 2: case-insensitive filename match
    if !fname.is_empty() {
        for root in roots {
            if let Some(found) = find_pack_file(root, &fname, false, 6) {
                return Ok(found);
            }
        }
    }
    Err(mcu_engine::McuError::new(
        mcu_engine::ErrorCode::NotFound,
        mcu_engine::FailureStage::FlashPlan,
        format!("Keil Pack macro '{trimmed}' not found in local Pack directories."),
        false,
        "Install the matching CMSIS Pack or leave the .FLM field empty to use the built-in probe-rs algorithm.",
    ))
}

fn find_pack_file(dir: &Path, needle_lower: &str, match_suffix: bool, depth: u8) -> Option<PathBuf> {
    if depth == 0 || !dir.is_dir() {
        return None;
    }
    let entries = std::fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file() {
            let hit = if match_suffix {
                let norm = path.to_string_lossy().replace('\\', "/").to_ascii_lowercase();
                norm.ends_with(needle_lower)
            } else {
                path.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.eq_ignore_ascii_case(needle_lower))
            };
            if hit {
                return Some(path);
            }
        } else if path.is_dir() {
            if let Some(found) = find_pack_file(&path, needle_lower, match_suffix, depth - 1) {
                return Some(found);
            }
        }
    }
    None
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DetectedSwDevice {
    pub idcode: String,
    pub device_name: String,
    pub ap_index: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProbeInspectReport {
    pub probe_found: bool,
    pub serial: String,
    pub identifier: String,
    pub probe_type: String,
    pub firmware_version: String,
    pub protocol: String,
    pub speed_khz: u32,
    pub devices: Vec<DetectedSwDevice>,
    pub error: Option<String>,
}

pub fn list_all_probes() -> Vec<ProbeInfo> {
    #[cfg(feature = "probe-rs-backend")]
    {
        probe_rs_backend::list_hardware_probes()
    }
    #[cfg(not(feature = "probe-rs-backend"))]
    {
        Vec::new()
    }
}

/// Strictly read-only probe & SW-DP inspection (NEVER halts, resets, erases, or flashes target).
pub fn inspect_probe_sw_devices(serial: &str, protocol: &str, speed_khz: u32) -> ProbeInspectReport {
    let proto_norm = if protocol.eq_ignore_ascii_case("JTAG") {
        "JTAG".to_string()
    } else {
        "SW".to_string()
    };
    if serial.is_empty() || serial.to_ascii_lowercase().starts_with("sim") {
        return ProbeInspectReport {
            probe_found: true,
            serial: if serial.is_empty() { "sim-ide".into() } else { serial.to_string() },
            identifier: "Simulated CMSIS-DAP".into(),
            probe_type: "Simulated".into(),
            firmware_version: "SIM-1.0".into(),
            protocol: proto_norm,
            speed_khz,
            devices: vec![DetectedSwDevice {
                idcode: "0x6BA02477".into(),
                device_name: "ARM CoreSight SW-DP".into(),
                ap_index: 0,
            }],
            error: None,
        };
    }
    #[cfg(feature = "probe-rs-backend")]
    {
        probe_rs_backend::inspect_hardware_probe_readonly(serial, &proto_norm, speed_khz)
    }
    #[cfg(not(feature = "probe-rs-backend"))]
    {
        ProbeInspectReport {
            probe_found: false,
            serial: serial.to_string(),
            identifier: String::new(),
            probe_type: String::new(),
            firmware_version: String::new(),
            protocol: proto_norm,
            speed_khz,
            devices: Vec::new(),
            error: Some("probe-rs backend disabled in this build.".into()),
        }
    }
}

pub fn new_hardware_backend(serial: String) -> mcu_engine::McuResult<Box<dyn mcu_engine::ProbeBackend>> {
    new_hardware_backend_with_options(serial, None, None)
}

pub fn new_hardware_backend_with_options(
    serial: String,
    protocol: Option<String>,
    speed_khz: Option<u32>,
) -> mcu_engine::McuResult<Box<dyn mcu_engine::ProbeBackend>> {
    #[cfg(feature = "probe-rs-backend")]
    {
        Ok(Box::new(probe_rs_backend::ProbeRsBackend::with_options(serial, protocol, speed_khz)))
    }
    #[cfg(not(feature = "probe-rs-backend"))]
    {
        let _ = (serial, protocol, speed_khz);
        Err(mcu_engine::McuError::new(
            mcu_engine::ErrorCode::UnsupportedLiveAttach,
            mcu_engine::FailureStage::ProbeConnect,
            "probe-rs backend disabled in this build.",
            false,
            "Rebuild with probe-rs-backend feature or use sim probe.",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mcu_engine::{ErrorCode, ProbeBackend};
    use mcu_symbols::test_elf::{DEMO_BUILD_ID_ADDR, DEMO_LIVE_BASE};

    #[tokio::test]
    async fn sim_worker_runs_control_loop_and_injects_faults() {
        let (backend, ctrl) = SimProbeBackend::new("SIM-001", [0xAB; 16], false);
        let handle = ProbeHandle::spawn(Box::new(backend));
        handle.connect_live_no_halt("STM32H723VGTx").await.unwrap();

        let id = handle.read_memory_bytes(DEMO_BUILD_ID_ADDR, 16).await.unwrap();
        assert_eq!(id, vec![0xAB; 16]);

        let t0 = handle.read_memory_u32(DEMO_LIVE_BASE).await.unwrap();
        ctrl.step_cycles(10);
        let t1 = handle.read_memory_u32(DEMO_LIVE_BASE).await.unwrap();
        assert_eq!(t1, t0 + 10);
        assert_eq!(handle.halt_call_count().await, 0);

        ctrl.set_fault(SimFault::Disconnect);
        assert_eq!(
            handle.read_memory_u32(DEMO_LIVE_BASE).await.unwrap_err().code,
            ErrorCode::ProbeDisconnected
        );
        ctrl.clear_fault();

        handle.connect_live_no_halt("STM32H723VGTx").await.unwrap();
        ctrl.set_fault(SimFault::WriteResponseLost);
        assert_eq!(
            handle.write_memory_u32(DEMO_LIVE_BASE + 12, 0.25_f32.to_bits()).await.unwrap_err().code,
            ErrorCode::WriteUnknown
        );
        handle.shutdown().await;
    }

    #[test]
    fn sim_unaligned_write_rejected_without_bus_write() {
        let (mut backend, _ctrl) = SimProbeBackend::new("SIM-002", [0x01; 16], false);
        backend.connect_live_no_halt("STM32H723VGTx").unwrap();
        assert_eq!(
            backend.write_memory_u32(DEMO_LIVE_BASE + 2, 123).unwrap_err().code,
            ErrorCode::UnalignedWrite
        );
        assert_eq!(backend.raw_write_count(), 0);
    }

    #[test]
    fn resolves_keil_pack_macro_preferring_exact_subpath() {
        let plain = resolve_pack_macro_in_roots(r"C:\foo\bar.FLM", &[]).unwrap();
        assert_eq!(plain, PathBuf::from(r"C:\foo\bar.FLM"));

        let base = std::env::temp_dir().join(format!("mcu-probe-pack-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let wrong_dir = base.join("Other").join("Flash");
        let right_dir = base.join("Keil").join("STM32H7xx_DFP").join("4.1.3").join("CMSIS").join("Flash");
        std::fs::create_dir_all(&wrong_dir).unwrap();
        std::fs::create_dir_all(&right_dir).unwrap();
        let wrong_file = wrong_dir.join("STM32H72x-73x_1024.FLM");
        let right_file = right_dir.join("STM32H72x-73x_1024.FLM");
        std::fs::write(&wrong_file, b"wrong").unwrap();
        std::fs::write(&right_file, b"right").unwrap();

        let macro_path = r"$$Device:STM32H723VETx$CMSIS\Flash\STM32H72x-73x_1024.FLM";
        let resolved = resolve_pack_macro_in_roots(macro_path, &[base.clone()]).unwrap();
        assert_eq!(resolved, right_file);

        let err = resolve_pack_macro_in_roots(r"$$Device:Nope$CMSIS\Flash\Missing.FLM", &[base.clone()])
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::NotFound);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn flash_progress_store_roundtrip() {
        update_flash_progress(true, "program", 4096, 8192, 60, "4.0/8.0 KB", 1234);
        let snap = get_flash_progress();
        assert!(snap.active);
        assert_eq!(snap.phase, "program");
        assert_eq!(snap.done_bytes, 4096);
        assert_eq!(snap.total_bytes, 8192);
        assert_eq!(snap.percent, 60);
        assert_eq!(snap.detail, "4.0/8.0 KB");
        assert_eq!(snap.elapsed_ms, 1234);
        update_flash_progress(false, "done", 8192, 8192, 100, "Complete", 2000);
        assert!(!get_flash_progress().active);
    }
}
