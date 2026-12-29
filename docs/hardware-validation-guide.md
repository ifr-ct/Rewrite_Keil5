# Hardware Validation Runbook (Week-1 M0 — STM32H723VGT6 + CMSIS-DAP)

Follow these steps on a dedicated bench board **with no actuators connected**:

## Day 1 — Baseline & Identification
1. Build `firmware/stm32h723_demo` with `CACHE_EXPERIMENT_MODE=2` and export ELF + map file.
2. Run `mcu doctor` and verify `ATK-HSWL-CMSIS-DAP` is listed.
3. Measure 1 kHz software GPIO toggle baseline on a logic analyzer (do **not** use hardware PWM).
4. Record chip revision, SYSCLK, probe firmware version, SWD clock, and baseline max period.

## Day 2 — Non-Intrusive Live Attach
1. Connect running target using `mcu live open --elf <path> --probe <serial> --chip STM32H723VGTx`.
2. Confirm no halt or reset occurs during connect, continuous polling, single write, and disconnect.
3. Record logic analyzer max toggle period across all four phases (target ≤ 1.1 ms).

## Day 3 — Three-Group D-Cache Comparison
Repeat with `CACHE_EXPERIMENT_MODE` set to:
- `0`: D-Cache OFF
- `1`: D-Cache ON, variables in cacheable `.bss` (expect stale CPU reads or dirty-line overwrites)
- `2`: D-Cache ON, variables in MPU non-cacheable shareable `.live` (`0x30000000`, 32 KB)

Compare host readback (`kp_shadow`) vs firmware-reported `kp_used`.

## Day 4 — DWARF & Sampling Rate
1. Compare GCC (`-O0 -g`, `-O2 -g`) and ArmClang (`-O0 -g`, `-O2 -g`) builds.
2. Verify `tick`, `kp_shadow`, `ctrl.kp_shadow`, duplicate static disambiguation, and non-writable diagnostics.
3. Measure actual sampling rate for 1, 8, and 32 variables (contiguous vs scattered).

## Day 5 — Safety Gate & Report
1. Demonstrate one valid tune (`0.20` → `0.25`), verifying `kp_used` adoption.
2. Demonstrate rejection of wrong ELF (`FW_MISMATCH`).
3. Unplug probe during read/write and confirm <1 s invalidation and `WRITE_UNKNOWN` without replay.
