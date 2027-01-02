use mcu_engine::{ErrorCode, FailureStage, McuError, McuResult, WatchpointAccess};

pub const CPUID: u32 = 0xE000_ED00;
pub const DFSR: u32 = 0xE000_ED30;
pub const DHCSR: u32 = 0xE000_EDF0;
pub const DHCSR_KEY: u32 = 0xA05F_0000;
pub const DHCSR_C_DEBUGEN: u32 = 1 << 0;
pub const DEMCR: u32 = 0xE000_EDFC;
pub const DEMCR_TRCENA: u32 = 1 << 24;

pub const DWT_CTRL: u32 = 0xE000_1000;
pub const DWT_COMP0: u32 = 0xE000_1020;
pub const DWT_MASK0: u32 = 0xE000_1024;
pub const DWT_FUNC0: u32 = 0xE000_1028;
pub const DWT_STRIDE: u32 = 0x10;

pub const DWT_FUNC_DATAVMATCH: u32 = 1 << 8;
pub const DFSR_DWTTRAP: u32 = 1 << 2;

pub trait DwtBus {
    fn read_u32(&mut self, addr: u64) -> McuResult<u32>;
    fn write_u32(&mut self, addr: u64, val: u32) -> McuResult<()>;
}

/// Returns true for ARMv8-M Mainline/Baseline cores (M23, M33, M35P, M55/M85).
pub fn is_armv8m_cpuid(cpuid: u32) -> bool {
    let partno = (cpuid >> 4) & 0xFFF;
    matches!(partno, 0xD20 | 0xD21 | 0xD22 | 0xD23 | 0xD24)
}

/// Computes an aligned base address and smallest DWT_MASK covering `[addr, addr + size)` on ARMv7-M.
pub fn compute_dwt_mask(addr: u32, size: u32) -> (u32, u32) {
    let size = size.max(1) as u64;
    let a = addr as u64;
    for mask in 0u32..=15u32 {
        let span = 1u64 << mask;
        let aligned = a & !(span - 1);
        if a + size <= aligned + span {
            return (aligned as u32, mask);
        }
    }
    let span = 1u64 << 15;
    ((a & !(span - 1)) as u32, 15)
}

/// Encodes DWT_FUNCTION register value for ARMv7-M or ARMv8-M data watchpoints.
pub fn encode_dwt_function(armv8m: bool, access: WatchpointAccess, size: u32) -> u32 {
    let match_bits = match access {
        WatchpointAccess::Read => 5u32,
        WatchpointAccess::Write => 6u32,
        WatchpointAccess::ReadWrite => 7u32,
    };
    if !armv8m {
        match_bits
    } else {
        let datavsize = match size {
            0..=1 => 0u32,
            2 => 1u32,
            _ => 2u32,
        };
        (datavsize << 10) | (1 << 4) | match_bits
    }
}

fn slot_base(slot: usize) -> u32 {
    DWT_COMP0 + (slot as u32) * DWT_STRIDE
}

/// If Comparator 1 is actively performing ARMv7-M `DATAVMATCH`, returns the linked
/// address comparator slot index (whose `DWT_FUNCTION` is intentionally 0).
fn linked_addr_slot_in_use(
    bus: &mut dyn DwtBus,
    num_comp: usize,
    armv8m: bool,
) -> McuResult<Option<usize>> {
    if armv8m || num_comp < 2 {
        return Ok(None);
    }
    let f1 = bus.read_u32((slot_base(1) + 8) as u64)?;
    if (f1 & DWT_FUNC_DATAVMATCH) != 0 && (f1 & 0xF) != 0 {
        let linked = ((f1 >> 12) & 0xF) as usize;
        if linked < num_comp {
            return Ok(Some(linked));
        }
    }
    Ok(None)
}

/// Best-effort freeze of STM32 timers/watchdogs while the core is halted by a debugger.
/// Prevents periodic tick timers (e.g. TIM6/TIM7 FreeRTOS HAL timebase) from re-pending
/// IRQs during DWT watchpoint or breakpoint halts and starving `main()`.
/// Never fails on non-STM32 or unrecognized targets.
pub fn freeze_stm32_timers_on_halt(bus: &mut dyn DwtBus) {
    if let Ok(idcode) = bus.read_u32(0xE004_2000) {
        let dev_id = idcode & 0xFFF;
        match dev_id {
            // STM32F1 (RM0008): DBGMCU_CR bits 8..13 = IWDG, WWDG, TIM1..4; bits 17..20 = TIM8, TIM5, TIM6, TIM7.
            0x410 | 0x412 | 0x414 | 0x418 | 0x430 => {
                if let Ok(cur) = bus.read_u32(0xE004_2004) {
                    let want = cur | 0x001E_3F00;
                    if want != cur {
                        let _ = bus.write_u32(0xE004_2004, want);
                    }
                }
                return;
            }
            // STM32F4 / F7: DBGMCU_APB1_FZ (0xE004_2008), DBGMCU_APB2_FZ (0xE004_200C).
            0x413 | 0x419 | 0x421 | 0x423 | 0x431 | 0x433 | 0x441 | 0x449 | 0x451 | 0x452 => {
                if let Ok(cur) = bus.read_u32(0xE004_2008) {
                    let want = cur | 0x0000_19FF;
                    if want != cur {
                        let _ = bus.write_u32(0xE004_2008, want);
                    }
                }
                if let Ok(cur) = bus.read_u32(0xE004_200C) {
                    let want = cur | 0x0007_0003;
                    if want != cur {
                        let _ = bus.write_u32(0xE004_200C, want);
                    }
                }
                return;
            }
            _ => {}
        }
    }

    // STM32H7: DBGMCU_IDC at 0xE00E_1000.
    if let Ok(idc) = bus.read_u32(0xE00E_1000) {
        let h7_dev = idc & 0xFFF;
        if matches!(h7_dev, 0x450 | 0x480 | 0x483) {
            if let Ok(cur) = bus.read_u32(0xE00E_103C) {
                let want = cur | 0x0000_01FF;
                if want != cur {
                    let _ = bus.write_u32(0xE00E_103C, want);
                }
            }
            if let Ok(cur) = bus.read_u32(0xE00E_104C) {
                let want = cur | 0x0007_0003;
                if want != cur {
                    let _ = bus.write_u32(0xE00E_104C, want);
                }
            }
            if let Ok(cur) = bus.read_u32(0xE00E_1054) {
                let want = cur | (1 << 18);
                if want != cur {
                    let _ = bus.write_u32(0xE00E_1054, want);
                }
            }
        }
    }
}

/// Programs a Cortex-M DWT watchpoint.
/// Returns `Ok(true)` when ARMv7-M hardware data-value matching (`DATAVMATCH`) is active
/// on Comparator 1; returns `Ok(false)` when standard address-only matching was used.
pub fn set_dwt_watchpoint(
    bus: &mut dyn DwtBus,
    addr: u64,
    size: u32,
    access: WatchpointAccess,
    match_value: Option<u32>,
) -> McuResult<bool> {
    // Ensure halting debug and trace/DWT are enabled without halting a running core.
    let dhcsr = bus.read_u32(DHCSR as u64)?;
    if (dhcsr & DHCSR_C_DEBUGEN) == 0 {
        bus.write_u32(DHCSR as u64, DHCSR_KEY | DHCSR_C_DEBUGEN)?;
    }
    let demcr = bus.read_u32(DEMCR as u64)?;
    if (demcr & DEMCR_TRCENA) == 0 {
        bus.write_u32(DEMCR as u64, demcr | DEMCR_TRCENA)?;
    }
    freeze_stm32_timers_on_halt(bus);

    let dwt_ctrl = bus.read_u32(DWT_CTRL as u64)?;
    let num_comp = ((dwt_ctrl >> 28) & 0xF) as usize;
    if num_comp == 0 {
        return Err(McuError::new(
            ErrorCode::InvalidInput,
            FailureStage::ProbeConnect,
            "Target DWT reports 0 hardware watchpoint comparators.",
            false,
            "Use a Cortex-M target with DWT watchpoint support.",
        ));
    }

    let cpuid = bus.read_u32(CPUID as u64)?;
    let armv8m = is_armv8m_cpuid(cpuid);
    let match_bits = match access {
        WatchpointAccess::Read => 5u32,
        WatchpointAccess::Write => 6u32,
        WatchpointAccess::ReadWrite => 7u32,
    };

    // Fast zero-halt path: ARMv7-M Comparator 1 DATAVMATCH linked to an address comparator.
    if !armv8m && num_comp >= 2 && matches!(size, 1 | 2 | 4) {
        if let Some(val) = match_value {
            let datavsize = match size {
                1 => 0u32,
                2 => 1u32,
                _ => 2u32,
            };
            let b1 = slot_base(1);
            let f1 = bus.read_u32((b1 + 8) as u64)?;
            let c1 = bus.read_u32(b1 as u64)?;
            let target_addr = addr as u32;

            // Check if Comparator 1 already matches the exact same request.
            if (f1 & DWT_FUNC_DATAVMATCH) != 0
                && (f1 & 0xF) == match_bits
                && ((f1 >> 10) & 0x3) == datavsize
                && c1 == val
            {
                let linked = ((f1 >> 12) & 0xF) as usize;
                if linked < num_comp && bus.read_u32(slot_base(linked) as u64)? == target_addr {
                    return Ok(true);
                }
            }

            if (f1 & 0xF) == 0 {
                let mut free_addr_slot: Option<usize> = None;
                for slot in 0..num_comp {
                    if slot == 1 {
                        continue;
                    }
                    let fs = bus.read_u32((slot_base(slot) + 8) as u64)?;
                    if (fs & 0xF) == 0 {
                        free_addr_slot = Some(slot);
                        break;
                    }
                }

                if let Some(addr_slot) = free_addr_slot {
                    let ba = slot_base(addr_slot);
                    bus.write_u32((ba + 8) as u64, 0)?;
                    bus.write_u32(ba as u64, target_addr)?;
                    bus.write_u32((ba + 4) as u64, 0)?;

                    let func1 = ((addr_slot as u32) << 16)
                        | ((addr_slot as u32) << 12)
                        | (datavsize << 10)
                        | DWT_FUNC_DATAVMATCH
                        | match_bits;
                    bus.write_u32((b1 + 8) as u64, 0)?;
                    bus.write_u32(b1 as u64, val)?;
                    bus.write_u32((b1 + 4) as u64, 0)?;
                    bus.write_u32((b1 + 8) as u64, func1)?;

                    // Runtime silicon verification: clear & fall back if DATAVMATCH does not stick.
                    let verify = bus.read_u32((b1 + 8) as u64)?;
                    if (verify & DWT_FUNC_DATAVMATCH) != 0 {
                        return Ok(true);
                    }
                    let _ = bus.write_u32((b1 + 8) as u64, 0);
                    let _ = bus.write_u32(b1 as u64, 0);
                    let _ = bus.write_u32((b1 + 4) as u64, 0);
                    let _ = bus.write_u32(ba as u64, 0);
                }
            }
        }
    }

    // Standard address-only watchpoint path (also used as fallback).
    let (target_comp, mask_bits) = if armv8m {
        (addr as u32, 0u32)
    } else {
        compute_dwt_mask(addr as u32, size)
    };
    let func = encode_dwt_function(armv8m, access, size);
    let linked_slot = linked_addr_slot_in_use(bus, num_comp, armv8m)?;

    // Prefer non-slot-1 comparators so Comparator 1 stays free for DATAVMATCH when possible.
    let mut slot_order: Vec<usize> = (0..num_comp).filter(|&s| s != 1).collect();
    if num_comp > 1 {
        slot_order.push(1);
    }

    let mut free_slot: Option<usize> = None;
    for slot in slot_order {
        if linked_slot == Some(slot) {
            continue;
        }
        let base = slot_base(slot);
        let cur_comp = bus.read_u32(base as u64)?;
        let cur_func = bus.read_u32((base + 8) as u64)?;
        if cur_comp == target_comp && (cur_func & 0x0FFF) == func {
            bus.write_u32((base + 8) as u64, 0)?;
            bus.write_u32(base as u64, target_comp)?;
            if !armv8m {
                bus.write_u32((base + 4) as u64, mask_bits)?;
            }
            bus.write_u32((base + 8) as u64, func)?;
            return Ok(false);
        }
        if free_slot.is_none() && (cur_func & 0xF) == 0 {
            free_slot = Some(slot);
        }
    }

    let Some(slot) = free_slot else {
        return Err(McuError::new(
            ErrorCode::InvalidInput,
            FailureStage::ProbeConnect,
            format!("No available DWT watchpoint comparators ({num_comp} in use)."),
            false,
            "Clear an existing watchpoint before adding another.",
        ));
    };

    let base = slot_base(slot);
    bus.write_u32((base + 8) as u64, 0)?;
    bus.write_u32(base as u64, target_comp)?;
    if !armv8m {
        bus.write_u32((base + 4) as u64, mask_bits)?;
    }
    bus.write_u32((base + 8) as u64, func)?;
    Ok(false)
}

pub fn clear_dwt_watchpoint(
    bus: &mut dyn DwtBus,
    addr: u64,
    size: u32,
    access: WatchpointAccess,
    match_value: Option<u32>,
) -> McuResult<()> {
    let dwt_ctrl = bus.read_u32(DWT_CTRL as u64)?;
    let num_comp = ((dwt_ctrl >> 28) & 0xF) as usize;
    if num_comp == 0 {
        return Ok(());
    }
    let cpuid = bus.read_u32(CPUID as u64)?;
    let armv8m = is_armv8m_cpuid(cpuid);

    if !armv8m && num_comp >= 2 {
        if let Some(val) = match_value {
            let b1 = slot_base(1);
            let f1 = bus.read_u32((b1 + 8) as u64)?;
            let c1 = bus.read_u32(b1 as u64)?;
            if (f1 & DWT_FUNC_DATAVMATCH) != 0 && (f1 & 0xF) != 0 && c1 == val {
                let linked = ((f1 >> 12) & 0xF) as usize;
                if linked < num_comp && bus.read_u32(slot_base(linked) as u64)? == addr as u32 {
                    bus.write_u32((b1 + 8) as u64, 0)?;
                    bus.write_u32(b1 as u64, 0)?;
                    bus.write_u32((b1 + 4) as u64, 0)?;
                    let ba = slot_base(linked);
                    bus.write_u32((ba + 8) as u64, 0)?;
                    bus.write_u32(ba as u64, 0)?;
                    bus.write_u32((ba + 4) as u64, 0)?;
                    return Ok(());
                }
            }
        }
    }

    let (target_comp, _) = if armv8m {
        (addr as u32, 0u32)
    } else {
        compute_dwt_mask(addr as u32, size)
    };
    let func = encode_dwt_function(armv8m, access, size);

    for slot in 0..num_comp {
        let base = slot_base(slot);
        let cur_comp = bus.read_u32(base as u64)?;
        let cur_func = bus.read_u32((base + 8) as u64)?;
        if cur_comp == target_comp && (cur_func & 0x0FFF) == func {
            bus.write_u32((base + 8) as u64, 0)?;
            bus.write_u32(base as u64, 0)?;
            if !armv8m {
                bus.write_u32((base + 4) as u64, 0)?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    struct MockBus {
        regs: BTreeMap<u64, u32>,
        writes: Vec<(u64, u32)>,
        reject_datavmatch: bool,
    }

    impl MockBus {
        fn new(cpuid: u32, num_comp: u32) -> Self {
            let mut regs = BTreeMap::new();
            regs.insert(CPUID as u64, cpuid);
            regs.insert(DHCSR as u64, 0);
            regs.insert(DEMCR as u64, 0);
            regs.insert(DWT_CTRL as u64, num_comp << 28);
            Self { regs, writes: Vec::new(), reject_datavmatch: false }
        }
    }

    impl DwtBus for MockBus {
        fn read_u32(&mut self, addr: u64) -> McuResult<u32> {
            Ok(*self.regs.get(&addr).unwrap_or(&0))
        }
        fn write_u32(&mut self, addr: u64, mut val: u32) -> McuResult<()> {
            if self.reject_datavmatch && addr == (slot_base(1) + 8) as u64 {
                val &= !DWT_FUNC_DATAVMATCH;
            }
            self.regs.insert(addr, val);
            self.writes.push((addr, val));
            Ok(())
        }
    }

    #[test]
    fn compute_mask_aligns_and_covers_range() {
        assert_eq!(compute_dwt_mask(0x2000_0004, 1), (0x2000_0004, 0));
        assert_eq!(compute_dwt_mask(0x2000_0004, 4), (0x2000_0004, 2));
        assert_eq!(compute_dwt_mask(0x2000_0003, 2), (0x2000_0000, 3));
    }

    #[test]
    fn armv7m_and_armv8m_encodings_and_slot_limit() {
        assert_eq!(encode_dwt_function(false, WatchpointAccess::Read, 4), 5);
        assert_eq!(encode_dwt_function(false, WatchpointAccess::Write, 4), 6);
        assert_eq!(encode_dwt_function(false, WatchpointAccess::ReadWrite, 4), 7);
        assert_eq!(encode_dwt_function(true, WatchpointAccess::Write, 4), (2 << 10) | (1 << 4) | 6);
        assert_eq!(encode_dwt_function(true, WatchpointAccess::Read, 1), (1 << 4) | 5);

        // ARMv7-M Cortex-M4 (0xC24), 2 comparators
        let mut bus = MockBus::new(0x410F_C241, 2);
        assert!(!set_dwt_watchpoint(&mut bus, 0x2000_0100, 4, WatchpointAccess::Write, None).unwrap());
        assert!(!set_dwt_watchpoint(&mut bus, 0x2000_0200, 1, WatchpointAccess::Read, None).unwrap());
        assert!(set_dwt_watchpoint(&mut bus, 0x2000_0300, 2, WatchpointAccess::ReadWrite, None).is_err());
        assert_eq!(bus.regs.get(&(DWT_MASK0 as u64)).copied(), Some(2));
        clear_dwt_watchpoint(&mut bus, 0x2000_0100, 4, WatchpointAccess::Write, None).unwrap();
        assert_eq!(bus.regs.get(&(DWT_FUNC0 as u64)).copied(), Some(0));

        // ARMv8-M Cortex-M33 (0xD21) must never write DWT_MASK0
        let mut bus8 = MockBus::new(0x410F_D211, 2);
        assert!(!set_dwt_watchpoint(&mut bus8, 0x2000_0100, 4, WatchpointAccess::Write, None).unwrap());
        assert!(!bus8.writes.iter().any(|(a, _)| *a == DWT_MASK0 as u64));
        assert_eq!(bus8.regs.get(&(DWT_FUNC0 as u64)).copied(), Some((2 << 10) | (1 << 4) | 6));
    }

    #[test]
    fn armv7m_datavmatch_links_comp0_and_comp1_and_skips_linked_slot() {
        let mut bus = MockBus::new(0x410F_C241, 4);
        let active = set_dwt_watchpoint(&mut bus, 0x2000_0008, 4, WatchpointAccess::Write, Some(340_000)).unwrap();
        assert!(active);
        assert_eq!(bus.regs.get(&(slot_base(0) as u64)).copied(), Some(0x2000_0008));
        assert_eq!(bus.regs.get(&((slot_base(0) + 8) as u64)).copied(), Some(0));
        assert_eq!(bus.regs.get(&(slot_base(1) as u64)).copied(), Some(340_000));
        assert_eq!(
            bus.regs.get(&((slot_base(1) + 8) as u64)).copied(),
            Some((0 << 16) | (0 << 12) | (2 << 10) | DWT_FUNC_DATAVMATCH | 6)
        );

        // Next address-only watchpoint must skip slot 0 (linked) and slot 1 (DATAVMATCH), picking slot 2.
        let second = set_dwt_watchpoint(&mut bus, 0x2000_0100, 4, WatchpointAccess::Write, None).unwrap();
        assert!(!second);
        assert_eq!(bus.regs.get(&(slot_base(2) as u64)).copied(), Some(0x2000_0100));
        assert_eq!(bus.regs.get(&(slot_base(0) as u64)).copied(), Some(0x2000_0008));

        // Clearing the DATAVMATCH watchpoint zeros both slot 1 and slot 0.
        clear_dwt_watchpoint(&mut bus, 0x2000_0008, 4, WatchpointAccess::Write, Some(340_000)).unwrap();
        assert_eq!(bus.regs.get(&((slot_base(1) + 8) as u64)).copied(), Some(0));
        assert_eq!(bus.regs.get(&(slot_base(0) as u64)).copied(), Some(0));
        // Slot 2 remains intact.
        assert_eq!(bus.regs.get(&(slot_base(2) as u64)).copied(), Some(0x2000_0100));

        // Silicon rejecting DATAVMATCH falls back cleanly to address-only.
        let mut bus_fb = MockBus::new(0x410F_C241, 4);
        bus_fb.reject_datavmatch = true;
        let active_fb = set_dwt_watchpoint(&mut bus_fb, 0x2000_0008, 4, WatchpointAccess::Write, Some(340_000)).unwrap();
        assert!(!active_fb);
        assert_eq!(bus_fb.regs.get(&(slot_base(0) as u64)).copied(), Some(0x2000_0008));
        assert_eq!(bus_fb.regs.get(&((slot_base(0) + 8) as u64)).copied(), Some(6));
        assert_eq!(bus_fb.regs.get(&((slot_base(1) + 8) as u64)).copied(), Some(0));
    }

    #[test]
    fn freeze_stm32_timers_matches_known_dev_ids_and_skips_unknown() {
        // STM32F103HD (0x414)
        let mut f1 = MockBus::new(0x411F_C231, 4);
        f1.regs.insert(0xE004_2000, 0x1003_6414);
        f1.regs.insert(0xE004_2004, 0x0000_0007);
        freeze_stm32_timers_on_halt(&mut f1);
        assert_eq!(f1.regs.get(&0xE004_2004).copied(), Some(0x001E_3F07));

        // STM32F407 (0x413)
        let mut f4 = MockBus::new(0x410F_C241, 4);
        f4.regs.insert(0xE004_2000, 0x1000_6413);
        freeze_stm32_timers_on_halt(&mut f4);
        assert_eq!(f4.regs.get(&0xE004_2008).copied(), Some(0x0000_19FF));
        assert_eq!(f4.regs.get(&0xE004_200C).copied(), Some(0x0007_0003));

        // STM32H743/H723 (0x450 / 0x483)
        let mut h7 = MockBus::new(0x411F_C271, 4);
        h7.regs.insert(0xE00E_1000, 0x1001_6450);
        freeze_stm32_timers_on_halt(&mut h7);
        assert_eq!(h7.regs.get(&0xE00E_103C).copied(), Some(0x0000_01FF));
        assert_eq!(h7.regs.get(&0xE00E_104C).copied(), Some(0x0007_0003));
        assert_eq!(h7.regs.get(&0xE00E_1054).copied(), Some(1 << 18));

        // Unknown target writes nothing
        let mut unk = MockBus::new(0x410F_C241, 4);
        unk.regs.insert(0xE004_2000, 0x0000_0000);
        unk.regs.insert(0xE00E_1000, 0xFFFF_FFFF);
        freeze_stm32_timers_on_halt(&mut unk);
        assert!(unk.writes.is_empty());
    }
}
