use crate::SymbolIndex;
use mcu_engine::DisasmInstruction;

const COND_NAMES: [&str; 16] = [
    "eq", "ne", "cs", "cc", "mi", "pl", "vs", "vc", "hi", "ls", "ge", "lt", "gt", "le", "al", "nv",
];

fn reg_name(r: u16) -> &'static str {
    match r {
        0 => "r0",
        1 => "r1",
        2 => "r2",
        3 => "r3",
        4 => "r4",
        5 => "r5",
        6 => "r6",
        7 => "r7",
        8 => "r8",
        9 => "r9",
        10 => "r10",
        11 => "r11",
        12 => "r12",
        13 => "sp",
        14 => "lr",
        15 => "pc",
        _ => "r?",
    }
}

fn format_reglist(mask: u16) -> String {
    let mut parts = Vec::new();
    for i in 0..16u16 {
        if (mask & (1 << i)) != 0 {
            parts.push(reg_name(i));
        }
    }
    format!("{{{}}}", parts.join(", "))
}

fn annotate_target(target: u64, symbols: Option<&SymbolIndex>) -> String {
    if let Some(sym_idx) = symbols {
        let frame = sym_idx.resolve_address_to_frame(0, target);
        if let Some(name) = frame.symbol {
            if frame.offset == 0 {
                return format!("0x{target:08x} <{name}>");
            } else {
                return format!("0x{target:08x} <{name}+0x{:x}>", frame.offset);
            }
        }
    }
    format!("0x{target:08x}")
}

fn sign_extend(val: u32, bits: u32) -> i64 {
    let shift = 64 - bits;
    ((val as i64) << shift) >> shift
}

fn is_thumb32(h1: u16) -> bool {
    matches!(h1 & 0xF800, 0xE800 | 0xF000 | 0xF800)
}

fn decode_thumb32(addr: u64, h1: u16, h2: u16, symbols: Option<&SymbolIndex>) -> (&'static str, String, bool, bool) {
    let bytes_op = (h1, h2);

    // Hints: NOP.W, YIELD, WFE, WFI, SEV
    if h1 == 0xF3AF && (h2 & 0xFF00) == 0x8000 {
        return match h2 & 0xFF {
            0x00 => ("nop.w", String::new(), false, false),
            0x01 => ("yield.w", String::new(), false, false),
            0x02 => ("wfe.w", String::new(), false, false),
            0x03 => ("wfi.w", String::new(), false, false),
            0x04 => ("sev.w", String::new(), false, false),
            _ => ("hint.w", format!("#{}", h2 & 0xFF), false, false),
        };
    }

    // DSB / DMB / ISB
    if h1 == 0xF3BF && (h2 & 0xFF00) == 0x8F00 {
        let opt = h2 & 0x0F;
        return match (h2 >> 4) & 0x0F {
            4 => ("dsb", format!("#{opt}"), false, false),
            5 => ("dmb", format!("#{opt}"), false, false),
            6 => ("isb", format!("#{opt}"), false, false),
            _ => ("barrier", format!("#0x{:x}", h2 & 0xFF), false, false),
        };
    }

    // BL / B.W (unconditional 25-bit PC-relative)
    if (h1 & 0xF800) == 0xF000 && (h2 & 0xD000) == 0xD000 {
        let s = ((h1 >> 10) & 1) as u32;
        let imm10 = (h1 & 0x03FF) as u32;
        let j1 = ((h2 >> 13) & 1) as u32;
        let j2 = ((h2 >> 11) & 1) as u32;
        let imm11 = (h2 & 0x07FF) as u32;
        let i1 = !(j1 ^ s) & 1;
        let i2 = !(j2 ^ s) & 1;
        let raw_imm = (s << 24) | (i1 << 23) | (i2 << 22) | (imm10 << 12) | (imm11 << 1);
        let offset = sign_extend(raw_imm, 25);
        let target = ((addr as i64) + 4 + offset) as u64 & !1;
        return ("bl", annotate_target(target, symbols), true, false);
    }

    if (h1 & 0xF800) == 0xF000 && (h2 & 0xD000) == 0x9000 {
        let s = ((h1 >> 10) & 1) as u32;
        let imm10 = (h1 & 0x03FF) as u32;
        let j1 = ((h2 >> 13) & 1) as u32;
        let j2 = ((h2 >> 11) & 1) as u32;
        let imm11 = (h2 & 0x07FF) as u32;
        let i1 = !(j1 ^ s) & 1;
        let i2 = !(j2 ^ s) & 1;
        let raw_imm = (s << 24) | (i1 << 23) | (i2 << 22) | (imm10 << 12) | (imm11 << 1);
        let offset = sign_extend(raw_imm, 25);
        let target = ((addr as i64) + 4 + offset) as u64 & !1;
        return ("b.w", annotate_target(target, symbols), false, false);
    }

    // BLX imm (rare on M-profile) / B<cond>.W
    if (h1 & 0xF800) == 0xF000 && (h2 & 0xD000) == 0x8000 {
        let cond = ((h1 >> 6) & 0x0F) as usize;
        if cond < 14 {
            let s = ((h1 >> 10) & 1) as u32;
            let imm6 = (h1 & 0x003F) as u32;
            let j1 = ((h2 >> 13) & 1) as u32;
            let j2 = ((h2 >> 11) & 1) as u32;
            let imm11 = (h2 & 0x07FF) as u32;
            let raw_imm = (s << 20) | (j2 << 19) | (j1 << 18) | (imm6 << 12) | (imm11 << 1);
            let offset = sign_extend(raw_imm, 21);
            let target = ((addr as i64) + 4 + offset) as u64 & !1;
            let mnem = match cond {
                0 => "beq.w",
                1 => "bne.w",
                2 => "bcs.w",
                3 => "bcc.w",
                4 => "bmi.w",
                5 => "bpl.w",
                6 => "bvs.w",
                7 => "bvc.w",
                8 => "bhi.w",
                9 => "bls.w",
                10 => "bge.w",
                11 => "blt.w",
                12 => "bgt.w",
                13 => "ble.w",
                _ => "b.w",
            };
            return (mnem, annotate_target(target, symbols), false, false);
        }
    }

    // PUSH.W / POP.W
    if h1 == 0xE92D {
        return ("push.w", format_reglist(h2), false, false);
    }
    if h1 == 0xE8BD {
        let is_ret = (h2 & (1 << 15)) != 0;
        return ("pop.w", format_reglist(h2), false, is_ret);
    }

    // MOVW / MOVT (T3 / T1)
    if (h1 & 0xFBF0) == 0xF240 && (h2 & 0x8000) == 0 {
        let i = ((h1 >> 10) & 1) as u32;
        let imm4 = (h1 & 0x0F) as u32;
        let imm3 = ((h2 >> 12) & 0x07) as u32;
        let rd = (h2 >> 8) & 0x0F;
        let imm8 = (h2 & 0xFF) as u32;
        let imm16 = (imm4 << 12) | (i << 11) | (imm3 << 8) | imm8;
        return ("movw", format!("{}, #0x{imm16:x}", reg_name(rd)), false, false);
    }
    if (h1 & 0xFBF0) == 0xF2C0 && (h2 & 0x8000) == 0 {
        let i = ((h1 >> 10) & 1) as u32;
        let imm4 = (h1 & 0x0F) as u32;
        let imm3 = ((h2 >> 12) & 0x07) as u32;
        let rd = (h2 >> 8) & 0x0F;
        let imm8 = (h2 & 0xFF) as u32;
        let imm16 = (imm4 << 12) | (i << 11) | (imm3 << 8) | imm8;
        return ("movt", format!("{}, #0x{imm16:x}", reg_name(rd)), false, false);
    }

    // LDR.W / STR.W imm12
    if (h1 & 0xFFF0) == 0xF8D0 {
        let rn = h1 & 0x0F;
        let rt = (h2 >> 12) & 0x0F;
        let imm12 = h2 & 0x0FFF;
        return ("ldr.w", format!("{}, [{}, #{}]", reg_name(rt), reg_name(rn), imm12), false, false);
    }
    if (h1 & 0xFFF0) == 0xF8C0 {
        let rn = h1 & 0x0F;
        let rt = (h2 >> 12) & 0x0F;
        let imm12 = h2 & 0x0FFF;
        return ("str.w", format!("{}, [{}, #{}]", reg_name(rt), reg_name(rn), imm12), false, false);
    }

    // VLDR / VSTR (single-precision FPU common patterns)
    if (h1 & 0xFF30) == 0xED10 && (h2 & 0x0F00) == 0x0A00 {
        let u = (h1 >> 7) & 1;
        let d = (h1 >> 6) & 1;
        let rn = h1 & 0x0F;
        let vd = ((h2 >> 12) & 0x0F) * 2 + d;
        let imm = (h2 & 0xFF) * 4;
        let sign = if u == 1 { "" } else { "-" };
        return ("vldr", format!("s{vd}, [{}, #{sign}{imm}]", reg_name(rn)), false, false);
    }
    if (h1 & 0xFF30) == 0xED00 && (h2 & 0x0F00) == 0x0A00 {
        let u = (h1 >> 7) & 1;
        let d = (h1 >> 6) & 1;
        let rn = h1 & 0x0F;
        let vd = ((h2 >> 12) & 0x0F) * 2 + d;
        let imm = (h2 & 0xFF) * 4;
        let sign = if u == 1 { "" } else { "-" };
        return ("vstr", format!("s{vd}, [{}, #{sign}{imm}]", reg_name(rn)), false, false);
    }

    (".word", format!("0x{:04x}{:04x}", bytes_op.0, bytes_op.1), false, false)
}

fn decode_thumb16(addr: u64, h: u16, symbols: Option<&SymbolIndex>) -> (&'static str, String, bool, bool) {
    // Hints / Misc 16-bit
    match h {
        0xBF00 => return ("nop", String::new(), false, false),
        0xBF10 => return ("yield", String::new(), false, false),
        0xBF20 => return ("wfe", String::new(), false, false),
        0xBF30 => return ("wfi", String::new(), false, false),
        0xBF40 => return ("sev", String::new(), false, false),
        0x4770 => return ("bx", "lr".into(), false, true),
        _ => {}
    }

    // BKPT / SVC
    if (h & 0xFF00) == 0xBE00 {
        return ("bkpt", format!("#{}", h & 0xFF), false, false);
    }
    if (h & 0xFF00) == 0xDF00 {
        return ("svc", format!("#{}", h & 0xFF), false, false);
    }

    // IT block
    if (h & 0xFF00) == 0xBF00 && (h & 0x0F) != 0 {
        let cond = ((h >> 4) & 0x0F) as usize;
        return ("it", COND_NAMES[cond].to_string(), false, false);
    }

    // PUSH / POP
    if (h & 0xFE00) == 0xB400 {
        let m = ((h >> 8) & 1) << 14;
        return ("push", format_reglist((h & 0xFF) | m), false, false);
    }
    if (h & 0xFE00) == 0xBC00 {
        let p = (h >> 8) & 1;
        let is_ret = p == 1;
        return ("pop", format_reglist((h & 0xFF) | (p << 15)), false, is_ret);
    }

    // ADD/SUB SP, #imm7*4
    if (h & 0xFF80) == 0xB000 {
        return ("add", format!("sp, #{}", (h & 0x7F) * 4), false, false);
    }
    if (h & 0xFF80) == 0xB080 {
        return ("sub", format!("sp, #{}", (h & 0x7F) * 4), false, false);
    }

    // ADD Rd, SP, #imm8*4
    if (h & 0xF800) == 0xA800 {
        let rd = (h >> 8) & 7;
        return ("add", format!("{}, sp, #{}", reg_name(rd), (h & 0xFF) * 4), false, false);
    }

    // ADR Rd, label
    if (h & 0xF800) == 0xA000 {
        let rd = (h >> 8) & 7;
        let target = ((addr + 4) & !3) + ((h & 0xFF) as u64) * 4;
        return ("adr", format!("{}, {}", reg_name(rd), annotate_target(target, symbols)), false, false);
    }

    // CBZ / CBNZ
    if (h & 0xF500) == 0xB100 {
        let op = if (h & 0x0800) != 0 { "cbnz" } else { "cbz" };
        let rn = h & 7;
        let imm = (((h >> 9) & 1) << 6) | (((h >> 3) & 0x1F) << 1);
        let target = addr + 4 + imm as u64;
        return (op, format!("{}, {}", reg_name(rn), annotate_target(target, symbols)), false, false);
    }

    // BX / BLX Rm
    if (h & 0xFF80) == 0x4700 {
        let rm = (h >> 3) & 0x0F;
        return ("bx", reg_name(rm).into(), false, rm == 14);
    }
    if (h & 0xFF80) == 0x4780 {
        let rm = (h >> 3) & 0x0F;
        return ("blx", reg_name(rm).into(), true, false);
    }

    // Unconditional B imm11
    if (h & 0xF800) == 0xE000 {
        let off = sign_extend(((h & 0x07FF) as u32) << 1, 12);
        let target = ((addr as i64) + 4 + off) as u64 & !1;
        return ("b", annotate_target(target, symbols), false, false);
    }

    // Conditional B<cond> imm8
    if (h & 0xF000) == 0xD000 {
        let cond = ((h >> 8) & 0x0F) as usize;
        if cond < 14 {
            let off = sign_extend(((h & 0xFF) as u32) << 1, 9);
            let target = ((addr as i64) + 4 + off) as u64 & !1;
            let mnem = match cond {
                0 => "beq",
                1 => "bne",
                2 => "bcs",
                3 => "bcc",
                4 => "bmi",
                5 => "bpl",
                6 => "bvs",
                7 => "bvc",
                8 => "bhi",
                9 => "bls",
                10 => "bge",
                11 => "blt",
                12 => "bgt",
                13 => "ble",
                _ => "b",
            };
            return (mnem, annotate_target(target, symbols), false, false);
        }
    }

    // MOVS / CMP / ADDS / SUBS Rd, #imm8
    if (h & 0xE000) == 0x2000 {
        let rd = (h >> 8) & 7;
        let imm = h & 0xFF;
        let op = match (h >> 11) & 3 {
            0 => "movs",
            1 => "cmp",
            2 => "adds",
            _ => "subs",
        };
        return (op, format!("{}, #{imm}", reg_name(rd)), false, false);
    }

    // Shift immediate: LSLS / LSRS / ASRS
    if (h & 0xF800) == 0x0000 || (h & 0xF800) == 0x0800 || (h & 0xF800) == 0x1000 {
        let rd = h & 7;
        let rm = (h >> 3) & 7;
        let imm5 = (h >> 6) & 0x1F;
        let op = match (h >> 11) & 3 {
            0 => "lsls",
            1 => "lsrs",
            _ => "asrs",
        };
        return (op, format!("{}, {}, #{imm5}", reg_name(rd), reg_name(rm)), false, false);
    }

    // ADD/SUB register / 3-bit imm
    if (h & 0xF800) == 0x1800 {
        let rd = h & 7;
        let rn = (h >> 3) & 7;
        let rm_imm = (h >> 6) & 7;
        let op = if (h & 0x0200) != 0 { "subs" } else { "adds" };
        if (h & 0x0400) != 0 {
            return (op, format!("{}, {}, #{rm_imm}", reg_name(rd), reg_name(rn)), false, false);
        }
        return (op, format!("{}, {}, {}", reg_name(rd), reg_name(rn), reg_name(rm_imm)), false, false);
    }

    // Special data instructions: ADD/CMP/MOV high registers
    if (h & 0xFC00) == 0x4400 {
        let op = (h >> 8) & 3;
        let rd = ((h >> 4) & 8) | (h & 7);
        let rm = (h >> 3) & 0x0F;
        let mnem = match op {
            0 => "add",
            1 => "cmp",
            2 => "mov",
            _ => "bx",
        };
        return (mnem, format!("{}, {}", reg_name(rd), reg_name(rm)), false, false);
    }

    // Data processing register (ANDS, EORS, ..., MULS, MVNS)
    if (h & 0xFC00) == 0x4000 {
        let op = (h >> 6) & 0x0F;
        let rd = h & 7;
        let rm = (h >> 3) & 7;
        let mnem = match op {
            0 => "ands",
            1 => "eors",
            2 => "lsls",
            3 => "lsrs",
            4 => "asrs",
            5 => "adcs",
            6 => "sbcs",
            7 => "rors",
            8 => "tst",
            9 => "rsbs",
            10 => "cmp",
            11 => "cmn",
            12 => "orrs",
            13 => "muls",
            14 => "bics",
            _ => "mvns",
        };
        return (mnem, format!("{}, {}", reg_name(rd), reg_name(rm)), false, false);
    }

    // LDR literal (PC-relative)
    if (h & 0xF800) == 0x4800 {
        let rt = (h >> 8) & 7;
        let target = ((addr + 4) & !3) + ((h & 0xFF) as u64) * 4;
        return ("ldr", format!("{}, [pc, #{}] ; 0x{target:08x}", reg_name(rt), (h & 0xFF) * 4), false, false);
    }

    // LDR/STR SP-relative
    if (h & 0xF000) == 0x9000 {
        let rt = (h >> 8) & 7;
        let imm = (h & 0xFF) * 4;
        let op = if (h & 0x0800) != 0 { "ldr" } else { "str" };
        return (op, format!("{}, [sp, #{imm}]", reg_name(rt)), false, false);
    }

    // LDR/STR imm5*4
    if (h & 0xE000) == 0x6000 {
        let rt = h & 7;
        let rn = (h >> 3) & 7;
        let imm = ((h >> 6) & 0x1F) * 4;
        let op = if (h & 0x0800) != 0 { "ldr" } else { "str" };
        return (op, format!("{}, [{}, #{imm}]", reg_name(rt), reg_name(rn)), false, false);
    }

    // LDRB/STRB imm5
    if (h & 0xE000) == 0x7000 {
        let rt = h & 7;
        let rn = (h >> 3) & 7;
        let imm = (h >> 6) & 0x1F;
        let op = if (h & 0x0800) != 0 { "ldrb" } else { "strb" };
        return (op, format!("{}, [{}, #{imm}]", reg_name(rt), reg_name(rn)), false, false);
    }

    // LDRH/STRH imm5*2
    if (h & 0xE000) == 0x8000 {
        let rt = h & 7;
        let rn = (h >> 3) & 7;
        let imm = ((h >> 6) & 0x1F) * 2;
        let op = if (h & 0x0800) != 0 { "ldrh" } else { "strh" };
        return (op, format!("{}, [{}, #{imm}]", reg_name(rt), reg_name(rn)), false, false);
    }

    (".short", format!("0x{h:04x}"), false, false)
}

pub fn decode_thumb_instruction(
    addr: u64,
    bytes: &[u8],
    symbols: Option<&SymbolIndex>,
) -> Option<DisasmInstruction> {
    if bytes.len() < 2 {
        return None;
    }
    let h1 = u16::from_le_bytes([bytes[0], bytes[1]]);
    let (size, bytes_hex, mnemonic, operands, is_call, is_return) = if is_thumb32(h1) && bytes.len() >= 4 {
        let h2 = u16::from_le_bytes([bytes[2], bytes[3]]);
        let (m, o, c, r) = decode_thumb32(addr, h1, h2, symbols);
        (
            4u8,
            format!("{:02x} {:02x} {:02x} {:02x}", bytes[0], bytes[1], bytes[2], bytes[3]),
            m,
            o,
            c,
            r,
        )
    } else {
        let (m, o, c, r) = decode_thumb16(addr, h1, symbols);
        (
            2u8,
            format!("{:02x} {:02x}", bytes[0], bytes[1]),
            m,
            o,
            c,
            r,
        )
    };

    let (symbol, file, line) = if let Some(sym_idx) = symbols {
        let sym = sym_idx
            .functions
            .iter()
            .find(|f| f.address == addr)
            .map(|f| f.name.clone());
        let loc = sym_idx.resolve_address_to_line(addr);
        (sym, loc.as_ref().map(|l| l.file.clone()), loc.map(|l| l.line))
    } else {
        (None, None, None)
    };

    Some(DisasmInstruction {
        address: addr,
        bytes_hex,
        size,
        mnemonic: mnemonic.to_string(),
        operands,
        symbol,
        file,
        line,
        is_call,
        is_return,
    })
}

pub fn disassemble_bytes(
    base_addr: u64,
    bytes: &[u8],
    max_insns: usize,
    symbols: &SymbolIndex,
) -> Vec<DisasmInstruction> {
    let mut out = Vec::new();
    let mut off = 0usize;
    while off + 2 <= bytes.len() && out.len() < max_insns {
        let addr = base_addr.saturating_add(off as u64);
        let Some(insn) = decode_thumb_instruction(addr, &bytes[off..], Some(symbols)) else {
            break;
        };
        let step = insn.size as usize;
        out.push(insn);
        off += step;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_common_thumb_and_thumb2_instructions() {
        let push = decode_thumb_instruction(0x0800_0240, &[0x80, 0xB5], None).unwrap();
        assert_eq!(push.mnemonic, "push");
        assert_eq!(push.operands, "{r7, lr}");
        assert!(!push.is_return);

        let pop_pc = decode_thumb_instruction(0x0800_024A, &[0x80, 0xBD], None).unwrap();
        assert_eq!(pop_pc.mnemonic, "pop");
        assert_eq!(pop_pc.operands, "{r7, pc}");
        assert!(pop_pc.is_return);

        let nop_w = decode_thumb_instruction(0x0800_0200, &[0xAF, 0xF3, 0x00, 0x80], None).unwrap();
        assert_eq!(nop_w.mnemonic, "nop.w");
        assert_eq!(nop_w.size, 4);

        // BL from 0x0800_0204 to 0x0800_0240 (offset = +0x38 = +56 = 28*2)
        let bl = decode_thumb_instruction(0x0800_0204, &[0x00, 0xF0, 0x1C, 0xF8], None).unwrap();
        assert_eq!(bl.mnemonic, "bl");
        assert!(bl.is_call);
        assert!(bl.operands.contains("0x08000240"));

        let bx_lr = decode_thumb_instruction(0x0800_0100, &[0x70, 0x47], None).unwrap();
        assert_eq!(bx_lr.mnemonic, "bx");
        assert!(bx_lr.is_return);

        let sub_sp = decode_thumb_instruction(0x0800_0172, &[0x82, 0xB0], None).unwrap();
        assert_eq!(sub_sp.mnemonic, "sub");
        assert_eq!(sub_sp.operands, "sp, #8");

        let add_sp = decode_thumb_instruction(0x0800_017E, &[0x02, 0xB0], None).unwrap();
        assert_eq!(add_sp.mnemonic, "add");
        assert_eq!(add_sp.operands, "sp, #8");

        let movs = decode_thumb_instruction(0x0800_0178, &[0x01, 0x20], None).unwrap();
        assert_eq!(movs.mnemonic, "movs");
        assert_eq!(movs.operands, "r0, #1");

        let str_r0 = decode_thumb_instruction(0x0800_017A, &[0x38, 0x60], None).unwrap();
        assert_eq!(str_r0.mnemonic, "str");
        assert_eq!(str_r0.operands, "r0, [r7, #0]");
    }
}
