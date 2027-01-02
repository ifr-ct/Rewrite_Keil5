pub mod disasm;
pub mod dwarf;
pub mod elf;
pub mod line;
pub mod test_elf;
pub mod unwind;

use dwarf::{evaluate_subprogram_locals, expand_dwarf_type, DwarfTypeEntry, ExpandedMember, SubprogramDebugInfo};
use line::{parse_debug_lines, LineEntry, ResolvedLineAddress, SourceLocation};
use mcu_engine::{
    Artifact, CoreRegisters, DebugInfoStatus, ErrorCode, FailureStage, LocalVariable, McuError,
    McuResult, MemoryRegion, StackFrame, VariableRef,
};
use object::{Object, ObjectSection, ObjectSymbol, SymbolKind};
use std::path::Path;
use unwind::UnwindData;

#[derive(Debug, Clone)]
pub struct FunctionSymbol {
    pub name: String,
    pub address: u64,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AddressSymbolHint {
    pub name: String,
    pub kind: String,
    pub offset: u64,
}

#[derive(Debug, Clone)]
pub struct SymbolIndex {
    pub artifact: Artifact,
    pub regions: Vec<MemoryRegion>,
    pub variables: Vec<VariableRef>,
    pub elf_symbols: Vec<(String, u64)>,
    pub functions: Vec<FunctionSymbol>,
    pub lines: Vec<LineEntry>,
    pub subprograms: Vec<SubprogramDebugInfo>,
    pub unwind: Option<UnwindData>,
    pub type_table: Vec<DwarfTypeEntry>,
}

impl SymbolIndex {
    pub fn from_file(path: &Path, build_id: impl Into<String>, allow_cacheable_ram_write: bool) -> McuResult<Self> {
        let bytes = std::fs::read(path).map_err(|e| McuError::io(FailureStage::SymbolResolve, e))?;
        Self::from_bytes(&bytes, path.to_string_lossy().into_owned(), build_id, allow_cacheable_ram_write)
    }

    pub fn from_bytes(
        bytes: &[u8],
        elf_path: String,
        build_id: impl Into<String>,
        allow_cacheable_ram_write: bool,
    ) -> McuResult<Self> {
        let file = object::File::parse(bytes).map_err(|e| {
            McuError::new(
                ErrorCode::InvalidInput,
                FailureStage::SymbolResolve,
                format!("Failed to parse ELF/AXF: {e}"),
                false,
                "Provide a valid ARM ELF/AXF firmware file.",
            )
        })?;
        let build_id = build_id.into();
        let sha256 = elf::sha256_hex(bytes);
        let segments = elf::extract_segments(&file);
        let regions = elf::build_memory_regions(&file);
        let debug_info = elf::detect_debug_info(&file);
        let identity = elf::extract_board_identity(&file);
        let (axon_fingerprint, axon_fingerprint_source) = elf::extract_axon_fingerprint(&file);
        let elf_symbols: Vec<(String, u64)> = file
            .symbols()
            .filter_map(|s| s.name().ok().map(|n| (n.to_string(), s.address())))
            .filter(|(n, a)| !n.is_empty() && *a != 0)
            .collect();
        let mut functions: Vec<FunctionSymbol> = file
            .symbols()
            .filter(|s| s.kind() == SymbolKind::Text && s.address() != 0)
            .filter_map(|s| {
                let name = s.name().ok()?.to_string();
                if name.is_empty() || name.starts_with('$') {
                    return None;
                }
                Some(FunctionSymbol {
                    name,
                    address: s.address() & !1,
                    size: s.size(),
                })
            })
            .collect();
        functions.sort_by_key(|f| f.address);

        let dwarf_out = dwarf::parse_dwarf_variables(&file, &build_id, &regions, allow_cacheable_ram_write);
        let lines = parse_debug_lines(&file);

        let debug_frame = file
            .section_by_name(".debug_frame")
            .and_then(|s| s.uncompressed_data().ok())
            .map(|c| c.into_owned())
            .unwrap_or_default();
        let eh_sec = file.section_by_name(".eh_frame");
        let eh_frame_addr = eh_sec.as_ref().map(|s| s.address()).unwrap_or(0);
        let eh_frame = eh_sec
            .and_then(|s| s.uncompressed_data().ok())
            .map(|c| c.into_owned())
            .unwrap_or_default();
        let unwind = if !debug_frame.is_empty() || !eh_frame.is_empty() {
            Some(UnwindData {
                debug_frame,
                eh_frame,
                eh_frame_addr,
                little_endian: file.is_little_endian(),
            })
        } else {
            None
        };

        let artifact = Artifact {
            build_id,
            tool_version: env!("CARGO_PKG_VERSION").to_string(),
            profile: "elf".to_string(),
            elf_path,
            elf_sha256: sha256,
            compiler: dwarf_out.compiler,
            segments,
            debug_info,
            identity,
            axon_fingerprint,
            axon_fingerprint_source: Some(axon_fingerprint_source),
        };

        Ok(Self {
            artifact,
            regions,
            variables: dwarf_out.variables,
            elf_symbols,
            functions,
            lines,
            subprograms: dwarf_out.subprograms,
            unwind,
            type_table: dwarf_out.type_table,
        })
    }

    pub fn expand_type_members(
        &self,
        type_id: u32,
        base_address: u64,
        prefix: &str,
        deref: bool,
    ) -> Vec<ExpandedMember> {
        expand_dwarf_type(&self.type_table, type_id, base_address, prefix, deref)
    }

    pub fn describe_address(&self, raw_addr: u64) -> Option<AddressSymbolHint> {
        if raw_addr == 0 {
            return None;
        }
        let pc = raw_addr & !1;
        // 1. Exact function entry match (ARM Thumb bit 0 masked)
        if let Some(f) = self
            .functions
            .iter()
            .find(|f| f.address == pc && !f.name.starts_with('$') && !f.name.starts_with('.'))
        {
            return Some(AddressSymbolHint {
                name: f.name.clone(),
                kind: "function".into(),
                offset: 0,
            });
        }
        // 2. Exact data variable match (prefer root non-dotted name over flattened member)
        let mut best_var: Option<&VariableRef> = None;
        for v in &self.variables {
            if v.address == Some(raw_addr) && !v.name.is_empty() && !v.name.starts_with('$') {
                let replace = match best_var {
                    None => true,
                    Some(prev) => {
                        let prev_dotted = prev.name.contains('.');
                        let cur_dotted = v.name.contains('.');
                        prev_dotted && !cur_dotted
                    }
                };
                if replace {
                    best_var = Some(v);
                }
            }
        }
        if let Some(v) = best_var {
            return Some(AddressSymbolHint {
                name: v.name.clone(),
                kind: "data".into(),
                offset: 0,
            });
        }
        // 3. Exact ELF symbol match
        if let Some((name, _)) = self.elf_symbols.iter().find(|(n, a)| {
            !n.is_empty()
                && !n.starts_with('$')
                && !n.starts_with('.')
                && (*a == raw_addr || ((raw_addr & 1 == 1) && (*a & !1) == pc))
        }) {
            return Some(AddressSymbolHint {
                name: name.clone(),
                kind: if raw_addr & 1 == 1 { "function" } else { "data" }.into(),
                offset: 0,
            });
        }
        // 4. Range match (pointer inside a known buffer/array/object)
        let mut best_range: Option<(&VariableRef, u64)> = None;
        for v in &self.variables {
            if v.name.contains('.') || v.name.is_empty() || v.name.starts_with('$') {
                continue;
            }
            if let (Some(base), Some(w)) = (v.address, v.width) {
                let span = w as u64;
                if span > 0 && raw_addr > base && raw_addr < base.saturating_add(span) {
                    let replace = match best_range {
                        None => true,
                        Some((_, prev_span)) => span < prev_span,
                    };
                    if replace {
                        best_range = Some((v, span));
                    }
                }
            }
        }
        if let Some((v, _)) = best_range {
            return Some(AddressSymbolHint {
                name: v.name.clone(),
                kind: "data".into(),
                offset: raw_addr.saturating_sub(v.address.unwrap_or(raw_addr)),
            });
        }
        None
    }

    pub fn resolve_address_to_line(&self, raw_pc: u64) -> Option<SourceLocation> {
        let pc = raw_pc & !1;
        let func_end = self
            .functions
            .iter()
            .rev()
            .find(|f| pc >= f.address && (f.size == 0 || pc < f.address + f.size))
            .filter(|f| f.size > 0)
            .map(|f| f.address + f.size);
        line::resolve_address_to_line(&self.lines, pc, func_end)
    }

    pub fn resolve_line_to_address(&self, file_query: &str, line_no: u32) -> Option<ResolvedLineAddress> {
        line::resolve_line_to_address(&self.lines, file_query, line_no)
    }

    pub fn line_range_for_pc(&self, raw_pc: u64) -> Option<(u64, u64, String, u32)> {
        let loc = self.resolve_address_to_line(raw_pc)?;
        Some((loc.address, loc.end_address, loc.file, loc.line))
    }

    pub fn evaluate_locals(
        &self,
        raw_pc: u64,
        cfa: Option<u64>,
        regs: &CoreRegisters,
        read_mem: &mut dyn FnMut(u64, usize) -> Option<Vec<u8>>,
    ) -> Vec<LocalVariable> {
        evaluate_subprogram_locals(&self.subprograms, raw_pc, cfa, regs, read_mem)
    }

    pub fn resolve_address_to_frame(&self, index: usize, raw_pc: u64) -> StackFrame {
        let pc = raw_pc & !1;
        let matched = self
            .functions
            .iter()
            .rev()
            .find(|f| pc >= f.address && (f.size == 0 || pc < f.address + f.size))
            .or_else(|| self.functions.iter().rev().find(|f| pc >= f.address && pc - f.address < 0x10000));
        let loc = self.resolve_address_to_line(pc);
        let signature = self
            .subprograms
            .iter()
            .find(|s| pc >= s.low_pc && (s.high_pc <= s.low_pc || pc < s.high_pc))
            .map(|s| s.signature.clone());
        match matched {
            Some(f) => StackFrame {
                index,
                pc,
                symbol: Some(f.name.clone()),
                offset: pc.saturating_sub(f.address),
                file: loc.as_ref().map(|l| l.file.clone()),
                line: loc.map(|l| l.line),
                sp: None,
                cfa: None,
                signature,
                locals: Vec::new(),
            },
            None => StackFrame {
                index,
                pc,
                symbol: None,
                offset: 0,
                file: loc.as_ref().map(|l| l.file.clone()),
                line: loc.map(|l| l.line),
                sp: None,
                cfa: None,
                signature,
                locals: Vec::new(),
            },
        }
    }

    pub fn lookup_enum_value(&self, name: &str) -> Option<i64> {
        let q = name.trim();
        if q.is_empty() {
            return None;
        }
        for entry in &self.type_table {
            if let dwarf::DwarfTypeKind::Enum { enumerators, .. } = &entry.kind {
                if let Some((val, _)) = enumerators.iter().find(|(_, n)| n == q) {
                    return Some(*val);
                }
            }
        }
        for var in &self.variables {
            if let Some((val, _)) = var.enum_values.iter().find(|(_, n)| n == q) {
                return Some(*val);
            }
        }
        None
    }

    pub fn resolve(&self, query: &str) -> McuResult<VariableRef> {
        self.resolve_with_source(query, None)
    }

    pub fn resolve_with_source(
        &self,
        query: &str,
        source_file: Option<&str>,
    ) -> McuResult<VariableRef> {
        let query = query.trim();
        // Explicit address/symbol:type mode
        if query.contains(':') && !query.contains("::") {
            return elf::parse_explicit_ref(
                query,
                &self.artifact.build_id,
                &self.regions,
                &self.elf_symbols,
            );
        }

        // Exact qualified match (cu::symbol) or direct exact variable match
        if let Some(v) = self
            .variables
            .iter()
            .find(|v| v.qualified_name == query)
        {
            return Ok(v.clone());
        }

        // Chained member/array path resolution (e.g. motors[0].speed, ctrl.kp_shadow)
        if query.contains('.') || query.contains('[') {
            if let Ok(direct) = self.resolve_root_with_source(query, source_file) {
                return Ok(direct);
            }
            return self.resolve_member_chain(query, source_file);
        }

        self.resolve_root_with_source(query, source_file)
    }

    fn cu_matches_source(compilation_unit: &str, source_file: &str) -> bool {
        let cu = compilation_unit.replace('\\', "/").to_ascii_lowercase();
        let src = source_file.replace('\\', "/").to_ascii_lowercase();
        if cu.is_empty() || src.is_empty() {
            return false;
        }
        if cu == src || src.ends_with(&format!("/{cu}")) || cu.ends_with(&format!("/{src}")) {
            return true;
        }
        let cu_base = cu.rsplit('/').next().unwrap_or(&cu);
        let src_base = src.rsplit('/').next().unwrap_or(&src);
        cu_base == src_base
    }

    fn resolve_root_with_source(
        &self,
        query: &str,
        source_file: Option<&str>,
    ) -> McuResult<VariableRef> {
        if let Some(v) = self.variables.iter().find(|v| v.qualified_name == query) {
            return Ok(v.clone());
        }
        let matches: Vec<&VariableRef> = self
            .variables
            .iter()
            .filter(|v| v.name == query)
            .collect();
        let addressed: Vec<&VariableRef> = matches
            .iter()
            .copied()
            .filter(|v| v.address.is_some())
            .collect();
        let effective = if !addressed.is_empty() {
            addressed
        } else {
            matches
        };

        if effective.len() > 1 {
            if let Some(src) = source_file {
                let by_cu: Vec<&VariableRef> = effective
                    .iter()
                    .copied()
                    .filter(|v| Self::cu_matches_source(&v.compilation_unit, src))
                    .collect();
                if by_cu.len() == 1 {
                    return Ok(by_cu[0].clone());
                }
            }
        }

        match effective.len() {
            0 => Err(McuError::new(
                ErrorCode::NotFound,
                FailureStage::SymbolResolve,
                format!("Variable '{query}' not found in ELF {}", self.artifact.elf_path),
                false,
                if matches!(self.artifact.debug_info, DebugInfoStatus::FullDwarf) {
                    "Verify symbol name or check optimization settings."
                } else {
                    "ELF lacks full DWARF; use explicit '<addr|sym>:<type>' read-only syntax."
                },
            )),
            1 => Ok(effective[0].clone()),
            _ => {
                let candidates: Vec<serde_json::Value> = effective
                    .iter()
                    .map(|v| {
                        serde_json::json!({
                            "qualified_name": v.qualified_name,
                            "compilation_unit": v.compilation_unit,
                            "name": v.name,
                            "address": v.address,
                            "scalar_type": v.scalar_type,
                            "type_name": v.type_name,
                        })
                    })
                    .collect();
                Err(McuError::new(
                    ErrorCode::SymbolAmbiguous,
                    FailureStage::SymbolResolve,
                    format!(
                        "Variable '{query}' is ambiguous across compilation units: {}",
                        effective
                            .iter()
                            .map(|v| v.qualified_name.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                    false,
                    "Specify the compilation-unit qualified name (e.g. 'control.c::dup_static').",
                )
                .with_details(serde_json::json!({ "candidates": candidates })))
            }
        }
    }

    fn resolve_member_chain(
        &self,
        query: &str,
        source_file: Option<&str>,
    ) -> McuResult<VariableRef> {
        let (root_name, rest) = parse_member_path(query)?;
        let root = self.resolve_root_with_source(&root_name, source_file)?;
        if rest.is_empty() {
            return Ok(root);
        }
        let mut cur_type_id = root.type_id;
        let mut cur_addr = root.address;
        let mut cur_prefix = root.qualified_name.clone();
        let mut last_member: Option<ExpandedMember> = None;

        for seg in rest {
            let (Some(tid), Some(addr)) = (cur_type_id, cur_addr) else {
                return Err(McuError::new(
                    ErrorCode::InvalidInput,
                    FailureStage::SymbolResolve,
                    format!("Cannot traverse '{seg}' on '{cur_prefix}': missing type or static address."),
                    false,
                    "Select a statically allocated struct or array leaf.",
                ));
            };
            let members = self.expand_type_members(tid, addr, &cur_prefix, false);
            let found = members.into_iter().find(|m| {
                if seg.starts_with('[') {
                    m.name == seg
                        || m.path.ends_with(&seg)
                } else {
                    m.name == seg || m.path.ends_with(&format!(".{seg}"))
                }
            });
            let Some(m) = found else {
                return Err(McuError::new(
                    ErrorCode::NotFound,
                    FailureStage::SymbolResolve,
                    format!("Member or index '{seg}' not found under '{cur_prefix}'."),
                    false,
                    "Check struct field name or array bounds.",
                ));
            };
            if m.is_bitfield {
                return Err(McuError::new(
                    ErrorCode::InvalidInput,
                    FailureStage::SymbolResolve,
                    format!("Bitfield '{}' is not supported for active telemetry.", m.path),
                    false,
                    "Select a byte-aligned scalar member instead.",
                ));
            }
            cur_prefix = m.path.clone();
            cur_type_id = m.type_id;
            cur_addr = m.address;
            last_member = Some(m);
        }

        let Some(m) = last_member else {
            return Ok(root);
        };
        let mut out = root;
        out.name = m.path.clone();
        out.qualified_name = m.path;
        out.address = m.address;
        out.scalar_type = m.scalar_type;
        out.width = m.scalar_type.map(|t| t.byte_size());
        out.type_name = if m.type_name.is_empty() { None } else { Some(m.type_name) };
        out.type_id = m.type_id;
        out.has_children = m.has_children;
        out.enum_values = m.enum_values;
        out.is_function_pointer = m.is_function_pointer;
        Ok(out)
    }
}

fn parse_member_path(query: &str) -> McuResult<(String, Vec<String>)> {
    let mut chars = query.chars().peekable();
    let mut root = String::new();
    while let Some(&ch) = chars.peek() {
        if ch == '.' || ch == '[' {
            break;
        }
        root.push(ch);
        chars.next();
    }
    if root.is_empty() {
        return Err(McuError::new(
            ErrorCode::InvalidInput,
            FailureStage::SymbolResolve,
            format!("Invalid variable path '{query}'."),
            false,
            "Example: motors[0].speed",
        ));
    }
    let mut segs = Vec::new();
    while let Some(ch) = chars.next() {
        match ch {
            '.' => {
                let mut field = String::new();
                while let Some(&c) = chars.peek() {
                    if c == '.' || c == '[' {
                        break;
                    }
                    field.push(c);
                    chars.next();
                }
                if field.is_empty() {
                    return Err(McuError::new(
                        ErrorCode::InvalidInput,
                        FailureStage::SymbolResolve,
                        format!("Empty member name in path '{query}'."),
                        false,
                        "Example: motors[0].speed",
                    ));
                }
                segs.push(field);
            }
            '[' => {
                let mut idx = String::new();
                let mut closed = false;
                for c in chars.by_ref() {
                    if c == ']' {
                        closed = true;
                        break;
                    }
                    idx.push(c);
                }
                if !closed || idx.trim().is_empty() || idx.trim().parse::<usize>().is_err() {
                    return Err(McuError::new(
                        ErrorCode::InvalidInput,
                        FailureStage::SymbolResolve,
                        format!("Invalid array index '[{idx}]' in path '{query}'."),
                        false,
                        "Use a constant non-negative integer index, e.g. motors[0].speed.",
                    ));
                }
                segs.push(format!("[{}]", idx.trim()));
            }
            _ => {
                return Err(McuError::new(
                    ErrorCode::InvalidInput,
                    FailureStage::SymbolResolve,
                    format!("Unexpected character '{ch}' in path '{query}'."),
                    false,
                    "Example: motors[0].speed",
                ));
            }
        }
    }
    Ok((root, segs))
}

#[cfg(test)]
mod tests {
    use super::*;
    use mcu_engine::{MemoryRegionKind, ScalarType, Writability, WritabilityReason};
    use test_elf::{build_demo_elf, DemoCompiler, DEMO_LIVE_BASE};

    #[test]
    fn parses_gcc_and_armclang_demo_elf() {
        for compiler in [DemoCompiler::Gcc, DemoCompiler::ArmClang] {
            let bytes = build_demo_elf(compiler, [0x11; 16], true);
            let idx = SymbolIndex::from_bytes(&bytes, "demo.elf".into(), "b1", false).unwrap();

            assert_eq!(idx.artifact.debug_info, DebugInfoStatus::FullDwarf);
            assert!(idx.artifact.compiler.as_deref().unwrap().contains(match compiler {
                DemoCompiler::Gcc => "GNU",
                DemoCompiler::ArmClang => "Arm Compiler",
            }));
            assert_eq!(idx.artifact.identity.as_ref().unwrap().expected_bytes, vec![0x11; 16]);

            let tick = idx.resolve("tick").unwrap();
            assert_eq!(tick.address, Some(DEMO_LIVE_BASE));
            assert_eq!(tick.scalar_type, Some(ScalarType::U32));
            assert_eq!(tick.region_kind, MemoryRegionKind::LiveSharedRam);
            assert_eq!(tick.writability, Writability::Writable);

            let kp = idx.resolve("kp_shadow").unwrap();
            assert!(kp.qualifiers.is_volatile);
            assert!(kp.qualifiers.typedef_chain.contains(&"gain_t".into()));
            assert_eq!(kp.writability, Writability::Writable);

            let ctrl = idx.resolve("ctrl").unwrap();
            assert!(ctrl.has_children, "composite struct variable 'ctrl' must be expandable");
            assert_eq!(ctrl.address, Some(test_elf::DEMO_CTRL_STRUCT_ADDR));
            let members = idx.expand_type_members(ctrl.type_id.unwrap(), ctrl.address.unwrap(), "ctrl", false);
            assert_eq!(members.len(), 3);
            assert!(members.iter().any(|m| m.name == "kp_shadow" && m.scalar_type == Some(ScalarType::F32) && m.address == Some(test_elf::DEMO_CTRL_STRUCT_ADDR)));
            assert!(members.iter().any(|m| m.name == "ki" && m.scalar_type == Some(ScalarType::F32) && m.address == Some(test_elf::DEMO_CTRL_STRUCT_ADDR + 4)));
            assert!(members.iter().any(|m| m.name == "bitfield_flags" && m.is_bitfield && m.address == Some(test_elf::DEMO_CTRL_STRUCT_ADDR + 8)));

            let ctrl_kp = idx.resolve("ctrl.kp_shadow").unwrap();
            assert_eq!(ctrl_kp.scalar_type, Some(ScalarType::F32));
            assert_eq!(ctrl_kp.writability, Writability::Writable);

            let bf = idx.resolve("ctrl.bitfield_flags").unwrap();
            assert_eq!(bf.writability, Writability::ReadOnly(WritabilityReason::BitfieldUnsupported));

            // Duplicate static symbol disambiguation
            let err = idx.resolve("dup_static").unwrap_err();
            assert_eq!(err.code, ErrorCode::SymbolAmbiguous);
            assert!(idx.resolve("control.c::dup_static").is_ok());
            assert!(idx.resolve("motor_b.c::dup_static").is_ok());

            // Non-writable diagnostics
            assert_eq!(idx.resolve("const_gain").unwrap().writability, Writability::ReadOnly(WritabilityReason::ConstQualified));
            assert_eq!(idx.resolve("narrow_u16").unwrap().writability, Writability::ReadOnly(WritabilityReason::NotNatural32Bit));
            assert_eq!(idx.resolve("flash_param").unwrap().writability, Writability::ReadOnly(WritabilityReason::NonRamRegion));
            assert_eq!(idx.resolve("ptr_var").unwrap().writability, Writability::ReadOnly(WritabilityReason::DynamicPointerChain));
            assert_eq!(idx.resolve("opt_out_var").unwrap().writability, Writability::ReadOnly(WritabilityReason::OptimizedOut));
            assert_eq!(idx.resolve("reg_var").unwrap().writability, Writability::ReadOnly(WritabilityReason::RegisterResident));
            assert_eq!(idx.resolve("stack_var").unwrap().writability, Writability::ReadOnly(WritabilityReason::StackFrameRelative));
            assert_eq!(idx.resolve("scatter_a").unwrap().writability, Writability::ReadOnly(WritabilityReason::CacheVisibilityRisk));

            // Explicit read-only address syntax
            let exp = idx.resolve("0x30000000:u32").unwrap();
            assert_eq!(exp.address, Some(0x3000_0000));
            assert!(matches!(exp.writability, Writability::ReadOnly(_)));

            // Source-file disambiguation for duplicate static variables
            let dis = idx
                .resolve_with_source("dup_static", Some("src/motor_b.c"))
                .unwrap();
            assert_eq!(dis.qualified_name, "motor_b.c::dup_static");
            let ambig = idx
                .resolve_with_source("dup_static", Some("other.c"))
                .unwrap_err();
            assert_eq!(ambig.code, ErrorCode::SymbolAmbiguous);
            assert!(ambig.details.as_ref().unwrap()["candidates"].is_array());
        }
    }

    #[test]
    fn real_freertos01_axf_resolves_enums_fn_ptrs_and_addresses() {
        let axf = Path::new(r"D:\Documents\Keil_Project\freeRTOS01\MDK-ARM\freeRTOS01\freeRTOS01.axf");
        if !axf.exists() {
            return;
        }
        let idx = SymbolIndex::from_file(axf, "qa-build", false).unwrap();
        let huart3 = idx.resolve("huart3").unwrap();
        let base = huart3.address.expect("huart3 has address");
        let tid = huart3.type_id.expect("huart3 has type_id");
        let hint = idx.describe_address(base).expect("huart3 address resolves");
        assert_eq!(hint.name, "huart3");
        assert_eq!(hint.kind, "data");

        let members = idx.expand_type_members(tid, base, "huart3", false);
        let lock = members.iter().find(|m| m.name == "Lock").expect("Lock member");
        assert!(
            lock.enum_values.iter().any(|(v, n)| *v == 0 && n == "HAL_UNLOCKED"),
            "Lock enum_values missing HAL_UNLOCKED: {:?}",
            lock.enum_values
        );
        let gstate = members.iter().find(|m| m.name == "gState").expect("gState member");
        assert!(
            gstate.enum_values.iter().any(|(v, n)| *v == 0x20 && n == "HAL_UART_STATE_READY"),
            "gState enum_values missing HAL_UART_STATE_READY: {:?}",
            gstate.enum_values
        );
        let tx_cb = members
            .iter()
            .find(|m| m.name == "TxHalfCpltCallback")
            .expect("TxHalfCpltCallback member");
        assert!(tx_cb.is_function_pointer, "expected function pointer flag");
        assert!(
            !tx_cb.type_name.contains("unknown"),
            "expected readable fn ptr type, got '{}'",
            tx_cb.type_name
        );

        let fn_sym = idx
            .functions
            .iter()
            .find(|f| f.name == "HAL_UART_TxHalfCpltCallback")
            .expect("HAL_UART_TxHalfCpltCallback symbol");
        let fn_hint = idx
            .describe_address(fn_sym.address | 1)
            .expect("Thumb callback address resolves");
        assert_eq!(fn_hint.name, "HAL_UART_TxHalfCpltCallback");
        assert_eq!(fn_hint.kind, "function");
        assert_eq!(idx.lookup_enum_value("HAL_UART_STATE_READY"), Some(0x20));
        assert_eq!(idx.lookup_enum_value("HAL_UNLOCKED"), Some(0));
    }
}
