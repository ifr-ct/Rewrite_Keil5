# Rust MCU Studio

Windows-first embedded live debug, parameter tuning, and Keil/CMake interoperability platform written in Rust (`1.87.0`).

Built strictly according to [Rust_MCU_Studio_项目规划书.md](Rust_MCU_Studio_项目规划书.md). Never reverse-engineers µVision.

## Workspace Crates

| Crate | Purpose |
|---|---|
| `crates/engine` (`mcu-engine`) | Core domain types, session state machine, authorization grants, error codes, `ProbeBackend` trait |
| `crates/symbols` (`mcu-symbols`) | ELF/AXF & DWARF v4/v5 parser (`object` + `gimli`), GCC/ArmClang test ELF builder |
| `crates/project` (`mcu-project`) | Read-only Keil `.uvprojx` importer, native CMake File API reader, Keil→CMake migration report, diagnostics parser, safe build store |
| `crates/probe` (`mcu-probe`) | Dedicated single-thread probe worker, `SimProbeBackend` with fault injection, real `ProbeRsBackend` (no-halt live path) |
| `crates/live` (`mcu-live`) | Read coalescing, P0 direct RAM / P1 cooperative commit, ring buffer snapshots, CSV record/replay, CMSIS-SVD register guard, `StudioService` |
| `crates/daemon` (`mcu-daemon`) | Local single-user Windows Named Pipe IPC service (current-user SID DACL) |
| `crates/cli` (`mcu`) | CLI binary + MCP 2025-11-25 stdio server |

## Quick Start

```powershell
# Inspect environment & USB debug probes (read-only)
cargo run -p mcu-cli -- doctor

# Inspect Keil .uvprojx (read-only)
cargo run -p mcu-cli -- project inspect .\examples\keil_demo\MDK-ARM\demo.uvprojx --target Debug

# Generate independent Keil -> CMake migration report
cargo run -p mcu-cli -- project migrate .\examples\keil_demo\MDK-ARM\demo.uvprojx --out .\target\migration_demo

# Inspect native CMake File API project
cargo run -p mcu-cli -- project inspect .\examples\cmake_demo --target Debug

# Run local single-user daemon
cargo run -p mcu-cli -- daemon

# Run MCP stdio server (stdout strictly JSON-RPC)
cargo run -p mcu-cli -- mcp --stdio
```

## Safety Model

- Live attach path strictly forbids `halt`, `reset`, `step`, `attach_under_reset`, and `allow_erase_all`.
- Parameter writes require: verified board identity (`.live_id` / `MCU_BUILD_ID` or verified flash binding), active session generation, writable non-cacheable `.live` region, whitelist bounds & `max_step`, finite value check, and expected raw bit match.
- MCP Agent has **no** approval tool: `tune.propose` creates a pending one-time grant; the user approves locally via `mcu auth approve <grant_id>`.
- Failed builds or multi-ELF outputs refuse `latest` resolution (never fall back to stale artifacts).
- CMSIS-SVD guard blocks polling/reads with `readAction` side effects and blocks generic RMW on `modifiedWriteValues` / reserved bits.

## Known Limitations (v0.1)

- No full code editor, breakpoints/stepping, RTOS thread view, multi-core sync, or arbitrary C expression evaluation.
- Physical `STM32H723VGT6` + `ATK-HSWL-CMSIS-DAP` hardware runbook is provided in `docs/hardware-validation-guide.md`; automated CI tests run against `SimProbeBackend`.
- Local machine does not have `arm-none-eabi-gcc`, `cmake`, `ninja`, or Keil `UV4` installed; `mcu doctor` reports exact status.
