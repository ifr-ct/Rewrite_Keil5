use mcu_engine::{DbgConfAction, DbgConfReport, ErrorCode, FailureStage, McuError, McuResult};
use std::collections::{BTreeMap, HashSet};
use std::path::Path;

const MAX_STATEMENTS: usize = 512;

#[derive(Debug, Clone)]
pub enum DbgConfStmt {
    Assign {
        line: usize,
        var: String,
        op: AssignOp,
        expr: Expr,
    },
    Write32 {
        line: usize,
        addr: Expr,
        val: Expr,
    },
    Message {
        line: usize,
        text: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssignOp {
    Set,
    OrSet,
    AndSet,
}

#[derive(Debug, Clone)]
pub enum Expr {
    Num(u64),
    Ident(String),
    Read32(Box<Expr>),
    BitNot(Box<Expr>),
    BinOp {
        op: BinOp,
        lhs: Box<Expr>,
        rhs: Box<Expr>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinOp {
    Or,
    Xor,
    And,
    Shl,
    Shr,
    Add,
    Sub,
}

#[derive(Debug, Clone)]
pub struct ParsedDbgConf {
    pub statements: Vec<DbgConfStmt>,
}

fn strip_comments_preserve_lines(src: &str) -> String {
    let bytes = src.as_bytes();
    let mut out = String::with_capacity(src.len());
    let mut i = 0;
    let mut in_str = false;
    while i < bytes.len() {
        let c = bytes[i];
        if in_str {
            out.push(c as char);
            if c == b'\\' && i + 1 < bytes.len() {
                i += 1;
                out.push(bytes[i] as char);
            } else if c == b'"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        if c == b'"' {
            in_str = true;
            out.push('"');
            i += 1;
        } else if c == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
        } else if c == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                if bytes[i] == b'\n' {
                    out.push('\n');
                }
                i += 1;
            }
            i += 2;
        } else {
            out.push(c as char);
            i += 1;
        }
    }
    out
}

pub fn parse_dbgconf(content: &str) -> McuResult<ParsedDbgConf> {
    let cleaned = strip_comments_preserve_lines(content);
    let mut statements = Vec::new();
    let mut buf = String::new();
    let mut stmt_line = 1usize;
    let mut cur_line = 1usize;

    for ch in cleaned.chars() {
        if ch == '\n' {
            cur_line += 1;
        }
        if ch == ';' {
            let trimmed = buf.trim();
            if !trimmed.is_empty() {
                if statements.len() >= MAX_STATEMENTS {
                    return Err(McuError::new(
                        ErrorCode::InvalidInput,
                        FailureStage::ProbeConnect,
                        format!(".dbgconf exceeded maximum statement limit ({MAX_STATEMENTS})."),
                        false,
                        "Simplify the .dbgconf script.",
                    ));
                }
                let stmt = parse_statement(trimmed, stmt_line)?;
                statements.push(stmt);
            }
            buf.clear();
            stmt_line = cur_line;
        } else {
            if buf.trim().is_empty() && !ch.is_whitespace() {
                stmt_line = cur_line;
            }
            buf.push(ch);
        }
    }
    Ok(ParsedDbgConf { statements })
}

fn parse_statement(s: &str, line: usize) -> McuResult<DbgConfStmt> {
    // Reject unsafe shell/exec patterns explicitly
    let low = s.to_ascii_lowercase();
    if low.starts_with("exec(") || low.starts_with("system(") || low.starts_with("shell(") {
        return Err(McuError::new(
            ErrorCode::Unauthorized,
            FailureStage::ProbeConnect,
            format!("Line {line}: shell/exec calls are forbidden in .dbgconf scripts."),
            false,
            "Only variable assignments, Read32/_RDWORD, Write32/_WDWORD, and Message are allowed.",
        ));
    }

    if let Some(rest) = s
        .strip_prefix("Write32(")
        .or_else(|| s.strip_prefix("_WDWORD("))
    {
        let inner = rest.strip_suffix(')').ok_or_else(|| {
            McuError::new(
                ErrorCode::InvalidInput,
                FailureStage::ProbeConnect,
                format!("Line {line}: unclosed Write32 call: {s}"),
                false,
                "Check syntax in .dbgconf.",
            )
        })?;
        let (addr_s, val_s) = split_top_level_comma(inner).ok_or_else(|| {
            McuError::new(
                ErrorCode::InvalidInput,
                FailureStage::ProbeConnect,
                format!("Line {line}: Write32 expects 2 arguments: {s}"),
                false,
                "Use Write32(addr, value);",
            )
        })?;
        let addr = parse_expr(addr_s.trim(), line)?;
        let val = parse_expr(val_s.trim(), line)?;
        return Ok(DbgConfStmt::Write32 { line, addr, val });
    }

    if let Some(rest) = s.strip_prefix("Message(") {
        let inner = rest.strip_suffix(')').unwrap_or(rest);
        let text = split_top_level_comma(inner)
            .map(|(_, msg)| msg.trim().trim_matches('"').to_string())
            .unwrap_or_else(|| inner.trim().to_string());
        return Ok(DbgConfStmt::Message { line, text });
    }

    let assign_src = s
        .strip_prefix("__var ")
        .or_else(|| s.strip_prefix("__var\t"))
        .unwrap_or(s)
        .trim();

    if let Some((lhs, rhs)) = assign_src.split_once("|=") {
        let var = valid_ident(lhs.trim(), line)?;
        let expr = parse_expr(rhs.trim(), line)?;
        return Ok(DbgConfStmt::Assign { line, var, op: AssignOp::OrSet, expr });
    }
    if let Some((lhs, rhs)) = assign_src.split_once("&=") {
        let var = valid_ident(lhs.trim(), line)?;
        let expr = parse_expr(rhs.trim(), line)?;
        return Ok(DbgConfStmt::Assign { line, var, op: AssignOp::AndSet, expr });
    }
    if let Some((lhs, rhs)) = assign_src.split_once('=') {
        let var = valid_ident(lhs.trim(), line)?;
        let expr = parse_expr(rhs.trim(), line)?;
        return Ok(DbgConfStmt::Assign { line, var, op: AssignOp::Set, expr });
    }

    Err(McuError::new(
        ErrorCode::InvalidInput,
        FailureStage::ProbeConnect,
        format!("Line {line}: unsupported .dbgconf statement: {s}"),
        false,
        "Only variable assignments, Write32/_WDWORD, Read32/_RDWORD, and Message are supported.",
    ))
}

fn valid_ident(s: &str, line: usize) -> McuResult<String> {
    let ok = !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_');
    if ok {
        Ok(s.to_string())
    } else {
        Err(McuError::new(
            ErrorCode::InvalidInput,
            FailureStage::ProbeConnect,
            format!("Line {line}: invalid identifier '{s}' in .dbgconf."),
            false,
            "Check variable name in .dbgconf.",
        ))
    }
}

fn split_top_level_comma(s: &str) -> Option<(&str, &str)> {
    let mut depth = 0i32;
    let mut in_str = false;
    for (idx, ch) in s.char_indices() {
        match ch {
            '"' => in_str = !in_str,
            '(' if !in_str => depth += 1,
            ')' if !in_str => depth -= 1,
            ',' if !in_str && depth == 0 => {
                return Some((&s[..idx], &s[idx + 1..]));
            }
            _ => {}
        }
    }
    None
}

struct ExprParser<'a> {
    s: &'a [u8],
    pos: usize,
    line: usize,
}

impl<'a> ExprParser<'a> {
    fn skip_ws(&mut self) {
        while self.pos < self.s.len() && self.s[self.pos].is_ascii_whitespace() {
            self.pos += 1;
        }
    }

    fn peek(&mut self) -> Option<u8> {
        self.skip_ws();
        self.s.get(self.pos).copied()
    }

    fn parse_bitor(&mut self) -> McuResult<Expr> {
        let mut lhs = self.parse_bitxor()?;
        while self.peek() == Some(b'|') {
            self.pos += 1;
            let rhs = self.parse_bitxor()?;
            lhs = Expr::BinOp { op: BinOp::Or, lhs: Box::new(lhs), rhs: Box::new(rhs) };
        }
        Ok(lhs)
    }

    fn parse_bitxor(&mut self) -> McuResult<Expr> {
        let mut lhs = self.parse_bitand()?;
        while self.peek() == Some(b'^') {
            self.pos += 1;
            let rhs = self.parse_bitand()?;
            lhs = Expr::BinOp { op: BinOp::Xor, lhs: Box::new(lhs), rhs: Box::new(rhs) };
        }
        Ok(lhs)
    }

    fn parse_bitand(&mut self) -> McuResult<Expr> {
        let mut lhs = self.parse_shift()?;
        while self.peek() == Some(b'&') {
            self.pos += 1;
            let rhs = self.parse_shift()?;
            lhs = Expr::BinOp { op: BinOp::And, lhs: Box::new(lhs), rhs: Box::new(rhs) };
        }
        Ok(lhs)
    }

    fn parse_shift(&mut self) -> McuResult<Expr> {
        let mut lhs = self.parse_add()?;
        loop {
            self.skip_ws();
            if self.s[self.pos..].starts_with(b"<<") {
                self.pos += 2;
                let rhs = self.parse_add()?;
                lhs = Expr::BinOp { op: BinOp::Shl, lhs: Box::new(lhs), rhs: Box::new(rhs) };
            } else if self.s[self.pos..].starts_with(b">>") {
                self.pos += 2;
                let rhs = self.parse_add()?;
                lhs = Expr::BinOp { op: BinOp::Shr, lhs: Box::new(lhs), rhs: Box::new(rhs) };
            } else {
                break;
            }
        }
        Ok(lhs)
    }

    fn parse_add(&mut self) -> McuResult<Expr> {
        let mut lhs = self.parse_unary()?;
        loop {
            match self.peek() {
                Some(b'+') => {
                    self.pos += 1;
                    let rhs = self.parse_unary()?;
                    lhs = Expr::BinOp { op: BinOp::Add, lhs: Box::new(lhs), rhs: Box::new(rhs) };
                }
                Some(b'-') => {
                    self.pos += 1;
                    let rhs = self.parse_unary()?;
                    lhs = Expr::BinOp { op: BinOp::Sub, lhs: Box::new(lhs), rhs: Box::new(rhs) };
                }
                _ => break,
            }
        }
        Ok(lhs)
    }

    fn parse_unary(&mut self) -> McuResult<Expr> {
        if self.peek() == Some(b'~') {
            self.pos += 1;
            let inner = self.parse_unary()?;
            return Ok(Expr::BitNot(Box::new(inner)));
        }
        self.parse_primary()
    }

    fn parse_primary(&mut self) -> McuResult<Expr> {
        self.skip_ws();
        if self.pos >= self.s.len() {
            return Err(McuError::new(
                ErrorCode::InvalidInput,
                FailureStage::ProbeConnect,
                format!("Line {}: unexpected end of expression in .dbgconf.", self.line),
                false,
                "Check expression syntax in .dbgconf.",
            ));
        }
        let c = self.s[self.pos];
        if c == b'(' {
            self.pos += 1;
            let expr = self.parse_bitor()?;
            if self.peek() != Some(b')') {
                return Err(McuError::new(
                    ErrorCode::InvalidInput,
                    FailureStage::ProbeConnect,
                    format!("Line {}: missing closing ')' in .dbgconf.", self.line),
                    false,
                    "Balance parentheses in .dbgconf.",
                ));
            }
            self.pos += 1;
            return Ok(expr);
        }
        if c.is_ascii_digit() {
            let start = self.pos;
            while self.pos < self.s.len()
                && (self.s[self.pos].is_ascii_alphanumeric() || self.s[self.pos] == b'_')
            {
                self.pos += 1;
            }
            let raw = std::str::from_utf8(&self.s[start..self.pos])
                .unwrap_or("")
                .trim_end_matches(['u', 'U', 'l', 'L'])
                .replace('_', "");
            let val = if let Some(hex) = raw.strip_prefix("0x").or_else(|| raw.strip_prefix("0X")) {
                u64::from_str_radix(hex, 16)
            } else {
                raw.parse::<u64>()
            }
            .map_err(|e| {
                McuError::new(
                    ErrorCode::InvalidInput,
                    FailureStage::ProbeConnect,
                    format!("Line {}: invalid integer '{raw}': {e}", self.line),
                    false,
                    "Use decimal or 0x hex integer literals.",
                )
            })?;
            return Ok(Expr::Num(val));
        }
        if c.is_ascii_alphabetic() || c == b'_' {
            let start = self.pos;
            while self.pos < self.s.len()
                && (self.s[self.pos].is_ascii_alphanumeric() || self.s[self.pos] == b'_')
            {
                self.pos += 1;
            }
            let ident = std::str::from_utf8(&self.s[start..self.pos]).unwrap_or("").to_string();
            if (ident == "Read32" || ident == "_RDWORD") && self.peek() == Some(b'(') {
                self.pos += 1;
                let addr = self.parse_bitor()?;
                if self.peek() != Some(b')') {
                    return Err(McuError::new(
                        ErrorCode::InvalidInput,
                        FailureStage::ProbeConnect,
                        format!("Line {}: missing closing ')' in {ident} call.", self.line),
                        false,
                        "Check Read32(addr) syntax.",
                    ));
                }
                self.pos += 1;
                return Ok(Expr::Read32(Box::new(addr)));
            }
            return Ok(Expr::Ident(ident));
        }
        Err(McuError::new(
            ErrorCode::InvalidInput,
            FailureStage::ProbeConnect,
            format!("Line {}: unexpected character '{}' in .dbgconf.", self.line, c as char),
            false,
            "Check syntax in .dbgconf.",
        ))
    }
}

fn parse_expr(s: &str, line: usize) -> McuResult<Expr> {
    let mut p = ExprParser { s: s.as_bytes(), pos: 0, line };
    let expr = p.parse_bitor()?;
    p.skip_ws();
    if p.pos != p.s.len() {
        return Err(McuError::new(
            ErrorCode::InvalidInput,
            FailureStage::ProbeConnect,
            format!("Line {line}: trailing tokens in expression '{s}'."),
            false,
            "Check expression syntax in .dbgconf.",
        ));
    }
    Ok(expr)
}

pub trait DbgConfBus {
    fn read_u32(&mut self, addr: u64) -> McuResult<u32>;
    fn write_u32(&mut self, addr: u64, val: u32) -> McuResult<()>;
}

pub struct NoopBus;
impl DbgConfBus for NoopBus {
    fn read_u32(&mut self, _addr: u64) -> McuResult<u32> {
        Ok(0)
    }
    fn write_u32(&mut self, _addr: u64, _val: u32) -> McuResult<()> {
        Ok(())
    }
}

fn eval_expr(
    expr: &Expr,
    vars: &BTreeMap<String, u32>,
    dry_run: bool,
    bus: &mut dyn DbgConfBus,
) -> McuResult<u64> {
    match expr {
        Expr::Num(n) => Ok(*n),
        Expr::Ident(name) => Ok(*vars.get(name).unwrap_or(&0) as u64),
        Expr::Read32(addr_expr) => {
            let addr = eval_expr(addr_expr, vars, dry_run, bus)?;
            if dry_run {
                Ok(0)
            } else {
                Ok(bus.read_u32(addr)? as u64)
            }
        }
        Expr::BitNot(inner) => {
            let v = eval_expr(inner, vars, dry_run, bus)?;
            Ok(!(v as u32) as u64)
        }
        Expr::BinOp { op, lhs, rhs } => {
            let l = eval_expr(lhs, vars, dry_run, bus)?;
            let r = eval_expr(rhs, vars, dry_run, bus)?;
            Ok(match op {
                BinOp::Or => l | r,
                BinOp::Xor => l ^ r,
                BinOp::And => l & r,
                BinOp::Shl => l.wrapping_shl((r & 31) as u32),
                BinOp::Shr => l.wrapping_shr((r & 31) as u32),
                BinOp::Add => l.wrapping_add(r),
                BinOp::Sub => l.wrapping_sub(r),
            })
        }
    }
}

/// Maps well-known CMSIS-Pack `.dbgconf` variables to DBGMCU register addresses by chip family.
fn dbgmcu_mappings_for_chip(chip: &str) -> &'static [(&'static str, u64, u32)] {
    // Tuple: (variable_name, register_address, or_mask_preserve_bits)
    let up = chip.to_ascii_uppercase();
    if up.starts_with("STM32H7") {
        &[
            ("DbgMCU_CR", 0xE00E_1004, 0x0067_0000),
            ("DbgMCU_APB3_Fz1", 0xE00E_1034, 0),
            ("DbgMCU_APB1L_Fz1", 0xE00E_103C, 0),
            ("DbgMCU_APB1H_Fz1", 0xE00E_1044, 0),
            ("DbgMCU_APB2_Fz1", 0xE00E_104C, 0),
            ("DbgMCU_APB4_Fz1", 0xE00E_1054, 0),
        ]
    } else if up.starts_with("STM32F4") || up.starts_with("STM32F7") {
        &[
            ("DbgMCU_CR", 0xE004_2004, 0),
            ("DbgMCU_APB1_Fz", 0xE004_2008, 0),
            ("DbgMCU_APB2_Fz", 0xE004_200C, 0),
        ]
    } else if up.starts_with("STM32G4") || up.starts_with("STM32L4") {
        &[
            ("DbgMCU_CR", 0xE004_2004, 0),
            ("DbgMCU_APB1_Fz1", 0xE004_2008, 0),
            ("DbgMCU_APB1_Fz2", 0xE004_200C, 0),
            ("DbgMCU_APB2_Fz", 0xE004_2010, 0),
        ]
    } else if up.starts_with("STM32F1") {
        &[("DbgMCU_CR", 0xE004_2004, 0)]
    } else {
        &[]
    }
}

pub fn execute_dbgconf(
    path: &Path,
    chip: &str,
    stop_on_error: bool,
    dry_run: bool,
    bus: &mut dyn DbgConfBus,
) -> McuResult<DbgConfReport> {
    let resolved = crate::resolve_pack_macro_path(&path.to_string_lossy())?;
    let content = std::fs::read_to_string(&resolved).map_err(|e| McuError::io(FailureStage::ProbeConnect, e))?;
    execute_dbgconf_str(&resolved.to_string_lossy(), &content, chip, stop_on_error, dry_run, bus)
}

pub fn execute_dbgconf_str(
    path_label: &str,
    content: &str,
    chip: &str,
    stop_on_error: bool,
    dry_run: bool,
    bus: &mut dyn DbgConfBus,
) -> McuResult<DbgConfReport> {
    let parsed = parse_dbgconf(content)?;
    let mut vars: BTreeMap<String, u32> = BTreeMap::new();
    let mut actions: Vec<DbgConfAction> = Vec::new();
    let mut errors: Vec<String> = Vec::new();
    let mut written_addrs: HashSet<u64> = HashSet::new();
    let mut applied_writes = 0usize;

    // Step A: Execute explicit statements
    for stmt in parsed.statements {
        match stmt {
            DbgConfStmt::Assign { line, var, op, expr } => {
                match eval_expr(&expr, &vars, dry_run, bus) {
                    Ok(rhs) => {
                        let rhs32 = rhs as u32;
                        let cur = *vars.get(&var).unwrap_or(&0);
                        let next = match op {
                            AssignOp::Set => rhs32,
                            AssignOp::OrSet => cur | rhs32,
                            AssignOp::AndSet => cur & rhs32,
                        };
                        vars.insert(var.clone(), next);
                        actions.push(DbgConfAction {
                            line,
                            kind: "assign".into(),
                            target: var,
                            address: None,
                            value: Some(next),
                            applied: true,
                            error: None,
                        });
                    }
                    Err(e) => {
                        let msg = e.message.clone();
                        errors.push(msg.clone());
                        actions.push(DbgConfAction {
                            line,
                            kind: "assign".into(),
                            target: var,
                            address: None,
                            value: None,
                            applied: false,
                            error: Some(msg),
                        });
                        if stop_on_error {
                            return Err(e);
                        }
                    }
                }
            }
            DbgConfStmt::Write32 { line, addr, val } => {
                let addr_res = eval_expr(&addr, &vars, dry_run, bus);
                let val_res = eval_expr(&val, &vars, dry_run, bus);
                match (addr_res, val_res) {
                    (Ok(a), Ok(v)) => {
                        let v32 = v as u32;
                        written_addrs.insert(a);
                        if dry_run {
                            actions.push(DbgConfAction {
                                line,
                                kind: "write32".into(),
                                target: format!("0x{a:08X}"),
                                address: Some(a),
                                value: Some(v32),
                                applied: false,
                                error: None,
                            });
                        } else {
                            match bus.write_u32(a, v32) {
                                Ok(()) => {
                                    applied_writes += 1;
                                    actions.push(DbgConfAction {
                                        line,
                                        kind: "write32".into(),
                                        target: format!("0x{a:08X}"),
                                        address: Some(a),
                                        value: Some(v32),
                                        applied: true,
                                        error: None,
                                    });
                                }
                                Err(e) => {
                                    let msg = e.message.clone();
                                    errors.push(msg.clone());
                                    actions.push(DbgConfAction {
                                        line,
                                        kind: "write32".into(),
                                        target: format!("0x{a:08X}"),
                                        address: Some(a),
                                        value: Some(v32),
                                        applied: false,
                                        error: Some(msg),
                                    });
                                    if stop_on_error {
                                        return Err(e);
                                    }
                                }
                            }
                        }
                    }
                    (Err(e), _) | (_, Err(e)) => {
                        let msg = e.message.clone();
                        errors.push(msg.clone());
                        actions.push(DbgConfAction {
                            line,
                            kind: "write32".into(),
                            target: "expr".into(),
                            address: None,
                            value: None,
                            applied: false,
                            error: Some(msg),
                        });
                        if stop_on_error {
                            return Err(e);
                        }
                    }
                }
            }
            DbgConfStmt::Message { line, text } => {
                actions.push(DbgConfAction {
                    line,
                    kind: "message".into(),
                    target: text,
                    address: None,
                    value: None,
                    applied: true,
                    error: None,
                });
            }
        }
    }

    // Step B: Map CMSIS-Pack configuration variables to chip-family DBGMCU registers
    for &(var_name, reg_addr, preserve_or) in dbgmcu_mappings_for_chip(chip) {
        if written_addrs.contains(&reg_addr) {
            continue;
        }
        let Some(&val) = vars.get(var_name) else {
            continue;
        };
        if dry_run {
            actions.push(DbgConfAction {
                line: 0,
                kind: "dbgmcu_map".into(),
                target: var_name.into(),
                address: Some(reg_addr),
                value: Some(val | preserve_or),
                applied: false,
                error: None,
            });
            continue;
        }
        let effective = if preserve_or != 0 {
            match bus.read_u32(reg_addr) {
                Ok(cur) => cur | preserve_or | val,
                Err(e) => {
                    let msg = e.message.clone();
                    errors.push(msg.clone());
                    actions.push(DbgConfAction {
                        line: 0,
                        kind: "dbgmcu_map".into(),
                        target: var_name.into(),
                        address: Some(reg_addr),
                        value: Some(val | preserve_or),
                        applied: false,
                        error: Some(msg),
                    });
                    if stop_on_error {
                        return Err(e);
                    }
                    continue;
                }
            }
        } else {
            val
        };
        match bus.write_u32(reg_addr, effective) {
            Ok(()) => {
                applied_writes += 1;
                actions.push(DbgConfAction {
                    line: 0,
                    kind: "dbgmcu_map".into(),
                    target: var_name.into(),
                    address: Some(reg_addr),
                    value: Some(effective),
                    applied: true,
                    error: None,
                });
            }
            Err(e) => {
                let msg = e.message.clone();
                errors.push(msg.clone());
                actions.push(DbgConfAction {
                    line: 0,
                    kind: "dbgmcu_map".into(),
                    target: var_name.into(),
                    address: Some(reg_addr),
                    value: Some(effective),
                    applied: false,
                    error: Some(msg),
                });
                if stop_on_error {
                    return Err(e);
                }
            }
        }
    }

    Ok(DbgConfReport {
        path: path_label.to_string(),
        chip: chip.to_string(),
        variables: vars,
        actions,
        applied_writes,
        errors,
        dry_run,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    impl DbgConfBus for BTreeMap<u64, u32> {
        fn read_u32(&mut self, addr: u64) -> McuResult<u32> {
            Ok(*self.get(&addr).unwrap_or(&0))
        }
        fn write_u32(&mut self, addr: u64, val: u32) -> McuResult<()> {
            self.insert(addr, val);
            Ok(())
        }
    }

    struct PanicBus;
    impl DbgConfBus for PanicBus {
        fn read_u32(&mut self, _addr: u64) -> McuResult<u32> {
            panic!("dry_run must not read")
        }
        fn write_u32(&mut self, _addr: u64, _val: u32) -> McuResult<()> {
            panic!("dry_run must not write")
        }
    }

    struct FailWriteBus;
    impl DbgConfBus for FailWriteBus {
        fn read_u32(&mut self, _addr: u64) -> McuResult<u32> {
            Ok(0)
        }
        fn write_u32(&mut self, _addr: u64, _val: u32) -> McuResult<()> {
            Err(McuError::new(
                ErrorCode::IoError,
                FailureStage::BusWrite,
                "write failed",
                false,
                "retry",
            ))
        }
    }

    #[test]
    fn maps_stm32h7_dbgconf_variables_to_dbgmcu() {
        let script = r#"
            // Sample STM32H723.dbgconf
            DbgMCU_CR = 0x00000007;
            DbgMCU_APB3_Fz1 = 0x00000040;
            DbgMCU_APB1L_Fz1 = 0x02E003FF;
            DbgMCU_APB1H_Fz1 = 0x03000000;
            DbgMCU_APB2_Fz1 = 0x00070003;
            DbgMCU_APB4_Fz1 = 0x00041E80;
        "#;
        let mut regs = BTreeMap::new();
        regs.insert(0xE00E_1004u64, 0x0000_0000u32);
        let report = execute_dbgconf_str(
            "STM32H723.dbgconf",
            script,
            "STM32H723VGTx",
            true,
            false,
            &mut regs,
        )
        .unwrap();

        assert_eq!(report.applied_writes, 6);
        assert!(report.errors.is_empty());
        assert_eq!(regs[&0xE00E_1004], 0x0067_0007);
        assert_eq!(regs[&0xE00E_1034], 0x0000_0040);
        assert_eq!(regs[&0xE00E_103C], 0x02E0_03FF);
        assert_eq!(regs[&0xE00E_1044], 0x0300_0000);
        assert_eq!(regs[&0xE00E_104C], 0x0007_0003);
        assert_eq!(regs[&0xE00E_1054], 0x0004_1E80);
    }

    #[test]
    fn executes_write32_read32_and_bitwise_ops_and_dry_run() {
        let script = r#"
            __var v = Read32(0xE00E1004);
            v |= (1 << 20);
            Write32(0xE00E1004, v);
            _WDWORD(0xE00E1034, 0x40 & ~0x00);
        "#;
        let mut regs = BTreeMap::new();
        regs.insert(0xE00E_1004u64, 0x0000_0007u32);

        let dry = execute_dbgconf_str(
            "test.dbgconf",
            script,
            "STM32H723VGTx",
            true,
            true,
            &mut PanicBus,
        )
        .unwrap();
        assert_eq!(dry.applied_writes, 0);
        assert!(dry.dry_run);

        let live = execute_dbgconf_str(
            "test.dbgconf",
            script,
            "STM32H723VGTx",
            true,
            false,
            &mut regs,
        )
        .unwrap();
        assert_eq!(live.applied_writes, 2);
        assert_eq!(regs[&0xE00E_1004], 0x0010_0007);
        assert_eq!(regs[&0xE00E_1034], 0x40);
    }

    #[test]
    fn stop_on_error_aborts_on_write_failure() {
        let script = "Write32(0xE00E1004, 1); Write32(0xE00E1034, 2);";
        let err = execute_dbgconf_str(
            "err.dbgconf",
            script,
            "STM32H723VGTx",
            true,
            false,
            &mut FailWriteBus,
        )
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::IoError);

        let cont = execute_dbgconf_str(
            "err.dbgconf",
            script,
            "STM32H723VGTx",
            false,
            false,
            &mut FailWriteBus,
        )
        .unwrap();
        assert_eq!(cont.errors.len(), 2);
        assert_eq!(cont.applied_writes, 0);
    }
}
