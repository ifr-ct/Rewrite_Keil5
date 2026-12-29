# #0025 CMake collects only existing artifacts before build (cmake.rs:233), so first build or build after clean cannot bind newly generated ELF. UI synchronous completion also ignores rec.artifact.

- 2026-12-27T14:47:38Z `issue`: CMake collects only existing artifacts before build (cmake.rs:233), so first build or build after clean cannot bind newly generated ELF. UI synchronous completion also ignores rec.artifact. [crates/project/src/build.rs:536]
