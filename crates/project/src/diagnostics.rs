use mcu_engine::{Diagnostic, DiagnosticSeverity};

pub fn interpret_uv4_exit_code(code: i32) -> (bool, &'static str) {
    match code {
        0 => (true, "No errors or warnings"),
        1 => (true, "Warnings only (build succeeded)"),
        2 => (false, "Build failed with errors"),
        3 => (false, "Fatal error"),
        11 => (false, "Cannot open project file for writing"),
        12 => (false, "Device with given name not found in database"),
        13 => (false, "Error writing project file"),
        15 => (false, "Error reading import XML file"),
        _ => (false, "Non-zero UV4 exit code"),
    }
}

pub fn parse_diagnostics(raw_log: &str) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    for line in raw_log.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(d) = parse_armcc(trimmed) {
            out.push(d);
        } else if let Some(d) = parse_gcc_or_armclang(trimmed) {
            out.push(d);
        } else if let Some(d) = parse_linker(trimmed) {
            out.push(d);
        }
    }
    out
}

/// Parses `path/file.c:12:5: error: message [-Wflag]`
fn parse_gcc_or_armclang(line: &str) -> Option<Diagnostic> {
    let (sev, sev_tag) = if line.contains(": fatal error:") {
        (DiagnosticSeverity::Error, ": fatal error:")
    } else if line.contains(": error:") {
        (DiagnosticSeverity::Error, ": error:")
    } else if line.contains(": warning:") {
        (DiagnosticSeverity::Warning, ": warning:")
    } else if line.contains(": note:") {
        (DiagnosticSeverity::Note, ": note:")
    } else {
        return None;
    };

    let (loc, msg_part) = line.split_once(sev_tag)?;
    let (file, line_no, col_no) = split_location_colons(loc);
    let msg = msg_part.trim().to_string();
    let code = extract_bracket_code(&msg);
    Some(Diagnostic {
        file,
        line: line_no,
        column: col_no,
        severity: sev,
        code,
        message: msg,
        raw: line.to_string(),
    })
}

/// Parses `file.c(12): error:  #20: identifier "foo" is undefined`
fn parse_armcc(line: &str) -> Option<Diagnostic> {
    let open = line.find('(')?;
    let close = line[open..].find("):")?;
    let file = line[..open].trim().to_string();
    let line_no = line[open + 1..open + close].trim().parse::<u32>().ok()?;
    let rest = line[open + close + 2..].trim();
    let (sev, msg_rest) = if let Some(r) = rest.strip_prefix("error:") {
        (DiagnosticSeverity::Error, r.trim())
    } else if let Some(r) = rest.strip_prefix("warning:") {
        (DiagnosticSeverity::Warning, r.trim())
    } else {
        return None;
    };
    let (code, msg) = if msg_rest.starts_with('#') {
        if let Some((c, m)) = msg_rest.split_once(':') {
            (Some(c.trim().to_string()), m.trim().to_string())
        } else {
            (None, msg_rest.to_string())
        }
    } else {
        (None, msg_rest.to_string())
    };
    Some(Diagnostic {
        file: Some(file),
        line: Some(line_no),
        column: None,
        severity: sev,
        code,
        message: msg,
        raw: line.to_string(),
    })
}

fn parse_linker(line: &str) -> Option<Diagnostic> {
    if line.contains("undefined reference to") || line.contains("L6218E:") || line.contains("ld: error:") {
        let code = if line.contains("L6218E:") {
            Some("L6218E".into())
        } else {
            None
        };
        return Some(Diagnostic {
            file: None,
            line: None,
            column: None,
            severity: DiagnosticSeverity::Error,
            code,
            message: line.to_string(),
            raw: line.to_string(),
        });
    }
    None
}

fn split_location_colons(loc: &str) -> (Option<String>, Option<u32>, Option<u32>) {
    let parts: Vec<&str> = loc.rsplitn(3, ':').collect();
    match parts.as_slice() {
        [col_s, line_s, file_s] => {
            if let (Ok(c), Ok(l)) = (col_s.parse::<u32>(), line_s.parse::<u32>()) {
                return (Some((*file_s).to_string()), Some(l), Some(c));
            }
            if let Ok(l) = col_s.parse::<u32>() {
                return (Some(format!("{file_s}:{line_s}")), Some(l), None);
            }
            (Some(loc.to_string()), None, None)
        }
        [line_s, file_s] => {
            if let Ok(l) = line_s.parse::<u32>() {
                (Some((*file_s).to_string()), Some(l), None)
            } else {
                (Some(loc.to_string()), None, None)
            }
        }
        _ => (Some(loc.to_string()), None, None),
    }
}

fn extract_bracket_code(msg: &str) -> Option<String> {
    if let Some(start) = msg.rfind('[') {
        if let Some(end) = msg[start..].find(']') {
            let inner = msg[start + 1..start + end].trim();
            if !inner.is_empty() && inner.starts_with('-') {
                return Some(inner.to_string());
            }
        }
    }
    None
}
