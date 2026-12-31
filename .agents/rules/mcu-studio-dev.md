---
trigger: always_on
description: Rewrite_Keil (Rust MCU Studio) Windows build loop, WebView2/Tauri GUI constraints, and embedded project isolation rules.
---

# MCU Studio Development Rules

## 1. Windows Build & Embedded Frontend Loop
- In PowerShell 5.1, always run `npm.cmd` (never `npm`, because `npm.ps1` is unsigned and blocked).
- Frontend assets are embedded into `crates/cli/src/ui.rs` via `include_str!` / `include_bytes!`. After any frontend edit, run `npm.cmd run typecheck` and `npm.cmd run build`, run `cargo build`, and restart the running `mcu.exe` binary.
- If `target\debug\mcu.exe` is locked (`os error 5`), run `cargo test -p mcu-cli --lib` or pass an isolated `--target-dir` instead of failing on the locked binary.
- Rust toolchain is pinned to `rustc 1.87.0` (`resolver = "3"`).

## 2. WebView2 / Tauri GUI Rules
- Every external `std::process::Command` or `tokio::process::Command` spawned from GUI or daemon code must apply `mcu_engine::hide_console_window` (`CREATE_NO_WINDOW`) to prevent black console window flashes.
- Never use PowerShell `Set-Content -Encoding UTF8` to write JSON files. It writes a UTF-8 BOM that breaks parsers such as Tauri `latest.json`.
- For high-rate telemetry and oscilloscope streams, use binary WebSocket frames (`opcode 0x02`) with `TCP_NODELAY` (`stream.set_nodelay(true)`) instead of chunked `fetch()` streams, which WebView2 buffers to ~1–2 KB.
- For file downloads in WebView2, use `fetch` + `Blob` / `showSaveFilePicker` rather than `location.href` navigation.
- Never run a full `document.body` scan inside a global `MutationObserver` callback. Process only incremental `MutationRecord` targets and prune high-frequency or large DOM subtrees (`#scope-plot`, `#scope-value-list`, `.monaco-editor`, `.xterm`, symbol trees, project tree) via `TreeWalker` `NodeFilter.FILTER_REJECT`.
- Never place `backdrop-filter` blur or per-frame unconditional `innerHTML` rebuilds over live high-rate `<canvas>` plots; reuse overlay DOM nodes or skip writes when content is unchanged.

## 3. Embedded Project Isolation & Non-Destructive Config Boundaries
- Store personal workspace state (open tabs, layout, breakpoints, UI preferences) in `%APPDATA%/rust-mcu-studio/workspace-state.json`. Never write it into `.uvprojx` or tracked firmware files.
- Any Studio write to `.uvprojx` (such as Target Options save) must wrap the save with `markTabSaving` / `unmarkTabSaving` and call `markProjectConfigSaved()` so external-change polling does not fire a false reload alert.
- Normalize line endings to LF in memory only. Restore the original `eol` on write and preserve non-UTF8 encoding fallback.
- Switching projects or build targets must stop active debug sessions, unbind Watch variables, and clear stale ELF/symbol artifacts.
