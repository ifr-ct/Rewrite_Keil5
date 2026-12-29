# #0002 WhitelistConfig::validate_write accepts missing operating_mode even when allowed_modes is nonempty. manager.rs:858 passes request-supplied mode.

- 2026-12-26T10:52:09Z `issue`: WhitelistConfig::validate_write accepts missing operating_mode even when allowed_modes is nonempty. manager.rs:858 passes request-supplied mode. [crates/engine/src/model.rs:625]
- 2026-12-26T12:58:16Z `fix`: WhitelistConfig rejects missing mode for restricted writes. Workspace tests passed including model.rs missing-mode Unauthorized assertion.
