//! Pipelined CMSIS-DAP v1 (HID) and v2 (WinUSB Bulk) flash engine.
//!
//! Uses `DAP_Info(0xFE)` PacketCount sliding-window pipelining across
//! `DAP_Transfer(TAR)` + `DAP_TransferBlock(DRW)` packets, double-buffered
//! `.FLM` programming, `.dbgconf` pre-flash execution, and on-target Thumb-1
//! CRC32 verification (`fast_verify`).

use crate::dbgconf::{execute_dbgconf, DbgConfBus};
use crate::fast_verify::{build_crc32_ram_image, extract_elf_flash_segments, BKPT_HEADER_WORD};
use crate::flm::{parse_flm_file, ParsedFlm};
use mcu_engine::{
    CoreRegisters, ErrorCode, FailureStage, FlashEraseMode, FlashOptions, FlashResult,
    FlashTimings, McuError, McuResult,
};
use mcu_symbols::elf::sha256_hex;
use std::collections::{BTreeMap, VecDeque};
use std::path::Path;
use std::time::{Duration, Instant};

// CMSIS-DAP command IDs
const CMD_INFO: u8 = 0x00;
const CMD_CONNECT: u8 = 0x02;
const CMD_DISCONNECT: u8 = 0x03;
const CMD_TRANSFER_CONFIGURE: u8 = 0x04;
const CMD_TRANSFER: u8 = 0x05;
const CMD_TRANSFER_BLOCK: u8 = 0x06;
const CMD_SWJ_CLOCK: u8 = 0x11;
const CMD_SWJ_SEQUENCE: u8 = 0x12;
const CMD_SWD_CONFIGURE: u8 = 0x13;

// DAP_Info IDs
const INFO_PACKET_COUNT: u8 = 0xFE;
const INFO_PACKET_SIZE: u8 = 0xFF;

// DAP_Transfer request bytes
const REQ_DP_WRITE_ABORT: u8 = 0x00; // DP, Write, addr 0x0
const REQ_DP_READ_IDCODE: u8 = 0x02; // DP, Read, addr 0x0
const REQ_DP_WRITE_CTRL: u8 = 0x04; // DP, Write, addr 0x4
const REQ_DP_READ_CTRL: u8 = 0x06; // DP, Read, addr 0x4
const REQ_DP_WRITE_SELECT: u8 = 0x08; // DP, Write, addr 0x8
const REQ_AP_WRITE_CSW: u8 = 0x01; // AP, Write, addr 0x0
const REQ_AP_READ_CSW: u8 = 0x03; // AP, Read, addr 0x0
const REQ_AP_WRITE_TAR: u8 = 0x05; // AP, Write, addr 0x4
const REQ_AP_WRITE_DRW: u8 = 0x0D; // AP, Write, addr 0xC
const REQ_AP_READ_DRW: u8 = 0x0F; // AP, Read, addr 0xC

// Cortex-M debug registers
const DHCSR: u32 = 0xE000_EDF0;
const DCRSR: u32 = 0xE000_EDF4;
const DCRDR: u32 = 0xE000_EDF8;
const DEMCR: u32 = 0xE000_EDFC;
const AIRCR: u32 = 0xE000_ED0C;

const DHCSR_KEY: u32 = 0xA05F_0000;
const DHCSR_C_DEBUGEN: u32 = 1 << 0;
const DHCSR_C_HALT: u32 = 1 << 1;
const DHCSR_C_STEP: u32 = 1 << 2;
const DHCSR_C_MASKINTS: u32 = 1 << 3;
const DHCSR_S_REGRDY: u32 = 1 << 16;
const DHCSR_S_HALT: u32 = 1 << 17;

// Cortex-M Flash Patch and Breakpoint Unit (FPB)
const FP_CTRL: u32 = 0xE000_2000;
const FP_COMP0: u32 = 0xE000_2008;
const FP_CTRL_KEY: u32 = 1 << 1;
const FP_CTRL_ENABLE: u32 = 1 << 0;

/// Encodes a hardware breakpoint comparator register value for FPBv1 (`rev == 0`) or FPBv2 (`rev == 1`).
pub fn encode_fpb_comp(rev: u32, addr: u32) -> McuResult<u32> {
    if (addr & 1) != 0 {
        return Err(McuError::new(
            ErrorCode::InvalidInput,
            FailureStage::ProbeConnect,
            format!("Breakpoint address 0x{addr:08x} must be halfword-aligned."),
            false,
            "Align breakpoint address to 2 bytes.",
        ));
    }
    match rev {
        0 => {
            if addr >= 0x2000_0000 {
                return Err(McuError::new(
                    ErrorCode::InvalidInput,
                    FailureStage::ProbeConnect,
                    format!("FPBv1 cannot place breakpoint @ 0x{addr:08x} (>= 0x20000000)."),
                    false,
                    "Place breakpoint in Code region (< 0x20000000).",
                ));
            }
            let replace = if (addr & 0x2) == 0 { 0b01u32 } else { 0b10u32 };
            Ok((replace << 30) | (addr & 0x1FFF_FFFC) | 1)
        }
        1 => Ok((addr & 0xFFFF_FFFE) | 1),
        _ => Err(McuError::new(
            ErrorCode::InvalidInput,
            FailureStage::ProbeConnect,
            format!("Unsupported FPB revision {rev}."),
            false,
            "Check target core compatibility.",
        )),
    }
}

/// Decodes an enabled FPB comparator register value back into its breakpoint address.
pub fn decode_fpb_comp(rev: u32, comp: u32) -> Option<u32> {
    if (comp & 1) == 0 {
        return None;
    }
    match rev {
        0 => {
            let base = comp & 0x1FFF_FFFC;
            let replace = comp >> 30;
            match replace {
                0b01 => Some(base),
                0b10 => Some(base | 0x2),
                _ => None,
            }
        }
        1 => Some(comp & 0xFFFF_FFFE),
        _ => None,
    }
}

const DEFAULT_RAM_START: u32 = 0x2000_0000;
const DEFAULT_RAM_SIZE: u32 = 0x8000;

fn is_cmsis_dap_str(s: &str) -> bool {
    s.contains("CMSIS-DAP") || s.contains("CMSIS_DAP")
}

fn dap_err(stage: FailureStage, msg: impl Into<String>) -> McuError {
    McuError::new(
        ErrorCode::ProbeDisconnected,
        stage,
        msg.into(),
        true,
        "Check USB cable, probe power, and target SWD wiring.",
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExpectedResp {
    TransferSingle,
    TransferBlock { expected_words: u16 },
}

pub trait DapTransport {
    fn packet_size(&self) -> usize;
    fn packet_count(&self) -> usize;
    fn transport_name(&self) -> &'static str;
    fn send_raw(&mut self, payload: &[u8]) -> McuResult<()>;
    fn recv_raw(&mut self, timeout_ms: u32) -> McuResult<Vec<u8>>;
    fn drain(&mut self);
}

pub enum HardwareDapTransport {
    V2 {
        iface: nusb::Interface,
        out_ep: u8,
        in_ep: u8,
        packet_size: usize,
        packet_count: usize,
        rt: tokio::runtime::Runtime,
    },
    V1 {
        handle: hidapi::HidDevice,
        packet_size: usize,
        packet_count: usize,
    },
}

impl HardwareDapTransport {
    pub fn open(serial: &str) -> McuResult<Self> {
        let mut transport = if let Some(v2) = Self::try_open_v2(serial) {
            v2
        } else {
            Self::open_v1(serial)?
        };
        transport.drain();
        let pkt_size = query_dap_info_u16(&mut transport, INFO_PACKET_SIZE)
            .unwrap_or(64)
            .clamp(64, 1024) as usize;
        let pkt_count = query_dap_info_u8(&mut transport, INFO_PACKET_COUNT)
            .unwrap_or(1)
            .clamp(1, 64) as usize;
        match &mut transport {
            HardwareDapTransport::V2 {
                packet_size,
                packet_count,
                ..
            } => {
                *packet_size = pkt_size;
                *packet_count = pkt_count;
            }
            HardwareDapTransport::V1 {
                packet_size,
                packet_count,
                ..
            } => {
                *packet_size = pkt_size;
                *packet_count = pkt_count;
            }
        }
        Ok(transport)
    }

    fn matches_serial(serial_filter: &str, dev_serial: Option<&str>, prod: &str) -> bool {
        let f = serial_filter.trim();
        if f.is_empty() || f.eq_ignore_ascii_case("any") {
            return true;
        }
        if dev_serial == Some(f) {
            return true;
        }
        if let Some(ds) = dev_serial {
            if ds.eq_ignore_ascii_case(f) {
                return true;
            }
        }
        prod.contains(f)
    }

    fn try_open_v2(serial: &str) -> Option<Self> {
        use nusb::transfer::{Direction, EndpointType};
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .ok()?;
        let devices = nusb::list_devices().ok()?;
        for dev_info in devices {
            let prod = dev_info.product_string().unwrap_or("");
            let sn = dev_info.serial_number();
            if !Self::matches_serial(serial, sn, prod) {
                continue;
            }
            let has_dap_if = is_cmsis_dap_str(prod)
                || dev_info
                    .interfaces()
                    .any(|i| i.interface_string().is_some_and(is_cmsis_dap_str));
            if !has_dap_if {
                continue;
            }
            let Ok(device) = dev_info.open() else {
                continue;
            };
            let Some(cfg) = device.configurations().next() else {
                continue;
            };
            for iface_desc in cfg.interfaces() {
                let if_num = iface_desc.interface_number();
                let if_str_ok = dev_info
                    .interfaces()
                    .find(|i| i.interface_number() == if_num)
                    .and_then(|i| i.interface_string())
                    .is_some_and(is_cmsis_dap_str);
                if !if_str_ok {
                    continue;
                }
                for alt in iface_desc.alt_settings() {
                    if !(2..=3).contains(&alt.num_endpoints()) {
                        continue;
                    }
                    let eps: Vec<_> = alt.endpoints().collect();
                    if eps[0].transfer_type() != EndpointType::Bulk
                        || eps[0].direction() != Direction::Out
                        || eps[1].transfer_type() != EndpointType::Bulk
                        || eps[1].direction() != Direction::In
                    {
                        continue;
                    }
                    if let Ok(iface) = device.claim_interface(if_num) {
                        return Some(HardwareDapTransport::V2 {
                            iface,
                            out_ep: eps[0].address(),
                            in_ep: eps[1].address(),
                            packet_size: eps[1].max_packet_size().clamp(64, 1024),
                            packet_count: 1,
                            rt,
                        });
                    }
                }
            }
        }
        None
    }

    fn open_v1(serial: &str) -> McuResult<Self> {
        let api = hidapi::HidApi::new().map_err(|e| {
            dap_err(FailureStage::ProbeConnect, format!("HidApi init failed: {e}"))
        })?;
        for info in api.device_list() {
            let prod = info.product_string().unwrap_or("");
            let sn = info.serial_number();
            if !Self::matches_serial(serial, sn, prod) {
                continue;
            }
            if !is_cmsis_dap_str(prod) {
                continue;
            }
            let Ok(handle) = info.open_device(&api) else {
                continue;
            };
            let ok_str = handle
                .get_product_string()
                .ok()
                .flatten()
                .is_some_and(|s| is_cmsis_dap_str(&s));
            if ok_str {
                return Ok(HardwareDapTransport::V1 {
                    handle,
                    packet_size: 64,
                    packet_count: 1,
                });
            }
        }
        Err(McuError::new(
            ErrorCode::NotFound,
            FailureStage::ProbeConnect,
            format!("CMSIS-DAP probe '{serial}' not found for fast engine"),
            false,
            "Falling back to probe-rs.",
        ))
    }
}

impl DapTransport for HardwareDapTransport {
    fn packet_size(&self) -> usize {
        match self {
            HardwareDapTransport::V2 { packet_size, .. }
            | HardwareDapTransport::V1 { packet_size, .. } => *packet_size,
        }
    }

    fn packet_count(&self) -> usize {
        match self {
            HardwareDapTransport::V2 { packet_count, .. }
            | HardwareDapTransport::V1 { packet_count, .. } => *packet_count,
        }
    }

    fn transport_name(&self) -> &'static str {
        match self {
            HardwareDapTransport::V2 { .. } => "v2-bulk",
            HardwareDapTransport::V1 { .. } => "v1-hid",
        }
    }

    fn send_raw(&mut self, payload: &[u8]) -> McuResult<()> {
        match self {
            HardwareDapTransport::V2 {
                iface, out_ep, rt, ..
            } => {
                let data = payload.to_vec();
                let ep = *out_ep;
                rt.block_on(async {
                    match tokio::time::timeout(
                        Duration::from_millis(2000),
                        iface.bulk_out(ep, data),
                    )
                    .await
                    {
                        Ok(comp) => comp
                            .status
                            .map_err(|e| dap_err(FailureStage::FlashApply, format!("USB bulk OUT error: {e}"))),
                        Err(_) => Err(McuError::new(
                            ErrorCode::ProbeDisconnected,
                            FailureStage::FlashApply,
                            "USB bulk OUT timed out",
                            true,
                            "Check probe connection.",
                        )),
                    }
                })
            }
            HardwareDapTransport::V1 {
                handle,
                packet_size,
                ..
            } => {
                let mut report = vec![0u8; *packet_size + 1];
                let copy_len = payload.len().min(*packet_size);
                report[1..1 + copy_len].copy_from_slice(&payload[..copy_len]);
                handle
                    .write(&report)
                    .map(|_| ())
                    .map_err(|e| dap_err(FailureStage::FlashApply, format!("HID write error: {e}")))
            }
        }
    }

    fn recv_raw(&mut self, timeout_ms: u32) -> McuResult<Vec<u8>> {
        match self {
            HardwareDapTransport::V2 {
                iface,
                in_ep,
                packet_size,
                rt,
                ..
            } => {
                let ep = *in_ep;
                let max_len = (*packet_size).max(64);
                rt.block_on(async {
                    match tokio::time::timeout(
                        Duration::from_millis(timeout_ms as u64),
                        iface.bulk_in(ep, nusb::transfer::RequestBuffer::new(max_len)),
                    )
                    .await
                    {
                        Ok(comp) => {
                            comp.status.map_err(|e| {
                                dap_err(FailureStage::FlashApply, format!("USB bulk IN error: {e}"))
                            })?;
                            Ok(comp.data)
                        }
                        Err(_) => Err(McuError::new(
                            ErrorCode::ProbeDisconnected,
                            FailureStage::FlashApply,
                            "USB bulk IN timed out",
                            true,
                            "Check probe connection.",
                        )),
                    }
                })
            }
            HardwareDapTransport::V1 { handle, .. } => {
                let mut buf = [0u8; 1025];
                let n = handle
                    .read_timeout(&mut buf, timeout_ms as i32)
                    .map_err(|e| dap_err(FailureStage::FlashApply, format!("HID read error: {e}")))?;
                if n == 0 {
                    return Err(McuError::new(
                        ErrorCode::ProbeDisconnected,
                        FailureStage::FlashApply,
                        "HID read timed out",
                        true,
                        "Check probe connection.",
                    ));
                }
                Ok(buf[..n].to_vec())
            }
        }
    }

    fn drain(&mut self) {
        for _ in 0..64 {
            if self.recv_raw(2).is_err() {
                break;
            }
        }
    }
}

fn query_dap_info_bytes<T: DapTransport>(t: &mut T, id: u8) -> Option<Vec<u8>> {
    for _ in 0..4 {
        t.send_raw(&[CMD_INFO, id]).ok()?;
        if let Ok(resp) = t.recv_raw(500) {
            if resp.len() >= 2 && resp[0] == CMD_INFO {
                let len = resp[1] as usize;
                if resp.len() >= 2 + len {
                    return Some(resp[2..2 + len].to_vec());
                }
            }
        }
    }
    None
}

fn query_dap_info_u8<T: DapTransport>(t: &mut T, id: u8) -> Option<u8> {
    let b = query_dap_info_bytes(t, id)?;
    b.first().copied()
}

fn query_dap_info_u16<T: DapTransport>(t: &mut T, id: u8) -> Option<u16> {
    let b = query_dap_info_bytes(t, id)?;
    if b.len() >= 2 {
        Some(u16::from_le_bytes([b[0], b[1]]))
    } else {
        b.first().map(|&v| v as u16)
    }
}

/// Sliding-window pipelined CMSIS-DAP transfer engine.
pub struct DapPipeline<T: DapTransport> {
    pub transport: T,
    pub window: usize,
    in_flight: VecDeque<ExpectedResp>,
}

impl<T: DapTransport> DapPipeline<T> {
    pub fn new(transport: T) -> Self {
        let window = transport.packet_count().clamp(1, 16);
        Self {
            transport,
            window,
            in_flight: VecDeque::with_capacity(window),
        }
    }

    pub fn in_flight_len(&self) -> usize {
        self.in_flight.len()
    }

    pub fn enqueue_write_packet(&mut self, payload: &[u8], expected: ExpectedResp) -> McuResult<()> {
        if self.in_flight.len() >= self.window {
            self.pop_one_response()?;
        }
        if let Err(e) = self.transport.send_raw(payload) {
            self.drain_remaining_on_error();
            return Err(e);
        }
        self.in_flight.push_back(expected);
        Ok(())
    }

    pub fn pop_one_response(&mut self) -> McuResult<()> {
        let Some(expected) = self.in_flight.pop_front() else {
            return Ok(());
        };
        let resp = match self.transport.recv_raw(2000) {
            Ok(r) => r,
            Err(e) => {
                self.drain_remaining_on_error();
                return Err(e);
            }
        };
        if let Err(e) = Self::validate_response(&resp, expected) {
            self.drain_remaining_on_error();
            return Err(e);
        }
        Ok(())
    }

    fn validate_response(resp: &[u8], expected: ExpectedResp) -> McuResult<()> {
        match expected {
            ExpectedResp::TransferSingle => {
                if resp.len() < 3 || resp[0] != CMD_TRANSFER {
                    return Err(dap_err(
                        FailureStage::FlashApply,
                        format!("Unexpected DAP_Transfer response: {:02x?}", &resp[..resp.len().min(8)]),
                    ));
                }
                let ack = resp[2] & 0x07;
                if ack != 1 {
                    return Err(dap_err(
                        FailureStage::FlashApply,
                        format!("SWD DAP_Transfer error ack=0x{ack:x} count={}", resp[1]),
                    ));
                }
                Ok(())
            }
            ExpectedResp::TransferBlock { expected_words } => {
                if resp.len() < 4 || resp[0] != CMD_TRANSFER_BLOCK {
                    return Err(dap_err(
                        FailureStage::FlashApply,
                        format!(
                            "Unexpected DAP_TransferBlock response: {:02x?}",
                            &resp[..resp.len().min(8)]
                        ),
                    ));
                }
                let count = u16::from_le_bytes([resp[1], resp[2]]);
                let ack = resp[3] & 0x07;
                if ack != 1 || count != expected_words {
                    return Err(dap_err(
                        FailureStage::FlashApply,
                        format!(
                            "SWD DAP_TransferBlock error ack=0x{ack:x} count={count}/{expected_words}"
                        ),
                    ));
                }
                Ok(())
            }
        }
    }

    fn drain_remaining_on_error(&mut self) {
        let pending = self.in_flight.len();
        self.in_flight.clear();
        for _ in 0..pending {
            if self.transport.recv_raw(200).is_err() {
                break;
            }
        }
    }

    pub fn flush_pipeline(&mut self) -> McuResult<()> {
        while !self.in_flight.is_empty() {
            self.pop_one_response()?;
        }
        Ok(())
    }

    pub fn send_sync(&mut self, payload: &[u8]) -> McuResult<Vec<u8>> {
        self.flush_pipeline()?;
        self.transport.send_raw(payload)?;
        let resp = match self.transport.recv_raw(2000) {
            Ok(r) => r,
            Err(e) => {
                self.transport.drain();
                return Err(e);
            }
        };
        if resp.is_empty() || resp[0] != payload[0] {
            self.transport.drain();
            return Err(dap_err(
                FailureStage::FlashApply,
                format!(
                    "DAP command 0x{:02x} response mismatch: {:02x?}",
                    payload[0],
                    &resp[..resp.len().min(8)]
                ),
            ));
        }
        Ok(resp)
    }
}

/// Builds `DAP_Transfer(TAR)` + `DAP_TransferBlock(DRW)` packets respecting 1 KB TAR boundaries.
pub fn build_mem_write_packets(
    mut addr: u32,
    mut words: &[u32],
    packet_size: usize,
) -> Vec<(Vec<u8>, ExpectedResp)> {
    let max_words = ((packet_size.saturating_sub(6)) / 4).max(1);
    let mut out = Vec::new();
    while !words.is_empty() {
        let max_bytes = 1024 - ((addr & 0x3FF) as usize);
        let tar_words = (max_bytes / 4).max(1).min(words.len());
        let chunk_tar = &words[..tar_words];

        let mut tar_pkt = Vec::with_capacity(8);
        tar_pkt.extend_from_slice(&[CMD_TRANSFER, 0x00, 0x01, REQ_AP_WRITE_TAR]);
        tar_pkt.extend_from_slice(&addr.to_le_bytes());
        out.push((tar_pkt, ExpectedResp::TransferSingle));

        for sub in chunk_tar.chunks(max_words) {
            let cnt = sub.len() as u16;
            let mut blk = Vec::with_capacity(5 + sub.len() * 4);
            blk.push(CMD_TRANSFER_BLOCK);
            blk.push(0x00);
            blk.extend_from_slice(&cnt.to_le_bytes());
            blk.push(REQ_AP_WRITE_DRW);
            for &w in sub {
                blk.extend_from_slice(&w.to_le_bytes());
            }
            out.push((blk, ExpectedResp::TransferBlock { expected_words: cnt }));
        }

        addr = addr.wrapping_add((tar_words * 4) as u32);
        words = &words[tar_words..];
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RamLayout {
    pub bkpt_addr: u32,
    pub code_addr: u32,
    pub static_base: u32,
    pub stack_top: u32,
    pub page_size: u32,
    pub buf0_addr: u32,
    pub buf1_addr: Option<u32>,
}

fn align_up(v: u32, align: u32) -> u32 {
    (v + (align - 1)) & !(align - 1)
}

pub fn plan_ram_layout(ram_start: u32, ram_size: u32, flm: &ParsedFlm) -> McuResult<RamLayout> {
    let bkpt_addr = align_up(ram_start, 4);
    let code_addr = bkpt_addr.saturating_add(4);
    let code_len = flm.instructions.len() as u32;
    let static_base = code_addr.saturating_add(flm.data_section_offset as u32);
    let stack_bottom = align_up(code_addr.saturating_add(code_len), 8);
    let stack_size = 1024u32;
    let stack_top = stack_bottom.saturating_add(stack_size);
    let buf0_addr = align_up(stack_top, 4);
    let ram_end = ram_start.saturating_add(ram_size);
    if buf0_addr >= ram_end {
        return Err(McuError::new(
            ErrorCode::InvalidInput,
            FailureStage::FlashApply,
            format!(
                "Insufficient work RAM ({ram_size}B @ 0x{ram_start:08x}) for FLM '{}'.",
                flm.meta.name
            ),
            false,
            "Increase RAM for Algorithm in Driver Setup.",
        ));
    }
    let avail = ram_end - buf0_addr;
    let base_page = flm.meta.page_size.max(4);
    let is_h7_internal = flm.meta.name.to_ascii_uppercase().contains("STM32H7")
        && flm.meta.flash_start == 0x0800_0000
        && base_page == 0x400;

    let (page_size, double_buf) = if is_h7_internal {
        let mut best_db = 0u32;
        let mut cand = 0x8000u32;
        while cand >= 0x400 {
            if avail >= cand.saturating_mul(2) {
                best_db = cand;
                break;
            }
            cand >>= 1;
        }
        if best_db >= 0x400 {
            (best_db, true)
        } else if avail >= base_page {
            (base_page, false)
        } else {
            return Err(McuError::new(
                ErrorCode::InvalidInput,
                FailureStage::FlashApply,
                format!("Insufficient work RAM for 1 page ({base_page}B, avail {avail}B)."),
                false,
                "Increase RAM for Algorithm.",
            ));
        }
    } else if avail >= base_page.saturating_mul(2) {
        (base_page, true)
    } else if avail >= base_page {
        (base_page, false)
    } else {
        return Err(McuError::new(
            ErrorCode::InvalidInput,
            FailureStage::FlashApply,
            format!("Insufficient work RAM for FLM page ({base_page}B, avail {avail}B)."),
            false,
            "Increase RAM for Algorithm.",
        ));
    };

    let buf1_addr = if double_buf {
        Some(buf0_addr + page_size)
    } else {
        None
    };

    Ok(RamLayout {
        bkpt_addr,
        code_addr,
        static_base,
        stack_top,
        page_size,
        buf0_addr,
        buf1_addr,
    })
}

/// Collects sorted, deduplicated sector start addresses overlapping any `(start, data)` segment.
pub fn collect_target_sectors(flm: &ParsedFlm, segments: &[(u32, &[u8])]) -> Vec<u32> {
    let flash_start = flm.meta.flash_start as u32;
    let flash_end = flash_start.saturating_add(flm.meta.flash_size as u32);
    if flm.meta.sectors.is_empty() || flash_end <= flash_start {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut addr = flash_start;
    let mut desc_idx = 0usize;
    while addr < flash_end {
        if let Some(next_desc) = flm.meta.sectors.get(desc_idx + 1) {
            if flash_start.saturating_add(next_desc.offset) <= addr {
                desc_idx += 1;
            }
        }
        let sz = flm.meta.sectors[desc_idx].size;
        if sz == 0 {
            break;
        }
        let sec_end = addr.saturating_add(sz).min(flash_end);
        let hit = segments.iter().any(|(s_start, s_data)| {
            if s_data.is_empty() {
                return false;
            }
            let s_end = s_start.saturating_add(s_data.len() as u32);
            *s_start < sec_end && addr < s_end
        });
        if hit {
            out.push(addr);
        }
        if sec_end <= addr {
            break;
        }
        addr = sec_end;
    }
    out
}

/// Splits segments into `page_size`-aligned pages relative to `flash_start`, padded with `erased_byte`.
pub fn build_flash_pages(
    segments: &[(u32, &[u8])],
    flash_start: u32,
    page_size: u32,
    erased_byte: u8,
) -> Vec<(u32, Vec<u8>)> {
    let mut pages: BTreeMap<u32, Vec<u8>> = BTreeMap::new();
    let psz = page_size.max(4) as usize;
    for &(seg_addr, seg_data) in segments {
        let mut offset = 0usize;
        while offset < seg_data.len() {
            let cur = seg_addr.saturating_add(offset as u32);
            let rel = cur.saturating_sub(flash_start);
            let page_base = flash_start.saturating_add((rel / page_size) * page_size);
            let in_page = (cur - page_base) as usize;
            let take = (psz - in_page).min(seg_data.len() - offset);
            let buf = pages
                .entry(page_base)
                .or_insert_with(|| vec![erased_byte; psz]);
            buf[in_page..in_page + take].copy_from_slice(&seg_data[offset..offset + take]);
            offset += take;
        }
    }
    pages.into_iter().collect()
}

fn bytes_to_words_le(bytes: &[u8], pad: u8) -> Vec<u32> {
    bytes
        .chunks(4)
        .map(|c| {
            u32::from_le_bytes([
                c[0],
                c.get(1).copied().unwrap_or(pad),
                c.get(2).copied().unwrap_or(pad),
                c.get(3).copied().unwrap_or(pad),
            ])
        })
        .collect()
}

fn dp_write_pipe<T: DapTransport>(pipe: &mut DapPipeline<T>, req: u8, val: u32) -> McuResult<()> {
    let mut pkt = vec![CMD_TRANSFER, 0x00, 0x01, req];
    pkt.extend_from_slice(&val.to_le_bytes());
    let resp = pipe.send_sync(&pkt)?;
    if resp.len() < 3 || (resp[2] & 0x07) != 1 {
        return Err(dap_err(
            FailureStage::FlashApply,
            format!("SWD DP/AP write 0x{req:02x} failed: {:02x?}", &resp[..resp.len().min(4)]),
        ));
    }
    Ok(())
}

fn clear_dp_errors_pipe<T: DapTransport>(pipe: &mut DapPipeline<T>) {
    let mut pkt = vec![CMD_TRANSFER, 0x00, 0x01, REQ_DP_WRITE_ABORT];
    pkt.extend_from_slice(&0x1Eu32.to_le_bytes());
    let _ = pipe.send_sync(&pkt);
}

fn read_mem_32_pipe<T: DapTransport>(
    pipe: &mut DapPipeline<T>,
    mut addr: u32,
    mut out: &mut [u32],
) -> McuResult<()> {
    let max_words = ((pipe.transport.packet_size().saturating_sub(6)) / 4).max(1);
    while !out.is_empty() {
        let max_bytes = 1024 - ((addr & 0x3FF) as usize);
        let tar_words = (max_bytes / 4).max(1).min(out.len());
        if dp_write_pipe(pipe, REQ_AP_WRITE_TAR, addr).is_err() {
            clear_dp_errors_pipe(pipe);
            if let Err(e) = dp_write_pipe(pipe, REQ_AP_WRITE_TAR, addr) {
                clear_dp_errors_pipe(pipe);
                return Err(e);
            }
        }
        let mut read_off = 0usize;
        while read_off < tar_words {
            let cnt = (tar_words - read_off).min(max_words);
            let mut pkt = vec![CMD_TRANSFER_BLOCK, 0x00];
            pkt.extend_from_slice(&(cnt as u16).to_le_bytes());
            pkt.push(REQ_AP_READ_DRW);
            let expected_bytes = 4 + cnt * 4;
            let chunk_addr = addr.wrapping_add((read_off * 4) as u32);
            let resp = match pipe.send_sync(&pkt) {
                Ok(r)
                    if r.len() >= expected_bytes
                        && (r[3] & 0x07) == 1
                        && u16::from_le_bytes([r[1], r[2]]) as usize == cnt =>
                {
                    r
                }
                _ => {
                    clear_dp_errors_pipe(pipe);
                    if let Err(e) = dp_write_pipe(pipe, REQ_AP_WRITE_TAR, chunk_addr) {
                        clear_dp_errors_pipe(pipe);
                        return Err(e);
                    }
                    match pipe.send_sync(&pkt) {
                        Ok(r) => r,
                        Err(e) => {
                            clear_dp_errors_pipe(pipe);
                            return Err(e);
                        }
                    }
                }
            };
            if resp.len() < expected_bytes || (resp[3] & 0x07) != 1 {
                clear_dp_errors_pipe(pipe);
                return Err(dap_err(
                    FailureStage::BusRead,
                    format!("read_mem_32 @ 0x{chunk_addr:08x} failed"),
                ));
            }
            let got = u16::from_le_bytes([resp[1], resp[2]]) as usize;
            if got != cnt {
                clear_dp_errors_pipe(pipe);
                return Err(dap_err(
                    FailureStage::BusRead,
                    format!("read_mem_32 short read {got}/{cnt} @ 0x{chunk_addr:08x}"),
                ));
            }
            for (i, slot) in out[read_off..read_off + cnt].iter_mut().enumerate() {
                let b = &resp[4 + i * 4..8 + i * 4];
                *slot = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
            }
            read_off += cnt;
        }
        addr = addr.wrapping_add((tar_words * 4) as u32);
        out = &mut out[tar_words..];
    }
    Ok(())
}

pub struct FastCmsisDapSession {
    pipe: DapPipeline<HardwareDapTransport>,
    actual_speed_khz: u32,
    armed_bps: Vec<u32>,
    armed_watchpoints: Vec<(u64, u32, mcu_engine::WatchpointAccess, Option<u32>)>,
}

impl FastCmsisDapSession {
    pub fn connect(serial: &str, speed_khz: u32) -> McuResult<Self> {
        let transport = HardwareDapTransport::open(serial)?;
        let mut pipe = DapPipeline::new(transport);
        let speed = speed_khz.max(100);

        // DAP_Connect(SWD = 1)
        let conn_resp = pipe.send_sync(&[CMD_CONNECT, 0x01])?;
        if conn_resp.len() < 2 || conn_resp[1] == 0 {
            return Err(dap_err(FailureStage::ProbeConnect, "DAP_Connect(SWD) failed"));
        }

        // DAP_SWJ_Clock
        let hz = speed.saturating_mul(1000);
        let mut clk_pkt = vec![CMD_SWJ_CLOCK];
        clk_pkt.extend_from_slice(&hz.to_le_bytes());
        let clk_resp = pipe.send_sync(&clk_pkt)?;
        if clk_resp.len() < 2 || clk_resp[1] != 0 {
            return Err(dap_err(FailureStage::ProbeConnect, "DAP_SWJ_Clock failed"));
        }

        // DAP_TransferConfigure(idle=0, wait_retry=250, match_retry=0)
        let mut cfg_pkt = vec![CMD_TRANSFER_CONFIGURE, 0x00];
        cfg_pkt.extend_from_slice(&250u16.to_le_bytes());
        cfg_pkt.extend_from_slice(&0u16.to_le_bytes());
        let _ = pipe.send_sync(&cfg_pkt)?;

        // DAP_SWD_Configure(0)
        let _ = pipe.send_sync(&[CMD_SWD_CONFIGURE, 0x00])?;

        // JTAG-to-SWD line reset sequence
        let mut seq1 = vec![CMD_SWJ_SEQUENCE, 56];
        seq1.extend_from_slice(&[0xFF; 7]);
        let _ = pipe.send_sync(&seq1)?;
        let _ = pipe.send_sync(&[CMD_SWJ_SEQUENCE, 16, 0x9E, 0xE7])?;
        let _ = pipe.send_sync(&seq1)?;
        let _ = pipe.send_sync(&[CMD_SWJ_SEQUENCE, 8, 0x00])?;

        let mut sess = Self {
            pipe,
            actual_speed_khz: speed,
            armed_bps: Vec::new(),
            armed_watchpoints: Vec::new(),
        };

        // Initialize DP & power up debug domain
        let _idcode = sess.dp_read(REQ_DP_READ_IDCODE)?;
        sess.dp_write(REQ_DP_WRITE_ABORT, 0x1E)?;
        sess.dp_write(REQ_DP_WRITE_SELECT, 0)?;
        sess.dp_write(REQ_DP_WRITE_CTRL, 0x5000_0000)?;
        let t_pwr = Instant::now();
        loop {
            let ctrl = sess.dp_read(REQ_DP_READ_CTRL)?;
            if (ctrl & 0xF000_0000) == 0xF000_0000 {
                break;
            }
            if t_pwr.elapsed() >= Duration::from_millis(500) {
                return Err(dap_err(
                    FailureStage::ProbeConnect,
                    format!("DP power-up timeout (CTRL/STAT=0x{ctrl:08x})"),
                ));
            }
            std::thread::sleep(Duration::from_millis(1));
        }

        // Preserve upper CSW bits while setting 32-bit size + single auto-increment
        let base_csw = sess.dp_read(REQ_AP_READ_CSW)?;
        let csw_autoinc = (base_csw & !0x37) | 0x12;
        sess.dp_write(REQ_AP_WRITE_CSW, csw_autoinc)?;

        Ok(sess)
    }

    pub fn actual_speed_khz(&self) -> u32 {
        self.actual_speed_khz
    }

    fn dp_read(&mut self, req: u8) -> McuResult<u32> {
        let resp = self.pipe.send_sync(&[CMD_TRANSFER, 0x00, 0x01, req])?;
        if resp.len() < 7 || (resp[2] & 0x07) != 1 {
            return Err(dap_err(
                FailureStage::FlashApply,
                format!("SWD DP/AP read 0x{req:02x} failed: {:02x?}", &resp[..resp.len().min(7)]),
            ));
        }
        Ok(u32::from_le_bytes([resp[3], resp[4], resp[5], resp[6]]))
    }

    fn dp_write(&mut self, req: u8, val: u32) -> McuResult<()> {
        dp_write_pipe(&mut self.pipe, req, val)
    }

    /// Clears DP sticky error flags after a transient SWD FAULT/WAIT/short transfer.
    fn clear_dp_errors(&mut self) {
        clear_dp_errors_pipe(&mut self.pipe);
    }

    /// Re-runs SWD line reset and DP power-up after a link drop or HID packet desync.
    fn resync_swd(&mut self) -> McuResult<()> {
        self.pipe.transport.drain();
        let mut seq1 = vec![CMD_SWJ_SEQUENCE, 56];
        seq1.extend_from_slice(&[0xFF; 7]);
        let _ = self.pipe.send_sync(&seq1);
        let _ = self.pipe.send_sync(&[CMD_SWJ_SEQUENCE, 16, 0x9E, 0xE7]);
        let _ = self.pipe.send_sync(&seq1);
        let _ = self.pipe.send_sync(&[CMD_SWJ_SEQUENCE, 8, 0x00]);
        let _ = self.dp_read(REQ_DP_READ_IDCODE)?;
        let _ = self.dp_write(REQ_DP_WRITE_ABORT, 0x1E);
        self.dp_write(REQ_DP_WRITE_SELECT, 0)?;
        self.dp_write(REQ_DP_WRITE_CTRL, 0x5000_0000)?;
        let t_pwr = Instant::now();
        loop {
            let ctrl = self.dp_read(REQ_DP_READ_CTRL)?;
            if (ctrl & 0xF000_0000) == 0xF000_0000 {
                break;
            }
            if t_pwr.elapsed() >= Duration::from_millis(300) {
                return Err(dap_err(
                    FailureStage::ProbeConnect,
                    format!("SWD resync DP power-up timeout (CTRL/STAT=0x{ctrl:08x})"),
                ));
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        let base_csw = self.dp_read(REQ_AP_READ_CSW)?;
        let csw_autoinc = (base_csw & !0x37) | 0x12;
        self.dp_write(REQ_AP_WRITE_CSW, csw_autoinc)?;
        Ok(())
    }

    fn read_mem_u32_once(&mut self, addr: u32) -> McuResult<u32> {
        let mut pkt = Vec::with_capacity(9);
        pkt.extend_from_slice(&[CMD_TRANSFER, 0x00, 0x02, REQ_AP_WRITE_TAR]);
        pkt.extend_from_slice(&addr.to_le_bytes());
        pkt.push(REQ_AP_READ_DRW);
        let resp = self.pipe.send_sync(&pkt)?;
        if resp.len() < 7 || resp[1] != 2 || (resp[2] & 0x07) != 1 {
            return Err(dap_err(
                FailureStage::BusRead,
                format!("read_mem_u32 @ 0x{addr:08x} failed: {:02x?}", &resp[..resp.len().min(7)]),
            ));
        }
        Ok(u32::from_le_bytes([resp[3], resp[4], resp[5], resp[6]]))
    }

    /// Reads one 32-bit word via a single combined `TAR + DRW` `DAP_Transfer` packet,
    /// clearing DP sticky errors and resyncing SWD if needed on transient glitches.
    pub fn read_mem_u32(&mut self, addr: u32) -> McuResult<u32> {
        if let Ok(v) = self.read_mem_u32_once(addr) {
            return Ok(v);
        }
        self.clear_dp_errors();
        if let Ok(v) = self.read_mem_u32_once(addr) {
            return Ok(v);
        }
        let _ = self.resync_swd();
        let res = self.read_mem_u32_once(addr);
        if res.is_err() {
            self.clear_dp_errors();
        }
        res
    }

    fn write_mem_u32_once(&mut self, addr: u32, val: u32) -> McuResult<()> {
        let mut pkt = Vec::with_capacity(13);
        pkt.extend_from_slice(&[CMD_TRANSFER, 0x00, 0x02, REQ_AP_WRITE_TAR]);
        pkt.extend_from_slice(&addr.to_le_bytes());
        pkt.push(REQ_AP_WRITE_DRW);
        pkt.extend_from_slice(&val.to_le_bytes());
        let resp = self.pipe.send_sync(&pkt)?;
        if resp.len() < 3 || resp[1] != 2 || (resp[2] & 0x07) != 1 {
            return Err(dap_err(
                FailureStage::BusWrite,
                format!("write_mem_u32 @ 0x{addr:08x} failed: {:02x?}", &resp[..resp.len().min(4)]),
            ));
        }
        Ok(())
    }

    /// Writes one 32-bit word via a single combined `TAR + DRW` `DAP_Transfer` packet,
    /// clearing DP sticky errors and resyncing SWD if needed on transient glitches.
    pub fn write_mem_u32(&mut self, addr: u32, val: u32) -> McuResult<()> {
        if self.write_mem_u32_once(addr, val).is_ok() {
            return Ok(());
        }
        self.clear_dp_errors();
        if self.write_mem_u32_once(addr, val).is_ok() {
            return Ok(());
        }
        let _ = self.resync_swd();
        let res = self.write_mem_u32_once(addr, val);
        if res.is_err() {
            self.clear_dp_errors();
        }
        res
    }

    /// Reads arbitrary unaligned byte slice using word-aligned `DAP_TransferBlock`.
    pub fn read_mem_bytes(&mut self, addr: u64, len: usize) -> McuResult<Vec<u8>> {
        if len == 0 {
            return Ok(Vec::new());
        }
        let start_u32 = addr as u32;
        let aligned_start = start_u32 & !3;
        let end = start_u32.checked_add(len as u32).ok_or_else(|| {
            dap_err(FailureStage::BusRead, format!("Read range overflow @ 0x{addr:08x}+{len}"))
        })?;
        let aligned_end = (end.saturating_add(3)) & !3;
        let word_count = ((aligned_end - aligned_start) / 4) as usize;
        let mut words = vec![0u32; word_count];
        self.read_mem_32(aligned_start, &mut words)?;
        let mut bytes = Vec::with_capacity(word_count * 4);
        for w in words {
            bytes.extend_from_slice(&w.to_le_bytes());
        }
        let head = (start_u32 - aligned_start) as usize;
        Ok(bytes[head..head + len].to_vec())
    }

    pub fn is_core_halted(&mut self) -> McuResult<bool> {
        let dh = self.read_mem_u32(DHCSR)?;
        Ok((dh & DHCSR_S_HALT) != 0)
    }

    pub fn read_core_registers(&mut self) -> McuResult<CoreRegisters> {
        let mut regs = CoreRegisters::default();
        for (i, slot) in regs.r.iter_mut().enumerate() {
            *slot = self.read_core_reg(i as u32)?;
        }
        regs.sp = self.read_core_reg(13)?;
        regs.lr = self.read_core_reg(14)?;
        regs.pc = self.read_core_reg(15)?;
        regs.xpsr = self.read_core_reg(16)?;
        Ok(regs)
    }

    pub fn halt_core(&mut self) -> McuResult<CoreRegisters> {
        self.write_mem_u32(DHCSR, DHCSR_KEY | DHCSR_C_DEBUGEN | DHCSR_C_HALT)?;
        let t0 = Instant::now();
        loop {
            if let Ok(dh) = self.read_mem_u32(DHCSR) {
                if (dh & DHCSR_S_HALT) != 0 {
                    break;
                }
            }
            if t0.elapsed() >= Duration::from_millis(500) {
                return Err(dap_err(FailureStage::ProbeConnect, "Timed out waiting for core halt."));
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        self.read_core_registers()
    }

    pub fn continue_core(&mut self) -> McuResult<()> {
        // Clear C_HALT, C_STEP, and C_MASKINTS while keeping C_DEBUGEN=1 so FPB breakpoints stay active.
        self.write_mem_u32(DHCSR, DHCSR_KEY | DHCSR_C_DEBUGEN)
    }

    pub fn step_core(&mut self) -> McuResult<CoreRegisters> {
        // ARMv7-M rule: set C_MASKINTS while halted before asserting C_STEP.
        self.write_mem_u32(DHCSR, DHCSR_KEY | DHCSR_C_DEBUGEN | DHCSR_C_HALT | DHCSR_C_MASKINTS)?;
        self.write_mem_u32(DHCSR, DHCSR_KEY | DHCSR_C_DEBUGEN | DHCSR_C_STEP | DHCSR_C_MASKINTS)?;
        let t0 = Instant::now();
        loop {
            if let Ok(dh) = self.read_mem_u32(DHCSR) {
                if (dh & DHCSR_S_HALT) != 0 {
                    break;
                }
            }
            if t0.elapsed() >= Duration::from_millis(200) {
                let _ = self.write_mem_u32(DHCSR, DHCSR_KEY | DHCSR_C_DEBUGEN | DHCSR_C_HALT);
                return Err(dap_err(FailureStage::ProbeConnect, "Timed out waiting for single step."));
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        self.write_mem_u32(DHCSR, DHCSR_KEY | DHCSR_C_DEBUGEN | DHCSR_C_HALT)?;
        self.read_core_registers()
    }

    pub fn reset_and_run(&mut self) -> McuResult<()> {
        let _ = self.write_mem_u32(DEMCR, 0x0100_0000); // TRCENA, clear VC_CORERESET
        let _ = self.write_mem_u32(DHCSR, DHCSR_KEY | DHCSR_C_DEBUGEN);
        self.write_mem_u32(AIRCR, 0x05FA_0004)?;
        std::thread::sleep(Duration::from_millis(15));
        self.clear_dp_errors();
        Ok(())
    }

    pub fn set_hw_breakpoint(&mut self, addr: u64) -> McuResult<()> {
        let aligned = (addr as u32) & !1;
        // Ensure halting debug is enabled (C_DEBUGEN=1) without halting a running core.
        let dhcsr = self.read_mem_u32(DHCSR)?;
        if (dhcsr & DHCSR_C_DEBUGEN) == 0 {
            self.write_mem_u32(DHCSR, DHCSR_KEY | DHCSR_C_DEBUGEN)?;
        }
        {
            struct Bus<'a>(&'a mut FastCmsisDapSession);
            impl crate::dwt::DwtBus for Bus<'_> {
                fn read_u32(&mut self, a: u64) -> McuResult<u32> {
                    self.0.read_mem_u32(a as u32)
                }
                fn write_u32(&mut self, a: u64, v: u32) -> McuResult<()> {
                    self.0.write_mem_u32(a as u32, v)
                }
            }
            crate::dwt::freeze_stm32_timers_on_halt(&mut Bus(self));
        }
        let fp_ctrl = self.read_mem_u32(FP_CTRL)?;
        let rev = (fp_ctrl >> 28) & 0xF;
        let num_code = (((fp_ctrl >> 4) & 0xF) | (((fp_ctrl >> 12) & 0x7) << 4)) as usize;
        if num_code == 0 {
            return Err(McuError::new(
                ErrorCode::InvalidInput,
                FailureStage::ProbeConnect,
                "Target FPB reports 0 hardware breakpoint units.",
                false,
                "Use software/hardware compatible target.",
            ));
        }
        if (fp_ctrl & FP_CTRL_ENABLE) == 0 {
            self.write_mem_u32(FP_CTRL, FP_CTRL_KEY | FP_CTRL_ENABLE)?;
        }
        let mut free_slot: Option<usize> = None;
        for slot in 0..num_code {
            let reg = FP_COMP0 + (slot * 4) as u32;
            let val = self.read_mem_u32(reg)?;
            if decode_fpb_comp(rev, val) == Some(aligned) {
                let enc = encode_fpb_comp(rev, aligned)?;
                self.write_mem_u32(reg, enc)?;
                if !self.armed_bps.contains(&aligned) {
                    self.armed_bps.push(aligned);
                }
                return Ok(());
            }
            if free_slot.is_none() && (val & 1) == 0 {
                free_slot = Some(slot);
            }
        }
        let Some(slot) = free_slot else {
            return Err(McuError::new(
                ErrorCode::InvalidInput,
                FailureStage::ProbeConnect,
                format!("No available hardware breakpoint units ({num_code} in use)."),
                false,
                "Clear an existing breakpoint before adding another.",
            ));
        };
        let enc = encode_fpb_comp(rev, aligned)?;
        self.write_mem_u32(FP_COMP0 + (slot * 4) as u32, enc)?;
        if !self.armed_bps.contains(&aligned) {
            self.armed_bps.push(aligned);
        }
        Ok(())
    }

    pub fn clear_hw_breakpoint(&mut self, addr: u64) -> McuResult<()> {
        let aligned = (addr as u32) & !1;
        let fp_ctrl = self.read_mem_u32(FP_CTRL)?;
        let rev = (fp_ctrl >> 28) & 0xF;
        let num_code = (((fp_ctrl >> 4) & 0xF) | (((fp_ctrl >> 12) & 0x7) << 4)) as usize;
        for slot in 0..num_code {
            let reg = FP_COMP0 + (slot * 4) as u32;
            let val = self.read_mem_u32(reg)?;
            if decode_fpb_comp(rev, val) == Some(aligned) {
                let _ = self.write_mem_u32(reg, 0);
            }
        }
        self.armed_bps.retain(|&b| b != aligned);
        Ok(())
    }

    pub fn set_hw_watchpoint(
        &mut self,
        addr: u64,
        size: u32,
        access: mcu_engine::WatchpointAccess,
        match_value: Option<u32>,
    ) -> McuResult<bool> {
        struct Bus<'a>(&'a mut FastCmsisDapSession);
        impl crate::dwt::DwtBus for Bus<'_> {
            fn read_u32(&mut self, a: u64) -> McuResult<u32> {
                self.0.read_mem_u32(a as u32)
            }
            fn write_u32(&mut self, a: u64, v: u32) -> McuResult<()> {
                self.0.write_mem_u32(a as u32, v)
            }
        }
        let hw_active = crate::dwt::set_dwt_watchpoint(&mut Bus(self), addr, size, access, match_value)?;
        let stored_match = if hw_active { match_value } else { None };
        let entry = (addr, size.max(1), access, stored_match);
        if !self.armed_watchpoints.contains(&entry) {
            self.armed_watchpoints.push(entry);
        }
        Ok(hw_active)
    }

    pub fn clear_hw_watchpoint(
        &mut self,
        addr: u64,
        size: u32,
        access: mcu_engine::WatchpointAccess,
        match_value: Option<u32>,
    ) -> McuResult<()> {
        struct Bus<'a>(&'a mut FastCmsisDapSession);
        impl crate::dwt::DwtBus for Bus<'_> {
            fn read_u32(&mut self, a: u64) -> McuResult<u32> {
                self.0.read_mem_u32(a as u32)
            }
            fn write_u32(&mut self, a: u64, v: u32) -> McuResult<()> {
                self.0.write_mem_u32(a as u32, v)
            }
        }
        crate::dwt::clear_dwt_watchpoint(&mut Bus(self), addr, size, access, match_value)?;
        let entry = (addr, size.max(1), access, match_value);
        self.armed_watchpoints.retain(|&w| w != entry);
        Ok(())
    }

    pub fn write_mem_32_pipelined(&mut self, addr: u32, words: &[u32]) -> McuResult<()> {
        if words.is_empty() {
            return Ok(());
        }
        let pkts = build_mem_write_packets(addr, words, self.pipe.transport.packet_size());
        for (pkt, expected) in pkts {
            self.pipe.enqueue_write_packet(&pkt, expected)?;
        }
        self.pipe.flush_pipeline()
    }

    pub fn read_mem_32(&mut self, addr: u32, out: &mut [u32]) -> McuResult<()> {
        read_mem_32_pipe(&mut self.pipe, addr, out)
    }

    pub fn reset_and_halt(&mut self) -> McuResult<()> {
        self.write_mem_u32(DHCSR, DHCSR_KEY | DHCSR_C_DEBUGEN | DHCSR_C_HALT)?;
        self.write_mem_u32(DEMCR, 0x0100_0001)?; // TRCENA | VC_CORERESET
        let _ = self.write_mem_u32(AIRCR, 0x05FA_0004); // VECTKEY | SYSRESETREQ (may drop ACK mid-reset)
        std::thread::sleep(Duration::from_millis(15));
        let t0 = Instant::now();
        let mut last_dh = 0u32;
        loop {
            match self.read_mem_u32(DHCSR) {
                Ok(dh) => {
                    last_dh = dh;
                    if (dh & DHCSR_S_HALT) != 0 {
                        break;
                    }
                }
                Err(_) => {
                    self.clear_dp_errors();
                }
            }
            if t0.elapsed() >= Duration::from_millis(1000) {
                return Err(McuError::new(
                    ErrorCode::IoError,
                    FailureStage::ProbeConnect,
                    format!("Core reset_and_halt timed out (DHCSR=0x{last_dh:08x})"),
                    false,
                    "Check NRST line and target power.",
                ));
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let _ = self.write_mem_u32(DEMCR, 0x0100_0000);
        Ok(())
    }

    fn wait_regrdy(&mut self) -> McuResult<()> {
        let t0 = Instant::now();
        loop {
            if (self.read_mem_u32(DHCSR)? & DHCSR_S_REGRDY) != 0 {
                return Ok(());
            }
            if t0.elapsed() >= Duration::from_millis(200) {
                return Err(dap_err(FailureStage::FlashApply, "Timed out waiting for DHCSR.S_REGRDY"));
            }
        }
    }

    fn write_core_reg(&mut self, reg_sel: u32, val: u32) -> McuResult<()> {
        self.write_mem_u32(DCRDR, val)?;
        self.write_mem_u32(DCRSR, (1 << 16) | (reg_sel & 0x1F))?;
        self.wait_regrdy()
    }

    fn read_core_reg(&mut self, reg_sel: u32) -> McuResult<u32> {
        self.write_mem_u32(DCRSR, reg_sel & 0x1F)?;
        self.wait_regrdy()?;
        self.read_mem_u32(DCRDR)
    }

    #[allow(clippy::too_many_arguments)]
    fn start_cortex_m_function(
        &mut self,
        pc: u32,
        r0: Option<u32>,
        r1: Option<u32>,
        r2: Option<u32>,
        r3: Option<u32>,
        r9: Option<u32>,
        sp: Option<u32>,
        lr: u32,
    ) -> McuResult<()> {
        if let Some(v) = r0 {
            self.write_core_reg(0, v)?;
        }
        if let Some(v) = r1 {
            self.write_core_reg(1, v)?;
        }
        if let Some(v) = r2 {
            self.write_core_reg(2, v)?;
        }
        if let Some(v) = r3 {
            self.write_core_reg(3, v)?;
        }
        if let Some(v) = r9 {
            self.write_core_reg(9, v)?;
        }
        if let Some(v) = sp {
            self.write_core_reg(13, v)?;
        }
        self.write_core_reg(14, lr)?;
        self.write_core_reg(15, pc)?;
        self.write_core_reg(16, 0x0100_0000)?; // xPSR Thumb bit
        self.write_mem_u32(DHCSR, DHCSR_KEY | DHCSR_C_DEBUGEN)
    }

    fn wait_cortex_m_halt(&mut self, label: &str, timeout_ms: u64) -> McuResult<u32> {
        let t0 = Instant::now();
        loop {
            let dh = self.read_mem_u32(DHCSR)?;
            if (dh & DHCSR_S_HALT) != 0 {
                return self.read_core_reg(0);
            }
            if t0.elapsed() >= Duration::from_millis(timeout_ms) {
                let _ = self.write_mem_u32(DHCSR, DHCSR_KEY | DHCSR_C_DEBUGEN | DHCSR_C_HALT);
                let pc = self.read_core_reg(15).unwrap_or(0);
                let r0 = self.read_core_reg(0).unwrap_or(0);
                let r1 = self.read_core_reg(1).unwrap_or(0);
                let r2 = self.read_core_reg(2).unwrap_or(0);
                return Err(McuError::new(
                    ErrorCode::IoError,
                    FailureStage::FlashApply,
                    format!(
                        "{label} timed out after {timeout_ms}ms (DHCSR=0x{dh:08x}, PC=0x{pc:08x}, R0=0x{r0:08x}, R1=0x{r1:08x}, R2=0x{r2:08x})"
                    ),
                    false,
                    "Check target clock, FLM algorithm, and work RAM.",
                ));
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn call_flm(
        &mut self,
        name: &str,
        pc: u32,
        r0: Option<u32>,
        r1: Option<u32>,
        r2: Option<u32>,
        r9: Option<u32>,
        sp: Option<u32>,
        lr: u32,
        timeout_ms: u64,
    ) -> McuResult<()> {
        self.start_cortex_m_function(pc, r0, r1, r2, None, r9, sp, lr)?;
        let ret = self.wait_cortex_m_halt(&format!("FLM '{name}'"), timeout_ms)?;
        if ret != 0 {
            return Err(McuError::new(
                ErrorCode::IoError,
                FailureStage::FlashApply,
                format!("FLM '{name}' returned error code {ret} (0x{ret:x})"),
                false,
                "Check target flash voltage, sector alignment, and protection bits.",
            ));
        }
        Ok(())
    }

    pub fn disconnect(&mut self) {
        let bps = std::mem::take(&mut self.armed_bps);
        for bp in bps {
            let _ = self.clear_hw_breakpoint(bp as u64);
        }
        let wps = std::mem::take(&mut self.armed_watchpoints);
        for (addr, size, access, match_value) in wps {
            let _ = self.clear_hw_watchpoint(addr, size, access, match_value);
        }
        let _ = self.pipe.flush_pipeline();
        let _ = self.pipe.send_sync(&[CMD_DISCONNECT]);
    }

    pub fn flash_elf(
        &mut self,
        elf_path: &Path,
        chip: &str,
        options: &FlashOptions,
        connect_ms: u64,
    ) -> McuResult<FlashResult> {
        let res = self.flash_elf_inner(elf_path, chip, options, connect_ms);
        if let Err(ref e) = res {
            crate::update_flash_progress(false, "error", 0, 0, 0, e.message.clone(), 0);
        }
        res
    }

    fn flash_elf_inner(
        &mut self,
        elf_path: &Path,
        chip: &str,
        options: &FlashOptions,
        connect_ms: u64,
    ) -> McuResult<FlashResult> {
        let t0 = Instant::now();
        crate::update_flash_progress(true, "connect", 0, 0, 5, "Reset & halt target", connect_ms);
        let flm_path = options.flm_path.as_deref().ok_or_else(|| {
            McuError::new(
                ErrorCode::InvalidInput,
                FailureStage::FlashApply,
                "Fast CMSIS-DAP engine requires an .FLM algorithm path.",
                false,
                "Provide .FLM path or use probe-rs backend.",
            )
        })?;
        let flm = parse_flm_file(Path::new(flm_path))?;
        let elf_bytes =
            std::fs::read(elf_path).map_err(|e| McuError::io(FailureStage::FlashApply, e))?;
        let _sha = sha256_hex(&elf_bytes);
        let f_start = flm.meta.flash_start;
        let f_end = f_start.saturating_add(flm.meta.flash_size);
        let owned_segs: Vec<(u32, Vec<u8>)> = extract_elf_flash_segments(&elf_bytes, f_start, f_end)?
            .into_iter()
            .map(|(a, d)| (a as u32, d))
            .collect();
        let total_bytes: u64 = owned_segs.iter().map(|(_, d)| d.len() as u64).sum();
        let seg_refs: Vec<(u32, &[u8])> =
            owned_segs.iter().map(|(a, d)| (*a, d.as_slice())).collect();

        let ram_start = options.ram_start.unwrap_or(DEFAULT_RAM_START as u64) as u32;
        let ram_size = options.ram_size.unwrap_or(DEFAULT_RAM_SIZE as u64) as u32;
        let layout = plan_ram_layout(ram_start, ram_size, &flm)?;

        self.reset_and_halt()?;

        // Optional .dbgconf script execution
        let t_dbg = Instant::now();
        let dbgconf_report = if let Some(ref dc_path) = options.dbgconf_path {
            crate::update_flash_progress(
                true,
                "dbgconf",
                0,
                total_bytes,
                8,
                "Running .dbgconf",
                t0.elapsed().as_millis() as u64 + connect_ms,
            );
            struct FastDapBus<'a>(&'a mut FastCmsisDapSession);
            impl DbgConfBus for FastDapBus<'_> {
                fn read_u32(&mut self, addr: u64) -> McuResult<u32> {
                    self.0.read_mem_u32(addr as u32)
                }
                fn write_u32(&mut self, addr: u64, val: u32) -> McuResult<()> {
                    self.0.write_mem_u32(addr as u32, val)
                }
            }
            Some(execute_dbgconf(
                Path::new(dc_path),
                chip,
                options.dbgconf_stop_on_error,
                false,
                &mut FastDapBus(self),
            )?)
        } else {
            None
        };
        let dbgconf_ms = if dbgconf_report.is_some() {
            t_dbg.elapsed().as_millis() as u64
        } else {
            0
        };

        // Load FLM code image into target RAM
        let t_load = Instant::now();
        crate::update_flash_progress(
            true,
            "load",
            0,
            total_bytes,
            10,
            "Loading FLM algorithm",
            t0.elapsed().as_millis() as u64 + connect_ms,
        );
        let mut flm_words = Vec::with_capacity(1 + flm.instructions.len().div_ceil(4));
        flm_words.push(BKPT_HEADER_WORD);
        flm_words.extend(bytes_to_words_le(&flm.instructions, 0));
        self.write_mem_32_pipelined(layout.bkpt_addr, &flm_words)?;
        let mut rb = vec![0u32; flm_words.len()];
        self.read_mem_32(layout.bkpt_addr, &mut rb)?;
        if rb != flm_words {
            return Err(McuError::new(
                ErrorCode::IoError,
                FailureStage::FlashApply,
                format!("FLM code readback mismatch @ 0x{:08x}", layout.bkpt_addr),
                false,
                "Check RAM for Algorithm address/size.",
            ));
        }
        let load_ms = t_load.elapsed().as_millis() as u64;

        let lr = layout.bkpt_addr | 1;
        let f_start_u32 = f_start as u32;
        let erase_timeout = (flm.meta.erase_sector_timeout_ms as u64).max(4000);
        let prog_timeout = (flm.meta.program_page_timeout_ms as u64)
            .saturating_mul((layout.page_size / flm.meta.page_size.max(1)).max(1) as u64)
            .max(2000);

        // Erase phase
        let t_erase = Instant::now();
        match options.erase_mode {
            FlashEraseMode::DoNotErase => {}
            FlashEraseMode::EraseFullChip => {
                if let Some(init_off) = flm.pc_init {
                    self.call_flm(
                        "Init(erase)",
                        layout.code_addr + init_off as u32,
                        Some(f_start_u32),
                        Some(0),
                        Some(1),
                        Some(layout.static_base),
                        Some(layout.stack_top),
                        lr,
                        4000,
                    )?;
                }
                if let Some(chip_off) = flm.pc_erase_all {
                    crate::update_flash_progress(
                        true,
                        "erase",
                        0,
                        total_bytes,
                        18,
                        "Full chip erase",
                        t0.elapsed().as_millis() as u64 + connect_ms,
                    );
                    self.call_flm(
                        "EraseChip",
                        layout.code_addr + chip_off as u32,
                        None,
                        None,
                        None,
                        None,
                        None,
                        lr,
                        40_000,
                    )?;
                } else {
                    let secs = collect_target_sectors(&flm, &seg_refs);
                    let n_secs = secs.len().max(1);
                    for (idx, s) in secs.into_iter().enumerate() {
                        let pct = (12 + ((idx * 18) / n_secs)) as u8;
                        crate::update_flash_progress(
                            true,
                            "erase",
                            0,
                            total_bytes,
                            pct,
                            format!("Sector {}/{n_secs}", idx + 1),
                            t0.elapsed().as_millis() as u64 + connect_ms,
                        );
                        self.call_flm(
                            "EraseSector",
                            layout.code_addr + flm.pc_erase_sector as u32,
                            Some(s),
                            None,
                            None,
                            None,
                            None,
                            lr,
                            erase_timeout,
                        )?;
                    }
                }
                if let Some(uninit_off) = flm.pc_uninit {
                    self.call_flm(
                        "UnInit(erase)",
                        layout.code_addr + uninit_off as u32,
                        Some(1),
                        None,
                        None,
                        None,
                        None,
                        lr,
                        4000,
                    )?;
                }
            }
            FlashEraseMode::EraseSectors => {
                let secs = collect_target_sectors(&flm, &seg_refs);
                if !secs.is_empty() {
                    if let Some(init_off) = flm.pc_init {
                        self.call_flm(
                            "Init(erase)",
                            layout.code_addr + init_off as u32,
                            Some(f_start_u32),
                            Some(0),
                            Some(1),
                            Some(layout.static_base),
                            Some(layout.stack_top),
                            lr,
                            4000,
                        )?;
                    }
                    let n_secs = secs.len().max(1);
                    for (idx, s) in secs.into_iter().enumerate() {
                        let pct = (12 + ((idx * 18) / n_secs)) as u8;
                        crate::update_flash_progress(
                            true,
                            "erase",
                            0,
                            total_bytes,
                            pct,
                            format!("Sector {}/{n_secs}", idx + 1),
                            t0.elapsed().as_millis() as u64 + connect_ms,
                        );
                        self.call_flm(
                            "EraseSector",
                            layout.code_addr + flm.pc_erase_sector as u32,
                            Some(s),
                            None,
                            None,
                            None,
                            None,
                            lr,
                            erase_timeout,
                        )?;
                    }
                    if let Some(uninit_off) = flm.pc_uninit {
                        self.call_flm(
                            "UnInit(erase)",
                            layout.code_addr + uninit_off as u32,
                            Some(1),
                            None,
                            None,
                            None,
                            None,
                            lr,
                            4000,
                        )?;
                    }
                }
            }
        }
        let erase_ms = t_erase.elapsed().as_millis() as u64;

        // Program phase (double-buffered when buf1_addr is available)
        let t_prog = Instant::now();
        let pages = build_flash_pages(&seg_refs, f_start_u32, layout.page_size, flm.meta.erased_byte_value);
        if !pages.is_empty() {
            if let Some(init_off) = flm.pc_init {
                self.call_flm(
                    "Init(program)",
                    layout.code_addr + init_off as u32,
                    Some(f_start_u32),
                    Some(0),
                    Some(2),
                    Some(layout.static_base),
                    Some(layout.stack_top),
                    lr,
                    4000,
                )?;
            }
            let pc_prog = layout.code_addr + flm.pc_program_page as u32;
            let n_pages = pages.len();
            let mut programmed_bytes: u64 = 0;
            let emit_prog = |done_raw: u64, page_idx: usize, elapsed_ms: u64| {
                let done = done_raw.min(total_bytes);
                let pct = (30 + ((done.saturating_mul(60)) / total_bytes.max(1))) as u8;
                crate::update_flash_progress(
                    true,
                    "program",
                    done,
                    total_bytes,
                    pct.min(90),
                    format!(
                        "{:.1}/{:.1} KB (page {page_idx}/{n_pages})",
                        done as f64 / 1024.0,
                        total_bytes as f64 / 1024.0
                    ),
                    elapsed_ms,
                );
            };
            emit_prog(0, 0, t0.elapsed().as_millis() as u64 + connect_ms);
            if let Some(buf1) = layout.buf1_addr {
                let bufs = [layout.buf0_addr, buf1];
                let (p0_addr, ref p0_data) = pages[0];
                let p0_words = bytes_to_words_le(p0_data, flm.meta.erased_byte_value);
                self.write_mem_32_pipelined(bufs[0], &p0_words)?;
                self.start_cortex_m_function(
                    pc_prog,
                    Some(p0_addr),
                    Some(p0_data.len() as u32),
                    Some(bufs[0]),
                    None,
                    None,
                    None,
                    lr,
                )?;
                let mut prev_len = p0_data.len() as u64;
                for (i, (p_addr, p_data)) in pages.iter().enumerate().skip(1) {
                    let buf_addr = bufs[i % 2];
                    let p_words = bytes_to_words_le(p_data, flm.meta.erased_byte_value);
                    // Overlap USB transfer into idle buffer while MCU programs previous page
                    self.write_mem_32_pipelined(buf_addr, &p_words)?;
                    let ret = self.wait_cortex_m_halt("FLM 'ProgramPage'", prog_timeout)?;
                    if ret != 0 {
                        return Err(McuError::new(
                            ErrorCode::IoError,
                            FailureStage::FlashApply,
                            format!("FLM 'ProgramPage' returned error code {ret} (0x{ret:x})"),
                            false,
                            "Check target flash voltage and protection bits.",
                        ));
                    }
                    programmed_bytes = programmed_bytes.saturating_add(prev_len);
                    emit_prog(programmed_bytes, i, t0.elapsed().as_millis() as u64 + connect_ms);
                    prev_len = p_data.len() as u64;
                    self.start_cortex_m_function(
                        pc_prog,
                        Some(*p_addr),
                        Some(p_data.len() as u32),
                        Some(buf_addr),
                        None,
                        None,
                        None,
                        lr,
                    )?;
                }
                let ret = self.wait_cortex_m_halt("FLM 'ProgramPage'", prog_timeout)?;
                if ret != 0 {
                    return Err(McuError::new(
                        ErrorCode::IoError,
                        FailureStage::FlashApply,
                        format!("FLM 'ProgramPage' returned error code {ret} (0x{ret:x})"),
                        false,
                        "Check target flash voltage and protection bits.",
                    ));
                }
                programmed_bytes = programmed_bytes.saturating_add(prev_len);
                emit_prog(programmed_bytes, n_pages, t0.elapsed().as_millis() as u64 + connect_ms);
            } else {
                for (i, (p_addr, p_data)) in pages.iter().enumerate() {
                    let p_words = bytes_to_words_le(p_data, flm.meta.erased_byte_value);
                    self.write_mem_32_pipelined(layout.buf0_addr, &p_words)?;
                    self.call_flm(
                        "ProgramPage",
                        pc_prog,
                        Some(*p_addr),
                        Some(p_data.len() as u32),
                        Some(layout.buf0_addr),
                        None,
                        None,
                        lr,
                        prog_timeout,
                    )?;
                    programmed_bytes = programmed_bytes.saturating_add(p_data.len() as u64);
                    emit_prog(programmed_bytes, i + 1, t0.elapsed().as_millis() as u64 + connect_ms);
                }
            }
            if let Some(uninit_off) = flm.pc_uninit {
                self.call_flm(
                    "UnInit(program)",
                    layout.code_addr + uninit_off as u32,
                    Some(2),
                    None,
                    None,
                    None,
                    None,
                    lr,
                    4000,
                )?;
            }
        }
        let program_ms = t_prog.elapsed().as_millis() as u64;

        // On-target Thumb-1 CRC32 verification
        let t_verify = Instant::now();
        let verify_mode = if options.verify {
            crate::update_flash_progress(
                true,
                "verify",
                total_bytes,
                total_bytes,
                92,
                "CRC32 verifying",
                t0.elapsed().as_millis() as u64 + connect_ms,
            );
            let crc_img = build_crc32_ram_image();
            self.write_mem_32_pipelined(layout.bkpt_addr, &crc_img)?;
            for &(seg_addr, seg_data) in &seg_refs {
                let expected = crc32fast::hash(seg_data);
                self.start_cortex_m_function(
                    layout.bkpt_addr + 4,
                    Some(seg_addr),
                    Some(seg_data.len() as u32),
                    Some(0xFFFF_FFFF),
                    None,
                    None,
                    None,
                    lr,
                )?;
                let actual = self.wait_cortex_m_halt("CRC32 verify", 5000)?;
                if actual != expected {
                    return Err(McuError::new(
                        ErrorCode::IoError,
                        FailureStage::FlashApply,
                        format!(
                            "Flash CRC32 verification mismatch at 0x{seg_addr:08x} ({}B): expected 0x{expected:08x}, got 0x{actual:08x}",
                            seg_data.len()
                        ),
                        false,
                        "Re-flash or check target flash protection/power.",
                    ));
                }
            }
            "crc32"
        } else {
            "off"
        };
        let verify_ms = if options.verify {
            t_verify.elapsed().as_millis() as u64
        } else {
            0
        };

        // Reset & run
        let t_rst = Instant::now();
        let reset_issued = if options.reset_and_run {
            crate::update_flash_progress(
                true,
                "reset",
                total_bytes,
                total_bytes,
                99,
                "Reset & run",
                t0.elapsed().as_millis() as u64 + connect_ms,
            );
            let _ = self.write_mem_u32(DEMCR, 0);
            let _ = self.write_mem_u32(DHCSR, DHCSR_KEY);
            let _ = self.write_mem_u32(AIRCR, 0x05FA_0004);
            true
        } else {
            false
        };
        let reset_ms = if reset_issued {
            t_rst.elapsed().as_millis() as u64
        } else {
            0
        };

        self.disconnect();

        let duration_ms = t0.elapsed().as_millis() as u64;
        let total_with_conn = duration_ms.saturating_add(connect_ms).max(1);
        let kb_per_sec = (total_bytes as f64 / 1024.0) / (total_with_conn as f64 / 1000.0);
        crate::update_flash_progress(false, "done", total_bytes, total_bytes, 100, "Complete", total_with_conn);
        let log_line = format!(
            "CMSIS-DAP {} pkt={}B queue={} win={} page={}B double_buf={} load={}ms verify={}",
            self.pipe.transport.transport_name(),
            self.pipe.transport.packet_size(),
            self.pipe.transport.packet_count(),
            self.pipe.window,
            layout.page_size,
            layout.buf1_addr.is_some(),
            load_ms,
            verify_mode
        );

        Ok(FlashResult {
            verified: options.verify,
            reset_issued,
            bytes_written: total_bytes,
            duration_ms,
            flm_algorithm: Some(flm.meta.name),
            dbgconf_report,
            timings: Some(FlashTimings {
                connect_ms,
                dbgconf_ms,
                erase_ms,
                program_ms,
                verify_ms,
                reset_ms,
                actual_speed_khz: Some(self.actual_speed_khz),
                kb_per_sec,
            }),
            backend: Some("cmsis_dap_fast".into()),
            log: Some(log_line),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flm::FlmMetadata;

    struct MockDapTransport {
        pkt_size: usize,
        pkt_count: usize,
        sent: Vec<Vec<u8>>,
        responses: VecDeque<McuResult<Vec<u8>>>,
        fail_at_recv: Option<usize>,
        recv_calls: usize,
    }

    impl MockDapTransport {
        fn new(pkt_size: usize, pkt_count: usize) -> Self {
            Self {
                pkt_size,
                pkt_count,
                sent: Vec::new(),
                responses: VecDeque::new(),
                fail_at_recv: None,
                recv_calls: 0,
            }
        }
    }

    impl DapTransport for MockDapTransport {
        fn packet_size(&self) -> usize {
            self.pkt_size
        }
        fn packet_count(&self) -> usize {
            self.pkt_count
        }
        fn transport_name(&self) -> &'static str {
            "mock"
        }
        fn send_raw(&mut self, payload: &[u8]) -> McuResult<()> {
            self.sent.push(payload.to_vec());
            let resp = match payload[0] {
                CMD_TRANSFER => vec![CMD_TRANSFER, 1, 1],
                CMD_TRANSFER_BLOCK => vec![CMD_TRANSFER_BLOCK, payload[2], payload[3], 1],
                other => vec![other, 0],
            };
            self.responses.push_back(Ok(resp));
            Ok(())
        }
        fn recv_raw(&mut self, _timeout_ms: u32) -> McuResult<Vec<u8>> {
            self.recv_calls += 1;
            if self.fail_at_recv == Some(self.recv_calls) {
                let _ = self.responses.pop_front();
                return Ok(vec![CMD_TRANSFER_BLOCK, 0, 0, 2]); // WAIT/FAULT error
            }
            self.responses
                .pop_front()
                .unwrap_or_else(|| Err(dap_err(FailureStage::FlashApply, "empty mock queue")))
        }
        fn drain(&mut self) {
            self.responses.clear();
        }
    }

    fn make_mock_flm(name: &str, page_size: u32, sectors: Vec<(u32, u32)>) -> ParsedFlm {
        ParsedFlm {
            meta: FlmMetadata {
                name: name.into(),
                version: 1,
                dev_type: 1,
                flash_start: 0x0800_0000,
                flash_size: 0x0010_0000,
                page_size,
                erased_byte_value: 0xFF,
                program_page_timeout_ms: 100,
                erase_sector_timeout_ms: 6000,
                sectors: sectors
                    .into_iter()
                    .map(|(size, offset)| crate::flm::FlmSector { size, offset })
                    .collect(),
                has_init: true,
                has_uninit: true,
                has_erase_chip: true,
                has_verify: false,
                has_blank_check: false,
            },
            instructions: vec![0u8; 536],
            pc_init: Some(0),
            pc_uninit: Some(0x28),
            pc_erase_sector: 0x94,
            pc_erase_all: Some(0x3A),
            pc_program_page: 0x114,
            pc_verify: None,
            pc_blank_check: None,
            data_section_offset: 532,
        }
    }

    #[test]
    fn plan_ram_layout_handles_32k_128k_and_4k() {
        let h7 = make_mock_flm("STM32H72x-73x_1024", 0x400, vec![(0x20000, 0)]);

        // 32 KB (Keil default): largest power-of-two double buffer = 8 KB pages
        let l32 = plan_ram_layout(0x2000_0000, 0x8000, &h7).unwrap();
        assert!(l32.buf1_addr.is_some());
        assert_eq!(l32.page_size, 0x2000);
        assert!(l32.page_size.is_power_of_two());
        assert_eq!(0x0800_0000 % l32.page_size, 0);
        assert!(l32.buf1_addr.unwrap() + l32.page_size <= 0x2000_8000);

        // 128 KB: capped at 32 KB double buffer
        let l128 = plan_ram_layout(0x2000_0000, 0x2_0000, &h7).unwrap();
        assert_eq!(l128.page_size, 0x8000);
        assert!(l128.buf1_addr.is_some());

        // 3 KB: falls back to single 1 KB buffer
        let l3 = plan_ram_layout(0x2000_0000, 0x0C00, &h7).unwrap();
        assert_eq!(l3.page_size, 0x400);
        assert!(l3.buf1_addr.is_none());
    }

    #[test]
    fn build_mem_write_packets_respects_tar_and_packet_sizes() {
        // Starts 8 bytes before 1 KB TAR boundary -> splits TAR writes
        let words: Vec<u32> = (0..100).collect();
        for pkt_sz in [64usize, 256, 512] {
            let pkts = build_mem_write_packets(0x2000_03F8, &words, pkt_sz);
            assert!(pkts.len() >= 2);
            assert_eq!(pkts[0].1, ExpectedResp::TransferSingle);
            assert_eq!(pkts[1].1, ExpectedResp::TransferBlock { expected_words: 2 });
            let max_words = (pkt_sz - 6) / 4;
            let mut total_words = 0usize;
            for (pkt, exp) in &pkts {
                assert!(pkt.len() <= pkt_sz);
                if let ExpectedResp::TransferBlock { expected_words } = *exp {
                    assert!(expected_words as usize <= max_words);
                    total_words += expected_words as usize;
                }
            }
            assert_eq!(total_words, words.len());
        }
    }

    #[test]
    fn dap_pipeline_windows_and_error_drain() {
        for win in [1usize, 4, 8] {
            let mut pipe = DapPipeline::new(MockDapTransport::new(64, win));
            let pkts = build_mem_write_packets(0x2000_0000, &[0xAA55; 256], 64);
            for (pkt, exp) in pkts {
                pipe.enqueue_write_packet(&pkt, exp).unwrap();
                assert!(pipe.in_flight_len() <= win);
            }
            pipe.flush_pipeline().unwrap();
            assert_eq!(pipe.in_flight_len(), 0);
            assert!(pipe.transport.responses.is_empty());
        }

        // Mid-stream error must drain remaining queued responses
        let mut mock = MockDapTransport::new(64, 4);
        mock.fail_at_recv = Some(2);
        let mut pipe = DapPipeline::new(mock);
        let pkts = build_mem_write_packets(0x2000_0000, &[1u32; 256], 64);
        let mut saw_err = false;
        for (pkt, exp) in pkts {
            if pipe.enqueue_write_packet(&pkt, exp).is_err() {
                saw_err = true;
                break;
            }
        }
        assert!(saw_err);
        assert_eq!(pipe.in_flight_len(), 0);
        assert!(pipe.transport.responses.is_empty());
    }

    #[test]
    fn collect_sectors_and_build_flash_pages_work() {
        let flm = make_mock_flm("TEST", 0x400, vec![(0x4000, 0), (0x8000, 0x8000)]);
        let seg_a = vec![0x11u8; 0x500];
        let seg_b = vec![0x22u8; 0x200];
        let segs: Vec<(u32, &[u8])> = vec![
            (0x0800_0000, &seg_a),
            (0x0800_8100, &seg_b),
        ];
        let secs = collect_target_sectors(&flm, &segs);
        assert_eq!(secs, vec![0x0800_0000, 0x0800_8000]);

        let pages = build_flash_pages(&segs, 0x0800_0000, 0x400, 0xFF);
        assert_eq!(pages.len(), 3);
        assert_eq!(pages[0].0, 0x0800_0000);
        assert_eq!(pages[1].0, 0x0800_0400);
        assert_eq!(pages[1].1[0xFF], 0x11);
        assert_eq!(pages[1].1[0x100], 0xFF);
        assert_eq!(pages[2].0, 0x0800_8000);
        assert_eq!(pages[2].1[0xFF], 0xFF);
        assert_eq!(pages[2].1[0x100], 0x22);

        // Regression: non-power-of-two page_size must never align below flash_start
        let non_pow2 = build_flash_pages(&[(0x0800_0000, &[0xAA; 64])], 0x0800_0000, 0x3C00, 0xFF);
        assert_eq!(non_pow2.len(), 1);
        assert_eq!(non_pow2[0].0, 0x0800_0000);
    }

    #[test]
    fn fpb_comparator_encode_decode_v1_and_v2() {
        let v1_even = encode_fpb_comp(0, 0x0801_6450).unwrap();
        assert_eq!(decode_fpb_comp(0, v1_even), Some(0x0801_6450));
        let v1_half = encode_fpb_comp(0, 0x0801_6452).unwrap();
        assert_eq!(decode_fpb_comp(0, v1_half), Some(0x0801_6452));
        assert!(encode_fpb_comp(0, 0x0801_6451).is_err());
        assert!(encode_fpb_comp(0, 0x2000_0000).is_err());

        let v2_even = encode_fpb_comp(1, 0x0801_6450).unwrap();
        assert_eq!(decode_fpb_comp(1, v2_even), Some(0x0801_6450));
        let v2_half = encode_fpb_comp(1, 0x0801_6452).unwrap();
        assert_eq!(decode_fpb_comp(1, v2_half), Some(0x0801_6452));
        assert_eq!(decode_fpb_comp(1, 0), None);
    }

    #[test]
    fn read_mem_32_clears_sticky_error_so_subsequent_read_succeeds() {
        struct StickyErrTransport {
            tar: u32,
            sticky_err: bool,
            responses: VecDeque<McuResult<Vec<u8>>>,
        }
        impl DapTransport for StickyErrTransport {
            fn packet_size(&self) -> usize { 64 }
            fn packet_count(&self) -> usize { 1 }
            fn transport_name(&self) -> &'static str { "sticky-mock" }
            fn send_raw(&mut self, payload: &[u8]) -> McuResult<()> {
                let resp = match payload[0] {
                    CMD_TRANSFER => {
                        let req = payload[3];
                        let val = u32::from_le_bytes([payload[4], payload[5], payload[6], payload[7]]);
                        if req == REQ_DP_WRITE_ABORT && (val & 0x1E) != 0 {
                            self.sticky_err = false;
                            vec![CMD_TRANSFER, 1, 1]
                        } else if self.sticky_err {
                            vec![CMD_TRANSFER, 0, 4] // FAULT while STICKYERR latched
                        } else {
                            if req == REQ_AP_WRITE_TAR {
                                self.tar = val;
                            }
                            vec![CMD_TRANSFER, 1, 1]
                        }
                    }
                    CMD_TRANSFER_BLOCK => {
                        let cnt = u16::from_le_bytes([payload[2], payload[3]]) as usize;
                        if self.sticky_err || (0x3000_0000..0x3000_1000).contains(&self.tar) {
                            self.sticky_err = true;
                            vec![CMD_TRANSFER_BLOCK, 0, 0, 4] // FAULT + latch STICKYERR
                        } else {
                            let mut r = vec![CMD_TRANSFER_BLOCK, payload[2], payload[3], 1];
                            for i in 0..cnt {
                                let w = self.tar.wrapping_add((i * 4) as u32) ^ 0xA5A5_0000;
                                r.extend_from_slice(&w.to_le_bytes());
                            }
                            r
                        }
                    }
                    other => vec![other, 0],
                };
                self.responses.push_back(Ok(resp));
                Ok(())
            }
            fn recv_raw(&mut self, _timeout_ms: u32) -> McuResult<Vec<u8>> {
                self.responses
                    .pop_front()
                    .unwrap_or_else(|| Err(dap_err(FailureStage::BusRead, "empty sticky-mock queue")))
            }
            fn drain(&mut self) {
                self.responses.clear();
            }
        }

        let mut pipe = DapPipeline::new(StickyErrTransport {
            tar: 0,
            sticky_err: false,
            responses: VecDeque::new(),
        });
        let mut buf = [0u32; 1];
        assert!(read_mem_32_pipe(&mut pipe, 0x3000_0000, &mut buf).is_err());
        assert!(!pipe.transport.sticky_err, "STICKYERR must be cleared before returning Err");
        read_mem_32_pipe(&mut pipe, 0x2000_02CC, &mut buf).unwrap();
        assert_eq!(buf[0], 0x2000_02CC ^ 0xA5A5_0000);
    }
}
