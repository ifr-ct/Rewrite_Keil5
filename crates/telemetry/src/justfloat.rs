/// JustFloat 4-byte frame tail (`+inf` in IEEE-754 little-endian float32).
pub const JUSTFLOAT_TAIL: [u8; 4] = [0x00, 0x00, 0x80, 0x7F];

/// Streaming decoder for fixed-channel little-endian JustFloat frames.
/// Handles split packets, concatenated packets, initial garbage resync,
/// and automatic recovery on unexpected tails or misaligned bytes.
pub struct JustFloatDecoder {
    channel_count: usize,
    payload_size: usize,
    frame_size: usize,
    buf: Vec<u8>,
    pub synced: bool,
    pub sync_errors: u64,
}

impl JustFloatDecoder {
    pub fn new(channel_count: usize) -> Result<Self, String> {
        if !(1..=255).contains(&channel_count) {
            return Err("Channel count must be between 1 and 255.".to_string());
        }
        let payload_size = 4 * channel_count;
        Ok(Self {
            channel_count,
            payload_size,
            frame_size: payload_size + 4,
            buf: Vec::with_capacity(4096),
            synced: false,
            sync_errors: 0,
        })
    }

    pub fn channel_count(&self) -> usize {
        self.channel_count
    }

    pub fn reset(&mut self) {
        self.buf.clear();
        self.synced = false;
    }

    pub fn feed(&mut self, chunk: &[u8]) -> Vec<Vec<f32>> {
        if chunk.is_empty() {
            return Vec::new();
        }
        self.buf.extend_from_slice(chunk);
        let mut frames = Vec::new();

        loop {
            if !self.synced {
                let mut pos = 0usize;
                let mut acquired = false;
                while let Some(rel) = find_tail(&self.buf[pos..]) {
                    let idx = pos + rel;
                    if idx == self.payload_size {
                        let vals = decode_floats(&self.buf[0..self.payload_size], self.channel_count);
                        if !vals.iter().any(|v| v.is_infinite() && v.is_sign_positive()) {
                            frames.push(vals);
                            self.buf.drain(0..self.frame_size);
                            self.synced = true;
                            acquired = true;
                            break;
                        }
                    }
                    let start = idx + 4;
                    if self.buf.len() < start + self.frame_size {
                        // Wait for more bytes, dropping confirmed garbage before this tail if huge.
                        if start > self.frame_size * 2 {
                            self.buf.drain(0..start);
                            self.sync_errors += 1;
                        }
                        return frames;
                    }
                    if self.buf[start + self.payload_size..start + self.frame_size] == JUSTFLOAT_TAIL
                    {
                        let vals = decode_floats(
                            &self.buf[start..start + self.payload_size],
                            self.channel_count,
                        );
                        if !vals.iter().any(|v| v.is_infinite() && v.is_sign_positive()) {
                            frames.push(vals);
                            self.buf.drain(0..start + self.frame_size);
                            self.synced = true;
                            acquired = true;
                            break;
                        }
                    }
                    pos = idx + 1;
                }
                if !acquired {
                    // No tail yet; cap buffer to avoid unbounded growth on garbage stream.
                    let keep = self.frame_size + 3;
                    if self.buf.len() > keep {
                        let drop_n = self.buf.len() - keep;
                        self.buf.drain(0..drop_n);
                        self.sync_errors += 1;
                    }
                    return frames;
                }
            }

            if self.buf.len() < self.frame_size {
                return frames;
            }
            if self.buf[self.payload_size..self.frame_size] != JUSTFLOAT_TAIL {
                self.sync_errors += 1;
                self.synced = false;
                if let Some(idx) = find_tail(&self.buf) {
                    self.buf.drain(0..idx + 4);
                } else {
                    let keep = self.frame_size.min(self.buf.len());
                    let drop_n = self.buf.len() - keep;
                    self.buf.drain(0..drop_n);
                    return frames;
                }
                continue;
            }
            let vals = decode_floats(&self.buf[0..self.payload_size], self.channel_count);
            if vals.iter().any(|v| v.is_infinite() && v.is_sign_positive()) {
                self.sync_errors += 1;
                self.synced = false;
                self.buf.drain(0..4);
                continue;
            }
            frames.push(vals);
            self.buf.drain(0..self.frame_size);
        }
    }
}

pub fn encode_justfloat_frame(values: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(values.len() * 4 + 4);
    for &v in values {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&JUSTFLOAT_TAIL);
    out
}

fn find_tail(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == JUSTFLOAT_TAIL)
}

fn decode_floats(bytes: &[u8], count: usize) -> Vec<f32> {
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let off = i * 4;
        out.push(f32::from_le_bytes([
            bytes[off],
            bytes[off + 1],
            bytes[off + 2],
            bytes[off + 3],
        ]));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_split_and_concatenated_frames() {
        let mut dec = JustFloatDecoder::new(2).unwrap();
        let f1 = encode_justfloat_frame(&[1.5, -2.25]);
        let f2 = encode_justfloat_frame(&[100.0, 200.5]);
        let mut stream = Vec::new();
        stream.extend_from_slice(&f1);
        stream.extend_from_slice(&f2);

        // Split arbitrarily
        let mut got = Vec::new();
        got.extend(dec.feed(&stream[..3]));
        got.extend(dec.feed(&stream[3..11]));
        got.extend(dec.feed(&stream[11..]));

        assert_eq!(got.len(), 2);
        assert_eq!(got[0], vec![1.5, -2.25]);
        assert_eq!(got[1], vec![100.0, 200.5]);
        assert_eq!(dec.sync_errors, 0);
    }

    #[test]
    fn recovers_after_leading_garbage_and_bad_byte() {
        let mut dec = JustFloatDecoder::new(2).unwrap();
        let f1 = encode_justfloat_frame(&[10.0, 20.0]);
        let f2 = encode_justfloat_frame(&[30.0, 40.0]);
        let mut stream = vec![0xDE, 0xAD, 0xBE, 0xEF, 0x11];
        stream.extend_from_slice(&f1);
        stream.extend_from_slice(&f2);

        let got = dec.feed(&stream);
        assert!(!got.is_empty());
        assert_eq!(got.last(), Some(&vec![30.0, 40.0]));
        assert!(dec.synced);

        // Inject garbage between frames while synced
        let mut broken = vec![0x99, 0x88, 0x77];
        let f3 = encode_justfloat_frame(&[50.0, 60.0]);
        let f4 = encode_justfloat_frame(&[70.0, 80.0]);
        broken.extend_from_slice(&f3);
        broken.extend_from_slice(&f4);
        let recovered = dec.feed(&broken);
        assert!(dec.sync_errors >= 1);
        assert!(recovered.contains(&vec![70.0, 80.0]));
    }
}
