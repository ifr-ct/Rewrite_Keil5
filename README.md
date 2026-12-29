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
| `crates/cli` (`mcu`) | CLI binary + embedded HTTP/WS UI server + MCP 2025-11-25 stdio server |
| `crates/desktop` (`mcu-desktop`) | Tauri v2 desktop shell hosting the embedded UI server and native WebView2 window |

## Tech Stack

- **Core & Backend**: Rust (`1.87.0`, Edition 2021, Cargo `resolver = "3"`), Tokio async runtime, Windows Named Pipe IPC (current-user SID DACL), embedded HTTP/WebSocket server, ConPTY terminal host, MCP (`2025-11-25`) stdio server.
- **Debug & Firmware**: `probe-rs` (`0.29.0`) over CMSIS-DAP / USB HID (`hidapi`, `nusb`), ELF/AXF & DWARF v4/v5 parsing (`object`, `gimli`), CMSIS-SVD register parsing (`quick-xml`), Keil `.uvprojx` read-only importer & CMake File API reader.
- **Desktop Shell**: Tauri v2 (`tauri 2.11.x`, `tauri-build 2.6.x`) with Windows WebView2 runtime and NSIS installer bundling.
- **Frontend**: TypeScript (`^7.1.2`), `esbuild` (`^0.25.0`), Monaco Editor (`^0.52.2`), xterm.js (with `xterm-addon-fit`), VS Code Seti file icon theme (`vs-seti-icon-theme`).
- **Optional External Tools**: `clangd` (C/C++ LSP, falls back to built-in `cpp_index`), `arm-none-eabi-gcc`, `cmake`, `ninja`, `openocd`, Keil `UV4`.

## Open-Source Components

### Rust Crates (`Cargo.toml` / `crates/*`)

| Component | Version | Purpose |
|---|---|---|
| [`tauri`](https://github.com/tauri-apps/tauri) / `tauri-build` | `2.11.x` / `2.6.x` | Native desktop window shell & NSIS bundler |
| [`probe-rs`](https://github.com/probe-rs/probe-rs) | `0.29.0` | Embedded debug probe communication & flashing |
| [`tokio`](https://github.com/tokio-rs/tokio) | `1.45+` | Async runtime, TCP/HTTP/WS & background tasks |
| [`object`](https://github.com/gimli-rs/object) | `0.36.7` | ELF/AXF object file reading & writing |
| [`gimli`](https://github.com/gimli-rs/gimli) | `0.31.1` | DWARF v4/v5 debug info & symbol resolution |
| [`serde`](https://github.com/serde-rs/serde) / `serde_json` | `1.0.219` / `1.0.140` | Serialization & JSON-RPC / API payloads |
| [`quick-xml`](https://github.com/tafia/quick-xml) | `0.37.5` | Keil `.uvprojx` & CMSIS-SVD XML parsing |
| [`toml`](https://github.com/toml-rs/toml) | `0.8.23` | Parameter tuning whitelist configuration |
| [`clap`](https://github.com/clap-rs/clap) | `4.5.39` | CLI argument parsing |
| [`thiserror`](https://github.com/dtolnay/thiserror) | `2.0.12` | Structured error definitions |
| [`regex`](https://github.com/rust-lang/regex) | `1.13` | Build diagnostics & text matching |
| [`sha2`](https://github.com/RustCrypto/hashes) / [`crc32fast`](https://github.com/srijs/rust-crc32fast) | `0.10.9` / `1.4.2` | Artifact integrity hashes & checksums |
| [`hidapi`](https://github.com/ruabmbua/hidapi-rs) / [`nusb`](https://github.com/kevinmehall/nusb) | `2` / `0.1` | USB HID / bulk probe device access |
| [`windows-sys`](https://github.com/microsoft/windows-rs) | `0.59` | Win32 Named Pipe, security DACL, ConPTY & process APIs |
| [`tempfile`](https://github.com/Stebalien/tempfile) | `3.19` | Isolated test & temporary file handling (dev) |

### Frontend & UI Assets

| Component | Version | Purpose |
|---|---|---|
| [`monaco-editor`](https://github.com/microsoft/monaco-editor) | `^0.52.2` | Code editor, diagnostics, navigation & IntelliSense UI |
| [`xterm.js`](https://github.com/xtermjs/xterm.js) + `xterm-addon-fit` | vendored | Integrated terminal emulator |
| [`vs-seti-icon-theme`](https://github.com/jesseweed/seti-ui) | vendored | Default file-type icon theme |
| [`esbuild`](https://github.com/evanw/esbuild) | `^0.25.0` | Frontend & Monaco bundler |
| [`typescript`](https://github.com/microsoft/TypeScript) | `^7.1.2` | Static typing for frontend source |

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
