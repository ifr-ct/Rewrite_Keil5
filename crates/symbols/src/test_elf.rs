use gimli::write::{
    Address, AttributeValue as WriteAttr, CallFrameInstruction, CommonInformationEntry,
    DwarfUnit, Expression, FrameDescriptionEntry, FrameTable, LineProgram, LineString, Sections,
    UnitEntryId,
};
use gimli::{Encoding, Format, LineEncoding, Register, RunTimeEndian};
use object::write::{Object, SectionId, StandardSection, Symbol, SymbolSection};
use object::{Architecture, BinaryFormat, Endianness, SectionKind, SymbolFlags, SymbolKind, SymbolScope};

pub const DEMO_TEXT_BASE: u64 = 0x0800_0000;
pub const DEMO_RESET_ADDR: u64 = 0x0800_0100;
pub const DEMO_MAIN_ADDR: u64 = 0x0800_0170;
pub const DEMO_CTRL_STEP_ADDR: u64 = 0x0800_0200;
pub const DEMO_HELPER_CLAMP_ADDR: u64 = 0x0800_0240;

pub const DEMO_BUILD_ID_ADDR: u64 = 0x0800_1000;
pub const DEMO_LIVE_BASE: u64 = 0x3000_0000;
pub const DEMO_CTRL_STRUCT_ADDR: u64 = 0x3000_0040;
pub const DEMO_COOP_BUF_ADDR: u64 = 0x3000_0100;
pub const DEMO_RING_BUF_ADDR: u64 = 0x3000_0200;
pub const DEMO_SCATTER_A_ADDR: u64 = 0x2000_0000;
pub const DEMO_SCATTER_B_ADDR: u64 = 0x2000_0400;

/// Shared Thumb-2 Flash image starting at `DEMO_TEXT_BASE` (`0x0800_0000`).
pub fn demo_text_image() -> Vec<u8> {
    let mut img = vec![0u8; 0x260];
    let put_u16 = |buf: &mut [u8], addr: u64, val: u16| {
        let off = (addr - DEMO_TEXT_BASE) as usize;
        buf[off..off + 2].copy_from_slice(&val.to_le_bytes());
    };

    // Reset_Handler @ 0x0800_0100
    put_u16(&mut img, 0x0800_0100, 0xF000); // BL main
    put_u16(&mut img, 0x0800_0102, 0xF836);
    put_u16(&mut img, 0x0800_0104, 0xE7FE); // B .

    // main @ 0x0800_0170
    put_u16(&mut img, 0x0800_0170, 0xB580); // PUSH {r7, lr}
    put_u16(&mut img, 0x0800_0172, 0xB082); // SUB sp, #8
    put_u16(&mut img, 0x0800_0174, 0xAF00); // ADD r7, sp, #0
    put_u16(&mut img, 0x0800_0176, 0xBF00); // NOP
    put_u16(&mut img, 0x0800_0178, 0x2001); // MOVS r0, #1
    put_u16(&mut img, 0x0800_017A, 0x6038); // STR r0, [r7, #0]
    put_u16(&mut img, 0x0800_017C, 0xF3AF); // NOP.W
    put_u16(&mut img, 0x0800_017E, 0x8000);
    put_u16(&mut img, 0x0800_0180, 0xF000); // BL control_step
    put_u16(&mut img, 0x0800_0182, 0xF83E);
    put_u16(&mut img, 0x0800_0184, 0xB002); // ADD sp, #8
    put_u16(&mut img, 0x0800_0186, 0xBD80); // POP {r7, pc}

    // control_step @ 0x0800_0200 (entered with sp = 0x2001_FFF0, frame pushed)
    put_u16(&mut img, 0x0800_0200, 0xF3AF); // NOP.W
    put_u16(&mut img, 0x0800_0202, 0x8000);
    put_u16(&mut img, 0x0800_0204, 0xF000); // BL helper_clamp
    put_u16(&mut img, 0x0800_0206, 0xF81C);
    put_u16(&mut img, 0x0800_0208, 0xF3AF); // NOP.W
    put_u16(&mut img, 0x0800_020A, 0x8000);
    put_u16(&mut img, 0x0800_020C, 0xB002); // ADD sp, #8
    put_u16(&mut img, 0x0800_020E, 0xBD80); // POP {r7, pc}

    // helper_clamp @ 0x0800_0240
    put_u16(&mut img, 0x0800_0240, 0xB580); // PUSH {r7, lr}
    put_u16(&mut img, 0x0800_0242, 0xB082); // SUB sp, #8
    put_u16(&mut img, 0x0800_0244, 0xAF00); // ADD r7, sp, #0
    put_u16(&mut img, 0x0800_0246, 0xBF00); // NOP
    put_u16(&mut img, 0x0800_0248, 0xB002); // ADD sp, #8
    put_u16(&mut img, 0x0800_024A, 0xBD80); // POP {r7, pc}

    img
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DemoCompiler {
    Gcc,
    ArmClang,
}

impl DemoCompiler {
    pub fn producer_str(self) -> &'static str {
        match self {
            Self::Gcc => "GNU C11 13.2.1 -mcpu=cortex-m7 -O0 -g",
            Self::ArmClang => "Arm Compiler for Embedded 6.21 -mcpu=cortex-m7 -O2 -g",
        }
    }
}

pub fn build_demo_elf(
    compiler: DemoCompiler,
    build_id_bytes: [u8; 16],
    include_live_section: bool,
) -> Vec<u8> {
    let mut obj = Object::new(BinaryFormat::Elf, Architecture::Arm, Endianness::Little);

    // .text section in Flash (with real Thumb-2 code for halted debug testing)
    let text_img = demo_text_image();
    let text_id = obj.add_section(Vec::new(), b".text".to_vec(), SectionKind::Text);
    obj.append_section_data(text_id, &text_img, 4);

    // Export function symbols (SymbolKind::Text)
    let text_syms = [
        ("Reset_Handler", DEMO_RESET_ADDR, 6u64),
        ("main", DEMO_MAIN_ADDR, 24u64),
        ("control_step", DEMO_CTRL_STEP_ADDR, 16u64),
        ("helper_clamp", DEMO_HELPER_CLAMP_ADDR, 12u64),
    ];
    for (name, addr, size) in text_syms {
        obj.add_symbol(Symbol {
            name: name.as_bytes().to_vec(),
            value: addr,
            size,
            kind: SymbolKind::Text,
            scope: SymbolScope::Linkage,
            weak: false,
            section: SymbolSection::Section(text_id),
            flags: SymbolFlags::None,
        });
    }

    // .live_id section in Flash RO
    let live_id_sec = obj.add_section(Vec::new(), b".live_id".to_vec(), SectionKind::ReadOnlyData);
    obj.append_section_data(live_id_sec, &build_id_bytes, 4);
    obj.add_symbol(Symbol {
        name: b"MCU_BUILD_ID".to_vec(),
        value: DEMO_BUILD_ID_ADDR,
        size: build_id_bytes.len() as u64,
        kind: SymbolKind::Data,
        scope: SymbolScope::Linkage,
        weak: false,
        section: SymbolSection::Section(live_id_sec),
        flags: SymbolFlags::None,
    });

    // .live section in non-cacheable D2 SRAM (or .bss when simulating non-shared layout)
    let live_sec_name: &[u8] = if include_live_section { b".live" } else { b".bss.live_cacheable" };
    let live_sec = obj.add_section(Vec::new(), live_sec_name.to_vec(), SectionKind::UninitializedData);
    obj.append_section_bss(live_sec, 0x0800, 4);

    // Separate .bss for scattered variables
    let bss_sec = obj.add_section(Vec::new(), b".bss".to_vec(), SectionKind::UninitializedData);
    obj.append_section_bss(bss_sec, 0x0500, 4);

    // Export symbols
    let live_syms = [
        ("tick", DEMO_LIVE_BASE),
        ("feedback", DEMO_LIVE_BASE + 4),
        ("output", DEMO_LIVE_BASE + 8),
        ("kp_shadow", DEMO_LIVE_BASE + 12),
        ("kp_used", DEMO_LIVE_BASE + 16),
        ("ki_shadow", DEMO_LIVE_BASE + 20),
        ("setpoint", DEMO_LIVE_BASE + 24),
        ("err_code", DEMO_LIVE_BASE + 28),
        ("ctrl", DEMO_CTRL_STRUCT_ADDR),
        ("coop_buf", DEMO_COOP_BUF_ADDR),
        ("ring_buf", DEMO_RING_BUF_ADDR),
    ];
    for (name, addr) in live_syms {
        obj.add_symbol(Symbol {
            name: name.as_bytes().to_vec(),
            value: addr,
            size: 4,
            kind: SymbolKind::Data,
            scope: SymbolScope::Linkage,
            weak: false,
            section: SymbolSection::Section(live_sec),
            flags: SymbolFlags::None,
        });
    }
    obj.add_symbol(Symbol {
        name: b"scatter_a".to_vec(),
        value: DEMO_SCATTER_A_ADDR,
        size: 4,
        kind: SymbolKind::Data,
        scope: SymbolScope::Linkage,
        weak: false,
        section: SymbolSection::Section(bss_sec),
        flags: SymbolFlags::None,
    });
    obj.add_symbol(Symbol {
        name: b"scatter_b".to_vec(),
        value: DEMO_SCATTER_B_ADDR,
        size: 4,
        kind: SymbolKind::Data,
        scope: SymbolScope::Linkage,
        weak: false,
        section: SymbolSection::Section(bss_sec),
        flags: SymbolFlags::None,
    });

    // Build DWARF v4 with two compilation units (for duplicate static symbol disambiguation)
    let encoding = Encoding {
        format: Format::Dwarf32,
        version: 4,
        address_size: 4,
    };
    let mut sections = Sections::new(gimli::write::EndianVec::new(RunTimeEndian::Little));

    // CU 1: control.c
    {
        let mut dwarf = DwarfUnit::new(encoding);
        let root = dwarf.unit.root();
        let cu = dwarf.unit.get_mut(root);
        cu.set(gimli::DW_AT_name, WriteAttr::String(b"control.c".to_vec()));
        cu.set(gimli::DW_AT_producer, WriteAttr::String(compiler.producer_str().as_bytes().to_vec()));
        let _ = LineEncoding::default();

        let u32_ty = add_base_type(&mut dwarf, "uint32_t", gimli::DW_ATE_unsigned, 4);
        let i32_ty = add_base_type(&mut dwarf, "int32_t", gimli::DW_ATE_signed, 4);
        let f32_ty = add_base_type(&mut dwarf, "float", gimli::DW_ATE_float, 4);
        let u16_ty = add_base_type(&mut dwarf, "uint16_t", gimli::DW_ATE_unsigned, 2);

        // typedef + volatile + const chain
        let gain_typedef = dwarf.unit.add(root, gimli::DW_TAG_typedef);
        let td = dwarf.unit.get_mut(gain_typedef);
        td.set(gimli::DW_AT_name, WriteAttr::String(b"gain_t".to_vec()));
        td.set(gimli::DW_AT_type, WriteAttr::UnitRef(f32_ty));

        let vol_gain = dwarf.unit.add(root, gimli::DW_TAG_volatile_type);
        dwarf.unit.get_mut(vol_gain).set(gimli::DW_AT_type, WriteAttr::UnitRef(gain_typedef));

        let const_f32 = dwarf.unit.add(root, gimli::DW_TAG_const_type);
        dwarf.unit.get_mut(const_f32).set(gimli::DW_AT_type, WriteAttr::UnitRef(f32_ty));

        let ptr_f32 = dwarf.unit.add(root, gimli::DW_TAG_pointer_type);
        let pe = dwarf.unit.get_mut(ptr_f32);
        pe.set(gimli::DW_AT_byte_size, WriteAttr::Data1(4));
        pe.set(gimli::DW_AT_type, WriteAttr::UnitRef(f32_ty));

        // 8 contiguous 32-bit variables in .live
        add_var_addr(&mut dwarf, "tick", u32_ty, DEMO_LIVE_BASE);
        add_var_addr(&mut dwarf, "feedback", f32_ty, DEMO_LIVE_BASE + 4);
        add_var_addr(&mut dwarf, "output", f32_ty, DEMO_LIVE_BASE + 8);
        add_var_addr(&mut dwarf, "kp_shadow", vol_gain, DEMO_LIVE_BASE + 12);
        add_var_addr(&mut dwarf, "kp_used", vol_gain, DEMO_LIVE_BASE + 16);
        add_var_addr(&mut dwarf, "ki_shadow", f32_ty, DEMO_LIVE_BASE + 20);
        add_var_addr(&mut dwarf, "setpoint", f32_ty, DEMO_LIVE_BASE + 24);
        add_var_addr(&mut dwarf, "err_code", i32_ty, DEMO_LIVE_BASE + 28);

        // Struct with normal + bitfield member
        let ctrl_struct = dwarf.unit.add(root, gimli::DW_TAG_structure_type);
        {
            let se = dwarf.unit.get_mut(ctrl_struct);
            se.set(gimli::DW_AT_name, WriteAttr::String(b"CtrlParams".to_vec()));
            se.set(gimli::DW_AT_byte_size, WriteAttr::Data1(12));
        }
        let m1 = dwarf.unit.add(ctrl_struct, gimli::DW_TAG_member);
        {
            let me = dwarf.unit.get_mut(m1);
            me.set(gimli::DW_AT_name, WriteAttr::String(b"kp_shadow".to_vec()));
            me.set(gimli::DW_AT_type, WriteAttr::UnitRef(f32_ty));
            me.set(gimli::DW_AT_data_member_location, WriteAttr::Data1(0));
        }
        let m2 = dwarf.unit.add(ctrl_struct, gimli::DW_TAG_member);
        {
            let me = dwarf.unit.get_mut(m2);
            me.set(gimli::DW_AT_name, WriteAttr::String(b"ki".to_vec()));
            me.set(gimli::DW_AT_type, WriteAttr::UnitRef(f32_ty));
            me.set(gimli::DW_AT_data_member_location, WriteAttr::Data1(4));
        }
        let m3 = dwarf.unit.add(ctrl_struct, gimli::DW_TAG_member);
        {
            let me = dwarf.unit.get_mut(m3);
            me.set(gimli::DW_AT_name, WriteAttr::String(b"bitfield_flags".to_vec()));
            me.set(gimli::DW_AT_type, WriteAttr::UnitRef(u32_ty));
            me.set(gimli::DW_AT_data_member_location, WriteAttr::Data1(8));
            me.set(gimli::DW_AT_bit_size, WriteAttr::Data1(3));
            me.set(gimli::DW_AT_bit_offset, WriteAttr::Data1(0));
        }
        add_var_addr(&mut dwarf, "ctrl", ctrl_struct, DEMO_CTRL_STRUCT_ADDR);

        // Scattered variables in .bss (cacheable RAM)
        add_var_addr(&mut dwarf, "scatter_a", u32_ty, DEMO_SCATTER_A_ADDR);
        add_var_addr(&mut dwarf, "scatter_b", u32_ty, DEMO_SCATTER_B_ADDR);

        // Read-only / non-tunable diagnostic cases
        add_var_addr(&mut dwarf, "const_gain", const_f32, DEMO_LIVE_BASE + 32);
        add_var_addr(&mut dwarf, "narrow_u16", u16_ty, DEMO_LIVE_BASE + 36);
        add_var_addr(&mut dwarf, "flash_param", f32_ty, DEMO_BUILD_ID_ADDR);
        add_var_addr(&mut dwarf, "ptr_var", ptr_f32, DEMO_LIVE_BASE + 40);
        add_var_addr(&mut dwarf, "dup_static", u32_ty, DEMO_LIVE_BASE + 44);

        // Optimized out (no DW_AT_location)
        let opt = dwarf.unit.add(root, gimli::DW_TAG_variable);
        {
            let e = dwarf.unit.get_mut(opt);
            e.set(gimli::DW_AT_name, WriteAttr::String(b"opt_out_var".to_vec()));
            e.set(gimli::DW_AT_type, WriteAttr::UnitRef(f32_ty));
        }

        // Register resident (DW_OP_reg0)
        let regv = dwarf.unit.add(root, gimli::DW_TAG_variable);
        {
            let e = dwarf.unit.get_mut(regv);
            e.set(gimli::DW_AT_name, WriteAttr::String(b"reg_var".to_vec()));
            e.set(gimli::DW_AT_type, WriteAttr::UnitRef(u32_ty));
            let mut expr = Expression::new();
            expr.op_reg(gimli::Register(0));
            e.set(gimli::DW_AT_location, WriteAttr::Exprloc(expr));
        }

        // Stack frame relative (DW_OP_fbreg -8)
        let stkv = dwarf.unit.add(root, gimli::DW_TAG_variable);
        {
            let e = dwarf.unit.get_mut(stkv);
            e.set(gimli::DW_AT_name, WriteAttr::String(b"stack_var".to_vec()));
            e.set(gimli::DW_AT_type, WriteAttr::UnitRef(i32_ty));
            let mut expr = Expression::new();
            expr.op_fbreg(-8);
            e.set(gimli::DW_AT_location, WriteAttr::Exprloc(expr));
        }

        // Subprograms + locals for call-stack unwinding & Locals view
        // helper_clamp @ 0x0800_0240..0x0800_024C -> uint32_t f(uint32_t)
        let sp_helper = add_subprogram(&mut dwarf, "helper_clamp", DEMO_HELPER_CLAMP_ADDR, 12, Some(u32_ty));
        add_local_reg(&mut dwarf, sp_helper, "in_val", u32_ty, 0, true);

        // control_step @ 0x0800_0200..0x0800_0210 -> void f()
        let sp_ctrl = add_subprogram(&mut dwarf, "control_step", DEMO_CTRL_STEP_ADDR, 16, None);
        add_local_fbreg(&mut dwarf, sp_ctrl, "err_val", f32_ty, -16, false);
        add_local_fbreg(&mut dwarf, sp_ctrl, "iter_cnt", u32_ty, -12, false);

        // main @ 0x0800_0170..0x0800_0188 -> int32_t f()
        let sp_main = add_subprogram(&mut dwarf, "main", DEMO_MAIN_ADDR, 24, Some(i32_ty));
        add_local_fbreg(&mut dwarf, sp_main, "loop_mode", u32_ty, -16, false);
        add_local_fbreg(&mut dwarf, sp_main, "status", i32_ty, -12, false);

        // Reset_Handler @ 0x0800_0100..0x0800_0106 -> void f()
        let _sp_reset = add_subprogram(&mut dwarf, "Reset_Handler", DEMO_RESET_ADDR, 6, None);

        // Emit DWARF .debug_line mapping control.c lines to Thumb-2 addresses
        let mut line_prog = LineProgram::new(
            encoding,
            LineEncoding::default(),
            LineString::String(b"".to_vec()),
            LineString::String(b"control.c".to_vec()),
            None,
        );
        let dir_id = line_prog.default_directory();
        let file_id = line_prog.add_file(LineString::String(b"control.c".to_vec()), dir_id, None);
        let add_line_seq = |lp: &mut LineProgram, start: u64, rows: &[(u64, u32)], end: u64| {
            lp.begin_sequence(Some(Address::Constant(start)));
            for &(off, line_no) in rows {
                lp.row().address_offset = off;
                lp.row().file = file_id;
                lp.row().line = line_no as u64;
                lp.row().is_statement = true;
                lp.generate_row();
            }
            lp.end_sequence(end - start);
        };
        add_line_seq(&mut line_prog, DEMO_MAIN_ADDR, &[(0x00, 40), (0x06, 41), (0x0C, 42), (0x10, 43), (0x14, 44)], DEMO_MAIN_ADDR + 0x18);
        add_line_seq(&mut line_prog, DEMO_CTRL_STEP_ADDR, &[(0x00, 20), (0x04, 21), (0x08, 22), (0x0C, 23)], DEMO_CTRL_STEP_ADDR + 0x10);
        add_line_seq(&mut line_prog, DEMO_HELPER_CLAMP_ADDR, &[(0x00, 10), (0x06, 11), (0x08, 12), (0x0A, 13)], DEMO_HELPER_CLAMP_ADDR + 0x0C);
        dwarf.unit.line_program = line_prog;

        let _ = dwarf.write(&mut sections);
    }

    // CU 2: motor_b.c (defines second dup_static)
    {
        let mut dwarf = DwarfUnit::new(encoding);
        let root = dwarf.unit.root();
        let cu = dwarf.unit.get_mut(root);
        cu.set(gimli::DW_AT_name, WriteAttr::String(b"motor_b.c".to_vec()));
        cu.set(gimli::DW_AT_producer, WriteAttr::String(compiler.producer_str().as_bytes().to_vec()));
        let u32_ty = add_base_type(&mut dwarf, "uint32_t", gimli::DW_ATE_unsigned, 4);
        add_var_addr(&mut dwarf, "dup_static", u32_ty, DEMO_LIVE_BASE + 48);
        let _ = dwarf.write(&mut sections);
    }

    // Emit DWARF .debug_frame CIE + FDEs for full CFI call-stack unwinding
    {
        let mut frames = FrameTable::default();
        let mut cie = CommonInformationEntry::new(encoding, 2, -4, Register(14));
        cie.add_instruction(CallFrameInstruction::Cfa(Register(13), 0));
        let cie_id = frames.add_cie(cie);

        // control_step: already in body with sp = cfa - 16, saved r7 @ cfa - 8, saved lr @ cfa - 4
        let mut fde_ctrl = FrameDescriptionEntry::new(Address::Constant(DEMO_CTRL_STEP_ADDR), 16);
        fde_ctrl.add_instruction(0, CallFrameInstruction::CfaOffset(16));
        fde_ctrl.add_instruction(0, CallFrameInstruction::Offset(Register(7), -8));
        fde_ctrl.add_instruction(0, CallFrameInstruction::Offset(Register(14), -4));
        frames.add_fde(cie_id, fde_ctrl);

        // main: PUSH {r7, lr} (+2), SUB sp, #8 (+4), body has cfa = sp + 16
        let mut fde_main = FrameDescriptionEntry::new(Address::Constant(DEMO_MAIN_ADDR), 24);
        fde_main.add_instruction(2, CallFrameInstruction::CfaOffset(8));
        fde_main.add_instruction(2, CallFrameInstruction::Offset(Register(7), -8));
        fde_main.add_instruction(2, CallFrameInstruction::Offset(Register(14), -4));
        fde_main.add_instruction(4, CallFrameInstruction::CfaOffset(16));
        frames.add_fde(cie_id, fde_main);

        // helper_clamp: PUSH {r7, lr} (+2), SUB sp, #8 (+4), body has cfa = sp + 16
        let mut fde_helper = FrameDescriptionEntry::new(Address::Constant(DEMO_HELPER_CLAMP_ADDR), 12);
        fde_helper.add_instruction(2, CallFrameInstruction::CfaOffset(8));
        fde_helper.add_instruction(2, CallFrameInstruction::Offset(Register(7), -8));
        fde_helper.add_instruction(2, CallFrameInstruction::Offset(Register(14), -4));
        fde_helper.add_instruction(4, CallFrameInstruction::CfaOffset(16));
        frames.add_fde(cie_id, fde_helper);

        let _ = frames.write_debug_frame(&mut sections.debug_frame);
    }

    let _ = sections.for_each(|id, data| -> Result<(), ()> {
        let name = id.name().as_bytes().to_vec();
        let sec_id: SectionId = obj.add_section(Vec::new(), name, SectionKind::Debug);
        obj.append_section_data(sec_id, data.slice(), 1);
        Ok(())
    });

    let mut elf_bytes = obj.write().expect("failed to serialize demo ELF");
    let live_name_str = if include_live_section { ".live" } else { ".bss.live_cacheable" };
    patch_elf32_sh_addrs(
        &mut elf_bytes,
        &[
            (".text", 0x0800_0000),
            (".live_id", DEMO_BUILD_ID_ADDR as u32),
            (live_name_str, DEMO_LIVE_BASE as u32),
            (".bss", DEMO_SCATTER_A_ADDR as u32),
        ],
    );
    elf_bytes
}

/// Patches `sh_addr` in a 32-bit little-endian ELF section header table.
fn patch_elf32_sh_addrs(buf: &mut [u8], targets: &[(&str, u32)]) {
    if buf.len() < 52 {
        return;
    }
    let e_shoff = u32::from_le_bytes(buf[32..36].try_into().unwrap()) as usize;
    let e_shentsize = u16::from_le_bytes(buf[46..48].try_into().unwrap()) as usize;
    let e_shnum = u16::from_le_bytes(buf[48..50].try_into().unwrap()) as usize;
    let e_shstrndx = u16::from_le_bytes(buf[50..52].try_into().unwrap()) as usize;
    if e_shstrndx >= e_shnum || e_shentsize < 40 {
        return;
    }
    let str_hdr = e_shoff + e_shstrndx * e_shentsize;
    let str_off = u32::from_le_bytes(buf[str_hdr + 16..str_hdr + 20].try_into().unwrap()) as usize;
    let str_sz = u32::from_le_bytes(buf[str_hdr + 20..str_hdr + 24].try_into().unwrap()) as usize;
    if str_off + str_sz > buf.len() {
        return;
    }
    let shstrtab = buf[str_off..str_off + str_sz].to_vec();

    for i in 0..e_shnum {
        let hdr = e_shoff + i * e_shentsize;
        if hdr + 40 > buf.len() {
            break;
        }
        let name_off = u32::from_le_bytes(buf[hdr..hdr + 4].try_into().unwrap()) as usize;
        if name_off >= shstrtab.len() {
            continue;
        }
        let end = shstrtab[name_off..]
            .iter()
            .position(|&b| b == 0)
            .map(|p| name_off + p)
            .unwrap_or(shstrtab.len());
        let name = std::str::from_utf8(&shstrtab[name_off..end]).unwrap_or("");
        for (target_name, addr) in targets {
            if name == *target_name {
                buf[hdr + 12..hdr + 16].copy_from_slice(&addr.to_le_bytes());
            }
        }
    }
}

fn add_base_type(dwarf: &mut DwarfUnit, name: &str, enc: gimli::DwAte, byte_size: u8) -> UnitEntryId {
    let root = dwarf.unit.root();
    let id = dwarf.unit.add(root, gimli::DW_TAG_base_type);
    let e = dwarf.unit.get_mut(id);
    e.set(gimli::DW_AT_name, WriteAttr::String(name.as_bytes().to_vec()));
    e.set(gimli::DW_AT_encoding, WriteAttr::Encoding(enc));
    e.set(gimli::DW_AT_byte_size, WriteAttr::Data1(byte_size));
    id
}

fn add_var_addr(dwarf: &mut DwarfUnit, name: &str, ty: UnitEntryId, addr: u64) -> UnitEntryId {
    let root = dwarf.unit.root();
    let id = dwarf.unit.add(root, gimli::DW_TAG_variable);
    let e = dwarf.unit.get_mut(id);
    e.set(gimli::DW_AT_name, WriteAttr::String(name.as_bytes().to_vec()));
    e.set(gimli::DW_AT_type, WriteAttr::UnitRef(ty));
    let mut expr = Expression::new();
    expr.op_addr(Address::Constant(addr));
    e.set(gimli::DW_AT_location, WriteAttr::Exprloc(expr));
    id
}

fn add_subprogram(
    dwarf: &mut DwarfUnit,
    name: &str,
    low_pc: u64,
    size: u64,
    ret_ty: Option<UnitEntryId>,
) -> UnitEntryId {
    let root = dwarf.unit.root();
    let id = dwarf.unit.add(root, gimli::DW_TAG_subprogram);
    let e = dwarf.unit.get_mut(id);
    e.set(gimli::DW_AT_name, WriteAttr::String(name.as_bytes().to_vec()));
    e.set(gimli::DW_AT_low_pc, WriteAttr::Address(Address::Constant(low_pc)));
    e.set(gimli::DW_AT_high_pc, WriteAttr::Data4(size as u32));
    if let Some(ty) = ret_ty {
        e.set(gimli::DW_AT_type, WriteAttr::UnitRef(ty));
    }
    let mut fb = Expression::new();
    fb.op(gimli::DW_OP_call_frame_cfa);
    e.set(gimli::DW_AT_frame_base, WriteAttr::Exprloc(fb));
    id
}

fn add_local_reg(dwarf: &mut DwarfUnit, parent: UnitEntryId, name: &str, ty: UnitEntryId, reg: u16, is_param: bool) {
    let tag = if is_param { gimli::DW_TAG_formal_parameter } else { gimli::DW_TAG_variable };
    let id = dwarf.unit.add(parent, tag);
    let e = dwarf.unit.get_mut(id);
    e.set(gimli::DW_AT_name, WriteAttr::String(name.as_bytes().to_vec()));
    e.set(gimli::DW_AT_type, WriteAttr::UnitRef(ty));
    let mut expr = Expression::new();
    expr.op_reg(Register(reg));
    e.set(gimli::DW_AT_location, WriteAttr::Exprloc(expr));
}

fn add_local_fbreg(dwarf: &mut DwarfUnit, parent: UnitEntryId, name: &str, ty: UnitEntryId, offset: i64, is_param: bool) {
    let tag = if is_param { gimli::DW_TAG_formal_parameter } else { gimli::DW_TAG_variable };
    let id = dwarf.unit.add(parent, tag);
    let e = dwarf.unit.get_mut(id);
    e.set(gimli::DW_AT_name, WriteAttr::String(name.as_bytes().to_vec()));
    e.set(gimli::DW_AT_type, WriteAttr::UnitRef(ty));
    let mut expr = Expression::new();
    expr.op_fbreg(offset);
    e.set(gimli::DW_AT_location, WriteAttr::Exprloc(expr));
}

// Keep StandardSection import used if needed in future ELF extensions
#[allow(dead_code)]
fn _unused_check() -> StandardSection {
    StandardSection::Text
}
