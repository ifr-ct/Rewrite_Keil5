---
name: mcu-hardware-debug
description: Hardware debugging, SWD/CMSIS-DAP flashing, and Axon/JustFloat telemetry protocol verification checklist for Rewrite_Keil (Rust MCU Studio). Use when debugging SWD probe errors, FLM flashing issues, or serial/UDP oscilloscope protocol mismatches.
---

# MCU Hardware Debug & Telemetry Checklist

## 1. Verify Live Code Before Architectural Claims
- Read the current implementations in `crates/probe`, `crates/telemetry`, and `crates/cli/src/ui.rs` before assuming protocol, transport, or flashing behavior.

## 2. SWD & CMSIS-DAP Recovery
- On SWD `STICKYERR` or fault states, clear sticky flags via `DP.ABORT` (`0x1E`) before retrying memory or register reads.
- In `fast_cmsisdap`, align FLM flash page writes to power-of-2 page boundaries relative to `flash_start`, not absolute address `0`.

## 3. Axon v2.1.0 & JustFloat Telemetry Protocol
- Downlink config frame (little-endian):
  `AA 55` | `01` (cmd) | `Fingerprint[4]` | `Count[1]` | `(Address[4] + TypeID[1]) × N` | `CRC16-MODBUS[2]` (init `0xFFFF`, poly `0xA001`).
- Firmware fingerprint is `CRC32` of `g_telemetry_build_stamp` bytes before the first NUL byte (separate from ELF Build ID). Never send `0x00000000` when an ELF is loaded.
- TypeIDs: `f32=0`, `i32=1`, `u32=2`, `i16=3`, `u16=4`, `i8=5`, `u8/bool=6`.
- Validate channel addresses against the union of default RAM ranges and actual ELF RAM/section ranges.
- After pushing an `N`-channel config frame, update `JustFloatDecoder`'s `desired_channel_count` to `N` so uplink `N × f32 + 00 00 80 7F` frames decode immediately.
- Keep UDP and Serial links direct and bidirectional (no local port forwarder or proxy).
- Verify telemetry changes with:
  `cargo test -p mcu-telemetry` (specifically `virtual_udp_firmware_config_push_and_justfloat_rx`).
- Windows default timer resolution is 15.625ms (`interval(16ms)` rounds up to 31.25ms / 32Hz ceiling). Keep high-rate stream flush intervals `<= 8ms` combined with immediate data-driven flushes, coalesce WebSocket frame header + payload into a single `write_all` under `TCP_NODELAY`, and keep serial read timeouts low (`<= 5ms`).
- When diagnosing oscilloscope FPS drops, first measure backend `/api/telemetry/ws` delivery rate (`pkt/s` and `rows/s`) directly with a standalone client before profiling frontend rendering. Separate backend packet cadence, frontend render FPS, and sample rate (`pts/s`), and do not treat background-throttled headless browser FPS as desktop GPU performance.

## 4. Axon Frontend Integration Contracts
- Use `updateFft({ enabled: false })` and `updateTrigger({ enabled: false })` (not `updatePageSetting`) to tear down active FFT or Trigger views in `AxonScopeManager`.
- Leave `#scopeTrigBadgeBtn` visibility and text under `AxonScopeManager._syncTrigBadge()` ownership instead of toggling its `hidden` attribute externally.
- Bridge all required Axon vendor CSS tokens (`--bg-surface`, `--bg-scope`, `--bg-panel-head`, `--border-blue-edge`, `--shadow-menu`) so context submenus stay opaque, and explicitly clear persisted `mathChannels` via `removeMathChannel()` when disabling the Math extension.
