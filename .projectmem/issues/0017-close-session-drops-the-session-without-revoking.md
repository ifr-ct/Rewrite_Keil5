# #0017 close_session drops the session without revoking grants. Reopening an explicit session ID on the same probe and ELF recreates the same generation, letting unexpired grants pass after reconnect.

- 2026-12-26T12:56:53Z `issue`: close_session drops the session without revoking grants. Reopening an explicit session ID on the same probe and ELF recreates the same generation, letting unexpired grants pass after reconnect. [crates/live/src/manager.rs:393]
