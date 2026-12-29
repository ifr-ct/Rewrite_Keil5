use mcu_engine::{FailureStage, McuError, McuResult, SampleBatch, SampleQuality};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::Path;

pub struct CsvRecorder {
    writer: BufWriter<File>,
    vars: Vec<String>,
}

impl CsvRecorder {
    pub fn create(path: &Path, vars: &[String]) -> McuResult<Self> {
        let file = File::create(path).map_err(|e| McuError::io(FailureStage::BusRead, e))?;
        let mut writer = BufWriter::new(file);
        let mut header = vec![
            "seq".to_string(),
            "session_gen".to_string(),
            "host_start_ns".to_string(),
            "host_end_ns".to_string(),
            "board_tick".to_string(),
            "quality".to_string(),
            "source".to_string(),
        ];
        for v in vars {
            header.push(format!("{v}_raw"));
            header.push(format!("{v}_val"));
        }
        writeln!(writer, "{}", header.join(","))
            .map_err(|e| McuError::io(FailureStage::BusRead, e))?;
        Ok(Self {
            writer,
            vars: vars.to_vec(),
        })
    }

    pub fn write_batch(&mut self, batch: &SampleBatch) -> McuResult<()> {
        let mut cols = vec![
            batch.seq.to_string(),
            batch.session_generation.to_string(),
            batch.host_start_ns.to_string(),
            batch.host_end_ns.to_string(),
            batch.board_tick.map(|t| t.to_string()).unwrap_or_default(),
            format!("{:?}", batch.quality).to_ascii_lowercase(),
            format!("{:?}", batch.source).to_ascii_lowercase(),
        ];
        for name in &self.vars {
            if let Some(entry) = batch.entries.iter().find(|e| &e.variable == name) {
                let raw_hex = entry
                    .raw_bytes
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect::<String>();
                let val_str = entry
                    .value
                    .map(|v| format!("{}", v.as_f64()))
                    .unwrap_or_default();
                cols.push(raw_hex);
                cols.push(val_str);
            } else {
                cols.push(String::new());
                cols.push(String::new());
            }
        }
        writeln!(self.writer, "{}", cols.join(","))
            .map_err(|e| McuError::io(FailureStage::BusRead, e))
    }

    pub fn flush(&mut self) -> McuResult<()> {
        self.writer
            .flush()
            .map_err(|e| McuError::io(FailureStage::BusRead, e))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReplaySummary {
    pub path: String,
    pub total_batches: usize,
    pub valid_batches: usize,
    pub valid_ratio: f64,
    pub p95_interval_ms: f64,
    pub quality_counts: BTreeMap<String, usize>,
    pub value_transitions: BTreeMap<String, usize>,
    pub min_values: BTreeMap<String, f64>,
    pub max_values: BTreeMap<String, f64>,
}

pub fn replay_csv(path: &Path) -> McuResult<ReplaySummary> {
    let file = File::open(path).map_err(|e| McuError::io(FailureStage::BusRead, e))?;
    let mut reader = BufReader::new(file);
    let mut header_line = String::new();
    reader
        .read_line(&mut header_line)
        .map_err(|e| McuError::io(FailureStage::BusRead, e))?;
    let headers: Vec<String> = header_line
        .trim()
        .split(',')
        .map(|s| s.to_string())
        .collect();

    let mut val_cols: Vec<(usize, String)> = Vec::new();
    for (i, h) in headers.iter().enumerate() {
        if let Some(name) = h.strip_suffix("_val") {
            val_cols.push((i, name.to_string()));
        }
    }

    let mut total_batches = 0usize;
    let mut valid_batches = 0usize;
    let mut prev_ns: Option<u64> = None;
    let mut intervals_ms: Vec<f64> = Vec::new();
    let mut quality_counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut last_values: BTreeMap<String, f64> = BTreeMap::new();
    let mut value_transitions: BTreeMap<String, usize> = BTreeMap::new();
    let mut min_values: BTreeMap<String, f64> = BTreeMap::new();
    let mut max_values: BTreeMap<String, f64> = BTreeMap::new();

    for line in reader.lines() {
        let line = line.map_err(|e| McuError::io(FailureStage::BusRead, e))?;
        let t = line.trim();
        if t.is_empty() {
            continue;
        }
        let cols: Vec<&str> = t.split(',').collect();
        if cols.len() < 7 {
            continue;
        }
        total_batches += 1;
        if let Ok(start_ns) = cols[2].parse::<u64>() {
            if let Some(prev) = prev_ns {
                intervals_ms.push((start_ns.saturating_sub(prev)) as f64 / 1_000_000.0);
            }
            prev_ns = Some(start_ns);
        }
        let q = cols[5].to_string();
        *quality_counts.entry(q.clone()).or_insert(0) += 1;
        if q == format!("{:?}", SampleQuality::Valid).to_ascii_lowercase() {
            valid_batches += 1;
        }
        for (idx, name) in &val_cols {
            if let Some(raw) = cols.get(*idx) {
                if let Ok(v) = raw.parse::<f64>() {
                    if let Some(prev) = last_values.get(name) {
                        if (*prev - v).abs() > f64::EPSILON {
                            *value_transitions.entry(name.clone()).or_insert(0) += 1;
                        }
                    }
                    last_values.insert(name.clone(), v);
                    min_values
                        .entry(name.clone())
                        .and_modify(|m| { if v < *m { *m = v; } })
                        .or_insert(v);
                    max_values
                        .entry(name.clone())
                        .and_modify(|m| { if v > *m { *m = v; } })
                        .or_insert(v);
                }
            }
        }
    }

    intervals_ms.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let p95 = if intervals_ms.is_empty() {
        0.0
    } else {
        let idx = ((intervals_ms.len() as f64) * 0.95).ceil() as usize;
        intervals_ms[idx.saturating_sub(1).min(intervals_ms.len() - 1)]
    };

    let valid_ratio = if total_batches == 0 {
        0.0
    } else {
        valid_batches as f64 / total_batches as f64
    };

    Ok(ReplaySummary {
        path: path.to_string_lossy().into_owned(),
        total_batches,
        valid_batches,
        valid_ratio,
        p95_interval_ms: p95,
        quality_counts,
        value_transitions,
        min_values,
        max_values,
    })
}
