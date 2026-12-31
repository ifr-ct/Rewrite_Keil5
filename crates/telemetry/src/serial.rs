use crate::justfloat::encode_justfloat_frame;
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SerialPortInfo {
    pub name: String,
    pub description: String,
}

pub fn list_ports() -> Vec<SerialPortInfo> {
    match serialport::available_ports() {
        Ok(ports) => ports
            .into_iter()
            .map(|p| {
                let description = match p.port_type {
                    serialport::SerialPortType::UsbPort(u) => u
                        .product
                        .or(u.manufacturer)
                        .unwrap_or_else(|| format!("USB {:04X}:{:04X}", u.vid, u.pid)),
                    serialport::SerialPortType::BluetoothPort => "Bluetooth Serial".to_string(),
                    serialport::SerialPortType::PciPort => "PCI Serial".to_string(),
                    serialport::SerialPortType::Unknown => "Serial Port".to_string(),
                };
                SerialPortInfo {
                    name: p.port_name,
                    description,
                }
            })
            .collect(),
        Err(_) => Vec::new(),
    }
}

pub struct SerialHandle {
    stop_flag: Arc<AtomicBool>,
    writer: Arc<Mutex<Box<dyn serialport::SerialPort>>>,
}

impl SerialHandle {
    pub fn write_bytes(&self, data: &[u8]) -> Result<(), String> {
        let mut guard = self
            .writer
            .lock()
            .map_err(|_| "Serial writer lock poisoned.".to_string())?;
        guard
            .write_all(data)
            .map_err(|e| format!("Serial write failed: {e}"))?;
        let _ = guard.flush();
        Ok(())
    }

    pub fn stop(&self) {
        self.stop_flag.store(true, Ordering::SeqCst);
    }
}

/// Open a serial port with single-owner OS reader thread pushing chunks into a bounded channel.
pub fn open_serial(
    port_name: &str,
    baud: u32,
    tx: mpsc::Sender<Vec<u8>>,
    dropped_chunks: Arc<std::sync::atomic::AtomicU64>,
    disconnected_flag: Arc<AtomicBool>,
) -> Result<SerialHandle, String> {
    let mut port = serialport::new(port_name, baud)
        .timeout(Duration::from_millis(4))
        .open()
        .map_err(|e| format!("Failed to open serial port '{port_name}' @ {baud}: {e}"))?;
    let writer_clone = port
        .try_clone()
        .map_err(|e| format!("Failed to clone serial port handle: {e}"))?;

    let stop_flag = Arc::new(AtomicBool::new(false));
    let stop_thread = stop_flag.clone();
    std::thread::Builder::new()
        .name(format!("mcu-serial-rx-{port_name}"))
        .spawn(move || {
            let mut buf = [0u8; 4096];
            while !stop_thread.load(Ordering::Relaxed) {
                match port.read(&mut buf) {
                    Ok(n) if n > 0 => {
                        if tx.try_send(buf[..n].to_vec()).is_err() {
                            dropped_chunks.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                    Ok(_) => {}
                    Err(ref e) if e.kind() == std::io::ErrorKind::TimedOut => {}
                    Err(_) => {
                        disconnected_flag.store(true, Ordering::SeqCst);
                        break;
                    }
                }
            }
        })
        .map_err(|e| format!("Failed to spawn serial reader thread: {e}"))?;

    Ok(SerialHandle {
        stop_flag,
        writer: Arc::new(Mutex::new(writer_clone)),
    })
}

/// Generates realistic N-channel JustFloat frames paced by wall-clock time so
/// high sample rates survive Windows' 15.625ms default timer quantization.
/// CH0..3: motor speed loop step-response (target_rpm, actual_rpm, current_a, duty_pct).
/// CH4+: distinct phase-shifted multi-frequency waveforms.
pub fn spawn_demo_stream(
    hz: u32,
    channel_count: usize,
    tx: mpsc::Sender<Vec<u8>>,
    stop_flag: Arc<AtomicBool>,
) {
    let hz = hz.clamp(10, 1000) as f64;
    let channels = channel_count.clamp(1, 255);
    let dt = 1.0_f64 / hz;
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_millis(8));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let start = std::time::Instant::now();
        let mut emitted: u64 = 0;
        let mut values = vec![0.0_f32; channels];
        loop {
            interval.tick().await;
            if stop_flag.load(Ordering::Relaxed) {
                break;
            }
            let elapsed = start.elapsed().as_secs_f64();
            let target_count = (elapsed * hz).floor() as u64;
            let due = target_count.saturating_sub(emitted).clamp(1, 64);
            let frame_bytes = (channels + 1) * 4;
            let mut chunk = Vec::with_capacity(due as usize * frame_bytes);
            for _ in 0..due {
                let t = emitted as f64 * dt;
                emitted += 1;
                let cycle_t = t % 5.0;
                let (target, step_t) = if cycle_t < 0.5 {
                    (0.0_f64, 0.0_f64)
                } else {
                    (1000.0_f64, cycle_t - 0.5)
                };
                // Underdamped 2nd-order step response (~12% overshoot: zeta ≈ 0.56, wn ≈ 8.5 rad/s)
                let actual = if step_t <= 0.0 {
                    0.0
                } else {
                    let zeta = 0.56_f64;
                    let wn = 8.5_f64;
                    let wd = wn * (1.0 - zeta * zeta).sqrt();
                    let env = (-zeta * wn * step_t).exp();
                    let resp = 1.0
                        - env * ((wd * step_t).cos() + (zeta * wn / wd) * (wd * step_t).sin());
                    target * resp + (t * 23.0).sin() * 2.5
                };
                let err = target - actual;
                let current_a = (err * 0.015 + actual * 0.002).clamp(-15.0, 20.0);
                let duty_pct = (actual * 0.055 + err * 0.04).clamp(-100.0, 100.0);

                if channels > 0 { values[0] = target as f32; }
                if channels > 1 { values[1] = actual as f32; }
                if channels > 2 { values[2] = current_a as f32; }
                if channels > 3 { values[3] = duty_pct as f32; }
                for ch in 4..channels {
                    let k = (ch - 3) as f64;
                    let freq = 0.6 + k * 0.35;
                    let phase = k * 0.7;
                    let amp = 120.0 + (k % 4.0) * 80.0;
                    values[ch] = (amp * (std::f64::consts::TAU * freq * t + phase).sin()
                        + 18.0 * (std::f64::consts::TAU * (freq * 2.7) * t).cos()) as f32;
                }
                chunk.extend_from_slice(&encode_justfloat_frame(&values));
            }
            if tx.send(chunk).await.is_err() {
                break;
            }
        }
    });
}
