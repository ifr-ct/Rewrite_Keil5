# Compatibility Matrix (v0.1)

| Capability | Target / Format | Status | Notes |
|---|---|---|---|
| Project Inspect | Existing ELF/AXF | Supported | SHA-256, segments, `.live_id`, DWARF v4/v5 |
| Project Inspect | Keil `.uvprojx` | Supported (Read-Only) | Multi-target, group/file overrides, quoted defines, Chinese/space paths, scripts metadata only |
| Project Inspect | Native CMake (`CMakePresets.json` + File API) | Supported | Reads `index-*.json` → `codemodel-v2` → `target-*.json` |
| Keil → CMake Migration | `.uvprojx` → independent directory | P1 Scaffold | Reports `auto_mapped`, `manual_review`, `blocking`; never modifies source |
| Diagnostics Parsing | GCC / ArmClang / ARMCC / Linker | Supported | Structured file/line/col/severity/code/raw |
| Live Watch | Simulated STM32H723 (`SimProbeBackend`) | Verified | 8 contiguous coalesced reads, 20 Hz, fault injection, CSV replay |
| Live Watch | STM32H723VGT6 + CMSIS-DAP (Hardware) | Pending Bench Run | `probe-rs 0.29.0` backend implemented (no-halt path); see hardware runbook |
| Hot Tuning (P0) | Direct 32-bit RAM in `.live` | Verified (Sim) | Returns `ReadbackMatched`; does not claim CPU adoption without firmware ack |
| Hot Tuning (P1) | Cooperative Staging/Commit + CRC32 | Verified (Sim) | Returns `FirmwareAdopted`, `ack_seq`, `effective_tick` |
| Register Guard | CMSIS-SVD subset | Verified | Blocks `readAction`, `modifiedWriteValues`, and reserved-bit masks |
| IPC | Windows Named Pipe | Verified | Protected DACL restricted to current Windows user SID |
| MCP Server | `2025-11-25` stdio | Verified | Read-only + `tune.propose`/`tune.apply` (one-time grant required) |

## Physical Probe Enumeration (Observed on Host)

- `[0] ATK-HSWL-CMSIS-DAP` (`04d8:00df`, serial `ATK 20190528`, CMSIS-DAP) — enumerated read-only by `probe-rs 0.29.0`. No target writes or resets performed.
