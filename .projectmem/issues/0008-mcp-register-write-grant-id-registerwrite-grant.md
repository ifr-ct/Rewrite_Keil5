# #0008 MCP register.write 仅检查 grant_id 非空，生成 RegisterWrite 时丢弃 grant_id，服务端无法核对授权。

- 2026-12-26T10:53:05Z `issue`: MCP register.write 仅检查 grant_id 非空，生成 RegisterWrite 时丢弃 grant_id，服务端无法核对授权。 [crates/cli/src/mcp.rs:440]
- 2026-12-26T12:58:34Z `fix`: Register write now carries grant through IPC. matrix_08 passed fake grant, altered value and replay checks.
