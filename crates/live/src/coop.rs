use mcu_engine::{ErrorCode, FailureStage, McuError, McuResult};
use mcu_probe::{
    ProbeHandle, COOP_OFF_ACK_SEQ, COOP_OFF_COMMIT_SEQ, COOP_OFF_CRC32, COOP_OFF_EFFECTIVE_TICK,
    COOP_OFF_KI_STAGED, COOP_OFF_KP_STAGED, COOP_OFF_LENGTH, COOP_OFF_STATUS, COOP_OFF_VERSION,
    COOP_PAYLOAD_LENGTH, COOP_PROTOCOL_VERSION, COOP_STATUS_OK, RING_CAPACITY, RING_ENTRY_BYTES,
    RING_OFF_ENTRIES, RING_OFF_OVERFLOW, RING_OFF_SEQ, RING_OFF_WRITE_IDX,
};
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CoopCommitResult {
    pub ack_seq: u32,
    pub status: u32,
    pub effective_tick: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RingEntry {
    pub tick: u32,
    pub feedback: f32,
    pub output: f32,
    pub kp_used: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RingSnapshot {
    pub seq: u32,
    pub overflow_count: u32,
    pub entries: Vec<RingEntry>,
    pub consistent: bool,
}

pub async fn execute_coop_commit(
    probe: &ProbeHandle,
    coop_base: u64,
    kp_value: f32,
    ki_value: f32,
    timeout: Duration,
) -> McuResult<CoopCommitResult> {
    let prev_commit = probe.read_memory_u32(coop_base + COOP_OFF_COMMIT_SEQ).await?;
    let prev_ack = probe.read_memory_u32(coop_base + COOP_OFF_ACK_SEQ).await?;
    if prev_commit != prev_ack {
        return Err(McuError::new(
            ErrorCode::CoopBusy,
            FailureStage::FirmwareCommit,
            format!("Previous cooperative commit not yet acknowledged (commit={prev_commit}, ack={prev_ack})."),
            true,
            "Wait for firmware ack before staging a new parameter group.",
        ));
    }

    let kp_bits = kp_value.to_bits();
    let ki_bits = ki_value.to_bits();
    let mut payload = [0u8; 8];
    payload[..4].copy_from_slice(&kp_bits.to_le_bytes());
    payload[4..8].copy_from_slice(&ki_bits.to_le_bytes());
    let crc = crc32fast::hash(&payload);

    // Stage inactive fields first, then commit sequence last
    probe.write_memory_u32(coop_base + COOP_OFF_VERSION, COOP_PROTOCOL_VERSION).await?;
    probe.write_memory_u32(coop_base + COOP_OFF_LENGTH, COOP_PAYLOAD_LENGTH).await?;
    probe.write_memory_u32(coop_base + COOP_OFF_KP_STAGED, kp_bits).await?;
    probe.write_memory_u32(coop_base + COOP_OFF_KI_STAGED, ki_bits).await?;
    probe.write_memory_u32(coop_base + COOP_OFF_CRC32, crc).await?;
    probe.flush().await?;

    let next_seq = prev_commit.wrapping_add(1);
    probe.write_memory_u32(coop_base + COOP_OFF_COMMIT_SEQ, next_seq).await?;
    probe.flush().await?;

    let deadline = Instant::now() + timeout;
    loop {
        let ack = probe.read_memory_u32(coop_base + COOP_OFF_ACK_SEQ).await?;
        if ack == next_seq {
            let status = probe.read_memory_u32(coop_base + COOP_OFF_STATUS).await?;
            let effective_tick = probe.read_memory_u32(coop_base + COOP_OFF_EFFECTIVE_TICK).await?;
            if status != COOP_STATUS_OK {
                return Err(McuError::new(
                    ErrorCode::CoopRejected,
                    FailureStage::FirmwareCommit,
                    format!("Firmware rejected cooperative commit (status={status}, ack={ack})."),
                    false,
                    "Verify CRC, protocol version, parameter bounds, and operating mode.",
                ));
            }
            return Ok(CoopCommitResult {
                ack_seq: ack,
                status,
                effective_tick,
            });
        }
        if Instant::now() >= deadline {
            return Err(McuError::new(
                ErrorCode::CoopTimeout,
                FailureStage::FirmwareCommit,
                format!("Timed out waiting for firmware ack_seq={next_seq}."),
                true,
                "Check target control loop is running and re-verify coop buffer state.",
            ));
        }
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
}

/// Reads the firmware ring buffer with sequence-before/sequence-after consistency check.
pub async fn read_ring_snapshot(
    probe: &ProbeHandle,
    ring_base: u64,
    max_entries: usize,
    max_retries: usize,
) -> McuResult<RingSnapshot> {
    let take = max_entries.min(RING_CAPACITY as usize);
    for _ in 0..max_retries.max(1) {
        let seq_before = probe.read_memory_u32(ring_base + RING_OFF_SEQ).await?;
        let write_idx = probe.read_memory_u32(ring_base + RING_OFF_WRITE_IDX).await?;
        let overflow = probe.read_memory_u32(ring_base + RING_OFF_OVERFLOW).await?;
        let count = take.min(write_idx as usize);
        let mut entries = Vec::with_capacity(count);
        for i in 0..count {
            let slot = (write_idx.wrapping_sub((count - i) as u32)) % RING_CAPACITY;
            let addr = ring_base + RING_OFF_ENTRIES + (slot as u64) * RING_ENTRY_BYTES;
            let raw = probe.read_memory_bytes(addr, RING_ENTRY_BYTES as usize).await?;
            entries.push(RingEntry {
                tick: u32::from_le_bytes(raw[0..4].try_into().unwrap()),
                feedback: f32::from_le_bytes(raw[4..8].try_into().unwrap()),
                output: f32::from_le_bytes(raw[8..12].try_into().unwrap()),
                kp_used: f32::from_le_bytes(raw[12..16].try_into().unwrap()),
            });
        }
        let seq_after = probe.read_memory_u32(ring_base + RING_OFF_SEQ).await?;
        if seq_before == seq_after {
            return Ok(RingSnapshot {
                seq: seq_after,
                overflow_count: overflow,
                entries,
                consistent: true,
            });
        }
    }
    Ok(RingSnapshot {
        seq: 0,
        overflow_count: 0,
        entries: Vec::new(),
        consistent: false,
    })
}
