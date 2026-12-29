# projectmem - Rewrite_Keil

_Last updated: 2026-12-29_

## Project purpose
Windows-first embedded live debug, parameter tuning, and Keil/CMake interoperability platform written in Rust (`1.87.0`).

## Recent issues
- [OPEN] #0037 桌面关闭未处理活动构建与调试会话，只检查未保存编辑。 [frontend/src/main.ts:230] (open)
- [OPEN] #0036 复位后忽略设备状态读取错误及断点重绑失败，快照可失真。 [crates/live/src/manager.rs:2675] (open)
- [OPEN] #0035 切换工程恢复 Watch 后仍可向旧 activeSession 轮询同名变量。 [frontend/src/debug/live.ts:869] (open)
- [OPEN] #0034 F8 触发下载时 UV4 和探针分支直接提交 confirm:true，跳过本地确认。 [frontend/src/project/project.ts:819] (open)
- [OPEN] #0033 切换工程在 inspect 成功前清空未保存编辑，workspaceMemory 只保留路径。 [frontend/src/project/project.ts:417] (open)
- [OPEN] #0032 工作区测试 ui_server_serves_ide_and_runs_sim_live_tune_flow 期望 1234.0，实得 4.0。 [crates/cli/tests/ui_server.rs:955] (open)
- [OPEN] #0029 Exit debug ignores failed /api/live/close and hides Live Watch even while session remains active. [frontend/src/main.ts:80] (open)
  - Partial attempt: Check close response and preserve controls and session on refusal. Browser sim-ide successful disconnect returned EDIT twice; failure path not injected.
- [OPEN] #0027 Keil Demo main.c line 1 column 15 Go to Definition shows 未找到定义: demo_ctrl. Index reports 3 files 9 symbols. CMake function jump works. [frontend/src/editor/tabs.ts:249] (open)
- [OPEN] #0026 Missing preset falls back to first target's binaryDir while approval and build record retain requested preset. Wrong target may even be cleaned. [crates/project/src/build.rs:467] (open)
- [OPEN] #0025 CMake collects only existing artifacts before build (cmake.rs:233), so first build or build after clean cannot bind newly generated ELF. UI synchronous completion also ignores rec.artifact. [crates/project/src/build.rs:536] (open)
- [OPEN] #0024 debug_reset performs hardware reset without bumping session generation or revoking outstanding grants. reset_and_run on LiveTuneAuthorized retains tune authorization. [crates/live/src/manager.rs:2362] (open)
- [OPEN] #0023 step_off_breakpoint_if_needed ignores clear, step and reinstall errors before continuing. A breakpoint can remain missing despite UI reporting it enabled. [crates/live/src/manager.rs:2263] (open)
- [OPEN] #0022 debug_state and debug_continue silently convert probe halt-status errors into running snapshots; continue may mark session live after status loss. [crates/live/src/manager.rs:2328] (open)
- [OPEN] #0021 saveTab snapshots diskContent before await but marks current tab.content clean on response. Edits during save can lose dirty status. [crates/cli/ui/app.js:1017] (open)
- [OPEN] #0020 saveAllDirtyTabs saves unrelated open projects, ignores false on save errors or cancelled external conflicts; build/start still runs against different disk content. [crates/cli/ui/app.js:1402] (open)
- [OPEN] #0019 UI retains prior elfPath on project/target without candidates and after failed builds. Flash plan uses this path ahead of visible manual input; missing candidate produced os error 2 in CMake Demo. [crates/cli/ui/app.js:2734] (open)
- [OPEN] #0018 Keil Demo #include and CMake Demo control_step button both throw TypeError: Cannot read properties of undefined (reading 'includes') in triggerGotoDefinition. [crates/cli/ui/app.js:914] (open)
- [OPEN] #0017 close_session drops the session without revoking grants. Reopening an explicit session ID on the same probe and ELF recreates the same generation, letting unexpired grants pass after reconnect. [crates/live/src/manager.rs:393] (open)
- [OPEN] #0015 MCP build.run uses unbounded Command::output without build timeout or output cap, conflicting with plan line 139. [crates/project/src/build.rs:561] (open)
- [OPEN] #0014 MCP build comparison validates workspace but BuildStore::get accepts unvalidated path-like build IDs, leaving record lookup outside the approved build store possible. [crates/project/src/build.rs:61] (open)
- [OPEN] 5 older open issues, by id: #0013, #0012, #0009, #0005, #0004 (`get_issue(issue_id)` for details)
- [DONE] #0031 Ctrl+Shift+F fails until sidebar Search is clicked once. (fixed)
- [DONE] #0030 Simulated Live Watch renders tick Type as ? despite 32-bit DWARF symbol. Confirmed in browser after several sample updates. [frontend/src/debug/live.ts] (fixed)
- [DONE] #0028 At 1280x720 the IDE toolbar truncates Debug target and project path. Same named main.c tabs lack distinguishing project names. [crates/cli/ui/index.html:175] (fixed)
- [DONE] #0016 Flash invalidates session state but leaves the session and probe accessible. propose_register_write and svd_write check membership and generation only, permitting fresh grants and bus access on disconnected or flashing sessions. [crates/live/src/manager.rs:1486] (fixed)
- [DONE] #0011 apply_flash only calls finish_flashing for verified success. Unverified success and errors leave flashing sessions and previous flash_bindings need invalidation. [crates/live/src/manager.rs:1050] (fixed)
- [DONE] #0010 Browser Keil Demo and CMake Demo list files but main.c fails with Path is outside allowed project roots. Both indexes show 0 files. [crates/cli/src/ui.rs] (fixed)
- [DONE] #0008 MCP register.write 仅检查 grant_id 非空，生成 RegisterWrite 时丢弃 grant_id，服务端无法核对授权。 [crates/cli/src/mcp.rs:440] (fixed)
- [DONE] #0007 execute_tune allows writes without either expectation field. README requires expected raw bit match. [crates/live/src/manager.rs:829] (fixed)
- [DONE] #0006 execute_tune consumes grant without matching approved variable, value, mode or expected bits to write request. Scope checks stop at session and firmware. [crates/live/src/manager.rs:725] (fixed)
- [DONE] #0003 Local IDE HTTP parser retains only Content-Length. Require trusted origin and session validation before file saves and build requests. [crates/cli/src/ui.rs:277] (fixed)
- ...and 2 older fixed issues not shown (`pjm search`, or `get_issue(issue_id)` via MCP)

## Decisions
- No decisions logged yet.

## Notes
- New feature: feat: add Tauri v2 in-app auto-updater and bump desktop to v0.0.3 [crates/cli/src/ui.rs]

## Key files
- `crates/live/src/manager.rs`
- `crates/cli/ui/app.js`
- `crates/project/src/build.rs`
- `crates/cli/src/ui.rs`
- `crates/cli/src/mcp.rs`
- `main.c`
- `frontend/src/editor/tabs.ts`
- `crates/cli/ui/index.html`
- `frontend/src/main.ts`
- `frontend/src/debug/live.ts`
- `frontend/src/project/project.ts`
- `crates/desktop/tauri.conf.json`
- `crates/cli/src/main.rs`
- `manager.rs`
- `crates/engine/src/model.rs`
- `crates/daemon/src/pipe.rs`
- `model.rs`
- `cmake.rs`
- `acceptance_matrix.rs`
- `frontend/test-find-startup.cjs`

## Open questions
- None logged yet.
