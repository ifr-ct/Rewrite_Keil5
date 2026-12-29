//! On-target position-independent Thumb-1 IEEE 802.3 CRC32 verification stub.
//!
//! Works across ARM Cortex-M0/M0+/M3/M4/M7/M33 with zero stack usage.
//! Calling convention:
//! - `r0`: start address in target memory
//! - `r1`: byte length
//! - `r2`: initial CRC state (`0xFFFF_FFFF`)
//! - `lr`: `bkpt_addr | 1` (pointing at `0xBE00_BE00`)
//! - `pc`: `stub_addr` (`bkpt_addr + 4`)
//! - `xPSR`: `0x0100_0000` (Thumb bit set)
//! Returns `r0 = ~crc` (identical to `crc32fast::hash`).

#[cfg(feature = "probe-rs-backend")]
use mcu_engine::{ErrorCode, FailureStage, McuError, McuResult};

pub const BKPT_HEADER_WORD: u32 = 0xBE00_BE00;

/// 36-byte pure Thumb-1 CRC32-IEEE routine followed by the reflected polynomial `0xEDB88320`.
pub const CRC32_THUMB_STUB: [u8; 36] = [
    // 0x00: ldr r5, [pc, #28]   (loads 0xEDB88320 from offset 0x20)
    0x07, 0x4d,
    // 0x02: cmp r1, #0
    0x00, 0x29,
    // 0x04: beq 0x1c
    0x0a, 0xd0,
    // 0x06: ldrb r3, [r0, #0]
    0x03, 0x78,
    // 0x08: adds r0, r0, #1
    0x40, 0x1c,
    // 0x0a: eors r2, r3
    0x5a, 0x40,
    // 0x0c: movs r4, #8
    0x08, 0x24,
    // 0x0e: lsrs r2, r2, #1
    0x52, 0x08,
    // 0x10: bcc 0x14
    0x00, 0xd3,
    // 0x12: eors r2, r5
    0x6a, 0x40,
    // 0x14: subs r4, #1
    0x01, 0x3c,
    // 0x16: bne 0x0e
    0xfa, 0xd1,
    // 0x18: subs r1, #1
    0x01, 0x39,
    // 0x1a: bne 0x06
    0xf4, 0xd1,
    // 0x1c: mvns r0, r2
    0xd0, 0x43,
    // 0x1e: bx lr
    0x70, 0x47,
    // 0x20: .word 0xEDB88320
    0x20, 0x83, 0xb8, 0xed,
];

/// Returns `[BKPT_HEADER_WORD, ...CRC32_THUMB_STUB as LE u32 words]` (10 words / 40 bytes).
/// Place at `ram_base`, set `LR = ram_base | 1`, `PC = ram_base + 4`.
pub fn build_crc32_ram_image() -> Vec<u32> {
    let mut words = Vec::with_capacity(10);
    words.push(BKPT_HEADER_WORD);
    for chunk in CRC32_THUMB_STUB.chunks_exact(4) {
        words.push(u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
    }
    words
}

/// Verifies flash segments by executing `CRC32_THUMB_STUB` on the target ARM core via `probe-rs`.
/// Returns `Ok(true)` if all segments matched, `Ok(false)` if target is not ARM or lacks suitable RAM
/// (so caller should fall back to `probe-rs` readback verification), or `Err(...)` on CRC mismatch / IO error.
#[cfg(feature = "probe-rs-backend")]
pub fn verify_flash_segments_crc32_probe_rs(
    session: &mut probe_rs::Session,
    segments: &[(u64, &[u8])],
    preferred_ram: Option<u64>,
) -> McuResult<bool> {
    use probe_rs::config::MemoryRegion;
    use probe_rs::{Architecture, MemoryInterface};
    use std::time::{Duration, Instant};

    if session.target().architecture() != Architecture::Arm {
        return Ok(false);
    }

    let ram_base = {
        let map = &session.target().memory_map;
        let preferred = preferred_ram.and_then(|addr| {
            map.iter().find_map(|r| match r {
                MemoryRegion::Ram(ram)
                    if ram.range.start <= addr
                        && ram.range.end.saturating_sub(addr) >= 64
                        && addr <= u32::MAX as u64 =>
                {
                    Some(addr & !3)
                }
                _ => None,
            })
        });
        preferred.or_else(|| {
            map.iter()
                .filter_map(|r| match r {
                    MemoryRegion::Ram(ram)
                        if ram.range.end.saturating_sub(ram.range.start) >= 64
                            && ram.range.start <= u32::MAX as u64 =>
                    {
                        Some((ram.range.start & !3, ram.range.end - ram.range.start))
                    }
                    _ => None,
                })
                .max_by_key(|(_, sz)| *sz)
                .map(|(start, _)| start)
        })
    };

    let Some(ram_base) = ram_base else {
        return Ok(false);
    };

    let image = build_crc32_ram_image();
    let mut core = session.core(0).map_err(|e| {
        McuError::new(
            ErrorCode::ProbeDisconnected,
            FailureStage::FlashApply,
            format!("CRC32 verify core access failed: {e}"),
            false,
            "Check probe connection.",
        )
    })?;

    if !core.core_halted().unwrap_or(false) {
        core.halt(Duration::from_millis(500)).map_err(|e| {
            McuError::new(
                ErrorCode::ProbeDisconnected,
                FailureStage::FlashApply,
                format!("CRC32 verify halt failed: {e}"),
                false,
                "Check target state.",
            )
        })?;
    }

    core.write_32(ram_base, &image).map_err(|e| {
        McuError::new(
            ErrorCode::IoError,
            FailureStage::FlashApply,
            format!("CRC32 stub upload failed @ 0x{ram_base:08x}: {e}"),
            false,
            "Verify work RAM address.",
        )
    })?;

    let mut readback = vec![0u32; image.len()];
    core.read_32(ram_base, &mut readback).map_err(|e| {
        McuError::new(
            ErrorCode::IoError,
            FailureStage::FlashApply,
            format!("CRC32 stub readback failed @ 0x{ram_base:08x}: {e}"),
            false,
            "Verify work RAM address.",
        )
    })?;
    if readback != image {
        return Ok(false);
    }

    let regs = core.registers();
    let r0_reg: probe_rs::RegisterId = regs.core_register(0).into();
    let r1_reg: probe_rs::RegisterId = regs.core_register(1).into();
    let r2_reg: probe_rs::RegisterId = regs.core_register(2).into();
    let lr_reg: probe_rs::RegisterId = core.return_address().into();
    let pc_reg: probe_rs::RegisterId = core.program_counter().into();
    let psr_reg: probe_rs::RegisterId = regs.psr().map(Into::into).unwrap_or(probe_rs::RegisterId(16));

    for &(addr, bytes) in segments {
        if bytes.is_empty() {
            continue;
        }
        if addr > u32::MAX as u64 {
            return Ok(false);
        }
        let expected = crc32fast::hash(bytes);
        let len_u32 = bytes.len() as u32;
        core.write_core_reg(r0_reg, addr as u32)
            .and_then(|_| core.write_core_reg(r1_reg, len_u32))
            .and_then(|_| core.write_core_reg(r2_reg, 0xFFFF_FFFFu32))
            .and_then(|_| core.write_core_reg(lr_reg, (ram_base as u32) | 1))
            .and_then(|_| core.write_core_reg(pc_reg, (ram_base as u32) + 4))
            .and_then(|_| core.write_core_reg(psr_reg, 0x0100_0000u32))
            .map_err(|e| {
                McuError::new(
                    ErrorCode::IoError,
                    FailureStage::FlashApply,
                    format!("CRC32 register setup failed: {e}"),
                    false,
                    "Check target core connection.",
                )
            })?;

        core.run().map_err(|e| {
            McuError::new(
                ErrorCode::IoError,
                FailureStage::FlashApply,
                format!("CRC32 stub run failed: {e}"),
                false,
                "Check target state.",
            )
        })?;

        let start = Instant::now();
        let timeout = Duration::from_millis(5000);
        loop {
            if core.core_halted().map_err(|e| {
                McuError::new(
                    ErrorCode::ProbeDisconnected,
                    FailureStage::FlashApply,
                    format!("CRC32 poll failed: {e}"),
                    false,
                    "Check probe connection.",
                )
            })? {
                break;
            }
            if start.elapsed() >= timeout {
                let _ = core.halt(Duration::from_millis(200));
                return Err(McuError::new(
                    ErrorCode::IoError,
                    FailureStage::FlashApply,
                    format!("On-target CRC32 verification timed out at 0x{addr:08x} ({len_u32}B)."),
                    false,
                    "Check target clock/RAM or disable fast verify.",
                ));
            }
            std::thread::sleep(Duration::from_millis(1));
        }

        let actual: u32 = core.read_core_reg(r0_reg).map_err(|e| {
            McuError::new(
                ErrorCode::IoError,
                FailureStage::FlashApply,
                format!("CRC32 result read failed: {e}"),
                false,
                "Check probe connection.",
            )
        })?;

        if actual != expected {
            return Err(McuError::new(
                ErrorCode::IoError,
                FailureStage::FlashApply,
                format!(
                    "Flash CRC32 verification mismatch at 0x{addr:08x} ({}B): expected 0x{expected:08x}, got 0x{actual:08x}",
                    bytes.len()
                ),
                false,
                "Re-flash or check target flash protection/power.",
            ));
        }
    }

    Ok(true)
}

/// Extracts loadable flash segment `(lma_addr, bytes)` pairs inside `[flash_start, flash_end)`
/// from an ELF32/ELF64 image using `PT_LOAD` program headers (handles Keil `.axf` LMA properly).
#[cfg(feature = "probe-rs-backend")]
pub fn extract_elf_flash_segments(
    elf_bytes: &[u8],
    flash_start: u64,
    flash_end: u64,
) -> McuResult<Vec<(u64, Vec<u8>)>> {
    use object::elf::PT_LOAD;
    use object::read::elf::{ElfFile32, ProgramHeader};
    use object::Endianness;

    let elf = ElfFile32::<Endianness>::parse(elf_bytes).map_err(|e| {
        McuError::new(
            ErrorCode::InvalidInput,
            FailureStage::FlashApply,
            format!("ELF32 parse error: {e}"),
            false,
            "Provide a valid ARM ELF/AXF image.",
        )
    })?;
    let endian = elf.endian();
    let mut out = Vec::new();
    for ph in elf.elf_program_headers() {
        if ph.p_type(endian) != PT_LOAD {
            continue;
        }
        let filesz = ph.p_filesz(endian) as usize;
        if filesz == 0 {
            continue;
        }
        let paddr = ph.p_paddr(endian) as u64;
        if paddr >= flash_start && paddr < flash_end {
            let off = ph.p_offset(endian) as usize;
            let end = off.saturating_add(filesz);
            if end <= elf_bytes.len() {
                out.push((paddr, elf_bytes[off..end].to_vec()));
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Minimal Thumb-1 interpreter covering the exact instructions used by `CRC32_THUMB_STUB`.
    fn run_thumb1_crc32_stub(mem_base: u32, data: &[u8]) -> u32 {
        let mut r = [0u32; 16];
        r[0] = mem_base;
        r[1] = data.len() as u32;
        r[2] = 0xFFFF_FFFF;
        r[14] = 0xFFFF_0001; // sentinel LR
        let mut pc: u32 = 0;
        let mut c_flag = false;
        let mut z_flag = false;
        let mut steps = 0usize;
        let max_steps = 500 + data.len() * 120;

        loop {
            assert!(steps < max_steps, "stub exceeded step budget");
            steps += 1;
            let idx = pc as usize;
            let insn = u16::from_le_bytes([CRC32_THUMB_STUB[idx], CRC32_THUMB_STUB[idx + 1]]);
            let next_pc = pc + 2;

            if insn == 0x4770 {
                // bx lr
                break;
            } else if (insn & 0xF800) == 0x4800 {
                // ldr rt, [pc, #imm8*4]
                let rt = ((insn >> 8) & 7) as usize;
                let imm = ((insn & 0xFF) as u32) * 4;
                let base = (pc + 4) & !3;
                let ea = (base + imm) as usize;
                r[rt] = u32::from_le_bytes([
                    CRC32_THUMB_STUB[ea],
                    CRC32_THUMB_STUB[ea + 1],
                    CRC32_THUMB_STUB[ea + 2],
                    CRC32_THUMB_STUB[ea + 3],
                ]);
                pc = next_pc;
            } else if (insn & 0xF800) == 0x2800 {
                // cmp rn, #imm8
                let rn = ((insn >> 8) & 7) as usize;
                let imm = (insn & 0xFF) as u32;
                let res = r[rn].wrapping_sub(imm);
                z_flag = res == 0;
                c_flag = r[rn] >= imm;
                pc = next_pc;
            } else if (insn & 0xF800) == 0x2000 {
                // movs rd, #imm8
                let rd = ((insn >> 8) & 7) as usize;
                r[rd] = (insn & 0xFF) as u32;
                z_flag = r[rd] == 0;
                pc = next_pc;
            } else if (insn & 0xF800) == 0x7800 {
                // ldrb rt, [rn, #imm5]
                let rt = (insn & 7) as usize;
                let rn = ((insn >> 3) & 7) as usize;
                let imm = ((insn >> 6) & 0x1F) as u32;
                let addr = r[rn] + imm;
                r[rt] = data[(addr - mem_base) as usize] as u32;
                pc = next_pc;
            } else if (insn & 0xFE00) == 0x1C00 {
                // adds rd, rn, #imm3
                let rd = (insn & 7) as usize;
                let rn = ((insn >> 3) & 7) as usize;
                let imm = ((insn >> 6) & 7) as u32;
                let (res, carry) = r[rn].overflowing_add(imm);
                r[rd] = res;
                c_flag = carry;
                z_flag = res == 0;
                pc = next_pc;
            } else if (insn & 0xF800) == 0x3800 {
                // subs rdn, #imm8
                let rdn = ((insn >> 8) & 7) as usize;
                let imm = (insn & 0xFF) as u32;
                let prev = r[rdn];
                let res = prev.wrapping_sub(imm);
                r[rdn] = res;
                c_flag = prev >= imm;
                z_flag = res == 0;
                pc = next_pc;
            } else if (insn & 0xFFC0) == 0x4040 {
                // eors rdn, rm
                let rdn = (insn & 7) as usize;
                let rm = ((insn >> 3) & 7) as usize;
                r[rdn] ^= r[rm];
                z_flag = r[rdn] == 0;
                pc = next_pc;
            } else if (insn & 0xFFC0) == 0x43C0 {
                // mvns rd, rm
                let rd = (insn & 7) as usize;
                let rm = ((insn >> 3) & 7) as usize;
                r[rd] = !r[rm];
                z_flag = r[rd] == 0;
                pc = next_pc;
            } else if (insn & 0xF800) == 0x0800 {
                // lsrs rd, rm, #imm5
                let rd = (insn & 7) as usize;
                let rm = ((insn >> 3) & 7) as usize;
                let imm = ((insn >> 6) & 0x1F) as u32;
                c_flag = ((r[rm] >> (imm - 1)) & 1) != 0;
                r[rd] = r[rm] >> imm;
                z_flag = r[rd] == 0;
                pc = next_pc;
            } else if (insn & 0xF000) == 0xD000 {
                // conditional branch B<cond>
                let cond = (insn >> 8) & 0xF;
                let off = (insn & 0xFF) as i8 as i32 * 2;
                let take = match cond {
                    0x0 => z_flag,  // BEQ
                    0x1 => !z_flag, // BNE
                    0x3 => !c_flag, // BCC
                    other => panic!("unsupported cond {other:#x}"),
                };
                if take {
                    pc = ((pc + 4) as i32 + off) as u32;
                } else {
                    pc = next_pc;
                }
            } else {
                panic!("unsupported Thumb-1 insn {insn:#06x} at pc={pc:#x}");
            }
        }
        r[0]
    }

    #[test]
    fn thumb1_crc32_matches_crc32fast_vectors() {
        assert_eq!(build_crc32_ram_image().len(), 10);
        assert_eq!(run_thumb1_crc32_stub(0x0800_0000, b""), crc32fast::hash(b""));
        let check = run_thumb1_crc32_stub(0x0800_0000, b"123456789");
        assert_eq!(check, 0xCBF4_3926);
        assert_eq!(check, crc32fast::hash(b"123456789"));
        for b in [0x00u8, 0x01, 0x55, 0xAA, 0xFF] {
            let slice = [b];
            assert_eq!(run_thumb1_crc32_stub(0x0800_1234, &slice), crc32fast::hash(&slice));
        }
        let mut state: u32 = 0x1234_5678;
        let mut buf = vec![0u8; 4096];
        for byte in &mut buf {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            *byte = (state >> 24) as u8;
        }
        assert_eq!(run_thumb1_crc32_stub(0x0800_0000, &buf), crc32fast::hash(&buf));
    }
}
