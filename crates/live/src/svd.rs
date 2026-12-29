use mcu_engine::{ErrorCode, FailureStage, McuError, McuResult};
use quick_xml::events::Event;
use quick_xml::Reader;
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SvdField {
    pub name: String,
    pub bit_offset: u32,
    pub bit_width: u32,
    pub access: Option<String>,
    pub modified_write_values: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SvdRegister {
    pub peripheral: String,
    pub name: String,
    pub description: String,
    pub address: u64,
    pub size_bits: u32,
    pub access: Option<String>,
    pub read_action: Option<String>,
    pub modified_write_values: Option<String>,
    pub fields: Vec<SvdField>,
}

impl SvdRegister {
    pub fn has_read_side_effect(&self) -> bool {
        self.read_action
            .as_deref()
            .map(|a| {
                let l = a.to_ascii_lowercase();
                matches!(l.as_str(), "clear" | "set" | "modify" | "modifyexternal")
            })
            .unwrap_or(false)
    }

    pub fn has_write_side_effect(&self) -> bool {
        self.modified_write_values
            .as_deref()
            .map(|m| {
                let l = m.to_ascii_lowercase();
                l != "modify" && !l.is_empty()
            })
            .unwrap_or(false)
    }

    pub fn writable_mask(&self) -> u32 {
        if self.fields.is_empty() {
            return if self.size_bits >= 32 {
                u32::MAX
            } else {
                (1u32 << self.size_bits) - 1
            };
        }
        let mut mask = 0u32;
        for f in &self.fields {
            if f.bit_width >= 32 {
                mask = u32::MAX;
            } else if f.bit_width > 0 && f.bit_offset < 32 {
                let bits = ((1u32 << f.bit_width) - 1) << f.bit_offset;
                mask |= bits;
            }
        }
        mask
    }
}

#[derive(Debug, Clone, Default)]
pub struct SvdDatabase {
    pub registers: Vec<SvdRegister>,
}

impl SvdDatabase {
    pub fn load_file(path: &Path) -> McuResult<Self> {
        let raw = std::fs::read_to_string(path)
            .map_err(|e| McuError::io(FailureStage::RegisterGuard, e))?;
        Self::parse_xml(&raw)
    }

    pub fn parse_xml(xml: &str) -> McuResult<Self> {
        let mut reader = Reader::from_str(xml);
        reader.config_mut().trim_text(true);

        let mut stack: Vec<String> = Vec::new();
        let mut registers = Vec::new();

        let mut periph_name = String::new();
        let mut periph_base: u64 = 0;

        let mut reg_name = String::new();
        let mut reg_desc = String::new();
        let mut reg_offset: u64 = 0;
        let mut reg_size: u32 = 32;
        let mut reg_access: Option<String> = None;
        let mut reg_read_action: Option<String> = None;
        let mut reg_mod_write: Option<String> = None;
        let mut reg_fields: Vec<SvdField> = Vec::new();

        let mut field_name = String::new();
        let mut field_offset: u32 = 0;
        let mut field_width: u32 = 1;
        let mut field_access: Option<String> = None;
        let mut field_mod_write: Option<String> = None;

        let mut buf = Vec::new();
        loop {
            match reader.read_event_into(&mut buf) {
                Ok(Event::Start(ref e)) => {
                    let tag = String::from_utf8_lossy(e.name().as_ref()).into_owned();
                    stack.push(tag.clone());
                    match tag.as_str() {
                        "peripheral" => {
                            periph_name.clear();
                            periph_base = 0;
                        }
                        "register" => {
                            reg_name.clear();
                            reg_desc.clear();
                            reg_offset = 0;
                            reg_size = 32;
                            reg_access = None;
                            reg_read_action = None;
                            reg_mod_write = None;
                            reg_fields.clear();
                        }
                        "field" => {
                            field_name.clear();
                            field_offset = 0;
                            field_width = 1;
                            field_access = None;
                            field_mod_write = None;
                        }
                        _ => {}
                    }
                }
                Ok(Event::Text(e)) => {
                    let text = e.unescape().unwrap_or_default().into_owned();
                    let cur = stack.last().map(|s| s.as_str()).unwrap_or("");
                    let in_field = stack.iter().any(|s| s == "field");
                    let in_reg = stack.iter().any(|s| s == "register");
                    let in_periph = stack.iter().any(|s| s == "peripheral");
                    if in_field {
                        match cur {
                            "name" => field_name = text,
                            "bitOffset" => field_offset = parse_num(&text).unwrap_or(0) as u32,
                            "bitWidth" => field_width = parse_num(&text).unwrap_or(1) as u32,
                            "access" => field_access = Some(text),
                            "modifiedWriteValues" => field_mod_write = Some(text),
                            _ => {}
                        }
                    } else if in_reg {
                        match cur {
                            "name" => reg_name = text,
                            "description" => reg_desc = text,
                            "addressOffset" => reg_offset = parse_num(&text).unwrap_or(0),
                            "size" => reg_size = parse_num(&text).unwrap_or(32) as u32,
                            "access" => reg_access = Some(text),
                            "readAction" => reg_read_action = Some(text),
                            "modifiedWriteValues" => reg_mod_write = Some(text),
                            _ => {}
                        }
                    } else if in_periph {
                        match cur {
                            "name" => periph_name = text,
                            "baseAddress" => periph_base = parse_num(&text).unwrap_or(0),
                            _ => {}
                        }
                    }
                }
                Ok(Event::End(ref e)) => {
                    let tag = String::from_utf8_lossy(e.name().as_ref()).into_owned();
                    match tag.as_str() {
                        "field" => {
                            reg_fields.push(SvdField {
                                name: field_name.clone(),
                                bit_offset: field_offset,
                                bit_width: field_width,
                                access: field_access.clone(),
                                modified_write_values: field_mod_write.clone(),
                            });
                        }
                        "register" => {
                            registers.push(SvdRegister {
                                peripheral: periph_name.clone(),
                                name: reg_name.clone(),
                                description: reg_desc.clone(),
                                address: periph_base.saturating_add(reg_offset),
                                size_bits: reg_size,
                                access: reg_access.clone(),
                                read_action: reg_read_action.clone(),
                                modified_write_values: reg_mod_write.clone(),
                                fields: reg_fields.clone(),
                            });
                        }
                        _ => {}
                    }
                    stack.pop();
                }
                Ok(Event::Eof) => break,
                Err(e) => {
                    return Err(McuError::new(
                        ErrorCode::InvalidInput,
                        FailureStage::RegisterGuard,
                        format!("Failed to parse SVD XML: {e}"),
                        false,
                        "Verify CMSIS-SVD XML syntax.",
                    ));
                }
                _ => {}
            }
            buf.clear();
        }
        Ok(Self { registers })
    }

    pub fn describe(&self, peripheral: &str, register: &str) -> McuResult<&SvdRegister> {
        self.registers
            .iter()
            .find(|r| {
                r.peripheral.eq_ignore_ascii_case(peripheral)
                    && r.name.eq_ignore_ascii_case(register)
            })
            .ok_or_else(|| {
                McuError::new(
                    ErrorCode::NotFound,
                    FailureStage::RegisterGuard,
                    format!("Register '{peripheral}.{register}' not found in SVD"),
                    false,
                    "Verify peripheral and register names against the loaded SVD.",
                )
            })
    }

    pub fn check_read(&self, reg: &SvdRegister, is_polling: bool) -> McuResult<()> {
        let access = reg.access.as_deref().unwrap_or("unknown").to_ascii_lowercase();
        if access == "write-only" || access == "writeonly" {
            return Err(McuError::new(
                ErrorCode::RegisterSideEffect,
                FailureStage::RegisterGuard,
                format!("{}.{} is write-only.", reg.peripheral, reg.name),
                false,
                "Do not read write-only registers.",
            ));
        }
        if reg.has_read_side_effect() {
            return Err(McuError::new(
                ErrorCode::RegisterSideEffect,
                FailureStage::RegisterGuard,
                format!(
                    "{}.{} has readAction={:?} (side effect on read); blocked from {}read.",
                    reg.peripheral,
                    reg.name,
                    reg.read_action,
                    if is_polling { "polling " } else { "" }
                ),
                false,
                "Never auto-poll read-to-clear or FIFO pop registers.",
            ));
        }
        if is_polling && access == "unknown" {
            return Err(McuError::new(
                ErrorCode::RegisterSideEffect,
                FailureStage::RegisterGuard,
                format!("{}.{} has unknown access semantics; polling denied.", reg.peripheral, reg.name),
                false,
                "Review chip reference manual before reading.",
            ));
        }
        Ok(())
    }

    pub fn check_write(&self, reg: &SvdRegister, mask: u32) -> McuResult<()> {
        let access = reg.access.as_deref().unwrap_or("unknown").to_ascii_lowercase();
        if access == "read-only" || access == "readonly" || access == "unknown" {
            return Err(McuError::new(
                ErrorCode::RegisterSideEffect,
                FailureStage::RegisterGuard,
                format!("{}.{} access '{access}' does not permit writes.", reg.peripheral, reg.name),
                false,
                "Check register access rules in the chip reference manual.",
            ));
        }
        if reg.has_write_side_effect() {
            return Err(McuError::new(
                ErrorCode::RegisterSideEffect,
                FailureStage::RegisterGuard,
                format!(
                    "{}.{} has modifiedWriteValues={:?}; generic read-modify-write is blocked.",
                    reg.peripheral, reg.name, reg.modified_write_values
                ),
                false,
                "Use an explicit reviewed register write helper matching hardware semantics.",
            ));
        }
        let allowed_mask = reg.writable_mask();
        let reserved_bits = mask & !allowed_mask;
        if reserved_bits != 0 {
            return Err(McuError::new(
                ErrorCode::RegisterSideEffect,
                FailureStage::RegisterGuard,
                format!(
                    "{}.{} write mask 0x{mask:08x} touches reserved bits 0x{reserved_bits:08x}.",
                    reg.peripheral, reg.name
                ),
                false,
                "Mask out reserved bits before writing.",
            ));
        }
        Ok(())
    }
}

fn parse_num(s: &str) -> Option<u64> {
    let t = s.trim();
    if let Some(hex) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        u64::from_str_radix(hex, 16).ok()
    } else {
        t.parse::<u64>().ok()
    }
}
