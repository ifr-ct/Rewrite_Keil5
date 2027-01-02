use crate::recorder::{TelemetryReplayData, TelemetryReplayFrame};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MeasureRequest {
    #[serde(default)]
    pub channels: Option<Vec<String>>,
    #[serde(default)]
    pub t_start_ms: Option<f64>,
    #[serde(default)]
    pub t_end_ms: Option<f64>,
    #[serde(default)]
    pub reference_channel: Option<String>,
    #[serde(default)]
    pub baseline_value: Option<f64>,
    #[serde(default)]
    pub target_value: Option<f64>,
    #[serde(default)]
    pub sample_limit: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IntervalUsed {
    pub t_start_ms: f64,
    pub t_end_ms: f64,
    pub duration_ms: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SamplingQualityReport {
    pub frame_count: usize,
    pub duration_ms: f64,
    pub effective_hz: f64,
    pub median_dt_ms: f64,
    pub max_dt_ms: f64,
    pub seq_gap_count: usize,
    pub missing_frames: u64,
    pub time_gap_count: usize,
    pub dropped_chunks: u64,
    pub sync_errors: u64,
    pub has_gaps: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MeasurementLimitation {
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum StepResponseAnalysis {
    Valid {
        baseline_value: f64,
        target_value: f64,
        step_at_ms: f64,
        peak_value: f64,
        peak_at_ms: f64,
        overshoot_abs: f64,
        overshoot_pct: f64,
        undershoot_pct: f64,
        rise_time_10_90_ms: Option<f64>,
        settling_time_2pct_ms: Option<f64>,
        steady_state_mean: f64,
        steady_state_error: f64,
        peak_interval_has_gaps: bool,
    },
    Unavailable {
        reason_code: String,
        reason: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SamplePointPreview {
    pub seq: u64,
    pub t_ms: f64,
    pub value: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChannelMeasurement {
    pub name: String,
    pub unit: String,
    pub count: usize,
    pub min: f64,
    pub min_at_ms: f64,
    pub max: f64,
    pub peak_value: f64,
    pub peak_at_ms: f64,
    pub mean: f64,
    pub stddev: f64,
    pub rms: f64,
    pub p2p: f64,
    pub initial_value: f64,
    pub final_value: f64,
    pub step_response: StepResponseAnalysis,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub samples_preview: Vec<SamplePointPreview>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScopeMeasureReport {
    pub record_id: Option<String>,
    pub path: String,
    pub source: String,
    pub fingerprint: Option<String>,
    pub interval_used: IntervalUsed,
    pub quality: SamplingQualityReport,
    pub channels: Vec<ChannelMeasurement>,
    pub limitations: Vec<MeasurementLimitation>,
}

#[derive(Clone)]
enum ResolvedStepRef {
    Ready {
        baseline_value: Option<f64>,
        target_value: f64,
        step_at_ms: f64,
        step_idx: usize,
        ref_channel_idx: Option<usize>,
    },
    Unavailable {
        reason_code: String,
        reason: String,
    },
}

fn median(values: &mut [f64]) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    values.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let mid = values.len() / 2;
    if values.len() % 2 == 0 {
        (values[mid - 1] + values[mid]) * 0.5
    } else {
        values[mid]
    }
}

fn tail_mean(points: &[(usize, u64, f64, f64)], max_frac_div: usize) -> f64 {
    if points.is_empty() {
        return 0.0;
    }
    let tail_n = (points.len() / max_frac_div).clamp(1, 50).min(points.len());
    let start = points.len() - tail_n;
    points[start..].iter().map(|p| p.3).sum::<f64>() / tail_n as f64
}

fn build_preview(
    points: &[(usize, u64, f64, f64)],
    min_pos: usize,
    max_pos: usize,
    limit: usize,
) -> Vec<SamplePointPreview> {
    if limit == 0 || points.is_empty() {
        return Vec::new();
    }
    let cap = limit.min(200);
    if points.len() <= cap {
        return points
            .iter()
            .map(|&(_, seq, t_ms, value)| SamplePointPreview { seq, t_ms, value })
            .collect();
    }
    let mut picked: Vec<usize> = Vec::with_capacity(cap);
    picked.push(0);
    picked.push(points.len() - 1);
    picked.push(min_pos);
    picked.push(max_pos);
    let step = (points.len() - 1) as f64 / (cap.saturating_sub(1).max(1)) as f64;
    for i in 0..cap {
        let idx = (i as f64 * step).round() as usize;
        picked.push(idx.min(points.len() - 1));
    }
    picked.sort_unstable();
    picked.dedup();
    if picked.len() > cap {
        // Keep must-have anchor indices (first, last, min, max) while trimming evenly.
        let anchors = [0usize, points.len() - 1, min_pos, max_pos];
        let mut trimmed: Vec<usize> = anchors.to_vec();
        trimmed.sort_unstable();
        trimmed.dedup();
        for idx in picked {
            if trimmed.len() >= cap {
                break;
            }
            if !trimmed.contains(&idx) {
                trimmed.push(idx);
            }
        }
        trimmed.sort_unstable();
        picked = trimmed;
    }
    picked
        .into_iter()
        .map(|i| {
            let &(_, seq, t_ms, value) = &points[i];
            SamplePointPreview { seq, t_ms, value }
        })
        .collect()
}

pub fn measure_replay(
    replay: &TelemetryReplayData,
    req: &MeasureRequest,
) -> Result<ScopeMeasureReport, String> {
    let t_start = req.t_start_ms.unwrap_or(f64::NEG_INFINITY);
    let t_end = req.t_end_ms.unwrap_or(f64::INFINITY);
    if t_start > t_end {
        return Err("Invalid interval: t_start_ms must be <= t_end_ms.".to_string());
    }

    let window: Vec<&TelemetryReplayFrame> = replay
        .frames
        .iter()
        .filter(|f| f.t_ms >= t_start && f.t_ms <= t_end)
        .collect();
    if window.is_empty() {
        return Err("No frames found in the requested time interval.".to_string());
    }

    let selected_indices: Vec<usize> = match &req.channels {
        Some(names) if !names.is_empty() => {
            let mut idxs = Vec::with_capacity(names.len());
            for name in names {
                let pos = replay
                    .channels
                    .iter()
                    .position(|c| c == name)
                    .ok_or_else(|| format!("Channel '{name}' not found in recording."))?;
                if !idxs.contains(&pos) {
                    idxs.push(pos);
                }
            }
            idxs
        }
        _ => (0..replay.channels.len()).collect(),
    };

    let ref_idx = match req
        .reference_channel
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(ref_name) => Some(
            replay
                .channels
                .iter()
                .position(|c| c == ref_name)
                .ok_or_else(|| format!("Reference channel '{ref_name}' not found in recording."))?,
        ),
        None => None,
    };

    let first_t = window.first().unwrap().t_ms;
    let last_t = window.last().unwrap().t_ms;
    let duration_ms = (last_t - first_t).max(0.0);
    let frame_count = window.len();
    let effective_hz = if duration_ms > 0.0 && frame_count > 1 {
        (frame_count - 1) as f64 * 1000.0 / duration_ms
    } else {
        0.0
    };

    let mut dts: Vec<f64> = window
        .windows(2)
        .map(|w| w[1].t_ms - w[0].t_ms)
        .filter(|dt| *dt > 0.0 && dt.is_finite())
        .collect();
    let max_dt_ms = dts.iter().copied().fold(0.0_f64, f64::max);
    let median_dt_ms = median(&mut dts);

    let mut seq_gap_count = 0usize;
    let mut missing_frames = 0u64;
    let mut time_gap_count = 0usize;
    for pair in window.windows(2) {
        if pair[1].seq > pair[0].seq.saturating_add(1) {
            seq_gap_count += 1;
            missing_frames = missing_frames.saturating_add(pair[1].seq - pair[0].seq - 1);
        }
        let dt = pair[1].t_ms - pair[0].t_ms;
        if frame_count >= 4 && median_dt_ms > 0.05 && dt > 3.0 * median_dt_ms {
            time_gap_count += 1;
        }
    }

    let dropped_chunks = replay.dropped_chunks.unwrap_or(0);
    let sync_errors = replay.sync_errors.unwrap_or(0);
    let has_gaps = seq_gap_count > 0 || time_gap_count > 0 || dropped_chunks > 0 || sync_errors > 0;

    let mut limitations: Vec<MeasurementLimitation> = Vec::new();
    if replay.dropped_chunks.is_none() && seq_gap_count == 0 && replay.source == "unknown" {
        limitations.push(MeasurementLimitation {
            code: "unknown_drop_count".to_string(),
            message: "Recording does not include dropped_chunks metadata; drop count cannot be verified as zero.".to_string(),
        });
    }
    if has_gaps {
        limitations.push(MeasurementLimitation {
            code: "window_sampling_gap".to_string(),
            message: format!(
                "Sampling gaps detected in window (seq_gaps={seq_gap_count}, missing_frames={missing_frames}, time_gaps={time_gap_count}, dropped_chunks={dropped_chunks}, sync_errors={sync_errors})."
            ),
        });
    }

    let step_ref = match (req.baseline_value, req.target_value, ref_idx) {
        (Some(r0), Some(r1), maybe_ri) => {
            if (r1 - r0).abs() <= 1e-9 {
                let msg = format!(
                    "Provided baseline ({r0:.4}) and target ({r1:.4}) are equal; step overshoot is undefined."
                );
                limitations.push(MeasurementLimitation {
                    code: "no_step_detected".to_string(),
                    message: msg.clone(),
                });
                ResolvedStepRef::Unavailable {
                    reason_code: "no_step_detected".to_string(),
                    reason: msg,
                }
            } else {
                let mut step_idx = 0usize;
                let mut step_at_ms = first_t;
                if let Some(ri) = maybe_ri {
                    let delta = r1 - r0;
                    for (wi, f) in window.iter().enumerate() {
                        if let Some(&raw) = f.values.get(ri) {
                            if raw.is_finite() && (raw as f64 - r0) / delta >= 0.5 {
                                step_idx = wi;
                                step_at_ms = f.t_ms;
                                break;
                            }
                        }
                    }
                }
                ResolvedStepRef::Ready {
                    baseline_value: Some(r0),
                    target_value: r1,
                    step_at_ms,
                    step_idx,
                    ref_channel_idx: maybe_ri,
                }
            }
        }
        (maybe_r0, maybe_r1, Some(ri)) => {
            let ref_pts: Vec<(usize, f64, f64)> = window
                .iter()
                .enumerate()
                .filter_map(|(wi, f)| {
                    let v = *f.values.get(ri)?;
                    if v.is_finite() {
                        Some((wi, f.t_ms, v as f64))
                    } else {
                        None
                    }
                })
                .collect();
            if ref_pts.len() < 2 {
                let ref_name = &replay.channels[ri];
                let msg = format!("Reference channel '{ref_name}' has insufficient finite samples.");
                limitations.push(MeasurementLimitation {
                    code: "missing_step_reference".to_string(),
                    message: msg.clone(),
                });
                ResolvedStepRef::Unavailable {
                    reason_code: "missing_step_reference".to_string(),
                    reason: msg,
                }
            } else {
                let r_min = ref_pts.iter().map(|p| p.2).fold(f64::INFINITY, f64::min);
                let r_max = ref_pts.iter().map(|p| p.2).fold(f64::NEG_INFINITY, f64::max);
                let tol = (r_max - r_min).max(1e-6) * 0.05;
                let r0 = maybe_r0.unwrap_or_else(|| {
                    let v0 = ref_pts[0].2;
                    let mut sum = 0.0;
                    let mut n = 0usize;
                    for p in &ref_pts {
                        if (p.2 - v0).abs() <= tol {
                            sum += p.2;
                            n += 1;
                        } else {
                            break;
                        }
                    }
                    if n > 0 { sum / n as f64 } else { v0 }
                });
                let r1 = maybe_r1.unwrap_or_else(|| {
                    let tail_n = (ref_pts.len() / 5).clamp(1, 50).min(ref_pts.len());
                    let start = ref_pts.len() - tail_n;
                    ref_pts[start..].iter().map(|p| p.2).sum::<f64>() / tail_n as f64
                });
                let delta = r1 - r0;
                if delta.abs() <= 1e-6 {
                    let ref_name = &replay.channels[ri];
                    let msg = format!(
                        "Reference channel '{ref_name}' did not exhibit a step transition in [{first_t:.3}, {last_t:.3}] ms (baseline={r0:.4}, final={r1:.4})."
                    );
                    limitations.push(MeasurementLimitation {
                        code: "no_step_detected".to_string(),
                        message: msg.clone(),
                    });
                    ResolvedStepRef::Unavailable {
                        reason_code: "no_step_detected".to_string(),
                        reason: msg,
                    }
                } else {
                    let (step_idx, step_at_ms) = ref_pts
                        .iter()
                        .find(|p| (p.2 - r0) / delta >= 0.5)
                        .map(|p| (p.0, p.1))
                        .unwrap_or((ref_pts[0].0, ref_pts[0].1));
                    ResolvedStepRef::Ready {
                        baseline_value: Some(r0),
                        target_value: r1,
                        step_at_ms,
                        step_idx,
                        ref_channel_idx: Some(ri),
                    }
                }
            }
        }
        (None, Some(r1), None) => ResolvedStepRef::Ready {
            baseline_value: None,
            target_value: r1,
            step_at_ms: first_t,
            step_idx: 0,
            ref_channel_idx: None,
        },
        (_, None, None) => {
            let msg = "No reference_channel or target_value provided; step overshoot cannot be computed without a step reference.".to_string();
            limitations.push(MeasurementLimitation {
                code: "missing_step_reference".to_string(),
                message: msg.clone(),
            });
            ResolvedStepRef::Unavailable {
                reason_code: "missing_step_reference".to_string(),
                reason: msg,
            }
        }
    };

    let sample_limit = req.sample_limit.min(200);
    let mut channels_out = Vec::with_capacity(selected_indices.len());
    let mut peak_gap_noted = false;

    for ch_idx in selected_indices {
        let name = replay.channels[ch_idx].clone();
        let unit = replay
            .channel_meta
            .get(ch_idx)
            .map(|m| m.unit.clone())
            .unwrap_or_default();

        // Tuple: (window_idx, seq, t_ms, value)
        let points: Vec<(usize, u64, f64, f64)> = window
            .iter()
            .enumerate()
            .filter_map(|(wi, f)| {
                let v = *f.values.get(ch_idx)?;
                if v.is_finite() {
                    Some((wi, f.seq, f.t_ms, v as f64))
                } else {
                    None
                }
            })
            .collect();

        if points.is_empty() {
            channels_out.push(ChannelMeasurement {
                name,
                unit,
                count: 0,
                min: 0.0,
                min_at_ms: first_t,
                max: 0.0,
                peak_value: 0.0,
                peak_at_ms: first_t,
                mean: 0.0,
                stddev: 0.0,
                rms: 0.0,
                p2p: 0.0,
                initial_value: 0.0,
                final_value: 0.0,
                step_response: StepResponseAnalysis::Unavailable {
                    reason_code: "no_finite_samples".to_string(),
                    reason: "Channel contains no finite samples in this interval.".to_string(),
                },
                samples_preview: Vec::new(),
            });
            continue;
        }

        let mut min = f64::INFINITY;
        let mut min_at_ms = points[0].2;
        let mut min_pos = 0usize;
        let mut max = f64::NEG_INFINITY;
        let mut max_at_ms = points[0].2;
        let mut max_pos = 0usize;
        let mut sum = 0.0;
        let mut sum_sq = 0.0;
        for (pos, &(_, _, t_ms, v)) in points.iter().enumerate() {
            if v < min {
                min = v;
                min_at_ms = t_ms;
                min_pos = pos;
            }
            if v > max {
                max = v;
                max_at_ms = t_ms;
                max_pos = pos;
            }
            sum += v;
            sum_sq += v * v;
        }
        let n = points.len() as f64;
        let mean = sum / n;
        let variance = points
            .iter()
            .map(|p| {
                let d = p.3 - mean;
                d * d
            })
            .sum::<f64>()
            / n;
        let stddev = variance.sqrt();
        let rms = (sum_sq / n).sqrt();
        let p2p = max - min;
        let initial_value = points[0].3;
        let final_value = tail_mean(&points, 10);

        let step_response = match &step_ref {
            ResolvedStepRef::Unavailable {
                reason_code,
                reason,
            } => StepResponseAnalysis::Unavailable {
                reason_code: reason_code.clone(),
                reason: reason.clone(),
            },
            ResolvedStepRef::Ready {
                baseline_value,
                target_value,
                step_at_ms,
                step_idx,
                ref_channel_idx,
            } => {
                if *ref_channel_idx == Some(ch_idx) {
                    StepResponseAnalysis::Unavailable {
                        reason_code: "is_reference_channel".to_string(),
                        reason: "Channel is the step reference input.".to_string(),
                    }
                } else {
                    let r0 = baseline_value.unwrap_or(initial_value);
                    let r1 = *target_value;
                    let delta = r1 - r0;
                    if delta.abs() <= 1e-9 {
                        StepResponseAnalysis::Unavailable {
                            reason_code: "no_step_detected".to_string(),
                            reason: "Step amplitude is zero for this channel.".to_string(),
                        }
                    } else {
                        let post: Vec<(usize, u64, f64, f64)> = points
                            .iter()
                            .copied()
                            .filter(|p| p.2 >= *step_at_ms)
                            .collect();
                        if post.is_empty() {
                            StepResponseAnalysis::Unavailable {
                                reason_code: "no_post_step_samples".to_string(),
                                reason: "No samples recorded after the step transition.".to_string(),
                            }
                        } else {
                            let is_pos = delta > 0.0;
                            let mut peak_pos = 0usize;
                            let mut peak_val = post[0].3;
                            let mut peak_at = post[0].2;
                            let mut min_post = post[0].3;
                            let mut max_post = post[0].3;
                            for (pi, &(_, _, t_ms, v)) in post.iter().enumerate() {
                                if v < min_post {
                                    min_post = v;
                                }
                                if v > max_post {
                                    max_post = v;
                                }
                                if (is_pos && v > peak_val) || (!is_pos && v < peak_val) {
                                    peak_val = v;
                                    peak_at = t_ms;
                                    peak_pos = pi;
                                }
                            }
                            let overshoot_abs = if is_pos {
                                (peak_val - r1).max(0.0)
                            } else {
                                (r1 - peak_val).max(0.0)
                            };
                            let overshoot_pct = (overshoot_abs / delta.abs()) * 100.0;
                            let undershoot_abs = if is_pos {
                                (r0 - min_post).max(0.0)
                            } else {
                                (max_post - r0).max(0.0)
                            };
                            let undershoot_pct = (undershoot_abs / delta.abs()) * 100.0;

                            let t10 = post
                                .iter()
                                .find(|p| (p.3 - r0) / delta >= 0.1)
                                .map(|p| p.2);
                            let t90 = post
                                .iter()
                                .find(|p| (p.3 - r0) / delta >= 0.9)
                                .map(|p| p.2);
                            let rise_time_10_90_ms = match (t10, t90) {
                                (Some(a), Some(b)) if b >= a => Some(b - a),
                                _ => None,
                            };

                            let band = 0.02 * delta.abs();
                            let last_out = post
                                .iter()
                                .rposition(|p| (p.3 - r1).abs() > band);
                            let settling_time_2pct_ms = match last_out {
                                None => Some(0.0),
                                Some(idx) if idx + 1 < post.len() => {
                                    Some((post[idx + 1].2 - *step_at_ms).max(0.0))
                                }
                                Some(_) => None,
                            };

                            let steady_state_mean = tail_mean(&post, 5);
                            let steady_state_error = r1 - steady_state_mean;

                            let peak_wi = post[peak_pos].0;
                            let pad = (post.len() / 5).clamp(2, 50);
                            let peak_check_end_wi = (peak_wi + pad).min(window.len() - 1);
                            let mut peak_interval_has_gaps =
                                dropped_chunks > 0 || sync_errors > 0;
                            if !peak_interval_has_gaps && *step_idx < peak_check_end_wi {
                                let slice = &window[*step_idx..=peak_check_end_wi];
                                for pair in slice.windows(2) {
                                    if pair[1].seq > pair[0].seq.saturating_add(1) {
                                        peak_interval_has_gaps = true;
                                        break;
                                    }
                                    let dt = pair[1].t_ms - pair[0].t_ms;
                                    if frame_count >= 4
                                        && median_dt_ms > 0.05
                                        && dt > 3.0 * median_dt_ms
                                    {
                                        peak_interval_has_gaps = true;
                                        break;
                                    }
                                }
                                if !peak_interval_has_gaps {
                                    peak_interval_has_gaps = slice.iter().any(|f| {
                                        f.values.get(ch_idx).is_none_or(|v| !v.is_finite())
                                    });
                                }
                            }
                            if peak_interval_has_gaps && !peak_gap_noted {
                                peak_gap_noted = true;
                                limitations.push(MeasurementLimitation {
                                    code: "peak_interval_sampling_gap".to_string(),
                                    message: format!(
                                        "Sampling gaps occurred during the peak interval of '{name}' around {peak_at:.3} ms; true peak and overshoot may be higher than measured."
                                    ),
                                });
                            }

                            StepResponseAnalysis::Valid {
                                baseline_value: r0,
                                target_value: r1,
                                step_at_ms: *step_at_ms,
                                peak_value: peak_val,
                                peak_at_ms: peak_at,
                                overshoot_abs,
                                overshoot_pct,
                                undershoot_pct,
                                rise_time_10_90_ms,
                                settling_time_2pct_ms,
                                steady_state_mean,
                                steady_state_error,
                                peak_interval_has_gaps,
                            }
                        }
                    }
                }
            }
        };

        channels_out.push(ChannelMeasurement {
            name,
            unit,
            count: points.len(),
            min,
            min_at_ms,
            max,
            peak_value: max,
            peak_at_ms: max_at_ms,
            mean,
            stddev,
            rms,
            p2p,
            initial_value,
            final_value,
            step_response,
            samples_preview: build_preview(&points, min_pos, max_pos, sample_limit),
        });
    }

    Ok(ScopeMeasureReport {
        record_id: replay.record_id.clone(),
        path: replay.path.clone(),
        source: replay.source.clone(),
        fingerprint: replay.fingerprint.clone(),
        interval_used: IntervalUsed {
            t_start_ms: first_t,
            t_end_ms: last_t,
            duration_ms,
        },
        quality: SamplingQualityReport {
            frame_count,
            duration_ms,
            effective_hz,
            median_dt_ms,
            max_dt_ms,
            seq_gap_count,
            missing_frames,
            time_gap_count,
            dropped_chunks,
            sync_errors,
            has_gaps,
        },
        channels: channels_out,
        limitations,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recorder::{load_telemetry_csv, RecordedChannelMeta, TelemetryCsvRecorder};
    use tempfile::tempdir;

    fn make_motor_step_replay(skip_peak_seq: bool) -> TelemetryReplayData {
        let dir = tempdir().unwrap();
        let path = dir.path().join("step.csv");
        let meta = vec![
            RecordedChannelMeta {
                name: "target_rpm".into(),
                qualified_name: "motor.target_rpm".into(),
                unit: "rpm".into(),
                type_name: Some("f32".into()),
            },
            RecordedChannelMeta {
                name: "actual_rpm".into(),
                qualified_name: "motor.actual_rpm".into(),
                unit: "rpm".into(),
                type_name: Some("f32".into()),
            },
        ];
        let mut rec = TelemetryCsvRecorder::create_with_meta(
            &path,
            Some("rec_step_01"),
            "udp",
            Some(0x14BA_1032),
            &meta,
        )
        .unwrap();

        for i in 0..40u64 {
            if skip_peak_seq && (i == 13 || i == 14) {
                continue;
            }
            let t_ms = i as f64 * 10.0;
            let target = if i < 5 { 0.0f32 } else { 1000.0f32 };
            let actual = match i {
                0..=4 => 0.0,
                5 => 120.0,
                6..=9 => 400.0 + (i - 6) as f32 * 140.0,
                10 => 980.0,
                11 => 1060.0,
                12 => 1100.0,
                13 => 1120.0,
                14 => 1090.0,
                15 => 1040.0,
                16 => 1015.0,
                _ => 1000.0,
            };
            rec.write_frame(i, t_ms, "udp", "valid", &[target, actual])
                .unwrap();
        }
        rec.finish_with_counters(0, 0).unwrap();
        load_telemetry_csv(&path).unwrap()
    }

    #[test]
    fn step_response_positive_overshoot_matches_12_percent() {
        let replay = make_motor_step_replay(false);
        let report = measure_replay(
            &replay,
            &MeasureRequest {
                reference_channel: Some("target_rpm".into()),
                ..Default::default()
            },
        )
        .unwrap();

        assert_eq!(report.record_id.as_deref(), Some("rec_step_01"));
        assert_eq!(report.fingerprint.as_deref(), Some("0x14BA1032"));
        assert!(!report.quality.has_gaps);
        let actual = report
            .channels
            .iter()
            .find(|c| c.name == "actual_rpm")
            .unwrap();
        assert_eq!(actual.unit, "rpm");
        assert!((actual.max - 1120.0).abs() < 1e-4);
        match &actual.step_response {
            StepResponseAnalysis::Valid {
                baseline_value,
                target_value,
                peak_value,
                overshoot_pct,
                peak_interval_has_gaps,
                ..
            } => {
                assert!((baseline_value - 0.0).abs() < 1e-4);
                assert!((target_value - 1000.0).abs() < 1e-4);
                assert!((peak_value - 1120.0).abs() < 1e-4);
                assert!((overshoot_pct - 12.0).abs() < 1e-4);
                assert!(!peak_interval_has_gaps);
            }
            other => panic!("expected Valid step response, got {other:?}"),
        }
    }

    #[test]
    fn step_response_negative_overshoot_matches_12_percent() {
        let replay = TelemetryReplayData {
            record_id: Some("rec_neg".into()),
            path: "neg.csv".into(),
            source: "demo".into(),
            fingerprint: None,
            channels: vec!["target_rpm".into(), "actual_rpm".into()],
            channel_meta: vec![
                RecordedChannelMeta {
                    name: "target_rpm".into(),
                    qualified_name: "target_rpm".into(),
                    unit: "rpm".into(),
                    type_name: None,
                },
                RecordedChannelMeta {
                    name: "actual_rpm".into(),
                    qualified_name: "actual_rpm".into(),
                    unit: "rpm".into(),
                    type_name: None,
                },
            ],
            frames: (0..20u64)
                .map(|i| {
                    let target = if i < 4 { 1000.0f32 } else { 0.0f32 };
                    let actual = match i {
                        0..=3 => 1000.0,
                        4 => 500.0,
                        5 => 50.0,
                        6 => -120.0,
                        7 => -40.0,
                        _ => 0.0,
                    };
                    TelemetryReplayFrame {
                        seq: i,
                        t_ms: i as f64 * 10.0,
                        values: vec![target, actual],
                    }
                })
                .collect(),
            duration_ms: 190.0,
            dropped_frames: 0,
            dropped_chunks: Some(0),
            sync_errors: Some(0),
            stats: vec![],
        };
        let report = measure_replay(
            &replay,
            &MeasureRequest {
                reference_channel: Some("target_rpm".into()),
                ..Default::default()
            },
        )
        .unwrap();
        let actual = &report.channels[1];
        match &actual.step_response {
            StepResponseAnalysis::Valid {
                peak_value,
                overshoot_pct,
                ..
            } => {
                assert!((peak_value - (-120.0)).abs() < 1e-4);
                assert!((overshoot_pct - 12.0).abs() < 1e-4);
            }
            other => panic!("expected Valid step response, got {other:?}"),
        }
    }

    #[test]
    fn missing_reference_reports_limitation() {
        let replay = make_motor_step_replay(false);
        let report = measure_replay(&replay, &MeasureRequest::default()).unwrap();
        assert!(report
            .limitations
            .iter()
            .any(|l| l.code == "missing_step_reference"));
        let actual = &report.channels[1];
        assert!(matches!(
            actual.step_response,
            StepResponseAnalysis::Unavailable {
                ref reason_code, ..
            } if reason_code == "missing_step_reference"
        ));
    }

    #[test]
    fn peak_interval_gap_reports_limitation() {
        let replay = make_motor_step_replay(true);
        assert_eq!(replay.dropped_frames, 2);
        let report = measure_replay(
            &replay,
            &MeasureRequest {
                reference_channel: Some("target_rpm".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(report.quality.has_gaps);
        assert_eq!(report.quality.missing_frames, 2);
        assert!(report
            .limitations
            .iter()
            .any(|l| l.code == "peak_interval_sampling_gap"));
        match &report.channels[1].step_response {
            StepResponseAnalysis::Valid {
                peak_interval_has_gaps,
                ..
            } => assert!(peak_interval_has_gaps),
            other => panic!("expected Valid step response, got {other:?}"),
        }
    }
}
