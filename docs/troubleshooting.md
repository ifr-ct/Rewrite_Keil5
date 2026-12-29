# Troubleshooting & Error Code Reference

| Error Code | Meaning | Next Step |
|---|---|---|
| `FW_MISMATCH` | Target `MCU_BUILD_ID` does not match ELF `.live_id` | Flash matching firmware or load exact running ELF |
| `SYMBOL_AMBIGUOUS` | Static variable exists in multiple compilation units | Use `file.c::symbol` qualified syntax |
| `STALE_SAMPLE` | Expected bits differ from live RAM or read timed out | Re-read target value before resubmitting |
| `WRITE_UNKNOWN` | Link dropped after write command was issued | Reconnect and inspect RAM before issuing any new write; never blindly retry |
| `HALT_DETECTED` | Core is halted on attach or during live watch | Inspect target halt cause manually; tool will never auto-resume |
| `UNAUTHORIZED` | Missing grant, unapproved grant, or non-whitelisted variable | Add to whitelist and approve grant locally with `mcu auth approve` |
| `GRANT_EXPIRED` / `GRANT_ALREADY_USED` | One-time grant expired or already consumed | Call `tune.propose` again |
| `OUT_OF_RANGE` / `STEP_LIMIT_EXCEEDED` | Value violates whitelist bounds or `max_step` | Adjust in smaller increments within allowed range |
| `INVALID_FLOAT` | `NaN`, `Inf`, or non-finite value rejected | Supply a finite number |
| `UNALIGNED_WRITE` | Address not 4-byte aligned or unsupported width | Use naturally aligned 32-bit scalar (`i32`/`u32`/`f32`) |
| `FORBIDDEN_MEMORY_REGION` | Write targets const, Flash, peripheral, stack, cacheable, or unknown RAM | Place tunable scalars in non-cacheable `.live` section |
| `BUILD_FAILED` | Latest build failed; `latest` refuses stale artifact | Inspect `diagnostics` and rebuild |
| `AMBIGUOUS_ARTIFACT` | Build produced multiple ELF/AXF candidates | Pass explicit ELF path |
| `REGISTER_SIDE_EFFECT` | SVD marks `readAction`, `modifiedWriteValues`, or reserved bits | Avoid generic polling/RMW; use reviewed register helper |

## Windows Named Pipe Issues
- Default pipe name: `\\.\pipe\rust-mcu-studio-<USERNAME>`.
- Access is restricted via protected DACL (`D:P(A;;GA;;;<USER_SID>)`) to the current Windows user only.
- If a client receives connection refused, start `mcu daemon` first (or match `--pipe` across daemon, CLI, and MCP).
