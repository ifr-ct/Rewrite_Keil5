use mcu_engine::ScalarType;
use serde::{Deserialize, Serialize};

pub const AXON_HEADER: [u8; 2] = [0xAA, 0x55];
pub const AXON_CMD_CONFIG: u8 = 1;
pub const DEFAULT_MAX_CHANNELS: usize = 12;

/// Default STM32 RAM ranges matching Axon v2.1.0 `protocol.py` (ends are exclusive).
pub const DEFAULT_RAM_RANGES: &[(u64, u64)] = &[
    (0x2000_0000, 0x2002_0000),
    (0x2400_0000, 0x2408_0000),
    (0x3000_0000, 0x3004_8000),
];

/// Axon v2.1.0 wire type IDs (matches `TYPE_SIZES` in `telemetry/protocol.py`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[repr(u8)]
pub enum AxonTypeId {
    F32 = 0,
    I32 = 1,
    U32 = 2,
    I16 = 3,
    U16 = 4,
    I8 = 5,
    U8 = 6,
}

impl AxonTypeId {
    pub fn from_scalar_type(st: ScalarType) -> Self {
        match st {
            ScalarType::F32 => Self::F32,
            ScalarType::I32 => Self::I32,
            ScalarType::U32 => Self::U32,
            ScalarType::I16 => Self::I16,
            ScalarType::U16 => Self::U16,
            ScalarType::I8 => Self::I8,
            ScalarType::U8 => Self::U8,
        }
    }

    pub fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::F32),
            1 => Some(Self::I32),
            2 => Some(Self::U32),
            3 => Some(Self::I16),
            4 => Some(Self::U16),
            5 => Some(Self::I8),
            6 => Some(Self::U8),
            _ => None,
        }
    }

    pub fn byte_size(self) -> usize {
        match self {
            Self::F32 | Self::I32 | Self::U32 => 4,
            Self::I16 | Self::U16 => 2,
            Self::I8 | Self::U8 => 1,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelSlot {
    pub address: u32,
    pub type_id: AxonTypeId,
}

/// CRC-16/MODBUS (init 0xFFFF, reflected poly 0xA001).
pub fn crc16_modbus(data: &[u8]) -> u16 {
    let mut value: u16 = 0xFFFF;
    for &byte in data {
        value ^= byte as u16;
        for _ in 0..8 {
            if value & 1 != 0 {
                value = (value >> 1) ^ 0xA001;
            } else {
                value >>= 1;
            }
        }
    }
    value
}

pub fn in_ram(address: u32, size: usize, ranges: &[(u64, u64)]) -> bool {
    if size == 0 {
        return false;
    }
    let start_addr = address as u64;
    let end_addr = match start_addr.checked_add(size as u64) {
        Some(v) => v,
        None => return false,
    };
    ranges
        .iter()
        .any(|&(start, end)| start <= start_addr && end_addr <= end)
}

/// Encode an Axon v2.1.0 channel configuration frame:
/// `Header[2] Cmd[1] Fingerprint[4] ChannelCount[1] (Address[4] + Type[1]) * N CRC16[2]`
pub fn encode_config_frame(
    slots: &[ChannelSlot],
    fingerprint: u32,
    header: [u8; 2],
    max_channels: usize,
    ranges: &[(u64, u64)],
) -> Result<Vec<u8>, String> {
    if !(1..=255).contains(&max_channels) || slots.is_empty() || slots.len() > max_channels {
        return Err(format!(
            "Select 1 to {max_channels} slots (got {}).",
            slots.len()
        ));
    }
    let mut body = Vec::with_capacity(8 + slots.len() * 5 + 2);
    body.extend_from_slice(&header);
    body.push(AXON_CMD_CONFIG);
    body.extend_from_slice(&fingerprint.to_le_bytes());
    body.push(slots.len() as u8);
    for slot in slots {
        let size = slot.type_id.byte_size();
        if !in_ram(slot.address, size, ranges) {
            return Err(format!(
                "Address 0x{:08X} ({}B) exceeds configured RAM ranges.",
                slot.address, size
            ));
        }
        body.extend_from_slice(&slot.address.to_le_bytes());
        body.push(slot.type_id as u8);
    }
    let crc = crc16_modbus(&body);
    body.extend_from_slice(&crc.to_le_bytes());
    Ok(body)
}

/// Decode and validate an Axon v2.1.0 channel configuration frame.
pub fn decode_config_frame(
    payload: &[u8],
    header: [u8; 2],
    max_channels: usize,
    ranges: &[(u64, u64)],
) -> Result<(u32, Vec<ChannelSlot>), String> {
    if payload.len() < 15 || payload[0..2] != header || payload[2] != AXON_CMD_CONFIG {
        return Err("Invalid frame header, command, or length.".to_string());
    }
    let fingerprint = u32::from_le_bytes([payload[3], payload[4], payload[5], payload[6]]);
    let count = payload[7] as usize;
    let expected_len = 10 + 5 * count;
    if payload.len() != expected_len {
        return Err(format!(
            "Frame length mismatch: expected {expected_len}, got {}.",
            payload.len()
        ));
    }
    let body = &payload[..payload.len() - 2];
    let frame_crc = u16::from_le_bytes([payload[payload.len() - 2], payload[payload.len() - 1]]);
    let calc_crc = crc16_modbus(body);
    if frame_crc != calc_crc {
        return Err(format!(
            "CRC mismatch: frame=0x{frame_crc:04X}, calc=0x{calc_crc:04X}."
        ));
    }
    let mut slots = Vec::with_capacity(count);
    for i in 0..count {
        let off = 8 + i * 5;
        let address = u32::from_le_bytes([
            payload[off],
            payload[off + 1],
            payload[off + 2],
            payload[off + 3],
        ]);
        let type_id = AxonTypeId::from_u8(payload[off + 4])
            .ok_or_else(|| format!("Unsupported Axon type_id {}.", payload[off + 4]))?;
        slots.push(ChannelSlot { address, type_id });
    }
    // Re-validate bounds & max channels using the encoder rules.
    let _ = encode_config_frame(&slots, fingerprint, header, max_channels, ranges)?;
    Ok((fingerprint, slots))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn axon_encode_decode_round_trip() {
        let slots = vec![
            ChannelSlot {
                address: 0x2000_14A0,
                type_id: AxonTypeId::F32,
            },
            ChannelSlot {
                address: 0x2400_0020,
                type_id: AxonTypeId::I16,
            },
            ChannelSlot {
                address: 0x3000_0000,
                type_id: AxonTypeId::U8,
            },
        ];
        let fp = 0x1234_5678u32;
        let frame = encode_config_frame(
            &slots,
            fp,
            AXON_HEADER,
            DEFAULT_MAX_CHANNELS,
            DEFAULT_RAM_RANGES,
        )
        .expect("encode");
        assert_eq!(frame.len(), 10 + 5 * slots.len());
        assert_eq!(&frame[0..2], &[0xAA, 0x55]);
        assert_eq!(frame[2], 1);
        assert_eq!(&frame[3..7], &fp.to_le_bytes());
        assert_eq!(frame[7], 3);

        let (dec_fp, dec_slots) =
            decode_config_frame(&frame, AXON_HEADER, DEFAULT_MAX_CHANNELS, DEFAULT_RAM_RANGES)
                .expect("decode");
        assert_eq!(dec_fp, fp);
        assert_eq!(dec_slots, slots);
    }

    #[test]
    fn rejects_out_of_ram_and_bad_crc() {
        let bad = vec![ChannelSlot {
            address: 0x0800_0000,
            type_id: AxonTypeId::F32,
        }];
        assert!(encode_config_frame(
            &bad,
            1,
            AXON_HEADER,
            DEFAULT_MAX_CHANNELS,
            DEFAULT_RAM_RANGES
        )
        .is_err());

        let edge = vec![ChannelSlot {
            address: 0x2001_FFFF,
            type_id: AxonTypeId::U16,
        }];
        assert!(encode_config_frame(
            &edge,
            1,
            AXON_HEADER,
            DEFAULT_MAX_CHANNELS,
            DEFAULT_RAM_RANGES
        )
        .is_err());

        let valid = vec![ChannelSlot {
            address: 0x2000_0000,
            type_id: AxonTypeId::F32,
        }];
        let mut frame = encode_config_frame(
            &valid,
            42,
            AXON_HEADER,
            DEFAULT_MAX_CHANNELS,
            DEFAULT_RAM_RANGES,
        )
        .unwrap();
        let last = frame.len() - 1;
        frame[last] ^= 0xFF;
        assert!(decode_config_frame(
            &frame,
            AXON_HEADER,
            DEFAULT_MAX_CHANNELS,
            DEFAULT_RAM_RANGES
        )
        .is_err());
    }
}
