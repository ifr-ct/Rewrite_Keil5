# #0016 Flash invalidates session state but leaves the session and probe accessible. propose_register_write and svd_write check membership and generation only, permitting fresh grants and bus access on disconnected or flashing sessions.

- 2026-12-26T12:56:23Z `issue`: Flash invalidates session state but leaves the session and probe accessible. propose_register_write and svd_write check membership and generation only, permitting fresh grants and bus access on disconnected or flashing sessions. [crates/live/src/manager.rs:1486]
- 2026-12-27T14:48:34Z `fix`: Session replacement/closure now revokes grants and advances generation. Workspace suite including acceptance_matrix.rs:782 passed.
