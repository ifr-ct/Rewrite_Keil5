#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecodedTracePacket {
    Sync,
    Overflow,
    Timestamp { tc: u8, delta: u32 },
    Itm { port: u8, payload: Vec<u8> },
    DwtPc { pc: u32 },
    DwtException { number: u16, function: u8 },
    DwtEvent { mask: u8 },
    DwtData { disc: u8, payload: Vec<u8> },
}

/// Stateful ARM CoreSight SWO / ITM binary stream decoder.
/// Handles arbitrary chunk boundaries across sequential `read_swo()` calls.
#[derive(Debug, Default)]
pub struct ItmDecoder {
    buf: Vec<u8>,
}

impl ItmDecoder {
    pub fn new() -> Self {
        Self { buf: Vec::new() }
    }

    pub fn clear(&mut self) {
        self.buf.clear();
    }

    pub fn feed(&mut self, bytes: &[u8]) -> Vec<DecodedTracePacket> {
        self.buf.extend_from_slice(bytes);
        let mut out = Vec::new();
        let mut idx = 0usize;

        while idx < self.buf.len() {
            let b = self.buf[idx];

            // Synchronization packet: >=5 zero bytes followed by 0x80
            if b == 0x00 {
                let mut z = idx;
                while z < self.buf.len() && self.buf[z] == 0x00 {
                    z += 1;
                }
                if z == self.buf.len() {
                    // Need more bytes to decide if sync packet completes
                    break;
                }
                if z - idx >= 5 && self.buf[z] == 0x80 {
                    out.push(DecodedTracePacket::Sync);
                    idx = z + 1;
                    continue;
                }
                // Drop stray zero byte(s) and resync
                idx = z;
                continue;
            }

            // Overflow packet
            if b == 0x70 {
                out.push(DecodedTracePacket::Overflow);
                idx += 1;
                continue;
            }

            // Local timestamp packet: (b & 0x0F) == 0x00 && b != 0x00 && b != 0x70
            if (b & 0x0F) == 0x00 {
                if (b & 0x80) == 0 {
                    let delta = ((b >> 4) & 0x07) as u32;
                    out.push(DecodedTracePacket::Timestamp { tc: 0, delta });
                    idx += 1;
                    continue;
                }
                let tc = (b >> 4) & 0x03;
                let mut delta = 0u32;
                let mut shift = 0u32;
                let mut pos = idx + 1;
                let mut complete = false;
                while pos < self.buf.len() && (pos - idx) <= 4 {
                    let cont = self.buf[pos];
                    delta |= ((cont & 0x7F) as u32) << shift;
                    shift += 7;
                    pos += 1;
                    if (cont & 0x80) == 0 {
                        complete = true;
                        break;
                    }
                }
                if !complete && (pos - idx) <= 4 {
                    break; // wait for continuation byte
                }
                out.push(DecodedTracePacket::Timestamp { tc, delta });
                idx = pos;
                continue;
            }

            // Global timestamp (0x94, 0xB4) or Extension packet ((b & 0x0B) == 0x08)
            if b == 0x94 || b == 0xB4 || (b & 0x0B) == 0x08 {
                let mut pos = idx + 1;
                let mut complete = (b & 0x80) == 0;
                while !complete && pos < self.buf.len() && (pos - idx) <= 5 {
                    let cont = self.buf[pos];
                    pos += 1;
                    if (cont & 0x80) == 0 {
                        complete = true;
                        break;
                    }
                }
                if !complete && (pos - idx) <= 5 {
                    break;
                }
                idx = pos;
                continue;
            }

            // Source packets (ITM software stimulus or DWT hardware)
            let size_code = b & 0x03;
            let payload_len = match size_code {
                1 => 1usize,
                2 => 2usize,
                3 => 4usize,
                _ => {
                    idx += 1;
                    continue;
                }
            };
            if idx + 1 + payload_len > self.buf.len() {
                break; // wait for rest of payload
            }
            let payload = self.buf[idx + 1..idx + 1 + payload_len].to_vec();
            let is_hw = (b & 0x04) != 0;
            let disc = b >> 3;
            idx += 1 + payload_len;

            if !is_hw {
                out.push(DecodedTracePacket::Itm { port: disc, payload });
            } else {
                match disc {
                    0 if payload.len() == 1 => {
                        out.push(DecodedTracePacket::DwtEvent { mask: payload[0] });
                    }
                    1 if payload.len() == 2 => {
                        let raw = u16::from_le_bytes([payload[0], payload[1]]);
                        let number = raw & 0x01FF;
                        let function = ((raw >> 12) & 0x03) as u8;
                        out.push(DecodedTracePacket::DwtException { number, function });
                    }
                    2 if payload.len() == 4 => {
                        let pc = u32::from_le_bytes([payload[0], payload[1], payload[2], payload[3]]);
                        out.push(DecodedTracePacket::DwtPc { pc });
                    }
                    _ => {
                        out.push(DecodedTracePacket::DwtData { disc, payload });
                    }
                }
            }
        }

        if idx > 0 {
            self.buf.drain(0..idx);
        }
        out
    }
}

/// Encode UTF-8 text into ARM ITM stimulus packets for the given port (0..=31).
pub fn encode_itm_port_text(port: u8, text: &str) -> Vec<u8> {
    let header_1b = ((port & 0x1F) << 3) | 0x01;
    let mut out = Vec::with_capacity(text.len() * 2);
    for &b in text.as_bytes() {
        out.push(header_1b);
        out.push(b);
    }
    out
}

/// Encode a 32-bit PC sample as a DWT hardware trace packet (discriminator 2, 4-byte payload).
pub fn encode_dwt_pc_sample(pc: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity(5);
    out.push((2 << 3) | 0x04 | 0x03);
    out.extend_from_slice(&pc.to_le_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_split_itm_text_dwt_pc_overflow_sync_and_timestamp() {
        let mut stream = Vec::new();
        // Sync packet
        stream.extend_from_slice(&[0, 0, 0, 0, 0, 0x80]);
        // ITM port 0 text
        stream.extend_from_slice(&encode_itm_port_text(0, "Hi!\n"));
        // DWT PC sample
        stream.extend_from_slice(&encode_dwt_pc_sample(0x0800_0240));
        // Overflow
        stream.push(0x70);
        // Local timestamp (delta = 5, single byte: (5 << 4) = 0x50)
        stream.push(0x50);

        // Feed 1 byte at a time to verify split-packet buffering
        let mut dec = ItmDecoder::new();
        let mut packets = Vec::new();
        for b in stream {
            packets.extend(dec.feed(&[b]));
        }

        assert_eq!(packets[0], DecodedTracePacket::Sync);
        let text: String = packets
            .iter()
            .filter_map(|p| match p {
                DecodedTracePacket::Itm { port: 0, payload } => Some(String::from_utf8_lossy(payload).into_owned()),
                _ => None,
            })
            .collect();
        assert_eq!(text, "Hi!\n");
        assert!(packets.contains(&DecodedTracePacket::DwtPc { pc: 0x0800_0240 }));
        assert!(packets.contains(&DecodedTracePacket::Overflow));
        assert!(packets.contains(&DecodedTracePacket::Timestamp { tc: 0, delta: 5 }));
    }
}
