# Acceptance Report — Rust MCU Studio v0.1

**Date**: 2026-12-25  
**Host**: Windows (`x86_64-pc-windows-msvc`)  
**Toolchain**: `rustc 1.87.0` / `cargo 1.87.0` / `probe-rs 0.29.1`  
**Probe Detected (read-only enumeration)**: `[0] ATK-HSWL-CMSIS-DAP — 04d8:00df (ATK 20190528) ["CMSIS-DAP"]`

> **Hardware Safety**: No physical flash, erase, halt, reset, or memory write was executed on the attached `ATK-HSWL-CMSIS-DAP` probe. All live/tuning/fault-injection verification ran against `SimProbeBackend`.

## Automated Test & Lint Results

- `cargo test --workspace`: **14/14 test suites passed** (exit code `0`)
  - `mcu-engine`: 2 passed (state machine transitions/generation bumps, exact f32 bit encoding, whitelist bounds/step/coop checks)
  - `mcu-symbols`: 1 passed (GCC + ArmClang demo ELF/DWARF v4 parsing, `.live` vs `.bss`, struct members, bitfields, typedef/volatile/const qualifiers, duplicate static CU disambiguation, all read-only diagnostic reasons, explicit address syntax)
  - `mcu-project`: 2 passed (multi-target Keil `.uvprojx`, Chinese/space paths, escaped quoted defines, excluded files, scripts metadata, Keil→CMake migration blocker detection, ArmClang/ARMCC/GCC/linker diagnostic parsing, `latest` refusing failed & multi-ELF builds)
  - `mcu-probe`: 2 passed (`ProbeHandle` dedicated single-thread worker, 1 kHz control loop, fault injection, unaligned write rejection with 0 bus writes)
  - `mcu-cli` `acceptance_matrix`: 6 passed (full Section 08 Acceptance Matrix + E2E Windows Named Pipe daemon, CLI watch/tune/replay, and MCP `2025-11-25` stdio server)
- `cargo clippy --workspace --all-targets -- -D warnings`: **0 errors, 0 warnings** (exit code `0`)

## Acceptance Matrix Coverage (Section 08)

| Matrix Row | Verification | Result |
|---|---|---|
| Execution continuity | `matrix_01_continuity_and_unexpected_halt_never_resumes` (`halt_call_count == 0`, unexpected halt reported without resuming) | PASS (Sim) |
| Sampling capability | `matrix_02_sampling_coalescing_scattered_and_csv_replay` (8 contiguous 32-bit vars coalesced into 1 bus read, 40/40 valid batches, P95 interval ≤ 75 ms, scattered vars NOT merged, ring buffer consistent snapshot, CSV record/replay) | PASS (Sim) |
| Write correctness | `matrix_03_write_correctness_100_tunes_cache_and_coop` (100 consecutive valid tunes, exact IEEE-754 bit check, `kp_used` adopted within P95 ≤ 200 ms, duplicate `request_id` idempotent, `CacheNotCoherent` reports `ReadbackMatched` while `kp_used` stays stale, P1 cooperative commit reports `FirmwareAdopted` + `ack_seq` + `effective_tick`) | PASS (Sim) |
| Rejection paths (`raw_write_count == 0`) | `matrix_04_all_rejection_paths_zero_bus_writes` (wrong ELF `FW_MISMATCH`, ambiguous static, out-of-range, step limit, `NaN`, `Inf`, `const`, Flash, cacheable RAM, missing grant, `GRANT_EXPIRED`, `SESSION_STALE`, SVD `readAction`/W1C/reserved bits) | PASS |
| Disconnect recovery | `matrix_05_disconnect_and_write_response_lost_no_replay` (read disconnect → immediate `Disconnected` < 1 s; `WriteResponseLost` → `ResultUnknown` / `WRITE_UNKNOWN`, duplicate request does not replay) | PASS (Sim) |
| Project compatibility & E2E | `matrix_06_07_e2e_daemon_cli_and_mcp_stdio` (Keil `.uvprojx`, CMake File API, isolated Windows Named Pipe daemon with current-user SID DACL, concurrent CLI `watch`/`tune`/`replay`, MCP `2025-11-25` stdio server, no `auth.approve` tool, unapproved apply rejected, approved one-time grant succeeds once, replayed grant rejected with `GRANT_ALREADY_USED`) | PASS |

## Safe Host CLI Checks

- `mcu.exe doctor`: exit `0` (`ATK-HSWL-CMSIS-DAP` enumerated read-only; reports `cmake`, `ninja`, `arm-none-eabi-gcc`, `UV4` as `MISSING`; `rustc`, `cargo`, `openocd`, `probe-rs` present).
- `mcu.exe project inspect .\examples\keil_demo\MDK-ARM\demo.uvprojx --target Debug`: exit `0` (`files=3`, `defines=3`, `scripts=1`).
- `mcu.exe project inspect .\examples\keil_demo\MDK-ARM\edge_cases.uvprojx`: exit `0` (`files=2`, `defines=3`, `scripts=1`).
- `mcu.exe project inspect .\examples\cmake_demo --target Debug`: exit `0` (`files=2`, `defines=2`, `scripts=0`).
- `mcu.exe project migrate .\examples\keil_demo\MDK-ARM\demo.uvprojx --target Debug --out .\target\migration_demo`: exit `2` (expected: `succeeded: false` because scatter file, `BeforeMake` script, and `startup_stm32h723xx.s` are blocking items).

## Reproducible Commands

```powershell
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo run -p mcu-cli -- doctor
cargo run -p mcu-cli -- project inspect .\examples\keil_demo\MDK-ARM\demo.uvprojx --target Debug
cargo run -p mcu-cli -- project inspect .\examples\cmake_demo --target Debug
cargo run -p mcu-cli -- project migrate .\examples\keil_demo\MDK-ARM\demo.uvprojx --target Debug --out .\target\migration_demo
```
