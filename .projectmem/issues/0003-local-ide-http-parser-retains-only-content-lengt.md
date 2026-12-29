# #0003 Local IDE HTTP parser retains only Content-Length. Require trusted origin and session validation before file saves and build requests.

- 2026-12-26T10:52:32Z `issue`: Local IDE HTTP parser retains only Content-Length. Require trusted origin and session validation before file saves and build requests. [crates/cli/src/ui.rs:277]
- 2026-12-26T13:00:48Z `fix`: UI server now checks host, origin and session token on sensitive operations. ui_server test passed missing token, foreign origin and outside-root save rejection.
