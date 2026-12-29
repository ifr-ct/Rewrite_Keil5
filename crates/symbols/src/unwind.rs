use crate::SymbolIndex;
use gimli::{
    BaseAddresses, CfaRule, DebugFrame, EhFrame, Register, RegisterRule,
    RunTimeEndian, UnwindContext, UnwindSection,
};
use mcu_engine::{CoreRegisters, StackFrame};

#[derive(Debug, Clone)]
pub struct UnwindData {
    pub debug_frame: Vec<u8>,
    pub eh_frame: Vec<u8>,
    pub eh_frame_addr: u64,
    pub little_endian: bool,
}

fn is_code_addr(addr: u64) -> bool {
    let a = addr & !1;
    // Flash, ITCM, or RAM code regions on Cortex-M
    (0x0000_0004..0x0010_0000).contains(&a)
        || (0x0800_0000..0x0900_0000).contains(&a)
        || (0x2000_0000..0x3900_0000).contains(&a)
}

fn get_arm_reg(regs: &CoreRegisters, reg: u16) -> u64 {
    match reg {
        0..=12 => regs.r[reg as usize] as u64,
        13 => regs.sp as u64,
        14 => regs.lr as u64,
        15 => regs.pc as u64,
        16 => regs.xpsr as u64,
        _ => 0,
    }
}

fn set_arm_reg(regs: &mut CoreRegisters, reg: u16, val: u64) {
    match reg {
        0..=12 => regs.r[reg as usize] = val as u32,
        13 => regs.sp = val as u32,
        14 => regs.lr = val as u32,
        15 => regs.pc = val as u32,
        16 => regs.xpsr = val as u32,
        _ => {}
    }
}

fn read_u32_mem(read_mem: &mut dyn FnMut(u64, usize) -> Option<Vec<u8>>, addr: u64) -> Option<u32> {
    let bytes = read_mem(addr, 4)?;
    if bytes.len() < 4 {
        return None;
    }
    Some(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

fn apply_cfi_unwind<S, R>(
    section: &S,
    bases: &BaseAddresses,
    lookup_pc: u64,
    cur_regs: &CoreRegisters,
    read_mem: &mut dyn FnMut(u64, usize) -> Option<Vec<u8>>,
) -> Option<(u64, CoreRegisters)>
where
    R: gimli::Reader<Offset = usize>,
    S: UnwindSection<R>,
{
    let mut ctx = UnwindContext::new();
    let fde = section
        .fde_for_address(bases, lookup_pc, S::cie_from_offset)
        .ok()?;
    let ra_reg = fde.cie().return_address_register();
    let row = fde.unwind_info_for_address(section, bases, &mut ctx, lookup_pc).ok()?;

    let cfa = match row.cfa() {
        CfaRule::RegisterAndOffset { register, offset } => {
            let base = get_arm_reg(cur_regs, register.0) as i64;
            base.wrapping_add(*offset) as u64
        }
        CfaRule::Expression(_) => return None,
    };
    if cfa == 0 {
        return None;
    }

    let mut next = cur_regs.clone();
    next.sp = cfa as u32;

    let mut restored_ra: Option<u64> = None;
    for r_idx in 0u16..=15u16 {
        let reg = Register(r_idx);
        let rule = row.register(reg);
        let val_opt = match rule {
            RegisterRule::Offset(off) => {
                let addr = (cfa as i64).wrapping_add(off) as u64;
                read_u32_mem(read_mem, addr).map(|v| v as u64)
            }
            RegisterRule::ValOffset(off) => Some((cfa as i64).wrapping_add(off) as u64),
            RegisterRule::Register(other) => Some(get_arm_reg(cur_regs, other.0)),
            RegisterRule::SameValue => Some(get_arm_reg(cur_regs, r_idx)),
            RegisterRule::Undefined => None,
            _ => None,
        };
        if let Some(val) = val_opt {
            if reg == ra_reg {
                restored_ra = Some(val);
            } else if r_idx != 13 && r_idx != 15 {
                set_arm_reg(&mut next, r_idx, val);
            }
        }
    }

    // If return address register wasn't in 0..=15 (unlikely on ARM), check it directly
    if restored_ra.is_none() {
        if let RegisterRule::Offset(off) = row.register(ra_reg) {
            let addr = (cfa as i64).wrapping_add(off) as u64;
            restored_ra = read_u32_mem(read_mem, addr).map(|v| v as u64);
        } else if ra_reg.0 == 14 {
            restored_ra = Some(cur_regs.lr as u64);
        }
    }

    let next_pc = restored_ra?;
    if next_pc == 0 || next_pc == 0xFFFF_FFFF {
        return None;
    }
    next.pc = next_pc as u32;
    Some((cfa, next))
}

fn try_cortex_m_exception_unwind(
    exc_return: u64,
    cur_regs: &CoreRegisters,
    read_mem: &mut dyn FnMut(u64, usize) -> Option<Vec<u8>>,
) -> Option<(u64, CoreRegisters)> {
    // Cortex-M EXC_RETURN magic values: 0xFFFF_FFE0..=0xFFFF_FFFF
    if (exc_return & 0xFFFF_FFE0) != 0xFFFF_FFE0 {
        return None;
    }
    let sp = cur_regs.sp as u64;
    let r0 = read_u32_mem(read_mem, sp)?;
    let r1 = read_u32_mem(read_mem, sp + 4)?;
    let r2 = read_u32_mem(read_mem, sp + 8)?;
    let r3 = read_u32_mem(read_mem, sp + 12)?;
    let r12 = read_u32_mem(read_mem, sp + 16)?;
    let lr = read_u32_mem(read_mem, sp + 20)?;
    let pc = read_u32_mem(read_mem, sp + 24)?;
    let xpsr = read_u32_mem(read_mem, sp + 28)?;

    let has_fpu = (exc_return & (1 << 4)) == 0;
    let mut frame_size = if has_fpu { 104u64 } else { 32u64 };
    if (xpsr & (1 << 9)) != 0 {
        frame_size += 4;
    }

    let mut next = cur_regs.clone();
    next.r[0] = r0;
    next.r[1] = r1;
    next.r[2] = r2;
    next.r[3] = r3;
    next.r[12] = r12;
    next.lr = lr;
    next.pc = pc;
    next.xpsr = xpsr;
    next.sp = (sp + frame_size) as u32;
    Some((sp + frame_size, next))
}

fn try_cfi_unwind(
    unwind: &UnwindData,
    lookup_pc: u64,
    cur_regs: &CoreRegisters,
    read_mem: &mut dyn FnMut(u64, usize) -> Option<Vec<u8>>,
) -> Option<(u64, CoreRegisters)> {
    let endian = if unwind.little_endian {
        RunTimeEndian::Little
    } else {
        RunTimeEndian::Big
    };

    if !unwind.debug_frame.is_empty() {
        let df = DebugFrame::new(&unwind.debug_frame, endian);
        let bases = BaseAddresses::default();
        if let Some(res) = apply_cfi_unwind(&df, &bases, lookup_pc, cur_regs, read_mem) {
            return Some(res);
        }
    }

    if !unwind.eh_frame.is_empty() {
        let eh = EhFrame::new(&unwind.eh_frame, endian);
        let bases = BaseAddresses::default().set_eh_frame(unwind.eh_frame_addr);
        if let Some(res) = apply_cfi_unwind(&eh, &bases, lookup_pc, cur_regs, read_mem) {
            return Some(res);
        }
    }

    None
}

pub fn unwind_call_stack(
    symbols: &SymbolIndex,
    regs: &CoreRegisters,
    read_mem: &mut dyn FnMut(u64, usize) -> Option<Vec<u8>>,
) -> Vec<StackFrame> {
    const MAX_FRAMES: usize = 32;
    let mut frames = Vec::new();
    let mut cur = regs.clone();

    for idx in 0..MAX_FRAMES {
        let raw_pc = (cur.pc as u64) & !1;
        if raw_pc == 0 || !is_code_addr(raw_pc) {
            break;
        }
        // For caller frames (idx > 0), subtract 2 bytes to land on the BL call site
        let lookup_pc = if idx == 0 {
            raw_pc
        } else {
            raw_pc.saturating_sub(2)
        };

        // Determine CFA + caller registers
        let cfi_step = symbols
            .unwind
            .as_ref()
            .and_then(|u| try_cfi_unwind(u, lookup_pc, &cur, read_mem));

        let cfa = cfi_step.as_ref().map(|(c, _)| *c);

        // Resolve symbol / file / line / locals
        let mut frame = symbols.resolve_address_to_frame(idx, lookup_pc);
        frame.pc = raw_pc;
        frame.sp = Some(cur.sp as u64);
        frame.cfa = cfa;
        frame.locals = symbols.evaluate_locals(lookup_pc, cfa, &cur, read_mem);
        frames.push(frame);

        // Advance to caller frame
        let next_opt = if let Some((_, next)) = cfi_step {
            let npc = next.pc as u64;
            if (npc & 0xFFFF_FFE0) == 0xFFFF_FFE0 {
                try_cortex_m_exception_unwind(npc, &next, read_mem).map(|(_, nr)| nr)
            } else {
                Some(next)
            }
        } else if (cur.lr as u64 & 0xFFFF_FFE0) == 0xFFFF_FFE0 {
            try_cortex_m_exception_unwind(cur.lr as u64, &cur, read_mem).map(|(_, nr)| nr)
        } else {
            // ARM Thumb frame-pointer fallback (r7)
            let r7 = cur.r[7] as u64;
            let sp = cur.sp as u64;
            let fp_ok = r7 >= sp && r7 < sp.saturating_add(0x10000) && r7 % 4 == 0;
            let fp_step = if fp_ok {
                match (read_u32_mem(read_mem, r7), read_u32_mem(read_mem, r7 + 4)) {
                    (Some(saved_r7), Some(saved_lr)) if is_code_addr(saved_lr as u64) => {
                        let mut next = cur.clone();
                        next.r[7] = saved_r7;
                        next.pc = saved_lr;
                        next.sp = (r7 + 8) as u32;
                        Some(next)
                    }
                    _ => None,
                }
            } else {
                None
            };

            if fp_step.is_some() {
                fp_step
            } else if idx == 0 && is_code_addr(cur.lr as u64) && (cur.lr & !1) != (cur.pc & !1) {
                let mut next = cur.clone();
                next.pc = cur.lr;
                next.lr = 0;
                Some(next)
            } else {
                None
            }
        };

        let Some(next) = next_opt else {
            break;
        };
        let next_pc = (next.pc as u64) & !1;
        if next_pc == 0 || next_pc == 0xFFFF_FFFE || !is_code_addr(next_pc) {
            break;
        }
        if next_pc == raw_pc && next.sp <= cur.sp {
            break;
        }
        cur = next;
    }

    frames
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_elf::{build_demo_elf, DemoCompiler, DEMO_CTRL_STEP_ADDR, DEMO_HELPER_CLAMP_ADDR};
    use std::collections::BTreeMap;

    #[test]
    fn unwinds_multi_frame_cfi_stack_with_lines_and_locals() {
        let elf = build_demo_elf(DemoCompiler::Gcc, [0x77; 16], true);
        let idx = SymbolIndex::from_bytes(&elf, "demo.elf".into(), "b1", false).unwrap();

        // Check .debug_line mappings
        let loc_ctrl = idx.resolve_address_to_line(DEMO_CTRL_STEP_ADDR).unwrap();
        assert_eq!(loc_ctrl.file, "control.c");
        assert_eq!(loc_ctrl.line, 20);
        let bp_addr = idx.resolve_line_to_address("src/control.c", 22).unwrap();
        assert_eq!(bp_addr.address, 0x0800_0208);
        assert!(bp_addr.exact);

        // Simulated SRAM stack matching helper_clamp called from control_step called from main called from Reset_Handler
        let mut mem = BTreeMap::<u64, u32>::new();
        // helper_clamp frame: sp = 0x2001_FFE0, cfa = 0x2001_FFF0
        mem.insert(0x2001_FFE8, 0x2001_FFF0); // saved r7
        mem.insert(0x2001_FFEC, 0x0800_0209); // saved lr -> control_step+8
        // control_step frame: sp = 0x2001_FFF0, cfa = 0x2002_0000
        mem.insert(0x2001_FFF0, 12.5_f32.to_bits()); // err_val
        mem.insert(0x2001_FFF4, 42); // iter_cnt
        mem.insert(0x2001_FFF8, 0x2002_0000); // saved r7
        mem.insert(0x2001_FFFC, 0x0800_0185); // saved lr -> main return
        // main frame: sp = 0x2002_0000, cfa = 0x2002_0010
        mem.insert(0x2002_0000, 1); // loop_mode
        mem.insert(0x2002_0004, 0); // status
        mem.insert(0x2002_0008, 0x2002_0010); // saved r7
        mem.insert(0x2002_000C, 0x0800_0105); // saved lr -> Reset_Handler

        let regs = CoreRegisters {
            r: [99, 0, 0, 0, 0, 0, 0, 0x2001_FFE0, 0, 0, 0, 0, 0],
            sp: 0x2001_FFE0,
            lr: 0x0800_0209,
            pc: (DEMO_HELPER_CLAMP_ADDR + 6) as u32,
            xpsr: 0x0100_0000,
        };

        let mut reader = |addr: u64, len: usize| -> Option<Vec<u8>> {
            let mut out = Vec::with_capacity(len);
            for i in 0..len {
                let cur = addr + i as u64;
                let word = mem.get(&(cur & !3))?;
                out.push(word.to_le_bytes()[(cur & 3) as usize]);
            }
            Some(out)
        };

        let frames = unwind_call_stack(&idx, &regs, &mut reader);
        assert_eq!(frames.len(), 4, "expected 4 frames, got: {frames:?}");
        assert_eq!(frames[0].symbol.as_deref(), Some("helper_clamp"));
        assert_eq!(frames[0].signature.as_deref(), Some("uint32_t f(uint32_t)"));
        assert_eq!(frames[0].locals.iter().find(|l| l.name == "in_val").unwrap().value, "99");

        assert_eq!(frames[1].symbol.as_deref(), Some("control_step"));
        assert_eq!(frames[1].signature.as_deref(), Some("void f()"));
        assert_eq!(frames[1].file.as_deref(), Some("control.c"));
        assert_eq!(frames[1].line, Some(21)); // call site 0x0800_0204 is line 21
        assert_eq!(frames[1].locals.iter().find(|l| l.name == "err_val").unwrap().value, "12.5000");
        assert_eq!(frames[1].locals.iter().find(|l| l.name == "iter_cnt").unwrap().value, "42");

        assert_eq!(frames[2].symbol.as_deref(), Some("main"));
        assert_eq!(frames[2].signature.as_deref(), Some("int32_t f()"));
        assert_eq!(frames[2].locals.iter().find(|l| l.name == "loop_mode").unwrap().value, "1");
        assert_eq!(frames[2].locals.iter().find(|l| l.name == "status").unwrap().value, "0");

        assert_eq!(frames[3].symbol.as_deref(), Some("Reset_Handler"));
    }
}
