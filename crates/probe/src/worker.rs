use mcu_engine::{
    CoreRegisters, DbgConfReport, ErrorCode, FailureStage, FlashEraseResult, FlashOptions,
    FlashPlan, FlashResult, McuError, McuResult, ProbeBackend, ProbeCapabilities, ProbeInfo,
    TraceConfig, WatchpointAccess,
};
use std::path::PathBuf;
use tokio::sync::{mpsc, oneshot};

enum ProbeCmd {
    Info(oneshot::Sender<ProbeInfo>),
    Capabilities(oneshot::Sender<ProbeCapabilities>),
    ConnectLive { chip: String, reply: oneshot::Sender<McuResult<()>> },
    ConnectHalted { chip: String, reset_on_connect: bool, reply: oneshot::Sender<McuResult<()>> },
    ConnectFlash { chip: String, reply: oneshot::Sender<McuResult<()>> },
    ConnectFlashOpts { chip: String, options: FlashOptions, reply: oneshot::Sender<McuResult<()>> },
    Disconnect(oneshot::Sender<McuResult<()>>),
    IsHalted(oneshot::Sender<McuResult<bool>>),
    ReadU32 { addr: u64, reply: oneshot::Sender<McuResult<u32>> },
    ReadBytes { addr: u64, len: usize, reply: oneshot::Sender<McuResult<Vec<u8>>> },
    WriteU32 { addr: u64, value: u32, reply: oneshot::Sender<McuResult<()>> },
    Flush(oneshot::Sender<McuResult<()>>),
    PlanFlash { elf_path: PathBuf, chip: String, verify: bool, reply: oneshot::Sender<McuResult<FlashPlan>> },
    PlanFlashOpts { elf_path: PathBuf, chip: String, options: FlashOptions, reply: oneshot::Sender<McuResult<FlashPlan>> },
    ApplyFlash { elf_path: PathBuf, chip: String, verify: bool, reply: oneshot::Sender<McuResult<FlashResult>> },
    ApplyFlashOpts { elf_path: PathBuf, chip: String, options: FlashOptions, reply: oneshot::Sender<McuResult<FlashResult>> },
    EraseFlash { chip: String, reply: oneshot::Sender<McuResult<FlashEraseResult>> },
    StartTrace { config: TraceConfig, reply: oneshot::Sender<McuResult<()>> },
    StopTrace(oneshot::Sender<McuResult<()>>),
    ReadTraceBytes(oneshot::Sender<McuResult<Vec<u8>>>),
    RunDbgConf { path: PathBuf, chip: String, stop_on_error: bool, dry_run: bool, reply: oneshot::Sender<McuResult<DbgConfReport>> },
    ResetAndRun(oneshot::Sender<McuResult<()>>),
    ResetAndHalt(oneshot::Sender<McuResult<CoreRegisters>>),
    RawWriteCount(oneshot::Sender<u64>),
    HaltCallCount(oneshot::Sender<u64>),
    HaltCore(oneshot::Sender<McuResult<CoreRegisters>>),
    ContinueCore(oneshot::Sender<McuResult<()>>),
    StepCore(oneshot::Sender<McuResult<CoreRegisters>>),
    SetBreakpoint { addr: u64, reply: oneshot::Sender<McuResult<()>> },
    ClearBreakpoint { addr: u64, reply: oneshot::Sender<McuResult<()>> },
    SetWatchpoint { addr: u64, size: u32, access: WatchpointAccess, match_value: Option<u32>, reply: oneshot::Sender<McuResult<bool>> },
    ClearWatchpoint { addr: u64, size: u32, access: WatchpointAccess, match_value: Option<u32>, reply: oneshot::Sender<McuResult<()>> },
    ReadDfsr(oneshot::Sender<McuResult<u32>>),
    ClearDfsr { bits: u32, reply: oneshot::Sender<McuResult<()>> },
    ReadCoreRegisters(oneshot::Sender<McuResult<CoreRegisters>>),
    Shutdown,
}

/// Async handle to a dedicated OS thread that exclusively owns one ProbeBackend.
/// No hardware borrow ever crosses `.await`.
#[derive(Clone)]
pub struct ProbeHandle {
    tx: mpsc::Sender<ProbeCmd>,
}

fn run_guarded<T>(f: impl FnOnce() -> McuResult<T>) -> McuResult<T> {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
        Ok(res) => res,
        Err(payload) => {
            let msg = payload
                .downcast_ref::<&str>()
                .copied()
                .map(str::to_string)
                .or_else(|| payload.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "unknown panic".to_string());
            Err(McuError::new(
                ErrorCode::ProbeDisconnected,
                FailureStage::BusRead,
                format!("Probe driver panicked (recovered): {msg}"),
                true,
                "Retry or reconnect the debug probe.",
            ))
        }
    }
}

impl ProbeHandle {
    pub fn spawn(mut backend: Box<dyn ProbeBackend>) -> Self {
        let (tx, mut rx) = mpsc::channel::<ProbeCmd>(64);
        std::thread::Builder::new()
            .name("mcu-probe-worker".into())
            .spawn(move || {
                while let Some(cmd) = rx.blocking_recv() {
                    match cmd {
                        ProbeCmd::Info(r) => { let _ = r.send(backend.probe_info()); }
                        ProbeCmd::Capabilities(r) => { let _ = r.send(backend.capabilities()); }
                        ProbeCmd::ConnectLive { chip, reply } => { let _ = reply.send(run_guarded(|| backend.connect_live_no_halt(&chip))); }
                        ProbeCmd::ConnectHalted { chip, reset_on_connect, reply } => { let _ = reply.send(run_guarded(|| backend.connect_halted(&chip, reset_on_connect))); }
                        ProbeCmd::ConnectFlash { chip, reply } => { let _ = reply.send(run_guarded(|| backend.connect_for_flash(&chip))); }
                        ProbeCmd::ConnectFlashOpts { chip, options, reply } => {
                            let _ = reply.send(run_guarded(|| backend.connect_for_flash_with_options(&chip, &options)));
                        }
                        ProbeCmd::Disconnect(r) => { let _ = r.send(run_guarded(|| backend.disconnect())); }
                        ProbeCmd::IsHalted(r) => { let _ = r.send(run_guarded(|| backend.is_core_halted())); }
                        ProbeCmd::ReadU32 { addr, reply } => { let _ = reply.send(run_guarded(|| backend.read_memory_u32(addr))); }
                        ProbeCmd::ReadBytes { addr, len, reply } => { let _ = reply.send(run_guarded(|| backend.read_memory_bytes(addr, len))); }
                        ProbeCmd::WriteU32 { addr, value, reply } => { let _ = reply.send(run_guarded(|| backend.write_memory_u32(addr, value))); }
                        ProbeCmd::Flush(r) => { let _ = r.send(run_guarded(|| backend.flush())); }
                        ProbeCmd::PlanFlash { elf_path, chip, verify, reply } => {
                            let _ = reply.send(run_guarded(|| backend.plan_flash(&elf_path, &chip, verify)));
                        }
                        ProbeCmd::PlanFlashOpts { elf_path, chip, options, reply } => {
                            let _ = reply.send(run_guarded(|| backend.plan_flash_with_options(&elf_path, &chip, &options)));
                        }
                        ProbeCmd::ApplyFlash { elf_path, chip, verify, reply } => {
                            let _ = reply.send(run_guarded(|| backend.apply_flash(&elf_path, &chip, verify)));
                        }
                        ProbeCmd::ApplyFlashOpts { elf_path, chip, options, reply } => {
                            let _ = reply.send(run_guarded(|| backend.apply_flash_with_options(&elf_path, &chip, &options)));
                        }
                        ProbeCmd::EraseFlash { chip, reply } => {
                            let _ = reply.send(run_guarded(|| backend.erase_flash(&chip)));
                        }
                        ProbeCmd::StartTrace { config, reply } => {
                            let _ = reply.send(run_guarded(|| backend.start_trace(&config)));
                        }
                        ProbeCmd::StopTrace(r) => {
                            let _ = r.send(run_guarded(|| backend.stop_trace()));
                        }
                        ProbeCmd::ReadTraceBytes(r) => {
                            let _ = r.send(run_guarded(|| backend.read_trace_bytes()));
                        }
                        ProbeCmd::RunDbgConf { path, chip, stop_on_error, dry_run, reply } => {
                            let res = run_guarded(|| {
                                struct BackendBus<'a>(&'a mut dyn ProbeBackend);
                                impl crate::dbgconf::DbgConfBus for BackendBus<'_> {
                                    fn read_u32(&mut self, addr: u64) -> McuResult<u32> {
                                        self.0.read_memory_u32(addr)
                                    }
                                    fn write_u32(&mut self, addr: u64, val: u32) -> McuResult<()> {
                                        self.0.write_memory_u32(addr, val)
                                    }
                                }
                                crate::dbgconf::execute_dbgconf(
                                    &path,
                                    &chip,
                                    stop_on_error,
                                    dry_run,
                                    &mut BackendBus(backend.as_mut()),
                                )
                            });
                            let _ = reply.send(res);
                        }
                        ProbeCmd::ResetAndRun(r) => { let _ = r.send(run_guarded(|| backend.reset_and_run())); }
                        ProbeCmd::ResetAndHalt(r) => { let _ = r.send(run_guarded(|| backend.reset_and_halt())); }
                        ProbeCmd::RawWriteCount(r) => { let _ = r.send(backend.raw_write_count()); }
                        ProbeCmd::HaltCallCount(r) => { let _ = r.send(backend.halt_call_count()); }
                        ProbeCmd::HaltCore(r) => { let _ = r.send(run_guarded(|| backend.halt_core())); }
                        ProbeCmd::ContinueCore(r) => { let _ = r.send(run_guarded(|| backend.continue_core())); }
                        ProbeCmd::StepCore(r) => { let _ = r.send(run_guarded(|| backend.step_core())); }
                        ProbeCmd::SetBreakpoint { addr, reply } => { let _ = reply.send(run_guarded(|| backend.set_hw_breakpoint(addr))); }
                        ProbeCmd::ClearBreakpoint { addr, reply } => { let _ = reply.send(run_guarded(|| backend.clear_hw_breakpoint(addr))); }
                        ProbeCmd::SetWatchpoint { addr, size, access, match_value, reply } => {
                            let _ = reply.send(run_guarded(|| backend.set_hw_watchpoint(addr, size, access, match_value)));
                        }
                        ProbeCmd::ClearWatchpoint { addr, size, access, match_value, reply } => {
                            let _ = reply.send(run_guarded(|| backend.clear_hw_watchpoint(addr, size, access, match_value)));
                        }
                        ProbeCmd::ReadDfsr(r) => { let _ = r.send(run_guarded(|| backend.read_dfsr())); }
                        ProbeCmd::ClearDfsr { bits, reply } => { let _ = reply.send(run_guarded(|| backend.clear_dfsr(bits))); }
                        ProbeCmd::ReadCoreRegisters(r) => { let _ = r.send(run_guarded(|| backend.read_core_registers())); }
                        ProbeCmd::Shutdown => break,
                    }
                }
            })
            .expect("failed to spawn probe worker thread");
        Self { tx }
    }

    fn closed_err() -> McuError {
        McuError::new(
            ErrorCode::ProbeDisconnected,
            FailureStage::ProbeConnect,
            "Probe worker thread has stopped.",
            false,
            "Reopen the live session.",
        )
    }

    pub async fn probe_info(&self) -> McuResult<ProbeInfo> {
        let (tx, rx) = oneshot::channel();
        self.tx.send(ProbeCmd::Info(tx)).await.map_err(|_| Self::closed_err())?;
        rx.await.map_err(|_| Self::closed_err())
    }

    pub async fn capabilities(&self) -> McuResult<ProbeCapabilities> {
        let (tx, rx) = oneshot::channel();
        self.tx.send(ProbeCmd::Capabilities(tx)).await.map_err(|_| Self::closed_err())?;
        rx.await.map_err(|_| Self::closed_err())
    }

    pub async fn connect_live_no_halt(&self, chip: &str) -> McuResult<()> {
        let (tx, rx) = oneshot::channel();
        self.tx.send(ProbeCmd::ConnectLive { chip: chip.into(), reply: tx }).await.map_err(|_| Self::closed_err())?;
        rx.await.map_err(|_| Self::closed_err())?
    }

    pub async fn connect_halted(&self, chip: &str, reset_on_connect: bool) -> McuResult<()> {
        let (tx, rx) = oneshot::channel();
        self.tx.send(ProbeCmd::ConnectHalted { chip: chip.into(), reset_on_connect, reply: tx }).await.map_err(|_| Self::closed_err())?;
        rx.await.map_err(|_| Self::closed_err())?
    }

    pub async fn connect_for_flash(&self, chip: &str) -> McuResult<()> {
        let (tx, rx) = oneshot::channel();
        self.tx.send(ProbeCmd::ConnectFlash { chip: chip.into(), reply: tx }).await.map_err(|_| Self::closed_err())?;
        rx.await.map_err(|_| Self::closed_err())?
    }

    pub async fn connect_for_flash_with_options(&self, chip: &str, options: FlashOptions) -> McuResult<()> {
        let (tx, rx) = oneshot::channel();
        self.tx.send(ProbeCmd::ConnectFlashOpts { chip: chip.into(), options, reply: tx }).await.map_err(|_| Self::closed_err())?;
        rx.await.map_err(|_| Self::closed_err())?
    }

    pub async fn disconnect(&self) -> McuResult<()> {
        let (tx, rx) = oneshot::channel();
        self.tx.send(ProbeCmd::Disconnect(tx)).await.map_err(|_| Self::closed_err())?;
        rx.await.map_err(|_| Self::closed_err())?
    }

    pub async fn is_core_halted(&self) -> McuResult<bool> {
        let (tx, rx) = oneshot::channel();
        self.tx.send(ProbeCmd::IsHalted(tx)).await.map_err(|_| Self::closed_err())?;
        rx.await.map_err(|_| Self::closed_err())?
    }

    pub async fn read_memory_u32(&self, addr: u64) -> McuResult<u32> {
        let (tx, rx) = oneshot::channel();
        self.tx.send(ProbeCmd::ReadU32 { addr, reply: tx }).await.map_err(|_| Self::closed_err())?;
        rx.await.map_err(|_| Self::closed_err())?
    }

    pub async fn read_memory_bytes(&self, addr: u64, len: usize) -> McuResult<Vec<u8>> {
        let (tx, rx) = oneshot::channel();
        self.tx.send(ProbeCmd::ReadBytes { addr, len, reply: tx }).await.map_err(|_| Self::closed_err())?;
        rx.await.map_err(|_| Self::closed_err())?
    }

    pub async fn write_memory_u32(&self, addr: u64, value: u32) -> McuResult<()> {
        let (tx, rx) = oneshot::channel();
        self.tx.send(ProbeCmd::WriteU32 { addr, value, reply: tx }).await.map_err(|_| Self::closed_err())?;
        rx.await.map_err(|_| Self::closed_err())?
    }

    pub async fn flush(&self) -> McuResult<()> {
        let (tx, rx) = oneshot::channel();
        self.tx.send(ProbeCmd::Flush(tx)).await.map_err(|_| Self::closed_err())?;
        rx.await.map_err(|_| Self::closed_err())?
    }

    pub async fn plan_flash(&self, elf_path: PathBuf, chip: &str, verify: bool) -> McuResult<FlashPlan> {
        let (tx, rx) = oneshot::channel();
        self.tx.send(ProbeCmd::PlanFlash { elf_path, chip: chip.into(), verify, reply: tx }).await.map_err(|_| Self::closed_err())?;
        rx.await.map_err(|_| Self::closed_err())?
    }

    pub async fn plan_flash_with_options(&self, elf_path: PathBuf, chip: &str, options: FlashOptions) -> McuResult<FlashPlan> {
        let (tx, rx) = oneshot::channel();
        self.tx.send(ProbeCmd::PlanFlashOpts { elf_path, chip: chip.into(), options, reply: tx }).await.map_err(|_| Self::closed_err())?;
        rx.await.map_err(|_| Self::closed_err())?
    }

    pub async fn apply_flash(&self, elf_path: PathBuf, chip: &str, verify: bool) -> McuResult<FlashResult> {
        let (tx, rx) = oneshot::channel();
        self.tx.send(ProbeCmd::ApplyFlash { elf_path, chip: chip.into(), verify, reply: tx }).await.map_err(|_| Self::closed_err())?;
        rx.await.map_err(|_| Self::closed_err())?
    }

    pub async fn apply_flash_with_options(&self, elf_path: PathBuf, chip: &str, options: FlashOptions) -> McuResult<FlashResult> {
        let (tx, rx) = oneshot::channel();
        self.tx.send(ProbeCmd::ApplyFlashOpts { elf_path, chip: chip.into(), options, reply: tx }).await.map_err(|_| Self::closed_err())?;
        rx.await.map_err(|_| Self::closed_err())?
    }

    pub async fn erase_flash(&self, chip: &str) -> McuResult<FlashEraseResult> {
        let (tx, rx) = oneshot::channel();
        self.tx.send(ProbeCmd::EraseFlash { chip: chip.into(), reply: tx }).await.map_err(|_| Self::closed_err())?;
        rx.await.map_err(|_| Self::closed_err())?
    }

    pub async fn start_trace(&self, config: TraceConfig) -> McuResult<()> {
        let (tx, rx) = oneshot::channel();
        self.tx.send(ProbeCmd::StartTrace { config, reply: tx }).await.map_err(|_| Self::closed_err())?;
        rx.await.map_err(|_| Self::closed_err())?
    }

    pub async fn stop_trace(&self) -> McuResult<()> {
        let (tx, rx) = oneshot::channel();
        self.tx.send(ProbeCmd::StopTrace(tx)).await.map_err(|_| Self::closed_err())?;
        rx.await.map_err(|_| Self::closed_err())?
    }

    pub async fn read_trace_bytes(&self) -> McuResult<Vec<u8>> {
        let (tx, rx) = oneshot::channel();
        self.tx.send(ProbeCmd::ReadTraceBytes(tx)).await.map_err(|_| Self::closed_err())?;
        rx.await.map_err(|_| Self::closed_err())?
    }

    pub async fn run_dbgconf(
        &self,
        path: PathBuf,
        chip: &str,
        stop_on_error: bool,
        dry_run: bool,
    ) -> McuResult<DbgConfReport> {
        let (tx, rx) = oneshot::channel();
        self.tx
            .send(ProbeCmd::RunDbgConf {
                path,
                chip: chip.into(),
                stop_on_error,
                dry_run,
                reply: tx,
            })
            .await
            .map_err(|_| Self::closed_err())?;
        rx.await.map_err(|_| Self::closed_err())?
    }

    pub async fn reset_and_run(&self) -> McuResult<()> {
        let (tx, rx) = oneshot::channel();
        self.tx.send(ProbeCmd::ResetAndRun(tx)).await.map_err(|_| Self::closed_err())?;
        rx.await.map_err(|_| Self::closed_err())?
    }

    pub async fn reset_and_halt(&self) -> McuResult<CoreRegisters> {
        let (tx, rx) = oneshot::channel();
        self.tx.send(ProbeCmd::ResetAndHalt(tx)).await.map_err(|_| Self::closed_err())?;
        rx.await.map_err(|_| Self::closed_err())?
    }

    pub async fn raw_write_count(&self) -> u64 {
        let (tx, rx) = oneshot::channel();
        if self.tx.send(ProbeCmd::RawWriteCount(tx)).await.is_err() {
            return 0;
        }
        rx.await.unwrap_or(0)
    }

    pub async fn halt_call_count(&self) -> u64 {
        let (tx, rx) = oneshot::channel();
        if self.tx.send(ProbeCmd::HaltCallCount(tx)).await.is_err() {
            return 0;
        }
        rx.await.unwrap_or(0)
    }

    pub async fn halt_core(&self) -> McuResult<CoreRegisters> {
        let (tx, rx) = oneshot::channel();
        self.tx.send(ProbeCmd::HaltCore(tx)).await.map_err(|_| Self::closed_err())?;
        rx.await.map_err(|_| Self::closed_err())?
    }

    pub async fn continue_core(&self) -> McuResult<()> {
        let (tx, rx) = oneshot::channel();
        self.tx.send(ProbeCmd::ContinueCore(tx)).await.map_err(|_| Self::closed_err())?;
        rx.await.map_err(|_| Self::closed_err())?
    }

    pub async fn step_core(&self) -> McuResult<CoreRegisters> {
        let (tx, rx) = oneshot::channel();
        self.tx.send(ProbeCmd::StepCore(tx)).await.map_err(|_| Self::closed_err())?;
        rx.await.map_err(|_| Self::closed_err())?
    }

    pub async fn set_hw_breakpoint(&self, addr: u64) -> McuResult<()> {
        let (tx, rx) = oneshot::channel();
        self.tx.send(ProbeCmd::SetBreakpoint { addr, reply: tx }).await.map_err(|_| Self::closed_err())?;
        rx.await.map_err(|_| Self::closed_err())?
    }

    pub async fn clear_hw_breakpoint(&self, addr: u64) -> McuResult<()> {
        let (tx, rx) = oneshot::channel();
        self.tx.send(ProbeCmd::ClearBreakpoint { addr, reply: tx }).await.map_err(|_| Self::closed_err())?;
        rx.await.map_err(|_| Self::closed_err())?
    }

    pub async fn set_hw_watchpoint(
        &self,
        addr: u64,
        size: u32,
        access: WatchpointAccess,
        match_value: Option<u32>,
    ) -> McuResult<bool> {
        let (tx, rx) = oneshot::channel();
        self.tx
            .send(ProbeCmd::SetWatchpoint { addr, size, access, match_value, reply: tx })
            .await
            .map_err(|_| Self::closed_err())?;
        rx.await.map_err(|_| Self::closed_err())?
    }

    pub async fn clear_hw_watchpoint(
        &self,
        addr: u64,
        size: u32,
        access: WatchpointAccess,
        match_value: Option<u32>,
    ) -> McuResult<()> {
        let (tx, rx) = oneshot::channel();
        self.tx
            .send(ProbeCmd::ClearWatchpoint { addr, size, access, match_value, reply: tx })
            .await
            .map_err(|_| Self::closed_err())?;
        rx.await.map_err(|_| Self::closed_err())?
    }

    pub async fn read_dfsr(&self) -> McuResult<u32> {
        let (tx, rx) = oneshot::channel();
        self.tx.send(ProbeCmd::ReadDfsr(tx)).await.map_err(|_| Self::closed_err())?;
        rx.await.map_err(|_| Self::closed_err())?
    }

    pub async fn clear_dfsr(&self, bits: u32) -> McuResult<()> {
        let (tx, rx) = oneshot::channel();
        self.tx.send(ProbeCmd::ClearDfsr { bits, reply: tx }).await.map_err(|_| Self::closed_err())?;
        rx.await.map_err(|_| Self::closed_err())?
    }

    pub async fn read_core_registers(&self) -> McuResult<CoreRegisters> {
        let (tx, rx) = oneshot::channel();
        self.tx.send(ProbeCmd::ReadCoreRegisters(tx)).await.map_err(|_| Self::closed_err())?;
        rx.await.map_err(|_| Self::closed_err())?
    }

    pub async fn shutdown(&self) {
        let _ = self.tx.send(ProbeCmd::Shutdown).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct PanickingBackend;

    impl ProbeBackend for PanickingBackend {
        fn probe_info(&self) -> ProbeInfo {
            ProbeInfo {
                serial: "panic-test".into(),
                identifier: "PanicTest".into(),
                vendor_id: 0,
                product_id: 0,
                probe_type: "Test".into(),
                is_simulated: true,
            }
        }
        fn capabilities(&self) -> ProbeCapabilities {
            ProbeCapabilities {
                live_attach_running: true,
                post_flash_continuous_watch: true,
                supports_32bit_ram_write: true,
            }
        }
        fn connect_live_no_halt(&mut self, _chip: &str) -> McuResult<()> { Ok(()) }
        fn connect_for_flash(&mut self, _chip: &str) -> McuResult<()> { Ok(()) }
        fn disconnect(&mut self) -> McuResult<()> { Ok(()) }
        fn is_core_halted(&mut self) -> McuResult<bool> {
            panic!("simulated cmsisdap unwrap panic");
        }
        fn read_memory_u32(&mut self, _addr: u64) -> McuResult<u32> { Ok(0) }
        fn read_memory_bytes(&mut self, _addr: u64, len: usize) -> McuResult<Vec<u8>> { Ok(vec![0; len]) }
        fn write_memory_u32(&mut self, _addr: u64, _value: u32) -> McuResult<()> { Ok(()) }
        fn flush(&mut self) -> McuResult<()> { Ok(()) }
        fn plan_flash(&mut self, _elf_path: &std::path::Path, _chip: &str, _verify: bool) -> McuResult<FlashPlan> {
            unimplemented!()
        }
        fn apply_flash(&mut self, _elf_path: &std::path::Path, _chip: &str, _verify: bool) -> McuResult<FlashResult> {
            unimplemented!()
        }
        fn reset_and_run(&mut self) -> McuResult<()> { Ok(()) }
        fn raw_write_count(&self) -> u64 { 0 }
        fn halt_call_count(&self) -> u64 { 0 }
    }

    #[tokio::test]
    async fn worker_recovers_from_backend_panic_and_stays_alive() {
        let handle = ProbeHandle::spawn(Box::new(PanickingBackend));
        let err = handle.is_core_halted().await.unwrap_err();
        assert_eq!(err.code, ErrorCode::ProbeDisconnected);
        assert!(err.message.contains("simulated cmsisdap unwrap panic"));
        // Worker thread must remain alive for subsequent disconnect/cleanup calls.
        assert!(handle.disconnect().await.is_ok());
        handle.shutdown().await;
    }
}
