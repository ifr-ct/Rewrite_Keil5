use mcu_engine::{
    BoardIdentity, DebugInfoStatus, ErrorCode, FailureStage, IdentitySource, LoadableSegment,
    McuError, McuResult, MemoryRegion, MemoryRegionKind, ScalarType, TypeQualifiers, VariableRef,
    Writability, WritabilityReason,
};
use object::{Object, ObjectSection, ObjectSymbol, SectionKind};
use sha2::{Digest, Sha256};

pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for b in digest {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

pub fn extract_segments(file: &object::File<'_>) -> Vec<LoadableSegment> {
    let mut out = Vec::new();
    for section in file.sections() {
        let size = section.size();
        let addr = section.address();
        if size == 0 || addr == 0 {
            continue;
        }
        let kind = section.kind();
        let is_alloc = matches!(
            kind,
            SectionKind::Text
                | SectionKind::Data
                | SectionKind::ReadOnlyData
                | SectionKind::ReadOnlyString
                | SectionKind::UninitializedData
        );
        if is_alloc {
            let name = section.name().unwrap_or("<unnamed>").to_string();
            let flags = match section.flags() {
                object::SectionFlags::Elf { sh_flags } => sh_flags as u32,
                _ => 0,
            };
            out.push(LoadableSegment {
                name,
                vaddr: addr,
                paddr: addr,
                size,
                flags,
            });
        }
    }
    out
}

pub fn classify_section_region(name: &str, addr: u64, size: u64) -> MemoryRegion {
    let lower = name.to_ascii_lowercase();
    let (kind, cacheable) = if lower == ".live" || lower.starts_with(".live.") || lower.contains("live_shared") {
        (MemoryRegionKind::LiveSharedRam, Some(false))
    } else if lower == ".live_id" || lower.starts_with(".text") || lower.starts_with(".rodata") || lower.starts_with(".isr_vector") {
        (MemoryRegionKind::FlashRo, None)
    } else if lower.contains("stack") {
        (MemoryRegionKind::Stack, None)
    } else if lower.starts_with(".data") || lower.starts_with(".bss") || is_stm32_ram_addr(addr) {
        (MemoryRegionKind::GeneralRam, Some(true))
    } else if is_stm32_flash_addr(addr) {
        (MemoryRegionKind::FlashRo, None)
    } else if is_stm32_peripheral_addr(addr) {
        (MemoryRegionKind::Peripheral, None)
    } else {
        (MemoryRegionKind::Unknown, None)
    };
    MemoryRegion {
        name: name.to_string(),
        start: addr,
        end: addr.saturating_add(size),
        kind,
        cacheable,
    }
}

pub fn is_stm32_flash_addr(addr: u64) -> bool {
    (0x0800_0000..0x0900_0000).contains(&addr)
}

pub fn is_stm32_ram_addr(addr: u64) -> bool {
    (0x2000_0000..0x2002_0000).contains(&addr) // DTCM
        || (0x2400_0000..0x2408_0000).contains(&addr) // AXI SRAM
        || (0x3000_0000..0x3004_8000).contains(&addr) // D2 SRAM
        || (0x3800_0000..0x3801_0000).contains(&addr) // D3 SRAM
}

pub fn is_stm32_peripheral_addr(addr: u64) -> bool {
    (0x4000_0000..0x6000_0000).contains(&addr)
}

pub fn build_memory_regions(file: &object::File<'_>) -> Vec<MemoryRegion> {
    let mut regions = Vec::new();
    for section in file.sections() {
        let size = section.size();
        let addr = section.address();
        if size == 0 || addr == 0 {
            continue;
        }
        let name = section.name().unwrap_or("");
        if name.starts_with(".debug_") || name.starts_with(".symtab") || name.starts_with(".strtab") {
            continue;
        }
        regions.push(classify_section_region(name, addr, size));
    }
    regions
}

pub fn find_region_for(regions: &[MemoryRegion], addr: u64, size: u64) -> (MemoryRegionKind, Option<String>, Option<bool>) {
    for r in regions {
        if r.contains(addr, size) {
            return (r.kind, Some(r.name.clone()), r.cacheable);
        }
    }
    if is_stm32_flash_addr(addr) {
        (MemoryRegionKind::FlashRo, None, None)
    } else if is_stm32_peripheral_addr(addr) {
        (MemoryRegionKind::Peripheral, None, None)
    } else if is_stm32_ram_addr(addr) {
        (MemoryRegionKind::GeneralRam, None, Some(true))
    } else {
        (MemoryRegionKind::Unknown, None, None)
    }
}

pub fn detect_debug_info(file: &object::File<'_>) -> DebugInfoStatus {
    let has_debug_info = file.section_by_name(".debug_info").is_some();
    if has_debug_info {
        DebugInfoStatus::FullDwarf
    } else if file.symbols().next().is_some() {
        DebugInfoStatus::SymbolsOnly
    } else {
        DebugInfoStatus::Stripped
    }
}

pub fn extract_board_identity(file: &object::File<'_>) -> Option<BoardIdentity> {
    // Prefer dedicated .live_id section
    if let Some(sec) = file.section_by_name(".live_id") {
        let addr = sec.address();
        if addr != 0 {
            if let Ok(data) = sec.data() {
                if !data.is_empty() {
                    let len = data.len().min(32);
                    return Some(BoardIdentity {
                        symbol: "MCU_BUILD_ID".into(),
                        address: addr,
                        expected_bytes: data[..len].to_vec(),
                        source: IdentitySource::EmbeddedSymbol,
                    });
                }
            }
        }
    }
    // Fallback to MCU_BUILD_ID or g_telemetry_build_stamp symbol in any read-only section
    for sym in file.symbols() {
        let Ok(sym_name) = sym.name() else {
            continue;
        };
        if sym_name == "MCU_BUILD_ID" || sym_name == "g_telemetry_build_stamp" {
            let addr = sym.address();
            let size = (sym.size() as usize).min(32);
            if addr == 0 || size == 0 {
                continue;
            }
            for sec in file.sections() {
                let saddr = sec.address();
                let ssize = sec.size();
                if addr >= saddr && addr.saturating_add(size as u64) <= saddr.saturating_add(ssize) {
                    if let Ok(data) = sec.data() {
                        let off = (addr - saddr) as usize;
                        let end = (off + size).min(data.len());
                        if end > off {
                            return Some(BoardIdentity {
                                symbol: sym_name.to_string(),
                                address: addr,
                                expected_bytes: data[off..end].to_vec(),
                                source: IdentitySource::EmbeddedSymbol,
                            });
                        }
                    }
                }
            }
        }
    }
    None
}

/// Extract Axon v2.1.0 compatible CRC32 firmware fingerprint from
/// `g_telemetry_build_stamp` (bytes before the first NUL terminator).
pub fn extract_axon_fingerprint(file: &object::File<'_>) -> (Option<u32>, String) {
    for sym in file.symbols() {
        let Ok(sym_name) = sym.name() else {
            continue;
        };
        if sym_name != "g_telemetry_build_stamp" {
            continue;
        }
        let addr = sym.address();
        let size = sym.size() as usize;
        if addr == 0 || size == 0 {
            continue;
        }
        let Some(sec_idx) = sym.section_index() else {
            continue;
        };
        let Ok(section) = file.section_by_index(sec_idx) else {
            continue;
        };
        if section.kind() == object::SectionKind::UninitializedData {
            continue;
        }
        let saddr = section.address();
        let ssize = section.size();
        if addr < saddr || addr.saturating_add(size as u64) > saddr.saturating_add(ssize) {
            continue;
        }
        if let Ok(data) = section.data() {
            let off = (addr - saddr) as usize;
            let end = (off + size).min(data.len());
            if end > off {
                let raw = &data[off..end];
                let stamp = match raw.iter().position(|&b| b == 0) {
                    Some(nul) => &raw[..nul],
                    None => raw,
                };
                return (
                    Some(crc32fast::hash(stamp)),
                    "CRC32(g_telemetry_build_stamp)".to_string(),
                );
            }
        }
    }
    (None, "Missing g_telemetry_build_stamp".to_string())
}

/// Parse an explicit read-only reference such as `"0x30000000:u32"` or `"tick:u32"`.
/// Never guesses write width; always marked ReadOnly.
pub fn parse_explicit_ref(
    spec: &str,
    build_id: &str,
    regions: &[MemoryRegion],
    elf_symbols: &[(String, u64)],
) -> McuResult<VariableRef> {
    let (target, type_str) = spec.split_once(':').ok_or_else(|| {
        McuError::new(
            ErrorCode::InvalidInput,
            FailureStage::SymbolResolve,
            format!("Explicit reference '{spec}' must have form '<addr|symbol>:<type>'"),
            false,
            "Example: 0x30000000:u32 or tick:f32",
        )
    })?;
    let scalar = ScalarType::parse_name(type_str).ok_or_else(|| {
        McuError::new(
            ErrorCode::InvalidInput,
            FailureStage::SymbolResolve,
            format!("Unsupported explicit scalar type '{type_str}'"),
            false,
            "Use one of: i32, u32, f32, i16, u16, i8, u8.",
        )
    })?;
    let addr = if let Some(hex) = target.strip_prefix("0x").or_else(|| target.strip_prefix("0X")) {
        u64::from_str_radix(hex, 16).map_err(|_| {
            McuError::new(
                ErrorCode::InvalidInput,
                FailureStage::SymbolResolve,
                format!("Invalid hex address '{target}'"),
                false,
                "Provide valid hex address like 0x30000000:u32.",
            )
        })?
    } else if let Ok(dec) = target.parse::<u64>() {
        dec
    } else {
        elf_symbols
            .iter()
            .find(|(n, _)| n == target)
            .map(|(_, a)| *a)
            .ok_or_else(|| {
                McuError::new(
                    ErrorCode::NotFound,
                    FailureStage::SymbolResolve,
                    format!("ELF symbol '{target}' not found"),
                    false,
                    "Check symbol spelling or load an ELF with symbols.",
                )
            })?
    };
    let (region_kind, region_name, _) = find_region_for(regions, addr, scalar.byte_size() as u64);
    Ok(VariableRef {
        build_id: build_id.to_string(),
        compilation_unit: "<explicit>".into(),
        name: target.to_string(),
        qualified_name: spec.to_string(),
        address: Some(addr),
        width: Some(scalar.byte_size()),
        scalar_type: Some(scalar),
        type_name: None,
        has_children: false,
        type_id: None,
        enum_values: Vec::new(),
        is_function_pointer: false,
        qualifiers: TypeQualifiers::default(),
        region_kind,
        region_name,
        writability: Writability::ReadOnly(WritabilityReason::UnknownType),
        reason: Some("Explicit address/symbol mode is strictly read-only.".into()),
    })
}
