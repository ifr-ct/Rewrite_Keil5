use mcu_engine::ScalarType;
use std::future::Future;
use std::pin::Pin;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum EvalValue {
    Int(i64),
    UInt(u64),
    Float(f64),
}

impl EvalValue {
    pub fn is_truthy(self) -> bool {
        match self {
            EvalValue::Int(v) => v != 0,
            EvalValue::UInt(v) => v != 0,
            EvalValue::Float(v) => v != 0.0 && !v.is_nan(),
        }
    }

    pub fn to_f64(self) -> f64 {
        match self {
            EvalValue::Int(v) => v as f64,
            EvalValue::UInt(v) => v as f64,
            EvalValue::Float(v) => v,
        }
    }

    pub fn to_i64(self) -> i64 {
        match self {
            EvalValue::Int(v) => v,
            EvalValue::UInt(v) => v as i64,
            EvalValue::Float(v) => v as i64,
        }
    }

    pub fn to_u64(self) -> u64 {
        match self {
            EvalValue::Int(v) => v as u64,
            EvalValue::UInt(v) => v,
            EvalValue::Float(v) => v as u64,
        }
    }

    pub fn display_short(self) -> String {
        match self {
            EvalValue::Int(v) => format!("{v}"),
            EvalValue::UInt(v) => format!("{v} (0x{v:x})"),
            EvalValue::Float(v) => format!("{v:.6}").trim_end_matches('0').trim_end_matches('.').to_string(),
        }
    }

    pub fn from_scalar(st: ScalarType, val: f64) -> Self {
        match st {
            ScalarType::F32 => EvalValue::Float(val),
            ScalarType::I8 | ScalarType::I16 | ScalarType::I32 => EvalValue::Int(val as i64),
            ScalarType::U8 | ScalarType::U16 | ScalarType::U32 => EvalValue::UInt(val as u64),
        }
    }
}

/// Normalizes Keil-style symbol paths such as `\\proj\...\Core/Src/usart.c\huart3.RxState`
/// into `(optional_source_hint, clean_expression)`.
pub fn normalize_keil_expression(raw: &str) -> (Option<String>, String) {
    let trimmed = raw.trim();
    if !trimmed.starts_with(r"\\") {
        return (None, trimmed.to_string());
    }
    let parts: Vec<&str> = trimmed
        .trim_start_matches('\\')
        .split('\\')
        .filter(|s| !s.is_empty())
        .collect();
    if parts.is_empty() {
        return (None, String::new());
    }
    let expr = parts.last().copied().unwrap_or("").trim().to_string();
    let src_hint = parts[..parts.len().saturating_sub(1)]
        .iter()
        .rev()
        .find(|seg| {
            let lower = seg.to_ascii_lowercase();
            lower.ends_with(".c")
                || lower.ends_with(".cpp")
                || lower.ends_with(".cc")
                || lower.ends_with(".h")
                || lower.ends_with(".hpp")
                || lower.ends_with(".s")
        })
        .map(|s| s.to_string());
    (src_hint, expr)
}

/// When a watchpoint expression contains a comparison (e.g. `huart3.RxState == 34`),
/// splits out the left-hand target lvalue as the hardware watch target and keeps the full
/// expression as the software condition.
pub fn split_watchpoint_expr_and_condition(raw: &str) -> (String, Option<String>) {
    let trimmed = raw.trim();
    for op in ["==", "!=", "<=", ">=", "<", ">", "&&", "||"] {
        if let Some(pos) = trimmed.find(op) {
            let lhs = trimmed[..pos].trim();
            if !lhs.is_empty() {
                return (lhs.to_string(), Some(trimmed.to_string()));
            }
        }
    }
    (trimmed.to_string(), None)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnaryOp {
    Not,
    BitNot,
    Neg,
    Pos,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinaryOp {
    Or,
    And,
    BitOr,
    BitXor,
    BitAnd,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Shl,
    Shr,
    Add,
    Sub,
    Mul,
    Div,
    Mod,
}

#[derive(Debug, Clone, PartialEq)]
pub enum CondExpr {
    Literal(EvalValue),
    Register(String),
    VarPath(String),
    Unary(UnaryOp, Box<CondExpr>),
    Deref(ScalarType, Box<CondExpr>),
    Binary(BinaryOp, Box<CondExpr>, Box<CondExpr>),
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Int(u64),
    Float(f64),
    Ident(String),
    Reg(String),
    LParen,
    RParen,
    LBracket,
    RBracket,
    Dot,
    Arrow,
    Star,
    Slash,
    Percent,
    Plus,
    Minus,
    Bang,
    Tilde,
    Amp,
    Pipe,
    Caret,
    AndAnd,
    OrOr,
    EqEq,
    BangEq,
    Lt,
    Le,
    Gt,
    Ge,
    Shl,
    Shr,
}

fn tokenize(src: &str) -> Result<Vec<Tok>, String> {
    let bytes = src.as_bytes();
    let mut i = 0;
    let mut out = Vec::new();
    while i < bytes.len() {
        let c = bytes[i] as char;
        if c.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        // Two-character operators
        if i + 1 < bytes.len() {
            let two = &src[i..i + 2];
            let tok = match two {
                "&&" => Some(Tok::AndAnd),
                "||" => Some(Tok::OrOr),
                "==" => Some(Tok::EqEq),
                "!=" => Some(Tok::BangEq),
                "<=" => Some(Tok::Le),
                ">=" => Some(Tok::Ge),
                "<<" => Some(Tok::Shl),
                ">>" => Some(Tok::Shr),
                "->" => Some(Tok::Arrow),
                _ => None,
            };
            if let Some(t) = tok {
                out.push(t);
                i += 2;
                continue;
            }
        }
        match c {
            '(' => { out.push(Tok::LParen); i += 1; }
            ')' => { out.push(Tok::RParen); i += 1; }
            '[' => { out.push(Tok::LBracket); i += 1; }
            ']' => { out.push(Tok::RBracket); i += 1; }
            '.' => { out.push(Tok::Dot); i += 1; }
            '*' => { out.push(Tok::Star); i += 1; }
            '/' => { out.push(Tok::Slash); i += 1; }
            '%' => { out.push(Tok::Percent); i += 1; }
            '+' => { out.push(Tok::Plus); i += 1; }
            '-' => { out.push(Tok::Minus); i += 1; }
            '!' => { out.push(Tok::Bang); i += 1; }
            '~' => { out.push(Tok::Tilde); i += 1; }
            '&' => { out.push(Tok::Amp); i += 1; }
            '|' => { out.push(Tok::Pipe); i += 1; }
            '^' => { out.push(Tok::Caret); i += 1; }
            '<' => { out.push(Tok::Lt); i += 1; }
            '>' => { out.push(Tok::Gt); i += 1; }
            '$' => {
                i += 1;
                let start = i;
                while i < bytes.len() && ((bytes[i] as char).is_ascii_alphanumeric() || bytes[i] == b'_') {
                    i += 1;
                }
                if i == start {
                    return Err("Expected register name after '$'".into());
                }
                out.push(Tok::Reg(src[start..i].to_ascii_lowercase()));
            }
            '0'..='9' => {
                let start = i;
                if c == '0' && i + 1 < bytes.len() && (bytes[i + 1] == b'x' || bytes[i + 1] == b'X') {
                    i += 2;
                    let hex_start = i;
                    while i < bytes.len() && (bytes[i] as char).is_ascii_hexdigit() {
                        i += 1;
                    }
                    if i == hex_start {
                        return Err("Invalid hex literal".into());
                    }
                    let val = u64::from_str_radix(&src[hex_start..i], 16)
                        .map_err(|_| format!("Invalid hex literal '{}'", &src[start..i]))?;
                    // Skip optional U/L suffixes
                    while i < bytes.len() && matches!(bytes[i], b'u' | b'U' | b'l' | b'L') {
                        i += 1;
                    }
                    out.push(Tok::Int(val));
                } else if c == '0' && i + 1 < bytes.len() && (bytes[i + 1] == b'b' || bytes[i + 1] == b'B') {
                    i += 2;
                    let bin_start = i;
                    while i < bytes.len() && matches!(bytes[i], b'0' | b'1') {
                        i += 1;
                    }
                    if i == bin_start {
                        return Err("Invalid binary literal".into());
                    }
                    let val = u64::from_str_radix(&src[bin_start..i], 2)
                        .map_err(|_| format!("Invalid binary literal '{}'", &src[start..i]))?;
                    while i < bytes.len() && matches!(bytes[i], b'u' | b'U' | b'l' | b'L') {
                        i += 1;
                    }
                    out.push(Tok::Int(val));
                } else {
                    let mut is_float = false;
                    while i < bytes.len() && (bytes[i] as char).is_ascii_digit() {
                        i += 1;
                    }
                    if i < bytes.len() && bytes[i] == b'.' {
                        is_float = true;
                        i += 1;
                        while i < bytes.len() && (bytes[i] as char).is_ascii_digit() {
                            i += 1;
                        }
                    }
                    if i < bytes.len() && matches!(bytes[i], b'e' | b'E') {
                        is_float = true;
                        i += 1;
                        if i < bytes.len() && matches!(bytes[i], b'+' | b'-') {
                            i += 1;
                        }
                        while i < bytes.len() && (bytes[i] as char).is_ascii_digit() {
                            i += 1;
                        }
                    }
                    let num_str = &src[start..i];
                    if is_float || (i < bytes.len() && matches!(bytes[i], b'f' | b'F')) {
                        if i < bytes.len() && matches!(bytes[i], b'f' | b'F') {
                            i += 1;
                        }
                        let v: f64 = num_str
                            .parse()
                            .map_err(|_| format!("Invalid float literal '{num_str}'"))?;
                        out.push(Tok::Float(v));
                    } else {
                        let v: u64 = num_str
                            .parse()
                            .map_err(|_| format!("Invalid integer literal '{num_str}'"))?;
                        while i < bytes.len() && matches!(bytes[i], b'u' | b'U' | b'l' | b'L') {
                            i += 1;
                        }
                        out.push(Tok::Int(v));
                    }
                }
            }
            'a'..='z' | 'A'..='Z' | '_' => {
                let start = i;
                while i < bytes.len() && ((bytes[i] as char).is_ascii_alphanumeric() || bytes[i] == b'_') {
                    i += 1;
                }
                out.push(Tok::Ident(src[start..i].to_string()));
            }
            _ => {
                return Err(format!("Unexpected character '{c}' in condition expression"));
            }
        }
    }
    Ok(out)
}

fn parse_scalar_cast_name(name: &str) -> Option<ScalarType> {
    match name {
        "u8" | "uint8_t" | "unsigned char" => Some(ScalarType::U8),
        "i8" | "int8_t" | "char" | "signed char" => Some(ScalarType::I8),
        "u16" | "uint16_t" | "unsigned short" => Some(ScalarType::U16),
        "i16" | "int16_t" | "short" | "signed short" => Some(ScalarType::I16),
        "u32" | "uint32_t" | "unsigned int" | "unsigned" => Some(ScalarType::U32),
        "i32" | "int32_t" | "int" | "signed int" | "signed" => Some(ScalarType::I32),
        "f32" | "float" => Some(ScalarType::F32),
        _ => None,
    }
}

struct Parser {
    toks: Vec<Tok>,
    pos: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos)
    }

    fn next(&mut self) -> Option<Tok> {
        let t = self.toks.get(self.pos).cloned();
        if t.is_some() {
            self.pos += 1;
        }
        t
    }

    fn parse_or(&mut self) -> Result<CondExpr, String> {
        let mut lhs = self.parse_and()?;
        while matches!(self.peek(), Some(Tok::OrOr)) {
            self.next();
            let rhs = self.parse_and()?;
            lhs = CondExpr::Binary(BinaryOp::Or, Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn parse_and(&mut self) -> Result<CondExpr, String> {
        let mut lhs = self.parse_bitor()?;
        while matches!(self.peek(), Some(Tok::AndAnd)) {
            self.next();
            let rhs = self.parse_bitor()?;
            lhs = CondExpr::Binary(BinaryOp::And, Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn parse_bitor(&mut self) -> Result<CondExpr, String> {
        let mut lhs = self.parse_bitxor()?;
        while matches!(self.peek(), Some(Tok::Pipe)) {
            self.next();
            let rhs = self.parse_bitxor()?;
            lhs = CondExpr::Binary(BinaryOp::BitOr, Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn parse_bitxor(&mut self) -> Result<CondExpr, String> {
        let mut lhs = self.parse_bitand()?;
        while matches!(self.peek(), Some(Tok::Caret)) {
            self.next();
            let rhs = self.parse_bitand()?;
            lhs = CondExpr::Binary(BinaryOp::BitXor, Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn parse_bitand(&mut self) -> Result<CondExpr, String> {
        let mut lhs = self.parse_eq()?;
        while matches!(self.peek(), Some(Tok::Amp)) {
            self.next();
            let rhs = self.parse_eq()?;
            lhs = CondExpr::Binary(BinaryOp::BitAnd, Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn parse_eq(&mut self) -> Result<CondExpr, String> {
        let mut lhs = self.parse_rel()?;
        loop {
            let op = match self.peek() {
                Some(Tok::EqEq) => BinaryOp::Eq,
                Some(Tok::BangEq) => BinaryOp::Ne,
                _ => break,
            };
            self.next();
            let rhs = self.parse_rel()?;
            lhs = CondExpr::Binary(op, Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn parse_rel(&mut self) -> Result<CondExpr, String> {
        let mut lhs = self.parse_shift()?;
        loop {
            let op = match self.peek() {
                Some(Tok::Lt) => BinaryOp::Lt,
                Some(Tok::Le) => BinaryOp::Le,
                Some(Tok::Gt) => BinaryOp::Gt,
                Some(Tok::Ge) => BinaryOp::Ge,
                _ => break,
            };
            self.next();
            let rhs = self.parse_shift()?;
            lhs = CondExpr::Binary(op, Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn parse_shift(&mut self) -> Result<CondExpr, String> {
        let mut lhs = self.parse_add()?;
        loop {
            let op = match self.peek() {
                Some(Tok::Shl) => BinaryOp::Shl,
                Some(Tok::Shr) => BinaryOp::Shr,
                _ => break,
            };
            self.next();
            let rhs = self.parse_add()?;
            lhs = CondExpr::Binary(op, Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn parse_add(&mut self) -> Result<CondExpr, String> {
        let mut lhs = self.parse_mul()?;
        loop {
            let op = match self.peek() {
                Some(Tok::Plus) => BinaryOp::Add,
                Some(Tok::Minus) => BinaryOp::Sub,
                _ => break,
            };
            self.next();
            let rhs = self.parse_mul()?;
            lhs = CondExpr::Binary(op, Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn parse_mul(&mut self) -> Result<CondExpr, String> {
        let mut lhs = self.parse_unary()?;
        loop {
            let op = match self.peek() {
                Some(Tok::Star) => BinaryOp::Mul,
                Some(Tok::Slash) => BinaryOp::Div,
                Some(Tok::Percent) => BinaryOp::Mod,
                _ => break,
            };
            self.next();
            let rhs = self.parse_unary()?;
            lhs = CondExpr::Binary(op, Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn try_parse_deref_cast(&mut self) -> Option<Result<CondExpr, String>> {
        if !matches!(self.peek(), Some(Tok::LParen)) {
            return None;
        }
        let saved = self.pos;
        self.next(); // '('
        let mut words = Vec::new();
        while let Some(Tok::Ident(w)) = self.peek().cloned() {
            if w == "volatile" || w == "const" {
                self.next();
                continue;
            }
            words.push(w);
            self.next();
        }
        let joined = words.join(" ");
        let st = parse_scalar_cast_name(&joined);
        if st.is_none() || !matches!(self.peek(), Some(Tok::Star)) {
            self.pos = saved;
            return None;
        }
        self.next(); // '*'
        if !matches!(self.peek(), Some(Tok::RParen)) {
            self.pos = saved;
            return None;
        }
        self.next(); // ')'
        Some(self.parse_unary().map(|inner| CondExpr::Deref(st.unwrap(), Box::new(inner))))
    }

    fn parse_unary(&mut self) -> Result<CondExpr, String> {
        match self.peek() {
            Some(Tok::Bang) => {
                self.next();
                Ok(CondExpr::Unary(UnaryOp::Not, Box::new(self.parse_unary()?)))
            }
            Some(Tok::Tilde) => {
                self.next();
                Ok(CondExpr::Unary(UnaryOp::BitNot, Box::new(self.parse_unary()?)))
            }
            Some(Tok::Minus) => {
                self.next();
                Ok(CondExpr::Unary(UnaryOp::Neg, Box::new(self.parse_unary()?)))
            }
            Some(Tok::Plus) => {
                self.next();
                Ok(CondExpr::Unary(UnaryOp::Pos, Box::new(self.parse_unary()?)))
            }
            Some(Tok::Star) => {
                self.next();
                if let Some(res) = self.try_parse_deref_cast() {
                    res
                } else {
                    Ok(CondExpr::Deref(ScalarType::U32, Box::new(self.parse_unary()?)))
                }
            }
            _ => self.parse_primary(),
        }
    }

    fn parse_primary(&mut self) -> Result<CondExpr, String> {
        match self.next() {
            Some(Tok::Int(v)) => Ok(CondExpr::Literal(EvalValue::UInt(v))),
            Some(Tok::Float(v)) => Ok(CondExpr::Literal(EvalValue::Float(v))),
            Some(Tok::Reg(r)) => Ok(CondExpr::Register(r)),
            Some(Tok::LParen) => {
                let inner = self.parse_or()?;
                if !matches!(self.next(), Some(Tok::RParen)) {
                    return Err("Expected ')'".into());
                }
                Ok(inner)
            }
            Some(Tok::Ident(name)) => {
                let mut path = name;
                loop {
                    match self.peek() {
                        Some(Tok::Dot) => {
                            self.next();
                            match self.next() {
                                Some(Tok::Ident(field)) => {
                                    path.push('.');
                                    path.push_str(&field);
                                }
                                _ => return Err(format!("Expected field name after '{path}.'")),
                            }
                        }
                        Some(Tok::Arrow) => {
                            self.next();
                            match self.next() {
                                Some(Tok::Ident(field)) => {
                                    path.push_str("->");
                                    path.push_str(&field);
                                }
                                _ => return Err(format!("Expected field name after '{path}->'")),
                            }
                        }
                        Some(Tok::LBracket) => {
                            self.next();
                            match self.next() {
                                Some(Tok::Int(idx)) => {
                                    path.push('[');
                                    path.push_str(&idx.to_string());
                                    path.push(']');
                                }
                                _ => return Err(format!("Expected integer index in '{path}[...]'")),
                            }
                            if !matches!(self.next(), Some(Tok::RBracket)) {
                                return Err("Expected ']'".into());
                            }
                        }
                        _ => break,
                    }
                }
                Ok(CondExpr::VarPath(path))
            }
            Some(other) => Err(format!("Unexpected token {other:?} in condition expression")),
            None => Err("Unexpected end of condition expression".into()),
        }
    }
}

pub fn parse_condition(src: &str) -> Result<CondExpr, String> {
    let (_, clean) = normalize_keil_expression(src);
    if clean.trim().is_empty() {
        return Err("Condition expression is empty".into());
    }
    let toks = tokenize(&clean)?;
    if toks.is_empty() {
        return Err("Condition expression is empty".into());
    }
    let mut parser = Parser { toks, pos: 0 };
    let expr = parser.parse_or()?;
    if parser.pos < parser.toks.len() {
        return Err(format!("Unexpected trailing token {:?}", parser.toks[parser.pos]));
    }
    Ok(expr)
}

impl CondExpr {
    pub fn references_register(&self) -> bool {
        match self {
            CondExpr::Register(_) => true,
            CondExpr::Literal(_) | CondExpr::VarPath(_) => false,
            CondExpr::Unary(_, inner) | CondExpr::Deref(_, inner) => inner.references_register(),
            CondExpr::Binary(_, lhs, rhs) => lhs.references_register() || rhs.references_register(),
        }
    }

    pub fn can_eval_without_regs<F>(&self, is_global_or_enum: &mut F) -> bool
    where
        F: FnMut(&str) -> bool,
    {
        match self {
            CondExpr::Register(_) => false,
            CondExpr::Literal(_) => true,
            CondExpr::VarPath(p) => is_global_or_enum(p),
            CondExpr::Unary(_, inner) | CondExpr::Deref(_, inner) => {
                inner.can_eval_without_regs(is_global_or_enum)
            }
            CondExpr::Binary(_, lhs, rhs) => {
                lhs.can_eval_without_regs(is_global_or_enum)
                    && rhs.can_eval_without_regs(is_global_or_enum)
            }
        }
    }
}

/// Extracts a 32-bit constant from an exact equality condition matching `target_expr`
/// (e.g. `uwTick == 340000`, `340000 == uwTick`, or `huart3.RxState == HAL_UART_STATE_BUSY_RX`).
pub fn extract_watchpoint_eq_const<F>(
    cond: &CondExpr,
    target_expr: &str,
    mut lookup_enum: F,
) -> Option<u32>
where
    F: FnMut(&str) -> Option<i64>,
{
    let CondExpr::Binary(BinaryOp::Eq, lhs, rhs) = cond else {
        return None;
    };
    let (_, norm_target) = normalize_keil_expression(target_expr);
    let norm_target = norm_target.replace("->", ".");
    if norm_target.is_empty() {
        return None;
    }
    let matches_target = |expr: &CondExpr| match expr {
        CondExpr::VarPath(p) => p.replace("->", ".") == norm_target,
        _ => false,
    };
    let extract_const = |expr: &CondExpr, lookup: &mut F| -> Option<u32> {
        match expr {
            CondExpr::Literal(EvalValue::UInt(v)) => u32::try_from(*v).ok(),
            CondExpr::Literal(EvalValue::Int(v)) => {
                if *v >= i32::MIN as i64 && *v <= u32::MAX as i64 {
                    Some(*v as u32)
                } else {
                    None
                }
            }
            CondExpr::VarPath(name) => {
                let v = lookup(name)?;
                if v >= i32::MIN as i64 && v <= u32::MAX as i64 {
                    Some(v as u32)
                } else {
                    None
                }
            }
            _ => None,
        }
    };
    if matches_target(lhs) {
        extract_const(rhs, &mut lookup_enum)
    } else if matches_target(rhs) {
        extract_const(lhs, &mut lookup_enum)
    } else {
        None
    }
}

pub trait CondResolver {
    fn resolve_register(&mut self, name: &str) -> Option<u32>;
    fn resolve_variable(&mut self, path: &str) -> Result<EvalValue, String>;
    fn read_scalar(&mut self, addr: u64, st: ScalarType) -> Result<EvalValue, String>;
}

pub trait AsyncCondResolver {
    fn resolve_register(&mut self, name: &str) -> Option<u32>;
    fn resolve_variable<'a>(
        &'a mut self,
        path: &'a str,
    ) -> Pin<Box<dyn Future<Output = Result<EvalValue, String>> + Send + 'a>>;
    fn read_scalar<'a>(
        &'a mut self,
        addr: u64,
        st: ScalarType,
    ) -> Pin<Box<dyn Future<Output = Result<EvalValue, String>> + Send + 'a>>;
}

fn eval_unary(op: UnaryOp, v: EvalValue) -> EvalValue {
    match op {
        UnaryOp::Not => EvalValue::UInt(if v.is_truthy() { 0 } else { 1 }),
        UnaryOp::BitNot => EvalValue::UInt(!v.to_u64()),
        UnaryOp::Neg => match v {
            EvalValue::Float(f) => EvalValue::Float(-f),
            EvalValue::Int(i) => EvalValue::Int(i.wrapping_neg()),
            EvalValue::UInt(u) => EvalValue::Int((u as i64).wrapping_neg()),
        },
        UnaryOp::Pos => v,
    }
}

fn eval_binary(op: BinaryOp, l: EvalValue, r: EvalValue) -> Result<EvalValue, String> {
    let any_float = matches!(l, EvalValue::Float(_)) || matches!(r, EvalValue::Float(_));
    let any_signed = matches!(l, EvalValue::Int(_)) || matches!(r, EvalValue::Int(_));
    match op {
        BinaryOp::Eq => {
            let b = if any_float {
                l.to_f64() == r.to_f64()
            } else if any_signed {
                l.to_i64() == r.to_i64()
            } else {
                l.to_u64() == r.to_u64()
            };
            Ok(EvalValue::UInt(u64::from(b)))
        }
        BinaryOp::Ne => {
            let b = if any_float {
                l.to_f64() != r.to_f64()
            } else if any_signed {
                l.to_i64() != r.to_i64()
            } else {
                l.to_u64() != r.to_u64()
            };
            Ok(EvalValue::UInt(u64::from(b)))
        }
        BinaryOp::Lt => Ok(EvalValue::UInt(u64::from(if any_float {
            l.to_f64() < r.to_f64()
        } else if any_signed {
            l.to_i64() < r.to_i64()
        } else {
            l.to_u64() < r.to_u64()
        }))),
        BinaryOp::Le => Ok(EvalValue::UInt(u64::from(if any_float {
            l.to_f64() <= r.to_f64()
        } else if any_signed {
            l.to_i64() <= r.to_i64()
        } else {
            l.to_u64() <= r.to_u64()
        }))),
        BinaryOp::Gt => Ok(EvalValue::UInt(u64::from(if any_float {
            l.to_f64() > r.to_f64()
        } else if any_signed {
            l.to_i64() > r.to_i64()
        } else {
            l.to_u64() > r.to_u64()
        }))),
        BinaryOp::Ge => Ok(EvalValue::UInt(u64::from(if any_float {
            l.to_f64() >= r.to_f64()
        } else if any_signed {
            l.to_i64() >= r.to_i64()
        } else {
            l.to_u64() >= r.to_u64()
        }))),
        BinaryOp::BitOr => Ok(EvalValue::UInt(l.to_u64() | r.to_u64())),
        BinaryOp::BitXor => Ok(EvalValue::UInt(l.to_u64() ^ r.to_u64())),
        BinaryOp::BitAnd => Ok(EvalValue::UInt(l.to_u64() & r.to_u64())),
        BinaryOp::Shl => Ok(EvalValue::UInt(l.to_u64().wrapping_shl(r.to_u64() as u32))),
        BinaryOp::Shr => Ok(EvalValue::UInt(l.to_u64().wrapping_shr(r.to_u64() as u32))),
        BinaryOp::Add => Ok(if any_float {
            EvalValue::Float(l.to_f64() + r.to_f64())
        } else if any_signed {
            EvalValue::Int(l.to_i64().wrapping_add(r.to_i64()))
        } else {
            EvalValue::UInt(l.to_u64().wrapping_add(r.to_u64()))
        }),
        BinaryOp::Sub => Ok(if any_float {
            EvalValue::Float(l.to_f64() - r.to_f64())
        } else if any_signed {
            EvalValue::Int(l.to_i64().wrapping_sub(r.to_i64()))
        } else {
            EvalValue::UInt(l.to_u64().wrapping_sub(r.to_u64()))
        }),
        BinaryOp::Mul => Ok(if any_float {
            EvalValue::Float(l.to_f64() * r.to_f64())
        } else if any_signed {
            EvalValue::Int(l.to_i64().wrapping_mul(r.to_i64()))
        } else {
            EvalValue::UInt(l.to_u64().wrapping_mul(r.to_u64()))
        }),
        BinaryOp::Div => {
            if any_float {
                let d = r.to_f64();
                if d == 0.0 {
                    return Err("Division by zero".into());
                }
                Ok(EvalValue::Float(l.to_f64() / d))
            } else if any_signed {
                let d = r.to_i64();
                if d == 0 {
                    return Err("Division by zero".into());
                }
                Ok(EvalValue::Int(l.to_i64().wrapping_div(d)))
            } else {
                let d = r.to_u64();
                if d == 0 {
                    return Err("Division by zero".into());
                }
                Ok(EvalValue::UInt(l.to_u64() / d))
            }
        }
        BinaryOp::Mod => {
            if any_signed {
                let d = r.to_i64();
                if d == 0 {
                    return Err("Modulo by zero".into());
                }
                Ok(EvalValue::Int(l.to_i64().wrapping_rem(d)))
            } else {
                let d = r.to_u64();
                if d == 0 {
                    return Err("Modulo by zero".into());
                }
                Ok(EvalValue::UInt(l.to_u64() % d))
            }
        }
        BinaryOp::And => Ok(EvalValue::UInt(u64::from(l.is_truthy() && r.is_truthy()))),
        BinaryOp::Or => Ok(EvalValue::UInt(u64::from(l.is_truthy() || r.is_truthy()))),
    }
}

pub fn eval_condition(expr: &CondExpr, resolver: &mut dyn CondResolver) -> Result<EvalValue, String> {
    match expr {
        CondExpr::Literal(v) => Ok(*v),
        CondExpr::Register(name) => resolver
            .resolve_register(name)
            .map(|v| EvalValue::UInt(v as u64))
            .ok_or_else(|| format!("Unknown register '${name}'")),
        CondExpr::VarPath(path) => resolver.resolve_variable(path),
        CondExpr::Unary(op, inner) => Ok(eval_unary(*op, eval_condition(inner, resolver)?)),
        CondExpr::Deref(st, inner) => {
            let addr = eval_condition(inner, resolver)?.to_u64();
            resolver.read_scalar(addr, *st)
        }
        CondExpr::Binary(BinaryOp::And, lhs, rhs) => {
            let l = eval_condition(lhs, resolver)?;
            if !l.is_truthy() {
                return Ok(EvalValue::UInt(0));
            }
            Ok(EvalValue::UInt(u64::from(eval_condition(rhs, resolver)?.is_truthy())))
        }
        CondExpr::Binary(BinaryOp::Or, lhs, rhs) => {
            let l = eval_condition(lhs, resolver)?;
            if l.is_truthy() {
                return Ok(EvalValue::UInt(1));
            }
            Ok(EvalValue::UInt(u64::from(eval_condition(rhs, resolver)?.is_truthy())))
        }
        CondExpr::Binary(op, lhs, rhs) => {
            let l = eval_condition(lhs, resolver)?;
            let r = eval_condition(rhs, resolver)?;
            eval_binary(*op, l, r)
        }
    }
}

pub fn eval_condition_async<'a>(
    expr: &'a CondExpr,
    resolver: &'a mut (dyn AsyncCondResolver + Send),
) -> Pin<Box<dyn Future<Output = Result<EvalValue, String>> + Send + 'a>> {
    Box::pin(async move {
        match expr {
            CondExpr::Literal(v) => Ok(*v),
            CondExpr::Register(name) => resolver
                .resolve_register(name)
                .map(|v| EvalValue::UInt(v as u64))
                .ok_or_else(|| format!("Unknown register '${name}'")),
            CondExpr::VarPath(path) => resolver.resolve_variable(path).await,
            CondExpr::Unary(op, inner) => {
                Ok(eval_unary(*op, eval_condition_async(inner, resolver).await?))
            }
            CondExpr::Deref(st, inner) => {
                let addr = eval_condition_async(inner, resolver).await?.to_u64();
                resolver.read_scalar(addr, *st).await
            }
            CondExpr::Binary(BinaryOp::And, lhs, rhs) => {
                let l = eval_condition_async(lhs, resolver).await?;
                if !l.is_truthy() {
                    return Ok(EvalValue::UInt(0));
                }
                Ok(EvalValue::UInt(u64::from(
                    eval_condition_async(rhs, resolver).await?.is_truthy(),
                )))
            }
            CondExpr::Binary(BinaryOp::Or, lhs, rhs) => {
                let l = eval_condition_async(lhs, resolver).await?;
                if l.is_truthy() {
                    return Ok(EvalValue::UInt(1));
                }
                Ok(EvalValue::UInt(u64::from(
                    eval_condition_async(rhs, resolver).await?.is_truthy(),
                )))
            }
            CondExpr::Binary(op, lhs, rhs) => {
                let l = eval_condition_async(lhs, resolver).await?;
                let r = eval_condition_async(rhs, resolver).await?;
                eval_binary(*op, l, r)
            }
        }
    })
}

fn format_printf_simple(fmt: &str, args: &[EvalValue]) -> String {
    let mut out = String::new();
    let chars: Vec<char> = fmt.chars().collect();
    let mut i = 0;
    let mut arg_idx = 0;
    while i < chars.len() {
        if chars[i] == '%' && i + 1 < chars.len() {
            let next = chars[i + 1];
            if next == '%' {
                out.push('%');
                i += 2;
                continue;
            }
            if let Some(val) = args.get(arg_idx).copied() {
                match next {
                    'd' | 'i' => out.push_str(&format!("{}", val.to_i64())),
                    'u' => out.push_str(&format!("{}", val.to_u64())),
                    'x' => out.push_str(&format!("{:x}", val.to_u64())),
                    'X' => out.push_str(&format!("{:X}", val.to_u64())),
                    'f' | 'g' => out.push_str(&format!("{:.4}", val.to_f64())),
                    _ => {
                        out.push('%');
                        out.push(next);
                        i += 2;
                        continue;
                    }
                }
                arg_idx += 1;
                i += 2;
                continue;
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

pub fn format_command_log(cmd: &str, resolver: &mut dyn CondResolver) -> String {
    let trimmed = cmd.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if let Some(inner) = trimmed.strip_prefix("printf(").and_then(|s| s.strip_suffix(')')) {
        if let Some(q1) = inner.find('"') {
            if let Some(q2_rel) = inner[q1 + 1..].find('"') {
                let fmt = &inner[q1 + 1..q1 + 1 + q2_rel];
                let rest = inner[q1 + 1 + q2_rel + 1..].trim_start_matches([',', ' ']);
                let vals: Vec<EvalValue> = rest
                    .split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .filter_map(|e| parse_condition(e).ok().and_then(|ast| eval_condition(&ast, resolver).ok()))
                    .collect();
                return format_printf_simple(fmt, &vals);
            }
        }
    }
    let parts: Vec<String> = trimmed
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|part| match parse_condition(part).and_then(|ast| eval_condition(&ast, resolver)) {
            Ok(v) => format!("{part}={}", v.display_short()),
            Err(_) => part.to_string(),
        })
        .collect();
    parts.join(", ")
}

pub async fn format_command_log_async(
    cmd: &str,
    resolver: &mut (dyn AsyncCondResolver + Send),
) -> String {
    let trimmed = cmd.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if let Some(inner) = trimmed.strip_prefix("printf(").and_then(|s| s.strip_suffix(')')) {
        if let Some(q1) = inner.find('"') {
            if let Some(q2_rel) = inner[q1 + 1..].find('"') {
                let fmt = &inner[q1 + 1..q1 + 1 + q2_rel];
                let rest = inner[q1 + 1 + q2_rel + 1..].trim_start_matches([',', ' ']);
                let mut vals = Vec::new();
                for e in rest.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                    if let Ok(ast) = parse_condition(e) {
                        if let Ok(v) = eval_condition_async(&ast, resolver).await {
                            vals.push(v);
                        }
                    }
                }
                return format_printf_simple(fmt, &vals);
            }
        }
    }
    let mut parts = Vec::new();
    for part in trimmed.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        match parse_condition(part) {
            Ok(ast) => match eval_condition_async(&ast, resolver).await {
                Ok(v) => parts.push(format!("{part}={}", v.display_short())),
                Err(_) => parts.push(part.to_string()),
            },
            Err(_) => parts.push(part.to_string()),
        }
    }
    parts.join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    struct MockResolver {
        vars: HashMap<String, EvalValue>,
        regs: HashMap<String, u32>,
        mem: HashMap<u64, u32>,
    }

    impl CondResolver for MockResolver {
        fn resolve_register(&mut self, name: &str) -> Option<u32> {
            self.regs.get(name).copied()
        }
        fn resolve_variable(&mut self, path: &str) -> Result<EvalValue, String> {
            self.vars
                .get(path)
                .copied()
                .ok_or_else(|| format!("Unknown variable '{path}'"))
        }
        fn read_scalar(&mut self, addr: u64, st: ScalarType) -> Result<EvalValue, String> {
            let word = *self.mem.get(&(addr & !3)).unwrap_or(&0);
            Ok(match st {
                ScalarType::U32 => EvalValue::UInt(word as u64),
                ScalarType::I32 => EvalValue::Int(word as i32 as i64),
                ScalarType::F32 => EvalValue::Float(f32::from_bits(word) as f64),
                ScalarType::U16 => EvalValue::UInt((word & 0xFFFF) as u64),
                ScalarType::I16 => EvalValue::Int((word as i16) as i64),
                ScalarType::U8 => EvalValue::UInt((word & 0xFF) as u64),
                ScalarType::I8 => EvalValue::Int((word as i8) as i64),
            })
        }
    }

    #[test]
    fn normalizes_keil_and_watchpoint_expressions() {
        let (src, expr) = normalize_keil_expression(r"\\freeRTOS01\.../Core/Src/usart.c\huart3.RxState");
        assert_eq!(src.as_deref(), Some(".../Core/Src/usart.c"));
        assert_eq!(expr, "huart3.RxState");

        let (target, cond) = split_watchpoint_expr_and_condition("huart3.RxState == 34");
        assert_eq!(target, "huart3.RxState");
        assert_eq!(cond.as_deref(), Some("huart3.RxState == 34"));

        let (target2, cond2) = split_watchpoint_expr_and_condition("huart3.RxState");
        assert_eq!(target2, "huart3.RxState");
        assert_eq!(cond2, None);
    }

    #[test]
    fn evaluates_precedence_bitwise_float_deref_and_errors() {
        let mut r = MockResolver {
            vars: HashMap::from([
                ("huart3.RxState".into(), EvalValue::UInt(0x22)),
                ("motors[0].speed".into(), EvalValue::Float(12.5)),
                ("flags".into(), EvalValue::UInt(0b1010)),
            ]),
            regs: HashMap::from([("r0".into(), 5)]),
            mem: HashMap::from([(0x2000_0000, 0xCAFE_BABE)]),
        };

        let check = |src: &str, r: &mut MockResolver| {
            eval_condition(&parse_condition(src).unwrap(), r).unwrap()
        };

        assert!(check("huart3.RxState == 0x22", &mut r).is_truthy());
        assert!(check("(flags & 0x02) != 0 && motors[0].speed > 10.0", &mut r).is_truthy());
        assert!(check("$r0 + 2 * 3 == 11", &mut r).is_truthy());
        assert!(!check("$r0 == 0 || flags == 1", &mut r).is_truthy());
        assert_eq!(check("*(uint32_t*)0x20000000", &mut r), EvalValue::UInt(0xCAFE_BABE));
        assert!(eval_condition(&parse_condition("10 / 0").unwrap(), &mut r).is_err());

        let log = format_command_log("printf(\"state=0x%x r0=%d\", huart3.RxState, $r0)", &mut r);
        assert_eq!(log, "state=0x22 r0=5");
    }

    #[test]
    fn extracts_watchpoint_eq_const_for_datavmatch() {
        let lookup = |name: &str| match name {
            "HAL_UART_STATE_BUSY_RX" => Some(0x22),
            _ => None,
        };
        assert_eq!(
            extract_watchpoint_eq_const(&parse_condition("uwTick == 340000").unwrap(), "uwTick", lookup),
            Some(340_000)
        );
        assert_eq!(
            extract_watchpoint_eq_const(&parse_condition("340000 == uwTick").unwrap(), "uwTick", lookup),
            Some(340_000)
        );
        assert_eq!(
            extract_watchpoint_eq_const(
                &parse_condition("huart3.RxState == HAL_UART_STATE_BUSY_RX").unwrap(),
                "huart3.RxState",
                lookup
            ),
            Some(0x22)
        );
        assert_eq!(
            extract_watchpoint_eq_const(&parse_condition("uwTick > 340000").unwrap(), "uwTick", lookup),
            None
        );
        assert_eq!(
            extract_watchpoint_eq_const(
                &parse_condition("uwTick == 340000 && flag == 1").unwrap(),
                "uwTick",
                lookup
            ),
            None
        );
        assert_eq!(
            extract_watchpoint_eq_const(&parse_condition("other == 1").unwrap(), "uwTick", lookup),
            None
        );

        let uw_ast = parse_condition("uwTick == 340000").unwrap();
        assert!(!uw_ast.references_register());
        assert!(uw_ast.can_eval_without_regs(&mut |p| p == "uwTick"));
        assert!(!uw_ast.can_eval_without_regs(&mut |_| false));
        let reg_ast = parse_condition("$r0 == 1").unwrap();
        assert!(reg_ast.references_register());
        assert!(!reg_ast.can_eval_without_regs(&mut |_| true));
    }
}
