use mcu_engine::{
    CoreRegisters, ErrorCode, FailureStage, FlashEraseResult, FlashOptions, FlashPlan, FlashRange,
    FlashResult, FlashTimings, McuError, McuResult, ProbeBackend, ProbeCapabilities, ProbeInfo,
    TraceConfig,
};
use mcu_symbols::elf::{extract_segments, sha256_hex};
use mcu_symbols::test_elf::{
    demo_text_image, DEMO_BUILD_ID_ADDR, DEMO_COOP_BUF_ADDR, DEMO_CTRL_STRUCT_ADDR,
    DEMO_LIVE_BASE, DEMO_RESET_ADDR, DEMO_RING_BUF_ADDR, DEMO_SCATTER_A_ADDR, DEMO_SCATTER_B_ADDR,
    DEMO_TEXT_BASE,
};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

// Cooperative buffer offsets (must match firmware/stm32h723_demo/src/live_protocol.h)
pub const COOP_OFF_VERSION: u64 = 0x00;
pub const COOP_OFF_LENGTH: u64 = 0x04;
pub const COOP_OFF_KP_STAGED: u64 = 0x08;
pub const COOP_OFF_KI_STAGED: u64 = 0x0C;
pub const COOP_OFF_CRC32: u64 = 0x10;
pub const COOP_OFF_COMMIT_SEQ: u64 = 0x14;
pub const COOP_OFF_ACK_SEQ: u64 = 0x18;
pub const COOP_OFF_STATUS: u64 = 0x1C;
pub const COOP_OFF_EFFECTIVE_TICK: u64 = 0x20;
pub const COOP_PROTOCOL_VERSION: u32 = 1;
pub const COOP_PAYLOAD_LENGTH: u32 = 8; // kp + ki
pub const COOP_STATUS_OK: u32 = 0;
pub const COOP_STATUS_BAD_CRC: u32 = 1;
pub const COOP_STATUS_OUT_OF_RANGE: u32 = 2;
pub const COOP_STATUS_BAD_VERSION: u32 = 3;

// Ring buffer offsets (must match firmware/stm32h723_demo/src/live_protocol.h)
pub const RING_OFF_SEQ: u64 = 0x00;
pub const RING_OFF_CAPACITY: u64 = 0x04;
pub const RING_OFF_WRITE_IDX: u64 = 0x08;
pub const RING_OFF_OVERFLOW: u64 = 0x0C;
pub const RING_OFF_ENTRIES: u64 = 0x10;
pub const RING_CAPACITY: u32 = 32;
pub const RING_ENTRY_BYTES: u64 = 16; // tick, feedback, output, kp_used

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SimFault {
    None,
    Timeout,
    Disconnect,
    CorruptRead,
    WriteResponseLost,
    UnexpectedHalt,
    WrongFirmwareId,
    CacheNotCoherent,
    UnsupportedLiveAttach,
    HwBreakpointFailed,
}

#[derive(Clone)]
pub struct SimControlHandle {
    state: Arc<Mutex<SimTargetState>>,
    fault: Arc<Mutex<SimFault>>,
    raw_writes: Arc<AtomicU64>,
    halt_calls: Arc<AtomicU64>,
    stop_ticker: Arc<AtomicBool>,
}

struct SimTargetState {
    mem: BTreeMap<u64, u32>,
    build_id: [u8; 16],
    connected: bool,
    halted: bool,
    tick: u32,
    kp_used: f32,
    ki_used: f32,
    feedback: f32,
    output: f32,
    setpoint: f32,
    ring_seq: u32,
    ring_write_idx: u32,
    last_ack_seq: u32,
    regs: CoreRegisters,
    breakpoints: BTreeSet<u64>,
    watchpoints: Vec<(u64, u32, mcu_engine::WatchpointAccess, Option<u32>)>,
    dfsr: u32,
}

impl SimTargetState {
    fn new(build_id: [u8; 16]) -> Self {
        let mut s = Self {
            mem: BTreeMap::new(),
            build_id,
            connected: false,
            halted: false,
            tick: 1,
            kp_used: 0.20,
            ki_used: 0.05,
            feedback: 0.0,
            output: 0.0,
            setpoint: 100.0,
            ring_seq: 0,
            ring_write_idx: 0,
            last_ack_seq: 0,
            regs: CoreRegisters {
                r: [0, 0, 0, 0, 0, 0, 0, 0x2001_FFF0, 0, 0, 0, 0, 0],
                sp: 0x2001_FFF0,
                lr: 0x0800_0185,
                pc: 0x0800_0200,
                xpsr: 0x0100_0000,
            },
            breakpoints: BTreeSet::new(),
            watchpoints: Vec::new(),
            dfsr: 0,
        };
        // Load shared Thumb-2 Flash image at DEMO_TEXT_BASE (0x0800_0000)
        let text_img = demo_text_image();
        for (i, chunk) in text_img.chunks(4).enumerate() {
            let mut b = [0u8; 4];
            b[..chunk.len()].copy_from_slice(chunk);
            s.write_u32_raw(DEMO_TEXT_BASE + (i as u64) * 4, u32::from_le_bytes(b));
        }

        // Populate realistic SRAM stack frames matching build_demo_elf CFI & locals
        // control_step frame: sp=0x2001_FFF0, cfa=0x2002_0000
        s.write_u32_raw(0x2001_FFF0, 12.5_f32.to_bits()); // control_step::err_val
        s.write_u32_raw(0x2001_FFF4, 42); // control_step::iter_cnt
        s.write_u32_raw(0x2001_FFF8, 0x2002_0000); // saved r7
        s.write_u32_raw(0x2001_FFFC, 0x0800_0185); // saved lr -> main return site
        // main frame: sp=0x2002_0000, cfa=0x2002_0010
        s.write_u32_raw(0x2002_0000, 1); // main::loop_mode
        s.write_u32_raw(0x2002_0004, 0); // main::status
        s.write_u32_raw(0x2002_0008, 0x2002_0010); // saved r7
        s.write_u32_raw(0x2002_000C, 0x0800_0105); // saved lr -> Reset_Handler return site
        s.write_u32_raw(0x2002_0010, 0);
        s.write_u32_raw(0x2002_0014, 0);

        s.write_build_id(build_id);
        s.write_u32_raw(DEMO_LIVE_BASE, s.tick);
        s.write_u32_raw(DEMO_LIVE_BASE + 4, s.feedback.to_bits());
        s.write_u32_raw(DEMO_LIVE_BASE + 8, s.output.to_bits());
        s.write_u32_raw(DEMO_LIVE_BASE + 12, 0.20_f32.to_bits()); // kp_shadow
        s.write_u32_raw(DEMO_LIVE_BASE + 16, 0.20_f32.to_bits()); // kp_used
        s.write_u32_raw(DEMO_LIVE_BASE + 20, 0.05_f32.to_bits()); // ki_shadow
        s.write_u32_raw(DEMO_LIVE_BASE + 24, 100.0_f32.to_bits()); // setpoint
        s.write_u32_raw(DEMO_LIVE_BASE + 28, 0); // err_code

        // ctrl struct
        s.write_u32_raw(DEMO_CTRL_STRUCT_ADDR, 0.20_f32.to_bits());
        s.write_u32_raw(DEMO_CTRL_STRUCT_ADDR + 4, 0.05_f32.to_bits());
        s.write_u32_raw(DEMO_CTRL_STRUCT_ADDR + 8, 0);

        // coop buffer init
        s.write_u32_raw(DEMO_COOP_BUF_ADDR + COOP_OFF_VERSION, COOP_PROTOCOL_VERSION);
        s.write_u32_raw(DEMO_COOP_BUF_ADDR + COOP_OFF_LENGTH, COOP_PAYLOAD_LENGTH);
        s.write_u32_raw(DEMO_COOP_BUF_ADDR + COOP_OFF_KP_STAGED, 0.20_f32.to_bits());
        s.write_u32_raw(DEMO_COOP_BUF_ADDR + COOP_OFF_KI_STAGED, 0.05_f32.to_bits());
        s.write_u32_raw(DEMO_COOP_BUF_ADDR + COOP_OFF_CRC32, 0);
        s.write_u32_raw(DEMO_COOP_BUF_ADDR + COOP_OFF_COMMIT_SEQ, 0);
        s.write_u32_raw(DEMO_COOP_BUF_ADDR + COOP_OFF_ACK_SEQ, 0);
        s.write_u32_raw(DEMO_COOP_BUF_ADDR + COOP_OFF_STATUS, COOP_STATUS_OK);
        s.write_u32_raw(DEMO_COOP_BUF_ADDR + COOP_OFF_EFFECTIVE_TICK, 0);

        // ring buffer header
        s.write_u32_raw(DEMO_RING_BUF_ADDR + RING_OFF_SEQ, 0);
        s.write_u32_raw(DEMO_RING_BUF_ADDR + RING_OFF_CAPACITY, RING_CAPACITY);
        s.write_u32_raw(DEMO_RING_BUF_ADDR + RING_OFF_WRITE_IDX, 0);
        s.write_u32_raw(DEMO_RING_BUF_ADDR + RING_OFF_OVERFLOW, 0);

        // scattered RAM vars
        s.write_u32_raw(DEMO_SCATTER_A_ADDR, 10);
        s.write_u32_raw(DEMO_SCATTER_B_ADDR, 20);
        s
    }

    fn write_build_id(&mut self, id: [u8; 16]) {
        self.build_id = id;
        for i in 0..4 {
            let word = u32::from_le_bytes([id[i * 4], id[i * 4 + 1], id[i * 4 + 2], id[i * 4 + 3]]);
            self.mem.insert(DEMO_BUILD_ID_ADDR + (i as u64) * 4, word);
        }
    }

    fn read_u32_raw(&self, addr: u64) -> u32 {
        *self.mem.get(&(addr & !3)).unwrap_or(&0)
    }

    fn write_u32_raw(&mut self, addr: u64, val: u32) {
        self.mem.insert(addr & !3, val);
    }

    fn read_u16_raw(&self, addr: u64) -> u16 {
        let word = self.read_u32_raw(addr & !3);
        if (addr & 2) != 0 {
            (word >> 16) as u16
        } else {
            (word & 0xFFFF) as u16
        }
    }

    /// Executes one Thumb / Thumb-2 instruction from simulated Flash memory.
    /// Returns `true` if `pc` stayed on the same instruction (e.g., `B .`).
        fn matches_watchpoint(&self, addr: u64, size: u32, is_write: bool) -> bool {
        let end = addr.saturating_add(size.max(1) as u64);
        let written_val = self.read_u32_raw(addr);
        self.watchpoints.iter().any(|&(wp_addr, wp_size, access, match_val)| {
            let wp_end = wp_addr.saturating_add(wp_size.max(1) as u64);
            let overlaps = addr < wp_end && wp_addr < end;
            let access_ok = match access {
                mcu_engine::WatchpointAccess::Read => !is_write,
                mcu_engine::WatchpointAccess::Write => is_write,
                mcu_engine::WatchpointAccess::ReadWrite => true,
            };
            let value_ok = match match_val {
                Some(target) => {
                    let mask = match wp_size {
                        1 => 0xFFu32,
                        2 => 0xFFFFu32,
                        _ => u32::MAX,
                    };
                    (written_val & mask) == (target & mask)
                }
                None => true,
            };
            overlaps && access_ok && value_ok
        })
    }

    fn exec_one_thumb_instr(&mut self) -> bool {
        let pc = (self.regs.pc as u64) & !1;
        let h1 = self.read_u16_raw(pc);
        let is_32 = matches!(h1 & 0xF800, 0xE800 | 0xF000 | 0xF800);

        if is_32 {
            let h2 = self.read_u16_raw(pc + 2);
            // BL target (25-bit PC-relative)
            if (h1 & 0xF800) == 0xF000 && (h2 & 0xD000) == 0xD000 {
                let s = ((h1 >> 10) & 1) as u32;
                let imm10 = (h1 & 0x03FF) as u32;
                let j1 = ((h2 >> 13) & 1) as u32;
                let j2 = ((h2 >> 11) & 1) as u32;
                let imm11 = (h2 & 0x07FF) as u32;
                let i1 = !(j1 ^ s) & 1;
                let i2 = !(j2 ^ s) & 1;
                let raw_imm = (s << 24) | (i1 << 23) | (i2 << 22) | (imm10 << 12) | (imm11 << 1);
                let offset = ((raw_imm as i64) << 39) >> 39;
                let target = ((pc as i64) + 4 + offset) as u64 & !1;
                self.regs.lr = ((pc + 4) | 1) as u32;
                self.regs.pc = target as u32;
                return false;
            }
            // NOP.W or other 32-bit instruction
            self.regs.pc = (pc + 4) as u32;
            return false;
        }

        // 16-bit Thumb instructions
        if h1 == 0xE7FE {
            // B .
            return true;
        }
        if h1 == 0xB580 {
            // PUSH {r7, lr}
            let sp = self.regs.sp.wrapping_sub(8);
            self.regs.sp = sp;
            self.write_u32_raw(sp as u64, self.regs.r[7]);
            self.write_u32_raw((sp + 4) as u64, self.regs.lr);
            self.regs.pc = (pc + 2) as u32;
        } else if h1 == 0xBD80 {
            // POP {r7, pc}
            let sp = self.regs.sp;
            self.regs.r[7] = self.read_u32_raw(sp as u64);
            let next_pc = self.read_u32_raw((sp + 4) as u64) & !1;
            self.regs.sp = sp.wrapping_add(8);
            self.regs.pc = next_pc;
        } else if (h1 & 0xFF80) == 0xB080 {
            // SUB sp, #imm7*4
            let imm = ((h1 & 0x7F) as u32) * 4;
            self.regs.sp = self.regs.sp.wrapping_sub(imm);
            self.regs.pc = (pc + 2) as u32;
        } else if (h1 & 0xFF80) == 0xB000 {
            // ADD sp, #imm7*4
            let imm = ((h1 & 0x7F) as u32) * 4;
            self.regs.sp = self.regs.sp.wrapping_add(imm);
            self.regs.pc = (pc + 2) as u32;
        } else if (h1 & 0xFF00) == 0xAF00 {
            // ADD r7, sp, #imm8*4
            let imm = ((h1 & 0xFF) as u32) * 4;
            self.regs.r[7] = self.regs.sp.wrapping_add(imm);
            self.regs.pc = (pc + 2) as u32;
        } else if (h1 & 0xFF00) == 0x2000 {
            // MOVS r0, #imm8
            self.regs.r[0] = (h1 & 0xFF) as u32;
            self.regs.pc = (pc + 2) as u32;
        } else if h1 == 0x6038 {
            // STR r0, [r7, #0]
            let target_addr = self.regs.r[7] as u64;
            self.write_u32_raw(target_addr, self.regs.r[0]);
            if self.matches_watchpoint(target_addr, 4, true) {
                self.dfsr |= crate::dwt::DFSR_DWTTRAP;
                self.halted = true;
                self.regs.pc = (pc + 2) as u32;
                return true;
            }
            self.regs.pc = (pc + 2) as u32;
        } else if h1 == 0x4770 {
            // BX lr
            self.regs.pc = self.regs.lr & !1;
        } else {
            // NOP or other 16-bit instruction
            self.regs.pc = (pc + 2) as u32;
        }
        false
    }

    fn step_control_cycle(&mut self, cache_not_coherent: bool) {
        if self.halted {
            return;
        }
        self.tick = self.tick.wrapping_add(1);

        // Check P1 cooperative commit first
        let commit_seq = self.read_u32_raw(DEMO_COOP_BUF_ADDR + COOP_OFF_COMMIT_SEQ);
        if commit_seq != self.last_ack_seq {
            let version = self.read_u32_raw(DEMO_COOP_BUF_ADDR + COOP_OFF_VERSION);
            let length = self.read_u32_raw(DEMO_COOP_BUF_ADDR + COOP_OFF_LENGTH);
            let kp_bits = self.read_u32_raw(DEMO_COOP_BUF_ADDR + COOP_OFF_KP_STAGED);
            let ki_bits = self.read_u32_raw(DEMO_COOP_BUF_ADDR + COOP_OFF_KI_STAGED);
            let crc_given = self.read_u32_raw(DEMO_COOP_BUF_ADDR + COOP_OFF_CRC32);
            let mut payload = [0u8; 8];
            payload[..4].copy_from_slice(&kp_bits.to_le_bytes());
            payload[4..8].copy_from_slice(&ki_bits.to_le_bytes());
            let crc_calc = crc32fast::hash(&payload);
            let kp = f32::from_bits(kp_bits);
            let ki = f32::from_bits(ki_bits);

            if version != COOP_PROTOCOL_VERSION || length != COOP_PAYLOAD_LENGTH {
                self.write_u32_raw(DEMO_COOP_BUF_ADDR + COOP_OFF_STATUS, COOP_STATUS_BAD_VERSION);
            } else if crc_calc != crc_given {
                self.write_u32_raw(DEMO_COOP_BUF_ADDR + COOP_OFF_STATUS, COOP_STATUS_BAD_CRC);
            } else if !kp.is_finite() || !ki.is_finite() || !(0.0..=2.0).contains(&kp) || !(0.0..=2.0).contains(&ki) {
                self.write_u32_raw(DEMO_COOP_BUF_ADDR + COOP_OFF_STATUS, COOP_STATUS_OUT_OF_RANGE);
            } else {
                self.kp_used = kp;
                self.ki_used = ki;
                self.write_u32_raw(DEMO_LIVE_BASE + 12, kp.to_bits());
                self.write_u32_raw(DEMO_LIVE_BASE + 16, kp.to_bits());
                self.write_u32_raw(DEMO_LIVE_BASE + 20, ki.to_bits());
                self.write_u32_raw(DEMO_COOP_BUF_ADDR + COOP_OFF_STATUS, COOP_STATUS_OK);
                self.write_u32_raw(DEMO_COOP_BUF_ADDR + COOP_OFF_EFFECTIVE_TICK, self.tick);
            }
            self.last_ack_seq = commit_seq;
            self.write_u32_raw(DEMO_COOP_BUF_ADDR + COOP_OFF_ACK_SEQ, commit_seq);
        } else if !cache_not_coherent {
            // Direct RAM mode: firmware adopts kp_shadow when cache coherent
            let shadow = f32::from_bits(self.read_u32_raw(DEMO_LIVE_BASE + 12));
            if shadow.is_finite() {
                self.kp_used = shadow;
            }
            self.write_u32_raw(DEMO_LIVE_BASE + 16, self.kp_used.to_bits());
        }

        // Simulate 1 kHz speed loop
        let err = self.setpoint - self.feedback;
        self.output = (self.kp_used * err).clamp(-100.0, 100.0);
        self.feedback += 0.05 * (self.output - 0.1 * self.feedback);

        self.write_u32_raw(DEMO_LIVE_BASE, self.tick);
        self.write_u32_raw(DEMO_LIVE_BASE + 4, self.feedback.to_bits());
        self.write_u32_raw(DEMO_LIVE_BASE + 8, self.output.to_bits());
        self.write_u32_raw(DEMO_SCATTER_A_ADDR, self.tick);
        self.write_u32_raw(DEMO_SCATTER_B_ADDR, self.tick.wrapping_mul(3));

        // Write ring buffer entry with sequence bump before/after
        self.ring_seq = self.ring_seq.wrapping_add(1);
        let idx = self.ring_write_idx % RING_CAPACITY;
        let entry_addr = DEMO_RING_BUF_ADDR + RING_OFF_ENTRIES + (idx as u64) * RING_ENTRY_BYTES;
        self.write_u32_raw(DEMO_RING_BUF_ADDR + RING_OFF_SEQ, self.ring_seq);
        self.write_u32_raw(entry_addr, self.tick);
        self.write_u32_raw(entry_addr + 4, self.feedback.to_bits());
        self.write_u32_raw(entry_addr + 8, self.output.to_bits());
        self.write_u32_raw(entry_addr + 12, self.kp_used.to_bits());
        self.ring_write_idx = self.ring_write_idx.wrapping_add(1);
        self.write_u32_raw(DEMO_RING_BUF_ADDR + RING_OFF_WRITE_IDX, self.ring_write_idx);
    }
}

impl SimControlHandle {
    pub fn set_fault(&self, fault: SimFault) {
        *self.fault.lock().unwrap() = fault;
        if fault == SimFault::UnexpectedHalt {
            self.state.lock().unwrap().halted = true;
        } else if fault == SimFault::None {
            self.state.lock().unwrap().halted = false;
        }
    }

    pub fn clear_fault(&self) {
        self.set_fault(SimFault::None);
    }

    pub fn step_cycles(&self, count: usize) {
        let cache_bad = *self.fault.lock().unwrap() == SimFault::CacheNotCoherent;
        let mut s = self.state.lock().unwrap();
        for _ in 0..count {
            s.step_control_cycle(cache_bad);
        }
    }

    pub fn read_kp_used(&self) -> f32 {
        self.state.lock().unwrap().kp_used
    }

    pub fn raw_write_count(&self) -> u64 {
        self.raw_writes.load(Ordering::SeqCst)
    }

    pub fn halt_call_count(&self) -> u64 {
        self.halt_calls.load(Ordering::SeqCst)
    }

    pub fn stop_ticker(&self) {
        self.stop_ticker.store(true, Ordering::SeqCst);
    }
}

pub struct SimProbeBackend {
    info: ProbeInfo,
    state: Arc<Mutex<SimTargetState>>,
    fault: Arc<Mutex<SimFault>>,
    raw_writes: Arc<AtomicU64>,
    halt_calls: Arc<AtomicU64>,
    stop_ticker: Arc<AtomicBool>,
    trace_config: Option<TraceConfig>,
    trace_seq: u64,
}

impl SimProbeBackend {
    pub fn new(serial: impl Into<String>, build_id: [u8; 16], start_ticker: bool) -> (Self, SimControlHandle) {
        let state = Arc::new(Mutex::new(SimTargetState::new(build_id)));
        let fault = Arc::new(Mutex::new(SimFault::None));
        let raw_writes = Arc::new(AtomicU64::new(0));
        let halt_calls = Arc::new(AtomicU64::new(0));
        let stop_ticker = Arc::new(AtomicBool::new(false));

        if start_ticker {
            let st = Arc::clone(&state);
            let fl = Arc::clone(&fault);
            let stop = Arc::clone(&stop_ticker);
            std::thread::Builder::new()
                .name("sim-1khz-loop".into())
                .spawn(move || {
                    while !stop.load(Ordering::SeqCst) {
                        let cache_bad = *fl.lock().unwrap() == SimFault::CacheNotCoherent;
                        st.lock().unwrap().step_control_cycle(cache_bad);
                        std::thread::sleep(Duration::from_millis(1));
                    }
                })
                .ok();
        }

        let handle = SimControlHandle {
            state: Arc::clone(&state),
            fault: Arc::clone(&fault),
            raw_writes: Arc::clone(&raw_writes),
            halt_calls: Arc::clone(&halt_calls),
            stop_ticker: Arc::clone(&stop_ticker),
        };

        let backend = Self {
            info: ProbeInfo {
                serial: serial.into(),
                identifier: "Simulated STM32H723VGT6 CMSIS-DAP".into(),
                vendor_id: 0x0000,
                product_id: 0x0001,
                probe_type: "Simulated".into(),
                is_simulated: true,
            },
            state,
            fault,
            raw_writes,
            halt_calls,
            stop_ticker,
            trace_config: None,
            trace_seq: 0,
        };
        (backend, handle)
    }

    fn check_comm_fault(&self, stage: FailureStage) -> McuResult<()> {
        match *self.fault.lock().unwrap() {
            SimFault::Disconnect => Err(McuError::new(
                ErrorCode::ProbeDisconnected,
                stage,
                "Simulated probe disconnect.",
                true,
                "Reconnect probe and verify session state.",
            )),
            SimFault::Timeout => Err(McuError::new(
                ErrorCode::StaleSample,
                stage,
                "Simulated SWD read/write timeout.",
                true,
                "Retry read or check SWD clock/wiring.",
            )),
            SimFault::UnexpectedHalt => Err(McuError::new(
                ErrorCode::HaltDetected,
                stage,
                "Target core halted unexpectedly.",
                false,
                "Inspect halt reason; never auto-resume.",
            )),
            _ => Ok(()),
        }
    }
}

impl Drop for SimProbeBackend {
    fn drop(&mut self) {
        self.stop_ticker.store(true, Ordering::SeqCst);
    }
}

impl ProbeBackend for SimProbeBackend {
    fn probe_info(&self) -> ProbeInfo {
        self.info.clone()
    }

    fn capabilities(&self) -> ProbeCapabilities {
        let unsupported = *self.fault.lock().unwrap() == SimFault::UnsupportedLiveAttach;
        ProbeCapabilities {
            live_attach_running: !unsupported,
            post_flash_continuous_watch: true,
            supports_32bit_ram_write: true,
        }
    }

    fn connect_live_no_halt(&mut self, _chip: &str) -> McuResult<()> {
        let f = *self.fault.lock().unwrap();
        if f == SimFault::UnsupportedLiveAttach {
            return Err(McuError::new(
                ErrorCode::UnsupportedLiveAttach,
                FailureStage::ProbeConnect,
                "Target/probe does not support non-intrusive live attach.",
                false,
                "Use post-flash continuous watch only after controlled flashing.",
            ));
        }
        self.check_comm_fault(FailureStage::ProbeConnect)?;
        let mut s = self.state.lock().unwrap();
        if s.halted {
            return Err(McuError::new(
                ErrorCode::HaltDetected,
                FailureStage::ProbeConnect,
                "Core is already halted on live attach; refusing to auto-resume.",
                false,
                "Inspect target halt state manually.",
            ));
        }
        s.connected = true;
        Ok(())
    }

    fn connect_halted(&mut self, _chip: &str, reset_on_connect: bool) -> McuResult<()> {
        self.check_comm_fault(FailureStage::ProbeConnect)?;
        {
            let mut s = self.state.lock().unwrap();
            s.connected = true;
            if !reset_on_connect && !s.halted {
                s.halted = true;
                self.halt_calls.fetch_add(1, Ordering::SeqCst);
            }
        }
        if reset_on_connect {
            let _ = self.reset_and_halt()?;
        }
        Ok(())
    }

    fn connect_for_flash(&mut self, _chip: &str) -> McuResult<()> {
        self.check_comm_fault(FailureStage::FlashApply)?;
        self.state.lock().unwrap().connected = true;
        Ok(())
    }

    fn disconnect(&mut self) -> McuResult<()> {
        self.state.lock().unwrap().connected = false;
        Ok(())
    }

    fn is_core_halted(&mut self) -> McuResult<bool> {
        match *self.fault.lock().unwrap() {
            SimFault::Disconnect => {
                return Err(McuError::new(
                    ErrorCode::ProbeDisconnected,
                    FailureStage::BusRead,
                    "Simulated probe disconnect.",
                    true,
                    "Reconnect probe and verify session state.",
                ));
            }
            SimFault::Timeout => {
                return Err(McuError::new(
                    ErrorCode::StaleSample,
                    FailureStage::BusRead,
                    "Simulated SWD read/write timeout.",
                    true,
                    "Retry read or check SWD clock/wiring.",
                ));
            }
            _ => {}
        }
        let s = self.state.lock().unwrap();
        if !s.connected {
            return Err(McuError::new(
                ErrorCode::ProbeDisconnected,
                FailureStage::BusRead,
                "Probe not connected.",
                true,
                "Connect probe first.",
            ));
        }
        Ok(s.halted)
    }

    fn read_memory_u32(&mut self, addr: u64) -> McuResult<u32> {
        self.check_comm_fault(FailureStage::BusRead)?;
        let f = *self.fault.lock().unwrap();
        let s = self.state.lock().unwrap();
        if !s.connected {
            return Err(McuError::new(
                ErrorCode::ProbeDisconnected,
                FailureStage::BusRead,
                "Probe not connected.",
                true,
                "Connect probe first.",
            ));
        }
        let mut val = s.read_u32_raw(addr);
        if f == SimFault::CorruptRead {
            val ^= 0xDEAD_BEEF;
        } else if f == SimFault::WrongFirmwareId
            && (DEMO_BUILD_ID_ADDR..DEMO_BUILD_ID_ADDR + 16).contains(&addr)
        {
            val ^= 0xFF00_FF00;
        }
        Ok(val)
    }

    fn read_memory_bytes(&mut self, addr: u64, len: usize) -> McuResult<Vec<u8>> {
        self.check_comm_fault(FailureStage::BusRead)?;
        let f = *self.fault.lock().unwrap();
        let s = self.state.lock().unwrap();
        if !s.connected {
            return Err(McuError::new(
                ErrorCode::ProbeDisconnected,
                FailureStage::BusRead,
                "Probe not connected.",
                true,
                "Connect probe first.",
            ));
        }
        let mut out = Vec::with_capacity(len);
        let mut cur = addr;
        while out.len() < len {
            let word_addr = cur & !3;
            let mut word = s.read_u32_raw(word_addr);
            if f == SimFault::CorruptRead {
                word ^= 0xDEAD_BEEF;
            } else if f == SimFault::WrongFirmwareId
                && (DEMO_BUILD_ID_ADDR..DEMO_BUILD_ID_ADDR + 16).contains(&word_addr)
            {
                word ^= 0xFF00_FF00;
            }
            let bytes = word.to_le_bytes();
            let offset = (cur - word_addr) as usize;
            let take = (4 - offset).min(len - out.len());
            out.extend_from_slice(&bytes[offset..offset + take]);
            cur += take as u64;
        }
        Ok(out)
    }

    fn write_memory_u32(&mut self, addr: u64, value: u32) -> McuResult<()> {
        if addr % 4 != 0 {
            return Err(McuError::new(
                ErrorCode::UnalignedWrite,
                FailureStage::BusWrite,
                format!("Unaligned 32-bit write address 0x{addr:08x}"),
                false,
                "Align write address to 4-byte boundary.",
            ));
        }
        self.check_comm_fault(FailureStage::BusWrite)?;
        let f = *self.fault.lock().unwrap();
        let mut s = self.state.lock().unwrap();
        if !s.connected {
            return Err(McuError::new(
                ErrorCode::ProbeDisconnected,
                FailureStage::BusWrite,
                "Probe not connected.",
                true,
                "Connect probe first.",
            ));
        }
        // Perform bus write and increment raw counter
        s.write_u32_raw(addr, value);
        self.raw_writes.fetch_add(1, Ordering::SeqCst);

        if f == SimFault::WriteResponseLost {
            s.connected = false;
            return Err(McuError::new(
                ErrorCode::WriteUnknown,
                FailureStage::BusWrite,
                "Connection lost after write issued; outcome is unknown.",
                false,
                "Reconnect and read back target state before issuing any new write.",
            ));
        }
        Ok(())
    }

    fn flush(&mut self) -> McuResult<()> {
        self.check_comm_fault(FailureStage::BusWrite)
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
            McuError::new(
                ErrorCode::InvalidInput,
                FailureStage::FlashPlan,
                format!("Failed to parse ELF for flash plan: {e}"),
                false,
                "Provide a valid ELF file.",
            )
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
                ranges.push(FlashRange {
                    name: seg.name,
                    start: seg.vaddr,
                    end: seg.vaddr.saturating_add(seg.size),
                });
                total += seg.size;
            }
        }
        Ok(FlashPlan {
            probe_serial: self.info.serial.clone(),
            chip: chip.to_string(),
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
        let t0 = std::time::Instant::now();
        let plan = self.plan_flash_with_options(elf_path, chip, options)?;
        let dbgconf_report = if let Some(ref dc_path) = options.dbgconf_path {
            struct SimBus(Arc<Mutex<SimTargetState>>);
            impl crate::dbgconf::DbgConfBus for SimBus {
                fn read_u32(&mut self, addr: u64) -> McuResult<u32> {
                    Ok(self.0.lock().unwrap().read_u32_raw(addr))
                }
                fn write_u32(&mut self, addr: u64, val: u32) -> McuResult<()> {
                    self.0.lock().unwrap().write_u32_raw(addr, val);
                    Ok(())
                }
            }
            Some(crate::dbgconf::execute_dbgconf(
                Path::new(dc_path),
                chip,
                options.dbgconf_stop_on_error,
                false,
                &mut SimBus(self.state.clone()),
            )?)
        } else {
            None
        };
        let bytes = std::fs::read(elf_path).map_err(|e| McuError::io(FailureStage::FlashApply, e))?;
        let obj = object::File::parse(&*bytes).map_err(|e| {
            McuError::new(
                ErrorCode::InvalidInput,
                FailureStage::FlashApply,
                format!("Failed to parse ELF for flash: {e}"),
                false,
                "Provide a valid ELF file.",
            )
        })?;
        let id = mcu_symbols::elf::extract_board_identity(&obj);
        let mut s = self.state.lock().unwrap();
        if let Some(bi) = id {
            if bi.expected_bytes.len() >= 16 {
                let mut arr = [0u8; 16];
                arr.copy_from_slice(&bi.expected_bytes[..16]);
                s.write_build_id(arr);
            }
        }
        if options.reset_and_run {
            s.tick = 1;
            s.halted = false;
        }
        let duration_ms = t0.elapsed().as_millis() as u64;
        let kb_per_sec = (plan.total_bytes as f64 / 1024.0) / (duration_ms.max(1) as f64 / 1000.0);
        Ok(FlashResult {
            verified: options.verify,
            reset_issued: options.reset_and_run,
            bytes_written: plan.total_bytes,
            duration_ms,
            flm_algorithm: plan.flm_algorithm,
            dbgconf_report,
            timings: Some(FlashTimings {
                connect_ms: 0,
                dbgconf_ms: 0,
                erase_ms: 0,
                program_ms: duration_ms,
                verify_ms: 0,
                reset_ms: 0,
                actual_speed_khz: options.speed_khz.or(Some(5000)),
                kb_per_sec,
            }),
            backend: Some("sim".into()),
            log: None,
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
        self.trace_config = Some(config.clone());
        Ok(())
    }

    fn stop_trace(&mut self) -> McuResult<()> {
        self.trace_config = None;
        Ok(())
    }

    fn read_trace_bytes(&mut self) -> McuResult<Vec<u8>> {
        let Some(cfg) = self.trace_config.clone() else {
            return Ok(Vec::new());
        };
        let (tick, kp, out, pc) = {
            let s = self.state.lock().unwrap();
            (s.tick, s.kp_used, s.output, s.regs.pc)
        };
        self.trace_seq = self.trace_seq.wrapping_add(1);
        let mut bytes = Vec::new();
        if (cfg.itm_enable_mask & 1) != 0 {
            let line = format!("tick={tick} kp={kp:.3} out={out:.2} seq={}\n", self.trace_seq);
            bytes.extend_from_slice(&crate::trace::encode_itm_port_text(0, &line));
        }
        if cfg.pc_sampling_enable {
            bytes.extend_from_slice(&crate::trace::encode_dwt_pc_sample(
                pc.wrapping_add((self.trace_seq as u32 & 0xF) * 4),
            ));
        }
        if cfg.timestamps_enable {
            bytes.push(0x20); // local timestamp delta=2
        }
        Ok(bytes)
    }

    fn erase_flash(&mut self, chip: &str) -> McuResult<FlashEraseResult> {
        let t0 = std::time::Instant::now();
        self.check_comm_fault(FailureStage::FlashApply)?;
        let mut s = self.state.lock().unwrap();
        s.write_build_id([0u8; 16]);
        s.tick = 0;
        Ok(FlashEraseResult {
            probe_serial: self.info.serial.clone(),
            chip: chip.into(),
            erased_all: true,
            duration_ms: t0.elapsed().as_millis() as u64,
        })
    }

    fn reset_and_run(&mut self) -> McuResult<()> {
        let mut s = self.state.lock().unwrap();
        s.tick = 1;
        s.halted = false;
        s.regs = CoreRegisters {
            r: [0; 13],
            sp: 0x2002_0010,
            lr: 0xFFFF_FFFF,
            pc: DEMO_RESET_ADDR as u32,
            xpsr: 0x0100_0000,
        };
        Ok(())
    }

    fn reset_and_halt(&mut self) -> McuResult<CoreRegisters> {
        self.halt_calls.fetch_add(1, Ordering::SeqCst);
        let mut s = self.state.lock().unwrap();
        s.tick = 1;
        s.halted = true;
        s.regs = CoreRegisters {
            r: [0; 13],
            sp: 0x2002_0010,
            lr: 0xFFFF_FFFF,
            pc: DEMO_RESET_ADDR as u32,
            xpsr: 0x0100_0000,
        };
        Ok(s.regs.clone())
    }

    fn raw_write_count(&self) -> u64 {
        self.raw_writes.load(Ordering::SeqCst)
    }

    fn halt_call_count(&self) -> u64 {
        self.halt_calls.load(Ordering::SeqCst)
    }

    fn halt_core(&mut self) -> McuResult<CoreRegisters> {
        self.halt_calls.fetch_add(1, Ordering::SeqCst);
        let mut s = self.state.lock().unwrap();
        s.halted = true;
        s.regs.r[0] = s.tick;
        s.regs.r[1] = s.kp_used.to_bits();
        Ok(s.regs.clone())
    }

    fn continue_core(&mut self) -> McuResult<()> {
        let mut s = self.state.lock().unwrap();
        s.halted = false;
        let cache_nc = *self.fault.lock().unwrap() == SimFault::CacheNotCoherent;
        let has_wps = !s.watchpoints.is_empty();
        if has_wps {
            let has_val_match = s.watchpoints.iter().any(|w| w.3.is_some());
            let max_cycles = if has_val_match { 64 } else { 1 };
            let touched_addrs = [
                (DEMO_LIVE_BASE, 4u32),
                (DEMO_LIVE_BASE + 4, 4),
                (DEMO_LIVE_BASE + 8, 4),
                (DEMO_LIVE_BASE + 12, 4),
                (DEMO_LIVE_BASE + 16, 4),
                (DEMO_LIVE_BASE + 20, 4),
            ];
            for _ in 0..max_cycles {
                s.step_control_cycle(cache_nc);
                if touched_addrs
                    .iter()
                    .any(|&(a, sz)| s.matches_watchpoint(a, sz, true))
                {
                    s.dfsr |= crate::dwt::DFSR_DWTTRAP;
                    s.halted = true;
                    return Ok(());
                }
            }
        }
        for _ in 0..256 {
            let stuck = s.exec_one_thumb_instr();
            if s.halted && (s.dfsr & crate::dwt::DFSR_DWTTRAP) != 0 {
                return Ok(());
            }
            let cur_pc = (s.regs.pc as u64) & !1;
            if s.breakpoints.contains(&cur_pc) {
                s.halted = true;
                return Ok(());
            }
            if stuck || cur_pc == 0 {
                break;
            }
        }
        s.halted = false;
        Ok(())
    }

    fn step_core(&mut self) -> McuResult<CoreRegisters> {
        let mut s = self.state.lock().unwrap();
        if !s.halted {
            self.halt_calls.fetch_add(1, Ordering::SeqCst);
            s.halted = true;
        }
        let _ = s.exec_one_thumb_instr();
        Ok(s.regs.clone())
    }

    fn set_hw_breakpoint(&mut self, addr: u64) -> McuResult<()> {
        if *self.fault.lock().unwrap() == SimFault::HwBreakpointFailed {
            return Err(McuError::new(
                ErrorCode::ProbeDisconnected,
                FailureStage::ProbeConnect,
                "Simulated hardware breakpoint restore failure.",
                true,
                "Clear unused breakpoints or re-sync breakpoints.",
            ));
        }
        let mut s = self.state.lock().unwrap();
        let aligned = addr & !1;
        if !s.breakpoints.contains(&aligned) && s.breakpoints.len() >= 6 {
            return Err(McuError::new(
                ErrorCode::InvalidInput,
                FailureStage::ProbeConnect,
                "Hardware breakpoint limit reached (max 6 for Cortex-M FPB).",
                false,
                "Clear an existing breakpoint before adding another.",
            ));
        }
        s.breakpoints.insert(aligned);
        Ok(())
    }

    fn clear_hw_breakpoint(&mut self, addr: u64) -> McuResult<()> {
        let mut s = self.state.lock().unwrap();
        s.breakpoints.remove(&(addr & !1));
        Ok(())
    }

    fn set_hw_watchpoint(
        &mut self,
        addr: u64,
        size: u32,
        access: mcu_engine::WatchpointAccess,
        match_value: Option<u32>,
    ) -> McuResult<bool> {
        let mut s = self.state.lock().unwrap();
        let entry = (addr, size.max(1), access, match_value);
        if s.watchpoints.contains(&entry) {
            return Ok(match_value.is_some());
        }
        let used_slots: usize = s
            .watchpoints
            .iter()
            .map(|w| if w.3.is_some() { 2 } else { 1 })
            .sum();
        let need = if match_value.is_some() { 2 } else { 1 };
        if used_slots + need > 4 {
            return Err(McuError::new(
                ErrorCode::InvalidInput,
                FailureStage::ProbeConnect,
                "Hardware watchpoint limit reached (max 4 for Cortex-M DWT).",
                false,
                "Clear an existing watchpoint before adding another.",
            ));
        }
        s.watchpoints.push(entry);
        Ok(match_value.is_some())
    }

    fn clear_hw_watchpoint(
        &mut self,
        addr: u64,
        size: u32,
        access: mcu_engine::WatchpointAccess,
        match_value: Option<u32>,
    ) -> McuResult<()> {
        let mut s = self.state.lock().unwrap();
        let entry = (addr, size.max(1), access, match_value);
        s.watchpoints.retain(|&w| w != entry);
        Ok(())
    }

    fn read_dfsr(&mut self) -> McuResult<u32> {
        Ok(self.state.lock().unwrap().dfsr)
    }

    fn clear_dfsr(&mut self, bits: u32) -> McuResult<()> {
        let mut s = self.state.lock().unwrap();
        s.dfsr &= !bits;
        Ok(())
    }

    fn read_core_registers(&mut self) -> McuResult<CoreRegisters> {
        match *self.fault.lock().unwrap() {
            SimFault::Disconnect => {
                return Err(McuError::new(
                    ErrorCode::ProbeDisconnected,
                    FailureStage::BusRead,
                    "Simulated probe disconnect.",
                    true,
                    "Reconnect probe and verify session state.",
                ));
            }
            SimFault::Timeout => {
                return Err(McuError::new(
                    ErrorCode::StaleSample,
                    FailureStage::BusRead,
                    "Simulated SWD read/write timeout.",
                    true,
                    "Retry read or check SWD clock/wiring.",
                ));
            }
            _ => {}
        }
        let mut s = self.state.lock().unwrap();
        if !s.connected {
            return Err(McuError::new(
                ErrorCode::ProbeDisconnected,
                FailureStage::BusRead,
                "Probe not connected.",
                true,
                "Connect probe first.",
            ));
        }
        s.regs.r[0] = s.tick;
        s.regs.r[1] = s.kp_used.to_bits();
        Ok(s.regs.clone())
    }
}
