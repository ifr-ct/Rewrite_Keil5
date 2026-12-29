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

    pub fn resolve(&self, query: &str) -> McuResult<VariableRef> {
        // Explicit address/symbol:type mode
        if query.contains(':') && !query.contains("::") {
            return elf::parse_explicit_ref(query, &self.artifact.build_id, &self.regions, &self.elf_symbols);
        }

        // Exact qualified match (cu::symbol)
        if let Some(v) = self.variables.iter().find(|v| v.qualified_name == query) {
            return Ok(v.clone());
        }

        // Short name match
        let matches: Vec<&VariableRef> = self.variables.iter().filter(|v| v.name == query).collect();
        let addressed: Vec<&VariableRef> = matches.iter().copied().filter(|v| v.address.is_some()).collect();
        let effective = if !addressed.is_empty() {
            addressed
        } else {
            matches
        };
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
                let candidates: Vec<String> = effective.iter().map(|v| v.qualified_name.clone()).collect();
                Err(McuError::new(
                    ErrorCode::SymbolAmbiguous,
                    FailureStage::SymbolResolve,
                    format!("Variable '{query}' is ambiguous across compilation units: {candidates:?}"),
                    false,
                    "Specify the compilation-unit qualified name (e.g. 'control.c::dup_static').",
                )
                .with_details(serde_json::json!({ "candidates": candidates })))
            }
        }
    }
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
        }
    }
}
