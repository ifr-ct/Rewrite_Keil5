use crate::elf::find_region_for;
use gimli::{
    AttributeValue, DebuggingInformationEntry, Dwarf, DwarfSections, EndianSlice, RunTimeEndian,
    Unit, UnitOffset,
};
use mcu_engine::{
    decode_scalar_bytes, CoreRegisters, LocalVariable, MemoryRegion, MemoryRegionKind, ScalarType,
    TypeQualifiers, VariableRef, Writability, WritabilityReason,
};
use object::{Object, ObjectSection};
use std::borrow::Cow;
use std::collections::HashMap;
use serde::{Deserialize, Serialize};

type R<'a> = EndianSlice<'a, RunTimeEndian>;

#[derive(Debug, Clone)]
pub enum LocalLocation {
    CallFrameCfa,
    FixedAddr(u64),
    Register(u16),
    FbReg(i64),
    RegOffset(u16, i64),
    LocationList(Vec<(u64, u64, Box<LocalLocation>)>),
    OptimizedOut,
}

#[derive(Debug, Clone)]
pub struct LocalVarDef {
    pub name: String,
    pub is_param: bool,
    pub type_name: String,
    pub scalar_type: Option<ScalarType>,
    pub byte_size: Option<usize>,
    pub is_pointer: bool,
    pub scope_low_pc: Option<u64>,
    pub scope_high_pc: Option<u64>,
    pub location: LocalLocation,
}

#[derive(Debug, Clone)]
pub struct SubprogramDebugInfo {
    pub name: String,
    pub low_pc: u64,
    pub high_pc: u64,
    pub return_type: String,
    pub signature: String,
    pub frame_base: Option<LocalLocation>,
    pub locals: Vec<LocalVarDef>,
}

#[derive(Debug, Clone)]
struct ResolvedType {
    type_name: String,
    scalar: Option<ScalarType>,
    width: Option<usize>,
    qualifiers: TypeQualifiers,
    struct_members: Vec<StructMember>,
    is_pointer: bool,
    reject_reason: Option<(WritabilityReason, String)>,
}

#[derive(Debug, Clone)]
struct StructMember {
    name: String,
    offset: u64,
    scalar: Option<ScalarType>,
    width: Option<usize>,
    qualifiers: TypeQualifiers,
    is_bitfield: bool,
    is_pointer: bool,
}

#[derive(Debug, Clone)]
pub struct DwarfFieldDef {
    pub name: String,
    pub offset: u64,
    pub type_id: u32,
    pub is_bitfield: bool,
    pub is_inheritance: bool,
}

#[derive(Debug, Clone)]
pub enum DwarfTypeKind {
    Scalar(ScalarType),
    Enum { scalar: Option<ScalarType>, enumerators: Vec<(i64, String)> },
    Pointer { pointee: Option<u32> },
    Subroutine,
    Struct { fields: Vec<DwarfFieldDef> },
    Class { fields: Vec<DwarfFieldDef> },
    Union { fields: Vec<DwarfFieldDef> },
    Array { elem: Option<u32>, count: Option<u64> },
    Opaque,
}

#[derive(Debug, Clone)]
pub struct DwarfTypeEntry {
    pub name: String,
    pub byte_size: Option<usize>,
    pub kind: DwarfTypeKind,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExpandedMember {
    pub name: String,
    pub path: String,
    pub address: Option<u64>,
    pub width: Option<usize>,
    pub scalar_type: Option<ScalarType>,
    pub type_name: String,
    pub is_pointer: bool,
    pub is_bitfield: bool,
    pub has_children: bool,
    pub type_id: Option<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub enum_values: Vec<(i64, String)>,
    #[serde(default)]
    pub is_function_pointer: bool,
}

#[derive(Debug, Clone)]
pub struct DwarfParseOutput {
    pub variables: Vec<VariableRef>,
    pub compiler: Option<String>,
    pub subprograms: Vec<SubprogramDebugInfo>,
    pub type_table: Vec<DwarfTypeEntry>,
}

pub fn parse_dwarf_variables(
    file: &object::File<'_>,
    build_id: &str,
    regions: &[MemoryRegion],
    allow_cacheable_ram_write: bool,
) -> DwarfParseOutput {
    let endian = if file.is_little_endian() {
        RunTimeEndian::Little
    } else {
        RunTimeEndian::Big
    };

    let load_section = |id: gimli::SectionId| -> Result<Cow<'_, [u8]>, gimli::Error> {
        Ok(match file.section_by_name(id.name()) {
            Some(sec) => sec.uncompressed_data().unwrap_or(Cow::Borrowed(&[])),
            None => Cow::Borrowed(&[]),
        })
    };

    let dwarf_cow = match DwarfSections::load(load_section) {
        Ok(d) => d,
        Err(_) => {
            return DwarfParseOutput {
                variables: Vec::new(),
                compiler: None,
                subprograms: Vec::new(),
                type_table: Vec::new(),
            }
        }
    };
    let dwarf = dwarf_cow.borrow(|s| EndianSlice::new(s.as_ref(), endian));

    // Collect all compilation units so cross-CU DW_FORM_ref_addr (DebugInfoRef) resolves cleanly.
    let mut units: Vec<Unit<R<'_>>> = Vec::new();
    let mut iter = dwarf.units();
    while let Ok(Some(header)) = iter.next() {
        if let Ok(unit) = dwarf.unit(header) {
            units.push(unit);
        }
    }

    let mut variables = Vec::new();
    let mut subprograms: Vec<SubprogramDebugInfo> = Vec::new();
    let mut detected_compiler: Option<String> = None;
    let mut type_table: Vec<DwarfTypeEntry> = Vec::new();
    let mut type_cache: HashMap<(usize, usize), u32> = HashMap::new();

    for (unit_idx, unit) in units.iter().enumerate() {
        let mut entries = unit.entries();
        let mut cu_name = "<unknown_cu>".to_string();
        let mut depth: isize = -1;
        let mut active_sub_depth: Option<(isize, usize)> = None;
        let mut scope_stack: Vec<(isize, u64, u64)> = Vec::new();

        while let Ok(Some((delta_depth, entry))) = entries.next_dfs() {
            depth += delta_depth;
            if let Some((sub_d, _)) = active_sub_depth {
                if depth <= sub_d {
                    active_sub_depth = None;
                    scope_stack.clear();
                }
            }
            while let Some(&(sd, _, _)) = scope_stack.last() {
                if depth <= sd {
                    scope_stack.pop();
                } else {
                    break;
                }
            }

            if entry.tag() == gimli::DW_TAG_compile_unit {
                if let Ok(Some(attr)) = entry.attr_value(gimli::DW_AT_name) {
                    if let Some(s) = attr_to_string(&dwarf, unit, attr) {
                        cu_name = s;
                    }
                }
                if detected_compiler.is_none() {
                    if let Ok(Some(attr)) = entry.attr_value(gimli::DW_AT_producer) {
                        if let Some(prod) = attr_to_string(&dwarf, unit, attr) {
                            detected_compiler = Some(prod);
                        }
                    }
                }
                continue;
            }

            if entry.tag() == gimli::DW_TAG_subprogram {
                if let Some((low_pc, high_pc)) = parse_pc_range(entry) {
                    let name = entry
                        .attr_value(gimli::DW_AT_name)
                        .ok()
                        .flatten()
                        .and_then(|a| attr_to_string(&dwarf, unit, a))
                        .unwrap_or_else(|| format!("sub_{low_pc:x}"));
                    let frame_base = entry
                        .attr_value(gimli::DW_AT_frame_base)
                        .ok()
                        .flatten()
                        .map(|a| parse_local_location(&dwarf, unit, a));
                    let return_type = find_type_target(entry, unit_idx, &units)
                        .map(|(t_ui, t_off)| resolve_type(&dwarf, &units, t_ui, t_off, 0).type_name)
                        .unwrap_or_else(|| "void".into());
                    let sub_idx = subprograms.len();
                    subprograms.push(SubprogramDebugInfo {
                        name,
                        low_pc,
                        high_pc,
                        return_type,
                        signature: String::new(),
                        frame_base,
                        locals: Vec::new(),
                    });
                    active_sub_depth = Some((depth, sub_idx));
                    scope_stack.clear();
                }
                continue;
            }

            if entry.tag() == gimli::DW_TAG_lexical_block && active_sub_depth.is_some() {
                if let Some((low_pc, high_pc)) = parse_pc_range(entry) {
                    scope_stack.push((depth, low_pc, high_pc));
                }
                continue;
            }

            // Inside a subprogram: collect formal parameters and local variables.
            if let Some((_, sub_idx)) = active_sub_depth {
                if entry.tag() == gimli::DW_TAG_formal_parameter
                    || entry.tag() == gimli::DW_TAG_variable
                {
                    let Some(name) = entry
                        .attr_value(gimli::DW_AT_name)
                        .ok()
                        .flatten()
                        .and_then(|a| attr_to_string(&dwarf, unit, a))
                    else {
                        continue;
                    };
                    let type_target = find_type_target(entry, unit_idx, &units);
                    let resolved_type = type_target
                        .map(|(t_unit_idx, t_off)| resolve_type(&dwarf, &units, t_unit_idx, t_off, 0))
                        .unwrap_or_else(|| ResolvedType {
                            type_name: "unknown".into(),
                            scalar: None,
                            width: None,
                            qualifiers: TypeQualifiers::default(),
                            struct_members: Vec::new(),
                            is_pointer: false,
                            reject_reason: Some((WritabilityReason::UnknownType, "Missing DW_AT_type".into())),
                        });
                    let location = entry
                        .attr_value(gimli::DW_AT_location)
                        .ok()
                        .flatten()
                        .map(|a| parse_local_location(&dwarf, unit, a))
                        .unwrap_or(LocalLocation::OptimizedOut);
                    let (scope_low_pc, scope_high_pc) = scope_stack
                        .last()
                        .map(|&(_, lo, hi)| (Some(lo), Some(hi)))
                        .unwrap_or((None, None));
                    subprograms[sub_idx].locals.push(LocalVarDef {
                        name,
                        is_param: entry.tag() == gimli::DW_TAG_formal_parameter,
                        type_name: resolved_type.type_name,
                        scalar_type: resolved_type.scalar,
                        byte_size: resolved_type.width,
                        is_pointer: resolved_type.is_pointer,
                        scope_low_pc,
                        scope_high_pc,
                        location,
                    });
                }
                continue;
            }

            if entry.tag() != gimli::DW_TAG_variable {
                continue;
            }

            // Skip extern declarations in headers (no storage location)
            if matches!(
                entry.attr_value(gimli::DW_AT_declaration),
                Ok(Some(AttributeValue::Flag(true)))
            ) {
                continue;
            }

            let Some(name) = entry
                .attr_value(gimli::DW_AT_name)
                .ok()
                .flatten()
                .and_then(|a| attr_to_string(&dwarf, unit, a))
            else {
                continue;
            };

            let qualified_name = format!("{cu_name}::{name}");
            let (addr_opt, loc_reject) = classify_location(entry, unit);

            let type_target = find_type_target(entry, unit_idx, &units);
            let root_type_id = type_target
                .map(|(t_ui, t_off)| intern_type(&dwarf, &units, t_ui, t_off, &mut type_table, &mut type_cache, 0));
            let resolved_type = type_target
                .map(|(t_unit_idx, t_off)| resolve_type(&dwarf, &units, t_unit_idx, t_off, 0))
                .unwrap_or_else(|| ResolvedType {
                    type_name: "unknown".into(),
                    scalar: None,
                    width: None,
                    qualifiers: TypeQualifiers::default(),
                    struct_members: Vec::new(),
                    is_pointer: false,
                    reject_reason: Some((WritabilityReason::UnknownType, "Missing DW_AT_type".into())),
                });

            let root_has_children = root_type_id
                .map(|tid| type_has_expandable_children(&type_table, tid, 0))
                .unwrap_or(false);

            // For composite types (struct/class/union), emit the parent node so Live Watch can expand it.
            if root_has_children {
                let (rkind, rname, _) = addr_opt
                    .map(|a| find_region_for(regions, a, resolved_type.width.unwrap_or(0) as u64))
                    .unwrap_or((MemoryRegionKind::Unknown, None, None));
                let (p_writability, p_reason) = if let Some((rr, msg)) = &loc_reject {
                    (Writability::ReadOnly(rr.clone()), Some(msg.clone()))
                } else if resolved_type.is_pointer {
                    (
                        Writability::ReadOnly(WritabilityReason::DynamicPointerChain),
                        Some("Pointer type requires dynamic dereference.".into()),
                    )
                } else {
                    (
                        Writability::ReadOnly(WritabilityReason::UnknownType),
                        Some("Composite type; expand to inspect members.".into()),
                    )
                };
                let (root_enum_values, root_is_fn_ptr) = root_type_id
                    .map(|tid| type_symbol_meta(&type_table, tid))
                    .unwrap_or_default();
                variables.push(VariableRef {
                    build_id: build_id.to_string(),
                    compilation_unit: cu_name.clone(),
                    name: name.clone(),
                    qualified_name: qualified_name.clone(),
                    address: addr_opt,
                    width: resolved_type.width,
                    scalar_type: None,
                    type_name: root_type_id
                        .and_then(|tid| type_table.get(tid as usize).map(|t| t.name.clone()))
                        .or_else(|| Some(resolved_type.type_name.clone())),
                    has_children: true,
                    type_id: root_type_id,
                    enum_values: root_enum_values,
                    is_function_pointer: root_is_fn_ptr,
                    qualifiers: resolved_type.qualifiers.clone(),
                    region_kind: rkind,
                    region_name: rname,
                    writability: p_writability,
                    reason: p_reason,
                });
            }

            // Emit flattened direct struct/class members for backwards compatibility (e.g. ctrl.kp_shadow)
            if !resolved_type.struct_members.is_empty() {
                for m in &resolved_type.struct_members {
                    let m_addr = addr_opt.map(|base| base.saturating_add(m.offset));
                    let m_name = format!("{name}.{}", m.name);
                    let m_qname = format!("{cu_name}::{m_name}");
                    let (rkind, rname, cacheable) = m_addr
                        .map(|a| find_region_for(regions, a, m.width.unwrap_or(0) as u64))
                        .unwrap_or((MemoryRegionKind::Unknown, None, None));

                    let (writability, reason) = if let Some((rr, msg)) = &loc_reject {
                        (Writability::ReadOnly(rr.clone()), Some(msg.clone()))
                    } else if m.is_bitfield {
                        (
                            Writability::ReadOnly(WritabilityReason::BitfieldUnsupported),
                            Some("Struct bitfield member cannot be safely tuned.".into()),
                        )
                    } else if m.is_pointer {
                        (
                            Writability::ReadOnly(WritabilityReason::DynamicPointerChain),
                            Some("Pointer member requires dynamic dereference.".into()),
                        )
                    } else {
                        compute_writability(
                            m_addr,
                            m.scalar,
                            &m.qualifiers,
                            rkind,
                            cacheable,
                            allow_cacheable_ram_write,
                            None,
                        )
                    };

                    variables.push(VariableRef {
                        build_id: build_id.to_string(),
                        compilation_unit: cu_name.clone(),
                        name: m_name,
                        qualified_name: m_qname,
                        address: m_addr,
                        width: m.width,
                        scalar_type: m.scalar,
                        type_name: None,
                        has_children: false,
                        type_id: None,
                        enum_values: Vec::new(),
                        is_function_pointer: false,
                        qualifiers: m.qualifiers.clone(),
                        region_kind: rkind,
                        region_name: rname,
                        writability,
                        reason,
                    });
                }
                continue;
            }

            // If we already emitted this composite variable (e.g. class/union/array/ptr-to-struct), skip duplicate leaf.
            if root_has_children {
                continue;
            }

            let (rkind, rname, cacheable) = addr_opt
                .map(|a| find_region_for(regions, a, resolved_type.width.unwrap_or(0) as u64))
                .unwrap_or((MemoryRegionKind::Unknown, None, None));

            let (writability, reason) = if let Some((rr, msg)) = loc_reject {
                (Writability::ReadOnly(rr), Some(msg))
            } else if resolved_type.is_pointer {
                (
                    Writability::ReadOnly(WritabilityReason::DynamicPointerChain),
                    Some("Pointer type requires dynamic dereference.".into()),
                )
            } else {
                compute_writability(
                    addr_opt,
                    resolved_type.scalar,
                    &resolved_type.qualifiers,
                    rkind,
                    cacheable,
                    allow_cacheable_ram_write,
                    resolved_type.reject_reason,
                )
            };

            let (root_enum_values, root_is_fn_ptr) = root_type_id
                .map(|tid| type_symbol_meta(&type_table, tid))
                .unwrap_or_default();
            variables.push(VariableRef {
                build_id: build_id.to_string(),
                compilation_unit: cu_name.clone(),
                name,
                qualified_name,
                address: addr_opt,
                width: resolved_type.width,
                scalar_type: resolved_type.scalar,
                type_name: Some(resolved_type.type_name),
                has_children: false,
                type_id: root_type_id,
                enum_values: root_enum_values,
                is_function_pointer: root_is_fn_ptr,
                qualifiers: resolved_type.qualifiers,
                region_kind: rkind,
                region_name: rname,
                writability,
                reason,
            });
        }
    }

    // Deduplicate global variables that share the exact same (name, Some(address)) across CUs
    let mut seen = std::collections::HashSet::new();
    variables.retain(|v| match v.address {
        Some(addr) => seen.insert((v.name.clone(), addr)),
        None => true,
    });

    for sub in &mut subprograms {
        let params: Vec<&str> = sub
            .locals
            .iter()
            .filter(|l| l.is_param)
            .map(|l| l.type_name.as_str())
            .collect();
        sub.signature = format!("{} f({})", sub.return_type, params.join(","));
    }
    subprograms.sort_by_key(|s| s.low_pc);

    DwarfParseOutput {
        variables,
        compiler: detected_compiler,
        subprograms,
        type_table,
    }
}

fn type_symbol_meta(type_table: &[DwarfTypeEntry], type_id: u32) -> (Vec<(i64, String)>, bool) {
    let Some(mt) = type_table.get(type_id as usize) else {
        return (Vec::new(), false);
    };
    let enum_values = match &mt.kind {
        DwarfTypeKind::Enum { enumerators, .. } => enumerators.clone(),
        _ => Vec::new(),
    };
    let is_fn_ptr = match mt.kind {
        DwarfTypeKind::Pointer { pointee: Some(pid) } => matches!(
            type_table.get(pid as usize).map(|e| &e.kind),
            Some(DwarfTypeKind::Subroutine)
        ),
        _ => false,
    };
    (enum_values, is_fn_ptr)
}

fn type_has_expandable_children(type_table: &[DwarfTypeEntry], type_id: u32, depth: u32) -> bool {
    if depth > 4 {
        return false;
    }
    let Some(t) = type_table.get(type_id as usize) else {
        return false;
    };
    match &t.kind {
        DwarfTypeKind::Struct { fields }
        | DwarfTypeKind::Class { fields }
        | DwarfTypeKind::Union { fields } => !fields.is_empty(),
        DwarfTypeKind::Array { count, .. } => count.unwrap_or(0) > 0,
        DwarfTypeKind::Pointer { pointee: Some(pid) } => {
            if let Some(pt) = type_table.get(*pid as usize) {
                matches!(
                    pt.kind,
                    DwarfTypeKind::Struct { .. }
                        | DwarfTypeKind::Class { .. }
                        | DwarfTypeKind::Union { .. }
                        | DwarfTypeKind::Array { .. }
                )
            } else {
                false
            }
        }
        _ => false,
    }
}

fn intern_type<'a>(
    dwarf: &Dwarf<R<'a>>,
    units: &'a [Unit<R<'a>>],
    unit_idx: usize,
    offset: UnitOffset<usize>,
    table: &mut Vec<DwarfTypeEntry>,
    cache: &mut HashMap<(usize, usize), u32>,
    depth: u32,
) -> u32 {
    let key = (unit_idx, offset.0);
    if let Some(&existing) = cache.get(&key) {
        return existing;
    }
    let placeholder_id = table.len() as u32;
    table.push(DwarfTypeEntry {
        name: "unknown".into(),
        byte_size: None,
        kind: DwarfTypeKind::Opaque,
    });
    cache.insert(key, placeholder_id);

    if depth > 24 {
        return placeholder_id;
    }

    let unit = &units[unit_idx];
    let Ok(entry) = unit.entry(offset) else {
        return placeholder_id;
    };

    let next_type = || {
        entry
            .attr_value(gimli::DW_AT_type)
            .ok()
            .flatten()
            .and_then(|a| resolve_type_target(a, unit_idx, units))
    };

    let byte_size = entry
        .attr_value(gimli::DW_AT_byte_size)
        .ok()
        .flatten()
        .and_then(|a| a.udata_value())
        .map(|v| v as usize);

    let name_opt = entry
        .attr_value(gimli::DW_AT_name)
        .ok()
        .flatten()
        .and_then(|a| attr_to_string(dwarf, unit, a));

    let built = match entry.tag() {
        gimli::DW_TAG_const_type => {
            if let Some((ui, o)) = next_type() {
                let inner_id = intern_type(dwarf, units, ui, o, table, cache, depth + 1);
                let mut inner = table[inner_id as usize].clone();
                inner.name = format!("const {}", inner.name);
                inner
            } else {
                DwarfTypeEntry { name: "const void".into(), byte_size, kind: DwarfTypeKind::Opaque }
            }
        }
        gimli::DW_TAG_volatile_type => {
            if let Some((ui, o)) = next_type() {
                let inner_id = intern_type(dwarf, units, ui, o, table, cache, depth + 1);
                let mut inner = table[inner_id as usize].clone();
                inner.name = format!("volatile {}", inner.name);
                inner
            } else {
                DwarfTypeEntry { name: "volatile void".into(), byte_size, kind: DwarfTypeKind::Opaque }
            }
        }
        gimli::DW_TAG_typedef => {
            if let Some((ui, o)) = next_type() {
                let inner_id = intern_type(dwarf, units, ui, o, table, cache, depth + 1);
                let mut inner = table[inner_id as usize].clone();
                if let Some(n) = name_opt {
                    inner.name = n;
                }
                inner
            } else {
                DwarfTypeEntry {
                    name: name_opt.unwrap_or_else(|| "typedef".into()),
                    byte_size,
                    kind: DwarfTypeKind::Opaque,
                }
            }
        }
        gimli::DW_TAG_pointer_type => {
            let pointee = next_type()
                .map(|(ui, o)| intern_type(dwarf, units, ui, o, table, cache, depth + 1));
            let p_name = pointee
                .and_then(|pid| table.get(pid as usize).map(|e| e.name.clone()))
                .unwrap_or_else(|| "void".into());
            DwarfTypeEntry {
                name: format!("{p_name} *"),
                byte_size: byte_size.or(Some(4)),
                kind: DwarfTypeKind::Pointer { pointee },
            }
        }
        gimli::DW_TAG_subroutine_type => {
            let ret_name = next_type()
                .map(|(ui, o)| {
                    let rid = intern_type(dwarf, units, ui, o, table, cache, depth + 1);
                    table[rid as usize].name.clone()
                })
                .unwrap_or_else(|| "void".into());
            DwarfTypeEntry {
                name: format!("{ret_name} f()"),
                byte_size: None,
                kind: DwarfTypeKind::Subroutine,
            }
        }
        gimli::DW_TAG_enumeration_type => {
            let mut enumerators = Vec::new();
            let mut has_negative = false;
            if let Ok(mut tree) = unit.entries_tree(Some(offset)) {
                if let Ok(root) = tree.root() {
                    let mut children = root.children();
                    while let Ok(Some(child)) = children.next() {
                        let ce = child.entry();
                        if ce.tag() != gimli::DW_TAG_enumerator {
                            continue;
                        }
                        let Some(ename) = ce
                            .attr_value(gimli::DW_AT_name)
                            .ok()
                            .flatten()
                            .and_then(|a| attr_to_string(dwarf, unit, a))
                        else {
                            continue;
                        };
                        let val_opt = ce
                            .attr_value(gimli::DW_AT_const_value)
                            .ok()
                            .flatten()
                            .and_then(|a| a.sdata_value().or_else(|| a.udata_value().map(|u| u as i64)));
                        if let Some(v) = val_opt {
                            if v < 0 {
                                has_negative = true;
                            }
                            enumerators.push((v, ename));
                        }
                    }
                }
            }
            let underlying = next_type().map(|(ui, o)| {
                let uid = intern_type(dwarf, units, ui, o, table, cache, depth + 1);
                table[uid as usize].clone()
            });
            let eff_size = byte_size.or_else(|| underlying.as_ref().and_then(|u| u.byte_size));
            let underlying_signed = matches!(
                underlying.as_ref().map(|u| &u.kind),
                Some(DwarfTypeKind::Scalar(ScalarType::I8 | ScalarType::I16 | ScalarType::I32))
            );
            let is_signed = has_negative || underlying_signed;
            let scalar = match (eff_size, is_signed) {
                (Some(1), true) => Some(ScalarType::I8),
                (Some(1), false) => Some(ScalarType::U8),
                (Some(2), true) => Some(ScalarType::I16),
                (Some(2), false) => Some(ScalarType::U16),
                (Some(4), true) => Some(ScalarType::I32),
                (Some(4), false) => Some(ScalarType::U32),
                _ => match underlying.as_ref().map(|u| &u.kind) {
                    Some(DwarfTypeKind::Scalar(st)) => Some(*st),
                    _ => None,
                },
            };
            DwarfTypeEntry {
                name: name_opt.unwrap_or_else(|| "enum".into()),
                byte_size: eff_size,
                kind: DwarfTypeKind::Enum { scalar, enumerators },
            }
        }
        gimli::DW_TAG_base_type => {
            let encoding = entry
                .attr_value(gimli::DW_AT_encoding)
                .ok()
                .flatten()
                .and_then(|a| match a {
                    AttributeValue::Encoding(e) => Some(e),
                    _ => None,
                });
            let scalar = match (encoding, byte_size) {
                (Some(gimli::DW_ATE_float), Some(4)) => Some(ScalarType::F32),
                (Some(gimli::DW_ATE_signed), Some(4)) => Some(ScalarType::I32),
                (Some(gimli::DW_ATE_unsigned), Some(4)) => Some(ScalarType::U32),
                (Some(gimli::DW_ATE_signed), Some(2)) => Some(ScalarType::I16),
                (Some(gimli::DW_ATE_unsigned), Some(2)) => Some(ScalarType::U16),
                (Some(gimli::DW_ATE_signed), Some(1))
                | (Some(gimli::DW_ATE_signed_char), Some(1)) => Some(ScalarType::I8),
                (Some(gimli::DW_ATE_unsigned), Some(1))
                | (Some(gimli::DW_ATE_unsigned_char), Some(1))
                | (Some(gimli::DW_ATE_boolean), Some(1)) => Some(ScalarType::U8),
                _ => None,
            };
            DwarfTypeEntry {
                name: name_opt.unwrap_or_else(|| "scalar".into()),
                byte_size,
                kind: scalar.map(DwarfTypeKind::Scalar).unwrap_or(DwarfTypeKind::Opaque),
            }
        }
        gimli::DW_TAG_array_type => {
            let elem = next_type()
                .map(|(ui, o)| intern_type(dwarf, units, ui, o, table, cache, depth + 1));
            let mut count: Option<u64> = None;
            if let Ok(mut tree) = unit.entries_tree(Some(offset)) {
                if let Ok(root) = tree.root() {
                    let mut children = root.children();
                    while let Ok(Some(child)) = children.next() {
                        let ce = child.entry();
                        if ce.tag() != gimli::DW_TAG_subrange_type {
                            continue;
                        }
                        if let Ok(Some(c)) = ce.attr_value(gimli::DW_AT_count) {
                            if let Some(u) = c.udata_value() {
                                count = Some(count.map(|p| p.saturating_mul(u)).unwrap_or(u));
                            }
                        } else if let Ok(Some(ub)) = ce.attr_value(gimli::DW_AT_upper_bound) {
                            if let Some(u) = ub.udata_value() {
                                let dim = u.saturating_add(1);
                                count = Some(count.map(|p| p.saturating_mul(dim)).unwrap_or(dim));
                            }
                        }
                    }
                }
            }
            let e_name = elem
                .and_then(|eid| table.get(eid as usize).map(|e| e.name.clone()))
                .unwrap_or_else(|| "elem".into());
            let label = match count {
                Some(n) => format!("{e_name}[{n}]"),
                None => format!("{e_name}[]"),
            };
            let total_size = byte_size.or_else(|| {
                let esz = elem.and_then(|eid| table.get(eid as usize).and_then(|e| e.byte_size))?;
                let c = count?;
                Some(esz.saturating_mul(c as usize))
            });
            DwarfTypeEntry {
                name: label,
                byte_size: total_size,
                kind: DwarfTypeKind::Array { elem, count },
            }
        }
        gimli::DW_TAG_structure_type | gimli::DW_TAG_class_type | gimli::DW_TAG_union_type => {
            let tag = entry.tag();
            let mut fields = Vec::new();
            if let Ok(mut tree) = unit.entries_tree(Some(offset)) {
                if let Ok(root) = tree.root() {
                    let mut children = root.children();
                    while let Ok(Some(child)) = children.next() {
                        let ce = child.entry();
                        let ctag = ce.tag();
                        if ctag != gimli::DW_TAG_member && ctag != gimli::DW_TAG_inheritance {
                            continue;
                        }
                        let is_declaration = ce
                            .attr_value(gimli::DW_AT_declaration)
                            .ok()
                            .flatten()
                            .is_some_and(|a| matches!(a, AttributeValue::Flag(true)));
                        if ctag == gimli::DW_TAG_member && is_declaration {
                            continue;
                        }
                        let is_inheritance = ctag == gimli::DW_TAG_inheritance;
                        let Some(ft_target) = ce
                            .attr_value(gimli::DW_AT_type)
                            .ok()
                            .flatten()
                            .and_then(|a| resolve_type_target(a, unit_idx, units))
                        else {
                            continue;
                        };
                        let ft_id = intern_type(dwarf, units, ft_target.0, ft_target.1, table, cache, depth + 1);
                        let fname = ce
                            .attr_value(gimli::DW_AT_name)
                            .ok()
                            .flatten()
                            .and_then(|a| attr_to_string(dwarf, unit, a))
                            .unwrap_or_else(|| {
                                if is_inheritance {
                                    format!("<base:{}>", table[ft_id as usize].name)
                                } else {
                                    "<anon>".into()
                                }
                            });
                        let foff = if tag == gimli::DW_TAG_union_type {
                            0
                        } else {
                            ce.attr_value(gimli::DW_AT_data_member_location)
                                .ok()
                                .flatten()
                                .and_then(|a| parse_member_location(a, unit))
                                .unwrap_or(0)
                        };
                        let is_bitfield = ce.attr_value(gimli::DW_AT_bit_size).ok().flatten().is_some()
                            || ce.attr_value(gimli::DW_AT_data_bit_offset).ok().flatten().is_some()
                            || ce.attr_value(gimli::DW_AT_bit_offset).ok().flatten().is_some();
                        fields.push(DwarfFieldDef {
                            name: fname,
                            offset: foff,
                            type_id: ft_id,
                            is_bitfield,
                            is_inheritance,
                        });
                    }
                }
            }
            let prefix_kw = match tag {
                gimli::DW_TAG_class_type => "class",
                gimli::DW_TAG_union_type => "union",
                _ => "struct",
            };
            let display_name = match name_opt {
                Some(n) => format!("{prefix_kw} {n}"),
                None => prefix_kw.to_string(),
            };
            let kind = match tag {
                gimli::DW_TAG_class_type => DwarfTypeKind::Class { fields },
                gimli::DW_TAG_union_type => DwarfTypeKind::Union { fields },
                _ => DwarfTypeKind::Struct { fields },
            };
            DwarfTypeEntry { name: display_name, byte_size, kind }
        }
        _ => DwarfTypeEntry {
            name: name_opt.unwrap_or_else(|| "unknown".into()),
            byte_size,
            kind: DwarfTypeKind::Opaque,
        },
    };

    table[placeholder_id as usize] = built;
    placeholder_id
}

pub fn expand_dwarf_type(
    table: &[DwarfTypeEntry],
    type_id: u32,
    base_address: u64,
    prefix: &str,
    deref: bool,
) -> Vec<ExpandedMember> {
    let Some(entry) = table.get(type_id as usize) else {
        return Vec::new();
    };
    let effective_id = if deref {
        match entry.kind {
            DwarfTypeKind::Pointer { pointee: Some(pid) } => pid,
            _ => return Vec::new(),
        }
    } else {
        type_id
    };
    let Some(eff) = table.get(effective_id as usize) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let push_member = |out: &mut Vec<ExpandedMember>,
                       name: String,
                       path: String,
                       addr: Option<u64>,
                       tid: u32,
                       is_bitfield: bool| {
        let Some(mt) = table.get(tid as usize) else {
            return;
        };
        let scalar_type = match mt.kind {
            DwarfTypeKind::Scalar(st) => Some(st),
            DwarfTypeKind::Enum { scalar, .. } => scalar,
            _ => None,
        };
        let is_pointer = matches!(mt.kind, DwarfTypeKind::Pointer { .. });
        let (enum_values, is_function_pointer) = type_symbol_meta(table, tid);
        let has_children = type_has_expandable_children(table, tid, 0);
        out.push(ExpandedMember {
            name,
            path,
            address: addr,
            width: mt.byte_size,
            scalar_type,
            type_name: mt.name.clone(),
            is_pointer,
            is_bitfield,
            has_children,
            type_id: Some(tid),
            enum_values,
            is_function_pointer,
        });
    };

    match &eff.kind {
        DwarfTypeKind::Struct { fields }
        | DwarfTypeKind::Class { fields }
        | DwarfTypeKind::Union { fields } => {
            for f in fields {
                let m_addr = base_address.checked_add(f.offset);
                let path = if deref {
                    format!("{prefix}->{}", f.name)
                } else {
                    format!("{prefix}.{}", f.name)
                };
                push_member(&mut out, f.name.clone(), path, m_addr, f.type_id, f.is_bitfield);
            }
        }
        DwarfTypeKind::Array { elem: Some(eid), count } => {
            let elem_size = table.get(*eid as usize).and_then(|e| e.byte_size).unwrap_or(0) as u64;
            let max_items = count.unwrap_or(0).min(64);
            for i in 0..max_items {
                let name = format!("[{i}]");
                let path = format!("{prefix}[{i}]");
                let addr = if elem_size > 0 {
                    base_address.checked_add(i.saturating_mul(elem_size))
                } else {
                    None
                };
                push_member(&mut out, name, path, addr, *eid, false);
            }
        }
        _ => {}
    }
    out
}

fn find_type_target<'a>(
    entry: &DebuggingInformationEntry<'_, '_, R<'a>>,
    cur_idx: usize,
    units: &'a [Unit<R<'a>>],
) -> Option<(usize, UnitOffset<usize>)> {
    if let Ok(Some(attr)) = entry.attr_value(gimli::DW_AT_type) {
        if let Some(t) = resolve_type_target(attr, cur_idx, units) {
            return Some(t);
        }
    }
    // Fallback to DW_AT_specification / DW_AT_abstract_origin when type lives there
    for ref_attr in [gimli::DW_AT_specification, gimli::DW_AT_abstract_origin] {
        if let Ok(Some(attr)) = entry.attr_value(ref_attr) {
            if let Some((u_idx, u_off)) = resolve_type_target(attr, cur_idx, units) {
                if let Ok(spec_entry) = units[u_idx].entry(u_off) {
                    if let Ok(Some(t_attr)) = spec_entry.attr_value(gimli::DW_AT_type) {
                        if let Some(t) = resolve_type_target(t_attr, u_idx, units) {
                            return Some(t);
                        }
                    }
                }
            }
        }
    }
    None
}

fn resolve_type_target<'a>(
    attr: AttributeValue<R<'a>>,
    cur_idx: usize,
    units: &'a [Unit<R<'a>>],
) -> Option<(usize, UnitOffset<usize>)> {
    match attr {
        AttributeValue::UnitRef(off) => Some((cur_idx, off)),
        AttributeValue::DebugInfoRef(di_off) => {
            if let Some(off) = di_off.to_unit_offset(&units[cur_idx].header) {
                return Some((cur_idx, off));
            }
            for (idx, u) in units.iter().enumerate() {
                if idx == cur_idx {
                    continue;
                }
                if let Some(off) = di_off.to_unit_offset(&u.header) {
                    return Some((idx, off));
                }
            }
            None
        }
        _ => None,
    }
}

fn compute_writability(
    addr: Option<u64>,
    scalar: Option<ScalarType>,
    qualifiers: &TypeQualifiers,
    region_kind: MemoryRegionKind,
    cacheable: Option<bool>,
    allow_cacheable_ram_write: bool,
    type_reject: Option<(WritabilityReason, String)>,
) -> (Writability, Option<String>) {
    if let Some((rr, msg)) = type_reject {
        return (Writability::ReadOnly(rr), Some(msg));
    }
    let Some(a) = addr else {
        return (
            Writability::ReadOnly(WritabilityReason::OptimizedOut),
            Some("Variable has no fixed storage address.".into()),
        );
    };
    let Some(st) = scalar else {
        return (
            Writability::ReadOnly(WritabilityReason::UnknownType),
            Some("Unknown or non-scalar variable type.".into()),
        );
    };
    if qualifiers.is_const {
        return (
            Writability::ReadOnly(WritabilityReason::ConstQualified),
            Some("Variable is const-qualified.".into()),
        );
    }
    if !st.is_natural_32bit() {
        return (
            Writability::ReadOnly(WritabilityReason::NotNatural32Bit),
            Some(format!("P0 direct write requires natural 32-bit scalar, got {st:?}.")),
        );
    }
    if a % 4 != 0 {
        return (
            Writability::ReadOnly(WritabilityReason::NotNatural32Bit),
            Some(format!("Address 0x{a:08x} is not 4-byte aligned.")),
        );
    }
    match region_kind {
        MemoryRegionKind::LiveSharedRam => (Writability::Writable, None),
        MemoryRegionKind::GeneralRam => {
            if cacheable == Some(false) || allow_cacheable_ram_write {
                (Writability::Writable, None)
            } else {
                (
                    Writability::ReadOnly(WritabilityReason::CacheVisibilityRisk),
                    Some("Variable lies in potentially cacheable RAM (not in .live non-cacheable section).".into()),
                )
            }
        }
        MemoryRegionKind::FlashRo | MemoryRegionKind::Peripheral | MemoryRegionKind::Stack => (
            Writability::ReadOnly(WritabilityReason::NonRamRegion),
            Some(format!("Variable is in non-tunable region {region_kind:?}.")),
        ),
        MemoryRegionKind::Unknown => (
            Writability::ReadOnly(WritabilityReason::UnknownRegion),
            Some("Variable is in an unknown memory region.".into()),
        ),
    }
}

fn classify_location(
    entry: &DebuggingInformationEntry<'_, '_, R<'_>>,
    unit: &Unit<R<'_>>,
) -> (Option<u64>, Option<(WritabilityReason, String)>) {
    let attr = match entry.attr_value(gimli::DW_AT_location) {
        Ok(Some(a)) => a,
        _ => {
            return (
                None,
                Some((
                    WritabilityReason::OptimizedOut,
                    "Missing DW_AT_location (variable optimized out or eliminated).".into(),
                )),
            )
        }
    };

    match attr {
        AttributeValue::LocationListsRef(_)
        | AttributeValue::DebugLocListsIndex(_)
        | AttributeValue::SecOffset(_)
        | AttributeValue::Data4(_)
        | AttributeValue::Data8(_) => (
            None,
            Some((
                WritabilityReason::PcDependentLocation,
                "Location depends on PC (location list).".into(),
            )),
        ),
        AttributeValue::Exprloc(expr) => eval_loc_expr(expr, unit),
        AttributeValue::Block(data) => eval_loc_expr(gimli::Expression(data), unit),
        _ => (
            None,
            Some((
                WritabilityReason::OptimizedOut,
                "Unrecognized DW_AT_location form.".into(),
            )),
        ),
    }
}

fn eval_loc_expr(
    expr: gimli::Expression<R<'_>>,
    unit: &Unit<R<'_>>,
) -> (Option<u64>, Option<(WritabilityReason, String)>) {
    let mut ops = expr.operations(unit.encoding());
    match ops.next() {
        Ok(Some(gimli::Operation::Address { address })) => (Some(address), None),
        Ok(Some(gimli::Operation::Register { .. })) => (
            None,
            Some((
                WritabilityReason::RegisterResident,
                "Variable resides in a CPU register.".into(),
            )),
        ),
        Ok(Some(gimli::Operation::FrameOffset { .. }))
        | Ok(Some(gimli::Operation::RegisterOffset { .. })) => (
            None,
            Some((
                WritabilityReason::StackFrameRelative,
                "Variable location is stack-frame relative.".into(),
            )),
        ),
        Ok(Some(other)) => (
            None,
            Some((
                WritabilityReason::PcDependentLocation,
                format!("Unsupported DWARF location expression: {other:?}"),
            )),
        ),
        _ => (
            None,
            Some((
                WritabilityReason::OptimizedOut,
                "Empty DWARF location expression.".into(),
            )),
        ),
    }
}

fn resolve_type<'a>(
    dwarf: &Dwarf<R<'a>>,
    units: &'a [Unit<R<'a>>],
    unit_idx: usize,
    offset: UnitOffset<usize>,
    depth: u32,
) -> ResolvedType {
    if depth > 16 {
        return ResolvedType {
            type_name: "unknown".into(),
            scalar: None,
            width: None,
            qualifiers: TypeQualifiers::default(),
            struct_members: Vec::new(),
            is_pointer: false,
            reject_reason: Some((WritabilityReason::UnknownType, "Type recursion limit reached.".into())),
        };
    }

    let unit = &units[unit_idx];
    let Ok(entry) = unit.entry(offset) else {
        return ResolvedType {
            type_name: "unknown".into(),
            scalar: None,
            width: None,
            qualifiers: TypeQualifiers::default(),
            struct_members: Vec::new(),
            is_pointer: false,
            reject_reason: Some((WritabilityReason::UnknownType, "Invalid DW_AT_type offset.".into())),
        };
    };

    let next_type = || {
        entry
            .attr_value(gimli::DW_AT_type)
            .ok()
            .flatten()
            .and_then(|a| resolve_type_target(a, unit_idx, units))
    };

    match entry.tag() {
        gimli::DW_TAG_const_type => {
            let mut inner = next_type()
                .map(|(ui, o)| resolve_type(dwarf, units, ui, o, depth + 1))
                .unwrap_or_else(|| ResolvedType {
                    type_name: "void".into(),
                    scalar: None,
                    width: None,
                    qualifiers: TypeQualifiers::default(),
                    struct_members: Vec::new(),
                    is_pointer: false,
                    reject_reason: Some((WritabilityReason::UnknownType, "const void".into())),
                });
            inner.qualifiers.is_const = true;
            inner.type_name = format!("const {}", inner.type_name);
            inner
        }
        gimli::DW_TAG_volatile_type => {
            let mut inner = next_type()
                .map(|(ui, o)| resolve_type(dwarf, units, ui, o, depth + 1))
                .unwrap_or_else(|| ResolvedType {
                    type_name: "void".into(),
                    scalar: None,
                    width: None,
                    qualifiers: TypeQualifiers::default(),
                    struct_members: Vec::new(),
                    is_pointer: false,
                    reject_reason: Some((WritabilityReason::UnknownType, "volatile void".into())),
                });
            inner.qualifiers.is_volatile = true;
            inner.type_name = format!("volatile {}", inner.type_name);
            inner
        }
        gimli::DW_TAG_typedef => {
            let tname = entry
                .attr_value(gimli::DW_AT_name)
                .ok()
                .flatten()
                .and_then(|a| attr_to_string(dwarf, unit, a));
            let mut inner = next_type()
                .map(|(ui, o)| resolve_type(dwarf, units, ui, o, depth + 1))
                .unwrap_or_else(|| ResolvedType {
                    type_name: "opaque".into(),
                    scalar: None,
                    width: None,
                    qualifiers: TypeQualifiers::default(),
                    struct_members: Vec::new(),
                    is_pointer: false,
                    reject_reason: Some((WritabilityReason::UnknownType, "Opaque typedef".into())),
                });
            if let Some(n) = tname {
                inner.type_name = n.clone();
                inner.qualifiers.typedef_chain.push(n);
            }
            inner
        }
        gimli::DW_TAG_pointer_type => {
            let pointee = next_type()
                .map(|(ui, o)| resolve_type(dwarf, units, ui, o, depth + 1).type_name)
                .unwrap_or_else(|| "void".into());
            ResolvedType {
                type_name: format!("{pointee}*"),
                scalar: None,
                width: entry
                    .attr_value(gimli::DW_AT_byte_size)
                    .ok()
                    .flatten()
                    .and_then(|a| a.udata_value())
                    .map(|v| v as usize)
                    .or(Some(4)),
                qualifiers: TypeQualifiers::default(),
                struct_members: Vec::new(),
                is_pointer: true,
                reject_reason: None,
            }
        }
        gimli::DW_TAG_subroutine_type => {
            let ret_name = next_type()
                .map(|(ui, o)| resolve_type(dwarf, units, ui, o, depth + 1).type_name)
                .unwrap_or_else(|| "void".into());
            ResolvedType {
                type_name: format!("{ret_name} f()"),
                scalar: None,
                width: None,
                qualifiers: TypeQualifiers::default(),
                struct_members: Vec::new(),
                is_pointer: false,
                reject_reason: Some((WritabilityReason::UnknownType, "Function type".into())),
            }
        }
        gimli::DW_TAG_enumeration_type => {
            let enum_name = entry
                .attr_value(gimli::DW_AT_name)
                .ok()
                .flatten()
                .and_then(|a| attr_to_string(dwarf, unit, a));
            let byte_size = entry
                .attr_value(gimli::DW_AT_byte_size)
                .ok()
                .flatten()
                .and_then(|a| a.udata_value());
            if let Some((ui, o)) = next_type() {
                let mut inner = resolve_type(dwarf, units, ui, o, depth + 1);
                if let Some(n) = enum_name {
                    inner.type_name = n;
                }
                return inner;
            }
            let enum_name = enum_name.unwrap_or_else(|| "enum".into());
            let scalar = match byte_size {
                Some(1) => Some(ScalarType::U8),
                Some(2) => Some(ScalarType::U16),
                Some(4) => Some(ScalarType::U32),
                _ => None,
            };
            ResolvedType {
                type_name: enum_name,
                scalar,
                width: byte_size.map(|b| b as usize),
                qualifiers: TypeQualifiers::default(),
                struct_members: Vec::new(),
                is_pointer: false,
                reject_reason: if scalar.is_none() {
                    Some((
                        WritabilityReason::UnknownType,
                        format!("Unsupported enum byte size {byte_size:?}"),
                    ))
                } else {
                    None
                },
            }
        }
        gimli::DW_TAG_base_type => {
            let base_name = entry
                .attr_value(gimli::DW_AT_name)
                .ok()
                .flatten()
                .and_then(|a| attr_to_string(dwarf, unit, a))
                .unwrap_or_else(|| "scalar".into());
            let byte_size = entry
                .attr_value(gimli::DW_AT_byte_size)
                .ok()
                .flatten()
                .and_then(|a| a.udata_value());
            let encoding = entry
                .attr_value(gimli::DW_AT_encoding)
                .ok()
                .flatten()
                .and_then(|a| match a {
                    AttributeValue::Encoding(e) => Some(e),
                    _ => None,
                });
            let scalar = match (encoding, byte_size) {
                (Some(gimli::DW_ATE_float), Some(4)) => Some(ScalarType::F32),
                (Some(gimli::DW_ATE_signed), Some(4)) => Some(ScalarType::I32),
                (Some(gimli::DW_ATE_unsigned), Some(4)) => Some(ScalarType::U32),
                (Some(gimli::DW_ATE_signed), Some(2)) => Some(ScalarType::I16),
                (Some(gimli::DW_ATE_unsigned), Some(2)) => Some(ScalarType::U16),
                (Some(gimli::DW_ATE_signed), Some(1))
                | (Some(gimli::DW_ATE_signed_char), Some(1)) => Some(ScalarType::I8),
                (Some(gimli::DW_ATE_unsigned), Some(1))
                | (Some(gimli::DW_ATE_unsigned_char), Some(1)) => Some(ScalarType::U8),
                _ => None,
            };
            ResolvedType {
                type_name: base_name,
                scalar,
                width: byte_size.map(|b| b as usize),
                qualifiers: TypeQualifiers::default(),
                struct_members: Vec::new(),
                is_pointer: false,
                reject_reason: if scalar.is_none() {
                    Some((
                        WritabilityReason::UnknownType,
                        format!("Unsupported base type {encoding:?} size {byte_size:?}"),
                    ))
                } else {
                    None
                },
            }
        }
        gimli::DW_TAG_structure_type | gimli::DW_TAG_class_type | gimli::DW_TAG_union_type => {
            let tag = entry.tag();
            let fallback_name = match tag {
                gimli::DW_TAG_class_type => "class",
                gimli::DW_TAG_union_type => "union",
                _ => "struct",
            };
            let struct_name = entry
                .attr_value(gimli::DW_AT_name)
                .ok()
                .flatten()
                .and_then(|a| attr_to_string(dwarf, unit, a))
                .unwrap_or_else(|| fallback_name.into());
            let mut members = Vec::new();
            if let Ok(mut tree) = unit.entries_tree(Some(offset)) {
                if let Ok(root) = tree.root() {
                    let mut children = root.children();
                    while let Ok(Some(child)) = children.next() {
                        let ce = child.entry();
                        if ce.tag() != gimli::DW_TAG_member {
                            continue;
                        }
                        let is_declaration = ce
                            .attr_value(gimli::DW_AT_declaration)
                            .ok()
                            .flatten()
                            .is_some_and(|a| matches!(a, AttributeValue::Flag(true)));
                        if is_declaration {
                            continue;
                        }
                        let Some(mname) = ce
                            .attr_value(gimli::DW_AT_name)
                            .ok()
                            .flatten()
                            .and_then(|a| attr_to_string(dwarf, unit, a))
                        else {
                            continue;
                        };
                        let moffset = if tag == gimli::DW_TAG_union_type {
                            0
                        } else {
                            ce.attr_value(gimli::DW_AT_data_member_location)
                                .ok()
                                .flatten()
                                .and_then(|a| parse_member_location(a, unit))
                                .unwrap_or(0)
                        };
                        let is_bitfield = ce.attr_value(gimli::DW_AT_bit_size).ok().flatten().is_some()
                            || ce.attr_value(gimli::DW_AT_data_bit_offset).ok().flatten().is_some()
                            || ce.attr_value(gimli::DW_AT_bit_offset).ok().flatten().is_some();
                        let mtype = ce
                            .attr_value(gimli::DW_AT_type)
                            .ok()
                            .flatten()
                            .and_then(|a| resolve_type_target(a, unit_idx, units))
                            .map(|(ui, off)| resolve_type(dwarf, units, ui, off, depth + 1));
                        if let Some(mt) = mtype {
                            members.push(StructMember {
                                name: mname,
                                offset: moffset,
                                scalar: mt.scalar,
                                width: mt.width,
                                qualifiers: mt.qualifiers,
                                is_bitfield,
                                is_pointer: mt.is_pointer,
                            });
                        }
                    }
                }
            }
            ResolvedType {
                type_name: struct_name,
                scalar: None,
                width: entry
                    .attr_value(gimli::DW_AT_byte_size)
                    .ok()
                    .flatten()
                    .and_then(|a| a.udata_value())
                    .map(|v| v as usize),
                qualifiers: TypeQualifiers::default(),
                struct_members: members,
                is_pointer: false,
                reject_reason: None,
            }
        }
        other => ResolvedType {
            type_name: format!("{other:?}"),
            scalar: None,
            width: None,
            qualifiers: TypeQualifiers::default(),
            struct_members: Vec::new(),
            is_pointer: false,
            reject_reason: Some((
                WritabilityReason::UnknownType,
                format!("Unsupported DWARF type tag {other:?}"),
            )),
        },
    }
}

fn parse_member_location(attr: AttributeValue<R<'_>>, unit: &Unit<R<'_>>) -> Option<u64> {
    if let Some(off) = attr.udata_value() {
        return Some(off);
    }
    let expr = match attr {
        AttributeValue::Exprloc(e) => e,
        AttributeValue::Block(b) => gimli::Expression(b),
        _ => return None,
    };
    let mut ops = expr.operations(unit.encoding());
    match ops.next() {
        Ok(Some(gimli::Operation::PlusConstant { value })) => Some(value),
        _ => None,
    }
}

fn attr_to_string(
    dwarf: &Dwarf<R<'_>>,
    unit: &Unit<R<'_>>,
    attr: AttributeValue<R<'_>>,
) -> Option<String> {
    dwarf
        .attr_string(unit, attr)
        .ok()
        .map(|s| s.to_string_lossy().into_owned())
}

fn parse_pc_range(entry: &DebuggingInformationEntry<'_, '_, R<'_>>) -> Option<(u64, u64)> {
    let low_raw = entry
        .attr_value(gimli::DW_AT_low_pc)
        .ok()
        .flatten()
        .and_then(|a| match a {
            AttributeValue::Addr(v) => Some(v),
            _ => None,
        })?;
    let low_pc = low_raw & !1;
    let high_pc = match entry.attr_value(gimli::DW_AT_high_pc).ok().flatten() {
        Some(AttributeValue::Addr(v)) => v & !1,
        Some(a) => a
            .udata_value()
            .map(|off| low_pc.saturating_add(off))
            .unwrap_or(low_pc),
        None => low_pc,
    };
    Some((low_pc, high_pc))
}

fn parse_expr_location(expr: gimli::Expression<R<'_>>, unit: &Unit<R<'_>>) -> LocalLocation {
    let mut ops = expr.operations(unit.encoding());
    match ops.next() {
        Ok(Some(gimli::Operation::CallFrameCFA)) => LocalLocation::CallFrameCfa,
        Ok(Some(gimli::Operation::Address { address })) => LocalLocation::FixedAddr(address),
        Ok(Some(gimli::Operation::Register { register })) => LocalLocation::Register(register.0),
        Ok(Some(gimli::Operation::FrameOffset { offset })) => LocalLocation::FbReg(offset),
        Ok(Some(gimli::Operation::RegisterOffset { register, offset, .. })) => {
            LocalLocation::RegOffset(register.0, offset)
        }
        _ => LocalLocation::OptimizedOut,
    }
}

fn parse_local_location(
    dwarf: &Dwarf<R<'_>>,
    unit: &Unit<R<'_>>,
    attr: AttributeValue<R<'_>>,
) -> LocalLocation {
    match attr {
        AttributeValue::Exprloc(expr) => parse_expr_location(expr, unit),
        AttributeValue::Block(data) => parse_expr_location(gimli::Expression(data), unit),
        AttributeValue::LocationListsRef(_) | AttributeValue::DebugLocListsIndex(_) | AttributeValue::SecOffset(_) => {
            if let Ok(Some(offset)) = dwarf.attr_locations_offset(unit, attr) {
                if let Ok(mut iter) = dwarf.locations(unit, offset) {
                    let mut ranges = Vec::new();
                    while let Ok(Some(ent)) = iter.next() {
                        let lo = ent.range.begin & !1;
                        let hi = ent.range.end & !1;
                        let loc = parse_expr_location(ent.data, unit);
                        if !matches!(loc, LocalLocation::OptimizedOut) {
                            ranges.push((lo, hi, Box::new(loc)));
                        }
                    }
                    if !ranges.is_empty() {
                        return LocalLocation::LocationList(ranges);
                    }
                }
            }
            LocalLocation::OptimizedOut
        }
        _ => LocalLocation::OptimizedOut,
    }
}

fn get_arm_reg_val(regs: &CoreRegisters, reg: u16) -> Option<u32> {
    match reg {
        0..=12 => Some(regs.r[reg as usize]),
        13 => Some(regs.sp),
        14 => Some(regs.lr),
        15 => Some(regs.pc),
        16 => Some(regs.xpsr),
        _ => None,
    }
}

fn format_local_value(
    def: &LocalVarDef,
    bytes: &[u8],
) -> (String, Option<String>) {
    let raw_hex = match bytes.len() {
        4 => Some(format!("0x{:08x}", u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))),
        2 => Some(format!("0x{:04x}", u16::from_le_bytes([bytes[0], bytes[1]]))),
        1 => Some(format!("0x{:02x}", bytes[0])),
        _ => None,
    };
    if def.is_pointer && bytes.len() >= 4 {
        let p = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
        return (format!("0x{p:08x}"), Some(format!("0x{p:08x}")));
    }
    if let Some(st) = def.scalar_type {
        if let Some(decoded) = decode_scalar_bytes(st, bytes) {
            let val_str = match st {
                ScalarType::F32 => format!("{:.4}", decoded.as_f64()),
                ScalarType::U8 | ScalarType::I8 => {
                    let b = bytes[0];
                    let ch = match b {
                        0x00 => "\\0".to_string(),
                        b'\n' => "\\n".to_string(),
                        b'\r' => "\\r".to_string(),
                        b'\t' => "\\t".to_string(),
                        0x20..=0x7E => (b as char).to_string(),
                        _ => ".".to_string(),
                    };
                    format!("{} '{ch}'", decoded.as_f64() as i64)
                }
                _ => format!("{}", decoded.as_f64() as i64),
            };
            return (val_str, raw_hex);
        }
    }
    if let Some(ref hx) = raw_hex {
        return (hx.clone(), raw_hex);
    }
    ("<unavailable>".into(), None)
}

pub fn evaluate_subprogram_locals(
    subprograms: &[SubprogramDebugInfo],
    raw_pc: u64,
    cfa: Option<u64>,
    regs: &CoreRegisters,
    read_mem: &mut dyn FnMut(u64, usize) -> Option<Vec<u8>>,
) -> Vec<LocalVariable> {
    let pc = raw_pc & !1;
    let Some(sub) = subprograms
        .iter()
        .find(|s| pc >= s.low_pc && (s.high_pc <= s.low_pc || pc < s.high_pc))
    else {
        return Vec::new();
    };

    let frame_base: Option<u64> = match &sub.frame_base {
        Some(LocalLocation::CallFrameCfa) => cfa.or(Some(regs.sp as u64)),
        Some(LocalLocation::Register(r)) => get_arm_reg_val(regs, *r).map(|v| v as u64),
        Some(LocalLocation::RegOffset(r, off)) => {
            get_arm_reg_val(regs, *r).map(|v| (v as i64).wrapping_add(*off) as u64)
        }
        Some(LocalLocation::FixedAddr(a)) => Some(*a),
        _ => cfa.or(Some(regs.sp as u64)),
    };

    let mut out = Vec::new();
    for def in &sub.locals {
        if let (Some(lo), Some(hi)) = (def.scope_low_pc, def.scope_high_pc) {
            if hi > lo && (pc < lo || pc >= hi) {
                out.push(LocalVariable {
                    name: def.name.clone(),
                    type_name: def.type_name.clone(),
                    is_param: def.is_param,
                    location: "not in scope".into(),
                    address: None,
                    value: "<not in scope>".into(),
                    raw_hex: None,
                });
                continue;
            }
        }
        let mut loc_out_of_scope = false;
        let eff_loc = match &def.location {
            LocalLocation::LocationList(ranges) => match ranges.iter().find(|(lo, hi, _)| pc >= *lo && pc < *hi) {
                Some((_, _, inner)) => inner.as_ref(),
                None => {
                    loc_out_of_scope = true;
                    &LocalLocation::OptimizedOut
                }
            },
            other => other,
        };
        if loc_out_of_scope {
            out.push(LocalVariable {
                name: def.name.clone(),
                type_name: def.type_name.clone(),
                is_param: def.is_param,
                location: "not in scope".into(),
                address: None,
                value: "<not in scope>".into(),
                raw_hex: None,
            });
            continue;
        }
        let want_bytes = def.byte_size.unwrap_or(4).clamp(1, 8);
        match eff_loc {
            LocalLocation::Register(r) => {
                let Some(val) = get_arm_reg_val(regs, *r) else {
                    continue;
                };
                let all_bytes = val.to_le_bytes();
                let slice = &all_bytes[..want_bytes.min(4)];
                let (value, raw_hex) = format_local_value(def, slice);
                let loc_label = match *r {
                    13 => "SP".to_string(),
                    14 => "LR".to_string(),
                    15 => "PC".to_string(),
                    n => format!("R{n}"),
                };
                out.push(LocalVariable {
                    name: def.name.clone(),
                    type_name: def.type_name.clone(),
                    is_param: def.is_param,
                    location: loc_label,
                    address: None,
                    value,
                    raw_hex,
                });
            }
            LocalLocation::FbReg(off) => {
                let Some(fb) = frame_base else {
                    out.push(LocalVariable {
                        name: def.name.clone(),
                        type_name: def.type_name.clone(),
                        is_param: def.is_param,
                        location: format!("CFA{off:+}"),
                        address: None,
                        value: "<no frame base>".into(),
                        raw_hex: None,
                    });
                    continue;
                };
                let addr = (fb as i64).wrapping_add(*off) as u64;
                let (value, raw_hex) = match read_mem(addr, want_bytes) {
                    Some(bytes) => format_local_value(def, &bytes),
                    None => ("<unreadable>".into(), None),
                };
                out.push(LocalVariable {
                    name: def.name.clone(),
                    type_name: def.type_name.clone(),
                    is_param: def.is_param,
                    location: format!("CFA{off:+} (0x{addr:08x})"),
                    address: Some(addr),
                    value,
                    raw_hex,
                });
            }
            LocalLocation::RegOffset(r, off) => {
                let Some(base) = get_arm_reg_val(regs, *r) else {
                    continue;
                };
                let addr = (base as i64).wrapping_add(*off) as u64;
                let (value, raw_hex) = match read_mem(addr, want_bytes) {
                    Some(bytes) => format_local_value(def, &bytes),
                    None => ("<unreadable>".into(), None),
                };
                out.push(LocalVariable {
                    name: def.name.clone(),
                    type_name: def.type_name.clone(),
                    is_param: def.is_param,
                    location: format!("R{r}{off:+} (0x{addr:08x})"),
                    address: Some(addr),
                    value,
                    raw_hex,
                });
            }
            LocalLocation::FixedAddr(addr) => {
                let (value, raw_hex) = match read_mem(*addr, want_bytes) {
                    Some(bytes) => format_local_value(def, &bytes),
                    None => ("<unreadable>".into(), None),
                };
                out.push(LocalVariable {
                    name: def.name.clone(),
                    type_name: def.type_name.clone(),
                    is_param: def.is_param,
                    location: format!("0x{addr:08x}"),
                    address: Some(*addr),
                    value,
                    raw_hex,
                });
            }
            LocalLocation::CallFrameCfa | LocalLocation::OptimizedOut | LocalLocation::LocationList(_) => {
                out.push(LocalVariable {
                    name: def.name.clone(),
                    type_name: def.type_name.clone(),
                    is_param: def.is_param,
                    location: "optimized out".into(),
                    address: None,
                    value: "<optimized out>".into(),
                    raw_hex: None,
                });
            }
        }
    }
    out
}
