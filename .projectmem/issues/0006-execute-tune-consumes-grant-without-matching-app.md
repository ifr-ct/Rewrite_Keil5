# #0006 execute_tune consumes grant without matching approved variable, value, mode or expected bits to write request. Scope checks stop at session and firmware.

- 2026-12-26T10:52:55Z `issue`: execute_tune consumes grant without matching approved variable, value, mode or expected bits to write request. Scope checks stop at session and firmware. [crates/live/src/manager.rs:725]
- 2026-12-26T12:58:26Z `fix`: execute_tune now compares approved operation fields. matrix_08 passed tampered tune value rejection. Reconnection lifetime tracked separately in #0016.
