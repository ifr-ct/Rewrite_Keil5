use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct RecordedChannelMeta {
    pub name: String,
    #[serde(default)]
    pub qualified_name: String,
    #[serde(default)]
    pub unit: String,
    #[serde(default)]
    pub type_name: Option<String>,
}

pub struct TelemetryCsvRecorder {
    writer: BufWriter<File>,
    path: PathBuf,
    channel_names: Vec<String>,
    pub sample_count: u64,
    last_flush_at: u64,
}

impl TelemetryCsvRecorder {
    pub fn create(
        path: &Path,
        source: &str,
        fingerprint: Option<u32>,
        channel_names: &[String],
    ) -> Result<Self, String> {
        let meta: Vec<RecordedChannelMeta> = channel_names
            .iter()
            .map(|n| RecordedChannelMeta {
                name: n.clone(),
                qualified_name: n.clone(),
                unit: String::new(),
                type_name: None,
            })
            .collect();
        Self::create_with_meta(path, None, source, fingerprint, &meta)
    }

    pub fn create_with_meta(
        path: &Path,
        record_id: Option<&str>,
        source: &str,
        fingerprint: Option<u32>,
        channels: &[RecordedChannelMeta],
    ) -> Result<Self, String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Failed to create recording dir: {e}"))?;
        }
        let file = File::create(path).map_err(|e| format!("Failed to create CSV: {e}"))?;
        let mut writer = BufWriter::with_capacity(32 * 1024, file);
        if let Some(rid) = record_id.filter(|s| !s.is_empty()) {
            writeln!(writer, "# record_id={rid}").map_err(|e| e.to_string())?;
        }
        writeln!(writer, "# source={source}").map_err(|e| e.to_string())?;
        let fp_text = fingerprint
            .map(|f| format!("0x{f:08X}"))
            .unwrap_or_else(|| "none".to_string());
        writeln!(writer, "# fingerprint={fp_text}").map_err(|e| e.to_string())?;
        if !channels.is_empty() {
            if let Ok(meta_json) = serde_json::to_string(channels) {
                writeln!(writer, "# channels_meta={meta_json}").map_err(|e| e.to_string())?;
            }
        }
        let channel_names: Vec<String> = channels.iter().map(|c| c.name.clone()).collect();
        let mut header = vec![
            "seq".to_string(),
            "t_ms".to_string(),
            "source".to_string(),
            "quality".to_string(),
        ];
        header.extend(channel_names.iter().cloned());
        writeln!(writer, "{}", header.join(",")).map_err(|e| e.to_string())?;
        writer.flush().map_err(|e| e.to_string())?;
        Ok(Self {
            writer,
            path: path.to_path_buf(),
            channel_names,
            sample_count: 0,
            last_flush_at: 0,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn write_frame(&mut self, seq: u64, t_ms: f64, source: &str, quality: &str, values: &[f32]) -> Result<(), String> {
        write!(self.writer, "{seq},{t_ms:.3},{source},{quality}")
            .map_err(|e| e.to_string())?;
        for i in 0..self.channel_names.len().max(values.len()) {
            let v = values.get(i).copied().unwrap_or(f32::NAN);
            write!(self.writer, ",{v}").map_err(|e| e.to_string())?;
        }
        writeln!(self.writer).map_err(|e| e.to_string())?;
        self.sample_count += 1;
        if self.sample_count - self.last_flush_at >= 64 {
            let _ = self.writer.flush();
            self.last_flush_at = self.sample_count;
        }
        Ok(())
    }

    pub fn flush(&mut self) -> Result<(), String> {
        self.writer.flush().map_err(|e| e.to_string())
    }

    pub fn finish_with_counters(&mut self, dropped_chunks: u64, sync_errors: u64) -> Result<(), String> {
        writeln!(self.writer, "# dropped_chunks={dropped_chunks}").map_err(|e| e.to_string())?;
        writeln!(self.writer, "# sync_errors={sync_errors}").map_err(|e| e.to_string())?;
        self.writer.flush().map_err(|e| e.to_string())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TelemetryReplayFrame {
    pub seq: u64,
    pub t_ms: f64,
    pub values: Vec<f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChannelStats {
    pub name: String,
    pub min: f64,
    pub max: f64,
    pub mean: f64,
    pub count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TelemetryReplayData {
    #[serde(default)]
    pub record_id: Option<String>,
    pub path: String,
    pub source: String,
    pub fingerprint: Option<String>,
    pub channels: Vec<String>,
    #[serde(default)]
    pub channel_meta: Vec<RecordedChannelMeta>,
    pub frames: Vec<TelemetryReplayFrame>,
    pub duration_ms: f64,
    pub dropped_frames: u64,
    #[serde(default)]
    pub dropped_chunks: Option<u64>,
    #[serde(default)]
    pub sync_errors: Option<u64>,
    pub stats: Vec<ChannelStats>,
}

pub fn load_telemetry_csv(path: &Path) -> Result<TelemetryReplayData, String> {
    let file = File::open(path).map_err(|e| format!("Failed to open CSV '{}': {e}", path.display()))?;
    let reader = BufReader::new(file);
    let mut record_id: Option<String> = None;
    let mut source = "unknown".to_string();
    let mut fingerprint: Option<String> = None;
    let mut channels: Vec<String> = Vec::new();
    let mut channel_meta: Vec<RecordedChannelMeta> = Vec::new();
    let mut dropped_chunks: Option<u64> = None;
    let mut sync_errors: Option<u64> = None;
    let mut header_seen = false;
    let mut frames: Vec<TelemetryReplayFrame> = Vec::new();

    for line_res in reader.lines() {
        let line = line_res.map_err(|e| e.to_string())?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(meta) = trimmed.strip_prefix('#') {
            let meta = meta.trim();
            if let Some(rid) = meta.strip_prefix("record_id=") {
                let rid = rid.trim();
                if !rid.is_empty() {
                    record_id = Some(rid.to_string());
                }
            } else if let Some(s) = meta.strip_prefix("source=") {
                source = s.trim().to_string();
            } else if let Some(fp) = meta.strip_prefix("fingerprint=") {
                if fp.trim() != "none" {
                    fingerprint = Some(fp.trim().to_string());
                }
            } else if let Some(raw_meta) = meta.strip_prefix("channels_meta=") {
                if let Ok(parsed) = serde_json::from_str::<Vec<RecordedChannelMeta>>(raw_meta.trim()) {
                    channel_meta = parsed;
                }
            } else if let Some(raw_dc) = meta.strip_prefix("dropped_chunks=") {
                dropped_chunks = raw_dc.trim().parse::<u64>().ok();
            } else if let Some(raw_se) = meta.strip_prefix("sync_errors=") {
                sync_errors = raw_se.trim().parse::<u64>().ok();
            }
            continue;
        }
        if !header_seen {
            let cols: Vec<&str> = trimmed.split(',').collect();
            if cols.len() >= 4 {
                channels = cols[4..].iter().map(|s| s.trim().to_string()).collect();
            }
            header_seen = true;
            continue;
        }
        let cols: Vec<&str> = trimmed.split(',').collect();
        if cols.len() < 4 {
            continue;
        }
        let seq = cols[0].parse::<u64>().unwrap_or(frames.len() as u64);
        let t_ms = cols[1].parse::<f64>().unwrap_or(0.0);
        let mut values = Vec::with_capacity(cols.len().saturating_sub(4));
        for raw in &cols[4..] {
            values.push(raw.trim().parse::<f32>().unwrap_or(f32::NAN));
        }
        frames.push(TelemetryReplayFrame { seq, t_ms, values });
    }

    let duration_ms = match (frames.first(), frames.last()) {
        (Some(first), Some(last)) => (last.t_ms - first.t_ms).max(0.0),
        _ => 0.0,
    };

    let mut dropped_frames = 0u64;
    for pair in frames.windows(2) {
        if pair[1].seq > pair[0].seq.saturating_add(1) {
            dropped_frames = dropped_frames.saturating_add(pair[1].seq - pair[0].seq - 1);
        }
    }

    let ch_count = channels
        .len()
        .max(frames.first().map(|f| f.values.len()).unwrap_or(0));
    if channels.len() < ch_count {
        for i in channels.len()..ch_count {
            channels.push(format!("CH{i}"));
        }
    }
    if channel_meta.len() < channels.len() {
        for name in channels.iter().skip(channel_meta.len()) {
            channel_meta.push(RecordedChannelMeta {
                name: name.clone(),
                qualified_name: name.clone(),
                unit: String::new(),
                type_name: None,
            });
        }
    }

    let mut stats = Vec::with_capacity(ch_count);
    for (i, name) in channels.iter().enumerate() {
        let mut min = f64::INFINITY;
        let mut max = f64::NEG_INFINITY;
        let mut sum = 0.0_f64;
        let mut count = 0usize;
        for f in &frames {
            if let Some(&v) = f.values.get(i) {
                if v.is_finite() {
                    let vf = v as f64;
                    if vf < min {
                        min = vf;
                    }
                    if vf > max {
                        max = vf;
                    }
                    sum += vf;
                    count += 1;
                }
            }
        }
        stats.push(ChannelStats {
            name: name.clone(),
            min: if count > 0 { min } else { 0.0 },
            max: if count > 0 { max } else { 0.0 },
            mean: if count > 0 { sum / count as f64 } else { 0.0 },
            count,
        });
    }

    Ok(TelemetryReplayData {
        record_id,
        path: path.to_string_lossy().into_owned(),
        source,
        fingerprint,
        channels,
        channel_meta,
        frames,
        duration_ms,
        dropped_frames,
        dropped_chunks,
        sync_errors,
        stats,
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BlackboxTriggerConfig {
    pub channel_index: usize,
    /// "rising" or "falling"
    pub slope: String,
    pub threshold: f32,
    #[serde(default = "default_pre")]
    pub pre_samples: usize,
    #[serde(default = "default_post")]
    pub post_samples: usize,
}

fn default_pre() -> usize {
    200
}
fn default_post() -> usize {
    200
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BlackboxStatus {
    pub armed: bool,
    pub triggered: bool,
    pub last_dump_path: Option<String>,
    pub captured_frames: usize,
}

pub struct BlackboxRecorder {
    cfg: Option<BlackboxTriggerConfig>,
    armed: bool,
    capturing_post: bool,
    post_remaining: usize,
    prev_val: Option<f32>,
    ring: VecDeque<(u64, f64, Vec<f32>)>,
    last_dump_path: Option<String>,
}

impl Default for BlackboxRecorder {
    fn default() -> Self {
        Self {
            cfg: None,
            armed: false,
            capturing_post: false,
            post_remaining: 0,
            prev_val: None,
            ring: VecDeque::new(),
            last_dump_path: None,
        }
    }
}

impl BlackboxRecorder {
    pub fn arm(&mut self, cfg: BlackboxTriggerConfig) {
        self.ring.clear();
        self.prev_val = None;
        self.capturing_post = false;
        self.post_remaining = cfg.post_samples.clamp(10, 5000);
        self.cfg = Some(cfg);
        self.armed = true;
    }

    pub fn disarm(&mut self) {
        self.armed = false;
        self.capturing_post = false;
    }

    pub fn status(&self) -> BlackboxStatus {
        BlackboxStatus {
            armed: self.armed,
            triggered: self.last_dump_path.is_some() && !self.armed,
            last_dump_path: self.last_dump_path.clone(),
            captured_frames: self.ring.len(),
        }
    }

    /// Push one frame. Returns `Some(dump_path)` if post-trigger capture completed and was written.
    pub fn push_frame(
        &mut self,
        seq: u64,
        t_ms: f64,
        values: &[f32],
        channel_names: &[String],
        out_dir: &Path,
    ) -> Option<String> {
        let cfg = self.cfg.as_ref()?;
        if !self.armed && !self.capturing_post {
            return None;
        }
        let max_len = cfg.pre_samples.clamp(10, 5000) + cfg.post_samples.clamp(10, 5000);
        self.ring.push_back((seq, t_ms, values.to_vec()));
        while self.ring.len() > max_len {
            self.ring.pop_front();
        }

        if self.capturing_post {
            self.post_remaining = self.post_remaining.saturating_sub(1);
            if self.post_remaining == 0 {
                self.capturing_post = false;
                self.armed = false;
                return self.dump_now(channel_names, out_dir).ok();
            }
            return None;
        }

        let cur = *values.get(cfg.channel_index)?;
        if let Some(prev) = self.prev_val {
            let fired = if cfg.slope.eq_ignore_ascii_case("falling") {
                prev >= cfg.threshold && cur < cfg.threshold
            } else {
                prev <= cfg.threshold && cur > cfg.threshold
            };
            if fired {
                self.capturing_post = true;
                self.post_remaining = cfg.post_samples.clamp(10, 5000);
            }
        }
        self.prev_val = Some(cur);
        None
    }

    pub fn dump_now(&mut self, channel_names: &[String], out_dir: &Path) -> Result<String, String> {
        fs::create_dir_all(out_dir).map_err(|e| e.to_string())?;
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let path = out_dir.join(format!("blackbox_{ts}.csv"));
        let mut rec = TelemetryCsvRecorder::create(&path, "blackbox", None, channel_names)?;
        for (seq, t_ms, vals) in &self.ring {
            rec.write_frame(*seq, *t_ms, "blackbox", "valid", vals)?;
        }
        rec.flush()?;
        let p = path.to_string_lossy().into_owned();
        self.last_dump_path = Some(p.clone());
        Ok(p)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn csv_record_and_replay_round_trip() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("motor.csv");
        let names = vec!["target_rpm".to_string(), "actual_rpm".to_string()];
        let mut rec = TelemetryCsvRecorder::create(&path, "demo", Some(0xABCD_1234), &names).unwrap();
        rec.write_frame(0, 0.0, "demo", "valid", &[0.0, 0.0]).unwrap();
        rec.write_frame(1, 10.0, "demo", "valid", &[1000.0, 1120.0]).unwrap();
        rec.write_frame(2, 20.0, "demo", "valid", &[1000.0, 1005.0]).unwrap();
        rec.flush().unwrap();

        let replay = load_telemetry_csv(&path).unwrap();
        assert_eq!(replay.source, "demo");
        assert_eq!(replay.fingerprint.as_deref(), Some("0xABCD1234"));
        assert_eq!(replay.channels, names);
        assert_eq!(replay.frames.len(), 3);
        assert_eq!(replay.stats[1].max, 1120.0);
        assert_eq!(replay.duration_ms, 20.0);
    }

    #[test]
    fn blackbox_triggers_and_dumps() {
        let dir = tempdir().unwrap();
        let names = vec!["current_a".to_string()];
        let mut bb = BlackboxRecorder::default();
        bb.arm(BlackboxTriggerConfig {
            channel_index: 0,
            slope: "rising".into(),
            threshold: 10.0,
            pre_samples: 10,
            post_samples: 10,
        });
        let mut dumped = None;
        for i in 0..30 {
            let v = if i < 12 { 5.0 } else { 15.0 };
            if let Some(p) = bb.push_frame(i, i as f64 * 10.0, &[v], &names, dir.path()) {
                dumped = Some(p);
                break;
            }
        }
        let path = dumped.expect("blackbox should trigger and dump");
        let replay = load_telemetry_csv(Path::new(&path)).unwrap();
        assert!(replay.frames.len() >= 11);
    }
}
