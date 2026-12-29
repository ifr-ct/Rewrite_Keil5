use mcu_engine::{ErrorCode, FailureStage, McuError, McuResult};
use object::{Object, ObjectSection, ObjectSymbol};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FlmSector {
    pub size: u32,
    pub offset: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FlmMetadata {
    pub name: String,
    pub version: u16,
    pub dev_type: u16,
    pub flash_start: u64,
    pub flash_size: u64,
    pub page_size: u32,
    pub erased_byte_value: u8,
    pub program_page_timeout_ms: u32,
    pub erase_sector_timeout_ms: u32,
    pub sectors: Vec<FlmSector>,
    pub has_init: bool,
    pub has_uninit: bool,
    pub has_erase_chip: bool,
    pub has_verify: bool,
    pub has_blank_check: bool,
}

#[derive(Debug, Clone)]
pub struct ParsedFlm {
    pub meta: FlmMetadata,
    pub instructions: Vec<u8>,
    pub pc_init: Option<u64>,
    pub pc_uninit: Option<u64>,
    pub pc_erase_sector: u64,
    pub pc_erase_all: Option<u64>,
    pub pc_program_page: u64,
    pub pc_verify: Option<u64>,
    pub pc_blank_check: Option<u64>,
    pub data_section_offset: u64,
}

pub fn parse_flm_file(path: &Path) -> McuResult<ParsedFlm> {
    let resolved = crate::resolve_pack_macro_path(&path.to_string_lossy())?;
    let bytes = std::fs::read(&resolved).map_err(|e| McuError::io(FailureStage::FlashPlan, e))?;
    let fallback_name = resolved
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("custom.flm")
        .to_string();
    parse_flm_bytes(&bytes, &fallback_name)
}

pub fn parse_flm_bytes(bytes: &[u8], fallback_name: &str) -> McuResult<ParsedFlm> {
    let obj = object::File::parse(bytes).map_err(|e| {
        McuError::new(
            ErrorCode::InvalidInput,
            FailureStage::FlashPlan,
            format!("Failed to parse FLM ELF '{fallback_name}': {e}"),
            false,
            "Select a valid CMSIS-Pack .FLM ELF32 file.",
        )
    })?;

    // Locate PrgCode (fallback: first executable loadable section)
    let code_sec = obj
        .sections()
        .find(|s| s.name().ok() == Some("PrgCode"))
        .or_else(|| {
            obj.sections().find(|s| {
                matches!(s.name().ok(), Some(".text" | "ER_IROM1"))
                    && !s.data().unwrap_or(&[]).is_empty()
            })
        })
        .ok_or_else(|| {
            McuError::new(
                ErrorCode::InvalidInput,
                FailureStage::FlashPlan,
                format!("FLM '{fallback_name}' is missing PrgCode section."),
                false,
                "Verify the file is a valid ARM CMSIS Flash Algorithm (.FLM).",
            )
        })?;

    let code_base = code_sec.address();
    let code_data = code_sec.data().map_err(|e| {
        McuError::new(
            ErrorCode::InvalidInput,
            FailureStage::FlashPlan,
            format!("Failed to read PrgCode data from '{fallback_name}': {e}"),
            false,
            "Verify the .FLM file is not corrupted.",
        )
    })?;
    if code_data.is_empty() {
        return Err(McuError::new(
            ErrorCode::InvalidInput,
            FailureStage::FlashPlan,
            format!("FLM '{fallback_name}' has an empty PrgCode section."),
            false,
            "Provide a valid .FLM file with executable code.",
        ));
    }

    // Locate optional PrgData (fallback: .data / RW_IRAM1)
    let data_sec = obj
        .sections()
        .find(|s| s.name().ok() == Some("PrgData"))
        .or_else(|| obj.sections().find(|s| matches!(s.name().ok(), Some(".data" | "RW_IRAM1"))));

    let mut instructions = code_data.to_vec();
    while instructions.len() % 4 != 0 {
        instructions.push(0);
    }

    let data_section_offset = if let Some(ds) = data_sec {
        let raw_data = ds.data().unwrap_or(&[]);
        let desired_off = if ds.address() >= code_base {
            (ds.address() - code_base) as usize
        } else {
            instructions.len()
        };
        let aligned_off = (desired_off.max(instructions.len()) + 3) & !3;
        if instructions.len() < aligned_off {
            instructions.resize(aligned_off, 0);
        }
        instructions.extend_from_slice(raw_data);
        let min_end = aligned_off.saturating_add(ds.size() as usize);
        if instructions.len() < min_end {
            instructions.resize(min_end, 0);
        }
        while instructions.len() % 4 != 0 {
            instructions.push(0);
        }
        aligned_off as u64
    } else {
        instructions.len() as u64
    };

    // Extract symbol offsets relative to code_base (clear Thumb LSB)
    let find_sym = |name: &str| -> Option<u64> {
        obj.symbols().find_map(|sym| {
            let sname = sym.name().ok()?;
            if sname == name && sym.is_definition() {
                let addr = sym.address() & !1;
                if addr >= code_base {
                    Some(addr - code_base)
                } else {
                    Some(addr)
                }
            } else {
                None
            }
        })
    };

    let pc_erase_sector = find_sym("EraseSector").ok_or_else(|| {
        McuError::new(
            ErrorCode::InvalidInput,
            FailureStage::FlashPlan,
            format!("FLM '{fallback_name}' is missing required symbol 'EraseSector'."),
            false,
            "Verify the .FLM implements the CMSIS FlashAlgo API.",
        )
    })?;
    let pc_program_page = find_sym("ProgramPage").ok_or_else(|| {
        McuError::new(
            ErrorCode::InvalidInput,
            FailureStage::FlashPlan,
            format!("FLM '{fallback_name}' is missing required symbol 'ProgramPage'."),
            false,
            "Verify the .FLM implements the CMSIS FlashAlgo API.",
        )
    })?;
    let pc_init = find_sym("Init");
    let pc_uninit = find_sym("UnInit");
    let pc_erase_all = find_sym("EraseChip");
    let pc_verify = find_sym("Verify");
    let pc_blank_check = find_sym("BlankCheck");

    // Locate FlashDevice descriptor bytes
    let flash_dev_bytes = extract_flash_device_bytes(&obj).ok_or_else(|| {
        McuError::new(
            ErrorCode::InvalidInput,
            FailureStage::FlashPlan,
            format!("FLM '{fallback_name}' is missing FlashDevice descriptor (DevDscr)."),
            false,
            "Verify the .FLM includes the CMSIS FlashDevice struct.",
        )
    })?;

    let meta = parse_flash_device_struct(
        flash_dev_bytes,
        fallback_name,
        pc_init.is_some(),
        pc_uninit.is_some(),
        pc_erase_all.is_some(),
        pc_verify.is_some(),
        pc_blank_check.is_some(),
    )?;

    Ok(ParsedFlm {
        meta,
        instructions,
        pc_init,
        pc_uninit,
        pc_erase_sector,
        pc_erase_all,
        pc_program_page,
        pc_verify,
        pc_blank_check,
        data_section_offset,
    })
}

fn extract_flash_device_bytes<'a>(obj: &'a object::File<'a>) -> Option<&'a [u8]> {
    if let Some(sym) = obj
        .symbols()
        .find(|s| s.name().ok() == Some("FlashDevice") && s.is_definition())
    {
        if let Some(sec_idx) = sym.section_index() {
            if let Ok(sec) = obj.section_by_index(sec_idx) {
                if let Ok(data) = sec.data() {
                    let off = sym.address().saturating_sub(sec.address()) as usize;
                    if off + 160 <= data.len() {
                        return Some(&data[off..]);
                    }
                }
            }
        }
    }
    let dev_sec = obj.sections().find(|s| s.name().ok() == Some("DevDscr"))?;
    let data = dev_sec.data().ok()?;
    if data.len() >= 160 {
        Some(data)
    } else {
        None
    }
}

fn read_u16_le(b: &[u8], off: usize) -> Option<u16> {
    let slice: [u8; 2] = b.get(off..off + 2)?.try_into().ok()?;
    Some(u16::from_le_bytes(slice))
}

fn read_u32_le(b: &[u8], off: usize) -> Option<u32> {
    let slice: [u8; 4] = b.get(off..off + 4)?.try_into().ok()?;
    Some(u32::from_le_bytes(slice))
}

fn parse_flash_device_struct(
    b: &[u8],
    fallback_name: &str,
    has_init: bool,
    has_uninit: bool,
    has_erase_chip: bool,
    has_verify: bool,
    has_blank_check: bool,
) -> McuResult<FlmMetadata> {
    if b.len() < 168 {
        return Err(McuError::new(
            ErrorCode::InvalidInput,
            FailureStage::FlashPlan,
            format!("FLM '{fallback_name}' FlashDevice struct is truncated ({} bytes).", b.len()),
            false,
            "Provide a valid CMSIS .FLM file.",
        ));
    }
    let version = read_u16_le(b, 0).unwrap_or(0);
    let raw_name = &b[2..130];
    let name_end = raw_name.iter().position(|&c| c == 0).unwrap_or(raw_name.len());
    let parsed_name = String::from_utf8_lossy(&raw_name[..name_end]).trim().to_string();
    let name = if parsed_name.is_empty() {
        fallback_name.to_string()
    } else {
        parsed_name
    };
    let dev_type = read_u16_le(b, 130).unwrap_or(0);
    let flash_start = read_u32_le(b, 132).unwrap_or(0) as u64;
    let flash_size = read_u32_le(b, 136).unwrap_or(0) as u64;
    let page_size = read_u32_le(b, 140).unwrap_or(0);
    let erased_byte_value = b[148];
    let program_page_timeout_ms = read_u32_le(b, 152).unwrap_or(1000);
    let erase_sector_timeout_ms = read_u32_le(b, 156).unwrap_or(3000);

    if flash_size == 0 || page_size == 0 {
        return Err(McuError::new(
            ErrorCode::InvalidInput,
            FailureStage::FlashPlan,
            format!("FLM '{name}' has invalid geometry (flash_size={flash_size}, page_size={page_size})."),
            false,
            "Verify the FlashDevice descriptor in the .FLM file.",
        ));
    }

    let mut sectors = Vec::new();
    let mut off = 160;
    while off + 8 <= b.len() {
        let sz_sector = read_u32_le(b, off).unwrap_or(0);
        let addr_sector = read_u32_le(b, off + 4).unwrap_or(0);
        if (sz_sector == 0xFFFF_FFFF && addr_sector == 0xFFFF_FFFF) || sz_sector == 0 {
            break;
        }
        sectors.push(FlmSector {
            size: sz_sector,
            offset: addr_sector,
        });
        off += 8;
        if sectors.len() >= 512 {
            break;
        }
    }

    if sectors.is_empty() {
        return Err(McuError::new(
            ErrorCode::InvalidInput,
            FailureStage::FlashPlan,
            format!("FLM '{name}' contains no valid sector entries."),
            false,
            "Verify the FlashDevice sector table in the .FLM file.",
        ));
    }

    Ok(FlmMetadata {
        name,
        version,
        dev_type,
        flash_start,
        flash_size,
        page_size,
        erased_byte_value,
        program_page_timeout_ms,
        erase_sector_timeout_ms,
        sectors,
        has_init,
        has_uninit,
        has_erase_chip,
        has_verify,
        has_blank_check,
    })
}

#[cfg(feature = "probe-rs-backend")]
impl ParsedFlm {
    pub fn to_raw_flash_algorithm(
        &self,
        core_names: Vec<String>,
    ) -> probe_rs::config::RawFlashAlgorithm {
        use probe_rs::config::{FlashProperties, RawFlashAlgorithm, SectorDescription};
        let sectors = self
            .meta
            .sectors
            .iter()
            .map(|s| SectorDescription {
                size: s.size as u64,
                address: s.offset as u64,
            })
            .collect();
        let mut page_size = self.meta.page_size;
        let mut program_page_timeout = self.meta.program_page_timeout_ms;
        if self.meta.name.to_ascii_uppercase().contains("STM32H7")
            && self.meta.flash_start == 0x0800_0000
            && page_size == 0x400
        {
            page_size = 0x4000;
            program_page_timeout = program_page_timeout.max(1600);
        }
        let props = FlashProperties {
            address_range: self.meta.flash_start..(self.meta.flash_start + self.meta.flash_size),
            page_size,
            erased_byte_value: self.meta.erased_byte_value,
            program_page_timeout,
            erase_sector_timeout: self.meta.erase_sector_timeout_ms,
            sectors,
        };
        RawFlashAlgorithm {
            name: self.meta.name.clone(),
            description: format!("CMSIS-Pack FLM: {}", self.meta.name),
            default: true,
            instructions: self.instructions.clone(),
            load_address: None,
            data_load_address: None,
            pc_init: self.pc_init,
            pc_uninit: self.pc_uninit,
            pc_program_page: self.pc_program_page,
            pc_erase_sector: self.pc_erase_sector,
            pc_erase_all: self.pc_erase_all,
            pc_verify: self.pc_verify,
            pc_read: None,
            pc_blank_check: self.pc_blank_check,
            data_section_offset: self.data_section_offset,
            rtt_location: None,
            flash_properties: props,
            cores: core_names,
            stack_size: None,
            stack_overflow_check: Some(true),
            transfer_encoding: None,
        }
    }
}

/// Helper to build a synthetic ARM ELF32 `.FLM` image for unit and integration tests.
pub fn build_test_flm_bytes(name: &str, flash_start: u32, flash_size: u32, sector_size: u32) -> Vec<u8> {
    use object::write::{Object as WriteObject, StandardSection, Symbol, SymbolSection};
    use object::{Architecture, BinaryFormat, Endianness, SectionKind, SymbolFlags, SymbolKind, SymbolScope};

    let mut obj = WriteObject::new(BinaryFormat::Elf, Architecture::Arm, Endianness::Little);

    let code_id = obj.add_section(Vec::new(), b"PrgCode".to_vec(), SectionKind::Text);
    let code_bytes: [u8; 16] = [
        0x00, 0x20, 0x70, 0x47, // movs r0, #0; bx lr  (Init @ 0)
        0x00, 0x20, 0x70, 0x47, // movs r0, #0; bx lr  (EraseSector @ 4)
        0x00, 0x20, 0x70, 0x47, // movs r0, #0; bx lr  (ProgramPage @ 8)
        0x00, 0x20, 0x70, 0x47, // movs r0, #0; bx lr  (UnInit @ 12)
    ];
    obj.set_section_data(code_id, code_bytes.to_vec(), 4);

    let data_id = obj.add_section(Vec::new(), b"PrgData".to_vec(), SectionKind::Data);
    obj.set_section_data(data_id, vec![0x00, 0x00, 0x00, 0x00], 4);

    let mut dev = vec![0u8; 176];
    dev[0..2].copy_from_slice(&0x0101u16.to_le_bytes()); // vers
    let name_bytes = name.as_bytes();
    let copy_len = name_bytes.len().min(127);
    dev[2..2 + copy_len].copy_from_slice(&name_bytes[..copy_len]);
    dev[130..132].copy_from_slice(&1u16.to_le_bytes()); // ONCHIP
    dev[132..136].copy_from_slice(&flash_start.to_le_bytes());
    dev[136..140].copy_from_slice(&flash_size.to_le_bytes());
    dev[140..144].copy_from_slice(&256u32.to_le_bytes()); // szPage
    dev[148] = 0xFF; // valEmpty
    dev[152..156].copy_from_slice(&100u32.to_le_bytes()); // toProg
    dev[156..160].copy_from_slice(&3000u32.to_le_bytes()); // toErase
    dev[160..164].copy_from_slice(&sector_size.to_le_bytes());
    dev[164..168].copy_from_slice(&0u32.to_le_bytes()); // sector addr offset 0
    dev[168..172].copy_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
    dev[172..176].copy_from_slice(&0xFFFF_FFFFu32.to_le_bytes());

    let dev_id = obj.add_section(Vec::new(), b"DevDscr".to_vec(), SectionKind::ReadOnlyData);
    obj.set_section_data(dev_id, dev, 4);
    let _ = StandardSection::Text; // silence unused warning if any

    let add_code_sym = |obj: &mut WriteObject<'_>, sname: &str, value: u64| {
        obj.add_symbol(Symbol {
            name: sname.as_bytes().to_vec(),
            value: value | 1, // Thumb bit
            size: 4,
            kind: SymbolKind::Text,
            scope: SymbolScope::Linkage,
            weak: false,
            section: SymbolSection::Section(code_id),
            flags: SymbolFlags::None,
        });
    };
    add_code_sym(&mut obj, "Init", 0);
    add_code_sym(&mut obj, "EraseSector", 4);
    add_code_sym(&mut obj, "ProgramPage", 8);
    add_code_sym(&mut obj, "UnInit", 12);

    obj.add_symbol(Symbol {
        name: b"FlashDevice".to_vec(),
        value: 0,
        size: 176,
        kind: SymbolKind::Data,
        scope: SymbolScope::Linkage,
        weak: false,
        section: SymbolSection::Section(dev_id),
        flags: SymbolFlags::None,
    });

    obj.write().expect("failed to build synthetic FLM ELF")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_synthetic_flm_and_builds_raw_algo() {
        let bytes = build_test_flm_bytes("STM32H7x_1024", 0x0800_0000, 0x0010_0000, 0x0002_0000);
        let parsed = parse_flm_bytes(&bytes, "test.FLM").unwrap();
        assert_eq!(parsed.meta.name, "STM32H7x_1024");
        assert_eq!(parsed.meta.flash_start, 0x0800_0000);
        assert_eq!(parsed.meta.flash_size, 0x0010_0000);
        assert_eq!(parsed.meta.page_size, 256);
        assert_eq!(parsed.meta.erased_byte_value, 0xFF);
        assert_eq!(parsed.meta.sectors.len(), 1);
        assert_eq!(parsed.meta.sectors[0].size, 0x0002_0000);
        assert_eq!(parsed.pc_init, Some(0));
        assert_eq!(parsed.pc_erase_sector, 4);
        assert_eq!(parsed.pc_program_page, 8);
        assert_eq!(parsed.pc_uninit, Some(12));
        assert!(parsed.meta.has_init);
        assert!(!parsed.meta.has_erase_chip);

        #[cfg(feature = "probe-rs-backend")]
        {
            let raw = parsed.to_raw_flash_algorithm(vec!["main".into()]);
            assert_eq!(raw.name, "STM32H7x_1024");
            assert!(raw.default);
            assert_eq!(raw.flash_properties.address_range, 0x0800_0000..0x0810_0000);
            assert_eq!(raw.flash_properties.sectors.len(), 1);
        }
    }

    #[test]
    fn rejects_malformed_flm() {
        let err = parse_flm_bytes(b"not an elf", "bad.FLM").unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidInput);
    }
}
