# #0001 CLI CMake build branch only prints a message after --trust without running CMake.

- 2026-12-26T10:50:32Z `issue`: CLI CMake build branch only prints a message after --trust without running CMake. [crates/cli/src/main.rs]
- 2026-12-26T12:55:47Z `fix`: Updated CLI calls build_cmake. Reproducing mcu build --project examples/cmake_demo --trust --json returns NOT_FOUND and exit 1 when cmake is absent instead of false success.
