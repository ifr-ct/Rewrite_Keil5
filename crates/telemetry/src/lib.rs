pub mod channels;
pub mod justfloat;
pub mod protocol;
pub mod recorder;
pub mod serial;

pub use channels::{ChannelBindStatus, ChannelTable, TelemetryChannel};
pub use justfloat::{encode_justfloat_frame, JustFloatDecoder, JUSTFLOAT_TAIL};
pub use protocol::{
    crc16_modbus, decode_config_frame, encode_config_frame, in_ram, AxonTypeId, ChannelSlot,
    AXON_CMD_CONFIG, AXON_HEADER, DEFAULT_MAX_CHANNELS, DEFAULT_RAM_RANGES,
};
pub use recorder::{
    load_telemetry_csv, BlackboxRecorder, BlackboxStatus, BlackboxTriggerConfig, ChannelStats,
    TelemetryCsvRecorder, TelemetryReplayData, TelemetryReplayFrame,
};
pub use serial::{list_ports, SerialPortInfo};

use mcu_symbols::SymbolIndex;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, mpsc, Mutex};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TelemetrySamplePoint {
    pub seq: u64,
    pub t_ms: f64,
    pub values: Vec<f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TelemetryWsEvent {
    Batch {
        source: String,
        samples: Vec<TelemetrySamplePoint>,
        dropped_chunks: u64,
        sync_errors: u64,
    },
    Status {
        status: TelemetryStatus,
    },
    BlackboxTriggered {
        path: String,
    },
    Disconnected {
        reason: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TelemetryStatus {
    pub connected: bool,
    pub source: String,
    pub mode: String,
    pub port: Option<String>,
    pub baud: u32,
    pub channel_count: usize,
    pub frames_received: u64,
    pub dropped_chunks: u64,
    pub sync_errors: u64,
    pub recording: bool,
    pub record_path: Option<String>,
    pub recorded_samples: u64,
    pub blackbox: BlackboxStatus,
    pub axon_fingerprint: Option<u32>,
    pub generation: u32,
}

struct ActiveSession {
    source: String,
    mode: String,
    port: Option<String>,
    baud: u32,
    stop_flag: Arc<AtomicBool>,
    serial_handle: Option<serial::SerialHandle>,
}

pub struct TelemetryManager {
    tx: broadcast::Sender<TelemetryWsEvent>,
    channels: Arc<Mutex<ChannelTable>>,
    cached_channel_names: Arc<std::sync::RwLock<Vec<String>>>,
    active: Arc<Mutex<Option<ActiveSession>>>,
    recorder: Arc<Mutex<Option<TelemetryCsvRecorder>>>,
    recording_active: Arc<AtomicBool>,
    blackbox: Arc<Mutex<BlackboxRecorder>>,
    blackbox_active: Arc<AtomicBool>,
    frames_received: Arc<AtomicU64>,
    dropped_chunks: Arc<AtomicU64>,
    sync_errors: Arc<AtomicU64>,
    generation: Arc<AtomicU32>,
    axon_fingerprint: Arc<Mutex<Option<u32>>>,
    blackbox_dir: PathBuf,
}

impl Default for TelemetryManager {
    fn default() -> Self {
        Self::new(PathBuf::from(".mcu-studio/blackbox"))
    }
}

impl TelemetryManager {
    pub fn new(blackbox_dir: PathBuf) -> Self {
        let (tx, _) = broadcast::channel(128);
        Self {
            tx,
            channels: Arc::new(Mutex::new(ChannelTable::default())),
            cached_channel_names: Arc::new(std::sync::RwLock::new(Vec::new())),
            active: Arc::new(Mutex::new(None)),
            recorder: Arc::new(Mutex::new(None)),
            recording_active: Arc::new(AtomicBool::new(false)),
            blackbox: Arc::new(Mutex::new(BlackboxRecorder::default())),
            blackbox_active: Arc::new(AtomicBool::new(false)),
            frames_received: Arc::new(AtomicU64::new(0)),
            dropped_chunks: Arc::new(AtomicU64::new(0)),
            sync_errors: Arc::new(AtomicU64::new(0)),
            generation: Arc::new(AtomicU32::new(1)),
            axon_fingerprint: Arc::new(Mutex::new(None)),
            blackbox_dir,
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<TelemetryWsEvent> {
        self.tx.subscribe()
    }

    pub fn generation(&self) -> u32 {
        self.generation.load(Ordering::Relaxed)
    }

    pub async fn status(&self) -> TelemetryStatus {
        let active = self.active.lock().await;
        let rec = self.recorder.lock().await;
        let bb = self.blackbox.lock().await;
        let ch = self.channels.lock().await;
        let fp = *self.axon_fingerprint.lock().await;
        TelemetryStatus {
            connected: active.is_some(),
            source: active
                .as_ref()
                .map(|a| a.source.clone())
                .unwrap_or_else(|| "none".to_string()),
            mode: active
                .as_ref()
                .map(|a| a.mode.clone())
                .unwrap_or_else(|| "passive".to_string()),
            port: active.as_ref().and_then(|a| a.port.clone()),
            baud: active.as_ref().map(|a| a.baud).unwrap_or(921_600),
            channel_count: ch.channels.len(),
            frames_received: self.frames_received.load(Ordering::Relaxed),
            dropped_chunks: self.dropped_chunks.load(Ordering::Relaxed),
            sync_errors: self.sync_errors.load(Ordering::Relaxed),
            recording: rec.is_some(),
            record_path: rec
                .as_ref()
                .map(|r| r.path().to_string_lossy().into_owned()),
            recorded_samples: rec.as_ref().map(|r| r.sample_count).unwrap_or(0),
            blackbox: bb.status(),
            axon_fingerprint: fp,
            generation: self.generation.load(Ordering::Relaxed),
        }
    }

    pub async fn set_channels(&self, channels: Vec<TelemetryChannel>) -> Vec<TelemetryChannel> {
        let mut table = self.channels.lock().await;
        table.set_channels(channels);
        if let Ok(mut names) = self.cached_channel_names.write() {
            *names = table.channels.iter().map(|c| c.name.clone()).collect();
        }
        self.generation.fetch_add(1, Ordering::Relaxed);
        table.channels.clone()
    }

    pub async fn get_channels(&self) -> Vec<TelemetryChannel> {
        self.channels.lock().await.channels.clone()
    }

    pub async fn rebind_channels(&self, idx: &SymbolIndex) -> Vec<TelemetryChannel> {
        *self.axon_fingerprint.lock().await = idx.artifact.axon_fingerprint;
        let mut table = self.channels.lock().await;
        let out = table.rebind_with_index(idx);
        if let Ok(mut names) = self.cached_channel_names.write() {
            *names = out.iter().map(|c| c.name.clone()).collect();
        }
        out
    }

    pub async fn connect(
        &self,
        source: String,
        port: Option<String>,
        baud: u32,
        mode: String,
        channel_count: usize,
        demo_hz: u32,
    ) -> Result<TelemetryStatus, String> {
        // Single-owner guarantee: close any prior session first.
        self.disconnect().await;

        let channel_count = channel_count.clamp(1, 255);
        let mut decoder = JustFloatDecoder::new(channel_count)?;
        let (rx_tx, mut rx_rx) = mpsc::channel::<Vec<u8>>(256);
        let stop_flag = Arc::new(AtomicBool::new(false));
        let disconnected_flag = Arc::new(AtomicBool::new(false));

        self.frames_received.store(0, Ordering::Relaxed);
        self.dropped_chunks.store(0, Ordering::Relaxed);
        self.sync_errors.store(0, Ordering::Relaxed);
        self.generation.fetch_add(1, Ordering::Relaxed);

        let serial_handle = if source == "demo" {
            serial::spawn_demo_stream(demo_hz.clamp(10, 500), rx_tx, stop_flag.clone());
            None
        } else {
            let p = port
                .as_deref()
                .ok_or_else(|| "Serial port name is required.".to_string())?;
            Some(serial::open_serial(
                p,
                baud,
                rx_tx,
                self.dropped_chunks.clone(),
                disconnected_flag.clone(),
            )?)
        };

        {
            let mut active = self.active.lock().await;
            *active = Some(ActiveSession {
                source: source.clone(),
                mode: mode.clone(),
                port,
                baud,
                stop_flag: stop_flag.clone(),
                serial_handle,
            });
        }

        let tx_ws = self.tx.clone();
        let recorder = self.recorder.clone();
        let recording_active = self.recording_active.clone();
        let blackbox = self.blackbox.clone();
        let blackbox_active = self.blackbox_active.clone();
        let cached_channel_names = self.cached_channel_names.clone();
        let frames_received = self.frames_received.clone();
        let dropped_chunks = self.dropped_chunks.clone();
        let sync_errors = self.sync_errors.clone();
        let active_ref = self.active.clone();
        let bb_dir = self.blackbox_dir.clone();
        let source_label = source.clone();

        tokio::spawn(async move {
            let start = Instant::now();
            let mut batch: Vec<TelemetrySamplePoint> = Vec::with_capacity(64);
            let mut flush_tick = tokio::time::interval(Duration::from_millis(16));
            flush_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

            loop {
                tokio::select! {
                    maybe_chunk = rx_rx.recv() => {
                        let Some(chunk) = maybe_chunk else { break; };
                        let decoded = decoder.feed(&chunk);
                        sync_errors.store(decoder.sync_errors, Ordering::Relaxed);
                        if decoded.is_empty() {
                            continue;
                        }
                        let mut chunk_points: Vec<TelemetrySamplePoint> = Vec::with_capacity(decoded.len());
                        for vals in decoded {
                            let seq = frames_received.fetch_add(1, Ordering::Relaxed);
                            let t_ms = start.elapsed().as_secs_f64() * 1000.0;
                            chunk_points.push(TelemetrySamplePoint { seq, t_ms, values: vals });
                        }
                        if recording_active.load(Ordering::Relaxed) {
                            let mut rec_guard = recorder.lock().await;
                            if let Some(ref mut rec) = *rec_guard {
                                for p in &chunk_points {
                                    let _ = rec.write_frame(p.seq, p.t_ms, &source_label, "valid", &p.values);
                                }
                            }
                        }
                        if blackbox_active.load(Ordering::Relaxed) {
                            let ch_names = cached_channel_names
                                .read()
                                .map(|g| g.clone())
                                .unwrap_or_default();
                            let mut bb = blackbox.lock().await;
                            for p in &chunk_points {
                                if let Some(path) = bb.push_frame(p.seq, p.t_ms, &p.values, &ch_names, &bb_dir) {
                                    blackbox_active.store(false, Ordering::Relaxed);
                                    let _ = tx_ws.send(TelemetryWsEvent::BlackboxTriggered { path });
                                }
                            }
                        }
                        batch.extend(chunk_points);
                    }
                    _ = flush_tick.tick() => {
                        if !batch.is_empty() {
                            let _ = tx_ws.send(TelemetryWsEvent::Batch {
                                source: source_label.clone(),
                                samples: std::mem::take(&mut batch),
                                dropped_chunks: dropped_chunks.load(Ordering::Relaxed),
                                sync_errors: sync_errors.load(Ordering::Relaxed),
                            });
                        }
                        if disconnected_flag.load(Ordering::Relaxed) {
                            let _ = tx_ws.send(TelemetryWsEvent::Disconnected {
                                reason: "串口连接已断开".to_string(),
                            });
                            let mut active = active_ref.lock().await;
                            *active = None;
                            break;
                        }
                        if stop_flag.load(Ordering::Relaxed) {
                            break;
                        }
                    }
                }
            }
        });

        let st = self.status().await;
        let _ = self.tx.send(TelemetryWsEvent::Status { status: st.clone() });
        Ok(st)
    }

    pub async fn disconnect(&self) {
        let taken = self.active.lock().await.take();
        if let Some(sess) = taken {
            sess.stop_flag.store(true, Ordering::SeqCst);
            if let Some(h) = sess.serial_handle {
                h.stop();
            }
        }
        let st = self.status().await;
        let _ = self.tx.send(TelemetryWsEvent::Status { status: st });
    }

    pub async fn push_axon_config(&self, max_channels: usize) -> Result<usize, String> {
        let slots = {
            let table = self.channels.lock().await;
            table.to_axon_slots()?
        };
        let fp = self.axon_fingerprint.lock().await.unwrap_or(0);
        let frame = encode_config_frame(
            &slots,
            fp,
            AXON_HEADER,
            max_channels.clamp(1, 255),
            DEFAULT_RAM_RANGES,
        )?;
        let active = self.active.lock().await;
        let Some(ref sess) = *active else {
            return Err("No active telemetry connection.".to_string());
        };
        let Some(ref handle) = sess.serial_handle else {
            return Err("Axon config push requires a serial connection (not demo mode).".to_string());
        };
        handle.write_bytes(&frame)?;
        Ok(frame.len())
    }

    pub async fn start_recording(&self, path: Option<PathBuf>) -> Result<String, String> {
        let st = self.status().await;
        let target = path.unwrap_or_else(|| {
            let ts = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            PathBuf::from(".mcu-studio/recordings").join(format!("scope_{ts}.csv"))
        });
        let names: Vec<String> = {
            let table = self.channels.lock().await;
            if table.channels.is_empty() {
                (0..st.channel_count.max(1))
                    .map(|i| format!("CH{i}"))
                    .collect()
            } else {
                table.channels.iter().map(|c| c.name.clone()).collect()
            }
        };
        let rec = TelemetryCsvRecorder::create(&target, &st.source, st.axon_fingerprint, &names)?;
        let out_path = rec.path().to_string_lossy().into_owned();
        *self.recorder.lock().await = Some(rec);
        self.recording_active.store(true, Ordering::Relaxed);
        let _ = self.tx.send(TelemetryWsEvent::Status {
            status: self.status().await,
        });
        Ok(out_path)
    }

    pub async fn stop_recording(&self) -> Result<Option<(String, u64)>, String> {
        self.recording_active.store(false, Ordering::Relaxed);
        let taken = self.recorder.lock().await.take();
        if let Some(mut rec) = taken {
            rec.flush()?;
            let info = (rec.path().to_string_lossy().into_owned(), rec.sample_count);
            let _ = self.tx.send(TelemetryWsEvent::Status {
                status: self.status().await,
            });
            return Ok(Some(info));
        }
        Ok(None)
    }

    pub async fn arm_blackbox(&self, cfg: BlackboxTriggerConfig) -> BlackboxStatus {
        let mut bb = self.blackbox.lock().await;
        bb.arm(cfg);
        self.blackbox_active.store(true, Ordering::Relaxed);
        bb.status()
    }

    pub async fn dump_blackbox(&self) -> Result<String, String> {
        let names: Vec<String> = self
            .channels
            .lock()
            .await
            .channels
            .iter()
            .map(|c| c.name.clone())
            .collect();
        let mut bb = self.blackbox.lock().await;
        bb.dump_now(&names, &self.blackbox_dir)
    }

    pub async fn shutdown(&self) {
        let _ = self.stop_recording().await;
        self.disconnect().await;
    }
}
