# #0011 apply_flash only calls finish_flashing for verified success. Unverified success and errors leave flashing sessions and previous flash_bindings need invalidation.

- 2026-12-26T10:57:00Z `issue`: apply_flash only calls finish_flashing for verified success. Unverified success and errors leave flashing sessions and previous flash_bindings need invalidation. [crates/live/src/manager.rs:1050]
- 2026-12-26T12:58:39Z `fix`: apply_flash invalidates old binding before flash. matrix_08 passed verified A followed by unverified B, exit Flashing and old A no longer authorized.
